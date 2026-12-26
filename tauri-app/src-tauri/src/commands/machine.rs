//! Machine connection and job control Tauri commands.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use beambench_common::console::ConsoleEntry;
use beambench_common::controller_choice::{
    ControllerConnectionResult, ControllerMismatchDecision, ControllerSelection,
};
use beambench_common::machine::{
    DiscoveryScanState, DiscoveryTcpTarget, DiscoveryUsbTarget, JobProgress,
    MachineConnectionTarget, MachineStatus, PortInfo, PreflightReport, SessionState,
};
use beambench_core::{CutEntry, MachineProfile, MachineProfileId, MacroDefinition, MaterialPreset};
use beambench_grbl::GrblSettingId;
use beambench_service::ops::job_recovery::continue_job::{
    self, JobContinuePlan, JobRecoverySummary,
};
use beambench_service::ops::planning::SessionJobOptions;
use beambench_service::ops::{
    bsl_setup, discovery, galvo_field_cal_ops, galvo_io, galvo_lens_slots, galvo_red_dot, machine,
    profiles,
};
use beambench_service::persist;
use beambench_service::{ServiceContext, ServiceError};
use tauri::State;
use uuid::Uuid;

use super::project::parse_id;

const CONTROLLER_CONNECTION_CHALLENGE_EXPIRY: Duration = Duration::from_secs(121);

fn schedule_controller_connection_expiry(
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

fn merge_imported_materials(
    existing: &[MaterialPreset],
    imported: Vec<MaterialPreset>,
) -> Vec<MaterialPreset> {
    let mut merged = existing.to_vec();
    merged.extend(imported.into_iter().map(|mut preset| {
        preset.id = Uuid::new_v4();
        preset
    }));
    merged
}

fn import_materials_atomic<F>(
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

fn import_macros_atomic<F>(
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

#[tauri::command]
pub fn list_serial_ports(svc: State<'_, Arc<ServiceContext>>) -> Result<Vec<PortInfo>, String> {
    let ports = machine::list_serial_ports_op().map_err(|e| e.to_string())?;
    svc.push_connection_event(
        "port_scan",
        None,
        None,
        Some(format!("Detected {} serial ports", ports.len())),
        None,
    );
    Ok(ports)
}

// Off the main thread so this slow command neither freezes the window
// nor delays Emergency Stop.
#[tauri::command(async)]
pub fn connect_machine(
    port_name: String,
    baud_rate: Option<u32>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<SessionState, String> {
    machine::connect_machine(
        &svc,
        machine::ConnectMachineInput {
            target: MachineConnectionTarget::GrblSerial {
                port_name,
                baud_rate: baud_rate.unwrap_or(115200),
            },
        },
    )
    .map_err(Into::into)
}

// Off the main thread so this slow command neither freezes the window
// nor delays Emergency Stop.
#[tauri::command(async)]
pub fn connect_machine_candidate(
    candidate_id: String,
    record_id: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<SessionState, String> {
    let state = machine::connect_machine_with_record_id(
        &svc,
        machine::ConnectMachineInput {
            target: MachineConnectionTarget::DiscoveryCandidate { candidate_id },
        },
        record_id.as_deref(),
    )
    .map_err(String::from)?;
    galvo_io::ensure_monitor_if_stop_configured(svc.inner());
    Ok(state)
}

/// Connect at exactly the chosen port and speed, with no detection. Offered
/// for when the normal connection fails.
#[tauri::command]
pub async fn connect_serial_manually(
    port_name: String,
    baud_rate: u32,
    controller: machine::ManualSerialController,
    confirmed_s_value_max: u32,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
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
    })
    .await
    .map_err(|error| format!("Controller connection task failed: {error}"))?
}

#[tauri::command]
pub async fn begin_controller_connection(
    port_name: String,
    baud_rate: Option<u32>,
    selection: ControllerSelection,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    let svc = svc.inner().clone();
    let expiry_svc = svc.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        machine::begin_controller_connection(
            &svc,
            machine::BeginControllerConnectionInput {
                port_name,
                baud_rate: baud_rate.unwrap_or(115200),
                selection,
            },
        )
        .map_err(String::from)
    })
    .await
    .map_err(|error| format!("Controller connection task failed: {error}"))??;
    schedule_controller_connection_expiry(expiry_svc, &result);
    Ok(result)
}

#[tauri::command]
pub async fn begin_network_controller_connection(
    host: String,
    port: u16,
    selection: ControllerSelection,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    let svc = svc.inner().clone();
    let expiry_svc = svc.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        machine::begin_network_controller_connection(
            &svc,
            machine::BeginNetworkControllerConnectionInput {
                host,
                port,
                selection,
            },
        )
        .map_err(String::from)
    })
    .await
    .map_err(|error| format!("Network controller connection task failed: {error}"))??;
    schedule_controller_connection_expiry(expiry_svc, &result);
    Ok(result)
}

#[tauri::command]
pub async fn pair_xtool_v2(
    host: String,
    port: u16,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        machine::pair_xtool_v2(&svc, host, port).map_err(String::from)
    })
    .await
    .map_err(|error| format!("xTool V2 pairing task failed: {error}"))?
}

#[tauri::command]
pub async fn xtool_v2_measure(
    x_mm: Option<f64>,
    y_mm: Option<f64>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<serde_json::Value, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let measured = machine::xtool_v2_measure(&svc, x_mm, y_mm).map_err(String::from)?;
        serde_json::to_value(measured)
            .map_err(|error| format!("Serializing xTool V2 measurement failed: {error}"))
    })
    .await
    .map_err(|error| format!("xTool V2 measure task failed: {error}"))?
}

#[tauri::command]
pub async fn capture_xtool_v2_camera(
    camera_kind: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_common::CameraFrameHandle, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        machine::capture_xtool_v2_camera_by_name(&svc, camera_kind.as_deref()).map_err(String::from)
    })
    .await
    .map_err(|error| format!("xTool V2 camera capture task failed: {error}"))?
}

#[tauri::command]
pub async fn capture_aliencell_camera(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_common::CameraFrameHandle, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        machine::capture_aliencell_camera(&svc).map_err(String::from)
    })
    .await
    .map_err(|error| format!("Aliencell camera capture task failed: {error}"))?
}

#[tauri::command]
pub async fn list_lihuiyu_usb_devices() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let devices = machine::list_lihuiyu_usb_devices().map_err(String::from)?;
        serde_json::to_value(devices)
            .map_err(|error| format!("Serializing Lihuiyu USB devices failed: {error}"))
    })
    .await
    .map_err(|error| format!("USB controller enumeration task failed: {error}"))?
}

/// True where a status read can work: everywhere, directly over USB.
#[tauri::command]
pub fn bsl_status_available() -> bool {
    discovery::bsl_status_available()
}

#[tauri::command]
pub fn bsl_work_light_configured() -> bool {
    discovery::bsl_work_light_configured()
}

/// Linux: install the rule that lets this user open laser controllers over
/// USB. The desktop asks for the administrator password.
#[tauri::command]
pub async fn allow_usb_access() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(beambench_service::ops::usb_access::allow_usb_access)
        .await
        .map_err(|e| format!("USB access task failed: {e}"))?
        .map_err(String::from)
}

#[tauri::command]
pub async fn set_bsl_work_light(
    svc: State<'_, Arc<ServiceContext>>,
    level: discovery::BslWorkLight,
) -> Result<(), String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || discovery::set_session_bsl_work_light(&svc, level))
        .await
        .map_err(|e| format!("Work-light task failed: {e}"))?
        .map_err(String::from)
}

#[tauri::command]
pub async fn rehearse_bsl_artwork(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_service::ops::planning::BslArtworkSummary, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let project =
            beambench_service::ops::project::require_project(&svc).map_err(String::from)?;
        beambench_service::ops::planning::summarize_active_bsl_job(&svc, project)
            .map_err(String::from)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn rehearse_bsl_frame(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_service::ops::planning::BslFrameRehearsal, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let project = beambench_service::ops::project::require_project(&svc)?;
        beambench_service::ops::planning::BslFramePlanner::active(&svc)?.rehearse(project)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(String::from)
}

#[tauri::command]
pub async fn preview_bsl_frame(
    project_id: Uuid,
    frame_mode: Option<String>,
    frame_id: Option<Uuid>,
    selected_object_ids: Option<Vec<String>>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    let selection = machine::frame_selection(selected_object_ids)?;
    let shape = beambench_service::ops::planning::FrameShape::from_mode(
        frame_mode.as_deref().unwrap_or("rectangular"),
    );
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        beambench_service::ops::planning::preview_bsl_frame(
            &svc, project_id, shape, generation, frame_id, &selection,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(String::from)
}

/// Have the running frame `frame_id` follow the artwork as it is now. `false`
/// when its outline has not changed. A refused outline leaves the frame as
/// it is.
#[tauri::command]
pub async fn update_bsl_frame(
    frame_id: Uuid,
    project_id: Uuid,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bool, String> {
    let selection = machine::frame_selection(selected_object_ids)?;
    let shape = beambench_service::ops::planning::FrameShape::from_mode(
        frame_mode.as_deref().unwrap_or("rectangular"),
    );
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        beambench_service::ops::planning::update_bsl_frame(
            &svc, frame_id, project_id, shape, &selection,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(String::from)
}

/// Frame a generated material or interval test on the laser with its
/// positioning light. Returns when framing is stopped. It lives here, next
/// to `preview_bsl_frame`, because it holds the laser until then and is not
/// one of the short test workflows.
#[tauri::command]
pub async fn quality_test_bsl_frame(
    request: beambench_core::QualityTestRequest,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), beambench_core::QualityTestError> {
    let svc = Arc::clone(svc.inner());
    let launch = beambench_service::ops::quality_test::QualityTestLaunch::capture(&svc);
    tauri::async_runtime::spawn_blocking(move || {
        beambench_service::ops::workflows::quality_test::quality_test_bsl_frame(
            &svc, request, launch,
        )
    })
    .await
    .map_err(|error| beambench_core::QualityTestError::Internal {
        message: format!("Framing task failed: {error}"),
    })?
}

#[tauri::command]
pub async fn check_bsl_stop(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::WaitOutcome, String> {
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || discovery::check_bsl_stop(&svc, generation))
        .await
        .map_err(|e| format!("Stop check failed: {e}"))?
        .map_err(String::from)
}

#[tauri::command]
pub async fn read_bsl_axes(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::AxisReadback, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || discovery::read_session_bsl_axes(&svc))
        .await
        .map_err(|error| format!("Axis read failed: {error}"))?
        .map_err(String::from)
}

#[tauri::command]
pub async fn bsl_height_action(
    svc: State<'_, Arc<ServiceContext>>,
    profile_id: MachineProfileId,
    action: discovery::HeightAction,
    progress: tauri::ipc::Channel<discovery::HeightProgress>,
) -> Result<discovery::HeightResult, String> {
    let svc = Arc::clone(svc.inner());
    let request = action.request(&svc).map_err(String::from)?;
    tauri::async_runtime::spawn_blocking(move || {
        discovery::bsl_height_action(&svc, request, profile_id, action, |update| {
            progress
                .send(update)
                .map_err(|_| "Height calibration window closed.".to_string())
        })
    })
    .await
    .map_err(|e| format!("Height capture failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn autofocus_bsl(
    svc: State<'_, Arc<ServiceContext>>,
    source: String,
) -> Result<discovery::FocusResult, String> {
    let svc = Arc::clone(svc.inner());
    let request = discovery::FocusRequest::capture(&svc).map_err(String::from)?;
    tauri::async_runtime::spawn_blocking(move || discovery::autofocus_bsl(&svc, &source, request))
        .await
        .map_err(|e| format!("Autofocus failed: {e}"))?
        .map_err(String::from)
}

/// Save where the focus spot is now as one source's focus position.
#[tauri::command]
pub async fn save_bsl_focus(
    paired: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
    source: String,
) -> Result<discovery::FocusReferenceStatus, String> {
    let svc = Arc::clone(svc.inner());
    let request = discovery::FocusRequest::capture(&svc).map_err(String::from)?;
    tauri::async_runtime::spawn_blocking(move || {
        discovery::save_bsl_focus(paired.unwrap_or(false), &svc, &source, request)
    })
    .await
    .map_err(|e| format!("Saving the focus position failed: {e}"))?
    .map_err(String::from)
}

/// Place the laser's own camera picture on the bed by framing one outline and
/// finding it in the camera.
#[tauri::command]
pub async fn align_bsl_camera(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_common::CameraAlignment, String> {
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || discovery::align_bsl_camera(&svc, generation))
        .await
        .map_err(|e| format!("Aligning the laser's own camera failed: {e}"))?
        .map_err(String::from)
}

/// Confirm the saved focus data belongs to this laser without moving it.
#[tauri::command]
pub async fn confirm_bsl_focus_controller(
    svc: State<'_, Arc<ServiceContext>>,
    key: String,
) -> Result<discovery::FocusReferenceStatus, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        discovery::confirm_bsl_focus_controller(&svc, &key)
    })
    .await
    .map_err(|e| format!("Confirming the focus controller failed: {e}"))?
    .map_err(String::from)
}

/// Which sources of the active laser have a saved focus position.
#[tauri::command]
pub async fn bsl_focus_reference(
    svc: State<'_, Arc<ServiceContext>>,
    retry: Option<bool>,
) -> Result<discovery::FocusReferenceStatus, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        discovery::bsl_focus_reference(&svc, retry.unwrap_or(false))
    })
    .await
    .map_err(|error| format!("Focus read failed: {error}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn galvo_rotary_turn(
    svc: State<'_, Arc<ServiceContext>>,
    steps: i64,
    steps_per_rotation: Option<f64>,
) -> Result<bool, String> {
    let svc = Arc::clone(svc.inner());
    let epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        machine::galvo_rotary_turn(&svc, steps, steps_per_rotation, generation, epoch)
    })
    .await
    .map_err(|e| format!("Galvo rotary turn failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn galvo_burn_red_dot_test_square(
    svc: State<'_, Arc<ServiceContext>>,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: Option<f64>,
    pulse_width_ns: Option<u32>,
    source_id: Option<String>,
) -> Result<JobProgress, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn galvo_frame_red_dot_test_square(
    svc: State<'_, Arc<ServiceContext>>,
    size_mm: f64,
    offset_mm: [f64; 2],
    scale_pct: [f64; 2],
) -> Result<Option<JobProgress>, String> {
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn galvo_burn_field_cal_pattern(
    svc: State<'_, Arc<ServiceContext>>,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: Option<f64>,
    pulse_width_ns: Option<u32>,
    source_id: Option<String>,
) -> Result<JobProgress, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn galvo_frame_field_cal_pattern(
    svc: State<'_, Arc<ServiceContext>>,
    size_mm: f64,
) -> Result<Option<JobProgress>, String> {
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn galvo_frame_center_crosshair(
    svc: State<'_, Arc<ServiceContext>>,
    arm_length_mm: Option<f64>,
    target: galvo_field_cal_ops::CrosshairTarget,
) -> Result<Option<JobProgress>, String> {
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn frame_galvo_rotary_centerline(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Option<JobProgress>, String> {
    let svc = Arc::clone(svc.inner());
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn move_galvo_z_axis(
    svc: State<'_, Arc<ServiceContext>>,
    delta_mm: f64,
) -> Result<machine::GalvoZMoveResult, String> {
    let svc = Arc::clone(svc.inner());
    let epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        machine::move_galvo_z_axis(&svc, delta_mm, generation, epoch)
    })
    .await
    .map_err(|e| format!("Galvo Z-axis move failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn gcode_rotary_test_turn(
    svc: State<'_, Arc<ServiceContext>>,
    direction: i8,
    axis: Option<beambench_core::RotaryAxis>,
    mm_per_rotation: Option<f64>,
    reverse_direction: Option<bool>,
) -> Result<(), String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        machine::gcode_rotary_test_turn(&svc, direction, axis, mm_per_rotation, reverse_direction)
    })
    .await
    .map_err(|e| format!("G-code rotary test turn failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn ruida_apply_rotary_settings(
    svc: State<'_, Arc<ServiceContext>>,
    input: Option<beambench_service::ops::ruida_rotary::RuidaRotaryApplyInput>,
) -> Result<beambench_service::ops::ruida_rotary::RuidaRotaryApplyResult, String> {
    let svc = Arc::clone(svc.inner());
    let input = input.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        beambench_service::ops::ruida_rotary::ruida_apply_rotary_settings(&svc, input)
    })
    .await
    .map_err(|e| format!("Ruida rotary setup apply failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn ruida_rotary_test_turn(
    svc: State<'_, Arc<ServiceContext>>,
    input: Option<beambench_service::ops::ruida_rotary::RuidaRotaryTestTurnInput>,
) -> Result<beambench_service::ops::ruida_rotary::RuidaRotaryTestTurnResult, String> {
    let svc = Arc::clone(svc.inner());
    let input = input.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        beambench_service::ops::ruida_rotary::ruida_rotary_test_turn(&svc, input)
    })
    .await
    .map_err(|e| format!("Ruida rotary test turn failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn step_bsl_lift(
    svc: State<'_, Arc<ServiceContext>>,
    up: bool,
    distance_mm: f64,
) -> Result<discovery::AxisReadback, String> {
    let svc = Arc::clone(svc.inner());
    let epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
    let generation = svc
        .emergency_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        discovery::step_bsl_lift(&svc, up, distance_mm, generation, epoch)
    })
    .await
    .map_err(|e| format!("Focus lift step failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn observe_bsl_cover(
    svc: State<'_, Arc<ServiceContext>>,
    position: discovery::CoverPosition,
    input_bit: u8,
    comparison_id: Option<uuid::Uuid>,
) -> Result<discovery::CoverObservation, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        discovery::observe_cover(&svc, position, input_bit, comparison_id)
    })
    .await
    .map_err(|e| format!("Cover reading failed: {e}"))?
    .map_err(String::from)
}

#[tauri::command]
pub async fn read_bsl_inputs(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::InputReading, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || discovery::read_bsl_inputs(&svc))
        .await
        .map_err(|e| format!("Input read failed: {e}"))?
        .map_err(String::from)
}

#[tauri::command]
pub async fn read_bsl_board_status(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::BoardStatus, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || discovery::read_session_bsl_board_status(&svc))
        .await
        .map_err(|error| format!("BSL status task failed: {error}"))?
        .map_err(String::from)
}

#[tauri::command]
pub async fn inspect_bsl_usb() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let boards = discovery::inspect_bsl_usb()?;
        Ok(boards.iter().map(ToString::to_string).collect())
    })
    .await
    .map_err(|error| format!("BSL USB inspection task failed: {error}"))?
}

#[tauri::command]
pub async fn list_jcz_usb_devices() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let devices = machine::list_jcz_usb_devices().map_err(String::from)?;
        serde_json::to_value(devices)
            .map_err(|error| format!("Serializing JCZ USB devices failed: {error}"))
    })
    .await
    .map_err(|error| format!("USB controller enumeration task failed: {error}"))?
}

#[tauri::command]
pub async fn begin_usb_controller_connection(
    bus_id: String,
    device_address: u8,
    port_numbers: Vec<u8>,
    selection: ControllerSelection,
    galvo: Option<machine::GalvoConnectionOptions>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = machine::begin_usb_controller_connection(
            &svc,
            machine::BeginUsbControllerConnectionInput {
                bus_id,
                device_address,
                port_numbers,
                selection,
                galvo,
            },
        )
        .map_err(String::from)?;
        if matches!(result, ControllerConnectionResult::Connected { .. }) {
            galvo_io::ensure_monitor_if_stop_configured(&svc);
        }
        Ok(result)
    })
    .await
    .map_err(|error| format!("USB controller connection task failed: {error}"))?
}

#[tauri::command]
pub async fn continue_controller_connection(
    attempt_id: String,
    selection: ControllerSelection,
    decision: Option<ControllerMismatchDecision>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = machine::continue_controller_connection(
            &svc,
            machine::ContinueControllerConnectionInput {
                attempt_id,
                selection,
                decision,
            },
        )
        .map_err(String::from)?;
        if matches!(result, ControllerConnectionResult::Connected { .. }) {
            galvo_io::ensure_monitor_if_stop_configured(&svc);
        }
        Ok(result)
    })
    .await
    .map_err(|error| format!("Controller connection task failed: {error}"))?
}

#[tauri::command(async)]
pub fn disconnect_machine(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::disconnect_machine(&svc).map_err(Into::into)
}

#[tauri::command(async)]
pub fn get_machine_status(svc: State<'_, Arc<ServiceContext>>) -> Result<MachineStatus, String> {
    machine::machine_status(&svc).map_err(Into::into)
}

// The status reads below are polled several times a second. They run off the
// main thread so that no machine lock, however briefly held, can freeze the
// window or delay a command queued behind them.
#[tauri::command(async)]
pub fn get_machine_runtime_state(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<machine::MachineRuntimeState, String> {
    machine::runtime_state(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn get_machine_coordinates_valid(svc: State<'_, Arc<ServiceContext>>) -> bool {
    machine::machine_coordinates_valid(&svc)
}

#[tauri::command(async)]
pub fn get_session_state(svc: State<'_, Arc<ServiceContext>>) -> Result<SessionState, String> {
    machine::session_state(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn machine_home(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::home(&svc).map_err(Into::into)
}

// Off the main thread: it returns when the laser head has finished moving.
#[tauri::command(async)]
pub fn machine_probe_autofocus(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::probe_autofocus(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn machine_unlock(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::unlock(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn machine_jog(
    x_mm: f64,
    y_mm: f64,
    z_mm: Option<f64>,
    feed_rate: f64,
    continuous: Option<bool>,
    previous_step: Option<Uuid>,
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn machine_jog_cancel(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::jog_cancel(&svc).map_err(Into::into)
}

// Off the main thread so this slow command neither freezes the window
// nor delays Emergency Stop.
#[tauri::command(async)]
pub async fn run_preflight_check(
    svc: State<'_, Arc<ServiceContext>>,
    job_options: Option<SessionJobOptions>,
) -> Result<PreflightReport, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        machine::run_preflight_check_with_options(&svc, &job_options.unwrap_or_default())
            .map_err(String::from)
    })
    .await
    .map_err(|error| format!("Job preflight task failed: {error}"))?
}

#[tauri::command]
pub async fn start_job(
    svc: State<'_, Arc<ServiceContext>>,
    job_options: Option<SessionJobOptions>,
    allow_advisories: Option<bool>,
    diagnostic_ms: Option<i64>,
) -> Result<JobProgress, String> {
    let svc = svc.inner().clone();
    let tick_svc = svc.clone();
    let options = job_options.unwrap_or_default();
    let allow_advisories = allow_advisories.unwrap_or(false);
    let progress = tauri::async_runtime::spawn_blocking(move || {
        let _scope = super::feedback::start_job_diagnostics(diagnostic_ms);
        machine::start_job_with_options_confirming_advisories(&svc, &options, allow_advisories)
            .map_err(String::from)
    })
    .await
    .map_err(|error| format!("Job start task failed: {error}"))??;
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

#[tauri::command(async)]
pub fn get_job_progress(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Option<JobProgress>, String> {
    machine::job_progress(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn pause_job(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::pause_job(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn resume_job(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::resume_job(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn cancel_job(
    svc: State<'_, Arc<ServiceContext>>,
    expected_frame_id: Option<Uuid>,
) -> Result<(), String> {
    match expected_frame_id {
        Some(id) => machine::cancel_job_if_frame(&svc, id),
        None => machine::cancel_job(&svc),
    }
    .map_err(Into::into)
}

#[tauri::command]
pub fn get_job_recovery(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Option<JobRecoverySummary>, ServiceError> {
    continue_job::get_job_recovery(&svc)
}

#[tauri::command]
pub fn discard_job_recovery(svc: State<'_, Arc<ServiceContext>>) -> Result<(), ServiceError> {
    continue_job::discard_job_recovery(&svc)
}

/// Returns the structured error so the refusal details (`blocker`,
/// `needs_home`) reach the frontend.
#[tauri::command]
pub async fn check_job_continue(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<JobContinuePlan, ServiceError> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || continue_job::check_job_continue(&svc))
        .await
        .map_err(|error| ServiceError::internal(format!("Continue check task failed: {error}")))?
}

#[tauri::command]
pub async fn start_job_continue(
    svc: State<'_, Arc<ServiceContext>>,
    restart_line: usize,
) -> Result<JobProgress, ServiceError> {
    let svc = svc.inner().clone();
    let tick_svc = svc.clone();
    let progress = tauri::async_runtime::spawn_blocking(move || {
        continue_job::start_job_continue(&svc, restart_line)
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Continue start task failed: {error}")))??;
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

/// Frames the part of the stopped job that is still to burn. Returns the
/// structured error so `needs_home` and `blocker` reach the frontend.
#[tauri::command]
pub async fn frame_job_continue_remainder(
    svc: State<'_, Arc<ServiceContext>>,
    restart_line: usize,
) -> Result<JobProgress, ServiceError> {
    let svc = svc.inner().clone();
    let tick_svc = svc.clone();
    let progress = tauri::async_runtime::spawn_blocking(move || {
        continue_job::frame_job_continue_remainder(&svc, restart_line)
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Continue frame task failed: {error}")))??;
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

/// Have the continuous galvo frame `frame_id` follow the artwork as it is
/// now. `false` when its outline has not changed. A refused outline leaves
/// the frame as it is.
#[tauri::command]
pub async fn update_frame(
    svc: State<'_, Arc<ServiceContext>>,
    frame_id: Uuid,
    project_id: Uuid,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    feed_rate: Option<f64>,
) -> Result<bool, ServiceError> {
    let svc = svc.inner().clone();
    let mode = frame_mode.unwrap_or_else(|| "rectangular".to_string());
    let ids = machine::frame_selection(selected_object_ids)?;
    tauri::async_runtime::spawn_blocking(move || {
        machine::update_frame(&svc, frame_id, project_id, &mode, &ids, feed_rate)
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Frame update task failed: {error}")))?
}

#[tauri::command(async)]
pub fn finish_framing(svc: State<'_, Arc<ServiceContext>>, frame_id: Uuid) -> Result<(), String> {
    machine::finish_framing(&svc, frame_id).map_err(Into::into)
}

#[tauri::command]
pub fn get_machine_profiles(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<MachineProfile>, String> {
    profiles::list_profiles(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn save_machine_profile(
    profile: MachineProfile,
    svc: State<'_, Arc<ServiceContext>>,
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
            gcode_sources: profile.gcode_sources,
            custom_gcode_dialect: profile.custom_gcode_dialect,
        },
    )
    .map_err(Into::into)
}

#[tauri::command]
pub fn preview_custom_gcode_dialect(
    dialect: beambench_core::CustomGcodeDialect,
    s_value_max: Option<u32>,
) -> beambench_grbl::CustomGcodePreview {
    beambench_grbl::preview_custom_gcode_dialect(&dialect, s_value_max.unwrap_or(1000))
}

#[tauri::command]
pub fn export_machine_profile(
    profile_id: MachineProfileId,
    path: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    profiles::export_machine_profile_to_path(&svc, profile_id, &PathBuf::from(path))
        .map_err(Into::into)
}

#[tauri::command]
pub fn import_machine_profile(
    path: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    profiles::import_machine_profile_from_path(&svc, &PathBuf::from(path)).map_err(Into::into)
}

#[tauri::command]
pub async fn preview_device_file_import(
    path: String,
) -> Result<beambench_core::import_lbdev::DeviceFileImportReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        profiles::preview_device_file_import(&PathBuf::from(path)).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Device file preview failed: {e}"))?
}

#[tauri::command]
pub fn apply_device_file_import(
    profiles: Vec<MachineProfile>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<MachineProfile>, String> {
    crate::commands::machine::profiles::apply_device_file_import(&svc, profiles).map_err(Into::into)
}

#[tauri::command]
pub fn delete_machine_profile(
    profile_id: MachineProfileId,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    profiles::delete_profile(&svc, profile_id).map_err(Into::into)
}

/// Runs a galvo setup step off the main thread: the steps read files and wait
/// for the settings lock.
async fn bsl_setup_task<T: Send + 'static>(
    svc: &State<'_, Arc<ServiceContext>>,
    step: impl FnOnce(&ServiceContext) -> Result<T, ServiceError> + Send + 'static,
) -> Result<T, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || step(&svc).map_err(Into::into))
        .await
        .map_err(|error| format!("Galvo setup failed: {error}"))?
}

fn log_bsl_added(saved: &Result<MachineProfile, String>, kind: &str) {
    match saved {
        Ok(profile) => tracing::info!(profile = %profile.id, kind, "Galvo setup added a machine"),
        Err(error) => tracing::warn!(%error, kind, "Galvo setup could not add a machine"),
    }
}

/// Look for a galvo laser's saved settings on this computer.
#[tauri::command]
pub async fn discover_bsl_setup(
    svc: State<'_, Arc<ServiceContext>>,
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

/// Read one laser's saved settings into a draft. Nothing is saved.
#[tauri::command]
pub async fn inspect_bsl_import(
    selection: bsl_setup::BslSetupSelection,
    record_id: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bsl_setup::BslSetupDraft, String> {
    bsl_setup_task(&svc, move |ctx| {
        bsl_setup::inspect_bsl_import_with_record_id(ctx, selection, record_id.as_deref())
    })
    .await
}

/// The user chooses the destination in a native dialog before any USB read.
#[tauri::command]
pub async fn backup_bsl_board(
    window: tauri::Window,
    usb_path: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    bsl_setup_task(&svc, move |ctx| {
        let Some(folder) = window.dialog().file().blocking_pick_folder() else {
            return Ok(None);
        };
        let path = folder
            .into_path()
            .map_err(|_| ServiceError::invalid_input("Choose a local folder."))?;
        let backup = bsl_setup::backup_bsl_board(ctx, usb_path.as_deref(), &path)?;
        Ok(Some(backup.to_string_lossy().into_owned()))
    })
    .await
}

/// Read the connected laser's own settings from the laser into a draft. Nothing
/// is saved.
#[tauri::command]
pub async fn read_bsl_from_board(
    usb_path: Option<String>,
    record_id: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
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

/// Save a reviewed draft as a new, active galvo machine.
#[tauri::command]
pub async fn apply_bsl_import(
    draft: bsl_setup::BslSetupDraft,
    name: String,
    other_machine: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let other = other_machine.unwrap_or(false);
    let saved = bsl_setup_task(&svc, move |svc| {
        bsl_setup::apply_bsl_import(svc, draft, name, other)
    })
    .await;
    log_bsl_added(&saved, "imported");
    saved
}

/// Add a named galvo laser with standard values and make it the active machine.
#[tauri::command]
pub async fn add_basic_bsl(
    name: String,
    other_machine: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let other = other_machine.unwrap_or(false);
    let saved = bsl_setup_task(&svc, move |svc| bsl_setup::add_basic_bsl(svc, name, other)).await;
    log_bsl_added(&saved, "standard values");
    saved
}

/// Runs off the main thread: it waits for the settings lock.
#[tauri::command]
pub async fn set_bsl_door_check(
    profile_id: MachineProfileId,
    enabled: bool,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_bsl_door_check(&svc, profile_id, enabled).map_err(Into::into)
    })
    .await
    .map_err(|error| format!("Saving the door check setting failed: {error}"))?
}

#[tauri::command]
pub async fn set_galvo_io_config(
    profile_id: MachineProfileId,
    io: beambench_core::galvo::GalvoIoConfig,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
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

#[tauri::command]
pub async fn detect_galvo_input_pin(
    timeout_ms: Option<u64>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<galvo_io::DetectedGalvoPin, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        galvo_io::detect_galvo_input_pin(&svc, timeout_ms).map_err(Into::into)
    })
    .await
    .map_err(|error| format!("Detecting galvo input pin failed: {error}"))?
}

#[tauri::command]
pub async fn set_galvo_foot_pedal_armed(
    armed: bool,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bool, String> {
    let svc = svc.inner().clone();
    let request = galvo_io::PedalRequest::capture(&svc, armed).map_err(String::from)?;
    tauri::async_runtime::spawn_blocking(move || request.apply(&svc).map_err(String::from))
        .await
        .map_err(|error| format!("Updating foot pedal arm state failed: {error}"))?
}

/// Runs off the main thread: it waits for the settings and session locks.
#[tauri::command]
pub async fn set_galvo_source_limits(
    profile_id: MachineProfileId,
    sources: Vec<profiles::GalvoSourceLimitsInput>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_galvo_source_limits(&svc, profile_id, sources).map_err(Into::into)
    })
    .await
    .map_err(|error| format!("Saving laser source limits failed: {error}"))?
}

#[tauri::command]
pub async fn set_galvo_pointer(
    profile_id: MachineProfileId,
    offset: [f64; 2],
    scale_pct: Option<[f64; 2]>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_galvo_pointer(&svc, profile_id, offset, scale_pct).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving pointer settings failed: {e}"))?
}

#[tauri::command]
pub async fn set_bsl_pointer(
    profile_id: MachineProfileId,
    offset: [f64; 2],
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_bsl_pointer(&svc, profile_id, offset).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving pointer offset failed: {e}"))?
}

#[tauri::command]
pub async fn bsl_height_points(profile_id: MachineProfileId) -> Result<Vec<[f64; 3]>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        bsl_setup::bsl_height_points(profile_id).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Reading height calibration failed: {e}"))?
}

#[tauri::command]
pub async fn set_galvo_timing(
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_galvo_timing(&svc, profile_id, timing).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving scanner timing failed: {e}"))?
}

#[tauri::command]
pub async fn set_bsl_timing(
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_bsl_timing(&svc, profile_id, timing).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving scanner timing failed: {e}"))?
}

#[tauri::command]
pub async fn set_jcz_hardware_params(
    profile_id: MachineProfileId,
    params: profiles::JczHardwareParamsInput,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        profiles::set_jcz_hardware_params(&svc, profile_id, params).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving JCZ hardware parameters failed: {e}"))?
}

#[tauri::command]
pub async fn save_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot: beambench_core::GalvoLensSlot,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        galvo_lens_slots::save_galvo_lens_slot(&svc, profile_id, slot).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Saving galvo lens slot failed: {e}"))?
}

#[tauri::command]
pub async fn select_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot_id: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        galvo_lens_slots::select_galvo_lens_slot(&svc, profile_id, &slot_id).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Switching galvo lens slot failed: {e}"))?
}

#[tauri::command]
pub async fn delete_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot_id: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        galvo_lens_slots::delete_galvo_lens_slot(&svc, profile_id, &slot_id).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Deleting galvo lens slot failed: {e}"))?
}

#[tauri::command]
pub fn get_machine_profile_presets() -> Vec<profiles::MachineProfilePreset> {
    profiles::profile_presets()
}

#[tauri::command]
pub fn suggest_machine_profile_preset(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<profiles::PresetSuggestion, String> {
    profiles::suggest_profile_preset(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn get_machine_profile_preset_diff(
    profile_id: MachineProfileId,
    preset_id: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<profiles::ProfileFieldDiff>, String> {
    profiles::profile_preset_diff(&svc, profile_id, &preset_id).map_err(Into::into)
}

#[tauri::command]
pub fn apply_machine_profile_preset(
    profile_id: MachineProfileId,
    preset_id: String,
    confirm_diff: bool,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<profiles::ApplyPresetResult, String> {
    if !confirm_diff {
        return Err(
            "Applying this preset changes profile fields and requires explicit confirmation."
                .to_string(),
        );
    }
    profiles::apply_profile_preset(&svc, profile_id, &preset_id).map_err(Into::into)
}

#[tauri::command]
pub fn set_active_profile(
    profile_id: Option<MachineProfileId>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    profiles::set_active_profile(&svc, profile_id).map_err(Into::into)
}

#[tauri::command]
pub fn start_machine_discovery(
    tcp_targets: Option<Vec<DiscoveryTcpTarget>>,
    usb_targets: Option<Vec<DiscoveryUsbTarget>>,
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn get_machine_discovery_state(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<DiscoveryScanState, String> {
    discovery::get_discovery_state(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn cancel_machine_discovery(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<DiscoveryScanState, String> {
    discovery::cancel_discovery(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn bootstrap_machine_profile(
    candidate_id: String,
    profile_name: Option<String>,
    activate: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    discovery::bootstrap_profile(
        &svc,
        discovery::BootstrapProfileInput {
            candidate_id,
            profile_name,
            activate: activate.unwrap_or(true),
        },
    )
    .map_err(Into::into)
}

#[tauri::command]
pub async fn frame_job(
    svc: State<'_, Arc<ServiceContext>>,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    laser_on_override: Option<bool>,
    feed_rate: Option<f64>,
    use_visible_source: Option<bool>,
) -> Result<JobProgress, ServiceError> {
    let svc = svc.inner().clone();
    let tick_svc = svc.clone();
    let mode = frame_mode.unwrap_or_else(|| "rectangular".to_string());
    let ids = machine::frame_selection(selected_object_ids)?;
    let progress = tauri::async_runtime::spawn_blocking(move || {
        machine::frame_job_with_visible_source(
            &svc,
            &mode,
            &ids,
            laser_on_override.unwrap_or(false),
            feed_rate,
            use_visible_source,
        )
    })
    .await
    .map_err(|error| ServiceError::internal(format!("Frame start task failed: {error}")))??;
    machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}

#[tauri::command]
pub fn set_feed_override(
    action: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    machine::set_feed_override(&svc, &action).map_err(Into::into)
}

#[tauri::command]
pub fn set_spindle_override(
    action: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    machine::set_spindle_override(&svc, &action).map_err(Into::into)
}

// Off the main thread: synchronous commands run there one at a time, so a
// slow one (a large preflight plan, a connection handshake) would make
// Emergency Stop wait in line. The backend locks are designed for this.
#[tauri::command(async)]
pub fn emergency_stop(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::emergency_stop(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn set_work_origin(svc: State<'_, Arc<ServiceContext>>) -> Result<(f64, f64), String> {
    machine::set_work_origin(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn reset_work_origin(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::reset_work_origin(&svc).map_err(Into::into)
}

// ---------------------------------------------------------------------------
// Machine, material, and macro commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn send_gcode_line(svc: State<'_, Arc<ServiceContext>>, line: String) -> Result<(), String> {
    svc.send_gcode_line(&line)
}

#[tauri::command]
pub fn get_console_log(
    svc: State<'_, Arc<ServiceContext>>,
    limit: usize,
) -> Result<Vec<ConsoleEntry>, String> {
    svc.get_console_log(limit)
}

#[tauri::command]
pub fn clear_console_log(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    svc.clear_console_log()
}

#[tauri::command]
pub fn get_material_presets(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<MaterialPreset>, String> {
    svc.get_materials()
}

#[tauri::command]
pub fn save_material_preset(
    svc: State<'_, Arc<ServiceContext>>,
    preset: MaterialPreset,
) -> Result<(), String> {
    svc.save_material(preset)?;
    // Persist to disk
    let presets = svc.get_materials()?;
    persist::save_material_presets(&presets)
        .map_err(|e| format!("Failed to persist materials: {e}"))
}

#[tauri::command]
pub fn delete_material_preset(
    svc: State<'_, Arc<ServiceContext>>,
    preset_id: String,
) -> Result<(), String> {
    let id = Uuid::parse_str(&preset_id).map_err(|e| format!("Invalid UUID: {e}"))?;
    svc.delete_material(id)?;
    let presets = svc.get_materials()?;
    persist::save_material_presets(&presets)
        .map_err(|e| format!("Failed to persist materials: {e}"))
}

#[tauri::command]
pub fn apply_material_preset(
    svc: State<'_, Arc<ServiceContext>>,
    preset_id: String,
    layer_id: String,
) -> Result<beambench_service::MaterialApplyResponse, String> {
    let pid = Uuid::parse_str(&preset_id).map_err(|e| format!("Invalid UUID: {e}"))?;
    let lid = parse_id(&layer_id)?;
    let mut guard = svc.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_mut().ok_or("No project open")?;
    let response = svc.apply_material(pid, lid, project)?;
    drop(guard);
    beambench_service::ops::planning::invalidate_plan_cache(&svc).map_err(|e| format!("{e}"))?;
    svc.emit_event(
        "project.layer.updated",
        serde_json::json!({
            "layer_id": layer_id,
        }),
    );
    Ok(response)
}

/// Apply a material preset to a caller-supplied seed entry without touching project state.
///
/// Used by the quality-test dialogs (Material/Focus/Interval) to compose seed values without
/// mutating the active project, plan cache, undo stack, or emitting layer-update events.
#[tauri::command]
pub fn apply_material_preset_to_seed(
    svc: State<'_, Arc<ServiceContext>>,
    preset_id: String,
    seed: CutEntry,
) -> Result<(CutEntry, Vec<beambench_service::MaterialApplyWarning>), String> {
    let pid = Uuid::parse_str(&preset_id).map_err(|e| format!("Invalid UUID: {e}"))?;
    svc.apply_preset_to_seed(pid, seed)
}

#[tauri::command]
pub fn export_material_presets(
    svc: State<'_, Arc<ServiceContext>>,
    path: String,
) -> Result<(), String> {
    let presets = svc.get_materials()?;
    let json =
        serde_json::to_string_pretty(&presets).map_err(|e| format!("Serialize failed: {e}"))?;
    std::fs::write(&path, json).map_err(|e| format!("Write failed: {e}"))
}

#[tauri::command]
pub fn import_material_presets(
    svc: State<'_, Arc<ServiceContext>>,
    path: String,
) -> Result<Vec<MaterialPreset>, String> {
    let data = std::fs::read_to_string(&path).map_err(|e| format!("Read failed: {e}"))?;
    let imported: Vec<MaterialPreset> =
        serde_json::from_str(&data).map_err(|e| format!("Parse failed: {e}"))?;
    import_materials_atomic(&svc, imported, |presets| {
        persist::save_material_presets(presets)
            .map_err(|e| format!("Failed to persist materials: {e}"))
    })
}

/// Preview conversion without changing the user's library. Bound reads as well
/// as XML parsing, including when the selected file grows during the read.
#[tauri::command]
pub async fn preview_clb_material_library(
    path: String,
) -> Result<beambench_core::import_clb::ClbImportReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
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

/// Commit exactly the converted presets shown in the preview, even if the
/// source file has since changed. Use the same atomic save as JSON import.
#[tauri::command]
pub fn import_reviewed_material_presets(
    svc: State<'_, Arc<ServiceContext>>,
    presets: Vec<MaterialPreset>,
) -> Result<Vec<MaterialPreset>, String> {
    import_materials_atomic(&svc, presets, |presets| {
        persist::save_material_presets(presets)
            .map_err(|e| format!("Failed to persist materials: {e}"))
    })
}

#[tauri::command]
pub fn get_macros(svc: State<'_, Arc<ServiceContext>>) -> Result<Vec<MacroDefinition>, String> {
    svc.get_macros()
}

#[tauri::command]
pub fn save_macro(
    svc: State<'_, Arc<ServiceContext>>,
    macro_def: MacroDefinition,
) -> Result<(), String> {
    svc.save_macro(macro_def)?;
    let macros = svc.get_macros()?;
    persist::save_macros(&macros).map_err(|e| format!("Failed to persist macros: {e}"))
}

#[tauri::command]
pub fn delete_macro(svc: State<'_, Arc<ServiceContext>>, macro_id: String) -> Result<(), String> {
    let id = Uuid::parse_str(&macro_id).map_err(|e| format!("Invalid UUID: {e}"))?;
    svc.delete_macro(id)?;
    let macros = svc.get_macros()?;
    persist::save_macros(&macros).map_err(|e| format!("Failed to persist macros: {e}"))
}

// Off the main thread: the macro waits for the controller to acknowledge each
// line, which takes as long as the slowest line does.
#[tauri::command(async)]
pub fn run_macro(svc: State<'_, Arc<ServiceContext>>, macro_id: String) -> Result<(), String> {
    let id = Uuid::parse_str(&macro_id).map_err(|e| format!("Invalid UUID: {e}"))?;
    let macros = svc.get_macros()?;
    let macro_def = macros
        .iter()
        .find(|m| m.id == id)
        .ok_or_else(|| format!("Macro {id} not found"))?;

    machine::run_macro_commands(&svc, &macro_def.commands)?;
    Ok(())
}

#[tauri::command]
pub fn export_macros(svc: State<'_, Arc<ServiceContext>>, path: String) -> Result<(), String> {
    let macros = svc.get_macros()?;
    let json =
        serde_json::to_string_pretty(&macros).map_err(|e| format!("Serialize failed: {e}"))?;
    std::fs::write(&path, json).map_err(|e| format!("Write failed: {e}"))
}

#[tauri::command]
pub fn import_macros(
    svc: State<'_, Arc<ServiceContext>>,
    path: String,
) -> Result<Vec<MacroDefinition>, String> {
    let data = std::fs::read_to_string(&path).map_err(|e| format!("Read failed: {e}"))?;
    let imported: Vec<MacroDefinition> =
        serde_json::from_str(&data).map_err(|e| format!("Parse failed: {e}"))?;
    import_macros_atomic(&svc, imported, |macros| {
        persist::save_macros(macros).map_err(|e| format!("Failed to persist macros: {e}"))
    })
}

#[tauri::command]
pub fn get_controller_info(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<HashMap<String, String>, String> {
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

#[tauri::command]
pub fn move_laser_to(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn move_laser_to_project_point(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn return_to_homed_xy(
    svc: State<'_, Arc<ServiceContext>>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    machine::return_to_homed_xy(&svc, feed_rate.unwrap_or(3000.0)).map_err(Into::into)
}

#[tauri::command]
pub fn move_laser_to_machine(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub async fn laser_fire_start(
    svc: State<'_, Arc<ServiceContext>>,
    power_percent: Option<f64>,
) -> Result<machine::LaserFireStartResult, String> {
    let ctx = svc.inner().clone();
    let generation = ctx
        .fire_stop_generation
        .load(std::sync::atomic::Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        machine::laser_fire_start_if_current(ctx, power_percent, generation).map_err(String::from)
    })
    .await
    .map_err(|error| format!("Manual fire task failed: {error}"))?
}

#[tauri::command]
pub fn laser_fire_keepalive(
    svc: State<'_, Arc<ServiceContext>>,
    token: String,
) -> Result<(), String> {
    machine::laser_fire_keepalive(&svc, &token).map_err(Into::into)
}

#[tauri::command]
pub fn laser_fire_stop(
    svc: State<'_, Arc<ServiceContext>>,
    token: Option<String>,
) -> Result<(), String> {
    if let Some(token) = token {
        return machine::laser_fire_stop(&svc, &token).map_err(Into::into);
    }
    // Pointer release while fire-on still owns the transport. The UI also
    // sends a tokened stop if acknowledgement won the race.
    svc.fire_stop_generation
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    Ok(())
}

#[tauri::command]
pub fn get_grbl_settings(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<HashMap<String, String>, String> {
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

#[tauri::command]
pub fn read_ruida_settings(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<beambench_service::ops::ruida_settings::RuidaSettingValue>, String> {
    beambench_service::ops::ruida_settings::read_ruida_settings(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn write_ruida_settings(
    svc: State<'_, Arc<ServiceContext>>,
    writes: Vec<beambench_service::ops::ruida_settings::RuidaSettingWriteItem>,
) -> Result<beambench_service::ops::ruida_settings::RuidaSettingsWriteResult, String> {
    beambench_service::ops::ruida_settings::write_ruida_settings(&svc, writes).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::AppSettings;

    fn material_preset(name: &str) -> MaterialPreset {
        MaterialPreset {
            id: Uuid::new_v4(),
            name: name.to_string(),
            material: "Wood".to_string(),
            ..MaterialPreset::default()
        }
    }

    fn macro_def(name: &str) -> MacroDefinition {
        MacroDefinition {
            id: Uuid::new_v4(),
            name: name.to_string(),
            description: format!("{name} description"),
            commands: vec!["G0 X0 Y0".to_string()],
            hotkey: None,
            show_in_toolbar: false,
        }
    }

    #[test]
    fn import_macros_atomic_preserves_existing_macros_when_persist_fails() {
        let svc = ServiceContext::with_settings(AppSettings::default());
        let existing = macro_def("Existing");
        svc.save_macro(existing.clone()).unwrap();

        let imported = vec![macro_def("First"), macro_def("Second")];
        let result = import_macros_atomic(&svc, imported, |_| Err("persist failed".to_string()));

        assert_eq!(result.unwrap_err(), "persist failed");
        assert_eq!(svc.get_macros().unwrap(), vec![existing]);
    }

    #[test]
    fn import_materials_atomic_preserves_existing_presets_when_persist_fails() {
        let svc = ServiceContext::with_settings(AppSettings::default());
        let existing = material_preset("Existing");
        svc.save_material(existing.clone()).unwrap();

        let imported = vec![material_preset("First"), material_preset("Second")];
        let result = import_materials_atomic(&svc, imported, |_| Err("persist failed".to_string()));

        assert_eq!(result.unwrap_err(), "persist failed");
        assert_eq!(svc.get_materials().unwrap(), vec![existing]);
    }

    #[test]
    fn import_materials_atomic_replaces_presets_only_after_successful_persist() {
        let svc = ServiceContext::with_settings(AppSettings::default());
        let existing = material_preset("Existing");
        svc.save_material(existing.clone()).unwrap();

        let imported = vec![material_preset("First"), material_preset("Second")];
        let merged = import_materials_atomic(&svc, imported, |_| Ok(())).unwrap();

        let stored = svc.get_materials().unwrap();
        assert_eq!(stored.len(), 3);
        assert_eq!(stored, merged);
        assert_eq!(stored[0], existing);
        assert!(stored[1].id != stored[2].id);
        assert_ne!(stored[1].id, stored[0].id);
        assert_ne!(stored[2].id, stored[0].id);
    }

    #[test]
    fn reviewed_clb_import_preserves_settings_notes_and_existing_library() {
        let svc = ServiceContext::with_settings(AppSettings::default());
        let existing = material_preset("Existing");
        svc.save_material(existing.clone()).unwrap();
        let report = beambench_core::import_clb::parse_clb_library(
            r#"<LightBurnLibrary><Material name="Birch"><Entry Thickness="3" Desc="Cut"><CutSetting type="Cut"><speed Value="10"/><kerf Value="0.2"/></CutSetting></Entry></Material></LightBurnLibrary>"#,
        ).unwrap();
        let imported = report.presets[0].clone();
        let merged = import_materials_atomic(&svc, report.presets, |presets| {
            let json = serde_json::to_string(presets).unwrap();
            let roundtrip: Vec<MaterialPreset> = serde_json::from_str(&json).unwrap();
            assert_eq!(roundtrip[1].notes, imported.notes);
            Ok(())
        })
        .unwrap();
        assert_eq!(merged[0], existing);
        assert_eq!(merged[1].speed_mm_min, 600.0);
        assert_eq!(merged[1].notes, imported.notes);
        assert_ne!(merged[1].id, imported.id);
        assert_eq!(svc.get_materials().unwrap(), merged);
    }

    #[test]
    fn import_macros_atomic_replaces_macros_only_after_successful_persist() {
        let svc = ServiceContext::with_settings(AppSettings::default());
        let existing = macro_def("Existing");
        svc.save_macro(existing.clone()).unwrap();

        let imported = vec![macro_def("First"), macro_def("Second")];
        let merged = import_macros_atomic(&svc, imported, |_| Ok(())).unwrap();

        let stored = svc.get_macros().unwrap();
        assert_eq!(stored.len(), 3);
        assert_eq!(stored, merged);
        assert_eq!(stored[0], existing);
        assert!(stored[1].id != stored[2].id);
        assert_ne!(stored[1].id, stored[0].id);
        assert_ne!(stored[2].id, stored[0].id);
    }
}

#[tauri::command]
pub fn set_grbl_setting(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn get_saved_positions(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    let guard = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
    Ok(guard.saved_positions.clone())
}

#[tauri::command]
pub fn save_position(
    svc: State<'_, Arc<ServiceContext>>,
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

#[tauri::command]
pub fn delete_saved_position(
    svc: State<'_, Arc<ServiceContext>>,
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

// Optimization is project-scoped. The former machine-scoped compatibility
// commands were removed; use `commands::project::set_optimization`.
