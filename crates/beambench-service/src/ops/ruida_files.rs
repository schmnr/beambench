//! Ruida persistent controller storage operations: Send to Laser, Controller
//! Files listing, running stored files, bottom-up deletion, and `.rd` upload.

use std::path::Path;
use std::sync::atomic::Ordering;

use beambench_common::JobProgress;
use beambench_ruida::{
    MAX_CONTROLLER_FILES, RuidaProtocolError, RuidaRuntimeError, RuidaStoredFile,
    RuidaTransferError,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;
use crate::ops::machine::{
    JobLaunchGate, active_profile, begin_job_launch, clear_job_resources,
    clear_retained_terminal_job, compile_ruida_execution_plan, ensure_no_emergency_stop_since,
    install_job_resources, remember_job_progress,
};
use crate::ops::planning;
use crate::runtime::{ActiveJobHandle, MachineSessionHandle};

/// Maximum external `.rd` file size accepted from disk (64 MiB).
const MAX_RD_DISK_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaStoredFileInfo {
    pub index: u16,
    pub name: String,
}

impl From<RuidaStoredFile> for RuidaStoredFileInfo {
    fn from(file: RuidaStoredFile) -> Self {
        Self {
            index: file.index,
            name: file.name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaFileListResult {
    pub files: Vec<RuidaStoredFileInfo>,
    pub count: usize,
    pub max_files: u16,
    pub directory_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaSendJobResult {
    #[serde(default)]
    pub second_tube_ignored: bool,
    pub file: RuidaStoredFileInfo,
    pub clear_byte_len: usize,
    pub layers: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaDeleteFilesResult {
    pub deleted_indices: Vec<u16>,
    pub files: Vec<RuidaStoredFileInfo>,
    pub count: usize,
    pub max_files: u16,
    pub directory_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaUploadRdResult {
    pub file: RuidaStoredFileInfo,
    pub clear_byte_len: usize,
}

fn lock_err(name: &str, err: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {err}"))
}

fn ensure_no_active_job(ctx: &ServiceContext) -> ServiceResult<()> {
    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job is currently active. Stop or wait for it to finish before modifying controller files.",
        ));
    }
    Ok(())
}

fn map_ruida_file_error(action: &str, error: RuidaRuntimeError) -> ServiceError {
    match error {
        RuidaRuntimeError::DuplicateFile(name)
        | RuidaRuntimeError::Transfer(RuidaTransferError::DuplicateFilename(name)) => {
            ServiceError::conflict(format!(
                "[ruida_duplicate_file] Controller already contains a file named {name}. Choose another name or enable overwrite."
            ))
            .with_details(json!({ "code": "duplicate_file", "filename": name }))
        }
        RuidaRuntimeError::Transfer(RuidaTransferError::StorageFull) => {
            ServiceError::invalid_state(
                "[ruida_storage_full] Ruida controller storage is full (99 / 99 files). Delete unused files before uploading.",
            )
            .with_details(json!({ "code": "storage_full", "max_files": MAX_CONTROLLER_FILES }))
        }
        RuidaRuntimeError::Transfer(RuidaTransferError::Protocol(
            RuidaProtocolError::InvalidControllerFilename,
        )) => ServiceError::invalid_input(
            "Controller filename must contain 1–8 ASCII letters, digits, underscores, or hyphens.",
        ),
        RuidaRuntimeError::Transfer(RuidaTransferError::InvalidRdFile { reason }) => {
            ServiceError::invalid_input(format!("Invalid Ruida .rd file: {reason}"))
        }
        RuidaRuntimeError::FileNotFound { index }
        | RuidaRuntimeError::Transfer(RuidaTransferError::FileNotFound { index }) => {
            ServiceError::not_found(format!(
                "Ruida controller file #{index} was not found. Refresh the file list and try again."
            ))
        }
        other => ServiceError::machine(format!("Ruida {action} failed: {other}")),
    }
}

/// List all files currently stored in Ruida controller flash memory.
pub fn list_files(ctx: &ServiceContext) -> ServiceResult<RuidaFileListResult> {
    ensure_no_active_job(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Ruida(ruida) = session else {
        return Err(ServiceError::invalid_state(
            "Controller file storage is only available on connected Ruida controllers",
        ));
    };
    if !ruida.capabilities().has_controller_storage {
        return Err(ServiceError::invalid_state(
            "The connected controller does not expose onboard file storage",
        ));
    }
    let files: Vec<RuidaStoredFileInfo> = ruida
        .list_files()
        .map_err(|err| map_ruida_file_error("file list", err))?
        .into_iter()
        .map(Into::into)
        .collect();
    let count = files.len();
    Ok(RuidaFileListResult {
        files,
        count,
        max_files: MAX_CONTROLLER_FILES,
        directory_id: ruida.directory_id(),
    })
}

/// Compile the open project for Ruida and send it to controller flash memory
/// under `name` (1–8 ASCII alphanumeric/`_`/`-` chars) without auto-starting.
pub fn send_job(
    ctx: &ServiceContext,
    name: &str,
    overwrite: bool,
    job_options: &planning::SessionJobOptions,
) -> ServiceResult<RuidaSendJobResult> {
    let before = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let normalized_name = beambench_ruida::normalize_controller_filename(name).map_err(|_| {
        ServiceError::invalid_input(
            "Controller filename must contain 1–8 ASCII letters, digits, underscores, or hyphens.",
        )
    })?;
    ensure_no_active_job(ctx)?;

    // Verify a Ruida session with send capability is connected before doing
    // potentially expensive raster/vector compilation.
    let session_epoch = ctx.session_epoch.load(Ordering::Acquire);
    {
        let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        let session = session_lock
            .as_ref()
            .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
        let MachineSessionHandle::Ruida(ruida) = session else {
            return Err(ServiceError::invalid_state(
                "Send to Laser is only available on connected Ruida controllers",
            ));
        };
        if !ruida.capabilities().can_send_to_controller {
            return Err(ServiceError::invalid_state(
                "The connected controller does not support Send to Laser",
            ));
        }
    }

    // Plan and compile outside the session lock so Emergency Stop remains responsive.
    let (plan, project, profile) = planning::prepare_job_snapshot(ctx, job_options)?;
    if !plan.failed_entries.is_empty() {
        return Err(ServiceError::invalid_state(
            "Job planning omitted one or more entries for safety; resolve those issues before sending to the controller.",
        ));
    }
    let compiled = compile_ruida_execution_plan(&plan, &project, &profile)
        .map_err(ServiceError::invalid_state)?;

    ensure_no_active_job(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    if ctx.session_epoch.load(Ordering::Acquire) != session_epoch {
        return Err(ServiceError::invalid_state(
            "The machine connection changed while preparing the file. Try Send again.",
        ));
    }
    let Some(MachineSessionHandle::Ruida(ruida)) = session_lock.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Ruida controller is no longer connected",
        ));
    };

    ensure_no_emergency_stop_since(ctx, before)?;
    ruida.watch_storage_stop(ctx.emergency_stop_generation.clone(), before);
    let receipt = ruida
        .send_job(&compiled, &normalized_name, overwrite)
        .map_err(|err| map_ruida_file_error("send job", err))?;

    let result = RuidaSendJobResult {
        second_tube_ignored: super::machine::second_tube_ignored(&plan, &project, &profile),
        file: receipt.file().clone().into(),
        clear_byte_len: receipt.clear_byte_len(),
        layers: compiled.layers.len(),
    };
    ctx.emit_event(
        "ruida.files.sent",
        json!({
            "index": result.file.index,
            "name": result.file.name,
            "clear_byte_len": result.clear_byte_len,
            "layers": result.layers,
            "second_tube_ignored": result.second_tube_ignored,
            "overwrite": overwrite,
        }),
    );
    Ok(result)
}

/// Select and start an existing persistent Ruida controller file by 1-based
/// index, tracking its lifecycle through the standard job runner without
/// deleting the file on completion or cancellation.
pub fn run_file(
    ctx: &ServiceContext,
    index: u16,
    directory_id: &str,
) -> ServiceResult<JobProgress> {
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let gate = begin_job_launch(ctx, estop_generation)?;
    let JobLaunchGate {
        sleep,
        mut job_lock,
        estop_generation,
    } = gate;

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    clear_retained_terminal_job(ctx)?;
    install_job_resources(ctx, sleep, None, estop_generation, false)?;

    let started = match session_lock.as_mut() {
        Some(MachineSessionHandle::Ruida(ruida)) => {
            if !ruida.capabilities().has_controller_storage {
                Err(ServiceError::invalid_state(
                    "The connected controller does not expose onboard file storage",
                ))
            } else {
                ruida
                    .run_stored_file(index, directory_id)
                    .map(ActiveJobHandle::Ruida)
                    .map_err(|err| map_ruida_file_error("run stored file", err))
            }
        }
        Some(_) => Err(ServiceError::invalid_state(
            "Running stored controller files is only available on connected Ruida controllers",
        )),
        None => Err(ServiceError::invalid_state("Not connected")),
    };

    let job = match started {
        Ok(job) => job,
        Err(error) => {
            clear_job_resources(ctx);
            return Err(error);
        }
    };
    let progress = job.progress();
    *job_lock = Some(job);
    drop(session_lock);
    drop(job_lock);
    remember_job_progress(ctx, Some(progress.clone()))?;
    ctx.emit_event("job.started", events::job_summary(&progress));
    Ok(progress)
}

/// Delete one or more stored Ruida controller files in bottom-up (descending
/// index) order so Ruida directory compaction never shifts target indices.
pub fn delete_files(
    ctx: &ServiceContext,
    indices: &[u16],
    directory_id: &str,
) -> ServiceResult<RuidaDeleteFilesResult> {
    if indices.is_empty() {
        return Err(ServiceError::invalid_input(
            "Select at least one controller file to delete.",
        ));
    }
    ensure_no_active_job(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Ruida(ruida) = session else {
        return Err(ServiceError::invalid_state(
            "Controller file storage is only available on connected Ruida controllers",
        ));
    };
    if !ruida.capabilities().has_controller_storage {
        return Err(ServiceError::invalid_state(
            "The connected controller does not expose onboard file storage",
        ));
    }
    let deleted_indices = ruida
        .delete_stored_files_bottom_up(indices, directory_id)
        .map_err(|err| {
            let mut error = map_ruida_file_error("delete stored files", err);
            if indices.len() > 1 {
                error.message.push_str(
                    " Some files may already have been deleted. Check the refreshed directory.",
                );
            }
            error
        })?;
    let files: Vec<RuidaStoredFileInfo> = ruida
        .list_files()
        .map_err(|err| map_ruida_file_error("refresh file list", err))?
        .into_iter()
        .map(Into::into)
        .collect();
    let count = files.len();
    ctx.emit_event(
        "ruida.files.deleted",
        json!({
            "deleted_indices": deleted_indices,
            "remaining_count": count,
        }),
    );
    Ok(RuidaDeleteFilesResult {
        deleted_indices,
        files,
        count,
        max_files: MAX_CONTROLLER_FILES,
        directory_id: ruida.directory_id(),
    })
}

/// Validate raw swizzled `.rd` bytes against header/checksum/bed bounds and
/// upload them to Ruida controller flash under `name` without auto-starting.
pub fn upload_rd_bytes(
    ctx: &ServiceContext,
    rd_bytes: &[u8],
    name: &str,
    overwrite: bool,
) -> ServiceResult<RuidaUploadRdResult> {
    let before = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let normalized_name = beambench_ruida::normalize_controller_filename(name).map_err(|_| {
        ServiceError::invalid_input(
            "Controller filename must contain 1–8 ASCII letters, digits, underscores, or hyphens.",
        )
    })?;
    ensure_no_active_job(ctx)?;
    let bed_bounds_mm = active_profile(ctx)
        .ok()
        .filter(|profile| profile.bed_width_mm > 0.0 && profile.bed_height_mm > 0.0)
        .map(|profile| (profile.bed_width_mm, profile.bed_height_mm));

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Ruida(ruida) = session else {
        return Err(ServiceError::invalid_state(
            "Uploading .rd files is only available on connected Ruida controllers",
        ));
    };
    if !ruida.capabilities().has_controller_storage {
        return Err(ServiceError::invalid_state(
            "The connected controller does not expose onboard file storage",
        ));
    }
    ensure_no_emergency_stop_since(ctx, before)?;
    ruida.watch_storage_stop(ctx.emergency_stop_generation.clone(), before);
    let receipt = ruida
        .upload_rd_file(rd_bytes, &normalized_name, overwrite, bed_bounds_mm)
        .map_err(|err| map_ruida_file_error("upload .rd file", err))?;

    let result = RuidaUploadRdResult {
        file: receipt.file().clone().into(),
        clear_byte_len: receipt.clear_byte_len(),
    };
    ctx.emit_event(
        "ruida.files.uploaded_rd",
        json!({
            "index": result.file.index,
            "name": result.file.name,
            "clear_byte_len": result.clear_byte_len,
            "overwrite": overwrite,
        }),
    );
    Ok(result)
}

/// Read a swizzled `.rd` file from disk, validate its header/checksum/bounds,
/// and upload it to Ruida controller flash under `name` without auto-starting.
pub fn upload_rd_file(
    ctx: &ServiceContext,
    path: &Path,
    name: &str,
    overwrite: bool,
) -> ServiceResult<RuidaUploadRdResult> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        ServiceError::persistence(format!(
            "Could not read .rd file {}: {error}",
            path.display()
        ))
    })?;
    if metadata.len() > MAX_RD_DISK_FILE_BYTES {
        return Err(ServiceError::invalid_input(format!(
            "Ruida .rd file exceeds the maximum supported size ({MAX_RD_DISK_FILE_BYTES} bytes)."
        )));
    }
    let rd_bytes = std::fs::read(path).map_err(|error| {
        ServiceError::persistence(format!(
            "Could not read .rd file {}: {error}",
            path.display()
        ))
    })?;
    upload_rd_bytes(ctx, &rd_bytes, name, overwrite)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::machine::{cancel_job, start_job, tick_job};
    use crate::ruida_runtime::RuidaRuntimeSession;
    use beambench_common::{Bounds, JobState, Point2D};
    use beambench_core::{
        AppSettings, MachineProfile, ObjectData, Project, ProjectObject, ShapeKind,
    };
    use beambench_ruida::{
        RuidaCompilationConfig, RuidaUsbTransport, RuidaVirtualUsbPort,
        compile_ruida_storage_sentinel,
    };

    fn usb_ruida_ctx(bed_w: f64, bed_h: f64) -> (ServiceContext, RuidaVirtualUsbPort) {
        let profile = MachineProfile {
            bed_width_mm: bed_w,
            bed_height_mm: bed_h,
            firmware_type: "ruida".to_string(),
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let port = RuidaVirtualUsbPort::rdc6442s();
        let transport = RuidaUsbTransport::new(port.clone());
        let session = RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string())
            .expect("connect virtual USB Ruida session");
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Ruida(session));
        (ctx, port)
    }

    fn install_rect_project(ctx: &ServiceContext) {
        let mut project = Project::new("Sign Cut");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(25.0, 20.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.0,
                height: 15.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);
    }

    #[test]
    fn send_list_overwrite_and_bottom_up_delete_preserve_other_files() {
        let (ctx, _) = usb_ruida_ctx(500.0, 500.0);
        install_rect_project(&ctx);
        let opts = planning::SessionJobOptions::default();

        // Send 3 persistent files; none auto-start.
        let r1 = send_job(&ctx, "sign1", false, &opts).unwrap();
        assert_eq!(r1.file.name, "SIGN1");
        assert_eq!(r1.file.index, 1);
        assert!(ctx.job.lock().unwrap().is_none());

        let r2 = send_job(&ctx, "cut_2", false, &opts).unwrap();
        assert_eq!(r2.file.name, "CUT_2");
        assert_eq!(r2.file.index, 2);

        let r3 = send_job(&ctx, "logo-3", false, &opts).unwrap();
        assert_eq!(r3.file.name, "LOGO-3");
        assert_eq!(r3.file.index, 3);

        // Duplicate name fails closed unless overwrite == true.
        let dup_err = send_job(&ctx, "SIGN1", false, &opts).unwrap_err();
        assert!(
            dup_err.to_string().contains("[ruida_duplicate_file]"),
            "unexpected duplicate error: {dup_err}"
        );

        // Overwrite replaces the existing file cleanly without duplicating.
        let overwritten = send_job(&ctx, "sign1", true, &opts).unwrap();
        assert_eq!(overwritten.file.name, "SIGN1");
        let listed = list_files(&ctx).unwrap();
        assert_eq!(listed.count, 3);
        assert_eq!(listed.max_files, MAX_CONTROLLER_FILES);
        let names: Vec<_> = listed.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["CUT_2", "LOGO-3", "SIGN1"]);

        // Delete indices 1 ("CUT_2") and 3 ("SIGN1") in ascending input order:
        // backend must sort descending (3, then 1) so "LOGO-3" survives untouched!
        let deleted = delete_files(&ctx, &[1, 3], &listed.directory_id).unwrap();
        assert_eq!(deleted.deleted_indices, vec![3, 1]);
        assert_eq!(deleted.count, 1);
        assert_eq!(deleted.files[0].name, "LOGO-3");
        assert_eq!(deleted.files[0].index, 1);
    }

    #[test]
    fn ephemeral_bb_run_cleanup_never_deletes_persistent_user_files() {
        let (ctx, _) = usb_ruida_ctx(500.0, 500.0);
        install_rect_project(&ctx);
        let opts = planning::SessionJobOptions::default();

        // Store two persistent files, including one starting with "BB" to prove
        // isolation relies on runtime ownership, not a naive prefix wipe.
        send_job(&ctx, "MYJOB", false, &opts).unwrap();
        send_job(&ctx, "BBUSER", false, &opts).unwrap();
        assert_eq!(list_files(&ctx).unwrap().count, 2);

        // Start and cancel an ephemeral BB* job via start_job.
        let started = start_job(&ctx).unwrap();
        assert_eq!(started.state, JobState::Preparing);
        while tick_job(&ctx).unwrap().unwrap().state == JobState::Preparing {}
        cancel_job(&ctx).unwrap();

        // Both persistent files must remain intact; ephemeral BB* slot is gone.
        let listed = list_files(&ctx).unwrap();
        let names: Vec<_> = listed.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["MYJOB", "BBUSER"]);
    }

    #[test]
    fn running_stored_file_tracks_lifecycle_without_deleting_it_on_cancel() {
        let (ctx, _) = usb_ruida_ctx(500.0, 500.0);
        install_rect_project(&ctx);
        let opts = planning::SessionJobOptions::default();

        let sent = send_job(&ctx, "KEEPME", false, &opts).unwrap();
        let stale = list_files(&ctx).unwrap().directory_id;
        send_job(&ctx, "KEEPME", true, &opts).unwrap();
        assert!(run_file(&ctx, sent.file.index, &stale).is_err());
        assert!(delete_files(&ctx, &[1], &stale).is_err());
        let id = list_files(&ctx).unwrap().directory_id;
        let progress = run_file(&ctx, sent.file.index, &id).unwrap();
        assert_eq!(progress.state, JobState::Running);

        // Listing/deleting while a job is active is rejected.
        assert!(list_files(&ctx).is_err());
        assert!(delete_files(&ctx, &[sent.file.index], &id).is_err());

        // Cancel the running stored file; it must stay in controller flash!
        cancel_job(&ctx).unwrap();
        let listed = list_files(&ctx).unwrap();
        assert_eq!(listed.count, 1);
        assert_eq!(listed.files[0].name, "KEEPME");
    }

    #[test]
    fn upload_rd_bytes_validates_header_checksum_and_bed_bounds() {
        let (ctx, _) = usb_ruida_ctx(100.0, 100.0);
        let sentinel = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();

        // Valid swizzled .rd uploads cleanly without starting.
        let uploaded = upload_rd_bytes(&ctx, &sentinel.rd_file_bytes, "SENT_1", false).unwrap();
        assert_eq!(uploaded.file.name, "SENT_1");
        assert!(ctx.job.lock().unwrap().is_none());
        assert_eq!(list_files(&ctx).unwrap().count, 1);

        // Bogus non-RD text payload is rejected before touching the controller.
        let bogus_err =
            upload_rd_bytes(&ctx, b"G0 X10 Y10\nM3 S100\n", "BOGUS", false).unwrap_err();
        assert!(
            bogus_err.to_string().contains("Invalid Ruida .rd file"),
            "unexpected bogus error: {bogus_err}"
        );

        // Corrupted checksum byte inside valid .rd is rejected.
        let mut corrupt = sentinel.rd_file_bytes.clone();
        corrupt[0] ^= 0x04;
        assert!(upload_rd_bytes(&ctx, &corrupt, "CORRUPT", false).is_err());

        // .rd whose bounds exceed a tiny 1x1 mm bed is rejected fail-closed.
        let (small_ctx, _) = usb_ruida_ctx(1.0, 1.0);
        let bounds_err =
            upload_rd_bytes(&small_ctx, &sentinel.rd_file_bytes, "BIGJOB", false).unwrap_err();
        assert!(
            bounds_err.to_string().contains("exceed"),
            "unexpected bounds error: {bounds_err}"
        );
        assert!(list_files(&small_ctx).unwrap().files.is_empty());
    }

    #[test]
    fn disconnected_session_fails_closed_for_all_ruida_file_ops() {
        let ctx = ServiceContext::default();
        assert!(list_files(&ctx).is_err());
        assert!(send_job(&ctx, "TEST", false, &planning::SessionJobOptions::default()).is_err());
        assert!(run_file(&ctx, 1, "").is_err());
        assert!(delete_files(&ctx, &[1], "").is_err());
        assert!(upload_rd_bytes(&ctx, b"0123456789abcdef", "TEST", false).is_err());
    }
}
