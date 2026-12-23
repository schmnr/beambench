use super::{BslWorkLight, Ordering, SessionState, WaitOwner, sdk};
use crate::context::{PendingBslFocusFrame, ServiceContext};
use crate::error::{ServiceError, ServiceResult};
use crate::focus::{Capture, FocusMethod, converge};
use crate::ops::camera::bsl_height::compact::{PilotCheck, check_pilots};
use crate::ops::{
    camera::{bsl_height, bsl_lens::FACTORY_CAMERA},
    machine::active_profile,
};
use crate::runtime::MachineSessionHandle;
use beambench_core::{
    MachineProfile, MachineProfileId,
    galvo::{BslFocusDistance, GalvoSourceKind},
};
use beambench_galvo::bsl::native::{LARGEST_LIFT_STEP, MAX_AUTOFOCUS_PULSES, SMALLEST_LIFT_MOVE};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) const STOPPED: &str = "The focus measurement was stopped.";

/// The name a camera's focus files are stored under: the part of its id after
/// the prefix. That is a number on Windows and a short name on macOS.
fn focus_key(camera: &str) -> Option<String> {
    let key = camera.strip_prefix("camera-native:")?;
    if let Ok(index) = key.parse::<u32>() {
        return Some(index.to_string());
    }
    ((1..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| key.to_owned())
}

type WindowFrame = Result<Vec<u8>, String>;

/// Ask the window for one fresh image in the height table's native sensor
/// mode. On macOS the window owns the camera, so the image comes from there.
fn request_window_frame(
    ctx: &ServiceContext,
    camera: &str,
) -> (String, mpsc::Receiver<WindowFrame>) {
    let request_id = Uuid::new_v4().to_string();
    let (tx, rx) = mpsc::sync_channel(1);
    // Only one autofocus runs at a time, so an older request is a stale one.
    *ctx.pending_bsl_focus_frame
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(PendingBslFocusFrame {
        request_id: request_id.clone(),
        tx,
    });
    ctx.emit_event(
        "bsl.focus_frame.requested",
        json!({ "request_id": request_id, "camera_id": camera }),
    );
    (request_id, rx)
}

fn abandon_window_frame(ctx: &ServiceContext, request_id: &str) {
    let mut pending = ctx
        .pending_bsl_focus_frame
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if pending
        .as_ref()
        .is_some_and(|request| request.request_id == request_id)
    {
        *pending = None;
    }
}

/// The window's answer to a focus image request: the encoded image, or why
/// it has none.
pub fn complete_focus_frame(
    ctx: &ServiceContext,
    request_id: &str,
    frame: WindowFrame,
) -> ServiceResult<()> {
    const MAX_BYTES: usize = 64 * 1024 * 1024;
    let request = {
        let mut pending = ctx
            .pending_bsl_focus_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match pending.take() {
            Some(request) if request.request_id == request_id => request,
            other => {
                *pending = other;
                return Err(ServiceError::not_found("No focus image is awaited."));
            }
        }
    };
    let frame = frame.and_then(|bytes| {
        if bytes.len() > MAX_BYTES {
            Err("Invalid camera frame: too large.".into())
        } else {
            Ok(bytes)
        }
    });
    let _ = request.tx.try_send(frame);
    Ok(())
}

/// One fresh image from the laser's camera in its native sensor mode. With
/// `window_camera` the window takes it, as on macOS.
pub(super) fn fresh_frame(
    ctx: &ServiceContext,
    camera: &str,
    window_camera: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<image::RgbImage, String> {
    if window_camera {
        let (request, rx) = request_window_frame(ctx, camera);
        let png =
            await_frame(&rx, cancelled).inspect_err(|_| abandon_window_frame(ctx, &request))?;
        image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map(|im| im.into_rgb8())
            .map_err(|e| format!("Invalid camera frame: {e}"))
    } else {
        // Camera access can block in Windows. This thread owns no controller and
        // cannot move it if Stop or disconnect occurs while waiting for a frame.
        let (tx, rx) = mpsc::sync_channel(1);
        let id = camera.to_owned();
        std::thread::spawn(move || {
            let _ = tx.send(beambench_camera::capture_bsl_focus_image(&id));
        });
        await_frame(&rx, cancelled)
    }
}

/// Wait for the focus image without holding the controller, so Stop and
/// disconnect are honoured while the camera is slow.
fn await_frame<T>(
    rx: &mpsc::Receiver<Result<T, String>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<T, String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if cancelled() {
            return Err(STOPPED.into());
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(frame) => return frame,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
            _ => return Err("Timed out reading the focus camera.".into()),
        }
    }
}

// Each reference is captured on this machine with one source in focus.
// Working in differences cancels the offset between raw camera rows and the factory software's height readout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Calibration {
    controller_port: String,
    // Legacy files had only a port. The native identity uses the USB serial
    // when present and a port-specific fallback otherwise.
    #[serde(default)]
    controller_fingerprint: Option<String>,
    table_sha256: String,
    height_increases_up: bool,
    /// The row of the plain blue spot at focus, for each source that has one.
    #[serde(default)]
    source_rows_px: BTreeMap<String, f64>,
    /// The overlapping pilots at focus, for each source that has them.
    #[serde(default)]
    compact_pilots: BTreeMap<String, bsl_height::compact::CompactReference>,
    /// Capture backend for an explicitly paired source. Never reuse a row
    /// measured with a different camera pipeline.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    paired_sources: BTreeMap<String, String>,
}

impl Calibration {
    fn sources(&self) -> Vec<String> {
        let mut sources: Vec<String> = self
            .source_rows_px
            .keys()
            .chain(self.compact_pilots.keys())
            .cloned()
            .collect();
        sources.sort();
        sources.dedup();
        sources
    }
}

/// Available factory targets or saved camera references for the active laser.
#[derive(Debug, PartialEq, Serialize)]
pub struct FocusReferenceStatus {
    /// Beam Bench has this laser's height table.
    pub height_table: bool,
    pub local_height: bool,
    pub separate_diode_focus: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imported_distance_mm: Option<f64>,
    /// Present on factory-mode profiles. Empty means blocked, never try a stale save.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factory_sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub saved_heights_mm: BTreeMap<String, f64>,
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_controller: Option<String>,
    pub controller_mismatch: bool,
}

#[derive(Debug, Serialize)]
pub struct FocusResult {
    pub moves: u32,
    pub travel_mm: f64,
    pub residual_mm: f64,
    pub test_reference: bool,
    pub pilot_check: PilotCheck,
}

/// The active flat galvo profile, its lift and its camera.
struct Setup {
    profile: MachineProfile,
    tolerance_mm: f64,
    axis: u8,
    half_mm: i32,
    camera: String,

    files: Files,
}

/// Where one camera's focus reference and its height table are kept.
struct Files {
    reference: PathBuf,
    table: PathBuf,
}

fn safe_migrate_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if dst.exists() {
        return Ok(());
    }
    let staged = dst.with_extension("migrate.tmp");
    std::fs::copy(src, &staged)?;
    if let Err(err) = std::fs::rename(&staged, dst) {
        let _ = std::fs::remove_file(&staged);
        return Err(err);
    }
    if let Err(err) = std::fs::remove_file(src) {
        tracing::warn!(
            src = %src.display(),
            dst = %dst.display(),
            error = %err,
            "Migrated legacy BSL autofocus file, but failed to remove old copy",
        );
    }
    Ok(())
}

fn find_unique_legacy_focus_key(
    dir: &Path,
    canonical_key: &str,
    allow_numeric_factory_migration: bool,
) -> Option<String> {
    let (vid, pid) = beambench_camera::extract_canonical_usb_vid_pid(canonical_key)?;
    let entries = std::fs::read_dir(dir).ok()?;
    let mut macos_matches = Vec::new();
    let mut numeric_matches = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(candidate) = name
            .strip_prefix("g3-")
            .and_then(|rest| rest.strip_suffix("-focus.json"))
        else {
            continue;
        };
        if candidate == canonical_key || candidate.is_empty() {
            continue;
        }
        if beambench_camera::extract_macos_legacy_uvc_vid_pid(candidate) == Some((vid, pid)) {
            macos_matches.push(candidate.to_owned());
        } else if allow_numeric_factory_migration && candidate.bytes().all(|b| b.is_ascii_digit()) {
            numeric_matches.push(candidate.to_owned());
        }
    }
    if macos_matches.len() == 1 {
        Some(macos_matches.swap_remove(0))
    } else if macos_matches.is_empty() && numeric_matches.len() == 1 {
        Some(numeric_matches.swap_remove(0))
    } else {
        None
    }
}

fn resolve_focus_files_in_dir(
    dir: &Path,
    key: &str,
    allow_numeric_factory_migration: bool,
) -> Files {
    let reference = dir.join(format!("g3-{key}-focus.json"));
    let table = dir.join(format!("g3-{key}-height.cfg"));
    if !reference.exists()
        && dir.is_dir()
        && let Some(legacy_key) =
            find_unique_legacy_focus_key(dir, key, allow_numeric_factory_migration)
    {
        let legacy_ref = dir.join(format!("g3-{legacy_key}-focus.json"));
        let legacy_table = dir.join(format!("g3-{legacy_key}-height.cfg"));
        let table_ok = if legacy_table.exists() {
            safe_migrate_file(&legacy_table, &table)
        } else {
            Ok(())
        };
        match table_ok.and_then(|()| safe_migrate_file(&legacy_ref, &reference)) {
            Ok(()) => {
                tracing::info!(
                    from = %legacy_key,
                    to = %key,
                    "Migrated legacy BSL autofocus reference files to canonical camera key",
                );
            }
            Err(err) => {
                tracing::warn!(
                    from = %legacy_key,
                    to = %key,
                    error = %err,
                    "Failed to migrate legacy BSL autofocus reference files",
                );
            }
        }
    }
    Files { reference, table }
}

fn files(profile: &MachineProfile) -> ServiceResult<Files> {
    let camera = profile.selected_camera_id.as_deref().unwrap_or("");
    let key = focus_key(camera)
        .ok_or_else(|| ServiceError::invalid_state("Select the laser's own camera first."))?;
    let dir = crate::persist::config_dir()
        .ok_or_else(|| ServiceError::invalid_state("Missing configuration directory."))?
        .join("camera-calibrations")
        .join(profile.id.to_string());
    let is_factory_camera = profile.selected_camera_name.as_deref() == Some(FACTORY_CAMERA);
    Ok(resolve_focus_files_in_dir(&dir, &key, is_factory_camera))
}

/// Snapshot before scheduling a blocking camera operation. A stop, reconnect,
/// or profile change invalidates it even while it is waiting to start.
pub struct FocusRequest {
    generation: u64,
    epoch: u64,
    profile: MachineProfile,
}

impl FocusRequest {
    pub fn capture(ctx: &ServiceContext) -> ServiceResult<Self> {
        Self::capture_with_reconcile(ctx, |ctx| {
            let _ = crate::ops::camera::reconcile_active_profile_camera(ctx);
        })
    }

    fn capture_with_reconcile(
        ctx: &ServiceContext,
        reconcile: impl FnOnce(&ServiceContext),
    ) -> ServiceResult<Self> {
        let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
        let epoch = ctx.session_epoch.load(Ordering::Acquire);
        reconcile(ctx);
        if ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
        {
            return Err(ServiceError::invalid_state(STOPPED));
        }
        Ok(Self {
            generation,
            epoch,
            profile: active_profile(ctx)?,
        })
    }
}

fn setup(ctx: &ServiceContext, source: &str, profile: MachineProfile) -> ServiceResult<Setup> {
    let FocusMethod::SavedCameraHeight {
        axis,
        half_mm_pulses: half_mm,
        tolerance_mm,
    } = FocusMethod::for_profile(&profile)
    else {
        return Err(ServiceError::invalid_state(
            "Select a flat galvo profile with a calibrated lift.",
        ));
    };
    if !profile
        .galvo
        .as_ref()
        .is_some_and(|g| g.sources.iter().any(|s| s.id == source))
    {
        return Err(ServiceError::invalid_state(
            "Select a focus source on this laser.",
        ));
    }
    let files = files(&profile)?;
    let camera = profile.selected_camera_id.clone().unwrap_or_default();
    // Where the window takes the image, check here that it is the camera the
    // height table belongs to. Elsewhere the capture itself checks.
    let window_camera = cfg!(target_os = "macos");
    if window_camera
        && crate::ops::camera::ensure_device(ctx, &camera)?.display_name != FACTORY_CAMERA
    {
        return Err(ServiceError::invalid_state(
            "Select the laser's factory camera to measure focus.",
        ));
    }
    Ok(Setup {
        profile,
        tolerance_mm,
        axis,
        half_mm,
        camera,
        files,
    })
}

/// A height table that reads as one, as text.
fn checked_table(bytes: Vec<u8>) -> ServiceResult<String> {
    let table = String::from_utf8(bytes).map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    bsl_height::check_table(&table).map_err(ServiceError::invalid_input)?;
    Ok(table)
}

#[derive(PartialEq, Debug)]
enum ControllerMatch {
    Same,
    Confirm,
    Different,
}

impl Calibration {
    fn controller(&self, port: &str, fingerprint: &str) -> ControllerMatch {
        if self.controller_port.trim().is_empty()
            || port.trim().is_empty()
            || fingerprint.is_empty()
        {
            return ControllerMatch::Different;
        }
        if let Some(saved) = &self.controller_fingerprint {
            if saved == fingerprint {
                return ControllerMatch::Same;
            }
            // Only a port-derived identity can be rebound by the owner.
            if *saved
                != format!(
                    "{:x}",
                    Sha256::digest(format!("usb port {}", self.controller_port))
                )
            {
                return ControllerMatch::Different;
            }
        }
        if self.controller_port == port && self.controller_fingerprint.is_none() {
            ControllerMatch::Same
        } else {
            ControllerMatch::Confirm
        }
    }
}

fn require_single_controller(port: &str) -> ServiceResult<()> {
    let boards = beambench_galvo::usb_identity::list_galvo_usb_identities()
        .map_err(ServiceError::machine)?;
    single_controller(port, &boards)
}

fn single_controller(
    port: &str,
    boards: &[beambench_galvo::usb_identity::GalvoUsbIdentity],
) -> ServiceResult<()> {
    let mut bsl = boards.iter().filter(|board| board.is_bsl_board());
    if bsl.next().is_some_and(|board| board.port_path() == port) && bsl.next().is_none() {
        Ok(())
    } else {
        Err(ServiceError::invalid_state(
            "Connect only the selected laser to verify focus.",
        ))
    }
}

mod approach;
mod capture;
pub(crate) mod height;
mod images;
#[cfg(target_os = "macos")]
mod mac_camera;
use capture::{FocusCapture, PilotFrame};

/// Keep the user's LED setting intact while acquiring focus images. The
/// guard borrows the run so restoration happens before releasing the board.
struct PausedLight<F: Fn(BslWorkLight) -> Result<(), String>> {
    restore: Option<BslWorkLight>,
    switch: F,
}

impl<F: Fn(BslWorkLight) -> Result<(), String>> PausedLight<F> {
    fn new(level: Option<BslWorkLight>, switch: F) -> Result<Self, String> {
        let guard = Self {
            restore: level.filter(|l| *l != BslWorkLight::Off),
            switch,
        };
        if guard.restore.is_some() {
            (guard.switch)(BslWorkLight::Off)?;
        }
        Ok(guard)
    }
}

impl<F: Fn(BslWorkLight) -> Result<(), String>> Drop for PausedLight<F> {
    fn drop(&mut self) {
        if let Some(level) = self.restore
            && let Err(error) = (self.switch)(level)
        {
            tracing::warn!(%error, "Could not restore the camera work light after focus");
        }
    }
}

/// The idle laser, held for one focus run. Stop and disconnect end the run.
struct Run<'a> {
    work_light: Option<BslWorkLight>,
    guard: beambench_galvo::bsl::cover::FocusGuard,
    ctx: &'a ServiceContext,
    setup: &'a Setup,
    port: String,
    generation: u64,
    epoch: u64,
    requests: mpsc::Receiver<()>,
    stopped: Cell<bool>,
    capture: FocusCapture,
    /// Dropping this gives the laser back.
    _release: mpsc::Sender<()>,
}

impl<'a> Run<'a> {
    /// Take the connected laser while it is idle. Check the actual controller
    /// before any centering or lift movement.
    fn claim(
        ctx: &'a ServiceContext,
        setup: &'a Setup,
        plan: Option<&FocusPlan>,
        generation: u64,
        epoch: u64,
    ) -> ServiceResult<Self> {
        let grids = super::centering_grids(&setup.profile)?;
        let grid = grids.framing()?;
        let busy = || ServiceError::busy("The laser must be idle to measure focus.");
        let job = ctx.job.try_lock().map_err(|_| busy())?;
        if job.is_some()
            || ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
            || active_profile(ctx)? != setup.profile
        {
            return Err(ServiceError::invalid_state(STOPPED));
        }
        let (cancel, requests) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let mut session_lock = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The laser is busy."))?;
        let Some(MachineSessionHandle::Bsl(board)) = session_lock.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect the laser before measuring focus.",
            ));
        };
        board.reap_wait();
        if board.wait.is_none() && board.state().0 != SessionState::Ready {
            // A run that just ended leaves the board state unread until the next poll.
            board.poll().map_err(ServiceError::machine)?;
        }
        if board.state().0 != SessionState::Ready
            || board.marking_started
            || board.wait.is_some()
            || !board.can_run_job()
            || board.other_machine
        {
            return Err(ServiceError::invalid_state(
                "The laser must be ready and idle to measure focus.",
            ));
        }
        let guard = board.focus_preflight(&setup.profile)?;
        if let Some(PlanOrigin::Saved(saved)) = plan.map(|p| &p.origin) {
            if saved.controller(&board.port_path, guard.controller_fingerprint())
                != ControllerMatch::Same
            {
                return Err(ServiceError::invalid_state(
                    "The saved focus position is not linked to this controller. Check the Focus card.",
                ));
            }
            if saved.controller_port != board.port_path {
                require_single_controller(&board.port_path)?;
            }
        }
        board.board = None;
        board.cover_trial = None;
        board.previous_inputs = None;
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: None,
            busy: Arc::new(AtomicBool::new(true)),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        let run = Self {
            work_light: board.work_light,
            guard,
            ctx,
            epoch,
            setup,
            port: board.port_path.clone(),
            generation,
            requests,
            stopped: Cell::new(false),
            capture: FocusCapture::default(),
            _release: release,
        };
        // Reserve the same controller through centering, capture and any lift
        // adjustments. Stop must still be able to signal the reservation.
        drop(session_lock);
        drop(job);
        if let Some(FocusPlan {
            table,
            target,
            origin: PlanOrigin::Imported(kind),
            ..
        }) = plan
        {
            // Reserve this connection before reading. Stop and profile changes
            // during verification must abort before even centering the mirrors.
            run.check().map_err(ServiceError::machine)?;
            require_single_controller(&run.port)?;
            let files =
                beambench_galvo::bsl::native::read_focus_files(&run.port, &run.guard, &|| {
                    run.cancelled()
                })
                .map_err(ServiceError::machine)?;
            verify_factory_files(&files, table, *target, *kind)
                .map_err(ServiceError::invalid_state)?;
        }
        run.prepare(|run| {
            sdk::center_mirrors_at(&run.port, grid, &run.guard, &|| run.cancelled()).map(|_| ())
        })
    }

    /// Return the reservation to the measurement loop only after a successful
    /// center command and a second check for Stop, disconnect or profile edits.
    fn prepare(self, center: impl FnOnce(&Self) -> Result<(), String>) -> ServiceResult<Self> {
        self.check().map_err(ServiceError::machine)?;
        center(&self).map_err(ServiceError::machine)?;
        self.check().map_err(ServiceError::machine)?;
        Ok(self)
    }

    fn cancelled(&self) -> bool {
        if !matches!(self.requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            self.stopped.set(true);
        }
        self.stopped.get()
            || self.ctx.emergency_stop_generation.load(Ordering::Acquire) != self.generation
            || self.ctx.session_epoch.load(Ordering::Acquire) != self.epoch
            || self.ctx.shutting_down.load(Ordering::Acquire)
    }

    fn check(&self) -> Result<(), String> {
        if self.cancelled() {
            return Err(STOPPED.into());
        }
        let profile = &self.setup.profile;
        let current = active_profile(self.ctx).map_err(String::from)?;
        if current.id != profile.id
            || current.firmware_type != profile.firmware_type
            || current.selected_camera_id != profile.selected_camera_id
            || current.galvo != profile.galvo
            || current.rotary_enabled
        {
            return Err("The galvo profile changed during the focus measurement.".into());
        }
        Ok(())
    }

    fn sample_axes(&self) -> Result<[u32; 2], String> {
        let reading = sdk::read_axis_counters(Some(&self.port), Some(self.setup.axis))?;
        if reading.axes.iter().any(|a| !a.stopped) {
            return Err("Axis movement during focus measurement.".into());
        }
        Ok([reading.axes[0].position_word, reading.axes[1].position_word])
    }

    fn pilot_outputs(&self) -> Result<u32, String> {
        let ports = sdk::read_idle_ports_at(&self.port)?;
        Ok(ports.output_mask)
    }

    fn pause_light(&self) -> ServiceResult<impl Drop + '_> {
        self.check().map_err(ServiceError::machine)?;
        PausedLight::new(self.work_light, |level| {
            // Never switch a replacement connection or issue commands after
            // an emergency stop. An ordinary cancelled capture can clean up.
            if self.ctx.session_epoch.load(Ordering::Acquire) != self.epoch
                || self.ctx.emergency_stop_generation.load(Ordering::Acquire) != self.generation
                || self.ctx.shutting_down.load(Ordering::Acquire)
            {
                return Err(STOPPED.into());
            }
            super::work_light::set_bsl_work_light_at(&self.port, level)
        })
        .map_err(ServiceError::machine)
    }

    fn prepare_pair(&self) -> ServiceResult<()> {
        // Open and settle the stream while both pilots are still on.
        self.still_frame(PilotFrame::Both)
            .map_err(ServiceError::machine)?;
        Ok(())
    }

    fn pilot_pair(
        &self,
        table: &str,
        expected: Option<[u32; 2]>,
        background: &mut Option<PilotBackground>,
        trace: &FocusTrace,
        started: Instant,
    ) -> Result<(bsl_height::difference::Reading, image::RgbImage, [u32; 2]), String> {
        let axis = usize::from(self.setup.axis);
        self.check()?;
        let start = self.sample_axes()?;
        if expected.is_some_and(|prev| prev != start) {
            return Err("Position changed between pilot pairs.".into());
        }
        let initial = self.pilot_outputs()?;
        if initial & 1 == 0 {
            return Err("Blue pilot not active before focus capture.".into());
        }
        let reuse = background.as_ref().is_some_and(|(axes, mask, when, n, _)| {
            *axes == start && *mask == initial && when.elapsed() < Duration::from_secs(4) && *n < 5
        });
        if !reuse {
            let (off, a) = verified_red_frame(
                initial,
                || {
                    // Recheck the stream with both pilots on. Never use this
                    // frame for detection or continue at a new position.
                    let (_, axes) = self.still_frame(PilotFrame::Both)?;
                    if axes != start || self.pilot_outputs()? != initial {
                        return Err("Machine changed while preparing the focus camera.".into());
                    }
                    self.check()
                },
                |enabled| {
                    if !enabled {
                        self.check()?;
                    }
                    let mask = sdk::set_focus_pilot_at(&self.port, &self.guard, enabled)?;
                    let event = if enabled {
                        "pilot_restored"
                    } else {
                        "pilot_off"
                    };
                    trace.add(json!({"event":event,"outputs":mask,"counter":start[axis],"ms":started.elapsed().as_millis()}));
                    Ok(mask)
                },
                || {
                    let image = self.still_frame(PilotFrame::RedOnly)?;
                    if image.1 != start {
                        return Err("Position changed before the red focus image.".into());
                    }
                    let held = self.pilot_outputs()?;
                    trace.add(json!({"event":"red_frame","outputs":held,"ms":started.elapsed().as_millis()}));
                    Ok((image, held))
                },
            )?;
            *background = Some((a, initial, Instant::now(), 0, off));
        }
        let (a, _, _, uses, off) = background.as_mut().ok_or("Missing red pilot frame")?;
        *uses += 1;
        let a = *a;
        if reuse {
            trace.add(
                json!({"event":"repeat_blue","counter":a[axis],"ms":started.elapsed().as_millis()}),
            );
        }
        self.check()?;

        let (on, b) = self.still_frame(PilotFrame::Both)?;
        if start != a || a != b || self.pilot_outputs()? != initial {
            return Err("Machine changed during pilot capture.".into());
        }
        trace.pair(off, &on, a[axis], reuse);
        let spot = bsl_height::difference::observe(table, off, &on)?;
        Ok((spot, on, a))
    }

    /// One fresh image, with the lift at the same rest position before and
    /// after it. Returns that position too.
    fn still_frame(&self, kind: PilotFrame) -> Result<(image::RgbImage, [u32; 2]), String> {
        self.check()?;
        let before = self
            .sample_axes()
            .map_err(|e| format!("Reading axes before the focus image: {e}"))?;
        let frame = self
            .capture
            .read(self.ctx, self.setup, kind, &|| self.cancelled())?;
        self.check()?;
        if self
            .sample_axes()
            .map_err(|e| format!("Checking the axes after the focus image: {e}"))?
            != before
        {
            return Err("The lift moved while capturing the focus image.".into());
        }
        // Paired captures check the input with the pilot readbacks.
        // A single-image focus save has no such output transaction.
        if matches!(kind, PilotFrame::Normal) {
            self.pilot_outputs()?;
        }
        Ok((frame, before))
    }
}

/// The blue pilot can come back on during a slow camera read. Discard
/// that frame and retry once with a warm stream, only if the original
/// outputs were restored exactly. Never retry motion or a camera error.
fn verified_red_frame<T>(
    initial: u32,
    mut prepare: impl FnMut() -> Result<(), String>,
    mut set_pilot: impl FnMut(bool) -> Result<u32, String>,
    mut read: impl FnMut() -> Result<(T, u32), String>,
) -> Result<T, String> {
    for attempt in 0..2 {
        if attempt != 0 {
            prepare()?;
        }
        let low = set_pilot(false)?;
        let capture = if low == initial & !1 {
            read()
        } else {
            Err("Outputs changed before pilot capture.".into())
        };
        // Restore only the pilot bit, even on Stop or a failed capture.
        let restored = set_pilot(true).map_err(|restore| match &capture {
            Ok(_) => restore,
            Err(reason) => format!("{reason} Restoring the pilot failed: {restore}"),
        })?;
        if restored != initial {
            return Err("Outputs changed during pilot capture.".into());
        }
        let (frame, held) = capture?;
        if held == low {
            return Ok(frame);
        }
        if held != initial {
            return Err("Outputs changed during pilot capture.".into());
        }
    }
    Err("The blue pilot came back on during focus measurement. Try again.".into())
}

// Cache only the red background at one unchanged position, for at most
// five fresh combined frames. Calibration always captures independent pairs.
type PilotBackground = ([u32; 2], u32, Instant, u8, image::RgbImage);

/// Only a verified factory target can use the entire calibrated span.
/// A saved reference retains the smaller per-step feedback limit.
fn max_lift_step_mm(half_mm: i32, factory_range: Option<[f64; 2]>) -> Result<f64, String> {
    let pitch = 2. * f64::from(half_mm.unsigned_abs());
    let limit = match factory_range {
        Some([lo, hi]) => hi - lo,
        None => (f64::from(LARGEST_LIFT_STEP) / pitch).min(2.),
    };
    if pitch == 0.
        || !limit.is_finite()
        || limit <= 0.
        || limit * pitch > f64::from(MAX_AUTOFOCUS_PULSES)
    {
        return Err("Invalid calibrated focus travel.".into());
    }
    Ok(limit)
}

fn lift_pulses(half_mm: i32, delta_mm: f64, limit_mm: f64) -> Result<i32, String> {
    let pulses = (delta_mm * 2. * f64::from(half_mm)).round();
    if !(0. ..=limit_mm).contains(&delta_mm.abs())
        || !(0. ..=f64::from(MAX_AUTOFOCUS_PULSES)).contains(&pulses.abs())
    {
        return Err("The focus correction is outside the lift's supported step range.".into());
    }
    let pulses = pulses as i32;
    if pulses.unsigned_abs() < SMALLEST_LIFT_MOVE {
        return Err(
            "The correction is smaller than this lift can move. Finish focusing manually.".into(),
        );
    }
    Ok(pulses)
}

fn supports_paired_focus(profile: &MachineProfile, source: &str) -> bool {
    profile.focus_step_pulses_per_mm().is_some()
        && profile.galvo.as_ref().is_some_and(|g| {
            g.sources
                .iter()
                .any(|s| s.id == source && s.kind == beambench_core::galvo::GalvoSourceKind::Fiber)
        })
}

fn paired_backend(setup: &Setup, source: &str) -> ServiceResult<&'static str> {
    if !supports_paired_focus(&setup.profile, source) {
        return Err(ServiceError::invalid_state(
            "Paired focus requires the calibrated G3 fiber profile.",
        ));
    }
    match std::env::consts::OS {
        "windows" => Ok("windows-mf-v1"),
        "macos" => Ok("macos-uvc-v2"),
        _ => Err(ServiceError::invalid_state(
            "Paired focus is unavailable on this platform.",
        )),
    }
}

const NOTHING_SAVED: &str = "No focus position is saved for this laser yet. Focus it once, then use Save focus position on the Focus card.";

// Collect opt-in numeric diagnostics in memory so
// disk access never intervenes between a motion check and its command.
#[derive(Default)]
struct FocusTrace {
    events: std::cell::RefCell<Vec<serde_json::Value>>,
    images: std::cell::RefCell<Option<images::Recorder>>,
}

impl FocusTrace {
    fn for_run() -> Self {
        let trace = Self::default();
        if std::env::var("BEAMBENCH_FOCUS_IMAGES").as_deref() == Ok("1")
            && let Some(dir) = crate::persist::data_dir()
        {
            match images::Recorder::start(dir) {
                Ok(writer) => *trace.images.borrow_mut() = Some(writer),
                Err(err) => {
                    eprintln!("Failed to start local focus images: {err}");
                }
            };
        }
        trace
    }

    fn pair(&self, red: &image::RgbImage, both: &image::RgbImage, counter: u32, reused: bool) {
        if let Some(writer) = self.images.borrow_mut().as_mut() {
            let (pair, skipped) = writer.capture(red, both);
            if let Some(number) = skipped {
                self.add(json!({"event":"images_skipped","pair":number}));
            }
            self.add(json!({"event":"images","pair":pair,"counter":counter,"reused_red":reused}));
        }
    }

    fn add(&self, event: serde_json::Value) {
        self.events.borrow_mut().push(event);
    }

    fn finish(&self) {
        let enabled =
            self.images.borrow().is_some() || std::env::var_os("BEAMBENCH_FOCUS_TRACE").is_some();
        if enabled
            && let Some(dir) = crate::persist::data_dir()
            && let Err(err) = self.write(&dir)
        {
            eprintln!("Failed to write the local focus trace: {err}");
        }
    }

    fn write(&self, dir: &Path) -> std::io::Result<()> {
        let mut id = Uuid::new_v4();
        if let Some(writer) = self.images.take() {
            id = writer.id;
            if let Err(err) = writer.finish() {
                eprintln!("Failed to save local focus images: {err}");
                self.add(json!({"event":"image_error","reason":err.to_string()}));
            }
        }
        let dir = dir.join("focus-traces");
        std::fs::create_dir_all(&dir)?;
        let file = std::fs::File::create_new(dir.join(format!("{id}.json")))?;
        serde_json::to_writer_pretty(file, &*self.events.borrow())?;
        Ok(())
    }
}

const IMPORT_AGAIN: &str = "The focus parameters changed or could not be verified. Reconnect the laser to read them again.";
const TABLE_MISSING: &str = "[focus_table_missing] Run galvo setup to import the height table.";
const SETUP_REQUIRED: &str = "[focus_setup_required] Complete galvo setup for this profile.";
const ROTARY: &str = "[focus_rotary] Turn off rotary mode before using autofocus.";
const MULTIPLE: &str = "[focus_multiple] Connect only the selected laser to verify focus.";
const TABLE_MISMATCH: &str = "[focus_table_mismatch] The laser's height table does not match this profile. Check the selected laser.";
const READ_FAILED: &str =
    "Could not read focus parameters. Check the USB connection and make sure the laser is idle.";
/// Not a failure. The card asks again by itself while it gets this answer.
const STARTING: &str = "[focus_starting] The laser is still starting up.";
/// After this long without an answer the laser is not just starting.
const STARTUP_LIMIT: Duration = Duration::from_secs(180);
const INVALID_FOCUS: &str =
    "[focus_invalid_distance] The controller has no valid focus distance for this height table.";

/// Only the open USB session owns this result. Never install a new profile or
/// rewrite the camera calibration as a side effect of a connection.
pub(super) struct SessionFocus {
    profile_id: MachineProfileId,
    result: Result<LiveFocus, &'static str>,
}

impl SessionFocus {
    fn on_connect(
        profile_id: MachineProfileId,
        result: Result<LiveFocus, &'static str>,
    ) -> Option<Self> {
        // Defer recovery to the first card request. Only then is the session
        // registered and stoppable. Later reads cache even a terminal failure.
        match result {
            Err(READ_FAILED | STARTING) => None,
            result => Some(Self { profile_id, result }),
        }
    }
}

#[derive(Clone)]
struct LiveFocus {
    distance: BslFocusDistance,
    diode_supported: bool,
}

impl super::BslStatusSession {
    pub(crate) fn invalidate_focus(&mut self) {
        self.focus_read = None;
        self.focus_revision = self.focus_revision.wrapping_add(1);
    }

    fn parameter_guard(
        &self,
        profile: &MachineProfile,
    ) -> Result<beambench_galvo::bsl::cover::FocusGuard, &'static str> {
        if profile.rotary_enabled {
            return Err(ROTARY);
        }
        if !self.can_run_job()
            || self.other_machine
            || !matches!(
                FocusMethod::for_profile(profile),
                FocusMethod::SavedCameraHeight { .. }
            )
        {
            return Err(SETUP_REQUIRED);
        }
        self.focus_preflight(profile).map_err(|_| READ_FAILED)
    }

    pub(crate) fn read_focus_on_connect(&mut self, ctx: &ServiceContext, profile: &MachineProfile) {
        if !factory_mode(profile) || self.state().0 != SessionState::Ready {
            return;
        }
        let result = self.parameter_guard(profile).and_then(|guard| {
            self.focus_files_ready(ctx, beambench_galvo::bsl::native::answers_file_requests)?;
            read_focus_parameters(ctx, &self.port_path, &guard, profile.id, &|| false)
        });
        self.focus_read = SessionFocus::on_connect(profile.id, result);
    }

    /// A laser that was just switched on connects well before it answers
    /// requests for its settings files. Find that out with one quick question,
    /// so the connection is not held through reads that cannot work yet.
    fn focus_files_ready(
        &mut self,
        ctx: &ServiceContext,
        answers: impl FnOnce(&str) -> Result<bool, String>,
    ) -> Result<(), &'static str> {
        // An error here is left to the full read, which retries and reports it.
        if !matches!(answers(&self.port_path), Ok(false)) {
            self.files_silent_since = None;
            return Ok(());
        }
        let since = *self.files_silent_since.get_or_insert_with(|| {
            focus_read_failed(ctx, "starting", "[bsl_file_timeout]");
            Instant::now()
        });
        Err(if since.elapsed() < STARTUP_LIMIT {
            STARTING
        } else {
            READ_FAILED
        })
    }
}

// Keep the failure stage and known transport codes for support, without
// retaining paths, controller identifiers or bytes from the settings files.
fn focus_read_failed(ctx: &ServiceContext, stage: &str, error: &str) -> &'static str {
    let code = [
        "bsl_file_timeout",
        "bsl_setup_send_timeout",
        "bsl_setup_receive_timeout",
        "bsl_status_timeout",
        "bsl_unexpected_reply",
    ]
    .into_iter()
    .find(|code| error.contains(code));
    ctx.record_support_diagnostic(
        crate::ops::machine::BSL_LOG,
        "failed",
        json!({"focus_read": stage, "code": code}),
    );
    READ_FAILED
}

fn read_focus_parameters(
    ctx: &ServiceContext,
    port: &str,
    guard: &beambench_galvo::bsl::cover::FocusGuard,
    id: MachineProfileId,
    cancelled: &dyn Fn() -> bool,
) -> Result<LiveFocus, &'static str> {
    let table = crate::ops::bsl_setup::height_table_path(id)
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .ok_or(TABLE_MISSING)?;
    if cancelled() {
        return Err(STOPPED);
    }
    let boards = beambench_galvo::usb_identity::list_galvo_usb_identities()
        .map_err(|e| focus_read_failed(ctx, "enumerate", &e))?;
    single_controller(port, &boards).map_err(|_| MULTIPLE)?;
    if cancelled() {
        return Err(STOPPED);
    }
    let files =
        beambench_galvo::bsl::native::read_focus_files(port, guard, cancelled).map_err(|e| {
            if cancelled() {
                STOPPED
            } else {
                focus_read_failed(ctx, "files", &e)
            }
        })?;
    parse_live_focus(&files, &table).inspect_err(|&error| {
        if error == READ_FAILED {
            focus_read_failed(ctx, "incomplete", "");
        }
    })
}

fn parse_live_focus(
    files: &[beambench_galvo::bsl::board_files::BoardFile],
    table: &[u8],
) -> Result<LiveFocus, &'static str> {
    let read = |name| {
        files
            .iter()
            .find(|f| f.path == name)
            .map(|f| f.bytes.as_slice())
            .ok_or(READ_FAILED)
    };
    if read("ccd/calib1/hcalib.cfg")? != table {
        return Err(TABLE_MISMATCH);
    }
    let params = beambench_galvo::bsl::settings_file::decode_settings(read("config/uiparam.cfg")?)
        .map_err(|_| INVALID_FOCUS)?;
    let mm = params
        .get("fBestFocalDistance")
        .and_then(|v| v.as_f64())
        .ok_or(INVALID_FOCUS)?;
    let distance = BslFocusDistance {
        mm,
        table_sha256: format!("{:x}", Sha256::digest(table)),
    };
    distance_target(&distance, table).ok_or(INVALID_FOCUS)?;
    Ok(LiveFocus {
        distance,
        diode_supported: params
            .get("fBestFocalDistance_B")
            .is_none_or(|v| v.as_f64().is_some_and(|other| other == 0. || other == mm)),
    })
}

fn session_focus(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    retry: bool,
) -> ServiceResult<LiveFocus> {
    session_focus_with(
        ctx,
        profile,
        retry,
        |board| {
            let guard = board.parameter_guard(profile)?;
            board.focus_files_ready(ctx, beambench_galvo::bsl::native::answers_file_requests)?;
            Ok(guard)
        },
        |port, guard, cancelled| {
            // A failed transfer can leave the previous idle sample stale.
            sdk::read_idle_ports_at(port).map_err(|e| focus_read_failed(ctx, "idle", &e))?;
            read_focus_parameters(ctx, port, guard, profile.id, cancelled)
        },
    )
}

fn session_focus_with<G>(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    retry: bool,
    prepare: impl FnOnce(&mut super::BslStatusSession) -> Result<G, &'static str>,
    mut read: impl FnMut(&str, &G, &dyn Fn() -> bool) -> Result<LiveFocus, &'static str>,
) -> ServiceResult<LiveFocus> {
    let epoch = ctx.session_epoch.load(Ordering::Acquire);
    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let changed = || {
        ctx.shutting_down.load(Ordering::Acquire)
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    };
    let busy = || ServiceError::busy(READ_FAILED);
    let cached = |board: &super::BslStatusSession| {
        board
            .focus_read
            .as_ref()
            .filter(|r| r.profile_id == profile.id)
            .map(|r| r.result.clone().map_err(ServiceError::invalid_state))
    };
    // Normal card refreshes never contend with a job tick for the job lock.
    if !retry {
        let session = ctx.session.lock().map_err(|_| busy())?;
        let Some(MachineSessionHandle::Bsl(board)) = session.as_ref() else {
            return Err(busy());
        };
        if let Some(found) = cached(board) {
            return found;
        }
    }
    // Retry, or the first idle read after connecting with a different profile.
    // Let a brief status tick finish, without queuing behind a job or macro.
    let deadline = Instant::now() + Duration::from_millis(150);
    let job = loop {
        match ctx.job.try_lock() {
            Ok(job) => break job,
            Err(std::sync::TryLockError::WouldBlock)
                if !changed()
                    && !ctx.macro_running.load(Ordering::Acquire)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return Err(busy()),
        }
    };
    if job.is_some() || changed() || active_profile(ctx)? != *profile {
        return Err(busy());
    }
    let mut session = ctx.session.lock().map_err(|_| busy())?;
    let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() else {
        return Err(busy());
    };
    if !retry && let Some(result) = cached(board) {
        return result;
    }
    board.reap_wait();
    if board.wait.is_none() && board.board.is_none() {
        board.poll().map_err(|_| busy())?;
    }
    if changed()
        || board.wait.is_some()
        || board.marking_started
        || board.state().0 != SessionState::Ready
    {
        return Err(busy());
    }
    board.invalidate_focus();
    let revision = board.focus_revision;
    let guard = prepare(board).map_err(ServiceError::invalid_state)?;
    let port = board.port_path.clone();
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    board.board = None;
    board.wait = Some(WaitOwner {
        cancel,
        released,
        frame_idle: None,
        busy: Arc::default(),
        paused: Arc::default(),
        returning_lift: Arc::default(),
        leave_lift: Arc::default(),
    });
    drop(session);
    drop(job);

    let stopped = Cell::new(false);
    let cancelled = || {
        if changed() || !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            stopped.set(true);
        }
        stopped.get()
    };
    // Repeat only the read-only parameter check, always under the original
    // reservation. A mismatched table or invalid distance is conclusive.
    let mut delays = [100, 250].into_iter();
    let result = loop {
        if cancelled() {
            break Err(STOPPED);
        }
        let result = read(&port, &guard, &cancelled);
        if !matches!(result, Err(READ_FAILED)) || cancelled() {
            break result;
        }
        let Some(delay_ms) = delays.next() else {
            break result;
        };
        if !matches!(
            requests.recv_timeout(Duration::from_millis(delay_ms)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) || active_profile(ctx).as_ref().ok() != Some(profile)
        {
            stopped.set(true);
            break Err(STOPPED);
        }
    };
    let interrupted = cancelled();
    // Stop may be holding the session lock while it waits for this release.
    drop(release);
    if interrupted || changed() || active_profile(ctx)? != *profile {
        return Err(ServiceError::invalid_state(STOPPED));
    }
    let mut session = ctx.session.lock().map_err(|_| busy())?;
    let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() else {
        return Err(busy());
    };
    board.reap_wait();
    if changed() || revision != board.focus_revision || port != board.port_path {
        return Err(ServiceError::invalid_state(STOPPED));
    }
    board.focus_read = Some(SessionFocus {
        profile_id: profile.id,
        result: result.clone(),
    });
    result.map_err(ServiceError::invalid_state)
}

fn factory_mode(profile: &MachineProfile) -> bool {
    cfg!(any(windows, target_os = "macos"))
        && profile.galvo.as_ref().is_some_and(|g| {
            !g.other_bsl_machine && (g.g3_import.is_some() || g.g3_focus_distance.is_some())
        })
}

fn factory_source(profile: &MachineProfile, source: &str) -> Option<GalvoSourceKind> {
    profile.focus_step_pulses_per_mm()?;
    let g = profile.galvo.as_ref()?;
    if source.is_empty() {
        return None;
    }
    let mut matches = g.sources.iter().filter(|s| s.id == source);
    let kind = matches.next()?.kind;
    (matches.next().is_none() && matches!(kind, GalvoSourceKind::Fiber | GalvoSourceKind::Diode))
        .then_some(kind)
}

/// Verify both files from this connection before using any imported target.
/// A distinct secondary value has no verified mapping to a diode source yet.
fn verify_factory_files(
    files: &[beambench_galvo::bsl::board_files::BoardFile],
    table: &str,
    target: f64,
    kind: GalvoSourceKind,
) -> Result<(), &'static str> {
    let read = |name| {
        files
            .iter()
            .find(|f| f.path == name)
            .map(|f| f.bytes.as_slice())
            .ok_or(IMPORT_AGAIN)
    };
    if read("ccd/calib1/hcalib.cfg")? != table.as_bytes() {
        return Err(IMPORT_AGAIN);
    }
    let params = beambench_galvo::bsl::settings_file::decode_settings(read("config/uiparam.cfg")?)
        .map_err(|_| IMPORT_AGAIN)?;
    if params.get("fBestFocalDistance").and_then(|v| v.as_f64()) != Some(target) {
        return Err(IMPORT_AGAIN);
    }
    if kind == GalvoSourceKind::Diode
        && let Some(other) = params.get("fBestFocalDistance_B")
        && !other.as_f64().is_some_and(|mm| mm == 0. || mm == target)
    {
        return Err(
            "This controller reports a separate focus setting. Verify diode focus manually.",
        );
    }
    Ok(())
}

/// Match the numeric setting to its own strictly monotonic camera table.
/// The distance is a target for feedback, never an absolute lift command.
fn imported_target(profile: &MachineProfile, bytes: &[u8]) -> Option<(f64, f64)> {
    distance_target(profile.galvo.as_ref()?.g3_focus_distance.as_ref()?, bytes)
}

fn distance_target(distance: &BslFocusDistance, bytes: &[u8]) -> Option<(f64, f64)> {
    let mm = distance.mm;
    if !mm.is_finite()
        || mm <= 0.
        || distance.table_sha256 != format!("{:x}", Sha256::digest(bytes))
    {
        return None;
    }
    let table = std::str::from_utf8(bytes).ok()?;
    bsl_height::check_table(table).ok()?;
    let points = bsl_height::parse_points(table).ok()?;
    let window = points
        .windows(2)
        .find(|w| (w[0][2].min(w[1][2])..=w[0][2].max(w[1][2])).contains(&mm))?;
    let [a, b] = [window[0], window[1]];
    let fraction = (mm - a[2]) / (b[2] - a[2]);
    let row = a[1] + fraction * (b[1] - a[1]);
    row.is_finite().then_some((mm, row))
}

fn factory_status(
    profile: &MachineProfile,
    bytes: Option<&[u8]>,
    live: &LiveFocus,
) -> FocusReferenceStatus {
    // Never substitute a stored distance or a saved camera reference for a failed read.
    let mut status = reference_status(profile, None, None);
    status.height_table = bytes.is_some();
    status.separate_diode_focus = !live.diode_supported;
    status.imported_distance_mm = bytes
        .and_then(|table| distance_target(&live.distance, table))
        .map(|(mm, _)| mm);
    let sources = profile
        .galvo
        .iter()
        .flat_map(|g| &g.sources)
        .filter(|s| {
            status.imported_distance_mm.is_some()
                && factory_source(profile, &s.id).is_some()
                && (s.kind != GalvoSourceKind::Diode || live.diode_supported)
        })
        .map(|s| s.id.clone())
        .collect();
    status.factory_sources = Some(sources);
    status
}

struct FocusPlan {
    table: String,
    target: f64,
    row: f64,
    origin: PlanOrigin,
}

enum PlanOrigin {
    Imported(GalvoSourceKind),
    Saved(Calibration),
}

fn focus_plan(
    setup: &Setup,
    source: &str,
    setup_table: Option<PathBuf>,
    live: Option<&LiveFocus>,
) -> ServiceResult<FocusPlan> {
    if factory_mode(&setup.profile) {
        let kind = factory_source(&setup.profile, source).ok_or_else(|| {
            ServiceError::invalid_state(
                "Factory autofocus requires a calibrated G3 lift and a fiber or diode source.",
            )
        })?;
        // Never let an old saved camera table shadow a newer import.
        let bytes = setup_table
            .and_then(|p| std::fs::read(p).ok())
            .ok_or_else(|| ServiceError::invalid_state(IMPORT_AGAIN))?;
        let live = live.ok_or_else(|| ServiceError::invalid_state(READ_FAILED))?;
        if kind == GalvoSourceKind::Diode && !live.diode_supported {
            return Err(ServiceError::invalid_state(
                "This controller reports a separate focus setting. Verify diode focus manually.",
            ));
        }
        let (target, row) = distance_target(&live.distance, &bytes)
            .ok_or_else(|| ServiceError::invalid_state(IMPORT_AGAIN))?;
        return Ok(FocusPlan {
            table: checked_table(bytes)?,
            target,
            row,
            origin: PlanOrigin::Imported(kind),
        });
    }
    let read_error = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => ServiceError::invalid_state(NOTHING_SAVED),
        _ => ServiceError::invalid_state(format!(
            "Cannot load this laser's saved focus position: {e}"
        )),
    };
    let config: Calibration =
        serde_json::from_slice(&std::fs::read(&setup.files.reference).map_err(read_error)?)
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    let bytes = read_height_table(setup_table, &setup.files).map_err(read_error)?;
    if format!("{:x}", Sha256::digest(&bytes)) != config.table_sha256 {
        return Err(ServiceError::invalid_state(
            "The height table differs from its focus reference.",
        ));
    }
    let table = checked_table(bytes)?;
    let compact = config.compact_pilots.get(source);
    let spot_row = config.source_rows_px.get(source);
    // With only the overlapping pilots saved, their own row is the target.
    let row = spot_row
        .copied()
        .or(compact.map(|reference| reference.row_px))
        .ok_or_else(|| {
            ServiceError::invalid_state(
                "No focus position is saved for this source. Focus it once, then use Save focus position on the Focus card.",
            )
        })?;
    if let Some(backend) = config.paired_sources.get(source)
        && (backend != paired_backend(setup, source)? || compact.is_some() || spot_row.is_none())
    {
        return Err(ServiceError::invalid_state(
            "Save paired focus again on this computer at a verified focus position.",
        ));
    }
    let target = bsl_height::lookup_height(&table, row).map_err(ServiceError::invalid_input)?;
    Ok(FocusPlan {
        table,
        target,
        row,
        origin: PlanOrigin::Saved(config),
    })
}

pub fn autofocus_bsl(
    ctx: &ServiceContext,
    source: &str,
    request: FocusRequest,
) -> ServiceResult<FocusResult> {
    let FocusRequest {
        generation,
        epoch,
        profile,
    } = request;
    let setup = setup(ctx, source, profile)?;
    let live = factory_mode(&setup.profile)
        .then(|| session_focus(ctx, &setup.profile, false))
        .transpose()?;
    let mut plan = focus_plan(
        &setup,
        source,
        crate::ops::bsl_setup::height_table_path(setup.profile.id).ok(),
        live.as_ref(),
    )?;
    let factory = matches!(plan.origin, PlanOrigin::Imported(_));
    if factory {
        require_factory_camera(ctx, &setup.profile)?;
    }
    let run = Run::claim(ctx, &setup, Some(&plan), generation, epoch)?;
    let local =
        factory && height::apply_local(&setup, run.guard.controller_fingerprint(), &mut plan)?;
    let test_reference = factory
        && height::apply_test(
            &setup,
            run.guard.controller_fingerprint(),
            &mut plan,
            source,
        )?;
    let factory_range = if factory {
        Some(
            bsl_height::inspect_text(&plan.table, None)
                .map_err(ServiceError::invalid_input)?
                .table_height_range_mm,
        )
    } else {
        None
    };
    let max_step_mm =
        max_lift_step_mm(setup.half_mm, factory_range).map_err(ServiceError::invalid_input)?;
    let FocusPlan {
        table,
        target,
        row,
        origin,
    } = plan;
    let saved = match &origin {
        PlanOrigin::Imported(_) => None,
        PlanOrigin::Saved(c) => Some(c),
    };
    let paired = saved.is_none_or(|c| c.paired_sources.contains_key(source));
    let compact = saved.and_then(|c| c.compact_pilots.get(source));
    let spot_row = saved.and_then(|c| c.source_rows_px.get(source));
    let _light = run.pause_light()?;
    if paired {
        run.prepare_pair()?;
    }
    let sampled = Cell::new(None);
    let compact_locked = Cell::new(false);
    let trace = FocusTrace::for_run();
    let started = Instant::now();
    let axis = usize::from(setup.axis);
    trace.add(json!({"event":"start","axis":axis,"target_mm":target,"work_light_before":run.work_light,
        "reference_row":row,"signed_half_mm_pulses":setup.half_mm,"tolerance_mm":setup.tolerance_mm}));
    let mut last_frame = None;
    let adjust = |delta: f64| {
        run.check()?;
        let expected = run.sample_axes()?;
        if sampled.take() != Some(expected) {
            return Err("The lift changed after the focus measurement.".into());
        }
        let signed = if saved.is_none_or(|c| c.height_increases_up) {
            delta
        } else {
            -delta
        };
        let pulses = lift_pulses(setup.half_mm, signed, max_step_mm)?;
        trace.add(json!({"event":"request","ms":started.elapsed().as_millis(),
            "delta_mm":delta,"pulses":pulses}));
        let confirmed =
            sdk::step_lift_at(&run.port, setup.axis, pulses, expected, &run.guard, &|| {
                run.cancelled()
            })
            .map_err(|e| format!("Focus lift step ({pulses} pulses): {e}"))?;
        trace.add(
            json!({"event":"confirmation","ms":started.elapsed().as_millis(),
            "counter":confirmed.axes[axis].position_word}),
        );
        // Require the next stationary capture to agree with the actual
        // completion readback, including on the first frame after motion.
        sampled.set(Some([
            confirmed.axes[0].position_word,
            confirmed.axes[1].position_word,
        ]));
        Ok(())
    };
    let outcome = if paired {
        use bsl_height::difference::Reading;
        let mut background = None;
        let read = |kind| {
            if kind == Capture::FreshPair {
                background = None;
                trace.add(json!({"event":"settle","ms":started.elapsed().as_millis()}));
            }
            let (reading, on, a) =
                run.pilot_pair(&table, sampled.get(), &mut background, &trace, started)?;
            match &reading {
                Reading::Measured(spot) => {
                    let height = spot.calibration.table_height_mm;
                    trace.add(json!({"event":"sample","ms":started.elapsed().as_millis(),"counter":a[axis],"absolute_blue_x":spot.image_x_px,"absolute_blue_row":spot.image_row_px,"height_mm":height,"error_mm":target-height}));
                }
                Reading::Outside(_) if local => return Err(height::OUTSIDE.into()),
                Reading::Outside(p) => {
                    background = None;
                    trace.add(json!({"event":"outside","ms":started.elapsed().as_millis(),"counter":a[axis],"absolute_blue_x":p.x,"absolute_blue_row":p.row,"edge_row":p.edge,"direction":p.direction}));
                }
            }
            sampled.set(Some(a));
            last_frame = Some(on);
            Ok(reading)
        };
        approach::focus(
            setup.tolerance_mm,
            target,
            max_step_mm,
            saved.is_none(),
            read,
            adjust,
        )
    } else {
        let measure = || {
            let (frame, axes, (blue, pair)) = stationary_sample(&table, sampled.get(), || {
                let (frame, counters) = run.still_frame(PilotFrame::Normal)?;
                trace.add(json!({"event":"frame","ms":started.elapsed().as_millis(),
                    "counter":counters[axis]}));
                Ok((frame, counters))
            })?;
            let pair_error = match (compact, pair) {
                (Some(reference), Some(_)) => Some(
                    reference
                        .height_error(&table, &frame)?
                        .ok_or("The focus spots do not match the saved camera reference.")?,
                ),
                _ => None,
            };
            let height = saved_sample_height(&compact_locked, target, pair_error, || {
                let row = blue
                    .filter(|_| spot_row.is_some())
                    .ok_or(bsl_height::spot::NO_SPOT)?;
                bsl_height::lookup_height(&table, row)
            })?;
            trace.add(json!({"event":"sample","ms":started.elapsed().as_millis(),
            "counter":axes[axis],"blue_row":blue,"pair_row":pair.map(|p| p.row_px),
            "using_pair":compact_locked.get(),"height_mm":height,"error_mm":target-height}));
            sampled.set(Some(axes));
            last_frame = Some(frame);
            Ok(height)
        };
        converge(setup.tolerance_mm, target, max_step_mm, measure, adjust)
    };
    if let Err(reason) = &outcome {
        trace.add(json!({"event":"error","reason":reason}));
    }
    trace.add(json!({"event":"finish","ms":started.elapsed().as_millis(),
        "converged":outcome.is_ok(),"residual_mm":outcome.as_ref().ok().map(|h| h.residual_mm)}));
    trace.finish();
    let height = outcome.map_err(ServiceError::machine)?;
    let mut report = FocusResult {
        moves: height.moves,
        travel_mm: height.travel_mm,
        residual_mm: height.residual_mm,
        test_reference,
        pilot_check: PilotCheck::Unconfirmed,
    };
    if let Some(frame) = last_frame {
        let reference_row = if compact_locked.get() {
            compact.map_or(row, |p| p.row_px)
        } else {
            row
        };
        report.pilot_check = check_pilots(&table, &frame, reference_row);
    }
    run.check().map_err(ServiceError::machine)?;
    Ok(report)
}

/// The height table of the active laser: the one already beside its focus
/// reference, else the one setup imported.
fn read_height_table(setup_table: Option<PathBuf>, files: &Files) -> std::io::Result<Vec<u8>> {
    match std::fs::read(&files.table) {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => match setup_table {
            Some(path) => std::fs::read(path),
            None => Err(err),
        },
        Err(err) => Err(err),
    }
}

fn height_table(setup_table: Option<PathBuf>, files: &Files) -> Option<Vec<u8>> {
    read_height_table(setup_table, files).ok()
}

/// Describe saved references separately from the machine’s imported target.
fn reference_status(
    profile: &MachineProfile,
    table: Option<&[u8]>,
    saved: Option<&Calibration>,
) -> FocusReferenceStatus {
    let mut status = FocusReferenceStatus {
        height_table: table.is_some(),
        local_height: false,
        separate_diode_focus: false,
        sources: saved.map(Calibration::sources).unwrap_or_default(),
        imported_distance_mm: None,
        factory_sources: None,
        saved_heights_mm: BTreeMap::new(),
        confirm_controller: None,
        controller_mismatch: false,
    };
    if let Some(bytes) = table
        && let Some((distance, _)) = imported_target(profile, bytes)
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        status.imported_distance_mm = Some(distance);
        if let Some(calibration) = saved {
            for source in &status.sources {
                if let Some(row) = calibration
                    .source_rows_px
                    .get(source)
                    .copied()
                    .or_else(|| calibration.compact_pilots.get(source).map(|p| p.row_px))
                    && let Ok(height) = bsl_height::lookup_height(text, row)
                {
                    status.saved_heights_mm.insert(source.clone(), height);
                }
            }
        }
    }
    status
}

/// Available factory targets or saved camera references for the active laser.
pub fn bsl_focus_reference(
    ctx: &ServiceContext,
    retry: bool,
) -> ServiceResult<FocusReferenceStatus> {
    let profile = active_profile(ctx)?;
    if factory_mode(&profile) {
        let live = session_focus(ctx, &profile, retry)?;
        let table = crate::ops::bsl_setup::height_table_path(profile.id)
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .ok_or_else(|| ServiceError::invalid_state(TABLE_MISSING))?;
        let mut status = factory_status(&profile, Some(&table), &live);
        status.local_height = height::path(&profile).is_some_and(|p| p.exists());
        if status.imported_distance_mm.is_none() {
            return Err(ServiceError::invalid_state(TABLE_MISMATCH));
        }
        return Ok(status);
    }
    let _ = crate::ops::camera::reconcile_active_profile_camera(ctx);
    let profile = active_profile(ctx)?;
    let files = files(&profile)?;
    let table = height_table(
        crate::ops::bsl_setup::height_table_path(profile.id).ok(),
        &files,
    );
    let saved = table.as_ref().and_then(|bytes| {
        let saved: Calibration =
            serde_json::from_slice(&std::fs::read(&files.reference).ok()?).ok()?;
        (saved.table_sha256 == format!("{:x}", Sha256::digest(bytes))).then_some(saved)
    });
    let mut status = reference_status(&profile, table.as_deref(), saved.as_ref());
    if let Some(saved) = saved
        && !status.sources.is_empty()
        && let Some(MachineSessionHandle::Bsl(board)) = ctx
            .session
            .lock()
            .map_err(|_| ServiceError::busy("Laser busy."))?
            .as_ref()
        && let Some(connection) = &board.connection
    {
        let fingerprint = connection.controller_fingerprint();
        match saved.controller(&board.port_path, fingerprint) {
            ControllerMatch::Same => {}
            ControllerMatch::Different => status.controller_mismatch = true,
            ControllerMatch::Confirm => {
                status.confirm_controller = Some(confirmation_key(
                    &profile,
                    ctx.session_epoch.load(Ordering::Acquire),
                    &board.port_path,
                    fingerprint,
                    &saved,
                )?);
            }
        }
    }
    Ok(status)
}

/// Bind the user's confirmation to what the Focus card actually showed.
fn confirmation_key(
    profile: &MachineProfile,
    epoch: u64,
    port: &str,
    fingerprint: &str,
    saved: &Calibration,
) -> ServiceResult<String> {
    let bytes = serde_json::to_vec(&(
        profile.id,
        &profile.selected_camera_id,
        epoch,
        port,
        fingerprint,
        saved,
    ))
    .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn require_factory_camera(ctx: &ServiceContext, profile: &MachineProfile) -> ServiceResult<()> {
    let devices = crate::ops::camera::current_devices(ctx)?;
    let mut factory = devices
        .iter()
        .filter(|d| d.available && d.display_name == FACTORY_CAMERA);
    if !factory
        .next()
        .is_some_and(|d| Some(&d.camera_id) == profile.selected_camera_id.as_ref())
        || factory.next().is_some()
    {
        return Err(ServiceError::invalid_state(
            "Connect only the original laser's factory camera.",
        ));
    }
    Ok(())
}

/// Reconnect a port-only reference. This changes metadata only, never
/// centering the mirrors, acquiring frames or issuing a lift command.
pub fn confirm_bsl_focus_controller(
    ctx: &ServiceContext,
    key: &str,
) -> ServiceResult<FocusReferenceStatus> {
    let changed = || {
        ServiceError::invalid_state(
            "The laser or saved focus position changed. Reopen the Focus card.",
        )
    };
    let profile = active_profile(ctx)?;
    require_factory_camera(ctx, &profile)?;
    let files = files(&profile)?;
    let boards = beambench_galvo::usb_identity::list_galvo_usb_identities()
        .map_err(ServiceError::machine)?;
    let job = ctx.job.try_lock().map_err(|_| changed())?;
    let guard = ctx.session.try_lock().map_err(|_| changed())?;
    let Some(MachineSessionHandle::Bsl(board)) = guard.as_ref() else {
        return Err(changed());
    };
    if job.is_some()
        || board.state().0 != SessionState::Ready
        || board.wait.is_some()
        || board.marking_started
        || board.other_machine
        || !board.can_run_job()
        || profile != active_profile(ctx)?
    {
        return Err(changed());
    }
    let fingerprint = board
        .connection
        .as_ref()
        .ok_or_else(changed)?
        .controller_fingerprint();
    single_controller(&board.port_path, &boards)?;
    bind_confirmed_reference(
        &profile,
        &files,
        ctx.session_epoch.load(Ordering::Acquire),
        &board.port_path,
        fingerprint,
        key,
    )
}

fn bind_confirmed_reference(
    profile: &MachineProfile,
    files: &Files,
    epoch: u64,
    port: &str,
    fingerprint: &str,
    key: &str,
) -> ServiceResult<FocusReferenceStatus> {
    let changed =
        || ServiceError::invalid_state("The saved focus position changed. Reopen the Focus card.");
    let mut saved: Calibration =
        serde_json::from_slice(&std::fs::read(&files.reference).map_err(|_| changed())?)
            .map_err(|_| changed())?;
    let bytes = height_table(
        crate::ops::bsl_setup::height_table_path(profile.id).ok(),
        files,
    )
    .ok_or_else(changed)?;
    if saved.table_sha256 != format!("{:x}", Sha256::digest(&bytes))
        || saved.controller(port, fingerprint) != ControllerMatch::Confirm
        || confirmation_key(profile, epoch, port, fingerprint, &saved)? != key
    {
        return Err(changed());
    }
    let table = checked_table(bytes)?;
    port.clone_into(&mut saved.controller_port);
    saved.controller_fingerprint = Some(fingerprint.to_owned());
    let text =
        serde_json::to_string_pretty(&saved).map_err(|e| ServiceError::internal(e.to_string()))?;
    crate::persist::write_json_atomic(&files.reference, &text)
        .map_err(ServiceError::persistence)?;
    Ok(reference_status(
        profile,
        Some(table.as_bytes()),
        Some(&saved),
    ))
}

// A missed reflection can be transient. Permit one fresh exposure at
// unchanged axis counters. Never retry conflicting spots or hardware errors.
// This supplies only one reading to converge; its repeat checks still apply.
fn stationary_sample(
    table: &str,
    previous: Option<[u32; 2]>,
    mut capture: impl FnMut() -> Result<(image::RgbImage, [u32; 2]), String>,
) -> Result<(image::RgbImage, [u32; 2], FocusSample), String> {
    let (frame, axes) = capture()?;
    if previous.is_some_and(|before| before != axes) {
        return Err("The lift moved between focus readings.".into());
    }
    match focus_sample(table, &frame) {
        Ok(sample) => Ok((frame, axes, sample)),
        Err(e) if e == bsl_height::spot::NO_SPOT => {
            drop(frame);
            let (retry, after) = capture()?;
            if after != axes {
                return Err("The lift moved between focus readings.".into());
            }
            let sample = focus_sample(table, &retry)?;
            Ok((retry, after, sample))
        }
        Err(e) => Err(e),
    }
}

/// Read the same camera features for calibration and recall. A separate
/// red pointer is not a height reference. When both detectors succeed they
/// must describe the same spot, even if their centroids differ slightly.
fn focus_sample(table: &str, frame: &image::RgbImage) -> Result<FocusSample, String> {
    let row = bsl_height::spot::find_spot(table, frame)?.map(|spot| spot.image_row_px);
    let pair = bsl_height::compact::CompactReference::measure(table, frame)?;
    match (row, pair) {
        (None, None) => Err(bsl_height::spot::NO_SPOT.into()),
        (Some(y), Some(p)) if (y - p.row_px).abs() > 8. => {
            Err("The camera found conflicting focus spots on the calibrated path.".into())
        }
        sample => Ok(sample),
    }
}

// Separated pilots can merge as the lift approaches focus. After a match
// against the saved pair's own row and color direction, stay on that pair.
// A later loss must stop the run, even if another blue spot is visible.
fn saved_sample_height(
    compact_locked: &Cell<bool>,
    target: f64,
    pair_error: Option<f64>,
    blue_height: impl FnOnce() -> Result<f64, String>,
) -> Result<f64, String> {
    if let Some(error) = pair_error {
        compact_locked.set(true);
        Ok(target - error)
    } else if compact_locked.get() {
        Err("Lost the calibrated red and blue focus spots on the workpiece.".into())
    } else {
        blue_height()
    }
}

/// What one image taken at focus shows: the plain blue spot's row, and the
/// overlapping pilots, whichever of the two the image has.
type FocusSample = (Option<f64>, Option<bsl_height::compact::CompactReference>);

/// One reference from several images of the same resting spot. A reading is
/// kept only if every image has it and the images agree.
fn agree(samples: &[FocusSample]) -> Result<FocusSample, String> {
    const MAX_SPREAD_PX: f64 = 1.0;
    let count = samples.len() as f64;
    let steady = |values: Vec<f64>| -> Result<f64, String> {
        let (lo, hi) = values
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(*v), hi.max(*v))
            });
        if hi - lo > MAX_SPREAD_PX {
            return Err(
                "The focus spot moved between pictures. Check that nothing is moving, then save again."
                    .into(),
            );
        }
        Ok(values.iter().sum::<f64>() / count)
    };
    let rows: Option<Vec<f64>> = samples.iter().map(|sample| sample.0).collect();
    let pilots: Option<Vec<_>> = samples.iter().map(|sample| sample.1).collect();
    let row = rows.map(steady).transpose()?;
    let pilots = pilots
        .map(|pilots| -> Result<_, String> {
            let mean = |pick: fn(&bsl_height::compact::CompactReference) -> f64| {
                steady(pilots.iter().map(pick).collect())
            };
            Ok(bsl_height::compact::CompactReference {
                row_px: mean(|p| p.row_px)?,
                blue_from_red_px: [
                    mean(|p| p.blue_from_red_px[0])?,
                    mean(|p| p.blue_from_red_px[1])?,
                ],
            })
        })
        .transpose()?;
    if row.is_none() && pilots.is_none() {
        return Err("The camera did not see the same focus spot in all three pictures. Check the workpiece and try again.".into());
    }
    Ok((row, pilots))
}

/// Put one source's new reference into the saved one. Other sources are kept
/// when they were measured against the same height table.
fn merged(
    saved: Option<Calibration>,
    port: &str,
    fingerprint: &str,
    table_sha256: String,
    source: &str,
    (row, pilots): FocusSample,
) -> Calibration {
    let mut calibration = saved
        .filter(|saved| {
            saved.table_sha256 == table_sha256
                && saved.controller(port, fingerprint) == ControllerMatch::Same
        })
        .unwrap_or(Calibration {
            controller_port: String::new(),
            controller_fingerprint: None,
            table_sha256,
            // Autofocus checks the direction with its first, small step.
            height_increases_up: true,
            source_rows_px: BTreeMap::new(),
            compact_pilots: BTreeMap::new(),
            paired_sources: BTreeMap::new(),
        });
    port.clone_into(&mut calibration.controller_port);
    calibration.controller_fingerprint = Some(fingerprint.to_owned());
    calibration.source_rows_px.remove(source);
    calibration.compact_pilots.remove(source);
    calibration.paired_sources.remove(source);
    if let Some(row) = row {
        calibration.source_rows_px.insert(source.to_owned(), row);
    }
    if let Some(pilots) = pilots {
        calibration.compact_pilots.insert(source.to_owned(), pilots);
    }
    calibration
}

/// Save where the focus spot is now as the focus position of `source`. The
/// lift does not move.
pub fn save_bsl_focus(
    paired: bool,
    ctx: &ServiceContext,
    source: &str,
    request: FocusRequest,
) -> ServiceResult<FocusReferenceStatus> {
    const IMAGES: usize = 3;
    let FocusRequest {
        generation,
        epoch,
        profile,
    } = request;
    let setup = setup(ctx, source, profile)?;
    let files = &setup.files;
    let setup_table = crate::ops::bsl_setup::height_table_path(setup.profile.id).ok();
    let bytes = height_table(setup_table, files).ok_or_else(|| {
        ServiceError::invalid_state(
            "Beam Bench has no height table for this laser yet. Run Set up galvo laser again to import it.",
        )
    })?;
    let table_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let table = checked_table(bytes.clone())?;
    if factory_mode(&setup.profile) {
        if imported_target(&setup.profile, table.as_bytes()).is_none() {
            return Err(ServiceError::invalid_state(IMPORT_AGAIN));
        }
        return Err(ServiceError::invalid_state(
            "This G3 uses its imported focus distance. Use Autofocus instead.",
        ));
    }
    let backend = paired.then(|| paired_backend(&setup, source)).transpose()?;
    let run = Run::claim(ctx, &setup, None, generation, epoch)?;
    let _light = run.pause_light()?;
    if paired {
        run.prepare_pair()?;
    }
    let mut samples = Vec::with_capacity(IMAGES);
    let mut rest = None;
    for _ in 0..IMAGES {
        if paired {
            let (spot, _, axes) = run
                .pilot_pair(
                    &table,
                    rest,
                    &mut None,
                    &FocusTrace::default(),
                    Instant::now(),
                )
                .map_err(ServiceError::machine)?;
            rest = Some(axes);
            samples.push((
                Some(spot.measured().map_err(ServiceError::machine)?.image_row_px),
                None,
            ));
            continue;
        }
        let (frame, axes) = run
            .still_frame(PilotFrame::Normal)
            .map_err(ServiceError::machine)?;
        if *rest.get_or_insert(axes) != axes {
            return Err(ServiceError::machine(
                "The lift moved while saving the focus position.",
            ));
        }
        samples.push(focus_sample(&table, &frame).map_err(ServiceError::machine)?);
    }
    let sample = agree(&samples).map_err(ServiceError::machine)?;
    run.check().map_err(ServiceError::machine)?;
    let saved = std::fs::read(&files.reference)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut calibration = merged(
        saved,
        &run.port,
        run.guard.controller_fingerprint(),
        table_sha256,
        source,
        sample,
    );
    if let Some(backend) = backend {
        calibration
            .paired_sources
            .insert(source.to_owned(), backend.to_owned());
    }
    let persistence = |e: std::io::Error| {
        ServiceError::persistence(format!("Saving the focus position failed: {e}"))
    };
    if let Some(dir) = files.reference.parent() {
        std::fs::create_dir_all(dir).map_err(persistence)?;
    }
    let text = serde_json::to_string_pretty(&calibration)
        .map_err(|e| ServiceError::internal(format!("Encoding the focus position: {e}")))?;
    // Replace each file in one step, so a failed write keeps the old one.
    let replace = |path: &std::path::Path, contents: &[u8]| {
        let staged = path.with_extension("tmp");
        std::fs::write(&staged, contents).and_then(|()| std::fs::rename(&staged, path))
    };
    if std::fs::read(&files.table).ok().as_deref() != Some(bytes.as_slice()) {
        replace(&files.table, &bytes).map_err(persistence)?;
    }
    run.check().map_err(ServiceError::machine)?;
    replace(&files.reference, text.as_bytes()).map_err(persistence)?;
    Ok(reference_status(
        &setup.profile,
        Some(table.as_bytes()),
        Some(&calibration),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recheck_stream_only_after_rejecting_contaminated_frame() {
        let events = std::cell::RefCell::new(Vec::new());
        let mut frames = [("invalid", 9), ("fresh", 8)].into_iter();
        let frame = verified_red_frame(
            9,
            || {
                events.borrow_mut().push("warm");
                Ok(())
            },
            |on| {
                events.borrow_mut().push(if on { "on" } else { "off" });
                Ok(8 | u32::from(on))
            },
            || {
                events.borrow_mut().push("read");
                Ok(frames.next().unwrap())
            },
        )
        .unwrap();
        assert_eq!(frame, "fresh");
        assert_eq!(
            *events.borrow(),
            ["off", "read", "on", "warm", "off", "read", "on"]
        );
    }

    #[test]
    fn retry_only_when_the_pilot_alone_returned_and_never_twice() {
        for (held, restored, attempts) in [(9, 9, 2), (10, 9, 1), (9, 11, 1), (8, 11, 1)] {
            let mut switches = Vec::new();
            let mut warmups = 0;
            let result = verified_red_frame(
                9,
                || {
                    warmups += 1;
                    Ok(())
                },
                |on| {
                    switches.push(on);
                    Ok(if on { restored } else { 8 })
                },
                || Ok(((), held)),
            );
            assert!(result.is_err());
            assert_eq!(switches, [false, true].repeat(attempts));
            assert_eq!(warmups, attempts - 1);
        }
    }

    #[test]
    fn stop_during_capture_or_recheck_leaves_pilot_restored() {
        for stop_during_capture in [false, true] {
            let mut switches = Vec::new();
            let result = verified_red_frame(
                9,
                || Err(STOPPED.into()),
                |on| {
                    switches.push(on);
                    Ok(8 | u32::from(on))
                },
                || {
                    if stop_during_capture {
                        Err(STOPPED.into())
                    } else {
                        Ok(((), 9))
                    }
                },
            );
            assert_eq!(result.unwrap_err(), STOPPED);
            assert_eq!(switches, [false, true]);
        }
    }

    #[test]
    fn focus_paired_saved_method_is_per_source_and_replaced_with_ordinary_save() {
        let mut saved = merged(
            None,
            "port",
            "id",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        saved
            .paired_sources
            .insert("fiber".into(), "macos-window-v1".into());
        let mut json = serde_json::to_value(&saved).unwrap();
        let next = merged(
            Some(serde_json::from_value(json.clone()).unwrap()),
            "port",
            "id",
            "table".into(),
            "diode",
            (Some(800.), None),
        );
        assert_eq!(next.paired_sources["fiber"], "macos-window-v1");
        let replaced = merged(
            Some(next),
            "port",
            "id",
            "table".into(),
            "fiber",
            (Some(901.), None),
        );
        assert!(replaced.paired_sources.is_empty());
        json.as_object_mut().unwrap().remove("paired_sources");
        assert!(
            serde_json::from_value::<Calibration>(json)
                .unwrap()
                .paired_sources
                .is_empty()
        );
    }

    #[test]
    fn focus_pauses_only_a_known_lit_board_and_restores_the_actual_level() {
        use BslWorkLight::{Level21, Level80, Off};
        for level in [None, Some(Off), Some(Level21), Some(Level80)] {
            let calls = std::cell::RefCell::new(vec![]);
            let capture = || -> Result<(), String> {
                let _light = PausedLight::new(level, |v| {
                    calls.borrow_mut().push(v);
                    Ok(())
                })?;
                assert!(calls.borrow().iter().all(|v| *v == Off));
                Err("camera failed".into())
            };
            assert_eq!(capture().unwrap_err(), "camera failed");
            let expected = match level {
                Some(v) if v != Off => vec![Off, v],
                _ => vec![],
            };
            assert_eq!(calls.into_inner(), expected);
        }
        let calls = std::cell::RefCell::new(vec![]);
        let result = PausedLight::new(Some(Level21), |v| {
            calls.borrow_mut().push(v);
            if v == Off {
                Err("no acknowledgement".into())
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        drop(result);
        assert_eq!(calls.into_inner(), [Off, Level21]);
    }

    #[test]
    fn diagnostic_images_preserve_rejected_frames_and_trace_order() {
        let tmp = tempfile::tempdir().unwrap();
        let trace = FocusTrace::default();
        let red = image::RgbImage::from_pixel(16, 12, image::Rgb([255, 254, 250]));
        let mut both = red.clone();
        trace.pair(&red, &both, 123, false);
        assert!(trace.events.borrow().is_empty());
        let recorder = images::Recorder::start(tmp.path().to_path_buf()).unwrap();
        let id = recorder.id;
        trace.images.replace(Some(recorder));
        trace.pair(&red, &both, 123, false);
        both.put_pixel(5, 4, image::Rgb([34, 56, 78]));
        trace.pair(&red, &both, 123, true);
        trace.add(json!({"event":"error","reason":"rejected"}));
        trace.add(json!({"event":"finish","converged":false}));
        trace.write(tmp.path()).unwrap();
        let root = tmp.path().join("focus-traces");
        let read = |name: &str| {
            image::open(root.join(id.to_string()).join(name))
                .unwrap()
                .to_rgb8()
        };
        assert_eq!(read("0001-both.png"), red);
        assert_eq!(read("0002-red-only.png"), red);
        assert_eq!(read("0002-both.png"), both);
        let events: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(root.join(format!("{id}.json"))).unwrap())
                .unwrap();
        assert_eq!(events[1]["pair"], 2);
        assert_eq!(events[1]["reused_red"], true);
        assert_eq!(events[2]["reason"], "rejected");
    }

    #[test]
    fn diagnostic_focus_trace_keeps_runs_separate() {
        let tmp = tempfile::tempdir().unwrap();
        let trace = FocusTrace::default();
        trace.add(json!({"event":"sample","counter":234,"blue_row":1009.36}));
        trace.add(json!({"event":"finish","converged":false}));
        trace.write(tmp.path()).unwrap();
        trace.write(tmp.path()).unwrap();
        let files = std::fs::read_dir(tmp.path().join("focus-traces"))
            .unwrap()
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2);
        for f in files {
            let events: Vec<serde_json::Value> =
                serde_json::from_slice(&std::fs::read(f.unwrap().path()).unwrap()).unwrap();
            assert_eq!(events, *trace.events.borrow());
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an idle factory camera and a matching G3_FOCUS_TABLE"]
    fn focus_camera_burst_without_controller() {
        let id = std::env::var("G3_FOCUS_CAMERA").unwrap();
        let table = std::fs::read_to_string(std::env::var("G3_FOCUS_TABLE").unwrap()).unwrap();
        let worker = capture::focus_worker(id, false);
        let mut last = None;
        for i in 0..5 {
            let start = Instant::now();
            let (tx, rx) = mpsc::sync_channel(1);
            worker.send((PilotFrame::Normal, tx)).unwrap();
            let frame = await_frame(&rx, &|| false).unwrap();
            let elapsed = start.elapsed();
            assert_eq!(frame.dimensions(), (3264, 2448));
            assert!(last.as_ref() != Some(&frame), "repeated camera frame");
            let sample = focus_sample(&table, &frame);
            eprintln!("Focus sample {i} in {elapsed:?}: {sample:?}");
            last = Some(frame);
            if i == 1 {
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        drop(worker);
    }

    #[test]
    fn stationary_retry_is_bounded_and_checks_movement_and_stop() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        let blank = || image::RgbImage::new(3264, 2448);
        let mut n = 0;
        let result = stationary_sample(table, None, || {
            n += 1;
            Ok((blank(), [0, 0]))
        });
        assert_eq!(result.unwrap_err(), bsl_height::spot::NO_SPOT);
        assert_eq!(n, 2);
        let mut pos = 0;
        let result = stationary_sample(table, None, || {
            pos += 1;
            Ok((blank(), [0, pos]))
        });
        assert!(result.unwrap_err().contains("lift moved"));
        let mut first = true;
        let result = stationary_sample(table, None, || {
            if std::mem::take(&mut first) {
                Ok((blank(), [0, 0]))
            } else {
                Err(STOPPED.into())
            }
        });
        assert_eq!(result.unwrap_err(), STOPPED);
    }

    #[test]
    fn stationary_retry_accepts_one_clear_reading_after_a_miss() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        let mut n = 0;
        let (_, _, sample) = stationary_sample(table, Some([2, 3]), || {
            n += 1;
            let mut img = image::RgbImage::new(3264, 2448);
            if n == 2 {
                for y in 892u32..=908 {
                    for x in 992u32..=1008 {
                        let core = x.abs_diff(1000) <= 3 && y.abs_diff(900) <= 3;
                        img.put_pixel(
                            x,
                            y,
                            image::Rgb(if core { [250; 3] } else { [20, 40, 230] }),
                        );
                    }
                }
            }
            Ok((img, [2, 3]))
        })
        .unwrap();
        assert_eq!(n, 2);
        assert_eq!(sample.0, Some(900.));
    }

    #[test]
    fn paired_focus_uses_the_profile_source_and_calibrated_lift() {
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        let g = profile.galvo.get_or_insert_with(Default::default);
        g.sources = vec![beambench_core::galvo::GalvoSource {
            id: "mopa".into(),
            kind: beambench_core::galvo::GalvoSourceKind::Fiber,
            ..Default::default()
        }];
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-2400);
        assert!(supports_paired_focus(&profile, "mopa"));
        assert!(!supports_paired_focus(&profile, "fiber"));
        profile.galvo.as_mut().unwrap().cover_check_disabled = true;
        assert!(supports_paired_focus(&profile, "mopa"));
        let g = profile.galvo.as_mut().unwrap();
        g.cover_check_disabled = false;
        g.g3_z_axis_index = Some(0);
        assert!(!supports_paired_focus(&profile, "mopa"));
        let g = profile.galvo.as_mut().unwrap();
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = None;
        assert!(!supports_paired_focus(&profile, "mopa"));
    }

    #[test]
    fn focus_steps_follow_signed_pitch_and_driver_limits() {
        assert_eq!(max_lift_step_mm(-3200, None).unwrap(), 1.);
        assert_eq!(max_lift_step_mm(6400, None).unwrap(), 0.5);
        assert_eq!(max_lift_step_mm(-1200, None).unwrap(), 2.);
        assert_eq!(lift_pulses(-2400, 0.5, 1.), Ok(-2400));
        assert_eq!(lift_pulses(2400, -0.2, 1.), Ok(-960));
        assert!(lift_pulses(400, 0.2, 1.).is_err());
        assert!(lift_pulses(-6400, 1., 0.5).is_err());

        let range = Some([5., 155.]);
        for pitch in [-3200, 6400, -1200] {
            let limit = max_lift_step_mm(pitch, range).unwrap();
            assert_eq!(limit, 150.);
            assert_eq!(lift_pulses(pitch, 40., limit), Ok(80 * pitch));
            assert_eq!(lift_pulses(pitch, -150., limit), Ok(-300 * pitch));
            assert!(lift_pulses(pitch, 150.01, limit).is_err());
            assert!(lift_pulses(pitch, f64::NAN, limit).is_err());
        }
        assert!(max_lift_step_mm(0, range).is_err());
        assert!(max_lift_step_mm(3200, Some([3., 1.])).is_err());
        assert!(max_lift_step_mm(3200, Some([0., 1e9])).is_err());
    }

    fn retry_context() -> (ServiceContext, MachineProfile) {
        let ctx = ServiceContext::new();
        let profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.active_profile_id = Some(profile.id);
            settings.machine_profiles = vec![profile.clone()];
        }
        let idle = super::super::BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(super::super::ListState::Idle),
        };
        let mut board = super::super::BslStatusSession::from_board("test".into(), idle).unwrap();
        // Simulate a just-finished operation with a confirmed idle reply.
        let (cancel, _) = mpsc::channel();
        let (_, released) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        tx.send(board.board.take().unwrap()).unwrap();
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: Some(rx),
            busy: Arc::default(),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Bsl(board));
        (ctx, profile)
    }

    #[test]
    fn focus_connection_defers_only_read_failures_and_redacts_transport_details() {
        let (ctx, profile) = retry_context();
        let error = focus_read_failed(&ctx, "files", "[bsl_setup_receive_timeout] private data");
        assert!(SessionFocus::on_connect(profile.id, Err(error)).is_none());
        assert!(SessionFocus::on_connect(profile.id, Err(TABLE_MISMATCH)).is_some());
        let entries = ctx.frame_diagnostics.lock().unwrap();
        let message = &entries.back().unwrap().message;
        assert!(message.contains("bsl_setup_receive_timeout"));
        assert!(!message.contains("private data"));
    }

    #[test]
    fn a_starting_laser_stays_ready_until_its_focus_settings_can_be_read() {
        let (ctx, profile) = retry_context();
        for _ in 0..2 {
            let result = session_focus_with(
                &ctx,
                &profile,
                false,
                |board| board.focus_files_ready(&ctx, |_| Ok(false)),
                |_, _, _| panic!("read before the laser was ready"),
            );
            assert_eq!(result.err().unwrap().message, STARTING);
            let session = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Bsl(board)) = session.as_ref() else {
                panic!()
            };
            assert_eq!(board.state().0, SessionState::Ready);
            assert!(board.wait.is_none());
            assert!(board.focus_read.is_none());
        }
        // Repeated checks must not push other entries out of the report.
        let noted = ctx.frame_diagnostics.lock().unwrap().len();
        assert_eq!(noted, 1);
        let result = session_focus_with(
            &ctx,
            &profile,
            false,
            |board| board.focus_files_ready(&ctx, |_| Ok(true)),
            |_, _, _| {
                Ok(LiveFocus {
                    distance: BslFocusDistance {
                        mm: 96.75,
                        table_sha256: "test".into(),
                    },
                    diode_supported: true,
                })
            },
        );
        assert_eq!(result.unwrap().distance.mm, 96.75);
    }

    #[test]
    fn a_laser_that_never_starts_answering_is_reported_as_a_failed_read() {
        let (ctx, _) = retry_context();
        let mut session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() else {
            panic!()
        };
        assert_eq!(board.focus_files_ready(&ctx, |_| Ok(false)), Err(STARTING));
        board.files_silent_since = Instant::now().checked_sub(STARTUP_LIMIT);
        assert_eq!(
            board.focus_files_ready(&ctx, |_| Ok(false)),
            Err(READ_FAILED)
        );
        // An answer starts the count again.
        assert_eq!(board.focus_files_ready(&ctx, |_| Ok(true)), Ok(()));
        assert_eq!(board.focus_files_ready(&ctx, |_| Ok(false)), Err(STARTING));
    }

    #[test]
    fn an_ignored_focus_read_leaves_its_code_in_the_report() {
        let (ctx, _) = retry_context();
        focus_read_failed(&ctx, "files", "[bsl_file_timeout] private data");
        let entries = ctx.frame_diagnostics.lock().unwrap();
        let message = &entries.back().unwrap().message;
        assert!(message.contains("bsl_file_timeout"));
        assert!(!message.contains("private data"));
    }

    #[test]
    fn focus_read_waits_out_a_brief_status_tick() {
        let (ctx, profile) = retry_context();
        std::thread::scope(|scope| {
            let job = ctx.job.lock().unwrap();
            let worker = scope.spawn(|| {
                session_focus_with(
                    &ctx,
                    &profile,
                    true,
                    |_| Ok(()),
                    |_, _, _| Err(TABLE_MISMATCH),
                )
            });
            std::thread::sleep(Duration::from_millis(20));
            drop(job);
            assert_eq!(
                worker.join().unwrap().err().unwrap().message,
                TABLE_MISMATCH
            );
        });
    }

    #[test]
    fn focus_recovers_on_third_read_and_caches_only_the_verified_result() {
        let (ctx, profile) = retry_context();
        let mut attempts = 0;
        let result = session_focus_with(
            &ctx,
            &profile,
            false,
            |_| Ok(()),
            |port, _, cancelled| {
                assert_eq!(port, "test");
                assert!(!cancelled());
                assert!(ctx.job.try_lock().unwrap().is_none());
                assert!(ctx.session.try_lock().is_ok());
                attempts += 1;
                if attempts < 3 {
                    return Err(READ_FAILED);
                }
                Ok(LiveFocus {
                    distance: BslFocusDistance {
                        mm: 96.75,
                        table_sha256: "test".into(),
                    },
                    diode_supported: true,
                })
            },
        );
        assert_eq!(result.unwrap().distance.mm, 96.75);
        assert_eq!(attempts, 3);
        assert_eq!(
            session_focus(&ctx, &profile, false).unwrap().distance.mm,
            96.75
        );
    }

    #[test]
    fn focus_does_not_retry_invalid_parameters_or_a_different_controller() {
        for error in [
            TABLE_MISSING,
            TABLE_MISMATCH,
            INVALID_FOCUS,
            MULTIPLE,
            STOPPED,
        ] {
            let (ctx, profile) = retry_context();
            let mut attempts = 0;
            let result = session_focus_with(
                &ctx,
                &profile,
                true,
                |_| Ok(()),
                |_, _, _| {
                    attempts += 1;
                    Err(error)
                },
            );
            assert_eq!(result.err().unwrap().message, error);
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn focus_stop_between_reads_prevents_another_attempt() {
        let (ctx, profile) = retry_context();
        let mut attempts = 0;
        let result = session_focus_with(
            &ctx,
            &profile,
            false,
            |_| Ok(()),
            |_, _, _| {
                attempts += 1;
                let lock = ctx.session.lock().unwrap();
                let Some(MachineSessionHandle::Bsl(board)) = lock.as_ref() else {
                    panic!()
                };
                board.wait.as_ref().unwrap().cancel.send(()).unwrap();
                Err(READ_FAILED)
            },
        );
        assert_eq!(result.err().unwrap().message, STOPPED);
        assert_eq!(attempts, 1);
    }

    #[test]
    fn focus_retry_releases_both_locks_and_responds_to_stop() {
        let (ctx, profile) = retry_context();
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|s| {
            let worker = s.spawn(|| {
                session_focus_with(
                    &ctx,
                    &profile,
                    true,
                    |_| Ok(()),
                    |_, _, cancelled| {
                        tx.send(()).unwrap();
                        let start = Instant::now();
                        while !cancelled() {
                            assert!(start.elapsed() < Duration::from_secs(3));
                            std::thread::yield_now();
                        }
                        Err(READ_FAILED)
                    },
                )
            });
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(ctx.job.try_lock().unwrap().is_none());
            let lock = ctx.session.try_lock().unwrap();
            let Some(MachineSessionHandle::Bsl(board)) = lock.as_ref() else {
                panic!()
            };
            board
                .wait
                .as_ref()
                .unwrap()
                .ask_to_stop(true, Duration::from_secs(2))
                .unwrap();
            drop(lock);
            assert_eq!(worker.join().unwrap().err().unwrap().message, STOPPED);
        });
    }

    #[test]
    fn profile_refresh_during_retry_cannot_reinstall_obsolete_focus() {
        let (ctx, profile) = retry_context();
        let result = session_focus_with(
            &ctx,
            &profile,
            true,
            |_| Ok(()),
            |_, _, _| {
                crate::ops::machine::refresh_bsl_session(&ctx);
                Err(TABLE_MISMATCH)
            },
        );
        assert_eq!(result.err().unwrap().message, STOPPED);
        let session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Bsl(board)) = session.as_ref() else {
            panic!()
        };
        assert!(board.focus_read.is_none());
        assert!(board.wait.is_none());
    }

    #[test]
    fn focus_retry_after_job_caches_failure_only_until_profile_refresh() {
        let (ctx, profile) = retry_context();
        let mut attempts = 0;
        let r = session_focus_with(
            &ctx,
            &profile,
            true,
            |_| Ok(()),
            |_, _, _| {
                attempts += 1;
                Err(READ_FAILED)
            },
        );
        assert_eq!(r.err().unwrap().message, READ_FAILED);
        assert_eq!(attempts, 3);
        assert_eq!(
            session_focus(&ctx, &profile, false).err().unwrap().message,
            READ_FAILED
        );
        crate::ops::machine::refresh_bsl_session(&ctx);
        let session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Bsl(board)) = session.as_ref() else {
            panic!()
        };
        assert!(board.focus_read.is_none());
    }

    #[test]
    fn focus_preparation_requires_acknowledgement_and_honors_stop() {
        let ctx = ServiceContext::new();
        let profile = MachineProfile {
            firmware_type: "bsl".to_owned(),
            ..Default::default()
        };
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.active_profile_id = Some(profile.id);
            settings.machine_profiles = vec![profile.clone()];
        }
        let setup = Setup {
            profile,
            tolerance_mm: 0.25,
            axis: 1,
            half_mm: 3200,
            camera: String::new(),
            files: Files {
                reference: PathBuf::new(),
                table: PathBuf::new(),
            },
        };
        let (_cancel, requests) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let run = Run {
            work_light: None,
            guard: beambench_galvo::bsl::cover::FocusGuard::standalone(&"a".repeat(64)).unwrap(),
            ctx: &ctx,
            setup: &setup,
            port: "test".into(),
            generation: 0,
            epoch: ctx.session_epoch.load(Ordering::Acquire),
            requests,
            stopped: Cell::new(false),
            capture: FocusCapture::default(),
            _release: release,
        };
        let acked = run
            .prepare(|_| Ok(()))
            .unwrap_or_else(|_| panic!("expected acknowledgement"));
        assert!(acked.prepare(|_| Err("No acknowledgement".into())).is_err());
        assert!(matches!(
            released.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));

        for before in [false, true] {
            let (_cancel, requests) = mpsc::channel();
            let (release, _released) = mpsc::channel();
            let run = Run {
                work_light: None,
                guard: beambench_galvo::bsl::cover::FocusGuard::standalone(&"a".repeat(64))
                    .unwrap(),
                ctx: &ctx,
                setup: &setup,
                port: "test".into(),
                generation: 0,
                epoch: ctx.session_epoch.load(Ordering::Acquire),
                requests,
                stopped: Cell::new(false),
                capture: FocusCapture::default(),
                _release: release,
            };
            assert!(
                run.prepare(|_| {
                    assert!(!before, "must not center after Stop");
                    ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
                    Ok(())
                })
                .is_err()
            );
        }
    }

    #[test]
    fn factory_focus_checks_both_controller_files_and_rejects_ambiguous_diode_settings() {
        use beambench_galvo::bsl::{board_files::BoardFile, settings_file::encode_settings};
        let mut files = vec![
            BoardFile {
                path: "ccd/calib1/hcalib.cfg".into(),
                bytes: b"table".to_vec(),
            },
            BoardFile {
                path: "config/uiparam.cfg".into(),
                bytes: encode_settings(
                    &json!({"fBestFocalDistance":115.5, "fBestFocalDistance_B":0.}),
                ),
            },
        ];
        for kind in [GalvoSourceKind::Fiber, GalvoSourceKind::Diode] {
            assert!(verify_factory_files(&files, "table", 115.5, kind).is_ok());
            assert!(verify_factory_files(&files, "wrong", 115.5, kind).is_err());
            assert!(verify_factory_files(&files, "table", 80., kind).is_err());
            assert!(verify_factory_files(&files[..1], "table", 115.5, kind).is_err());
            assert!(verify_factory_files(&files[1..], "table", 115.5, kind).is_err());
        }
        files[1].bytes =
            encode_settings(&json!({"fBestFocalDistance":115.5,"fBestFocalDistance_B":125.}));
        assert!(verify_factory_files(&files, "table", 115.5, GalvoSourceKind::Diode).is_err());
        files[1].bytes.clear();
        assert!(verify_factory_files(&files, "table", 115.5, GalvoSourceKind::Fiber).is_err());
    }

    #[test]
    fn connection_reads_live_focus_without_editing_an_older_g3_profile() {
        use beambench_core::galvo::{BslImportRecord, GalvoSource};
        use beambench_galvo::bsl::{board_files::BoardFile, settings_file::encode_settings};
        let table =
            b"[HCALIB]\nPointCount=3\nPoint0=1000,800,200\nPoint1=1000,900,120\nPoint2=1000,1000,0";
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        let g = profile.galvo.get_or_insert_with(Default::default);
        g.g3_import = Some(BslImportRecord {
            schema_version: 1,
            imported_at: "old".into(),
            provenance: vec![],
            unresolved: vec![],
        });
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-2400);
        g.sources = vec![
            GalvoSource {
                id: "red".into(),
                kind: GalvoSourceKind::Fiber,
                ..Default::default()
            },
            GalvoSource {
                id: "blue".into(),
                kind: GalvoSourceKind::Diode,
                ..Default::default()
            },
        ];
        let before = profile.clone();
        let mut files = vec![
            BoardFile {
                path: "ccd/calib1/hcalib.cfg".into(),
                bytes: table.to_vec(),
            },
            BoardFile {
                path: "config/uiparam.cfg".into(),
                bytes: encode_settings(&json!({"fBestFocalDistance": 96.75})),
            },
        ];
        let live = parse_live_focus(&files, table).unwrap();
        let status = factory_status(&profile, Some(table), &live);
        assert_eq!(status.imported_distance_mm, Some(96.75));
        assert_eq!(status.factory_sources.unwrap(), ["red", "blue"]);
        assert_eq!(profile, before);
        assert!(parse_live_focus(&files, b"other laser").is_err());
        assert!(parse_live_focus(&files[..1], table).is_err());
        for bad in [0., -2., 201.] {
            files[1].bytes = encode_settings(&json!({"fBestFocalDistance":bad}));
            assert!(parse_live_focus(&files, table).is_err());
        }
        files[1].bytes =
            encode_settings(&json!({"fBestFocalDistance":102.5, "fBestFocalDistance_B":103.}));
        let live = parse_live_focus(&files, table).unwrap();
        assert!(factory_status(&profile, Some(table), &live).separate_diode_focus);
        assert_eq!(
            factory_status(&profile, Some(table), &live)
                .factory_sources
                .unwrap(),
            ["red"]
        );
        assert_eq!(profile, before);
        if factory_mode(&profile) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("table");
            std::fs::write(&path, table).unwrap();
            let setup = Setup {
                profile,
                axis: 1,
                half_mm: -2400,
                tolerance_mm: 0.25,
                camera: "camera".into(),
                files: Files {
                    table: dir.path().join("old"),
                    reference: dir.path().join("saved"),
                },
            };
            assert_eq!(
                focus_plan(&setup, "red", Some(path.clone()), Some(&live))
                    .unwrap()
                    .target,
                102.5
            );
            assert!(focus_plan(&setup, "blue", Some(path.clone()), Some(&live)).is_err());
            assert!(focus_plan(&setup, "red", Some(path), None).is_err());
            assert_eq!(setup.profile, before);
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn factory_focus_resolves_imported_sources_without_any_manual_reference() {
        use beambench_core::galvo::{BslFocusDistance, GalvoSource};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("setup.cfg");
        let table =
            b"[HCALIB]\nPointCount=3\nPoint0=1000,800,200\nPoint1=1000,900,120\nPoint2=1000,1000,0";
        std::fs::write(&path, table).unwrap();
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        let g = profile.galvo.get_or_insert_with(Default::default);
        g.g3_focus_distance = Some(BslFocusDistance {
            mm: 108.,
            table_sha256: format!("{:x}", Sha256::digest(table)),
        });
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-2400);
        g.sources = vec![
            GalvoSource {
                id: "primary".into(),
                kind: GalvoSourceKind::Fiber,
                ..Default::default()
            },
            GalvoSource {
                id: "second".into(),
                kind: GalvoSourceKind::Diode,
                ..Default::default()
            },
        ];
        let mut setup = Setup {
            profile,
            axis: 1,
            half_mm: -2400,
            tolerance_mm: 0.25,
            camera: "camera".into(),
            files: Files {
                table: tmp.path().join("old.cfg"),
                reference: tmp.path().join("save.json"),
            },
        };
        let live = LiveFocus {
            distance: setup
                .profile
                .galvo
                .as_ref()
                .unwrap()
                .g3_focus_distance
                .clone()
                .unwrap(),
            diode_supported: true,
        };
        let status = factory_status(&setup.profile, Some(table), &live);
        assert_eq!(status.factory_sources.unwrap(), ["primary", "second"]);
        assert!(status.sources.is_empty());
        assert_eq!(imported_target(&setup.profile, table), Some((108., 910.)));
        assert_eq!(imported_target(&setup.profile, b"changed"), None);
        assert!(
            factory_status(&setup.profile, None, &live)
                .factory_sources
                .unwrap()
                .is_empty()
        );
        assert!(factory_source(&setup.profile, "unknown").is_none());
        if factory_mode(&setup.profile) {
            for id in ["primary", "second"] {
                let plan = focus_plan(&setup, id, Some(path.clone()), Some(&live)).unwrap();
                assert_eq!(plan.target, 108.);
                assert!(matches!(plan.origin, PlanOrigin::Imported(_)));
            }
            std::fs::write(&setup.files.reference, b"stale").unwrap();
            std::fs::write(&setup.files.table, b"old").unwrap();
            assert!(focus_plan(&setup, "primary", Some(path.clone()), Some(&live)).is_ok());
            assert!(focus_plan(&setup, "primary", None, Some(&live)).is_err());
            assert!(focus_plan(&setup, "unknown", Some(path.clone()), Some(&live)).is_err());
            std::fs::write(&path, b"different").unwrap();
            assert!(focus_plan(&setup, "primary", Some(path), Some(&live)).is_err());
        }
        let g = setup.profile.galvo.as_mut().unwrap();
        g.cover_check_disabled = true;
        assert_eq!(
            factory_source(&setup.profile, "primary"),
            Some(GalvoSourceKind::Fiber)
        );
        for bad in [-1., 0., 201., f64::NAN, f64::INFINITY] {
            setup
                .profile
                .galvo
                .as_mut()
                .unwrap()
                .g3_focus_distance
                .as_mut()
                .unwrap()
                .mm = bad;
            assert_eq!(imported_target(&setup.profile, table), None);
        }
    }

    #[test]
    fn imported_distance_only_compares_with_its_own_table_and_keeps_saves_separate() {
        let table = b"[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let mut profile = MachineProfile::default();
        let digest = format!("{:x}", Sha256::digest(table));
        profile
            .galvo
            .get_or_insert_with(Default::default)
            .g3_focus_distance = Some(beambench_core::galvo::BslFocusDistance {
            mm: 100.5,
            table_sha256: digest.clone(),
        });
        let empty = reference_status(&profile, Some(table), None);
        assert_eq!(empty.imported_distance_mm, Some(100.5));
        assert!(empty.sources.is_empty());
        let saved = merged(
            None,
            "port",
            "machine",
            digest.clone(),
            "fiber",
            (Some(900.), None),
        );
        let saved = merged(
            Some(saved),
            "port",
            "machine",
            digest,
            "diode",
            (None, Some(pilots(920.))),
        );
        let status = reference_status(&profile, Some(table), Some(&saved));
        assert_eq!(status.saved_heights_mm["fiber"], 100.);
        assert_eq!(status.saved_heights_mm["diode"], 80.);
        let changed = reference_status(&profile, Some(b"another table"), None);
        assert_eq!(changed.imported_distance_mm, None);
        assert!(changed.saved_heights_mm.is_empty());
    }

    #[test]
    fn saves_a_stable_blue_spot_with_a_separate_red_pointer_but_rejects_ambiguity() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let mut frame = image::RgbImage::new(3264, 2448);
        let paint = |img: &mut image::RgbImage, y: u32, halo| {
            for i in 992_u32..=1008 {
                for j in y - 8..=y + 8 {
                    let core = i.abs_diff(1000) < 4 && j.abs_diff(y) < 4;
                    img.put_pixel(i, j, image::Rgb(if core { [255; 3] } else { halo }));
                }
            }
        };
        paint(&mut frame, 830, [240, 20, 30]);
        assert!(focus_sample(table, &frame).is_err());
        paint(&mut frame, 900, [0, 25, 230]);
        assert_eq!(check_pilots(table, &frame, 900.), PilotCheck::Separated);
        let sample = focus_sample(table, &frame).unwrap();
        assert_eq!(agree(&[sample; 3]).unwrap(), (Some(900.), None));
        paint(&mut frame, 950, [0, 25, 230]);
        assert!(focus_sample(table, &frame).is_err());
    }

    #[test]
    fn saved_blue_can_converge_to_the_saved_pair_but_cannot_switch_back() {
        let locked = Cell::new(false);
        assert_eq!(
            saved_sample_height(&locked, 100., None, || Ok(99.)),
            Ok(99.)
        );
        assert_eq!(
            saved_sample_height(&locked, 100., Some(0.5), || Ok(99.4)),
            Ok(99.5)
        );
        assert_eq!(
            saved_sample_height(&locked, 100., Some(0.), || panic!()),
            Ok(100.)
        );
        assert!(saved_sample_height(&locked, 100., None, || Ok(100.)).is_err());
    }

    #[test]
    fn no_lift_step_with_an_unstable_initial_reading() {
        for second in [f64::NAN, 96., 88., 92.1] {
            let mut readings = [93., second].into_iter();
            assert!(
                converge(0.25, 92., 2., || Ok(readings.next().unwrap()), |_| panic!()).is_err()
            );
        }
    }

    #[test]
    fn checks_direction_then_closes_the_loop_in_both_directions() {
        for start in [53.0, 131.5] {
            let height = Cell::new(start);
            let mut steps = Vec::new();
            let report = converge(
                0.25,
                92.04,
                2.,
                || Ok(height.get()),
                |delta| {
                    steps.push(delta);
                    height.set(height.get() + delta);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(steps[0].abs(), 0.2);
            assert!(steps.iter().all(|s| s.abs() <= 2.0));
            assert!(report.residual_mm.abs() <= 0.25);
            assert_eq!(report.moves as usize, steps.len());
        }
    }

    #[test]
    fn never_retries_a_stalled_reversed_or_unobserved_move() {
        for next in [130., 130.5, f64::NAN] {
            let mut frames = [130., 130., next].into_iter();
            let mut moves = 0;
            assert!(
                converge(
                    0.25,
                    100.,
                    2.,
                    || Ok(frames.next().unwrap()),
                    |_| {
                        moves += 1;
                        Ok(())
                    }
                )
                .is_err()
            );
            assert_eq!(moves, 1);
        }
        let mut frames = [Ok(130.), Ok(130.), Err("Spot lost.".into())].into_iter();
        assert_eq!(
            converge(0.25, 100., 2., || frames.next().unwrap(), |_| Ok(())).unwrap_err(),
            "Spot lost."
        );
    }

    #[test]
    fn verifies_small_final_corrections_at_rest() {
        let mut readings = [0.26, 0.26, 0.23, 0.21].into_iter();
        let result = converge(0.25, 0., 1., || Ok(readings.next().unwrap()), |_| Ok(())).unwrap();
        assert_eq!(result.moves, 1);
        assert_eq!(result.residual_mm, -0.21);

        let mut readings = [0.26, 0.26, 0.23, 0.28].into_iter();
        let mut moves = 0;
        let failed = converge(
            0.25,
            0.,
            1.,
            || Ok(readings.next().unwrap()),
            |_| {
                moves += 1;
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert_eq!(moves, 1);
    }

    fn pilots(row_px: f64) -> bsl_height::compact::CompactReference {
        bsl_height::compact::CompactReference {
            row_px,
            blue_from_red_px: [4., -5.],
        }
    }

    #[test]
    fn a_focus_position_is_what_every_picture_agrees_on() {
        // Readings every picture has are averaged.
        let (row, compact) = agree(&[
            (Some(900.2), Some(pilots(898.))),
            (Some(900.4), Some(pilots(898.3))),
            (Some(900.6), Some(pilots(898.6))),
        ])
        .unwrap();
        assert!((row.unwrap() - 900.4).abs() < 1e-9);
        assert!((compact.unwrap().row_px - 898.3).abs() < 1e-9);
        // A reading one picture lacks is left out.
        let (row, compact) =
            agree(&[(Some(900.), Some(pilots(898.))), (None, Some(pilots(898.)))]).unwrap();
        assert_eq!((row, compact), (None, Some(pilots(898.))));
        // Pictures that disagree, or show no spot at all, save nothing.
        assert!(agree(&[(Some(900.), None), (Some(901.5), None)]).is_err());
        assert!(agree(&[(None, Some(pilots(898.))), (None, Some(pilots(899.5)))]).is_err());
        assert!(agree(&[(None, None), (Some(900.), None)]).is_err());
    }

    #[test]
    fn saving_one_source_keeps_the_other_and_replaces_its_own() {
        let first = merged(
            None,
            "port a",
            "id a",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        assert_eq!(first.sources(), ["fiber"]);
        assert!(first.height_increases_up);
        let both = merged(
            Some(first.clone()),
            "port b",
            "id a",
            "table".into(),
            "diode",
            (None, Some(pilots(898.))),
        );
        assert_eq!(both.sources(), ["diode", "fiber"]);
        assert_eq!(both.controller_port, "port b");
        assert_eq!(both.source_rows_px["fiber"], 900.);
        // A source saved again loses the reading the new pictures do not have.
        let again = merged(
            Some(both.clone()),
            "port b",
            "id a",
            "table".into(),
            "fiber",
            (None, Some(pilots(897.))),
        );
        assert!(!again.source_rows_px.contains_key("fiber"));
        assert_eq!(again.compact_pilots["fiber"], pilots(897.));
        assert_eq!(again.compact_pilots["diode"], pilots(898.));
        // References for another height table are not carried over.
        let other = merged(
            Some(both),
            "port b",
            "id a",
            "new table".into(),
            "fiber",
            (Some(1.), None),
        );
        assert_eq!(other.sources(), ["fiber"]);
        // What is saved is what autofocus reads back.
        let text = serde_json::to_string(&again).unwrap();
        assert_eq!(serde_json::from_str::<Calibration>(&text).unwrap(), again);
    }

    #[test]
    fn names_focus_files_after_the_camera() {
        assert_eq!(focus_key("camera-native:0").as_deref(), Some("0"));
        assert_eq!(focus_key("camera-native:007").as_deref(), Some("7"));
        assert_eq!(
            focus_key("camera-native:0x14aa00c4-2").as_deref(),
            Some("0x14aa00c4-2")
        );
        for camera in [
            "camera-native:",
            "camera-native:../up",
            "camera-native:a b",
            "camera-mock-overhead",
        ] {
            assert_eq!(focus_key(camera), None, "{camera}");
        }
        assert_eq!(
            focus_key(&format!("camera-native:{}", "a".repeat(65))),
            None
        );
    }

    #[test]
    fn hands_the_windows_focus_image_to_the_waiting_run() {
        let ctx = ServiceContext::new();
        let mut events = ctx.events.subscribe();
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        let event: serde_json::Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["type"], "bsl.focus_frame.requested");
        assert_eq!(event["payload"]["request_id"], request.as_str());
        assert_eq!(event["payload"]["camera_id"], "camera-native:bsl");

        // An answer to another request is refused and the run keeps waiting.
        assert!(complete_focus_frame(&ctx, "other", Ok(vec![1])).is_err());
        assert!(rx.try_recv().is_err());
        complete_focus_frame(&ctx, &request, Ok(vec![1, 2, 3])).unwrap();
        assert_eq!(await_frame(&rx, &|| false).unwrap(), vec![1, 2, 3]);
        assert!(complete_focus_frame(&ctx, &request, Ok(vec![1])).is_err());

        // The window's own failure reaches the run as it is.
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        complete_focus_frame(&ctx, &request, Err("Camera not found.".into())).unwrap();
        assert_eq!(
            await_frame(&rx, &|| false).unwrap_err(),
            "Camera not found."
        );
    }

    #[test]
    fn stops_waiting_for_a_focus_image_on_stop() {
        let ctx = ServiceContext::new();
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        assert_eq!(await_frame(&rx, &|| true).unwrap_err(), STOPPED);
        abandon_window_frame(&ctx, &request);
        assert!(complete_focus_frame(&ctx, &request, Ok(vec![1])).is_err());
        // A newer request replaces a stale one.
        let (stale, _stale_rx) = request_window_frame(&ctx, "camera-native:bsl");
        let (request, rx) = request_window_frame(&ctx, "camera-native:bsl");
        assert!(complete_focus_frame(&ctx, &stale, Ok(vec![1])).is_err());
        complete_focus_frame(&ctx, &request, Ok(vec![9])).unwrap();
        assert_eq!(await_frame(&rx, &|| false).unwrap(), vec![9]);
    }

    #[test]
    fn requires_two_final_readings_and_handles_stop() {
        let mut frames = [91.95, 92.08].into_iter();
        assert_eq!(
            converge(0.25, 92., 2., || Ok(frames.next().unwrap()), |_| panic!())
                .unwrap()
                .moves,
            0
        );
        let mut frames = [92., 93.].into_iter();
        assert!(converge(0.25, 92., 2., || Ok(frames.next().unwrap()), |_| panic!()).is_err());
        assert!(converge(0.25, 92., 2., || Ok(97.), |_| Err("Stopped".into())).is_err());
    }

    #[test]
    fn migrates_legacy_macos_and_numeric_focus_files_to_canonical_camera_key() {
        // 1. macOS legacy 0x<loc><vid><pid> -> uvc-<vid>-<pid>.
        let dir = std::env::temp_dir().join(format!("beambench-autofocus-mac-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_ref = dir.join("g3-0x1422200c45636d-focus.json");
        let legacy_table = dir.join("g3-0x1422200c45636d-height.cfg");
        std::fs::write(&legacy_ref, "{\"test\":true}").unwrap();
        std::fs::write(&legacy_table, "height-table").unwrap();

        let files = resolve_focus_files_in_dir(&dir, "uvc-0c45-636d", true);
        assert_eq!(files.reference, dir.join("g3-uvc-0c45-636d-focus.json"));
        assert_eq!(files.table, dir.join("g3-uvc-0c45-636d-height.cfg"));
        assert_eq!(
            std::fs::read_to_string(&files.reference).unwrap(),
            "{\"test\":true}"
        );
        assert_eq!(
            std::fs::read_to_string(&files.table).unwrap(),
            "height-table"
        );
        assert!(!legacy_ref.exists());
        assert!(!legacy_table.exists());
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Windows/Linux legacy numeric -> usb-<vid>-<pid>-mi00 for the BSL factory camera.
        let dir = std::env::temp_dir().join(format!("beambench-autofocus-win-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_ref = dir.join("g3-0-focus.json");
        let legacy_table = dir.join("g3-0-height.cfg");
        std::fs::write(&legacy_ref, "{\"source\":\"fiber\"}").unwrap();
        std::fs::write(&legacy_table, "win-table").unwrap();

        let files = resolve_focus_files_in_dir(&dir, "usb-0c45-636d-mi00", true);
        assert_eq!(
            files.reference,
            dir.join("g3-usb-0c45-636d-mi00-focus.json")
        );
        assert_eq!(
            std::fs::read_to_string(&files.reference).unwrap(),
            "{\"source\":\"fiber\"}"
        );
        assert_eq!(std::fs::read_to_string(&files.table).unwrap(), "win-table");
        assert!(!legacy_ref.exists());
        assert!(!legacy_table.exists());
        let _ = std::fs::remove_dir_all(&dir);

        // 3. Ambiguous multiple numeric legacy files are not blindly migrated.
        let dir =
            std::env::temp_dir().join(format!("beambench-autofocus-ambig-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("g3-0-focus.json"), "a").unwrap();
        std::fs::write(dir.join("g3-2-focus.json"), "b").unwrap();

        let files = resolve_focus_files_in_dir(&dir, "usb-0c45-636d-mi00", true);
        assert!(!files.reference.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unrelated_usb_camera_does_not_claim_legacy_numeric_autofocus_files() {
        let dir =
            std::env::temp_dir().join(format!("beambench-autofocus-other-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy_ref = dir.join("g3-0-focus.json");
        let legacy_table = dir.join("g3-0-height.cfg");
        std::fs::write(&legacy_ref, "{\"source\":\"fiber\"}").unwrap();
        std::fs::write(&legacy_table, "factory-table").unwrap();

        // An unrelated Logitech webcam (not FACTORY_CAMERA) must NOT claim legacy numeric files.
        let webcam_files = resolve_focus_files_in_dir(&dir, "usb-046d-085e-mi00", false);
        assert!(!webcam_files.reference.exists());
        assert!(!webcam_files.table.exists());
        assert!(legacy_ref.exists());
        assert!(legacy_table.exists());

        // When the factory camera is later identified, it claims the preserved legacy files.
        let factory_files = resolve_focus_files_in_dir(&dir, "usb-0c45-636d-mi00", true);
        assert!(factory_files.reference.exists());
        assert!(factory_files.table.exists());
        assert_eq!(
            std::fs::read_to_string(&factory_files.table).unwrap(),
            "factory-table"
        );
        assert!(!legacy_ref.exists());
        assert!(!legacy_table.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn focus_request_capture_rejects_emergency_stop_or_reconnect_during_camera_discovery() {
        let profile = MachineProfile::default();
        let settings = beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        // Emergency Stop fired during camera discovery must reject the FocusRequest.
        let stop_err = FocusRequest::capture_with_reconcile(&ctx, |ctx| {
            ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
        })
        .err()
        .expect("stop during camera discovery must cancel autofocus");
        assert!(stop_err.to_string().contains(STOPPED), "{stop_err}");

        // Session reconnect during camera discovery must also reject the FocusRequest.
        let epoch_err = FocusRequest::capture_with_reconcile(&ctx, |ctx| {
            ctx.session_epoch.fetch_add(1, Ordering::AcqRel);
        })
        .err()
        .expect("session change during camera discovery must cancel autofocus");
        assert!(epoch_err.to_string().contains(STOPPED), "{epoch_err}");

        // With no stop or reconnect, capture succeeds with the pre-discovery counters.
        let ok = FocusRequest::capture_with_reconcile(&ctx, |_| {}).unwrap();
        assert_eq!(
            ok.generation,
            ctx.emergency_stop_generation.load(Ordering::Acquire)
        );
        assert_eq!(ok.epoch, ctx.session_epoch.load(Ordering::Acquire));
    }

    #[test]
    fn autofocus_requires_the_saved_laser_even_if_only_one_board_is_attached() {
        use ControllerMatch::*;
        let mut saved = merged(
            None,
            "port a",
            "id a",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        assert_eq!(saved.controller("port b", "id a"), Same);
        assert_eq!(saved.controller("port b", "id b"), Different);
        assert_eq!(saved.controller("port a", "id b"), Different);
        let other = merged(
            Some(saved.clone()),
            "port b",
            "id b",
            "table".into(),
            "diode",
            (Some(901.), None),
        );
        assert_eq!(other.sources(), ["diode"]);
        saved.controller_fingerprint = None;
        assert_eq!(saved.controller("port a", "id a"), Same);
        assert_eq!(saved.controller("port b", "id b"), Confirm);
        let other = merged(
            Some(saved.clone()),
            "port b",
            "id b",
            "table".into(),
            "diode",
            (Some(901.), None),
        );
        assert_eq!(other.sources(), ["diode"]);
        let fallback = format!("{:x}", Sha256::digest("usb port port a"));
        saved.controller_fingerprint = Some(fallback.clone());
        assert_eq!(saved.controller("port a", &fallback), Same);
        assert_eq!(saved.controller("port b", "id b"), Confirm);
        saved.controller_port.clear();
        assert_eq!(saved.controller("port b", "id b"), Different);
    }

    #[test]
    fn confirmation_requires_exactly_one_controller_at_the_connected_port() {
        use beambench_galvo::usb_identity::{GalvoUsbBoardHint, GalvoUsbIdentity};
        let board = GalvoUsbIdentity {
            vendor_id: 0x04b4,
            product_id: 0x1004,
            usb_version: None,
            device_version: None,
            hint: GalvoUsbBoardHint::Bsl,
            manufacturer: None,
            product: None,
            device_class: 0,
            device_subclass: 0,
            device_protocol: 0,
            interfaces: vec![],
            bus_id: "00".into(),
            port_numbers: vec![1, 2],
            driver: None,
        };
        let port = board.port_path();
        assert!(single_controller(&port, &[]).is_err());
        assert!(single_controller("00 / 2", std::slice::from_ref(&board)).is_err());
        assert!(single_controller(&port, std::slice::from_ref(&board)).is_ok());
        let mut other = board.clone();
        other.port_numbers = vec![2];
        assert!(single_controller(&port, &[board, other]).is_err());
    }

    #[test]
    fn confirmation_is_specific_to_the_connection_and_reference() {
        let profile = MachineProfile::default();
        let mut saved = merged(
            None,
            "old",
            "id",
            "table".into(),
            "fiber",
            (Some(900.), None),
        );
        saved.controller_fingerprint = None;
        let key = confirmation_key(&profile, 1, "new", "id", &saved).unwrap();
        assert_ne!(
            key,
            confirmation_key(&profile, 2, "new", "id", &saved).unwrap()
        );
        assert_ne!(
            key,
            confirmation_key(&profile, 1, "new", "other", &saved).unwrap()
        );
        saved.source_rows_px.insert("fiber".into(), 910.);
        assert_ne!(
            key,
            confirmation_key(&profile, 1, "new", "id", &saved).unwrap()
        );
    }

    #[test]
    fn read_height_table_falls_back_to_setup_table_when_camera_copy_is_missing() {
        let dir =
            std::env::temp_dir().join(format!("beambench-autofocus-table-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = Files {
            reference: dir.join("g3-uvc-0c45-636d-focus.json"),
            table: dir.join("g3-uvc-0c45-636d-height.cfg"),
        };
        let setup_table = dir.join("setup-height.cfg");

        // Missing both -> NotFound.
        let err = read_height_table(Some(setup_table.clone()), &files).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);

        // Present in setup only -> falls back to setup table (matching bsl_focus_reference).
        std::fs::write(&setup_table, "setup-table").unwrap();
        assert_eq!(
            read_height_table(Some(setup_table.clone()), &files).unwrap(),
            b"setup-table"
        );

        // Present beside reference -> prefers camera-specific copy.
        std::fs::write(&files.table, "camera-table").unwrap();
        assert_eq!(
            read_height_table(Some(setup_table), &files).unwrap(),
            b"camera-table"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
