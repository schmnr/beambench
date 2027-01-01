use beambench_api::commands::machine::*;
// Machine connection and job control Tauri commands.

use std::collections::HashMap;
use std::sync::Arc;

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
use beambench_service::ops::job_recovery::continue_job::{JobContinuePlan, JobRecoverySummary};
use beambench_service::ops::planning::SessionJobOptions;
use beambench_service::ops::{
    bsl_setup, discovery, galvo_field_cal_ops, galvo_io, machine, profiles,
};
use beambench_service::persist;
use beambench_service::{ServiceContext, ServiceError};
use tauri::State;
use uuid::Uuid;

use super::project::parse_id;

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
    beambench_api::commands::machine::connect_machine_candidate(
        candidate_id,
        record_id,
        svc.inner().clone(),
    )
}

/// Connect at exactly the chosen port and speed, with no detection. Offered
/// for when the normal connection fails.
#[tauri::command(async)]
pub fn connect_serial_manually(
    port_name: String,
    baud_rate: u32,
    controller: machine::ManualSerialController,
    confirmed_s_value_max: u32,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ControllerConnectionResult, String> {
    beambench_api::commands::machine::connect_serial_manually(
        port_name,
        baud_rate,
        controller,
        confirmed_s_value_max,
        svc.inner().clone(),
    )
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
    beambench_api::commands::machine::pair_xtool_v2(host, port, svc.inner().clone()).await
}

#[tauri::command]
pub async fn xtool_v2_measure(
    x_mm: Option<f64>,
    y_mm: Option<f64>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<serde_json::Value, String> {
    beambench_api::commands::machine::xtool_v2_measure(x_mm, y_mm, svc.inner().clone()).await
}

#[tauri::command]
pub async fn capture_xtool_v2_camera(
    camera_kind: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_common::CameraFrameHandle, String> {
    beambench_api::commands::machine::capture_xtool_v2_camera(camera_kind, svc.inner().clone())
        .await
}

#[tauri::command]
pub async fn capture_aliencell_camera(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_common::CameraFrameHandle, String> {
    beambench_api::commands::machine::capture_aliencell_camera(svc.inner().clone()).await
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
    beambench_api::commands::machine::bsl_status_available()
}

#[tauri::command]
pub fn bsl_work_light_configured() -> bool {
    beambench_api::commands::machine::bsl_work_light_configured()
}

/// Linux: install the rule that lets this user open laser controllers over
/// USB. The desktop asks for the administrator password.
#[tauri::command]
pub async fn allow_usb_access() -> Result<(), String> {
    beambench_api::commands::machine::allow_usb_access().await
}

#[tauri::command]
pub async fn set_bsl_work_light(
    svc: State<'_, Arc<ServiceContext>>,
    level: discovery::BslWorkLight,
) -> Result<(), String> {
    beambench_api::commands::machine::set_bsl_work_light(svc.inner().clone(), level).await
}

#[tauri::command]
pub async fn rehearse_bsl_artwork(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_service::ops::planning::BslArtworkSummary, String> {
    beambench_api::commands::machine::rehearse_bsl_artwork(svc.inner().clone()).await
}

#[tauri::command]
pub async fn rehearse_bsl_frame(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_service::ops::planning::BslFrameRehearsal, String> {
    beambench_api::commands::machine::rehearse_bsl_frame(svc.inner().clone()).await
}

#[tauri::command]
pub async fn preview_bsl_frame(
    services: State<'_, Arc<beambench_api::commands::Integrations>>,
    project_id: Uuid,
    frame_mode: Option<String>,
    frame_id: Option<Uuid>,
    selected_object_ids: Option<Vec<String>>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    beambench_api::commands::machine::preview_bsl_frame(
        services.inner(),
        project_id,
        frame_mode,
        frame_id,
        selected_object_ids,
        svc.inner().clone(),
    )
    .await
}

/// Have the running frame `frame_id` follow the artwork as it is now. `false`
/// when its outline has not changed. A refused outline leaves the frame as
/// it is.
#[tauri::command]
pub async fn update_bsl_frame(
    services: State<'_, Arc<beambench_api::commands::Integrations>>,
    frame_id: Uuid,
    project_id: Uuid,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bool, String> {
    beambench_api::commands::machine::update_bsl_frame(
        services.inner(),
        frame_id,
        project_id,
        frame_mode,
        selected_object_ids,
        svc.inner().clone(),
    )
    .await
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
    beambench_api::commands::machine::quality_test_bsl_frame(request, svc.inner().clone()).await
}

#[tauri::command]
pub async fn check_bsl_stop(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::WaitOutcome, String> {
    beambench_api::commands::machine::check_bsl_stop(svc.inner().clone()).await
}

#[tauri::command]
pub async fn read_bsl_axes(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::AxisReadback, String> {
    beambench_api::commands::machine::read_bsl_axes(svc.inner().clone()).await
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
    beambench_api::commands::machine::autofocus_bsl(svc.inner().clone(), source).await
}

/// Save where the focus spot is now as one source's focus position.
#[tauri::command]
pub async fn save_bsl_focus(
    paired: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
    source: String,
) -> Result<discovery::FocusReferenceStatus, String> {
    beambench_api::commands::machine::save_bsl_focus(paired, svc.inner().clone(), source).await
}

/// Place the laser's own camera picture on the bed by framing one outline and
/// finding it in the camera.
#[tauri::command]
pub async fn align_bsl_camera(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_common::CameraAlignment, String> {
    beambench_api::commands::machine::align_bsl_camera(svc.inner().clone()).await
}

/// Confirm the saved focus data belongs to this laser without moving it.
#[tauri::command]
pub async fn confirm_bsl_focus_controller(
    svc: State<'_, Arc<ServiceContext>>,
    key: String,
) -> Result<discovery::FocusReferenceStatus, String> {
    beambench_api::commands::machine::confirm_bsl_focus_controller(svc.inner().clone(), key).await
}

/// Which sources of the active laser have a saved focus position.
#[tauri::command]
pub async fn bsl_focus_reference(
    svc: State<'_, Arc<ServiceContext>>,
    retry: Option<bool>,
) -> Result<discovery::FocusReferenceStatus, String> {
    beambench_api::commands::machine::bsl_focus_reference(svc.inner().clone(), retry).await
}

#[tauri::command]
pub async fn galvo_rotary_turn(
    svc: State<'_, Arc<ServiceContext>>,
    steps: i64,
    steps_per_rotation: Option<f64>,
) -> Result<bool, String> {
    beambench_api::commands::machine::galvo_rotary_turn(
        svc.inner().clone(),
        steps,
        steps_per_rotation,
    )
    .await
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
    beambench_api::commands::machine::galvo_burn_red_dot_test_square(
        svc.inner().clone(),
        size_mm,
        speed_mm_s,
        power_pct,
        frequency_khz,
        pulse_width_ns,
        source_id,
    )
    .await
}

#[tauri::command]
pub async fn galvo_frame_red_dot_test_square(
    svc: State<'_, Arc<ServiceContext>>,
    size_mm: f64,
    offset_mm: [f64; 2],
    scale_pct: [f64; 2],
) -> Result<Option<JobProgress>, String> {
    beambench_api::commands::machine::galvo_frame_red_dot_test_square(
        svc.inner().clone(),
        size_mm,
        offset_mm,
        scale_pct,
    )
    .await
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
    beambench_api::commands::machine::galvo_burn_field_cal_pattern(
        svc.inner().clone(),
        size_mm,
        speed_mm_s,
        power_pct,
        frequency_khz,
        pulse_width_ns,
        source_id,
    )
    .await
}

#[tauri::command]
pub async fn galvo_frame_field_cal_pattern(
    svc: State<'_, Arc<ServiceContext>>,
    size_mm: f64,
) -> Result<Option<JobProgress>, String> {
    beambench_api::commands::machine::galvo_frame_field_cal_pattern(svc.inner().clone(), size_mm)
        .await
}

#[tauri::command]
pub async fn galvo_frame_center_crosshair(
    svc: State<'_, Arc<ServiceContext>>,
    arm_length_mm: Option<f64>,
    target: galvo_field_cal_ops::CrosshairTarget,
) -> Result<Option<JobProgress>, String> {
    beambench_api::commands::machine::galvo_frame_center_crosshair(
        svc.inner().clone(),
        arm_length_mm,
        target,
    )
    .await
}

#[tauri::command]
pub async fn frame_galvo_rotary_centerline(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Option<JobProgress>, String> {
    beambench_api::commands::machine::frame_galvo_rotary_centerline(svc.inner().clone()).await
}

#[tauri::command]
pub async fn move_galvo_z_axis(
    svc: State<'_, Arc<ServiceContext>>,
    delta_mm: f64,
) -> Result<machine::GalvoZMoveResult, String> {
    beambench_api::commands::machine::move_galvo_z_axis(svc.inner().clone(), delta_mm).await
}

#[tauri::command]
pub async fn gcode_rotary_test_turn(
    svc: State<'_, Arc<ServiceContext>>,
    direction: i8,
    axis: Option<beambench_core::RotaryAxis>,
    mm_per_rotation: Option<f64>,
    reverse_direction: Option<bool>,
) -> Result<(), String> {
    beambench_api::commands::machine::gcode_rotary_test_turn(
        svc.inner().clone(),
        direction,
        axis,
        mm_per_rotation,
        reverse_direction,
    )
    .await
}

#[tauri::command]
pub async fn ruida_apply_rotary_settings(
    svc: State<'_, Arc<ServiceContext>>,
    input: Option<beambench_service::ops::ruida_rotary::RuidaRotaryApplyInput>,
) -> Result<beambench_service::ops::ruida_rotary::RuidaRotaryApplyResult, String> {
    beambench_api::commands::machine::ruida_apply_rotary_settings(svc.inner().clone(), input).await
}

#[tauri::command]
pub async fn ruida_rotary_test_turn(
    svc: State<'_, Arc<ServiceContext>>,
    input: Option<beambench_service::ops::ruida_rotary::RuidaRotaryTestTurnInput>,
) -> Result<beambench_service::ops::ruida_rotary::RuidaRotaryTestTurnResult, String> {
    beambench_api::commands::machine::ruida_rotary_test_turn(svc.inner().clone(), input).await
}

#[tauri::command]
pub async fn step_bsl_lift(
    svc: State<'_, Arc<ServiceContext>>,
    up: bool,
    distance_mm: f64,
) -> Result<discovery::AxisReadback, String> {
    beambench_api::commands::machine::step_bsl_lift(svc.inner().clone(), up, distance_mm).await
}

#[tauri::command]
pub async fn observe_bsl_cover(
    svc: State<'_, Arc<ServiceContext>>,
    position: discovery::CoverPosition,
    input_bit: u8,
    comparison_id: Option<uuid::Uuid>,
) -> Result<discovery::CoverObservation, String> {
    beambench_api::commands::machine::observe_bsl_cover(
        svc.inner().clone(),
        position,
        input_bit,
        comparison_id,
    )
    .await
}

#[tauri::command]
pub async fn read_bsl_inputs(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::InputReading, String> {
    beambench_api::commands::machine::read_bsl_inputs(svc.inner().clone()).await
}

#[tauri::command]
pub async fn read_e3_status(
    svc: State<'_, Arc<ServiceContext>>,
    candidate_id: String,
) -> Result<discovery::e3::Status, String> {
    let ctx = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || discovery::read_e3_status(&ctx, &candidate_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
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

#[tauri::command]
pub async fn inspect_e3_lens(
    bytes: Vec<u8>,
    field_mm: u16,
) -> Result<discovery::LensInspection, String> {
    tauri::async_runtime::spawn_blocking(move || {
        discovery::inspect_e3_lens(&bytes, field_mm).map_err(String::from)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn read_bsl_board_status(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<discovery::BoardStatus, String> {
    beambench_api::commands::machine::read_bsl_board_status(svc.inner().clone()).await
}

#[tauri::command]
pub async fn send_device_file(
    svc: State<'_, Arc<ServiceContext>>,
    request: beambench_service::ops::device_transfer::TransferRequest,
) -> Result<beambench_service::ops::device_transfer::TransferSummary, String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::device_transfer::send(&ctx, request)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn lumos_monitor(
    svc: State<'_, Arc<ServiceContext>>,
    request: beambench_service::ops::device_transfer::MonitorRequest,
) -> Result<Option<beambench_service::ops::device_transfer::MonitorView>, String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::device_transfer::monitor_lumos(&ctx, request)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn request_output_off(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::machine::request_output_off(&ctx).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn topwisdom_panel_control(
    svc: State<'_, Arc<ServiceContext>>,
    profile_id: String,
    action: String,
) -> Result<(), String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || {
        beambench_service::ops::topwisdom::panel_control(&ctx, profile_id, action)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn read_topwisdom_usb(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<beambench_service::ops::topwisdom::TopWisdomSnapshot, String> {
    beambench_api::commands::machine::read_topwisdom_usb(svc.inner().clone()).await
}

#[tauri::command]
pub async fn inspect_bsl_usb() -> Result<Vec<String>, String> {
    beambench_api::commands::machine::inspect_bsl_usb().await
}

#[tauri::command]
pub async fn list_jcz_usb_devices() -> Result<serde_json::Value, String> {
    beambench_api::commands::machine::list_jcz_usb_devices().await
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
    beambench_api::commands::machine::connect_usb_with_notice(
        beambench_api::commands::Motion(true),
        bus_id,
        device_address,
        port_numbers,
        selection,
        galvo,
        svc.inner().clone(),
    )
    .await
    .map(|(result, _)| result)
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
    beambench_api::commands::machine::get_machine_runtime_state(svc.inner().clone())
}

#[tauri::command]
pub fn get_machine_coordinates_valid(svc: State<'_, Arc<ServiceContext>>) -> bool {
    beambench_api::commands::machine::get_machine_coordinates_valid(svc.inner().clone())
}

#[tauri::command(async)]
pub fn get_session_state(svc: State<'_, Arc<ServiceContext>>) -> Result<SessionState, String> {
    beambench_api::commands::machine::get_session_state(svc.inner().clone())
}

#[tauri::command]
pub fn machine_home(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    machine::home(&svc).map_err(Into::into)
}

// Off the main thread: it returns when the laser head has finished moving.
#[tauri::command(async)]
pub fn machine_probe_autofocus(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    beambench_api::commands::machine::machine_probe_autofocus(svc.inner().clone())
}

#[tauri::command(async)]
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
    beambench_api::commands::machine::machine_jog(
        x_mm,
        y_mm,
        z_mm,
        feed_rate,
        continuous,
        previous_step,
        svc.inner().clone(),
    )
}

#[tauri::command]
pub fn machine_jog_cancel(svc: State<'_, Arc<ServiceContext>>) -> Result<(), String> {
    beambench_api::commands::machine::machine_jog_cancel(svc.inner().clone())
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
    beambench_api::commands::machine::get_job_recovery(svc.inner().clone())
}

#[tauri::command]
pub fn discard_job_recovery(svc: State<'_, Arc<ServiceContext>>) -> Result<(), ServiceError> {
    beambench_api::commands::machine::discard_job_recovery(svc.inner().clone())
}

/// Returns the structured error so the refusal details (`blocker`,
/// `needs_home`) reach the frontend.
#[tauri::command]
pub async fn check_job_continue(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<JobContinuePlan, ServiceError> {
    beambench_api::commands::machine::check_job_continue(svc.inner().clone()).await
}

#[tauri::command]
pub async fn start_job_continue(
    svc: State<'_, Arc<ServiceContext>>,
    restart_line: usize,
) -> Result<JobProgress, ServiceError> {
    beambench_api::commands::machine::start_job_continue(svc.inner().clone(), restart_line).await
}

/// Frames the part of the stopped job that is still to burn. Returns the
/// structured error so `needs_home` and `blocker` reach the frontend.
#[tauri::command]
pub async fn frame_job_continue_remainder(
    svc: State<'_, Arc<ServiceContext>>,
    restart_line: usize,
) -> Result<JobProgress, ServiceError> {
    beambench_api::commands::machine::frame_job_continue_remainder(
        svc.inner().clone(),
        restart_line,
    )
    .await
}

/// Have the continuous galvo frame `frame_id` follow the artwork as it is
/// now. `false` when its outline has not changed. A refused outline leaves
/// the frame as it is.
#[tauri::command]
pub async fn update_frame(
    services: State<'_, Arc<beambench_api::commands::Integrations>>,
    svc: State<'_, Arc<ServiceContext>>,
    frame_id: Uuid,
    project_id: Uuid,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    feed_rate: Option<f64>,
) -> Result<bool, ServiceError> {
    beambench_api::commands::machine::update_frame(
        services.inner(),
        svc.inner().clone(),
        frame_id,
        project_id,
        frame_mode,
        selected_object_ids,
        feed_rate,
    )
    .await
}

#[tauri::command(async)]
pub fn finish_framing(svc: State<'_, Arc<ServiceContext>>, frame_id: Uuid) -> Result<(), String> {
    beambench_api::commands::machine::finish_framing(svc.inner().clone(), frame_id)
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
    beambench_api::commands::machine::save_machine_profile(profile, svc.inner().clone())
}

#[tauri::command]
pub fn preview_custom_gcode_dialect(
    dialect: beambench_core::CustomGcodeDialect,
    s_value_max: Option<u32>,
) -> beambench_grbl::CustomGcodePreview {
    beambench_api::commands::machine::preview_custom_gcode_dialect(dialect, s_value_max)
}

#[tauri::command]
pub fn export_machine_profile(
    profile_id: MachineProfileId,
    path: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    beambench_api::commands::machine::export_machine_profile(profile_id, path, svc.inner().clone())
}

#[tauri::command]
pub fn import_machine_profile(
    path: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::import_machine_profile(path, svc.inner().clone())
}

#[tauri::command]
pub async fn preview_device_file_import(
    path: String,
) -> Result<beambench_core::import_lbdev::DeviceFileImportReport, String> {
    beambench_api::commands::machine::preview_device_file_import(path).await
}

#[tauri::command]
pub fn apply_device_file_import(
    profiles: Vec<MachineProfile>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<MachineProfile>, String> {
    beambench_api::commands::machine::apply_device_file_import(profiles, svc.inner().clone())
}

#[tauri::command]
pub fn delete_machine_profile(
    profile_id: MachineProfileId,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<(), String> {
    profiles::delete_profile(&svc, profile_id).map_err(Into::into)
}

/// Look for a galvo laser's saved settings on this computer.
#[tauri::command]
pub async fn discover_bsl_setup(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bsl_setup::BslSetupCandidates, String> {
    beambench_api::commands::machine::discover_bsl_setup(svc.inner().clone()).await
}

/// Read one laser's saved settings into a draft. Nothing is saved.
#[tauri::command]
pub async fn inspect_bsl_import(
    selection: bsl_setup::BslSetupSelection,
    record_id: Option<String>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bsl_setup::BslSetupDraft, String> {
    beambench_api::commands::machine::inspect_bsl_import(selection, record_id, svc.inner().clone())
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
    beambench_api::commands::machine::read_bsl_from_board(usb_path, record_id, svc.inner().clone())
        .await
}

/// Save a reviewed draft as a new, active galvo machine.
#[tauri::command]
pub async fn apply_bsl_import(
    draft: bsl_setup::BslSetupDraft,
    name: String,
    other_machine: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::apply_bsl_import(
        draft,
        name,
        other_machine,
        svc.inner().clone(),
    )
    .await
}

/// Add a named galvo laser with standard values and make it the active machine.
#[tauri::command]
pub async fn add_basic_bsl(
    name: String,
    other_machine: Option<bool>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::add_basic_bsl(name, other_machine, svc.inner().clone()).await
}

/// Runs off the main thread: it waits for the settings lock.
#[tauri::command]
pub async fn set_bsl_door_check(
    profile_id: MachineProfileId,
    enabled: bool,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_bsl_door_check(profile_id, enabled, svc.inner().clone())
        .await
}

#[tauri::command]
pub async fn set_galvo_io_config(
    profile_id: MachineProfileId,
    io: beambench_core::galvo::GalvoIoConfig,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_galvo_io_config(profile_id, io, svc.inner().clone()).await
}

#[tauri::command]
pub async fn detect_galvo_input_pin(
    timeout_ms: Option<u64>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<galvo_io::DetectedGalvoPin, String> {
    beambench_api::commands::machine::detect_galvo_input_pin(timeout_ms, svc.inner().clone()).await
}

#[tauri::command]
pub async fn set_galvo_foot_pedal_armed(
    armed: bool,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<bool, String> {
    beambench_api::commands::machine::set_pedal_native(armed, svc.inner().clone()).await
}

/// Runs off the main thread: it waits for the settings and session locks.
#[tauri::command]
pub async fn set_galvo_source_limits(
    profile_id: MachineProfileId,
    sources: Vec<profiles::GalvoSourceLimitsInput>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_galvo_source_limits(
        profile_id,
        sources,
        svc.inner().clone(),
    )
    .await
}

#[tauri::command]
pub async fn set_galvo_pointer(
    profile_id: MachineProfileId,
    offset: [f64; 2],
    scale_pct: Option<[f64; 2]>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_galvo_pointer(
        profile_id,
        offset,
        scale_pct,
        svc.inner().clone(),
    )
    .await
}

#[tauri::command]
pub async fn set_bsl_pointer(
    profile_id: MachineProfileId,
    offset: [f64; 2],
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_bsl_pointer(profile_id, offset, svc.inner().clone()).await
}

#[tauri::command]
pub async fn bsl_height_points(profile_id: MachineProfileId) -> Result<Vec<[f64; 3]>, String> {
    beambench_api::commands::machine::bsl_height_points(profile_id).await
}

#[tauri::command]
pub async fn set_galvo_timing(
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_galvo_timing(profile_id, timing, svc.inner().clone())
        .await
}

#[tauri::command]
pub async fn set_bsl_timing(
    profile_id: MachineProfileId,
    timing: beambench_core::galvo::GalvoTiming,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_bsl_timing(profile_id, timing, svc.inner().clone()).await
}

#[tauri::command]
pub async fn set_jcz_hardware_params(
    profile_id: MachineProfileId,
    params: profiles::JczHardwareParamsInput,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::set_jcz_hardware_params(
        profile_id,
        params,
        svc.inner().clone(),
    )
    .await
}

#[tauri::command]
pub async fn save_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot: beambench_core::GalvoLensSlot,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::save_galvo_lens_slot(profile_id, slot, svc.inner().clone())
        .await
}

#[tauri::command]
pub async fn select_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot_id: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::select_galvo_lens_slot(
        profile_id,
        slot_id,
        svc.inner().clone(),
    )
    .await
}

#[tauri::command]
pub async fn delete_galvo_lens_slot(
    profile_id: MachineProfileId,
    slot_id: String,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::machine::delete_galvo_lens_slot(
        profile_id,
        slot_id,
        svc.inner().clone(),
    )
    .await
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
    beambench_api::commands::machine::start_machine_discovery(
        tcp_targets,
        usb_targets,
        svc.inner().clone(),
    )
}

#[tauri::command]
pub fn get_machine_discovery_state(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<DiscoveryScanState, String> {
    beambench_api::commands::machine::get_machine_discovery_state(svc.inner().clone())
}

#[tauri::command]
pub fn cancel_machine_discovery(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<DiscoveryScanState, String> {
    beambench_api::commands::machine::cancel_machine_discovery(svc.inner().clone())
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
    services: State<'_, Arc<beambench_api::commands::Integrations>>,
    svc: State<'_, Arc<ServiceContext>>,
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    laser_on_override: Option<bool>,
    feed_rate: Option<f64>,
    use_visible_source: Option<bool>,
) -> Result<JobProgress, ServiceError> {
    beambench_api::commands::machine::frame_job(
        services.inner(),
        beambench_api::commands::Laser(true),
        svc.inner().clone(),
        frame_mode,
        selected_object_ids,
        laser_on_override,
        feed_rate,
        use_visible_source,
    )
    .await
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
    beambench_api::commands::machine::clear_console_log(svc.inner().clone())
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
    beambench_api::commands::machine::save_material_preset(svc.inner().clone(), preset)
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
pub fn apply_matching_material(
    svc: State<'_, Arc<ServiceContext>>,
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
    beambench_api::commands::machine::apply_material_preset_to_seed(
        svc.inner().clone(),
        preset_id,
        seed,
    )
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
    beambench_api::commands::machine::preview_clb_material_library(path).await
}

/// Commit exactly the converted presets shown in the preview, even if the
/// source file has since changed. Use the same atomic save as JSON import.
#[tauri::command]
pub fn import_reviewed_material_presets(
    svc: State<'_, Arc<ServiceContext>>,
    presets: Vec<MaterialPreset>,
) -> Result<Vec<MaterialPreset>, String> {
    beambench_api::commands::machine::import_reviewed_material_presets(svc.inner().clone(), presets)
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
    beambench_api::commands::machine::save_macro(svc.inner().clone(), macro_def)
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
    beambench_api::commands::machine::get_controller_info(svc.inner().clone())
}

#[tauri::command]
pub fn move_laser_to(
    svc: State<'_, Arc<ServiceContext>>,
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    beambench_api::commands::machine::move_laser_to(svc.inner().clone(), x, y, z, feed_rate)
}

#[tauri::command]
pub fn move_laser_to_project_point(
    svc: State<'_, Arc<ServiceContext>>,
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    beambench_api::commands::machine::move_laser_to_project_point(
        svc.inner().clone(),
        x,
        y,
        z,
        feed_rate,
    )
}

#[tauri::command]
pub fn return_to_homed_xy(
    svc: State<'_, Arc<ServiceContext>>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    beambench_api::commands::machine::return_to_homed_xy(svc.inner().clone(), feed_rate)
}

#[tauri::command]
pub fn move_laser_to_machine(
    svc: State<'_, Arc<ServiceContext>>,
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_rate: Option<f64>,
) -> Result<(), String> {
    beambench_api::commands::machine::move_laser_to_machine(svc.inner().clone(), x, y, z, feed_rate)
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
    beambench_api::commands::machine::laser_fire_stop(svc.inner().clone(), token)
}

#[tauri::command]
pub fn get_grbl_settings(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<HashMap<String, String>, String> {
    beambench_api::commands::machine::get_grbl_settings(svc.inner().clone())
}

#[tauri::command]
pub fn read_ruida_settings(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<beambench_service::ops::ruida_settings::RuidaSettingValue>, String> {
    beambench_api::commands::machine::read_ruida_settings(svc.inner().clone())
}

#[tauri::command]
pub fn write_ruida_settings(
    svc: State<'_, Arc<ServiceContext>>,
    writes: Vec<beambench_service::ops::ruida_settings::RuidaSettingWriteItem>,
) -> Result<beambench_service::ops::ruida_settings::RuidaSettingsWriteResult, String> {
    beambench_service::ops::ruida_settings::write_ruida_settings(svc.inner(), writes)
        .map_err(Into::into)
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
            toolbar_icon: None,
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
    beambench_api::commands::machine::set_grbl_native(svc.inner().clone(), key, value)
}

#[tauri::command]
pub fn get_saved_positions(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    beambench_api::commands::machine::get_saved_positions(svc.inner().clone())
}

#[tauri::command]
pub fn save_position(
    svc: State<'_, Arc<ServiceContext>>,
    name: String,
    x: f64,
    y: f64,
    z: Option<f64>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    beambench_api::commands::machine::save_position(svc.inner().clone(), name, x, y, z)
}

#[tauri::command]
pub fn delete_saved_position(
    svc: State<'_, Arc<ServiceContext>>,
    id: Option<String>,
    index: Option<usize>,
) -> Result<Vec<beambench_core::SavedPosition>, String> {
    beambench_api::commands::machine::delete_saved_position(svc.inner().clone(), id, index)
}

// Optimization is project-scoped. The former machine-scoped compatibility
// commands were removed; use `commands::project::set_optimization`.
