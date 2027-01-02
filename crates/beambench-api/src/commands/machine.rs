//! Machine connection and job control shared by both hosts.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use beambench_common::controller_choice::{ControllerConnectionResult, ControllerSelection};
use beambench_common::machine::{
    DiscoveryScanState, DiscoveryTcpTarget, DiscoveryUsbTarget, JobProgress,
    MachineConnectionTarget, SessionState,
};
use beambench_core::{CutEntry, MachineProfile, MachineProfileId, MacroDefinition, MaterialPreset};
use beambench_grbl::GrblSettingId;
use beambench_service::ops::job_recovery::continue_job::{
    self, JobContinuePlan, JobRecoverySummary,
};
use beambench_service::ops::{
    bsl_setup, discovery, galvo_field_cal_ops, galvo_io, galvo_lens_slots, galvo_red_dot, machine,
    profiles,
};
use beambench_service::persist;
use beambench_service::{ServiceContext, ServiceError};
use uuid::Uuid;

const CONTROLLER_CONNECTION_CHALLENGE_EXPIRY: Duration = Duration::from_secs(121);

pub fn schedule_controller_connection_expiry(
    svc: Arc<ServiceContext>,
    result: &ControllerConnectionResult,
) {
    let ControllerConnectionResult::Challenge { attempt_id, .. } = result else {
        return;
    };
    let attempt_id = attempt_id.clone();
    let _ = std::thread::spawn(move || {
        std::thread::sleep(CONTROLLER_CONNECTION_CHALLENGE_EXPIRY);
        if let Err(error) = machine::expire_controller_connection(&svc, &attempt_id) {
            tracing::warn!(%error, "Failed to expire controller connection challenge");
        }
    });
}

/// Runs a galvo setup step off the main thread: the steps read files and wait
/// for the settings lock.
pub async fn bsl_setup_task<T: Send + 'static>(
    svc: &Arc<ServiceContext>,
    step: impl FnOnce(&ServiceContext) -> Result<T, ServiceError> + Send + 'static,
) -> Result<T, String> {
    let svc = svc.clone();
    tokio::task::spawn_blocking(move || step(&svc).map_err(Into::into))
        .await
        .map_err(|error| format!("Galvo setup failed: {error}"))?
}

fn log_bsl_added(saved: &Result<MachineProfile, String>, kind: &str) {
    match saved {
        Ok(profile) => tracing::info!(profile = %profile.id, kind, "Galvo setup added a machine"),
        Err(error) => tracing::warn!(%error, kind, "Galvo setup could not add a machine"),
    }
}

pub fn import_macros_atomic<F>(
    svc: &ServiceContext,
    imported: Vec<MacroDefinition>,
    persist_macros: F,
) -> Result<Vec<MacroDefinition>, String>
where
    F: FnOnce(&[MacroDefinition]) -> Result<(), String>,
{
    let existing = svc.get_macros()?;
    let merged = merge_imported_macros(&existing, imported);
    persist_macros(&merged)?;
    svc.replace_macros(merged.clone())?;
    Ok(merged)
}

pub fn import_materials_atomic<F>(
    svc: &ServiceContext,
    imported: Vec<MaterialPreset>,
    persist_materials: F,
) -> Result<Vec<MaterialPreset>, String>
where
    F: FnOnce(&[MaterialPreset]) -> Result<(), String>,
{
    let existing = svc.get_materials()?;
    let merged = merge_imported_materials(&existing, imported);
    persist_materials(&merged)?;
    svc.replace_materials(merged.clone())?;
    Ok(merged)
}

fn merge_imported_macros(
    existing: &[MacroDefinition],
    imported: Vec<MacroDefinition>,
) -> Vec<MacroDefinition> {
    let mut merged = existing.to_vec();
    merged.extend(imported.into_iter().map(|mut macro_def| {
        macro_def.id = Uuid::new_v4();
        macro_def
    }));
    merged
}

/// Match complete recipes, ignoring only the generated library ID. A locally
/// edited recipe or a second operation with the same name stays distinct.
pub(crate) fn merge_imported_materials(
    existing: &[MaterialPreset],
    imported: Vec<MaterialPreset>,
) -> Vec<MaterialPreset> {
    let mut merged = existing.to_vec();
    let mut by_name = std::collections::HashMap::<String, Vec<usize>>::new();
    for (i, item) in existing.iter().enumerate() {
        by_name.entry(item.name.clone()).or_default().push(i);
    }
    for mut preset in imported {
        let same_name = by_name.entry(preset.name.clone()).or_default();
        if same_name.iter().any(|&i| {
            preset.id = merged[i].id;
            preset == merged[i]
        }) {
            continue;
        }
        preset.id = Uuid::new_v4();
        same_name.push(merged.len());
        merged.push(preset);
    }
    merged
}

#[test]
fn repeated_import_preserves_ids_and_different_recipes() {
    let first = MaterialPreset::default();
    let mut copy = first.clone();
    copy.id = Uuid::new_v4();
    let mut edited = copy.clone();
    edited.power_percent += 1.;
    let batch = vec![copy, edited.clone(), edited];
    let merged = merge_imported_materials(std::slice::from_ref(&first), batch.clone());
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0], first);
    assert_eq!(merge_imported_materials(&merged, batch), merged);
}

/// Add a named galvo laser with standard values and make it the active machine.
pub async fn add_basic_bsl(
    name: String,
    other_machine: Option<bool>,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    let other = other_machine.unwrap_or(false);
    let saved = bsl_setup_task(&svc, move |svc| bsl_setup::add_basic_bsl(svc, name, other)).await;
    log_bsl_added(&saved, "standard values");
    saved
}

/// Place the laser's own camera picture on the bed by framing one outline and
/// finding it in the camera.
pub async fn align_bsl_camera(
    svc: Arc<ServiceContext>,
) -> Result<beambench_common::CameraAlignment, String> {
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || discovery::align_bsl_camera(&svc, generation))
        .await
        .map_err(|e| format!("Aligning the laser's own camera failed: {e}"))?
        .map_err(String::from)
}

/// Linux: install the rule that lets this user open laser controllers over
/// USB. The desktop asks for the administrator password.
pub async fn allow_usb_access() -> Result<(), String> {
    tokio::task::spawn_blocking(beambench_service::ops::usb_access::allow_usb_access)
        .await
        .map_err(|e| format!("USB access task failed: {e}"))?
        .map_err(String::from)
}

/// Save a reviewed draft as a new, active galvo machine.
pub async fn apply_bsl_import(
    draft: bsl_setup::BslSetupDraft,
    name: String,
    other_machine: Option<bool>,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    let other = other_machine.unwrap_or(false);
    let saved = bsl_setup_task(&svc, move |svc| {
        bsl_setup::apply_bsl_import(svc, draft, name, other)
    })
    .await;
    log_bsl_added(&saved, "imported");
    saved
}

/// Save reviewed device-file machine profiles as new inactive profiles without changing the active profile.
pub fn apply_device_file_import(
    profiles: Vec<MachineProfile>,
    svc: Arc<ServiceContext>,
) -> Result<Vec<MachineProfile>, String> {
    profiles::apply_device_file_import(&svc, profiles).map_err(Into::into)
}

/// Apply a material preset to a caller-supplied seed entry without touching project state.
///
/// Used by the quality-test dialogs (Material/Focus/Interval) to compose seed values without
/// mutating the active project, plan cache, undo stack, or emitting layer-update events.
pub fn apply_material_preset_to_seed(
    svc: Arc<ServiceContext>,
    preset_id: String,
    seed: CutEntry,
) -> Result<(CutEntry, Vec<beambench_service::MaterialApplyWarning>), String> {
    let pid = Uuid::parse_str(&preset_id).map_err(|e| format!("Invalid UUID: {e}"))?;
    svc.apply_preset_to_seed(pid, seed)
}

/// Run camera-guided BSL autofocus for the named laser source and move the lift into focus.
pub async fn autofocus_bsl(
    svc: Arc<ServiceContext>,
    source: String,
) -> Result<discovery::FocusResult, String> {
    let request = discovery::FocusRequest::capture(&svc).map_err(String::from)?;
    tokio::task::spawn_blocking(move || discovery::autofocus_bsl(&svc, &source, request))
        .await
        .map_err(|e| format!("Autofocus failed: {e}"))?
        .map_err(String::from)
}

/// Back up the connected BSL board into an existing local directory.
pub async fn backup_bsl_board_to(
    svc: Arc<ServiceContext>,
    usb_path: Option<String>,
    path: String,
) -> Result<String, String> {
    bsl_setup_task(&svc, move |ctx| {
        let backup =
            bsl_setup::backup_bsl_board(ctx, usb_path.as_deref(), std::path::Path::new(&path))?;
        Ok(backup.to_string_lossy().into_owned())
    })
    .await
}

/// Open a direct USB connection to a Lihuiyu Nano or JCZ galvo controller, requiring galvo options for JCZ.
pub async fn begin_usb_controller_connection(
    motion: super::Motion,
    bus_id: String,
    device_address: u8,
    port_numbers: Vec<u8>,
    selection: ControllerSelection,
    galvo: Option<machine::GalvoConnectionOptions>,
    svc: Arc<ServiceContext>,
) -> Result<serde_json::Value, String> {
    let (result, skipped) = connect_usb_with_notice(
        motion,
        bus_id,
        device_address,
        port_numbers,
        selection,
        galvo,
        svc,
    )
    .await?;
    Ok(crate::routes::machine::connection_notice(
        serde_json::to_value(result).map_err(|e| e.to_string())?,
        skipped,
    ))
}

pub async fn connect_usb_with_notice(
    motion: super::Motion,
    bus_id: String,
    device_address: u8,
    port_numbers: Vec<u8>,
    selection: ControllerSelection,
    galvo: Option<machine::GalvoConnectionOptions>,
    svc: Arc<ServiceContext>,
) -> Result<(ControllerConnectionResult, bool), String> {
    tokio::task::spawn_blocking(move || {
        let (result, skipped) = machine::connect_with_motion(motion.0, || {
            machine::begin_usb_controller_connection(
                &svc,
                machine::BeginUsbControllerConnectionInput {
                    bus_id,
                    device_address,
                    port_numbers,
                    selection,
                    galvo,
                },
            )
        })
        .map_err(String::from)?;
        if matches!(result, ControllerConnectionResult::Connected { .. }) {
            galvo_io::ensure_monitor_if_stop_configured(&svc);
        }
        Ok((result, skipped))
    })
    .await
    .map_err(|error| format!("USB controller connection task failed: {error}"))?
}

/// Which sources of the active laser have a saved focus position.
pub async fn bsl_focus_reference(
    svc: Arc<ServiceContext>,
    retry: Option<bool>,
) -> Result<discovery::FocusReferenceStatus, String> {
    tokio::task::spawn_blocking(move || {
        discovery::bsl_focus_reference(&svc, retry.unwrap_or(false))
    })
    .await
    .map_err(|error| format!("Focus read failed: {error}"))?
    .map_err(String::from)
}

/// Return the imported BSL autofocus height table points for a profile without changing focus references.
pub async fn bsl_height_points(profile_id: MachineProfileId) -> Result<Vec<[f64; 3]>, String> {
    tokio::task::spawn_blocking(move || {
        bsl_setup::bsl_height_points(profile_id).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Reading height calibration failed: {e}"))?
}

/// True where a status read can work: everywhere, directly over USB.
pub fn bsl_status_available() -> bool {
    discovery::bsl_status_available()
}

/// Return whether this host supports controlling a connected BSL laser work light over USB.
pub fn bsl_work_light_configured() -> bool {
    discovery::bsl_work_light_configured()
}

/// Cancel an active machine discovery scan and return the updated discovery state.
pub fn cancel_machine_discovery(svc: Arc<ServiceContext>) -> Result<DiscoveryScanState, String> {
    discovery::cancel_discovery(&svc).map_err(Into::into)
}

/// Capture a bed photo from an idle Aliencell Wi-Fi controller and cache it for camera overlay use.
pub async fn capture_aliencell_camera(
    svc: Arc<ServiceContext>,
) -> Result<beambench_common::CameraFrameHandle, String> {
    tokio::task::spawn_blocking(move || {
        machine::capture_aliencell_camera(&svc).map_err(String::from)
    })
    .await
    .map_err(|error| format!("Aliencell camera capture task failed: {error}"))?
}

/// Capture a snapshot from an idle xTool V2 camera and cache it for overlay or alignment use.
pub async fn capture_xtool_v2_camera(
    camera_kind: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<beambench_common::CameraFrameHandle, String> {
    tokio::task::spawn_blocking(move || {
        machine::capture_xtool_v2_camera_by_name(&svc, camera_kind.as_deref()).map_err(String::from)
    })
    .await
    .map_err(|error| format!("xTool V2 camera capture task failed: {error}"))?
}

/// Run a stop-verification check on an idle connected BSL board and return the wait outcome.
pub async fn check_bsl_stop(svc: Arc<ServiceContext>) -> Result<discovery::WaitOutcome, String> {
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || discovery::check_bsl_stop(&svc, generation))
        .await
        .map_err(|e| format!("Stop check failed: {e}"))?
        .map_err(String::from)
}

/// Returns the structured error so the refusal details (`blocker`,
/// `needs_home`) reach the frontend.
pub async fn check_job_continue(svc: Arc<ServiceContext>) -> Result<JobContinuePlan, ServiceError> {
    tokio::task::spawn_blocking(move || continue_job::check_job_continue(&svc))
        .await
        .map_err(|error| ServiceError::internal(format!("Continue check task failed: {error}")))?
}

/// Clear all stored controller console log entries for the current session.
pub fn clear_console_log(svc: Arc<ServiceContext>) -> Result<(), String> {
    svc.clear_console_log()
}

/// Confirm the saved focus data belongs to this laser without moving it.
pub async fn confirm_bsl_focus_controller(
    svc: Arc<ServiceContext>,
    key: String,
) -> Result<discovery::FocusReferenceStatus, String> {
    tokio::task::spawn_blocking(move || discovery::confirm_bsl_focus_controller(&svc, &key))
        .await
        .map_err(|e| format!("Confirming the focus controller failed: {e}"))?
        .map_err(String::from)
}

/// Connect a discovered machine. Pass --confirm-motion to allow Home on connect.
pub fn connect_machine_candidate(
    candidate_id: String,
    record_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<SessionState, String> {
    let state = machine::connect_machine_with_record_id(
        &svc,
        machine::ConnectMachineInput {
            target: MachineConnectionTarget::DiscoveryCandidate { candidate_id },
        },
        record_id.as_deref(),
    )
    .map_err(String::from)?;
    galvo_io::ensure_monitor_if_stop_configured(&svc);
    Ok(state)
}

/// Connect at exactly the chosen port and speed, with no detection. Offered
/// for when the normal connection fails. Pass --confirm-motion to allow Home on connect.
pub fn connect_serial_manually(
    port_name: String,
    baud_rate: u32,
    controller: machine::ManualSerialController,
    confirmed_s_value_max: u32,
    svc: Arc<ServiceContext>,
) -> Result<ControllerConnectionResult, String> {
    machine::connect_serial_manually(
        &svc,
        machine::ManualSerialConnectionInput {
            port_name,
            baud_rate,
            controller,
            confirmed_s_value_max,
        },
    )
    .map_err(String::from)
}

/// Delete a lens slot from a BSL or JCZ profile while idle and disconnected on JCZ, returning the profile.
pub async fn delete_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot_id: String,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        galvo_lens_slots::delete_galvo_lens_slot(&svc, profile_id, &slot_id).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Deleting galvo lens slot failed: {e}"))?
}

/// Remove a saved machine position by id or index and return the remaining saved positions.
pub fn delete_saved_position(
    svc: Arc<ServiceContext>,
    id: Option<String>,
    index: Option<usize>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    let _settings_edit = svc.lock_settings_edits();
    let mut guard = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
    if let Some(id) = id {
        let before = guard.saved_positions.len();
        guard.saved_positions.retain(|position| position.id != id);
        if guard.saved_positions.len() == before {
            return Err("Position not found".to_string());
        }
    } else if let Some(index) = index {
        if index >= guard.saved_positions.len() {
            return Err("Position index out of bounds".to_string());
        }
        guard.saved_positions.remove(index);
    } else {
        return Err("Position id or index is required".to_string());
    }
    let positions = guard.saved_positions.clone();
    let settings = guard.clone();
    drop(guard);
    persist::save_settings(&settings).map_err(|e| format!("Failed to persist settings: {e}"))?;
    Ok(positions)
}

/// Wait for a single input pin toggle on an idle connected BSL or JCZ board and return its bit and polarity.
pub async fn detect_galvo_input_pin(
    timeout_ms: Option<u64>,
    svc: Arc<ServiceContext>,
) -> Result<galvo_io::DetectedGalvoPin, String> {
    tokio::task::spawn_blocking(move || {
        galvo_io::detect_galvo_input_pin(&svc, timeout_ms).map_err(Into::into)
    })
    .await
    .map_err(|error| format!("Detecting galvo input pin failed: {error}"))?
}

/// Discard any saved stopped-job recovery data and clear its last check status.
pub fn discard_job_recovery(svc: Arc<ServiceContext>) -> Result<(), ServiceError> {
    continue_job::discard_job_recovery(&svc)
}

/// Look for a galvo laser's saved settings on this computer.
pub async fn discover_bsl_setup(
    svc: Arc<ServiceContext>,
) -> Result<bsl_setup::BslSetupCandidates, String> {
    let found = bsl_setup_task(&svc, bsl_setup::discover_bsl_setup).await;
    match &found {
        Ok(found) => tracing::info!(
            import_supported = found.import_supported,
            saved_settings = found.parameter_roots.len(),
            "Galvo setup opened"
        ),
        Err(error) => tracing::warn!(%error, "Galvo setup could not start"),
    }
    found
}

/// Export a machine profile to a portable .bbprofile file, stripping host-local connection and camera data.
pub fn export_machine_profile(
    profile_id: MachineProfileId,
    path: String,
    svc: Arc<ServiceContext>,
) -> Result<(), String> {
    profiles::export_machine_profile_to_path(&svc, profile_id, &PathBuf::from(path))
        .map_err(Into::into)
}

/// Stop repeating a continuous frame after its active lap completes without aborting the current return path.
pub fn finish_framing(svc: Arc<ServiceContext>, frame_id: Uuid) -> Result<(), String> {
    machine::finish_framing(&svc, frame_id).map_err(Into::into)
}

/// Trace the rotary apex centerline and strip window with the red dot on an idle BSL or JCZ galvo laser.
pub async fn frame_galvo_rotary_centerline(
    svc: Arc<ServiceContext>,
) -> Result<Option<JobProgress>, String> {
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        machine::frame_galvo_rotary_centerline(&svc, generation).inspect(|progress| {
            if progress.is_some() {
                machine::spawn_job_tick_loop(Arc::clone(&svc));
            }
        })
    })
    .await
    .map_err(|e| format!("Galvo rotary centerline framing failed: {e}"))?
    .map_err(String::from)
}

/// Trace the open project or selected objects on the connected laser in rectangular, rubber-band, or contour mode.
#[allow(clippy::too_many_arguments)]
pub async fn frame_job(
    services: &super::Integrations,
    permitted: super::Laser,
    svc: Arc<ServiceContext>,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    laser_on_override: Option<bool>,
    feed_rate: Option<f64>,
    use_visible_source: Option<bool>,
) -> Result<JobProgress, ServiceError> {
    let tick_svc = svc.clone();
    let mode = frame_mode.unwrap_or_else(|| "rectangular".to_string());
    let ids = machine::frame_selection(selected_object_ids)?;
    let follow = (mode.clone(), ids.clone());
    let progress = tokio::task::spawn_blocking(move || {
        machine::with_automation_output(permitted.0, false, || {
            machine::frame_job_with_visible_source(
                &svc,
                &mode,
                &ids,
                laser_on_override.unwrap_or(false),
                feed_rate,
                use_visible_source,
            )
        })
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Frame start task failed: {error}")))??;
    if let Some(frame) = &progress.continuous_frame {
        super::agent::framing::follow(
            &tick_svc, services, frame.id, false, follow.0, follow.1, feed_rate,
        );
    }
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

/// Frames the part of the stopped job that is still to burn. Returns the
/// structured error so `needs_home` and `blocker` reach the frontend.
pub async fn frame_job_continue_remainder(
    svc: Arc<ServiceContext>,
    restart_line: usize,
) -> Result<JobProgress, ServiceError> {
    let tick_svc = svc.clone();
    let progress = tokio::task::spawn_blocking(move || {
        machine::with_automation_output(false, false, || {
            continue_job::frame_job_continue_remainder(&svc, restart_line)
        })
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Continue frame task failed: {error}")))??;
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

/// Burn a centered field-calibration grid on an idle flat BSL or JCZ galvo laser and return job progress.
pub async fn galvo_burn_field_cal_pattern(
    svc: Arc<ServiceContext>,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: Option<f64>,
    pulse_width_ns: Option<u32>,
    source_id: Option<String>,
) -> Result<JobProgress, String> {
    tokio::task::spawn_blocking(move || {
        galvo_field_cal_ops::galvo_burn_field_cal_pattern(
            &svc,
            size_mm,
            speed_mm_s,
            power_pct,
            frequency_khz,
            pulse_width_ns,
            source_id,
        )
        .inspect(|_| machine::spawn_job_tick_loop(Arc::clone(&svc)))
    })
    .await
    .map_err(|e| format!("Galvo field calibration grid burn failed: {e}"))?
    .map_err(String::from)
}

/// Burn a 10 to 80 mm reference square and center crosshair on an idle flat BSL or JCZ galvo laser.
pub async fn galvo_burn_red_dot_test_square(
    svc: Arc<ServiceContext>,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: Option<f64>,
    pulse_width_ns: Option<u32>,
    source_id: Option<String>,
) -> Result<JobProgress, String> {
    tokio::task::spawn_blocking(move || {
        galvo_red_dot::galvo_burn_red_dot_test_square(
            &svc,
            size_mm,
            speed_mm_s,
            power_pct,
            frequency_khz,
            pulse_width_ns,
            source_id,
        )
        .inspect(|_| machine::spawn_job_tick_loop(Arc::clone(&svc)))
    })
    .await
    .map_err(|e| format!("Galvo red-dot test square burn failed: {e}"))?
    .map_err(String::from)
}

/// Start continuous laser-off red-dot framing of a crosshair at the galvo field or job center.
pub async fn galvo_frame_center_crosshair(
    svc: Arc<ServiceContext>,
    arm_length_mm: Option<f64>,
    target: galvo_field_cal_ops::CrosshairTarget,
) -> Result<Option<JobProgress>, String> {
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        galvo_field_cal_ops::galvo_frame_center_crosshair(&svc, arm_length_mm, target, generation)
            .inspect(|progress| {
                if progress.is_some() {
                    machine::spawn_job_tick_loop(Arc::clone(&svc));
                }
            })
    })
    .await
    .map_err(|e| format!("Galvo center crosshair framing failed: {e}"))?
    .map_err(String::from)
}

/// Start continuous laser-off red-dot framing of the outer field-calibration square on an idle flat galvo laser.
pub async fn galvo_frame_field_cal_pattern(
    svc: Arc<ServiceContext>,
    size_mm: f64,
) -> Result<Option<JobProgress>, String> {
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        galvo_field_cal_ops::galvo_frame_field_cal_pattern(&svc, size_mm, generation).inspect(
            |progress| {
                if progress.is_some() {
                    machine::spawn_job_tick_loop(Arc::clone(&svc));
                }
            },
        )
    })
    .await
    .map_err(|e| format!("Galvo field calibration grid framing failed: {e}"))?
    .map_err(String::from)
}

/// Start or live-update laser-off red-dot framing of the test square with candidate offset and scale values.
pub async fn galvo_frame_red_dot_test_square(
    svc: Arc<ServiceContext>,
    size_mm: f64,
    offset_mm: [f64; 2],
    scale_pct: [f64; 2],
) -> Result<Option<JobProgress>, String> {
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        galvo_red_dot::galvo_frame_red_dot_test_square(
            &svc, size_mm, offset_mm, scale_pct, generation,
        )
        .inspect(|progress| {
            if progress.is_some() {
                machine::spawn_job_tick_loop(Arc::clone(&svc));
            }
        })
    })
    .await
    .map_err(|e| format!("Galvo red-dot test square framing failed: {e}"))?
    .map_err(String::from)
}

/// Turn the rotary motor on an idle BSL or JCZ galvo laser by signed motor steps and return whether it completed.
pub async fn galvo_rotary_turn(
    svc: Arc<ServiceContext>,
    steps: i64,
    steps_per_rotation: Option<f64>,
) -> Result<bool, String> {
    let epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        machine::galvo_rotary_turn(&svc, steps, steps_per_rotation, generation, epoch)
    })
    .await
    .map_err(|e| format!("Galvo rotary turn failed: {e}"))?
    .map_err(String::from)
}

/// Run a laser-off 360-degree rotary test turn in direction +1 or -1 on an idle GRBL controller.
pub async fn gcode_rotary_test_turn(
    svc: Arc<ServiceContext>,
    direction: i8,
    axis: Option<beambench_core::RotaryAxis>,
    mm_per_rotation: Option<f64>,
    reverse_direction: Option<bool>,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        machine::gcode_rotary_test_turn(&svc, direction, axis, mm_per_rotation, reverse_direction)
    })
    .await
    .map_err(|e| format!("G-code rotary test turn failed: {e}"))?
    .map_err(String::from)
}

/// Query and return controller identity metadata from an active GRBL session.
pub fn get_controller_info(svc: Arc<ServiceContext>) -> Result<HashMap<String, String>, String> {
    let mut guard = svc.session.lock().map_err(|e| format!("lock: {e}"))?;
    let session = guard.as_mut().ok_or("No active machine session")?;
    match session {
        beambench_service::runtime::MachineSessionHandle::Grbl(grbl) => {
            grbl.get_controller_info()
                .map_err(|e| format!("Failed to get controller info: {e}"))?;
            grbl.poll()
                .map_err(|e| format!("Failed to read controller info: {e}"))?;
            Ok(grbl.controller_info().clone())
        }
        _ => Err("Only GRBL sessions support controller info query".to_string()),
    }
}

/// Query and return all GRBL controller settings as a key-value map from an active GRBL session.
pub fn get_grbl_settings(svc: Arc<ServiceContext>) -> Result<HashMap<String, String>, String> {
    let mut guard = svc.session.lock().map_err(|e| format!("lock: {e}"))?;
    let session = guard.as_mut().ok_or("No active machine session")?;
    match session {
        beambench_service::runtime::MachineSessionHandle::Grbl(grbl) => {
            grbl.query_settings()
                .map_err(|e| format!("Failed to query settings: {e}"))?;
            grbl.poll()
                .map_err(|e| format!("Failed to read settings: {e}"))?;
            Ok(grbl.settings().as_string_map())
        }
        _ => Err("Only GRBL sessions support settings query".to_string()),
    }
}

/// Return summary details and any blocker for a saved stopped job, or null if none exists.
pub fn get_job_recovery(
    svc: Arc<ServiceContext>,
) -> Result<Option<JobRecoverySummary>, ServiceError> {
    continue_job::get_job_recovery(&svc)
}

/// Return whether the current session has trusted homed machine coordinates.
pub fn get_machine_coordinates_valid(svc: Arc<ServiceContext>) -> bool {
    machine::machine_coordinates_valid(&svc)
}

/// Return the latest machine discovery scan phase, status text, and found candidates.
pub fn get_machine_discovery_state(svc: Arc<ServiceContext>) -> Result<DiscoveryScanState, String> {
    discovery::get_discovery_state(&svc).map_err(Into::into)
}

/// Poll and return full runtime state including controller metadata, session status, and active job progress.
pub fn get_machine_runtime_state(
    svc: Arc<ServiceContext>,
) -> Result<machine::MachineRuntimeState, String> {
    machine::runtime_state(&svc).map_err(Into::into)
}

/// Return all saved named machine positions.
pub fn get_saved_positions(
    svc: Arc<ServiceContext>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    let guard = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
    Ok(guard.saved_positions.clone())
}

/// Poll idle connection health and return the current machine session state.
pub fn get_session_state(svc: Arc<ServiceContext>) -> Result<SessionState, String> {
    machine::session_state(&svc).map_err(Into::into)
}

/// Import a .bbprofile file as a new inactive machine profile with host-local fields stripped.
pub fn import_machine_profile(
    path: String,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    profiles::import_machine_profile_from_path(&svc, &PathBuf::from(path)).map_err(Into::into)
}

/// Commit exactly the converted presets shown in the preview, even if the
/// source file has since changed. Use the same atomic save as JSON import.
pub fn import_reviewed_material_presets(
    svc: Arc<ServiceContext>,
    presets: Vec<MaterialPreset>,
) -> Result<Vec<MaterialPreset>, String> {
    import_materials_atomic(&svc, presets, |presets| {
        persist::save_material_presets(presets)
            .map_err(|e| format!("Failed to persist materials: {e}"))
    })
}

/// Read one laser's saved settings into a draft. Nothing is saved.
pub async fn inspect_bsl_import(
    selection: bsl_setup::BslSetupSelection,
    record_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<bsl_setup::BslSetupDraft, String> {
    bsl_setup_task(&svc, move |ctx| {
        bsl_setup::inspect_bsl_import_with_record_id(ctx, selection, record_id.as_deref())
    })
    .await
}

pub async fn read_topwisdom_usb(
    svc: Arc<ServiceContext>,
) -> Result<beambench_service::ops::topwisdom::TopWisdomSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        let _gate = svc
            .controller_connection_gate
            .try_lock()
            .map_err(|_| "Wait for the connection change to finish.")?;
        if svc
            .session
            .try_lock()
            .map_err(|_| "Controller busy.")?
            .is_some()
        {
            return Err(
                "Disconnect the current controller before reading TopWisdom USB.".to_string(),
            );
        }
        if svc
            .pending_controller_connection
            .try_lock()
            .map_err(|_| "Controller busy.")?
            .is_some()
            || svc.job.try_lock().map_err(|_| "Job busy.")?.is_some()
        {
            return Err("Wait for the active job or connection to finish.".into());
        }
        beambench_service::ops::topwisdom::read_topwisdom_usb()
    })
    .await
    .map_err(|error| format!("TopWisdom USB inspection failed. {error}"))?
}

/// Inspect attached BSL-family USB devices and return formatted interface and endpoint summaries.
pub async fn inspect_bsl_usb() -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(|| {
        let boards = discovery::inspect_bsl_usb()?;
        Ok(boards.iter().map(ToString::to_string).collect())
    })
    .await
    .map_err(|error| format!("BSL USB inspection task failed: {error}"))?
}

/// Stop an active manual test fire on the connected controller, optionally validating the fire token.
pub fn laser_fire_stop(svc: Arc<ServiceContext>, token: Option<String>) -> Result<(), String> {
    if let Some(token) = token {
        return machine::laser_fire_stop(&svc, &token).map_err(Into::into);
    }
    // Pointer release while fire-on still owns the transport. The UI also
    // sends a tokened stop if acknowledgement won the race.
    svc.fire_stop_generation
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    Ok(())
}

/// Enumerate attached JCZ LMC USB boards in read-only mode without opening any device.
pub async fn list_jcz_usb_devices() -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(|| {
        let devices = machine::list_jcz_usb_devices().map_err(String::from)?;
        serde_json::to_value(devices)
            .map_err(|error| format!("Serializing JCZ USB devices failed: {error}"))
    })
    .await
    .map_err(|error| format!("USB controller enumeration task failed: {error}"))?
}

/// Jog an idle controller by relative distances, returning a step token when continuous GRBL jogging is enabled.
pub fn machine_jog(
    x_mm: f64,
    y_mm: f64,
    z_mm: Option<f64>,
    feed_rate: f64,
    continuous: Option<bool>,
    previous_step: Option<Uuid>,
    svc: Arc<ServiceContext>,
) -> Result<Option<Uuid>, String> {
    let input = machine::JogMachineInput {
        x_mm,
        y_mm,
        z_mm,
        feed_rate,
        continuous: continuous.unwrap_or(false),
    };
    if input.continuous {
        machine::held_jog_step(&svc, input, previous_step)
            .map(Some)
            .map_err(Into::into)
    } else {
        machine::jog(&svc, input).map(|_| None).map_err(Into::into)
    }
}

/// Cancel an active continuous jog on a connected GRBL controller.
pub fn machine_jog_cancel(svc: Arc<ServiceContext>) -> Result<(), String> {
    machine::jog_cancel(&svc).map_err(Into::into)
}

/// Run pin-probe Z autofocus on an idle supported Two Trees TS2 laser and wait until completion.
pub fn machine_probe_autofocus(svc: Arc<ServiceContext>) -> Result<(), String> {
    machine::probe_autofocus(&svc).map_err(Into::into)
}

/// Jog a motorized JCZ or non-G3 BSL galvo Z axis while idle, restricted to downward moves on BSL.
pub async fn move_galvo_z_axis(
    svc: Arc<ServiceContext>,
    delta_mm: f64,
) -> Result<machine::GalvoZMoveResult, String> {
    let epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        machine::move_galvo_z_axis(&svc, delta_mm, generation, epoch)
    })
    .await
    .map_err(|e| format!("Galvo Z-axis move failed: {e}"))?
    .map_err(String::from)
}

/// Move an idle non-rotary gantry or Ruida laser to absolute work coordinates at the requested feed rate.
pub fn move_laser_to(
    svc: Arc<ServiceContext>,
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    machine::move_laser_to(
        &svc,
        machine::MoveLaserInput {
            x,
            y,
            z,
            feed_rate: feed_rate.unwrap_or(3000.0),
        },
    )
    .map_err(Into::into)
}

/// Move an idle homed non-rotary laser to absolute machine coordinates, failing if homing is not valid.
pub fn move_laser_to_machine(
    svc: Arc<ServiceContext>,
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    machine::move_laser_to_machine(
        &svc,
        machine::MoveLaserInput {
            x,
            y,
            z,
            feed_rate: feed_rate.unwrap_or(3000.0),
        },
    )
    .map_err(Into::into)
}

/// Move an idle connected laser to a point specified in open project canvas coordinates.
pub fn move_laser_to_project_point(
    svc: Arc<ServiceContext>,
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    machine::move_laser_to_project_point(
        &svc,
        machine::MoveLaserInput {
            x,
            y,
            z,
            feed_rate: feed_rate.unwrap_or(3000.0),
        },
    )
    .map_err(Into::into)
}

/// Record a closed, open, or reclosed cover sensor reading on an idle BSL board for interlock calibration.
pub async fn observe_bsl_cover(
    svc: Arc<ServiceContext>,
    position: discovery::CoverPosition,
    input_bit: u8,
    comparison_id: Option<uuid::Uuid>,
) -> Result<discovery::CoverObservation, String> {
    tokio::task::spawn_blocking(move || {
        discovery::observe_cover(&svc, position, input_bit, comparison_id)
    })
    .await
    .map_err(|e| format!("Cover reading failed: {e}"))?
    .map_err(String::from)
}

/// Pair with an xTool V2 controller over the network via physical button press, saving credentials and connecting.
pub async fn pair_xtool_v2(
    host: String,
    port: u16,
    svc: Arc<ServiceContext>,
) -> Result<ControllerConnectionResult, String> {
    tokio::task::spawn_blocking(move || {
        machine::pair_xtool_v2(&svc, host, port).map_err(String::from)
    })
    .await
    .map_err(|error| format!("xTool V2 pairing task failed: {error}"))?
}

/// Frame the open project or selected objects on an idle BSL galvo laser using its positioning light.
pub async fn preview_bsl_frame(
    services: &super::Integrations,
    project_id: Uuid,
    frame_mode: Option<String>,
    frame_id: Option<Uuid>,
    selected_object_ids: Option<Vec<String>>,
    svc: Arc<ServiceContext>,
) -> Result<(), String> {
    let selection = machine::frame_selection(selected_object_ids)?;
    let shape = beambench_service::ops::planning::FrameShape::from_mode(
        frame_mode.as_deref().unwrap_or("rectangular"),
    );
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    let frame_id = frame_id.or_else(|| services.workspace.is_none().then(Uuid::new_v4));
    let reservation = if services.workspace.is_none() {
        Some(
            services
                .session
                .outline
                .clone()
                .try_lock_owned()
                .map_err(|_| "An outline is already active")?,
        )
    } else {
        None
    };
    if let Some(id) = frame_id {
        super::agent::framing::follow(
            &svc,
            services,
            id,
            true,
            frame_mode.unwrap_or_else(|| "rectangular".into()),
            selection.clone(),
            None,
        );
    }
    let watch = frame_id
        .filter(|_| services.workspace.is_none())
        .map(|id| super::agent::framing::BslWatch(services.session.clone(), id));
    tokio::task::spawn_blocking(move || {
        // Retain both the reservation and cleanup through cancellation of
        // the caller, until the blocking board operation actually returns.
        let _reservation = reservation;
        let _watch = watch;
        beambench_service::ops::planning::preview_bsl_frame(
            &svc, project_id, shape, generation, frame_id, &selection,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(String::from)
}

/// Preview conversion without changing the user's library. Bound reads as well
/// as XML parsing, including when the selected file grows during the read.
pub async fn preview_clb_material_library(
    path: String,
) -> Result<beambench_core::import_clb::ClbImportReport, String> {
    tokio::task::spawn_blocking(move || {
        use beambench_core::import_clb::{MAX_CLB_BYTES, parse_clb_library};
        use std::io::Read;
        let file = std::fs::File::open(path).map_err(|e| format!("Read failed: {e}"))?;
        let mut data = String::new();
        file.take(MAX_CLB_BYTES as u64 + 1)
            .read_to_string(&mut data)
            .map_err(|e| format!("Read failed: {e}"))?;
        parse_clb_library(&data)
    })
    .await
    .map_err(|e| format!("Import preview failed: {e}"))?
}

/// Validate custom G-code dialect templates and return sample generated G-code lines and errors.
pub fn preview_custom_gcode_dialect(
    dialect: beambench_core::CustomGcodeDialect,
    s_value_max: Option<u32>,
) -> beambench_grbl::CustomGcodePreview {
    beambench_grbl::preview_custom_gcode_dialect(&dialect, s_value_max.unwrap_or(1000))
}

/// Parse a .lbdev, .lbzip, or .lbvendor device file into a review report without saving profiles.
pub async fn preview_device_file_import(
    path: String,
) -> Result<beambench_core::import_lbdev::DeviceFileImportReport, String> {
    tokio::task::spawn_blocking(move || {
        profiles::preview_device_file_import(&PathBuf::from(path)).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Device file preview failed: {e}"))?
}

/// Frame a generated material or interval test on the laser with its
/// positioning light. Returns when framing is stopped. It lives here, next
/// to `preview_bsl_frame`, because it holds the laser until then and is not
/// one of the short test workflows.
pub async fn quality_test_bsl_frame(
    request: beambench_core::QualityTestRequest,
    svc: Arc<ServiceContext>,
) -> Result<(), beambench_core::QualityTestError> {
    let launch = beambench_service::ops::quality_test::QualityTestLaunch::capture(&svc);
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::workflows::quality_test::quality_test_bsl_frame(
            &svc, request, launch,
        )
    })
    .await
    .map_err(|error| beambench_core::QualityTestError::Internal {
        message: format!("Framing task failed: {error}"),
    })?
}

/// Read extension axis counters from an idle connected BSL galvo board.
pub async fn read_bsl_axes(svc: Arc<ServiceContext>) -> Result<discovery::AxisReadback, String> {
    tokio::task::spawn_blocking(move || discovery::read_session_bsl_axes(&svc))
        .await
        .map_err(|error| format!("Axis read failed: {error}"))?
        .map_err(String::from)
}

/// Read live connection, cache readiness, free block count, and list state from a BSL board.
pub async fn read_bsl_board_status(
    svc: Arc<ServiceContext>,
) -> Result<discovery::BoardStatus, String> {
    tokio::task::spawn_blocking(move || discovery::read_session_bsl_board_status(&svc))
        .await
        .map_err(|error| format!("BSL status task failed: {error}"))?
        .map_err(String::from)
}

/// Read the connected laser's own settings from the laser into a draft. Nothing
/// is saved.
pub async fn read_bsl_from_board(
    usb_path: Option<String>,
    record_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<bsl_setup::BslSetupDraft, String> {
    let read = bsl_setup_task(&svc, move |ctx| {
        bsl_setup::read_bsl_from_board_with_record_id(
            ctx,
            usb_path.as_deref(),
            record_id.as_deref(),
        )
    })
    .await;
    match &read {
        Ok(draft) => tracing::info!(
            sources = draft.galvo.sources.len(),
            "Galvo setup read the laser's own settings"
        ),
        Err(error) => tracing::warn!(%error, "Galvo setup could not read the laser's own settings"),
    }
    read
}

/// Read the current digital input bitmask and previous mask from an idle connected BSL board.
pub async fn read_bsl_inputs(svc: Arc<ServiceContext>) -> Result<discovery::InputReading, String> {
    tokio::task::spawn_blocking(move || discovery::read_bsl_inputs(&svc))
        .await
        .map_err(|e| format!("Input read failed: {e}"))?
        .map_err(String::from)
}

/// Read allowlisted machine configuration registers from a connected Ruida controller.
pub fn read_ruida_settings(
    svc: Arc<ServiceContext>,
) -> Result<Vec<beambench_service::ops::ruida_settings::RuidaSettingValue>, String> {
    beambench_service::ops::ruida_settings::read_ruida_settings(&svc).map_err(Into::into)
}

/// Summarize planned BSL galvo marking groups, stroke counts, and warnings offline without sending to hardware.
pub async fn rehearse_bsl_artwork(
    svc: Arc<ServiceContext>,
) -> Result<beambench_service::ops::planning::BslArtworkSummary, String> {
    tokio::task::spawn_blocking(move || -> Result<_, String> {
        let project =
            beambench_service::ops::project::require_project(&svc).map_err(String::from)?;
        beambench_service::ops::planning::summarize_active_bsl_job(&svc, project)
            .map_err(String::from)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Plan and return the offline BSL mirror-only frame outline and calibration data without moving hardware.
pub async fn rehearse_bsl_frame(
    svc: Arc<ServiceContext>,
) -> Result<beambench_service::ops::planning::BslFrameRehearsal, String> {
    tokio::task::spawn_blocking(move || {
        let project = beambench_service::ops::project::require_project(&svc)?;
        beambench_service::ops::planning::BslFramePlanner::active(&svc)?.rehearse(project)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(String::from)
}

/// Return an idle homed non-rotary laser to its post-homing XY position without moving Z.
pub fn return_to_homed_xy(svc: Arc<ServiceContext>, feed_rate: Option<f64>) -> Result<(), String> {
    machine::return_to_homed_xy(&svc, feed_rate.unwrap_or(3000.0)).map_err(Into::into)
}

/// Write rotary parameters to an idle Ruida controller EEPROM and verify them by readback.
pub async fn ruida_apply_rotary_settings(
    svc: Arc<ServiceContext>,
    input: Option<beambench_service::ops::ruida_rotary::RuidaRotaryApplyInput>,
) -> Result<beambench_service::ops::ruida_rotary::RuidaRotaryApplyResult, String> {
    let input = input.unwrap_or_default();
    let profile = super::backups::profile(&svc)?;
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::ruida_rotary::ruida_apply_rotary_checked(
            &svc,
            input,
            Some(&|s| super::backups::save_rotary(&profile, s)),
            false,
        )
    })
    .await
    .map_err(|e| format!("Ruida rotary setup apply failed: {e}"))?
    .map_err(String::from)
}

/// Run a laser-off 360-degree rotary test turn on an idle Ruida controller after rotary settings are applied.
pub async fn ruida_rotary_test_turn(
    svc: Arc<ServiceContext>,
    input: Option<beambench_service::ops::ruida_rotary::RuidaRotaryTestTurnInput>,
) -> Result<beambench_service::ops::ruida_rotary::RuidaRotaryTestTurnResult, String> {
    let input = input.unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::ruida_rotary::ruida_rotary_test_turn(&svc, input)
    })
    .await
    .map_err(|e| format!("Ruida rotary test turn failed: {e}"))?
    .map_err(String::from)
}

/// Save where the focus spot is now as one source's focus position.
pub async fn save_bsl_focus(
    paired: Option<bool>,
    svc: Arc<ServiceContext>,
    source: String,
) -> Result<discovery::FocusReferenceStatus, String> {
    let request = discovery::FocusRequest::capture(&svc).map_err(String::from)?;
    tokio::task::spawn_blocking(move || {
        discovery::save_bsl_focus(paired.unwrap_or(false), &svc, &source, request)
    })
    .await
    .map_err(|e| format!("Saving the focus position failed: {e}"))?
    .map_err(String::from)
}

/// Create or update an F-Theta lens slot on a BSL or JCZ profile while idle and disconnected on JCZ.
pub async fn save_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot: beambench_core::GalvoLensSlot,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        galvo_lens_slots::save_galvo_lens_slot(&svc, profile_id, slot).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving galvo lens slot failed: {e}"))?
}

/// Create or update a machine profile, sync active workspace bounds, and return the saved profile.
pub fn save_machine_profile(
    profile: MachineProfile,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    profiles::save_profile(
        &svc,
        profiles::SaveProfileInput {
            profile_id: Some(profile.id),
            name: profile.name,
            preset_id: profile.preset_id,
            preset_version: profile.preset_version,
            bed_width_mm: profile.bed_width_mm,
            bed_height_mm: profile.bed_height_mm,
            max_speed_mm_min: profile.max_speed_mm_min,
            acceleration_mm_s2: profile.acceleration_mm_s2,
            grbl_use_controller_bed: profile.grbl_use_controller_bed,
            exhaust_direction: profile.exhaust_direction,
            junction_deviation_mm: profile.junction_deviation_mm,
            max_power_percent: profile.max_power_percent,
            s_value_max: profile.s_value_max,
            homing_enabled: profile.homing_enabled,
            home_on_connect: profile.home_on_connect,
            default_baud_rate: profile.default_baud_rate,
            firmware_type: profile.firmware_type,
            notes: profile.notes,
            connection_preference: profile.connection_preference,
            selected_camera_id: profile.selected_camera_id,
            selected_camera_name: profile.selected_camera_name,
            camera_calibration: profile.camera_calibration,
            camera_alignment: profile.camera_alignment,
            origin: profile.origin,
            laser_offset_x: profile.laser_offset_x,
            laser_offset_y: profile.laser_offset_y,
            enable_laser_offset: profile.enable_laser_offset,
            swap_xy: profile.swap_xy,
            job_checklist: profile.job_checklist,
            frame_continuously: profile.frame_continuously,
            laser_on_when_framing: profile.laser_on_when_framing,
            tab_pulse_width_ms: profile.tab_pulse_width_ms,
            cnc_machine: profile.cnc_machine,
            use_constant_power: profile.use_constant_power,
            emit_s_every_g1: profile.emit_s_every_g1,
            grbl_raster_clustering: profile.grbl_raster_clustering,
            use_g0_for_overscan: profile.use_g0_for_overscan,
            air_assist_on_gcode: profile.air_assist_on_gcode,
            air_assist_off_gcode: profile.air_assist_off_gcode,
            air_assist_on_delay_ms: profile.air_assist_on_delay_ms,
            job_header_gcode: profile.job_header_gcode,
            job_footer_gcode: profile.job_footer_gcode,
            transfer_mode: profile.transfer_mode,
            serial_dtr_mode: profile.serial_dtr_mode,
            grbl_jog_mode: profile.grbl_jog_mode,
            preferred_default_origin: profile.preferred_default_origin,
            scanning_offsets: profile.scanning_offsets,
            enable_scanning_offset: profile.enable_scanning_offset,
            dot_width_mm: profile.dot_width_mm,
            enable_dot_width: profile.enable_dot_width,
            supports_z_moves: profile.supports_z_moves,
            z_move_feed_mm_min: profile.z_move_feed_mm_min,
            z_mode: profile.z_mode,
            z_reverse_direction: profile.z_reverse_direction,
            optimize_z_moves: profile.optimize_z_moves,
            ruida_table_axis: profile.ruida_table_axis,
            ruida_magic_key: profile.ruida_magic_key,
            ruida_two_tubes: profile.ruida_two_tubes,
            ruida_head2_offset_x_mm: profile.ruida_head2_offset_x_mm,
            ruida_head2_offset_y_mm: profile.ruida_head2_offset_y_mm,
            ruida_rotary_axis: profile.ruida_rotary_axis,
            ruida_rotary_steps_per_rotation: profile.ruida_rotary_steps_per_rotation,
            marlin_laser_command_mode: profile.marlin_laser_command_mode,
            enable_laser_fire_button: profile.enable_laser_fire_button,
            default_fire_power_percent: profile.default_fire_power_percent,
            speed_time_unit: profile.speed_time_unit,
            quality_test_settings: profile.quality_test_settings,
            rotary_enabled: profile.rotary_enabled,
            rotary_type: profile.rotary_type,
            rotary_axis: profile.rotary_axis,
            rotary_mm_per_rotation: profile.rotary_mm_per_rotation,
            rotary_roller_diameter_mm: profile.rotary_roller_diameter_mm,
            rotary_object_diameter_mm: profile.rotary_object_diameter_mm,
            rotary_reverse_direction: profile.rotary_reverse_direction,
            galvo_rotary_steps_per_rotation: profile.galvo_rotary_steps_per_rotation,
            galvo_rotary_strip_width_mm: profile.galvo_rotary_strip_width_mm,
            galvo_rotary_front_to_back: profile.galvo_rotary_front_to_back,
            galvo_rotary_overlap_mm: profile.galvo_rotary_overlap_mm,
            galvo_rotary_run_whole_shapes: profile.galvo_rotary_run_whole_shapes,
            galvo_rotary_max_shape_size_mm: profile.galvo_rotary_max_shape_size_mm,
            galvo_z_axis: profile.galvo.as_ref().map(|g| g.z_axis),
            mirror_distance_mm: profile.galvo.as_ref().and_then(|g| g.mirror_distance_mm),
            gcode_sources: profile.gcode_sources,
            custom_gcode_dialect: profile.custom_gcode_dialect,
        },
    )
    .map_err(Into::into)
}

/// Create or update a saved G-code macro definition and store it on disk.
pub fn save_macro(svc: Arc<ServiceContext>, macro_def: MacroDefinition) -> Result<(), String> {
    svc.save_macro(macro_def)?;
    let macros = svc.get_macros()?;
    persist::save_macros(&macros).map_err(|e| format!("Failed to persist macros: {e}"))
}

/// Create or update a material preset and store the updated library on disk.
pub fn save_material_preset(
    svc: Arc<ServiceContext>,
    preset: MaterialPreset,
) -> Result<(), String> {
    svc.save_material(preset)?;
    // Persist to disk
    let presets = svc.get_materials()?;
    persist::save_material_presets(&presets)
        .map_err(|e| format!("Failed to persist materials: {e}"))
}

/// Save a named XYZ machine position, keeping at most the 10 most recent entries, and return the list.
pub fn save_position(
    svc: Arc<ServiceContext>,
    name: String,
    x: f64,
    y: f64,
    z: Option<f64>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    let _settings_edit = svc.lock_settings_edits();
    let mut guard = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
    guard.saved_positions.push(beambench_core::SavedPosition {
        id: Uuid::new_v4().to_string(),
        name,
        x,
        y,
        z,
    });
    // Keep max 10 saved positions
    if guard.saved_positions.len() > 10 {
        guard.saved_positions.remove(0);
    }
    let positions = guard.saved_positions.clone();
    let settings = guard.clone();
    drop(guard);
    persist::save_settings(&settings).map_err(|e| format!("Failed to persist settings: {e}"))?;
    Ok(positions)
}

/// Switch the active F-Theta lens slot on a BSL or JCZ profile while idle and disconnected on JCZ.
pub async fn select_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot_id: String,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        galvo_lens_slots::select_galvo_lens_slot(&svc, profile_id, &slot_id).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Switching galvo lens slot failed: {e}"))?
}

/// Runs off the main thread: it waits for the settings lock.
pub async fn set_bsl_door_check(
    profile_id: MachineProfileId,
    enabled: bool,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_bsl_door_check(&svc, profile_id, enabled).map_err(Into::into)
    })
    .await
    .map_err(|error| format!("Saving the door check setting failed: {error}"))?
}

/// Save framing pointer XY offset within plus or minus 25 mm on a galvo profile while idle, preserving scale.
pub async fn set_bsl_pointer(
    profile_id: MachineProfileId,
    offset: [f64; 2],
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_bsl_pointer(&svc, profile_id, offset).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving pointer offset failed: {e}"))?
}

/// Save scanner jump and laser delays on a disconnected galvo profile, rejecting negative laser-on delay on BSL.
pub async fn set_bsl_timing(
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_bsl_timing(&svc, profile_id, timing).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving scanner timing failed: {e}"))?
}

/// Set the camera work light preset level on an idle connected BSL galvo laser.
pub async fn set_bsl_work_light(
    svc: Arc<ServiceContext>,
    level: discovery::BslWorkLight,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || discovery::set_session_bsl_work_light(&svc, level))
        .await
        .map_err(|e| format!("Work-light task failed: {e}"))?
        .map_err(String::from)
}

/// Arm or disarm guarded job starts from the configured galvo input.
pub fn set_galvo_foot_pedal_armed(
    armed: bool,
    advisories: super::Advisories,
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
) -> Result<bool, String> {
    super::production::pedal(svc, services, armed, advisories.0)
}

pub async fn set_pedal_native(armed: bool, svc: Arc<ServiceContext>) -> Result<bool, String> {
    let request = galvo_io::PedalRequest::capture(&svc, armed).map_err(String::from)?;
    tokio::task::spawn_blocking(move || request.apply(&svc).map_err(String::from))
        .await
        .map_err(|error| format!("Updating foot pedal arm state failed: {error}"))?
}

/// Save external digital IO pin settings on a galvo profile while idle and sync the active session.
pub async fn set_galvo_io_config(
    profile_id: MachineProfileId,
    io: beambench_core::galvo::GalvoIoConfig,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        let profile = profiles::set_galvo_io_config(&svc, profile_id, io)?;
        if io.stop_input_bit.is_some() || io.door_input_bit.is_some() {
            galvo_io::ensure_galvo_io_monitor(&svc);
        }
        Ok::<_, ServiceError>(profile)
    })
    .await
    .map_err(|error| format!("Saving galvo IO settings failed: {error}"))?
    .map_err(Into::into)
}

/// Save framing pointer offset within plus or minus 25 mm and optional 50 to 150 percent scale while idle.
pub async fn set_galvo_pointer(
    profile_id: MachineProfileId,
    offset: [f64; 2],
    scale_pct: Option<[f64; 2]>,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_galvo_pointer(&svc, profile_id, offset, scale_pct).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving pointer settings failed: {e}"))?
}

/// Runs off the main thread: it waits for the settings and session locks.
pub async fn set_galvo_source_limits(
    profile_id: MachineProfileId,
    sources: Vec<profiles::GalvoSourceLimitsInput>,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_galvo_source_limits(&svc, profile_id, sources).map_err(Into::into)
    })
    .await
    .map_err(|error| format!("Saving laser source limits failed: {error}"))?
}

/// Save scanner jump and laser delays on a disconnected JCZ or BSL galvo profile and return the profile.
pub async fn set_galvo_timing(
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_galvo_timing(&svc, profile_id, timing).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving scanner timing failed: {e}"))?
}

/// Write ordered [register, value] pairs with one pre-write backup. Partial failures report progress.
pub fn write_grbl_settings(
    svc: Arc<ServiceContext>,
    values: Vec<(u16, f64)>,
) -> Result<usize, String> {
    let mut seen = std::collections::HashSet::new();
    if !values.iter().all(|(key, _)| seen.insert(*key)) {
        return Err("Each GRBL register may appear only once.".into());
    }
    super::backups::write_grbl(&svc, values)
}

/// Write a single numeric GRBL setting register to the active GRBL controller session.
pub fn set_grbl_setting(
    svc: Arc<ServiceContext>,
    key: GrblSettingId,
    value: f64,
) -> Result<(), String> {
    super::backups::write_grbl(&svc, vec![(key, value)]).map(|_| ())
}

pub fn set_grbl_native(
    svc: Arc<ServiceContext>,
    key: GrblSettingId,
    value: f64,
) -> Result<(), String> {
    let mut guard = svc.session.lock().map_err(|e| format!("lock: {e}"))?;
    let session = guard.as_mut().ok_or("No active machine session")?;
    match session {
        beambench_service::runtime::MachineSessionHandle::Grbl(grbl) => grbl
            .send_setting(key, value)
            .map_err(|e| format!("Failed to set GRBL setting: {e}")),
        _ => Err("Only GRBL sessions support setting configuration".to_string()),
    }
}

/// Save JCZ board hardware settings such as pointer pin, MO delay, standby, and FPK while disconnected.
pub async fn set_jcz_hardware_params(
    profile_id: MachineProfileId,
    params: profiles::JczHardwareParamsInput,
    svc: Arc<ServiceContext>,
) -> Result<MachineProfile, String> {
    tokio::task::spawn_blocking(move || {
        profiles::set_jcz_hardware_params(&svc, profile_id, params).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving JCZ hardware parameters failed: {e}"))?
}

/// Stream the remainder of a verified stopped GRBL job from a chosen restart line without reading the project.
pub async fn start_job_continue(
    svc: Arc<ServiceContext>,
    restart_line: usize,
) -> Result<JobProgress, ServiceError> {
    let tick_svc = svc.clone();
    let progress =
        tokio::task::spawn_blocking(move || continue_job::start_job_continue(&svc, restart_line))
            .await
            .map_err(|error| {
                ServiceError::internal(format!("Continue start task failed: {error}"))
            })??;
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

/// Scan serial ports, attached USB boards, and optional TCP or USB targets and return the discovery state.
pub fn start_machine_discovery(
    tcp_targets: Option<Vec<DiscoveryTcpTarget>>,
    usb_targets: Option<Vec<DiscoveryUsbTarget>>,
    svc: Arc<ServiceContext>,
) -> Result<DiscoveryScanState, String> {
    discovery::start_discovery(
        &svc,
        discovery::StartDiscoveryInput {
            tcp_targets: tcp_targets.unwrap_or_default(),
            usb_targets: usb_targets.unwrap_or_default(),
        },
    )
    .map_err(Into::into)
}

/// Step a calibrated idle BSL focus lift up or down by 0.1, 0.5, 1, 2, 5, or 10 mm and return axis readback.
pub async fn step_bsl_lift(
    svc: Arc<ServiceContext>,
    up: bool,
    distance_mm: f64,
) -> Result<discovery::AxisReadback, String> {
    let epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        discovery::step_bsl_lift(&svc, up, distance_mm, generation, epoch)
    })
    .await
    .map_err(|e| format!("Focus lift step failed: {e}"))?
    .map_err(String::from)
}

/// Have the running frame `frame_id` follow the artwork as it is now. `false`
/// when its outline has not changed. A refused outline leaves the frame as
/// it is.
pub async fn update_bsl_frame(
    services: &super::Integrations,
    frame_id: Uuid,
    project_id: Uuid,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    svc: Arc<ServiceContext>,
) -> Result<bool, String> {
    let selection = machine::frame_selection(selected_object_ids)?;
    let shape = beambench_service::ops::planning::FrameShape::from_mode(
        frame_mode.as_deref().unwrap_or("rectangular"),
    );
    let recipe = (
        frame_mode.unwrap_or_else(|| "rectangular".into()),
        selection.clone(),
    );
    let follow = svc.clone();
    let changed = tokio::task::spawn_blocking(move || {
        beambench_service::ops::planning::update_bsl_frame(
            &svc, frame_id, project_id, shape, &selection,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(String::from)?;
    super::agent::framing::revise_bsl(&follow, &services.session, frame_id, recipe.0, recipe.1);
    Ok(changed)
}

/// Have the continuous galvo frame `frame_id` follow the artwork as it is
/// now. `false` when its outline has not changed. A refused outline leaves
/// the frame as it is.
pub async fn update_frame(
    services: &super::Integrations,
    svc: Arc<ServiceContext>,
    frame_id: Uuid,
    project_id: Uuid,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    feed_rate: Option<f64>,
) -> Result<bool, ServiceError> {
    let mode = frame_mode.unwrap_or_else(|| "rectangular".to_string());
    let ids = machine::frame_selection(selected_object_ids)?;
    let recipe = (mode.clone(), ids.clone(), feed_rate);
    let follow = svc.clone();
    let changed = tokio::task::spawn_blocking(move || {
        machine::update_frame(&svc, frame_id, project_id, &mode, &ids, feed_rate)
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Frame update task failed: {error}")))??;
    super::agent::framing::follow(
        &follow, services, frame_id, false, recipe.0, recipe.1, recipe.2,
    );
    Ok(changed)
}

/// Validate, write, and read back a batch of allowlisted EEPROM registers on an idle Ruida controller.
pub fn write_ruida_settings(
    svc: Arc<ServiceContext>,
    writes: Vec<beambench_service::ops::ruida_settings::RuidaSettingWriteItem>,
) -> Result<beambench_service::ops::ruida_settings::RuidaSettingsWriteResult, String> {
    let profile = super::backups::profile(&svc)?;
    beambench_service::ops::ruida_settings::write_ruida_settings_checked(
        &svc,
        writes,
        Some(&|s| super::backups::save_ruida(&profile, s)),
    )
    .map_err(Into::into)
}

/// Measure material height on an idle xTool V2 laser, updating profile focus reference and project material height.
pub async fn xtool_v2_measure(
    x_mm: Option<f64>,
    y_mm: Option<f64>,
    svc: Arc<ServiceContext>,
) -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(move || {
        let measured = machine::xtool_v2_measure(&svc, x_mm, y_mm).map_err(String::from)?;
        serde_json::to_value(measured)
            .map_err(|error| format!("Serializing xTool V2 measurement failed: {error}"))
    })
    .await
    .map_err(|error| format!("xTool V2 measure task failed: {error}"))?
}

/// Use validate to get the flags for the chosen action. Status reads need no
/// flags, restore requires destructive confirmation and reset_test also moves
/// the mirrors. Camera measurements on macOS use the desktop window.
pub fn bsl_height_action(
    svc: Arc<ServiceContext>,
    profile_id: MachineProfileId,
    action: discovery::HeightAction,
) -> Result<discovery::HeightResult, ServiceError> {
    let request = action.request(&svc)?;
    discovery::bsl_height_action(&svc, request, profile_id, action, |update| {
        svc.emit_event("bsl.height.progress", serde_json::json!(update));
        Ok(())
    })
}

/// Review matching presets across layers. Pass the returned revision as reviewed and the selected row indices to commit.
pub fn apply_matching_material(
    svc: Arc<ServiceContext>,
    project_id: String,
    profile_id: String,
    ids: Vec<Uuid>,
    reviewed: Option<String>,
    selected: Option<Vec<usize>>,
) -> Result<beambench_service::ops::material_batch::Review, String> {
    beambench_service::ops::material_batch::apply(
        &svc, project_id, profile_id, ids, reviewed, selected,
    )
}

/// Read a discovered E3 controller by candidate ID on this computer.
pub async fn read_e3_status(
    svc: Arc<ServiceContext>,
    candidate_id: String,
) -> Result<discovery::e3::Status, String> {
    let ctx = svc;
    tokio::task::spawn_blocking(move || discovery::read_e3_status(&ctx, &candidate_id))
        .await
        .map_err(|e| e.to_string())?
}

/// Check E3 timing and calculate lift counts without moving the machine.
pub fn preview_e3_timing(
    khz: f64,
    width_us: f64,
    delta_mm: f64,
) -> Result<(discovery::e3::Timing, i32), String> {
    Ok((
        discovery::e3::timing(khz, width_us)?,
        discovery::e3::lift_counts(delta_mm)?,
    ))
}

/// Inspect E3 lens bytes for the specified field width in millimeters without contacting a device.
pub async fn inspect_e3_lens(
    bytes: Vec<u8>,
    field_mm: u16,
) -> Result<discovery::LensInspection, String> {
    tokio::task::spawn_blocking(move || {
        discovery::inspect_e3_lens(&bytes, field_mm).map_err(String::from)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Omit request.reviewed to review a local transfer. Supplying its revision stages a Reno USB file or sends a Lumos Wi-Fi job that may start output.
pub async fn send_device_file(
    svc: Arc<ServiceContext>,
    request: beambench_service::ops::device_transfer::TransferRequest,
) -> Result<beambench_service::ops::device_transfer::TransferSummary, String> {
    let ctx = svc;
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::device_transfer::send(&ctx, request)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Read the current local Lumos monitor or control it with its token. Resume can start output. Release only after checking the machine.
pub async fn lumos_monitor(
    svc: Arc<ServiceContext>,
    request: beambench_service::ops::device_transfer::MonitorRequest,
) -> Result<Option<beambench_service::ops::device_transfer::MonitorView>, String> {
    let ctx = svc;
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::device_transfer::monitor_lumos(&ctx, request)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Request GRBL output off on the connected controller. Motion may continue.
pub async fn request_output_off(svc: Arc<ServiceContext>) -> Result<(), String> {
    let ctx = svc;
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::machine::request_output_off(&ctx).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Send stop or confirmed_zero to the local TopWisdom panel. Zero can move the machine.
pub async fn topwisdom_panel_control(
    svc: Arc<ServiceContext>,
    profile_id: String,
    action: String,
) -> Result<(), String> {
    let ctx = svc;
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::topwisdom::panel_control(&ctx, profile_id, action)
    })
    .await
    .map_err(|e| e.to_string())?
}
