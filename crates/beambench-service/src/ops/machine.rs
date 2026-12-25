use std::collections::HashMap;
use std::net::ToSocketAddrs;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use beambench_common::StartFromMode;
use beambench_common::controller_choice::{
    ControllerChoiceOutcome, ControllerConnectionEndpoint, ControllerConnectionResult,
    ControllerDriverId, ControllerMismatchDecision, ControllerSelection,
    ExplicitControllerSelection, PositiveControllerIdentity, ResolvedControllerChoice,
};
use beambench_common::feedback::{DiagnosticConnectionEvent, DiagnosticTerminalJob};
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{
    ContinuousFrameProgress, ControllerEvidenceState, ControllerFamily, ControllerModel,
    ControllerProductTier, DeviceCapabilities, DeviceIdentity, JobProgress, JobState,
    MachineConnectionTarget, MachineRunState, MachineStatus, PortInfo, PreflightAdvisory,
    PreflightCheck, PreflightDetail, PreflightOutcome, PreflightReport, SessionState,
    TransportKind,
};
use beambench_core::object::ObjectData;
use beambench_core::{
    GrblJogMode, MachineProfile, MachineProfileId, MarlinLaserCommandMode, Project, RuidaTableAxis,
    SerialDtrMode, Workspace,
};
use beambench_grbl::{
    FluidNcNetworkAdapter, FluidNcSerialAdapter, GrblError, GrblFamilyAdapter,
    GrblFamilyIdentityProbeConfig, GrblFamilyIdentityProbeOutcome, GrblFamilyIdentityProbeResult,
    GrblHalNetworkAdapter, GrblHalSerialAdapter, GrblResponse, GrblSession, GrblSettings,
    commands as grbl_commands,
};
use beambench_lihuiyu::{
    LihuiyuCompilationConfig, LihuiyuCompiledJob, LihuiyuCoordinateTransform, LihuiyuUsbDeviceInfo,
    LihuiyuUsbError, LihuiyuUsbIo, LihuiyuUsbSelector, M2_MILLIMETRES_PER_STEP, NativeLihuiyuUsbIo,
    USB_PRODUCT_ID, USB_VENDOR_ID, compile_lihuiyu_job, enumerate_lihuiyu_usb_devices,
};
use beambench_marlin::{
    MarlinGcodeConfig, MarlinLaserMode, MarlinPowerScale, MarlinSerialSession,
    MarlinSerialSessionConfig, SnapmakerGcodeConfig, SnapmakerLaserMode, generate_marlin_gcode,
    generate_snapmaker_gcode,
};
use beambench_planner::PlannerError;
use beambench_planner::{
    ExecutionPlan, PlanSegment, anchor_segments_to_target_for_origin,
    apply_workspace_origin_transform, build_frame_plan, build_hull_frame_plan,
    calculate_job_origin_bounds, calculate_plan_bounds, calculate_work_bounds,
    job_anchor_point_for_origin, object_contributes_to_job, transform_bounds_for_origin,
    translate_segments,
};
use beambench_ruida::{
    DEFAULT_MAGIC, RUIDA_USB_BAUD_RATE, RUIDA_USB_WINDOWS_DRIVER_GUIDANCE, RuidaCompilationConfig,
    RuidaCompiledJob, RuidaCoordinateTransform, RuidaJogAxis, RuidaPowerOverride,
    RuidaReferencePoint, RuidaUdpIo, RuidaUsbPort, RuidaUsbTransport, SerialRuidaUsbPort,
    compile_ruida_job, is_valid_ruida_magic_key,
};
use beambench_serial::{
    RealSerialTransport, SerialError, SerialTransport, TcpLineTransport, list_available_ports,
    reset_serial_traffic,
};
use beambench_smoothieware::{
    SmoothiewareGcodeConfig, SmoothiewarePowerMode, SmoothiewarePowerScale,
    SmoothiewareSerialSession, SmoothiewareSerialSessionConfig, generate_smoothieware_gcode,
};
use beambench_streamer::{
    JobController, check_raster_motion_bounds, check_tool_layers, run_preflight,
};
use beambench_xtool::{M1CompileConfig, M1CompiledJob, compile_m1_job};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::aliencell_runtime::{
    ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG, AliencellCompiledFrame, AliencellCompiledJob,
    AliencellRuntimeJob, AliencellRuntimeSession, compile_aliencell_frame, compile_aliencell_job,
};
use crate::context::{LaserFireState, ServiceContext};
use crate::error::{ServiceError, ServiceResult};
use crate::events;
use crate::jcz_runtime::{
    FIRST_USE_ACKNOWLEDGEMENT_REQUIRED, JczBuiltJob, JczIdentifiedBoard, JczJobInputs,
    JczRuntimeSession, build_jcz_frame_job, build_jcz_mark_job, build_jcz_rotary_mark_job,
};
use crate::job_lifecycle::RunRecord;
use crate::lihuiyu_runtime::LihuiyuRuntimeSession;
use crate::ops::job_recovery::live as job_recovery;
use crate::ops::{controller_choice, discovery, planning};
use crate::persist::persist_settings_to_disk;
use crate::ruida_runtime::RuidaRuntimeSession;
use crate::runtime::{
    ActiveJobHandle, GrblRuntimeSession, MachineSessionHandle, MarlinRuntimeJob,
    MarlinRuntimeSession, PendingControllerConnection, PendingControllerSession,
    SmoothiewareRuntimeJob, SmoothiewareRuntimeSession,
};
use crate::xtool_d1_runtime::{XToolD1RuntimeJob, XToolD1RuntimeSession};
use crate::xtool_runtime::{XToolM1RuntimeJob, XToolM1RuntimeSession};
use crate::xtool_v2_runtime::{
    XTOOL_V2_PAIRING_TIMEOUT, XToolV2CompiledFrame, XToolV2RuntimeJob, XToolV2RuntimeSession,
    compile_v2_frame_for_profile, compile_v2_job_for_profile, resolve_v2_material_thickness_mm,
    to_stored_credentials, to_transport_credentials, v2_model_key,
};
use beambench_core::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind};
use beambench_galvo::jcz::{
    JczCorrectionTable, JczUsbDeviceInfo, JczUsbError, JczUsbIo, JczUsbSelector, NativeJczUsbIo,
    enumerate_jcz_usb_devices,
};
use beambench_xtool::{D1CompileConfig, D1CompiledJob, compile_d1_job};

const MAX_BANNER_POLLS: usize = 50;
const DEFAULT_MOVE_FEED_RATE_MM_MIN: f64 = 3000.0;
const FIRE_KEEPALIVE_GRACE: Duration = Duration::from_millis(900);
const FIRE_KEEPALIVE_INTERVAL_MS: u64 = 250;
const FIRE_MAX_HOLD: Duration = Duration::from_secs(10);
const FIRE_DEADMAN_POLL: Duration = Duration::from_millis(100);
const TERMINAL_JOB_CONSOLE_LIMIT: usize = 120;
const CONTROLLER_CONNECTION_CHALLENGE_TTL: Duration = Duration::from_secs(120);
const CONTROLLER_COMPATIBILITY_STATUS_TIMEOUT: Duration = Duration::from_secs(1);
const NETWORK_STATUS_TIMEOUT: Duration = Duration::from_secs(3);
const NETWORK_STATUS_RETRY_INTERVAL: Duration = Duration::from_millis(250);
const GRBL_NETWORK_LOG: &str = "beambench::grbl_network";
const NETWORK_REPLY_LINES_KEPT: usize = 12;
const NETWORK_REPLY_CHARS_KEPT: usize = 160;
const CONTROLLER_SETTINGS_QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const CONTROLLER_QUERY_POLL_INTERVAL: Duration = Duration::from_millis(20);
const IDLE_STATUS_RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
const HOMING_STATUS_RESPONSE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const IDLE_HEALTH_RECHECK_ATTEMPTS: usize = 3;
const IDLE_HEALTH_RECHECK_INTERVAL: Duration = Duration::from_millis(100);
const EMERGENCY_STOP_CONFIRM_POLLS: usize = 12;
const EMERGENCY_STOP_RECONNECT_DELAYS: [Duration; 4] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1_000),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SerialControllerProtocol {
    Grbl,
    Marlin,
    Smoothieware,
}

fn protocol_for_selection(selection: &ControllerSelection) -> Option<SerialControllerProtocol> {
    match selection {
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Marlin | ControllerDriverId::Snapmaker,
        } => Some(SerialControllerProtocol::Marlin),
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Smoothieware,
        } => Some(SerialControllerProtocol::Smoothieware),
        ControllerSelection::KnownDriver {
            driver:
                ControllerDriverId::Ruida
                | ControllerDriverId::Lihuiyu
                | ControllerDriverId::JczGalvo
                | ControllerDriverId::XToolD1
                | ControllerDriverId::XToolM1
                | ControllerDriverId::XToolV2
                | ControllerDriverId::AliencellWifi,
        } => None,
        ControllerSelection::KnownDriver { .. } | ControllerSelection::GenericGrblCompatible => {
            Some(SerialControllerProtocol::Grbl)
        }
        ControllerSelection::AutoDetect | ControllerSelection::Unknown => None,
    }
}

fn protocol_for_pending(session: &PendingControllerSession) -> SerialControllerProtocol {
    match session {
        PendingControllerSession::Grbl { .. } => SerialControllerProtocol::Grbl,
        PendingControllerSession::Marlin { .. } => SerialControllerProtocol::Marlin,
        PendingControllerSession::Smoothieware { .. } => SerialControllerProtocol::Smoothieware,
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MachineRuntimeState {
    pub controller_family: Option<ControllerFamily>,
    pub controller_model: Option<ControllerModel>,
    pub controller_driver: Option<ControllerDriverId>,
    pub controller_selection: Option<ExplicitControllerSelection>,
    pub detected_controller_identity: Option<PositiveControllerIdentity>,
    pub experimental_mode: bool,
    pub product_tier: Option<ControllerProductTier>,
    pub evidence_state: Option<ControllerEvidenceState>,
    pub transport_kind: Option<TransportKind>,
    pub capabilities: Option<DeviceCapabilities>,
    pub session_state: SessionState,
    pub machine_status: Option<MachineStatus>,
    pub machine_coordinates_valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller_info: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller_settings: Option<HashMap<String, String>>,
    pub job_active: bool,
    pub job_progress: Option<JobProgress>,
    /// Non-None when the last `tick_job` call failed.  Callers can use this
    /// to distinguish "no job running" (`job_progress: None, job_tick_error: None`)
    /// from "job polling broken" (`job_progress: None, job_tick_error: Some(...)`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_tick_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProfileAutoSync {
    pub profile_id: MachineProfileId,
    pub profile_name: String,
    pub created_profile: bool,
    pub source: &'static str,
    pub bed_width_mm: Option<f64>,
    pub bed_height_mm: Option<f64>,
    pub max_speed_mm_min: Option<f64>,
    pub acceleration_mm_s2: Option<f64>,
    pub s_value_max: Option<u32>,
    pub homing_enabled: Option<bool>,
    pub project_workspace_synced: bool,
}

#[derive(Debug, Clone)]
pub struct ConnectMachineInput {
    pub target: MachineConnectionTarget,
}

#[derive(Debug, Clone)]
pub struct BeginControllerConnectionInput {
    pub port_name: String,
    pub baud_rate: u32,
    pub selection: ControllerSelection,
}

/// The controller types a manual connection can open. Only the GRBL serial
/// protocol is offered: it is the one the safety handling below relies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualSerialController {
    Grbl,
}

#[derive(Debug, Clone)]
pub struct ManualSerialConnectionInput {
    pub port_name: String,
    pub baud_rate: u32,
    pub controller: ManualSerialController,
    /// The maximum power value (S) of the active machine profile, as the user
    /// confirmed it. It must still match the profile when the connection opens.
    pub confirmed_s_value_max: u32,
}

#[derive(Debug, Clone)]
pub struct BeginNetworkControllerConnectionInput {
    pub host: String,
    pub port: u16,
    pub selection: ControllerSelection,
}

#[derive(Debug, Clone)]
pub struct BeginUsbControllerConnectionInput {
    pub bus_id: String,
    pub device_address: u8,
    pub port_numbers: Vec<u8>,
    pub selection: ControllerSelection,
    /// Required for a galvo board, unused otherwise.
    pub galvo: Option<GalvoConnectionOptions>,
}

/// What the user chose for a galvo connection. Nothing here has a silent
/// default that could pick a laser source for them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct GalvoConnectionOptions {
    /// The laser source on the machine: fiber or CO2.
    #[serde(default)]
    pub source_kind: Option<GalvoSourceKind>,
    #[serde(default)]
    pub swap_xy: bool,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    /// Path of the user's own lens correction file, if they chose one.
    #[serde(default)]
    pub correction_file: Option<String>,
    /// The user accepted the first-use warning in this connection attempt.
    #[serde(default)]
    pub first_use_acknowledged: bool,
}

#[derive(Debug, Clone)]
pub struct ContinueControllerConnectionInput {
    pub attempt_id: String,
    pub selection: ControllerSelection,
    pub decision: Option<ControllerMismatchDecision>,
}

#[derive(Debug, Clone)]
pub struct JogMachineInput {
    pub x_mm: f64,
    pub y_mm: f64,
    pub z_mm: Option<f64>,
    pub feed_rate: f64,
    pub continuous: bool,
}

#[derive(Debug, Clone)]
pub struct MoveLaserInput {
    pub x: f64,
    pub y: f64,
    pub z: Option<f64>,
    pub feed_rate: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LaserFireStartResult {
    pub token: String,
    pub power_percent: f64,
    pub s_value: u32,
    pub keepalive_interval_ms: u64,
    pub max_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TestAirAssistResult {
    pub tested: bool,
    pub duration_ms: u64,
    pub air_assist_on_gcode: String,
    pub air_assist_off_gcode: String,
    pub advisory_text: Option<String>,
}

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

fn invalid_capability(action: &str, family: ControllerFamily) -> ServiceError {
    ServiceError::invalid_state(format!(
        "{action} is not supported by the connected {family:?} controller"
    ))
}

pub(crate) fn marlin_gcode_config(gcode: beambench_grbl::GcodeConfig) -> MarlinGcodeConfig {
    marlin_gcode_config_with_mode(gcode, MarlinLaserCommandMode::Standard)
}

pub(crate) fn marlin_gcode_config_with_mode(
    gcode: beambench_grbl::GcodeConfig,
    command_mode: MarlinLaserCommandMode,
) -> MarlinGcodeConfig {
    let maximum = gcode.s_value_max;
    match command_mode {
        MarlinLaserCommandMode::Standard => MarlinGcodeConfig {
            gcode,
            laser_mode: MarlinLaserMode::Standard,
            power_scale: MarlinPowerScale::Custom { maximum },
        },
        MarlinLaserCommandMode::FanPwm => MarlinGcodeConfig {
            gcode,
            laser_mode: MarlinLaserMode::FanPwm,
            power_scale: MarlinPowerScale::Pwm255,
        },
    }
}

fn snapmaker_gcode_config(gcode: beambench_grbl::GcodeConfig) -> SnapmakerGcodeConfig {
    let laser_mode = if gcode.use_constant_power {
        SnapmakerLaserMode::Constant
    } else {
        SnapmakerLaserMode::Dynamic
    };
    SnapmakerGcodeConfig { gcode, laser_mode }
}

pub(super) fn bind_live_gcode(
    config: &mut beambench_grbl::GcodeConfig,
    profile: &MachineProfile,
    session: &MachineSessionHandle,
) -> ServiceResult<()> {
    use beambench_core::CustomGcodeBaseFlavor;
    let flavor = match session {
        MachineSessionHandle::Grbl(_) => CustomGcodeBaseFlavor::Grbl,
        MachineSessionHandle::Marlin(_) => CustomGcodeBaseFlavor::Marlin,
        MachineSessionHandle::Smoothieware(_) => CustomGcodeBaseFlavor::Smoothieware,
        _ => return Ok(()),
    };
    config.dwell_milliseconds = flavor == CustomGcodeBaseFlavor::Marlin;
    if config
        .custom_dialect
        .as_ref()
        .is_some_and(|d| d.enabled && d.base_flavor != flavor)
    {
        return Err(ServiceError::invalid_state(
            "Custom G-code dialect does not match the connected controller family.",
        ));
    }
    require_rotary_axis_support(profile, session.controller_model())
}

pub(super) fn require_rotary_axis_support(
    profile: &MachineProfile,
    model: ControllerModel,
) -> ServiceResult<()> {
    if profile.rotary_enabled
        && profile.rotary_axis == beambench_core::RotaryAxis::A
        && !controller_supports_rotary_axis_a(model)
    {
        return Err(ServiceError::invalid_state(
            "4th-axis A rotary requires grblHAL, FluidNC, Marlin, or Smoothieware",
        ));
    }
    Ok(())
}

pub(crate) fn enforce_custom_gcode_dialect_live_policy(
    profile: &MachineProfile,
) -> ServiceResult<()> {
    let Some(dialect) = profile.custom_gcode_dialect.as_ref().filter(|d| d.enabled) else {
        return Ok(());
    };
    dialect.validate().map_err(|errors| {
        ServiceError::invalid_input(format!(
            "Custom G-Code Dialect configuration is invalid: {}",
            errors.join("; ")
        ))
    })?;
    if !dialect.allow_live_streaming {
        return Err(ServiceError::invalid_state(
            "Custom G-Code Dialect is in Export-Only mode. Export G-code to a file, or enable \"Allow live streaming (opt-in)\" in Device Settings to stream directly to the controller.",
        ));
    }
    Ok(())
}

pub(crate) fn acknowledged_gcode_commands_for_profile(
    driver: ControllerDriverId,
    plan: &beambench_planner::ExecutionPlan,
    gcode: beambench_grbl::GcodeConfig,
    profile: &MachineProfile,
) -> Result<Vec<String>, String> {
    if gcode.custom_dialect.as_ref().is_some_and(|d| d.enabled) {
        return beambench_grbl::generate_gcode(plan, &gcode)
            .map_err(|error| format!("Custom dialect G-code generation failed: {error}"));
    }
    match driver {
        ControllerDriverId::Marlin => generate_marlin_gcode(
            plan,
            &marlin_gcode_config_with_mode(gcode, profile.marlin_laser_command_mode),
        )
        .map_err(|error| format!("Marlin G-code generation failed: {error}")),
        ControllerDriverId::Snapmaker => {
            generate_snapmaker_gcode(plan, &snapmaker_gcode_config(gcode))
                .map_err(|error| format!("Snapmaker G-code generation failed: {error}"))
        }
        _ => Err(format!(
            "{driver:?} is not an acknowledged Marlin-derived G-code driver"
        )),
    }
}

#[allow(dead_code)]
pub(crate) fn acknowledged_gcode_commands(
    driver: ControllerDriverId,
    plan: &beambench_planner::ExecutionPlan,
    gcode: beambench_grbl::GcodeConfig,
) -> Result<Vec<String>, String> {
    match driver {
        ControllerDriverId::Marlin => generate_marlin_gcode(plan, &marlin_gcode_config(gcode))
            .map_err(|error| format!("Marlin G-code generation failed: {error}")),
        ControllerDriverId::Snapmaker => {
            generate_snapmaker_gcode(plan, &snapmaker_gcode_config(gcode))
                .map_err(|error| format!("Snapmaker G-code generation failed: {error}"))
        }
        _ => Err(format!(
            "{driver:?} is not an acknowledged Marlin-derived G-code driver"
        )),
    }
}

pub(crate) fn smoothieware_gcode_commands(
    session: &SmoothiewareRuntimeSession,
    plan: &beambench_planner::ExecutionPlan,
    gcode: beambench_grbl::GcodeConfig,
) -> Result<Vec<String>, String> {
    smoothieware_gcode_commands_for_scale(session.laser_maximum_s_value(), plan, gcode)
}

/// Like `smoothieware_gcode_commands`, from a power scale read earlier, so
/// the commands can be built without holding the session lock.
pub(crate) fn smoothieware_gcode_commands_for_scale(
    laser_maximum_s_value: Option<f64>,
    plan: &beambench_planner::ExecutionPlan,
    gcode: beambench_grbl::GcodeConfig,
) -> Result<Vec<String>, String> {
    if beambench_grbl::gcode::has_stationary_pulses(plan) {
        return Err("Smoothieware cannot produce stationary pulses.".into());
    }
    if gcode.custom_dialect.as_ref().is_some_and(|d| d.enabled) {
        return beambench_grbl::generate_gcode(plan, &gcode)
            .map_err(|error| format!("Custom dialect G-code generation failed: {error}"));
    }
    let maximum_s_value = laser_maximum_s_value
        .ok_or_else(|| "Smoothieware laser power scale is unavailable".to_string())?;
    let power_mode = if gcode.use_constant_power {
        SmoothiewarePowerMode::Constant
    } else {
        SmoothiewarePowerMode::SpeedProportional
    };
    generate_smoothieware_gcode(
        plan,
        &SmoothiewareGcodeConfig {
            gcode,
            power_mode,
            power_scale: SmoothiewarePowerScale { maximum_s_value },
        },
    )
    .map_err(|error| format!("Smoothieware G-code generation failed: {error}"))
}

/// Result returned after exporting a compiled Ruida `.rd` job file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaRdExportResult {
    pub path: String,
    pub bytes: usize,
    pub layers: usize,
}

fn configured_ruida_magic_key(ctx: &ServiceContext) -> ServiceResult<u8> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let active_magic = settings
        .active_profile_id
        .and_then(|id| settings.machine_profiles.iter().find(|p| p.id == id))
        .and_then(|profile| profile.ruida_magic_key);
    let magic = active_magic.unwrap_or(DEFAULT_MAGIC);
    if !is_valid_ruida_magic_key(magic) {
        return Err(ServiceError::invalid_input(format!(
            "Configured Ruida protocol key 0x{magic:02X} is not in the documented allowlist"
        )));
    }
    Ok(magic)
}

fn validate_ruida_rotary_calibration(profile: &MachineProfile) -> Result<(), &'static str> {
    if ![profile.bed_width_mm, profile.bed_height_mm]
        .iter()
        .all(|v| v.is_finite() && *v > 0.)
    {
        return Err("Check Ruida machine bed dimensions");
    }
    if !(1..=1_000_000).contains(&profile.ruida_rotary_steps_per_rotation) {
        return Err("Check Ruida rotary steps per rotation (1–1,000,000)");
    }
    let driven_diameter = match profile.rotary_type {
        beambench_core::RotaryType::Roller => profile.rotary_roller_diameter_mm,
        beambench_core::RotaryType::Chuck => profile.rotary_object_diameter_mm,
    };
    let circumference = profile.rotary_object_circumference_mm();
    if !driven_diameter.is_finite()
        || (driven_diameter * 1_000.).round() < 1.
        || driven_diameter > 1_000.
        || !circumference.is_finite()
        || circumference <= 0.
    {
        return Err("Check Ruida rotary roller and object diameter settings");
    }
    Ok(())
}

pub(crate) fn compile_ruida_execution_plan(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> Result<RuidaCompiledJob, String> {
    if !plan.failed_entries.is_empty() {
        return Err(
            "Cannot compile Ruida output because one or more operations failed planning.".into(),
        );
    }
    super::output::require_planar_output(plan, &project.layers, "Ruida")?;
    let magic = profile.effective_ruida_magic_key();
    if !is_valid_ruida_magic_key(magic) {
        return Err(format!(
            "Ruida protocol key 0x{magic:02X} is not in the documented allowlist"
        ));
    }
    let effective_start = super::output::machine_start_from(project.start_from, profile);
    let reference_point = match effective_start {
        StartFromMode::AbsoluteCoords => RuidaReferencePoint::MachineZero,
        StartFromMode::UserOrigin => RuidaReferencePoint::UserOrigin,
        StartFromMode::CurrentPosition => RuidaReferencePoint::CurrentPosition,
    };
    let mut air_assist_cut_entry_ids = Vec::new();
    let mut min_power_overrides = Vec::new();
    for entry in project.layers.iter().flat_map(|layer| layer.entries.iter()) {
        let cut_entry_id = entry.id.to_string();
        if entry.air_assist {
            air_assist_cut_entry_ids.push(cut_entry_id.clone());
        }
        // Zero is the project default. Leave the segment's own minimum intact.
        if entry.power_min_percent.is_finite() && entry.power_min_percent > 0.0 {
            min_power_overrides.push(RuidaPowerOverride {
                cut_entry_id,
                min_power_percent: entry.power_min_percent,
            });
        }
    }
    // Ruida keeps Y in surface millimetres for both rotary ports. Only the
    // wrapped dimension changes, and X must still fit the physical gantry.
    let bed_height_mm = if profile.uses_ruida_rotary() {
        validate_ruida_rotary_calibration(profile)?;
        profile.workspace_dimensions_mm().1
    } else {
        profile.bed_height_mm
    };
    let config = RuidaCompilationConfig {
        magic,
        reference_point,
        coordinate_transform: RuidaCoordinateTransform {
            bed_width_mm: profile.bed_width_mm,
            bed_height_mm,
            ..RuidaCoordinateTransform::default()
        },
        air_assist_cut_entry_ids,
        min_power_overrides,
    };
    compile_ruida_job(plan, &config)
        .map_err(|error| format!("Ruida job compilation failed: {error}"))
}

/// Plan the open project and atomically write a compiled Ruida `.rd` file using
/// [`RuidaCompiledJob::write_rd`].
pub fn export_ruida_rd(
    ctx: &ServiceContext,
    path: &std::path::Path,
    options: &planning::SessionJobOptions,
) -> ServiceResult<RuidaRdExportResult> {
    let (plan, project, profile) = planning::prepare_job_snapshot(ctx, options)?;
    let compiled = compile_ruida_execution_plan(&plan, &project, &profile)
        .map_err(ServiceError::invalid_state)?;
    let mut rd_bytes = Vec::with_capacity(compiled.rd_file_bytes.len());
    compiled
        .write_rd(&mut rd_bytes)
        .map_err(|error| ServiceError::persistence(format!("Failed to write .rd job: {error}")))?;
    super::offline_exporters::write_offline_machine_file(path, &rd_bytes)?;
    let path_str = path.to_string_lossy().to_string();
    let result = RuidaRdExportResult {
        path: path_str.clone(),
        bytes: rd_bytes.len(),
        layers: compiled.layers.len(),
    };
    ctx.emit_event(
        "export.ruida_rd.exported",
        json!({
            "project_id": plan.project_id,
            "revision_hash": plan.revision_hash,
            "path": path_str,
            "bytes": result.bytes,
            "layers": result.layers,
        }),
    );
    Ok(result)
}

pub(crate) fn controller_supports_rotary_axis_a(model: ControllerModel) -> bool {
    matches!(
        model,
        ControllerModel::GrblHal
            | ControllerModel::FluidNc
            | ControllerModel::Marlin
            | ControllerModel::Smoothieware
    )
}

pub(crate) fn compile_lihuiyu_execution_plan(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> Result<LihuiyuCompiledJob, String> {
    super::output::require_planar_output(plan, &project.layers, "Lihuiyu")?;
    if project.start_from == StartFromMode::CurrentPosition {
        return Err(
            "Lihuiyu M2/M3 Nano does not report an absolute current position; choose Absolute Coordinates or User Origin before running the job"
                .to_string(),
        );
    }
    let config = LihuiyuCompilationConfig {
        coordinate_transform: LihuiyuCoordinateTransform {
            bed_width_mm: profile.bed_width_mm,
            bed_height_mm: profile.bed_height_mm,
            ..LihuiyuCoordinateTransform::default()
        },
        ..LihuiyuCompilationConfig::default()
    };
    compile_lihuiyu_job(plan, &config)
        .map_err(|error| format!("Lihuiyu job compilation failed: {error}"))
}

fn segment_layer_id(segment: &PlanSegment) -> Option<&str> {
    match segment {
        PlanSegment::Vector { layer_id, .. }
        | PlanSegment::Dot { layer_id, .. }
        | PlanSegment::Raster { layer_id, .. }
        | PlanSegment::GalvoPath { layer_id, .. }
        | PlanSegment::OffsetFill { layer_id, .. } => Some(layer_id.as_str()),
        PlanSegment::Travel { .. } | PlanSegment::Frame { .. } => None,
    }
}

pub(crate) fn compile_lihuiyu_execution_plan_stages(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
    pause_between_layers: bool,
) -> Result<Vec<LihuiyuCompiledJob>, String> {
    super::output::require_planar_output(plan, &project.layers, "Lihuiyu")?;
    if !pause_between_layers {
        return Ok(vec![compile_lihuiyu_execution_plan(
            plan, project, profile,
        )?]);
    }
    if project.start_from == StartFromMode::CurrentPosition {
        return Err(
            "Lihuiyu M2/M3 Nano does not report an absolute current position; choose Absolute Coordinates or User Origin before running the job"
                .to_string(),
        );
    }
    let mut groups: Vec<(Option<String>, Vec<PlanSegment>)> = Vec::new();
    for segment in &plan.segments {
        if matches!(segment, PlanSegment::Travel { .. }) {
            continue;
        }
        let layer_key = segment_layer_id(segment).map(ToString::to_string);
        if let Some((last_key, segs)) = groups.last_mut()
            && *last_key == layer_key
        {
            segs.push(segment.clone());
        } else {
            groups.push((layer_key, vec![segment.clone()]));
        }
    }
    if groups.len() <= 1 {
        return Ok(vec![compile_lihuiyu_execution_plan(
            plan, project, profile,
        )?]);
    }
    let mut stages = Vec::with_capacity(groups.len());
    let mut current_pos_mm = Point2D::zero();
    for (_, segments) in groups {
        let mut stage_plan = plan.clone();
        stage_plan.segments = segments;
        let config = LihuiyuCompilationConfig {
            coordinate_transform: LihuiyuCoordinateTransform {
                bed_width_mm: profile.bed_width_mm,
                bed_height_mm: profile.bed_height_mm,
                ..LihuiyuCoordinateTransform::default()
            },
            initial_position_mm: current_pos_mm,
            ..LihuiyuCompilationConfig::default()
        };
        let compiled = compile_lihuiyu_job(&stage_plan, &config)
            .map_err(|error| format!("Lihuiyu job compilation failed: {error}"))?;
        current_pos_mm = Point2D::new(
            f64::from(compiled.final_position_steps[0]) * M2_MILLIMETRES_PER_STEP,
            f64::from(compiled.final_position_steps[1]) * M2_MILLIMETRES_PER_STEP,
        );
        stages.push(compiled);
    }
    Ok(stages)
}

/// Controller-agnostic preflight rows shared by every non-GRBL session:
/// session ready, machine idle, plan not empty, burn bounds within the bed,
/// and raster motion (including overscan travel) within the bed. Returns the
/// rows plus whether they all passed.
fn generic_preflight_checks(
    session_state: SessionState,
    run_state: MachineRunState,
    plan: &ExecutionPlan,
    profile: &MachineProfile,
) -> (Vec<PreflightCheck>, bool) {
    let (workspace_width_mm, workspace_height_mm) = profile.workspace_dimensions_mm();
    let session_ready = session_state == SessionState::Ready;
    let machine_idle = run_state == MachineRunState::Idle;
    let plan_not_empty = !plan.segments.is_empty();
    let bounds_fit = profile.workspace_contains(&plan.bounds);
    let mut checks = vec![
        PreflightCheck {
            category: "connection".to_string(),
            description: "Session is in Ready state".to_string(),
            passed: session_ready,
            message: if session_ready {
                "Connected and ready".to_string()
            } else {
                format!("Session state: {session_state:?}")
            },
            detail: Some(PreflightDetail::session_state(session_state)),
        },
        PreflightCheck {
            category: "machine".to_string(),
            description: "Machine is idle".to_string(),
            passed: machine_idle,
            message: format!("Machine state: {run_state:?}"),
            detail: Some(PreflightDetail::machine_state(run_state)),
        },
        PreflightCheck {
            category: "plan".to_string(),
            description: "Plan has segments".to_string(),
            passed: plan_not_empty,
            message: format!("{} segments", plan.segments.len()),
            detail: Some(PreflightDetail::SegmentCount {
                count: plan.segments.len(),
            }),
        },
        PreflightCheck {
            category: "bounds".to_string(),
            description: "Plan fits within machine bed".to_string(),
            passed: bounds_fit,
            message: format!(
                "Plan bounds ({:.1},{:.1} to {:.1},{:.1}); bed {:.0}x{:.0}mm",
                plan.bounds.min.x,
                plan.bounds.min.y,
                plan.bounds.max.x,
                plan.bounds.max.y,
                workspace_width_mm,
                workspace_height_mm
            ),
            detail: Some(PreflightDetail::PlanBounds {
                min_x: plan.bounds.min.x,
                min_y: plan.bounds.min.y,
                max_x: plan.bounds.max.x,
                max_y: plan.bounds.max.y,
                bed_width: workspace_width_mm,
                bed_height: workspace_height_mm,
            }),
        },
    ];
    let raster_motion = check_raster_motion_bounds(plan, profile);
    let raster_motion_ok = raster_motion.as_ref().is_none_or(|check| check.passed);
    if let Some(check) = raster_motion {
        checks.push(check);
    }
    (
        checks,
        session_ready && machine_idle && plan_not_empty && bounds_fit && raster_motion_ok,
    )
}

fn run_ruida_preflight(
    session: &RuidaRuntimeSession,
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> PreflightReport {
    let (mut checks, basics_ok) = generic_preflight_checks(
        session.session_state(),
        session.machine_status().run_state,
        plan,
        profile,
    );
    let compilation = compile_ruida_execution_plan(plan, project, profile);
    let compilation_ok = compilation.is_ok();
    checks.push(PreflightCheck {
        category: "controller".to_string(),
        description: "Plan compiles for the connected Ruida target".to_string(),
        passed: compilation_ok,
        message: compilation
            .map(|job| {
                format!(
                    "Compiled {} controller layers into {} bytes",
                    job.layers.len(),
                    job.clear_bytes.len()
                )
            })
            .unwrap_or_else(|error| error),
        detail: None,
    });
    PreflightReport {
        outcome: if basics_ok && compilation_ok {
            PreflightOutcome::Pass
        } else {
            PreflightOutcome::Fail
        },
        checks,
        advisories: Vec::new(),
    }
}

/// The project's cylinder correction for a job or frame on the JCZ driver,
/// read from the laser's current profile and not from what the connection
/// copied when it opened.
fn jcz_cylinder_warp(
    project: &Project,
    profile: &MachineProfile,
) -> ServiceResult<Option<beambench_planner::CylinderWarp>> {
    let Some(galvo) = profile.galvo.as_ref() else {
        return Ok(None);
    };
    super::planning::cylinder_warp(project, galvo, super::planning::CylinderCentre::Field)
}

/// A galvo head has no machine position to place a job against, so the job
/// must sit where it is drawn in the field.
pub(super) fn require_absolute_coordinates_for_galvo(project: &Project) -> ServiceResult<()> {
    if project.start_from != StartFromMode::AbsoluteCoords {
        return Err(ServiceError::invalid_state(
            "A galvo machine marks the job where it is drawn in the field. Choose Absolute Coordinates before framing or starting.",
        ));
    }
    Ok(())
}

fn run_lihuiyu_preflight(
    session: &LihuiyuRuntimeSession,
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> PreflightReport {
    let (mut checks, basics_ok) = generic_preflight_checks(
        session.session_state(),
        session.machine_status().run_state,
        plan,
        profile,
    );
    let compilation = compile_lihuiyu_execution_plan(plan, project, profile);
    let compilation_ok = compilation.is_ok();
    checks.push(PreflightCheck {
        category: "controller".to_string(),
        description: "Plan compiles for Lihuiyu M2-compatible mode".to_string(),
        passed: compilation_ok,
        message: compilation
            .map(|job| {
                format!(
                    "Compiled {} controller packets with binary panel-set power",
                    job.packets.len()
                )
            })
            .unwrap_or_else(|error| error),
        detail: None,
    });
    PreflightReport {
        outcome: if basics_ok && compilation_ok {
            PreflightOutcome::Pass
        } else {
            PreflightOutcome::Fail
        },
        checks,
        advisories: Vec::new(),
    }
}

fn run_jcz_preflight(
    session: &mut JczRuntimeSession,
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> PreflightReport {
    let (mut checks, _) = generic_preflight_checks(
        session.session_state(),
        session.machine_status().run_state,
        plan,
        profile,
    );
    // Mirrors have no run-up, so overscan travel is dropped and never leaves
    // the field. The gantry check for it does not apply.
    checks.retain(|check| check.category != "raster_motion");
    if let Err(error) = super::galvo_io::check_jcz_start_interlocks(session, profile) {
        checks.push(PreflightCheck {
            category: "safety".to_string(),
            description: "Galvo safety inputs are clear".to_string(),
            passed: false,
            message: error,
            detail: None,
        });
    }
    let absolute = require_absolute_coordinates_for_galvo(project);
    let inputs = session.job_inputs();
    let compilation = absolute
        .and_then(|()| jcz_cylinder_warp(project, profile))
        .map_err(|error| error.message)
        .and_then(|cylinder| build_jcz_mark_job(&inputs, plan, &project.layers, cylinder.as_ref()));
    let compilation_ok = compilation.is_ok();
    checks.push(PreflightCheck {
        category: "controller".to_string(),
        description: "Plan compiles for the JCZ galvo board".to_string(),
        passed: compilation_ok,
        message: compilation
            .map(|built| format!("Compiled {} list packets", built.job.packet_count()))
            .unwrap_or_else(|error| error),
        detail: None,
    });
    PreflightReport {
        outcome: if checks.iter().all(|check| check.passed) {
            PreflightOutcome::Pass
        } else {
            PreflightOutcome::Fail
        },
        checks,
        advisories: Vec::new(),
    }
}

fn require_ready_for_motion(session: &MachineSessionHandle, action: &str) -> ServiceResult<()> {
    if session.session_state() != SessionState::Ready {
        return Err(ServiceError::invalid_state(format!(
            "[machine_session_not_ready] {action} requires a ready machine session. Current session state is {:?}; unlock or reconnect before moving.",
            session.session_state()
        )));
    }
    Ok(())
}

pub(super) fn require_idle_ready_for_motion(
    session: &MachineSessionHandle,
    action: &str,
) -> ServiceResult<()> {
    require_ready_for_motion(session, action)?;
    let run_state = session.machine_status().run_state;
    if run_state != MachineRunState::Idle {
        return Err(ServiceError::invalid_state(format!(
            "[machine_not_idle] {action} requires an idle machine. Current run state is {run_state:?}."
        )));
    }
    Ok(())
}

fn recover_ready_if_idle_after_validation(session: &mut MachineSessionHandle) -> ServiceResult<()> {
    let MachineSessionHandle::Grbl(grbl) = session else {
        return Ok(());
    };
    if grbl.session_state() == SessionState::Validating
        && grbl.last_status().run_state == MachineRunState::Idle
    {
        grbl.mark_ready()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
    }
    Ok(())
}

fn job_is_active(progress: Option<&JobProgress>) -> bool {
    matches!(
        progress.map(|progress| progress.state),
        Some(JobState::Preparing | JobState::ReadyToRun | JobState::Running | JobState::Paused)
    )
}

pub(crate) fn active_profile(ctx: &ServiceContext) -> ServiceResult<MachineProfile> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    Ok(settings
        .active_profile_id
        .and_then(|id| settings.machine_profiles.iter().find(|p| p.id == id))
        .cloned()
        .unwrap_or_default())
}

fn positive_finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value > 0.0)
}

fn require_positive_finite(value: f64, name: &str) -> ServiceResult<()> {
    if !value.is_finite() || value <= 0.0 {
        return Err(ServiceError::invalid_input(format!(
            "{name} must be a positive finite number"
        )));
    }
    Ok(())
}

fn require_finite(value: f64, name: &str) -> ServiceResult<()> {
    if !value.is_finite() {
        return Err(ServiceError::invalid_input(format!(
            "{name} must be a finite number"
        )));
    }
    Ok(())
}

fn validate_optional_z(
    profile: &MachineProfile,
    z: Option<f64>,
    action: &str,
) -> ServiceResult<()> {
    if z.is_some_and(|value| !value.is_finite()) {
        return Err(ServiceError::invalid_input("z must be a finite number"));
    }
    if z.is_some() && !profile.supports_z_moves {
        return Err(ServiceError::invalid_state(format!(
            "{action} includes Z but the active profile does not support Z moves"
        )));
    }
    Ok(())
}

fn nearly_equal(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn grbl_axis_max_speed(settings: &GrblSettings) -> Option<f64> {
    match (
        positive_finite(settings.max_rate_x()),
        positive_finite(settings.max_rate_y()),
    ) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

fn grbl_axis_acceleration(settings: &GrblSettings) -> Option<f64> {
    match (
        positive_finite(settings.acceleration_x()),
        positive_finite(settings.acceleration_y()),
    ) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

fn apply_grbl_settings_to_profile(
    profile: &mut MachineProfile,
    grbl_settings: &GrblSettings,
    baud_rate: Option<u32>,
) -> ProfileAutoSync {
    let bed_width_mm = positive_finite(grbl_settings.max_travel_x());
    let bed_height_mm = positive_finite(grbl_settings.max_travel_y());
    let preset_effective_bed = profile.preset_id.as_deref().and_then(|preset_id| {
        // The generic preset contains onboarding defaults, not a known
        // machine-specific engraving area. Let the controller's $130/$131
        // replace those placeholders once a complete settings dump is
        // available. Named hardware presets may deliberately advertise an
        // effective engraving area smaller than the controller's axis travel.
        if preset_id == "generic_grbl_diode" {
            return None;
        }
        crate::ops::profiles::profile_presets()
            .into_iter()
            .find(|preset| preset.id == preset_id)
            .map(|preset| (preset.bed_width_mm, preset.bed_height_mm))
    });
    let max_speed_mm_min = grbl_axis_max_speed(grbl_settings);
    let acceleration_mm_s2 = grbl_axis_acceleration(grbl_settings);
    let s_value_max =
        positive_finite(grbl_settings.max_spindle_speed()).map(|value| value.round() as u32);
    let homing_enabled = grbl_settings.get(22).map(|value| value != 0.0);

    let (applied_bed_width_mm, applied_bed_height_mm) =
        if let Some((preset_width, preset_height)) = preset_effective_bed {
            // GRBL $130/$131 report axis travel, which can be larger than the
            // effective engraving area for preset machines with large modules.
            profile.bed_width_mm = preset_width;
            profile.bed_height_mm = preset_height;
            (Some(preset_width), Some(preset_height))
        } else {
            if let Some(value) = bed_width_mm {
                profile.bed_width_mm = value;
            }
            if let Some(value) = bed_height_mm {
                profile.bed_height_mm = value;
            }
            (bed_width_mm, bed_height_mm)
        };
    if let Some(value) = max_speed_mm_min {
        profile.max_speed_mm_min = value;
    }
    if let Some(value) = acceleration_mm_s2 {
        profile.acceleration_mm_s2 = value;
    }
    if let Some(value) = s_value_max {
        profile.s_value_max = value.max(1);
    }
    if let Some(value) = homing_enabled {
        profile.homing_enabled = value;
    }
    if let Some(value) = baud_rate {
        profile.default_baud_rate = value;
    }
    profile.firmware_type = "grbl".to_string();

    ProfileAutoSync {
        profile_id: profile.id,
        profile_name: profile.name.clone(),
        created_profile: false,
        source: "grbl_settings",
        bed_width_mm: applied_bed_width_mm,
        bed_height_mm: applied_bed_height_mm,
        max_speed_mm_min,
        acceleration_mm_s2,
        s_value_max,
        homing_enabled,
        project_workspace_synced: false,
    }
}

fn workspace_from_profile(profile: &MachineProfile) -> Workspace {
    let (bed_width_mm, bed_height_mm) = profile.workspace_dimensions_mm();
    Workspace {
        bed_width_mm,
        bed_height_mm,
        origin: profile.origin,
    }
}

pub(crate) fn sync_open_project_workspace_from_profile(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    source: &'static str,
) -> ServiceResult<bool> {
    let _edit_guard = ctx.lock_project_edits();
    let workspace = workspace_from_profile(profile);
    let workspace_width_mm = workspace.bed_width_mm;
    let workspace_height_mm = workspace.bed_height_mm;
    let snapshot = profile.snapshot();
    let mut project_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let Some(project) = project_guard.as_mut() else {
        return Ok(false);
    };

    let should_sync_bound_project = project.machine_profile_id == Some(profile.id);
    let should_bind_empty_project = project.machine_profile_id.is_none()
        && project.objects.is_empty()
        && project.layers.is_empty()
        && project.assets.is_empty();
    if !should_sync_bound_project && !should_bind_empty_project {
        return Ok(false);
    }

    let changed = project.workspace != workspace
        || project.machine_profile_id != Some(profile.id)
        || project.machine_profile_snapshot.as_ref() != Some(&snapshot);
    if !changed {
        return Ok(false);
    }

    project.workspace = workspace;
    project.machine_profile_id = Some(profile.id);
    project.machine_profile_snapshot = Some(snapshot);
    project.dirty = true;
    let project_id = project.metadata.project_id;
    drop(project_guard);

    crate::ops::print_and_cut::clear_for_context_change(ctx, "workspace_changed");
    crate::ops::planning::invalidate_plan_cache(ctx)?;
    ctx.emit_event(
        "project.machine_profile.synced",
        json!({
            "project_id": project_id,
            "machine_profile_id": profile.id,
            "workspace": {
                "bed_width_mm": workspace_width_mm,
                "bed_height_mm": workspace_height_mm,
                "origin": profile.origin,
            },
            "source": source,
        }),
    );
    Ok(true)
}

fn profile_changed_by_sync(before: &MachineProfile, after: &MachineProfile) -> bool {
    !nearly_equal(before.bed_width_mm, after.bed_width_mm)
        || !nearly_equal(before.bed_height_mm, after.bed_height_mm)
        || !nearly_equal(before.max_speed_mm_min, after.max_speed_mm_min)
        || !nearly_equal(before.acceleration_mm_s2, after.acceleration_mm_s2)
        || before.s_value_max != after.s_value_max
        || before.homing_enabled != after.homing_enabled
        || before.default_baud_rate != after.default_baud_rate
        || before.firmware_type != after.firmware_type
}

fn sync_active_profile_from_grbl_settings(
    ctx: &ServiceContext,
    grbl_settings: &GrblSettings,
    baud_rate: Option<u32>,
) -> ServiceResult<Option<ProfileAutoSync>> {
    if grbl_settings.is_empty() {
        return Ok(None);
    }

    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let active_index = settings.active_profile_id.and_then(|id| {
        settings
            .machine_profiles
            .iter()
            .position(|profile| profile.id == id)
    });

    let (profile_index, created_profile) = match active_index {
        Some(index) => (index, false),
        None => {
            let mut profile = MachineProfile {
                name: "GRBL Auto-Detected".to_string(),
                ..MachineProfile::default()
            };
            let profile_id = profile.id;
            profile.firmware_type = "grbl".to_string();
            settings.active_profile_id = Some(profile_id);
            settings.machine_profiles.push(profile);
            (settings.machine_profiles.len() - 1, true)
        }
    };

    let before = settings.machine_profiles[profile_index].clone();
    let mut sync = apply_grbl_settings_to_profile(
        &mut settings.machine_profiles[profile_index],
        grbl_settings,
        baud_rate,
    );
    sync.created_profile = created_profile;
    let after = settings.machine_profiles[profile_index].clone();
    let changed = created_profile || profile_changed_by_sync(&before, &after);
    drop(settings);
    drop(settings_edit);
    sync.project_workspace_synced =
        sync_open_project_workspace_from_profile(ctx, &after, "grbl_settings")?;

    if changed {
        crate::ops::planning::invalidate_plan_cache(ctx)?;
        persist_settings_to_disk(ctx);
        ctx.emit_event(
            "profile.saved",
            json!({
                "profile": events::profile_summary(&after),
                "source": "grbl_settings",
            }),
        );
        if created_profile {
            ctx.emit_event(
                "profile.activated",
                json!({
                    "profile_id": after.id,
                    "source": "grbl_settings",
                }),
            );
        }
        ctx.emit_event(
            "profile.auto_synced",
            json!({
                "profile": events::profile_summary(&after),
                "sync": sync,
            }),
        );
    }

    Ok(Some(sync))
}

/// Give a connected GRBL laser an active profile again after the user
/// deleted or switched off the one it had.
///
/// With no active profile every check falls back to a 200 x 200 mm
/// placeholder, which refuses artwork that fits the real machine. Connecting
/// already builds a profile from the controller's own settings, so do the
/// same here instead of waiting for the next reconnect.
pub(crate) fn restore_active_profile_from_connected_grbl(ctx: &ServiceContext) {
    let has_active_profile = ctx.settings.lock().is_ok_and(|settings| {
        settings.active_profile_id.is_some_and(|id| {
            settings
                .machine_profiles
                .iter()
                .any(|profile| profile.id == id)
        })
    });
    if has_active_profile {
        return;
    }
    // Copy the controller settings out, then release the connection before
    // touching the profile list.
    let grbl_settings = {
        let Ok(session) = ctx.session.lock() else {
            return;
        };
        match session.as_ref() {
            Some(MachineSessionHandle::Grbl(grbl)) if !grbl.experimental_mode() => {
                grbl.settings().clone()
            }
            _ => return,
        }
    };
    if let Err(error) = sync_active_profile_from_grbl_settings(ctx, &grbl_settings, None) {
        tracing::warn!(
            target: "beambench::profile",
            "Could not rebuild the machine profile from the connected controller: {error}"
        );
    }
}

pub(crate) fn remember_job_progress(
    ctx: &ServiceContext,
    progress: Option<JobProgress>,
) -> ServiceResult<()> {
    let mut guard = ctx
        .last_job_progress
        .lock()
        .map_err(|e| lock_err("last_job_progress", e))?;
    *guard = progress;
    Ok(())
}

pub(crate) fn clear_retained_terminal_job(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut guard = ctx
        .last_terminal_job
        .lock()
        .map_err(|e| lock_err("last_terminal_job", e))?;
    if let Some(job) = guard.take()
        && job.error.is_some()
        && job.reason != "cancelled"
    {
        *ctx.previous_failed_job
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(job);
    }
    Ok(())
}

fn retain_terminal_job_diagnostic(
    ctx: &ServiceContext,
    reason: &str,
    progress: Option<JobProgress>,
    error: Option<String>,
    job: Option<&ActiveJobHandle>,
    session: Option<&MachineSessionHandle>,
) {
    // A transport error can bypass the streamer's normal Failed transition.
    // Keep the controller's last observed state and the exact line counts.
    let mut progress = progress;
    if matches!(reason, "fatal_tick_error" | "initial_send_failed")
        && let Some(progress) = &mut progress
    {
        progress.state = JobState::Failed;
        if progress.error_message.is_none() {
            progress.error_message.clone_from(&error);
        }
    }
    let diagnostic = DiagnosticTerminalJob {
        captured_at: chrono::Utc::now().to_rfc3339(),
        age_ms: None,
        relevant_to_report: None,
        reason: reason.to_string(),
        progress,
        error,
        job_tick_loop_running: ctx.job_tick_loop_running.load(Ordering::Acquire),
        session_state: session.map(MachineSessionHandle::session_state),
        machine_run_state: session.map(|session| session.machine_status().run_state),
        job_console: job
            .map(|job| job.console_entries(TERMINAL_JOB_CONSOLE_LIMIT))
            .unwrap_or_default(),
        session_console: session
            .map(|session| session.console_entries(TERMINAL_JOB_CONSOLE_LIMIT))
            .unwrap_or_default(),
    };

    if ctx
        .job_resources
        .try_lock()
        .is_ok_and(|resources| resources.is_frame)
    {
        ctx.record_frame_diagnostic(
            "terminal",
            json!({
                "session_epoch": ctx.session_epoch.load(Ordering::Acquire),
                "diagnostic": diagnostic,
            }),
        );
    }

    if let Ok(mut guard) = ctx.last_terminal_job.lock() {
        *guard = Some(diagnostic);
    }
}

fn emit_job_progress_if_changed(ctx: &ServiceContext, progress: &JobProgress) -> ServiceResult<()> {
    use beambench_common::machine::JobState;
    let paused_event;
    let should_emit = {
        let mut guard = ctx
            .last_job_progress
            .lock()
            .map_err(|e| lock_err("last_job_progress", e))?;
        // A controller that confirms a pause after the request returned
        // reports it here. One that paused within the request already has.
        paused_event = match (guard.as_ref().map(|last| last.state), progress.state) {
            (Some(JobState::Running), JobState::Paused) => Some("job.paused"),
            (Some(JobState::Paused), JobState::Running) => Some("job.resumed"),
            _ => None,
        };
        let changed = guard.as_ref().is_none_or(|last| {
            last.state != progress.state
                || last.acknowledged_lines != progress.acknowledged_lines
                || last.sent_lines != progress.sent_lines
                || last.continuous_frame != progress.continuous_frame
                || last.grbl_pause != progress.grbl_pause
        });
        if changed {
            *guard = Some(progress.clone());
        }
        changed
    };

    if should_emit {
        ctx.emit_event("job.progress", events::job_summary(progress));
    }
    if let Some(event) = paused_event {
        ctx.emit_event(event, events::job_summary(progress));
    }

    Ok(())
}

fn continuous_frame_progress(
    ctx: &ServiceContext,
) -> ServiceResult<Option<ContinuousFrameProgress>> {
    Ok(ctx
        .job_resources
        .lock()
        .map_err(|e| lock_err("job_resources", e))?
        .continuous_frame())
}

fn part_progress(ctx: &ServiceContext) -> Option<beambench_common::machine::PartProgress> {
    ctx.job_resources
        .lock()
        .ok()
        .and_then(|resources| resources.run.as_ref().and_then(|run| run.part))
}

/// What a job started now would be credited to: the open project, and the
/// part it makes when that project counts parts. `None` when another project
/// is open than the one the job was built from.
pub(crate) fn run_record_for(
    ctx: &ServiceContext,
    project_id: uuid::Uuid,
    advancing_text_ids: Vec<uuid::Uuid>,
) -> Option<RunRecord> {
    let guard = ctx.project.lock().ok()?;
    let project = guard.as_ref()?;
    if *project.metadata.project_id.as_uuid() != project_id {
        return None;
    }
    Some(RunRecord {
        project_id,
        part: project
            .production
            .map(|run| beambench_common::machine::PartProgress {
                number: run.next_part(),
                wanted: run.parts_wanted,
            }),
        advancing_text_ids,
    })
}

/// A serial number with a last value has nothing left to engrave once it
/// has passed that value. The job is refused instead of engraving a number
/// outside the range.
fn refuse_finished_serial(
    ctx: &ServiceContext,
    job_options: &planning::SessionJobOptions,
) -> ServiceResult<()> {
    let guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let Some(last) = guard
        .as_ref()
        .and_then(|project| planning::finished_serial_last(project, job_options))
    else {
        return Ok(());
    };
    Err(ServiceError::invalid_state(format!(
        "[serial_range_done] The last serial number ({last}) is done. Set a new next number or last number to continue."
    ))
    .with_details(json!({ "last": last })))
}

/// Call only while holding `job`, after `install_job_resources`.
fn credit_job_to(ctx: &ServiceContext, run: Option<RunRecord>) {
    if let Ok(mut resources) = ctx.job_resources.lock() {
        resources.run = run;
    }
}

/// Count a job that ran to its end. A failure here is logged and never
/// changes how the job itself ended.
fn record_completed_run(ctx: &ServiceContext, run: &RunRecord, laser_secs: f64) {
    if let Err(error) = super::project::record_completed_part(ctx, run, laser_secs) {
        tracing::warn!(%error, "could not count the completed part");
    }
}

// Call after delivering Stop, with job/session guards already acquired by the caller.
fn retain_frame_stop_diagnostic(
    ctx: &ServiceContext,
    reason: &str,
    job: Option<&ActiveJobHandle>,
    session: Option<&MachineSessionHandle>,
    error: Option<String>,
) {
    if ctx
        .job_resources
        .try_lock()
        .is_ok_and(|resources| resources.is_frame)
    {
        retain_terminal_job_diagnostic(
            ctx,
            reason,
            job.map(ActiveJobHandle::progress),
            error,
            job,
            session,
        );
    }
}

fn active_profile_serial_dtr_override(ctx: &ServiceContext) -> Option<bool> {
    match active_profile(ctx)
        .map(|profile| profile.serial_dtr_mode)
        .unwrap_or_default()
    {
        SerialDtrMode::Auto => None,
        SerialDtrMode::Assert => Some(true),
        SerialDtrMode::Off => Some(false),
    }
}

pub(crate) fn sync_live_grbl_jog_mode(ctx: &ServiceContext, mode: GrblJogMode) {
    if let Ok(mut session_lock) = ctx.session.lock()
        && let Some(MachineSessionHandle::Grbl(grbl)) = session_lock.as_mut()
    {
        grbl.apply_jog_mode(mode);
    }
}

/// Open the port at one baud rate and wait for the GRBL banner: DTR reset
/// first, then a soft reset (Ctrl-X) for boards that do not reset on DTR.
fn try_grbl_banner_handshake(
    ctx: &ServiceContext,
    port_name: &str,
    baud_rate: u32,
) -> ServiceResult<GrblBannerAttempt> {
    ctx.push_connection_event(
        "open_attempt",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Opening GRBL serial connection".to_string()),
        None,
    );
    let dtr_override = active_profile_serial_dtr_override(ctx);
    let transport =
        RealSerialTransport::with_dtr_override(port_name, baud_rate, dtr_override, true);
    let mut session = Box::new(GrblSession::new(Box::new(transport)));
    if let Err(error) = session.connect() {
        let message = error.to_string();
        ctx.push_connection_event(
            "open_failed",
            Some(port_name.to_string()),
            Some(baud_rate),
            None,
            Some(message.clone()),
        );
        return Err(ServiceError::machine(message));
    }
    ctx.push_connection_event(
        "transport_open",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Serial transport opened".to_string()),
        None,
    );

    // Phase 1: Wait for banner after DTR reset (transport toggles DTR on open)
    ctx.push_connection_event(
        "banner_wait",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Waiting for GRBL banner after DTR reset".to_string()),
        None,
    );
    let mut banner_received = false;
    for _ in 0..MAX_BANNER_POLLS {
        let responses = session
            .poll()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        if responses.iter().any(|r| {
            matches!(
                r,
                GrblResponse::Banner(_) | GrblResponse::Alarm(_) | GrblResponse::AlarmText(_)
            )
        }) {
            banner_received = true;
            ctx.push_connection_event(
                "banner_received",
                Some(port_name.to_string()),
                Some(baud_rate),
                Some("GRBL banner or alarm response received".to_string()),
                None,
            );
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    // Phase 2: If DTR reset didn't produce a banner, try GRBL soft-reset (Ctrl-X / 0x18).
    // This handles boards that don't reset on DTR, or when the device was already
    // connected and the banner was missed. Skipped when the bytes received so
    // far were undecodable: that is a baud mismatch, and a reset cannot fix it —
    // failing fast here lets the baud fallback retry sooner.
    if !banner_received
        && session.session_state() != SessionState::Alarm
        && !session.saw_undecodable_data()
    {
        ctx.push_connection_event(
            "soft_reset",
            Some(port_name.to_string()),
            Some(baud_rate),
            Some("No DTR banner; sending GRBL soft reset".to_string()),
            None,
        );
        let _ = session.send_realtime(&[0x18]);
        std::thread::sleep(std::time::Duration::from_millis(500));

        for _ in 0..MAX_BANNER_POLLS {
            let responses = session
                .poll()
                .map_err(|e| ServiceError::machine(e.to_string()))?;
            if responses.iter().any(|r| {
                matches!(
                    r,
                    GrblResponse::Banner(_) | GrblResponse::Alarm(_) | GrblResponse::AlarmText(_)
                )
            }) {
                banner_received = true;
                ctx.push_connection_event(
                    "banner_received",
                    Some(port_name.to_string()),
                    Some(baud_rate),
                    Some("GRBL banner or alarm response received after soft reset".to_string()),
                    None,
                );
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    if !banner_received && session.session_state() != SessionState::Alarm {
        let garbage_seen = session.saw_undecodable_data();
        session.disconnect().ok();
        return Ok(GrblBannerAttempt::NoBanner { garbage_seen });
    }

    Ok(GrblBannerAttempt::Connected(session))
}

/// Outcome of one open-port-and-wait-for-banner attempt at a single baud rate.
enum GrblBannerAttempt {
    /// Banner (or alarm) received — session is live and ready for the
    /// post-banner queries.
    Connected(Box<GrblSession>),
    /// No banner. `garbage_seen` means bytes arrived but were not valid
    /// UTF-8 — the signature of a baud-rate mismatch.
    NoBanner { garbage_seen: bool },
}

const STANDARD_GRBL_BAUD_RATE: u32 = 115_200;
const GRBL_INITIAL_WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const GRBL_WRITE_RETRY_WINDOW: Duration = Duration::from_secs(2);
const GRBL_WRITE_RETRY_INTERVAL: Duration = Duration::from_millis(100);
const GRBL_STATUS_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
const GRBL_DETECTION_BAUD_RATES: &[u32] = &[
    115_200, 921_600, 460_800, 230_400, 57_600, 38_400, 19_200, 9_600,
];
const MARLIN_DETECTION_BAUD_RATES: &[u32] = &[250_000, 115_200];
const SMOOTHIEWARE_DETECTION_BAUD_RATES: &[u32] = &[115_200];

fn ordered_baud_rates(configured_baud: u32, known_rates: &[u32]) -> Vec<u32> {
    let mut rates = Vec::with_capacity(known_rates.len() + 1);
    rates.push(configured_baud);
    for &rate in known_rates {
        if !rates.contains(&rate) {
            rates.push(rate);
        }
    }
    rates
}

fn grbl_detection_baud_rates(configured_baud: u32) -> Vec<u32> {
    ordered_baud_rates(configured_baud, GRBL_DETECTION_BAUD_RATES)
}

fn marlin_detection_baud_rates(configured_baud: u32) -> Vec<u32> {
    ordered_baud_rates(configured_baud, MARLIN_DETECTION_BAUD_RATES)
}

fn smoothieware_detection_baud_rates(configured_baud: u32) -> Vec<u32> {
    ordered_baud_rates(configured_baud, SMOOTHIEWARE_DETECTION_BAUD_RATES)
}

enum GrblStatusAttempt {
    Connected(Box<GrblSession>),
    NoResponse {
        garbage_seen: bool,
        readable_data_seen: bool,
    },
}

/// Probe an already-running GRBL-family controller without resetting it.
/// A fresh `?` response works for classic GRBL, FluidNC, grblHAL, and silent
/// OEM variants that do not replay a startup banner when a sender connects.
fn try_grbl_status_handshake(
    ctx: &ServiceContext,
    baud_rate: u32,
    transport: impl SerialTransport + 'static,
) -> ServiceResult<GrblStatusAttempt> {
    ctx.push_connection_event(
        "open_attempt",
        Some(transport.port_name().to_owned()),
        Some(baud_rate),
        Some("Opening GRBL-family serial connection without resetting the controller".to_string()),
        None,
    );
    let mut session = Box::new(GrblSession::new(Box::new(transport)));
    if let Err(error) = session.connect() {
        let message = error.to_string();
        ctx.push_connection_event(
            "open_failed",
            Some(session.port_name().to_owned()),
            Some(baud_rate),
            None,
            Some(message.clone()),
        );
        return Err(ServiceError::machine(message));
    }
    let port_name = session.port_name().to_owned();
    ctx.push_connection_event(
        "transport_open",
        Some(port_name.clone()),
        Some(baud_rate),
        Some("Serial transport opened".to_string()),
        None,
    );

    let status_count = session.status_report_count();
    ctx.push_connection_event(
        "status_query",
        Some(port_name.clone()),
        Some(baud_rate),
        Some("Sending a read-only GRBL-family status query".to_string()),
        None,
    );
    let retry_deadline = Instant::now() + GRBL_WRITE_RETRY_WINDOW;
    let mut result = session.poll_status();
    let mut logged_retry = false;
    while let Err(GrblError::Transport(SerialError::WriteFailed(error))) = &result {
        if Instant::now() + GRBL_WRITE_RETRY_INTERVAL >= retry_deadline {
            break;
        }
        if !logged_retry {
            ctx.push_connection_event(
                "status_query_retry",
                Some(port_name.clone()),
                Some(baud_rate),
                Some(format!("Retrying GRBL status query after {error}")),
                None,
            );
            logged_retry = true;
        }
        std::thread::sleep(GRBL_WRITE_RETRY_INTERVAL);
        if Instant::now() >= retry_deadline {
            break;
        }
        result = session.poll_status();
    }
    if let Err(error) = result {
        if !matches!(error, GrblError::Transport(SerialError::WriteFailed(_))) {
            return Err(ServiceError::machine(error.to_string()));
        }
        let message = format!(
            "Beam Bench opened {port_name} at {baud_rate} baud but could not send the GRBL status query. Reconnect the laser and check which serial port appears."
        );
        let detail = format!("[serial_status_write_failed] {message} ({error})");
        ctx.push_connection_event(
            "status_query_failed",
            Some(port_name),
            Some(baud_rate),
            Some(message),
            Some(detail.clone()),
        );
        return Err(ServiceError::machine(detail));
    }
    let deadline = Instant::now() + GRBL_STATUS_PROBE_TIMEOUT;
    while session.status_report_count() == status_count && Instant::now() < deadline {
        session
            .poll()
            .map_err(|error| ServiceError::machine(error.to_string()))?;
        if session.status_report_count() == status_count {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    if session.status_report_count() > status_count {
        // A positive GRBL status ends auto-detection, even when the laser
        // is paused. Do not probe its identity or reopen it as another driver.
        check_grbl_connect_state(&mut session, "during the serial status query")?;
        session
            .begin_validation_from_fresh_status(status_count)
            .map_err(|error| ServiceError::machine(error.to_string()))?;
        ctx.push_connection_event(
            "protocol_response",
            Some(port_name),
            Some(baud_rate),
            Some("Received a fresh GRBL-family status response".to_string()),
            None,
        );
        return Ok(GrblStatusAttempt::Connected(session));
    }

    let garbage_seen = session.saw_undecodable_data();
    let readable_data_seen = !session.get_console_log(1).is_empty();
    session.disconnect().ok();
    ctx.push_connection_event(
        "probe_no_response",
        Some(port_name),
        Some(baud_rate),
        Some(if garbage_seen {
            "Received unreadable serial data but no GRBL-family status response".to_string()
        } else if readable_data_seen {
            "Received serial data but no GRBL-family status response".to_string()
        } else {
            "The open port returned no data to the GRBL-family status query".to_string()
        }),
        None,
    );
    Ok(GrblStatusAttempt::NoResponse {
        garbage_seen,
        readable_data_seen,
    })
}

fn open_grbl_for_connection(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    allow_reset_fallback: bool,
) -> ServiceResult<(Box<GrblSession>, u32)> {
    detect_grbl_connection(
        ctx,
        &port_name,
        baud_rate,
        allow_reset_fallback,
        |baud, reset| {
            if reset {
                try_grbl_banner_handshake(ctx, &port_name, baud).map(|attempt| match attempt {
                    GrblBannerAttempt::Connected(session) => GrblStatusAttempt::Connected(session),
                    GrblBannerAttempt::NoBanner { garbage_seen } => GrblStatusAttempt::NoResponse {
                        garbage_seen,
                        readable_data_seen: false,
                    },
                })
            } else {
                try_grbl_status_handshake(
                    ctx,
                    baud,
                    RealSerialTransport::with_dtr_override(
                        &port_name,
                        baud,
                        active_profile_serial_dtr_override(ctx),
                        false,
                    )
                    .with_initial_write_timeout(GRBL_INITIAL_WRITE_TIMEOUT),
                )
            }
        },
    )
}

fn detect_grbl_connection(
    ctx: &ServiceContext,
    port_name: &str,
    baud_rate: u32,
    allow_reset_fallback: bool,
    mut probe: impl FnMut(u32, bool) -> ServiceResult<GrblStatusAttempt>,
) -> ServiceResult<(Box<GrblSession>, u32)> {
    let attempted_bauds = grbl_detection_baud_rates(baud_rate);
    let mut any_data_seen = false;
    let mut unreadable_data_seen = false;
    let mut port_opened = false;
    let mut first_settings_error = None;

    for &candidate_baud in &attempted_bauds {
        match probe(candidate_baud, false) {
            Ok(GrblStatusAttempt::Connected(session)) => return Ok((session, candidate_baud)),
            Ok(GrblStatusAttempt::NoResponse {
                garbage_seen,
                readable_data_seen,
            }) => {
                port_opened = true;
                unreadable_data_seen |= garbage_seen;
                any_data_seen |= garbage_seen || readable_data_seen;
            }
            Err(error) if windows_rejected_serial_settings(&error) => {
                first_settings_error.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
    }

    // If every configuration failed, preserve the native error instead of
    // claiming that the port opened and the controller stayed silent.
    if !port_opened && let Some(error) = first_settings_error {
        return Err(error);
    }

    // An explicitly selected classic GRBL adapter may reset a controller that
    // is stuck before it can answer `?`. Auto-detect and named FluidNC/grblHAL
    // connections remain non-resetting.
    if allow_reset_fallback {
        for reset_baud in ordered_baud_rates(baud_rate, &[STANDARD_GRBL_BAUD_RATE]) {
            ctx.push_connection_event(
                "reset_retry",
                Some(port_name.to_string()),
                Some(reset_baud),
                Some("No active status response; retrying classic GRBL with a reset".to_string()),
                None,
            );
            match probe(reset_baud, true) {
                Ok(GrblStatusAttempt::Connected(session)) => return Ok((session, reset_baud)),
                Ok(GrblStatusAttempt::NoResponse {
                    garbage_seen,
                    readable_data_seen,
                }) => {
                    unreadable_data_seen |= garbage_seen;
                    any_data_seen |= garbage_seen || readable_data_seen;
                }
                Err(error) if windows_rejected_serial_settings(&error) => continue,
                Err(error) => return Err(error),
            }
        }
    }

    let tried_bauds = attempted_bauds
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let error = if unreadable_data_seen {
        format!(
            "[serial_protocol_unrecognized] The controller sent unreadable data but no GRBL-family response. Tried {tried_bauds} baud."
        )
    } else if any_data_seen {
        format!(
            "[serial_protocol_unrecognized] The controller sent data, but it was not a GRBL-family status response. Tried {tried_bauds} baud."
        )
    } else {
        format!(
            "[serial_open_no_response] The serial port opened, but the controller sent no data. Tried GRBL-family detection at {tried_bauds} baud."
        )
    };
    ctx.push_connection_event(
        "grbl_probe_failed",
        Some(port_name.to_string()),
        Some(baud_rate),
        None,
        Some(error.clone()),
    );
    Err(ServiceError::machine(error))
}

fn windows_rejected_serial_settings(error: &ServiceError) -> bool {
    // The call name and numeric suffix come from the vendored serial layer,
    // independently of the language Windows uses for the error description.
    // The CH340 opening recovery labels its steps "SetCommState (...) failed: ".
    (error.message.contains("SetCommState failed: ") || error.message.contains("SetCommState ("))
        && error.message.ends_with("(Windows error 87)")
}

/// Whether a status report shows the controller driving its output.
///
/// A controller in alarm is not running anything. After a hard limit it waits
/// for a reset and keeps repeating the last programmed power in every status
/// report, so that number is not evidence of a live beam. Refusing to connect
/// would take away the only way to send the reset from the app.
fn reports_live_output(status: &MachineStatus) -> bool {
    status.run_state != MachineRunState::Alarm && status.spindle_speed > 0.0
}

fn check_grbl_connect_state(session: &mut GrblSession, context: &str) -> ServiceResult<()> {
    let status = session.last_status();
    let run_state = status.run_state;
    let message = match run_state {
        MachineRunState::Hold => format!(
            "[controller_paused_on_connect] Controller reported Hold {context}. Stop any paused job at the machine, then reconnect when idle."
        ),
        MachineRunState::Idle | MachineRunState::Alarm if reports_live_output(status) => format!(
            "[controller_output_active] Controller reported active output {context}; switch the laser off and on before connecting"
        ),
        MachineRunState::Idle | MachineRunState::Alarm => return Ok(()),
        _ => format!(
            "[controller_busy_on_connect] Controller reported {run_state:?} {context}; stop the machine before connecting"
        ),
    };
    let _ = session.disconnect();
    Err(ServiceError::machine(message))
}

fn finish_grbl_connection(
    ctx: &ServiceContext,
    mut session: Box<GrblSession>,
    port_name: &str,
    baud_rate: Option<u32>,
    controller_info_already_queried: bool,
    require_fresh_status: bool,
    query_settings: bool,
) -> ServiceResult<Box<GrblSession>> {
    ctx.push_connection_event(
        "status_query",
        Some(port_name.to_string()),
        baud_rate,
        Some("Polling GRBL status".to_string()),
        None,
    );
    session
        .poll_status()
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    let status_deadline = Instant::now() + CONTROLLER_COMPATIBILITY_STATUS_TIMEOUT;
    let mut fresh_status_seen = false;
    loop {
        let responses = session
            .poll()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        if responses
            .iter()
            .any(|response| matches!(response, GrblResponse::Status(_)))
        {
            fresh_status_seen = true;
            break;
        }
        if !require_fresh_status || Instant::now() >= status_deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if require_fresh_status && !fresh_status_seen {
        let _ = session.disconnect();
        return Err(ServiceError::machine(
            "Controller did not return a fresh GRBL status report during the compatibility handshake",
        ));
    }
    if require_fresh_status {
        check_grbl_connect_state(&mut session, "during the compatibility handshake")?;
    }

    if session.session_state() != SessionState::Alarm && query_settings {
        ctx.push_connection_event(
            "settings_query",
            Some(port_name.to_string()),
            baud_rate,
            Some("Requesting GRBL settings".to_string()),
            None,
        );
        request_grbl_settings_and_wait(&mut session)?;
    }

    // Settings are safety-critical for preflight, so complete that transaction
    // before issuing this optional informational query. This also prevents a
    // delayed `$I` acknowledgement from being mistaken for the end of `$$`.
    if session.session_state() != SessionState::Alarm && !controller_info_already_queried {
        ctx.push_connection_event(
            "controller_info_query",
            Some(port_name.to_string()),
            baud_rate,
            Some("Requesting GRBL controller info".to_string()),
            None,
        );
        let _ = session.send_command(&grbl_commands::controller_info());
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = session.poll();
    }

    if session.session_state() != SessionState::Alarm {
        session
            .mark_ready()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        ctx.push_connection_event(
            "ready",
            Some(port_name.to_string()),
            baud_rate,
            Some(if query_settings {
                "GRBL session is ready".to_string()
            } else {
                "GRBL-compatible session is ready".to_string()
            }),
            None,
        );
    }

    Ok(session)
}

/// Request a complete GRBL settings dump and do not expose the session as
/// ready until the controller terminates that response with `ok`.
///
/// A fixed sleep is insufficient here: some controllers need longer to emit
/// their full `$$` response. Preflight treats a missing `$22`/`$32` as false,
/// so reading the settings cache before the terminal acknowledgement creates
/// a misleading configuration error even when the controller is configured
/// correctly.
fn request_grbl_settings_and_wait(session: &mut GrblSession) -> ServiceResult<()> {
    session
        .request_settings()
        .map_err(|e| ServiceError::machine(e.to_string()))?;

    let deadline = Instant::now() + CONTROLLER_SETTINGS_QUERY_TIMEOUT;
    let mut saw_setting = false;
    loop {
        let responses = session
            .poll()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        for response in responses {
            match response {
                GrblResponse::Setting(_, _) => saw_setting = true,
                GrblResponse::Ok if saw_setting => return Ok(()),
                GrblResponse::Error(code) => {
                    return Err(ServiceError::machine(format!(
                        "Controller rejected the GRBL settings query with error:{code}"
                    )));
                }
                GrblResponse::Alarm(code) => {
                    return Err(ServiceError::machine(format!(
                        "Controller entered alarm {code} while reading GRBL settings"
                    )));
                }
                GrblResponse::ErrorText(text) => {
                    return Err(ServiceError::machine(format!(
                        "Controller rejected the GRBL settings query: {text}"
                    )));
                }
                GrblResponse::AlarmText(text) => {
                    return Err(ServiceError::machine(format!(
                        "Controller entered an alarm while reading GRBL settings: {text}"
                    )));
                }
                _ => {}
            }
        }

        if Instant::now() >= deadline {
            return Err(ServiceError::machine(
                "Timed out waiting for the complete GRBL settings response",
            ));
        }
        std::thread::sleep(CONTROLLER_QUERY_POLL_INTERVAL);
    }
}

fn connect_grbl(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
) -> ServiceResult<(MachineSessionHandle, u32)> {
    let (session, active_baud) = open_grbl_for_connection(ctx, port_name.clone(), baud_rate, true)?;
    let session = finish_grbl_connection(
        ctx,
        session,
        &port_name,
        Some(active_baud),
        false,
        true,
        true,
    )?;
    Ok((
        MachineSessionHandle::Grbl(GrblRuntimeSession::legacy(*session)),
        active_baud,
    ))
}

fn open_marlin_for_connection(
    ctx: &ServiceContext,
    port_name: &str,
    baud_rate: u32,
) -> ServiceResult<(
    MarlinSerialSession,
    beambench_marlin::MarlinIdentityProbeResult,
)> {
    ctx.push_connection_event(
        "transport_open",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Opening serial transport for Marlin".to_string()),
        None,
    );
    let transport = RealSerialTransport::with_dtr_override(
        port_name,
        baud_rate,
        active_profile_serial_dtr_override(ctx),
        true,
    );
    let mut session =
        MarlinSerialSession::new(Box::new(transport), MarlinSerialSessionConfig::default());
    session
        .connect()
        .map_err(|error| ServiceError::machine(error.to_string()))?;

    // RealSerialTransport toggles DTR on open. Give common Arduino-class
    // Marlin boards time to leave the bootloader before issuing M115.
    std::thread::sleep(Duration::from_millis(1_500));
    ctx.push_connection_event(
        "identity_probe",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Sending the read-only Marlin M115 identity query".to_string()),
        None,
    );
    let probe = session
        .probe_identity()
        .map_err(|error| ServiceError::machine(error.to_string()))?;
    Ok((session, probe))
}

fn finish_marlin_connection_attempt(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let (session, probe) = open_marlin_for_connection(ctx, &port_name, baud_rate)?;
    let probed = controller_choice::resolve_marlin_probe_choice(
        &controller_choice::ResolveMarlinProbeChoiceInput {
            selection: selection.clone(),
            device_identity: device_identity.clone(),
            remembered_override: None,
            decision: None,
        },
        probe,
    );
    let pending = PendingControllerConnection {
        attempt_id: uuid::Uuid::new_v4().to_string(),
        endpoint: ControllerConnectionEndpoint::Serial {
            port_name,
            baud_rate,
        },
        device_identity,
        selection,
        session: PendingControllerSession::Marlin {
            probe: probed.probe,
            session,
        },
        created_at: Instant::now(),
    };
    finish_controller_connection_resolution(ctx, pending, probed.resolution)
}

fn open_smoothieware_for_connection(
    ctx: &ServiceContext,
    port_name: &str,
    baud_rate: u32,
) -> ServiceResult<(
    SmoothiewareSerialSession,
    beambench_smoothieware::SmoothiewareIdentityProbeResult,
)> {
    ctx.push_connection_event(
        "transport_open",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Opening serial transport for Smoothieware".to_string()),
        None,
    );
    let transport = RealSerialTransport::with_dtr_override(
        port_name,
        baud_rate,
        active_profile_serial_dtr_override(ctx),
        true,
    );
    let mut session = SmoothiewareSerialSession::new(
        Box::new(transport),
        SmoothiewareSerialSessionConfig::default(),
    );
    session
        .connect()
        .map_err(|error| ServiceError::machine(error.to_string()))?;

    // Allow boards that reset when DTR changes to finish startup before M115.
    std::thread::sleep(Duration::from_millis(1_500));
    ctx.push_connection_event(
        "identity_probe",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Reading Smoothieware firmware and laser configuration".to_string()),
        None,
    );
    let probe = session
        .probe_identity()
        .map_err(|error| ServiceError::machine(error.to_string()))?;
    Ok((session, probe))
}

fn finish_smoothieware_connection_attempt(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let (session, probe) = open_smoothieware_for_connection(ctx, &port_name, baud_rate)?;
    let probed = controller_choice::resolve_smoothieware_probe_choice(
        &controller_choice::ResolveSmoothiewareProbeChoiceInput {
            selection: selection.clone(),
            device_identity: device_identity.clone(),
            remembered_override: None,
            decision: None,
        },
        probe,
    );
    let pending = PendingControllerConnection {
        attempt_id: uuid::Uuid::new_v4().to_string(),
        endpoint: ControllerConnectionEndpoint::Serial {
            port_name,
            baud_rate,
        },
        device_identity,
        selection,
        session: PendingControllerSession::Smoothieware {
            probe: probed.probe,
            session,
        },
        created_at: Instant::now(),
    };
    finish_controller_connection_resolution(ctx, pending, probed.resolution)
}

fn finish_grbl_connection_attempt(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let allow_reset_fallback = matches!(
        &selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Grbl
        } | ControllerSelection::GenericGrblCompatible
            | ControllerSelection::Unknown
    );
    let (mut session, active_baud_rate) =
        open_grbl_for_connection(ctx, port_name.clone(), baud_rate, allow_reset_fallback)?;
    ctx.push_connection_event(
        "identity_probe",
        Some(port_name.clone()),
        Some(active_baud_rate),
        Some("Sending read-only GRBL-family identity queries".to_string()),
        None,
    );
    let probed = controller_choice::probe_and_resolve_grbl_family_choice(
        &mut session,
        GrblFamilyIdentityProbeConfig::default(),
        &controller_choice::ResolveGrblFamilyProbeChoiceInput {
            selection: selection.clone(),
            device_identity: device_identity.clone(),
            transport_kind: TransportKind::Serial,
            remembered_override: None,
            decision: None,
        },
    )
    .map_err(|error| ServiceError::machine(error.to_string()))?;
    let pending = PendingControllerConnection {
        attempt_id: uuid::Uuid::new_v4().to_string(),
        endpoint: ControllerConnectionEndpoint::Serial {
            port_name,
            baud_rate: active_baud_rate,
        },
        device_identity,
        selection,
        session: PendingControllerSession::Grbl {
            probe: probed.probe,
            session,
        },
        created_at: Instant::now(),
    };
    finish_controller_connection_resolution(ctx, pending, probed.resolution)
}

fn laserpecker_protocol_probe() -> GrblFamilyIdentityProbeResult {
    // The official LX2 profile disables controller-settings fetches, while the
    // published serial profiles do not require them. The named adapter relies
    // on the fresh GRBL status handshake performed by the transport opener
    // instead of sending `$I`, `$I+`, or `$$`.
    GrblFamilyIdentityProbeResult {
        identity: Default::default(),
        controller_info: GrblFamilyIdentityProbeOutcome::NotAttempted,
        extended_controller_info: GrblFamilyIdentityProbeOutcome::NotAttempted,
    }
}

fn finish_laserpecker_grbl_connection_attempt(
    ctx: &ServiceContext,
    session: Box<GrblSession>,
    endpoint: ControllerConnectionEndpoint,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let probed = controller_choice::resolve_grbl_family_probe_choice(
        &controller_choice::ResolveGrblFamilyProbeChoiceInput {
            selection: selection.clone(),
            device_identity: device_identity.clone(),
            transport_kind: endpoint.transport_kind(),
            remembered_override: None,
            decision: None,
        },
        laserpecker_protocol_probe(),
    );
    let pending = PendingControllerConnection {
        attempt_id: uuid::Uuid::new_v4().to_string(),
        endpoint,
        device_identity,
        selection,
        session: PendingControllerSession::Grbl {
            probe: probed.probe,
            session,
        },
        created_at: Instant::now(),
    };
    finish_controller_connection_resolution(ctx, pending, probed.resolution)
}

fn open_laserpecker_serial_for_connection(
    ctx: &ServiceContext,
    port_name: &str,
    baud_rate: u32,
) -> ServiceResult<Box<GrblSession>> {
    ctx.push_connection_event(
        "transport_open",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Opening LaserPecker serial transport without a DTR reset".to_string()),
        None,
    );
    let transport = RealSerialTransport::with_dtr_override(
        port_name,
        baud_rate,
        active_profile_serial_dtr_override(ctx),
        false,
    );
    let mut session = Box::new(GrblSession::new(Box::new(transport)));
    session
        .connect()
        .map_err(|error| ServiceError::machine(error.to_string()))?;

    let status_count = session.status_report_count();
    ctx.push_connection_event(
        "status_query",
        Some(port_name.to_string()),
        Some(baud_rate),
        Some("Validating LaserPecker with a GRBL status query".to_string()),
        None,
    );
    session
        .poll_status()
        .map_err(|error| ServiceError::machine(error.to_string()))?;
    let deadline = Instant::now() + CONTROLLER_COMPATIBILITY_STATUS_TIMEOUT;
    while session.status_report_count() == status_count && Instant::now() < deadline {
        session
            .poll()
            .map_err(|error| ServiceError::machine(error.to_string()))?;
        if session.status_report_count() == status_count {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if session.status_report_count() == status_count {
        let _ = session.disconnect();
        return Err(ServiceError::machine(
            "The LaserPecker controller did not return a GRBL status report",
        ));
    }
    session
        .begin_validation_from_fresh_status(status_count)
        .map_err(|error| ServiceError::machine(error.to_string()))?;
    check_grbl_connect_state(&mut session, "while connecting to LaserPecker")?;

    Ok(session)
}

fn finish_laserpecker_serial_connection_attempt(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let session = open_laserpecker_serial_for_connection(ctx, &port_name, baud_rate)?;
    finish_laserpecker_grbl_connection_attempt(
        ctx,
        session,
        ControllerConnectionEndpoint::Serial {
            port_name,
            baud_rate,
        },
        selection,
        device_identity,
    )
}

fn network_device_identity(host: &str, port: u16) -> DeviceIdentity {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.to_string(),
        port,
    };
    DeviceIdentity {
        display_name: endpoint.display_name(),
        host: Some(host.to_string()),
        tcp_port: Some(port),
        udp_port: None,
        ..DeviceIdentity::default()
    }
}

fn ruida_device_identity(host: &str, port: u16) -> DeviceIdentity {
    let endpoint = ControllerConnectionEndpoint::Udp {
        host: host.to_string(),
        port,
    };
    DeviceIdentity {
        display_name: endpoint.display_name(),
        host: Some(host.to_string()),
        udp_port: Some(port),
        ..DeviceIdentity::default()
    }
}

fn lihuiyu_device_identity(device: &LihuiyuUsbDeviceInfo) -> DeviceIdentity {
    DeviceIdentity {
        display_name: device
            .product
            .clone()
            .unwrap_or_else(|| "Lihuiyu M2/M3 Nano".to_string()),
        manufacturer: device.manufacturer.clone(),
        description: Some("CH341 USB laser controller".to_string()),
        product: device.product.clone(),
        serial_number: device.serial_number.clone(),
        vendor_id: Some(device.vendor_id),
        product_id: Some(device.product_id),
        usb_path: Some(device.stable_id()),
        ..DeviceIdentity::default()
    }
}

fn finish_lihuiyu_usb_connection(
    ctx: &ServiceContext,
    io: impl LihuiyuUsbIo + Send + 'static,
    device: LihuiyuUsbDeviceInfo,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Usb {
        device_id: device.stable_id(),
        vendor_id: device.vendor_id,
        product_id: device.product_id,
    };
    let device_identity = lihuiyu_device_identity(&device);
    let session = LihuiyuRuntimeSession::connect(io, device).map_err(|error| {
        ServiceError::machine(format!("Lihuiyu adapter validation failed: {error}"))
    })?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::Lihuiyu,
        },
        driver: ControllerDriverId::Lihuiyu,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::Lihuiyu(session),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

/// The galvo settings for a connection: the field is the active profile's
/// work area, and the source and orientation are what the user chose.
fn jcz_galvo_settings(
    profile: &MachineProfile,
    options: &GalvoConnectionOptions,
) -> ServiceResult<GalvoProfileSettings> {
    let kind = match options.source_kind {
        Some(kind @ (GalvoSourceKind::Fiber | GalvoSourceKind::Co2 | GalvoSourceKind::Uv)) => kind,
        Some(_) => {
            return Err(ServiceError::invalid_input(
                "A JCZ galvo board drives a fiber, CO2, or UV source",
            ));
        }
        None => {
            return Err(ServiceError::invalid_input(
                "Choose the laser source of the galvo machine before connecting",
            ));
        }
    };
    let mut settings = profile.galvo.clone().unwrap_or_default();
    (settings.field_width_mm, settings.field_height_mm) =
        (profile.bed_width_mm, profile.bed_height_mm);
    settings.swap_xy = options.swap_xy;
    settings.flip_x = options.flip_x;
    settings.flip_y = options.flip_y;
    settings.correction_file = options
        .correction_file
        .as_ref()
        .map(|path| path.trim().to_owned())
        .filter(|path| !path.is_empty());
    let keep_source = matches!(settings.sources.as_slice(), [source] if source.kind == kind);
    if !keep_source {
        settings.sources = vec![match kind {
            GalvoSourceKind::Co2 => GalvoSource {
                name: "CO2".to_owned(),
                kind,
                frequency_khz_min: 1.0,
                frequency_khz_max: 100.0,
                default_frequency_khz: 20.0,
                ..GalvoSource::default()
            },
            GalvoSourceKind::Uv => GalvoSource {
                name: "UV".to_owned(),
                kind,
                frequency_khz_min: 1.0,
                frequency_khz_max: 200.0,
                default_frequency_khz: 30.0,
                ..GalvoSource::default()
            },
            _ => GalvoSource {
                name: "Fiber".to_owned(),
                kind,
                ..GalvoSource::default()
            },
        }];
    }
    settings
        .validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;
    Ok(settings)
}

fn jcz_device_identity(device: &JczUsbDeviceInfo) -> DeviceIdentity {
    DeviceIdentity {
        display_name: device
            .product
            .clone()
            .unwrap_or_else(|| "JCZ LMC galvo board".to_string()),
        manufacturer: device.manufacturer.clone(),
        description: Some("USB galvo controller board".to_string()),
        product: device.product.clone(),
        vendor_id: Some(device.vendor_id),
        product_id: Some(device.product_id),
        usb_path: Some(device.stable_id()),
        ..DeviceIdentity::default()
    }
}

/// Keep the user's galvo choices on the active profile, so the next
/// connection starts from them.
fn remember_galvo_setup(ctx: &ServiceContext, galvo: &GalvoProfileSettings) -> ServiceResult<()> {
    let profile_id = {
        let _edit = ctx
            .settings_edit_gate
            .lock()
            .map_err(|e| lock_err("settings_edit_gate", e))?;
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        let Some(id) = settings.active_profile_id else {
            return Ok(());
        };
        let Some(profile) = settings
            .machine_profiles
            .iter_mut()
            .find(|profile| profile.id == id)
        else {
            return Ok(());
        };
        if profile.galvo.as_ref() == Some(galvo) {
            return Ok(());
        }
        profile.galvo = Some(galvo.clone());
        id
    };
    persist_settings_to_disk(ctx);
    ctx.emit_event("profile.updated", json!({ "profile_id": profile_id }));
    Ok(())
}

#[cfg(test)]
pub(super) fn connect_jcz_for_test(
    ctx: &ServiceContext,
    io: impl JczUsbIo + Send + 'static,
    device: JczUsbDeviceInfo,
    galvo: GalvoProfileSettings,
    options: &GalvoConnectionOptions,
) -> ServiceResult<ControllerConnectionResult> {
    finish_jcz_usb_connection(ctx, io, device, galvo, options)
}

fn finish_jcz_usb_connection(
    ctx: &ServiceContext,
    io: impl JczUsbIo + Send + 'static,
    device: JczUsbDeviceInfo,
    galvo: GalvoProfileSettings,
    options: &GalvoConnectionOptions,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Usb {
        device_id: device.stable_id(),
        vendor_id: device.vendor_id,
        product_id: device.product_id,
    };
    let device_identity = jcz_device_identity(&device);
    // Two identity questions. Nothing else reaches the board until the
    // first-use warning has been accepted for it.
    let identified = JczIdentifiedBoard::identify(io, device, galvo.clone()).map_err(|error| {
        ServiceError::machine(format!(
            "The board did not identify as a JCZ LMC board: {error}"
        ))
    })?;
    let board_key = identified.board_key().to_owned();
    ctx.push_usb_connection_event(
        "identity_read",
        device_identity.usb_path.clone().unwrap_or_default(),
        device_identity.vendor_id.unwrap_or_default(),
        device_identity.product_id.unwrap_or_default(),
        None,
        Some(format!(
            "Board identity read. The notice record is keyed on {:?}",
            identified.board_key_source()
        )),
        None,
        None,
    );
    if !super::galvo_first_use::notice_accepted(ctx, &board_key)? {
        if !options.first_use_acknowledged {
            // Dropping the board here closes the USB connection.
            return Err(ServiceError::invalid_state(format!(
                "{FIRST_USE_ACKNOWLEDGEMENT_REQUIRED} Read and accept the notice for this galvo board before connecting. Only its identity has been read."
            )));
        }
        super::galvo_first_use::accept_notice(ctx, &board_key)?;
    }
    let correction = match galvo.correction_file.as_deref() {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|error| {
                ServiceError::invalid_input(format!(
                    "The lens correction file could not be read: {error}. Choose the file again or connect without one."
                ))
            })?;
            Some(JczCorrectionTable::parse(&bytes).map_err(|error| {
                ServiceError::invalid_input(format!(
                    "The lens correction file is not usable: {error}. Choose the file again or connect without one."
                ))
            })?)
        }
        None => None,
    };
    let session = identified
        .into_session(true, correction.as_ref())
        .map_err(ServiceError::machine)?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::JczGalvo,
        },
        driver: ControllerDriverId::JczGalvo,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::Jcz(session),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    remember_galvo_setup(ctx, &galvo)?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

fn finish_ruida_network_connection(
    ctx: &ServiceContext,
    host: String,
    port: u16,
) -> ServiceResult<ControllerConnectionResult> {
    let device_identity = ruida_device_identity(&host, port);
    let endpoint = ControllerConnectionEndpoint::Udp {
        host: host.clone(),
        port,
    };
    let target = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| ServiceError::machine(format!("Ruida host resolution failed: {error}")))?
        .next()
        .ok_or_else(|| ServiceError::machine("Ruida host did not resolve to an IP address"))?;
    ctx.push_udp_connection_event(
        "transport_open",
        endpoint.display_name(),
        Some("Opening Ruida Ethernet/UDP transport".to_string()),
        None,
    );
    let magic = configured_ruida_magic_key(ctx)?;
    let io = RuidaUdpIo::for_target(target)
        .map(|io| io.with_magic(magic))
        .map_err(|error| {
            let detail = format!("Ruida UDP transport failed: {error}");
            ctx.push_udp_connection_event(
                "transport_open_failed",
                endpoint.display_name(),
                None,
                Some(detail.clone()),
            );
            ServiceError::machine(detail)
        })?;
    let session = RuidaRuntimeSession::connect(io, endpoint.display_name()).map_err(|error| {
        let detail = if error.contains("[ruida_unknown_variant]") {
            error
        } else {
            format!("[ruida_probe_inconclusive] Ruida adapter validation failed: {error}")
        };
        ctx.push_udp_connection_event(
            "identity_failed",
            endpoint.display_name(),
            Some(
                "Ruida read-only compatibility probe did not establish a supported target"
                    .to_string(),
            ),
            Some(detail.clone()),
        );
        ServiceError::machine(detail)
    })?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::Ruida,
        },
        driver: ControllerDriverId::Ruida,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::Ruida(session),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

fn finish_ruida_usb_connection(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    ctx.push_connection_event(
        "transport_open",
        Some(port_name.clone()),
        Some(baud_rate),
        Some("Opening Ruida USB FTDI (VCP) serial transport".to_string()),
        None,
    );
    let port = SerialRuidaUsbPort::open_with_baud(&port_name, baud_rate).map_err(|error| {
        let detail = if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "Could not open Ruida USB port {port_name}: {error}. {RUIDA_USB_WINDOWS_DRIVER_GUIDANCE}"
            )
        } else {
            format!("[serial_port_unavailable] Could not open {port_name}: {error}")
        };
        ctx.push_connection_event(
            "transport_open_failed",
            Some(port_name.clone()),
            Some(baud_rate),
            None,
            Some(detail.clone()),
        );
        ServiceError::machine(detail)
    })?;
    finish_ruida_usb_connection_with_port(ctx, port, port_name, baud_rate, device_identity)
}

fn finish_ruida_usb_connection_with_port<P: RuidaUsbPort + Send + 'static>(
    ctx: &ServiceContext,
    port: P,
    port_name: String,
    baud_rate: u32,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Serial {
        port_name: port_name.clone(),
        baud_rate,
    };
    let magic = configured_ruida_magic_key(ctx)?;
    // Strictly use the configured/default swizzle key over USB; never auto-brute-force keys.
    let transport = RuidaUsbTransport::with_magic(port, magic);
    let session =
        RuidaRuntimeSession::connect_usb(transport, endpoint.display_name()).map_err(|error| {
            let detail = if error.contains("[ruida_unknown_variant]") {
                error
            } else {
                format!(
                    "[ruida_usb_probe_inconclusive] Ruida USB adapter validation failed: {error}"
                )
            };
            ctx.push_connection_event(
                "identity_failed",
                Some(port_name.clone()),
                Some(baud_rate),
                Some(
                    "Ruida USB read-only compatibility probe did not establish a supported target"
                        .to_string(),
                ),
                Some(detail.clone()),
            );
            ServiceError::machine(detail)
        })?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::Ruida,
        },
        driver: ControllerDriverId::Ruida,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::Ruida(session),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        Some(baud_rate),
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

fn finish_xtool_m1_network_connection(
    ctx: &ServiceContext,
    host: String,
    port: u16,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.clone(),
        port,
    };
    let device_identity = network_device_identity(&host, port);
    ctx.push_connection_event(
        "identity_probe",
        Some(endpoint.display_name()),
        None,
        Some("Probing the original xTool M1 HTTP controller API".to_string()),
        None,
    );
    let session = XToolM1RuntimeSession::connect(&host, port).map_err(|error| {
        ServiceError::machine(format!("xTool M1 adapter validation failed: {error}"))
    })?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolM1,
        },
        driver: ControllerDriverId::XToolM1,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::XToolM1(session),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

fn finish_xtool_d1_network_connection(
    ctx: &ServiceContext,
    host: String,
    port: u16,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.clone(),
        port,
    };
    let device_identity = network_device_identity(&host, port);
    ctx.push_connection_event(
        "identity_probe",
        Some(endpoint.display_name()),
        None,
        Some("Probing the original xTool D1 / D1 Pro HTTP controller API".to_string()),
        None,
    );
    let session = XToolD1RuntimeSession::connect(&host, port).map_err(|error| {
        ServiceError::machine(format!(
            "xTool D1 / D1 Pro adapter validation failed: {error}"
        ))
    })?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolD1,
        },
        driver: ControllerDriverId::XToolD1,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::XToolD1(session),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

fn active_xtool_v2_profile_hints(
    ctx: &ServiceContext,
) -> (
    Option<String>,
    Option<beambench_xtool::v2::V2PairedCredentials>,
) {
    let Ok(profile) = active_profile(ctx) else {
        return (None, None);
    };
    let model_hint = profile.xtool_v2_model.clone().or(profile.preset_id);
    let credentials = profile
        .xtool_v2_credentials
        .as_ref()
        .map(to_transport_credentials);
    (model_hint, credentials)
}

fn save_xtool_v2_profile_metadata(
    ctx: &ServiceContext,
    model: beambench_xtool::XToolV2Model,
    credentials: Option<&beambench_xtool::v2::V2PairedCredentials>,
    focus_v_mm: Option<f64>,
) -> ServiceResult<()> {
    let _settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let Some(active_id) = settings.active_profile_id else {
        return Ok(());
    };
    let Some(profile) = settings
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == active_id)
    else {
        return Ok(());
    };
    let mut changed = false;
    if profile.firmware_type.eq_ignore_ascii_case("xtool_v2") || profile.xtool_v2_model.is_some() {
        let key = v2_model_key(model).to_string();
        if profile.xtool_v2_model.as_deref() != Some(key.as_str()) {
            profile.xtool_v2_model = Some(key);
            changed = true;
        }
        if profile.galvo.is_none()
            && let Some(galvo) = crate::xtool_v2_runtime::default_v2_galvo_profile(model)
        {
            profile.galvo = Some(galvo);
            changed = true;
        }
    }
    if let Some(creds) = credentials {
        let stored = to_stored_credentials(creds);
        if profile.xtool_v2_credentials.as_ref() != Some(&stored) {
            profile.xtool_v2_credentials = Some(stored);
            changed = true;
        }
    }
    if let Some(focus_v) = focus_v_mm.filter(|v| v.is_finite())
        && profile.xtool_v2_focus_v_mm != Some(focus_v)
    {
        profile.xtool_v2_focus_v_mm = Some(focus_v);
        changed = true;
    }
    if changed {
        crate::persist::save_settings(&settings).map_err(|error| {
            ServiceError::persistence(format!("Failed to persist xTool V2 profile state: {error}"))
        })?;
    }
    Ok(())
}

fn finish_xtool_v2_network_connection(
    ctx: &ServiceContext,
    host: String,
    port: u16,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.clone(),
        port,
    };
    let device_identity = network_device_identity(&host, port);
    let (model_hint, credentials) = active_xtool_v2_profile_hints(ctx);
    ctx.push_connection_event(
        "identity_probe",
        Some(endpoint.display_name()),
        None,
        Some("Connecting to xTool V2 TLS-WebSocket controller".to_string()),
        None,
    );
    let session =
        XToolV2RuntimeSession::connect(&host, port, model_hint.as_deref(), credentials.as_ref())
            .map_err(|error| {
                if error.contains(crate::xtool_v2_runtime::XTOOL_V2_PAIRING_REQUIRED_TAG) {
                    ServiceError::machine(error)
                } else {
                    ServiceError::machine(format!("xTool V2 connection failed: {error}"))
                }
            })?;
    let _ = save_xtool_v2_profile_metadata(ctx, session.model(), None, None);
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolV2,
        },
        driver: ControllerDriverId::XToolV2,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::XToolV2(Box::new(session)),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

fn finish_aliencell_wifi_network_connection(
    ctx: &ServiceContext,
    host: String,
    port: u16,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.clone(),
        port,
    };
    let device_identity = network_device_identity(&host, port);
    ctx.push_connection_event(
        "identity_probe",
        Some(endpoint.display_name()),
        None,
        Some("Connecting to Aliencell Wi-Fi controller (ZMTP 3.1)".to_string()),
        None,
    );
    let session = AliencellRuntimeSession::connect(&host, port).map_err(|error| {
        ServiceError::machine(format!("Aliencell Wi-Fi connection failed: {error}"))
    })?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::AliencellWifi,
        },
        driver: ControllerDriverId::AliencellWifi,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: true,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::AliencellWifi(Box::new(session)),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

/// Pair with an xTool V2 controller using its physical button press, persist
/// the returned credentials on the active profile (local-only, never exported),
/// and register the live connected session.
pub fn pair_xtool_v2(
    ctx: &ServiceContext,
    host: String,
    port: u16,
) -> ServiceResult<ControllerConnectionResult> {
    let host = host.trim().to_string();
    if host.is_empty() {
        return Err(ServiceError::invalid_input("Network host cannot be empty"));
    }
    if port == 0 {
        return Err(ServiceError::invalid_input(
            "Network port must be between 1 and 65535",
        ));
    }
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    clear_pending_controller_connection(ctx)?;
    let (model_hint, _) = active_xtool_v2_profile_hints(ctx);
    let cancel_flag = std::sync::atomic::AtomicBool::new(false);
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.clone(),
        port,
    };
    let device_identity = network_device_identity(&host, port);
    ctx.push_connection_event(
        "xtool_v2_pairing",
        Some(endpoint.display_name()),
        None,
        Some("Waiting for physical button press to pair xTool V2 controller".to_string()),
        None,
    );
    let (session, creds) = XToolV2RuntimeSession::pair(
        &host,
        port,
        model_hint.as_deref(),
        XTOOL_V2_PAIRING_TIMEOUT,
        &cancel_flag,
    )
    .map_err(|error| ServiceError::machine(format!("xTool V2 pairing failed: {error}")))?;
    save_xtool_v2_profile_metadata(ctx, session.model(), Some(&creds), None)?;
    let detected_identity = session.detected_identity();
    let choice = ResolvedControllerChoice {
        selection: ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolV2,
        },
        driver: ControllerDriverId::XToolV2,
        source: beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
        detected_identity: Some(detected_identity),
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: None,
        requires_experimental_compatibility_handshake: false,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::XToolV2(Box::new(session)),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
        }),
        None,
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

/// Measure material distance / focus height on the connected xTool V2 controller,
/// updating the active profile's stored focus reference and (if a project is open)
/// its `material_height_mm`.
pub fn xtool_v2_measure(
    ctx: &ServiceContext,
    x_mm: Option<f64>,
    y_mm: Option<f64>,
) -> ServiceResult<beambench_xtool::v2::V2MeasureResult> {
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let job_lock = lock_job_unless_macro(ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot measure material thickness while a job is active.",
        ));
    }
    let profile = active_profile(ctx)?;
    let (result, model) = {
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        ensure_no_emergency_stop_since(ctx, estop_generation)?;
        let Some(MachineSessionHandle::XToolV2(session)) = session_lock.as_mut() else {
            return Err(ServiceError::invalid_state(
                "xTool V2 distance measurement requires a connected xTool V2 session",
            ));
        };
        let result = session
            .measure(&profile, x_mm, y_mm)
            .map_err(|error| ServiceError::machine(format!("xTool V2 measure failed: {error}")))?;
        (result, session.model())
    };
    drop(job_lock);
    let _ = save_xtool_v2_profile_metadata(ctx, model, None, result.bed_focus_reference_mm);
    if let Ok(mut proj_guard) = ctx.project.lock()
        && let Some(project) = proj_guard.as_mut()
    {
        project.material_height_mm = Some(result.material_height_mm);
        project.dirty = true;
    }
    ctx.emit_event(
        "machine.xtool_v2.measured",
        serde_json::to_value(result).unwrap_or_default(),
    );
    Ok(result)
}

/// Capture a snapshot from the connected xTool V2 camera over `file_stream` and
/// store it in Beam Bench's active profile camera frame cache for overlay/alignment.
pub fn capture_xtool_v2_camera(
    ctx: &ServiceContext,
    camera_kind: Option<beambench_xtool::v2::V2CameraKind>,
) -> ServiceResult<beambench_common::CameraFrameHandle> {
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let job_lock = lock_job_unless_macro(ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot capture an xTool V2 camera snapshot while a job is active.",
        ));
    }
    let material_thickness_mm = ctx
        .project
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .and_then(|project| project.material_height_mm)
        })
        .unwrap_or(0.0);
    let (outcome, camera_id, model_key) = {
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        ensure_no_emergency_stop_since(ctx, estop_generation)?;
        let Some(MachineSessionHandle::XToolV2(session)) = session_lock.as_mut() else {
            return Err(ServiceError::invalid_state(
                "xTool V2 camera capture requires a connected xTool V2 session",
            ));
        };
        let outcome = session
            .capture_camera_with_outcome(camera_kind, material_thickness_mm)
            .map_err(|error| {
                ServiceError::machine(format!("xTool V2 camera capture failed: {error}"))
            })?;
        let camera_id = session.camera_id_for_kind(outcome.snapshot.kind);
        let model_key = crate::xtool_v2_runtime::v2_model_key(session.model());
        (outcome, camera_id, model_key)
    };
    drop(job_lock);
    if let Some(reason) = &outcome.fallback_reason {
        tracing::warn!(
            camera_id = %camera_id,
            model = model_key,
            turned_180 = outcome.turned_180,
            reason = %reason,
            "xTool V2 camera grid warp fell back to raw photo"
        );
        ctx.emit_event(
            "machine.xtool_v2.camera_warp_fallback",
            serde_json::json!({
                "camera_id": camera_id,
                "model": model_key,
                "turned_180": outcome.turned_180,
                "reason": reason,
            }),
        );
    }
    super::camera::store_xtool_v2_camera_jpeg(ctx, &camera_id, outcome.snapshot.jpeg_bytes)
}

/// String-keyed wrapper for [`capture_xtool_v2_camera`] suitable for IPC commands.
pub fn capture_xtool_v2_camera_by_name(
    ctx: &ServiceContext,
    camera_kind: Option<&str>,
) -> ServiceResult<beambench_common::CameraFrameHandle> {
    let material_thickness_mm = ctx
        .project
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .and_then(|project| project.material_height_mm)
        })
        .unwrap_or(0.0);
    let parsed = match camera_kind.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some("x1_lid") => Some(beambench_xtool::v2::V2CameraKind::x1_lid()),
        Some("x1_head") => Some(beambench_xtool::v2::V2CameraKind::x1_head()),
        Some("p3_lid") => Some(beambench_xtool::v2::V2CameraKind::P3Lid {
            thickness_mm: material_thickness_mm.max(0.0),
        }),
        Some("p2s_overview") => Some(beambench_xtool::v2::V2CameraKind::P2sOverview),
        Some("gs_field") => Some(beambench_xtool::v2::V2CameraKind::GsField { ir_light: false }),
        Some("gs_field_ir") => Some(beambench_xtool::v2::V2CameraKind::GsField { ir_light: true }),
        Some(other) => {
            return Err(ServiceError::invalid_input(format!(
                "Unknown xTool V2 camera kind '{other}'"
            )));
        }
    };
    capture_xtool_v2_camera(ctx, parsed)
}

/// Capture a bed snapshot from the connected Aliencell Wi-Fi controller (`TakePhoto` +
/// dual-camera stitch or single-camera fallback) and store it in Beam Bench's active
/// profile camera frame cache for overlay/alignment.
pub fn capture_aliencell_camera(
    ctx: &ServiceContext,
) -> ServiceResult<beambench_common::CameraFrameHandle> {
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let job_lock = lock_job_unless_macro(ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot capture an Aliencell camera snapshot while a job is active.",
        ));
    }
    let profile = active_profile(ctx)?;
    let (photo, camera_id) = {
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        ensure_no_emergency_stop_since(ctx, estop_generation)?;
        let Some(MachineSessionHandle::AliencellWifi(session)) = session_lock.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Aliencell camera capture requires a connected Aliencell Wi-Fi session",
            ));
        };
        let photo = session
            .capture_camera(profile.bed_width_mm, profile.bed_height_mm)
            .map_err(|error| {
                ServiceError::machine(format!("Aliencell camera capture failed: {error}"))
            })?;
        let camera_id = session.camera_id();
        (photo, camera_id)
    };
    drop(job_lock);
    super::camera::store_aliencell_camera_jpeg(ctx, &camera_id, photo.jpeg_bytes)
}

fn open_grbl_network_for_connection(
    ctx: &ServiceContext,
    host: &str,
    port: u16,
) -> ServiceResult<Box<GrblSession>> {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.to_string(),
        port,
    };
    let display_name = endpoint.display_name();
    ctx.push_endpoint_connection_event(
        "transport_open",
        &endpoint,
        Some("Opening TCP controller transport".to_string()),
        None,
    );
    let transport = TcpLineTransport::new(host, port);
    let mut session = Box::new(GrblSession::new(Box::new(transport)));
    session
        .connect()
        .map_err(|error| ServiceError::machine(error.to_string()))?;

    // Network clients commonly attach long after controller boot, so no
    // startup banner is expected. A fresh real-time status query proves the
    // GRBL sender protocol without resetting or moving the machine.
    let status_count = session.status_report_count();
    ctx.push_connection_event(
        "status_query",
        Some(display_name),
        None,
        Some("Validating the network controller with a GRBL status query".to_string()),
        None,
    );
    session
        .poll_status()
        .map_err(|error| ServiceError::machine(error.to_string()))?;
    let deadline = Instant::now() + NETWORK_STATUS_TIMEOUT;
    let mut next_status_query = Instant::now() + NETWORK_STATUS_RETRY_INTERVAL;
    while session.status_report_count() == status_count && Instant::now() < deadline {
        session
            .poll()
            .map_err(|error| ServiceError::machine(error.to_string()))?;
        if session.status_report_count() == status_count {
            // A Wi-Fi bridge may still be starting when the first query arrives.
            // Retry only the read-only status byte, within the overall deadline.
            let now = Instant::now();
            if now < deadline && now >= next_status_query {
                session
                    .poll_status()
                    .map_err(|error| ServiceError::machine(error.to_string()))?;
                next_status_query = now + NETWORK_STATUS_RETRY_INTERVAL;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if session.status_report_count() == status_count {
        let detail = match session.received_byte_count() {
            Some(0) => "TCP connected, but no response bytes were received",
            Some(_) => {
                "TCP connected and received data, but no recognizable GRBL status reply was found"
            }
            None => "TCP connected, but no recognizable GRBL status reply was found",
        };
        // A machine that answers, but not the way GRBL does, is one Beam
        // Bench has not met. Keep what it said for a bug report.
        let received: Vec<String> = session
            .get_console_log(NETWORK_REPLY_LINES_KEPT)
            .into_iter()
            .rev()
            .filter(|entry| entry.direction == beambench_common::ConsoleDirection::Received)
            .map(|entry| {
                entry
                    .content
                    .chars()
                    .take(NETWORK_REPLY_CHARS_KEPT)
                    .collect()
            })
            .collect();
        ctx.record_support_diagnostic(
            GRBL_NETWORK_LOG,
            "failed",
            json!({
                "no_status_reply": {
                    "port": port,
                    "received_bytes": session.received_byte_count(),
                    "received_lines": received,
                }
            }),
        );
        let _ = session.disconnect();
        return Err(ServiceError::machine(format!(
            "[network_grbl_no_status] The network controller did not return a GRBL status report: {detail}"
        )));
    }
    session
        .begin_validation_from_fresh_status(status_count)
        .map_err(|error| ServiceError::machine(error.to_string()))?;
    check_grbl_connect_state(&mut session, "during the network compatibility handshake")?;

    Ok(session)
}

fn finish_grbl_network_connection_attempt(
    ctx: &ServiceContext,
    host: String,
    port: u16,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let endpoint = ControllerConnectionEndpoint::Tcp {
        host: host.clone(),
        port,
    };
    let mut session = open_grbl_network_for_connection(ctx, &host, port)?;
    ctx.push_connection_event(
        "identity_probe",
        Some(endpoint.display_name()),
        None,
        Some("Sending read-only GRBL-family identity queries".to_string()),
        None,
    );
    let probed = controller_choice::probe_and_resolve_grbl_family_choice(
        &mut session,
        GrblFamilyIdentityProbeConfig::default(),
        &controller_choice::ResolveGrblFamilyProbeChoiceInput {
            selection: selection.clone(),
            device_identity: device_identity.clone(),
            transport_kind: TransportKind::Tcp,
            remembered_override: None,
            decision: None,
        },
    )
    .map_err(|error| ServiceError::machine(error.to_string()))?;
    let pending = PendingControllerConnection {
        attempt_id: uuid::Uuid::new_v4().to_string(),
        endpoint,
        device_identity,
        selection,
        session: PendingControllerSession::Grbl {
            probe: probed.probe,
            session,
        },
        created_at: Instant::now(),
    };
    finish_controller_connection_resolution(ctx, pending, probed.resolution)
}

fn finish_laserpecker_network_connection_attempt(
    ctx: &ServiceContext,
    host: String,
    port: u16,
    selection: ControllerSelection,
    device_identity: DeviceIdentity,
) -> ServiceResult<ControllerConnectionResult> {
    let session = open_grbl_network_for_connection(ctx, &host, port)?;
    finish_laserpecker_grbl_connection_attempt(
        ctx,
        session,
        ControllerConnectionEndpoint::Tcp { host, port },
        selection,
        device_identity,
    )
}

/// Returns the connected session and, for GRBL serial candidates, the baud
/// rate that actually worked (the connect may have fallen back from 115200),
/// so the caller persists the real rate to the profile.
fn connect_from_candidate(
    ctx: &ServiceContext,
    candidate_id: &str,
    record_id: Option<&str>,
) -> ServiceResult<(MachineSessionHandle, Option<u32>)> {
    let candidate = discovery::find_candidate(ctx, candidate_id)?;

    if let Some(reason) = candidate.unsupported_reason.as_deref() {
        let reason = reason.trim();
        return Err(ServiceError::invalid_state(if reason.is_empty() {
            "Controller support is not available for this discovery candidate".to_string()
        } else {
            format!("Controller support is not available: {reason}")
        }));
    }

    match (
        candidate.controller_family,
        candidate.controller_model,
        candidate.transport_kind,
    ) {
        (ControllerFamily::Galvo, ControllerModel::Bsl, TransportKind::UsbPacket) => {
            if let Ok(profile) = active_profile(ctx)
                && let Some(galvo) = &profile.galvo
            {
                super::profiles::validate_bsl_inputs(&galvo.io)?;
            }
            let path = candidate
                .identity
                .usb_path
                .filter(|p| !p.is_empty())
                .ok_or_else(|| ServiceError::invalid_input("Missing BSL USB port path"))?;
            // Kept for a bug report: on a laser Beam Bench has not met, how
            // its board answered is what we need, and its owner cannot say.
            let mut session =
                crate::bsl_runtime::BslStatusSession::connect(path.clone()).map_err(|error| {
                    let error_code = leading_error_code(&error).map(str::to_owned);
                    ctx.record_support_diagnostic(BSL_LOG, "failed", json!({ "connect": error }));
                    ctx.push_usb_connection_event(
                        "bsl_connect_failed",
                        "bsl-usb-04b4:1004".to_owned(),
                        0x04b4,
                        0x1004,
                        None,
                        Some("BSL USB status handshake failed".to_owned()),
                        error_code,
                        Some(error.clone()),
                    );
                    let _ = super::bsl_setup::record_connect_failure_with_id(
                        ctx,
                        Some(&path),
                        &error,
                        record_id,
                    );
                    ServiceError::machine(error)
                })?;
            active_profile_facts(ctx).apply(&mut session);
            if let Ok(profile) = active_profile(ctx) {
                session.read_focus_on_connect(ctx, &profile);
            }
            ctx.record_support_diagnostic(
                BSL_LOG,
                "connected",
                json!({
                    "other_laser": session.other_machine,
                    "lens_maps": session.lens_maps,
                    "can_run_job": session.can_run_job(),
                }),
            );
            Ok((MachineSessionHandle::Bsl(session), None))
        }
        (ControllerFamily::Gcode, ControllerModel::Grbl, TransportKind::Serial) => {
            let (session, actual_baud) = connect_grbl(
                ctx,
                candidate.identity.port_name.clone().ok_or_else(|| {
                    ServiceError::invalid_input("GRBL discovery candidate missing serial port")
                })?,
                115200,
            )?;
            Ok((session, Some(actual_baud)))
        }
        _ => Err(ServiceError::invalid_state(format!(
            "Controller support is not available for {:?} / {:?} / {:?} discovery candidates",
            candidate.controller_family, candidate.controller_model, candidate.transport_kind
        ))),
    }
}

/// What a BSL connection notes for a bug report goes under this name.
pub(crate) const BSL_LOG: &str = "beambench::bsl";

/// Extract a leading `[code]` tag from a structured backend error message.
fn leading_error_code(message: &str) -> Option<&str> {
    let rest = message.trim_start().strip_prefix('[')?;
    let end = rest.find(']')?;
    let code = &rest[..end];
    (!code.is_empty()
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    .then_some(code)
}

#[derive(Default)]
struct BslProfileFacts {
    lens_maps: bool,
    marking_sources_supported: bool,
    other_machine: bool,
}

impl BslProfileFacts {
    fn apply(self, session: &mut crate::bsl_runtime::BslStatusSession) {
        session.lens_maps = self.lens_maps;
        session.marking_sources_supported = self.marking_sources_supported;
        session.other_machine = self.other_machine;
    }
}

fn active_profile_facts(ctx: &ServiceContext) -> BslProfileFacts {
    // Resolve both the lens maps and the sources from the same profile snapshot.
    let Ok(profile) = active_profile(ctx) else {
        return BslProfileFacts::default();
    };
    if !profile.firmware_type.eq_ignore_ascii_case("bsl") {
        return BslProfileFacts::default();
    }
    let galvo = profile.galvo.as_ref();
    BslProfileFacts {
        lens_maps: planning::bsl_area_for_profile(&profile)
            .is_some_and(|area| crate::ops::bsl_calibration::has_lens_maps(&area)),
        marking_sources_supported: crate::bsl_runtime::marking_profile_supported(&profile),
        other_machine: galvo.is_some_and(|galvo| galvo.other_bsl_machine),
    }
}

/// Bring an open connection up to date after the active profile changed,
/// so a laser set up while connected can run jobs without reconnecting.
pub(crate) fn refresh_bsl_session(ctx: &ServiceContext) {
    // Read the profile before taking the connection, never while holding it.
    let facts = active_profile_facts(ctx);
    let Ok(mut handle) = ctx.session.lock() else {
        return;
    };
    if let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() {
        facts.apply(session);
        if session.require_supported_profile().is_err() {
            super::galvo_io::disarm_foot_pedal(ctx);
        }
        session.invalidate_focus();
    }
}

fn serial_device_identity(port_name: &str) -> DeviceIdentity {
    let port = list_available_ports()
        .ok()
        .and_then(|ports| ports.into_iter().find(|port| port.port_name == port_name));
    match port {
        Some(port) => DeviceIdentity {
            display_name: if port.description.trim().is_empty() {
                port_name.to_string()
            } else {
                port.description.clone()
            },
            manufacturer: (!port.manufacturer.trim().is_empty()).then_some(port.manufacturer),
            description: (!port.description.trim().is_empty()).then_some(port.description),
            product: None,
            serial_number: None,
            vendor_id: port.vid,
            product_id: port.pid,
            port_name: Some(port_name.to_string()),
            host: None,
            tcp_port: None,
            udp_port: None,
            usb_path: None,
        },
        None => DeviceIdentity {
            display_name: port_name.to_string(),
            port_name: Some(port_name.to_string()),
            ..DeviceIdentity::default()
        },
    }
}

fn clear_pending_controller_connection(ctx: &ServiceContext) -> ServiceResult<()> {
    let pending = ctx
        .pending_controller_connection
        .lock()
        .map_err(|e| lock_err("pending_controller_connection", e))?
        .take();
    if let Some(mut pending) = pending {
        pending.session.disconnect();
    }
    Ok(())
}

fn register_machine_session(
    ctx: &ServiceContext,
    mut session: MachineSessionHandle,
    event_payload: serde_json::Value,
    baud_rate_for_profile: Option<u32>,
    choice: Option<&ResolvedControllerChoice>,
) -> ServiceResult<SessionState> {
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state(
            "The application is shutting down",
        ));
    }
    // The emulated DSP and galvo sessions are test fixtures: their stop and
    // jog only change local state. They must never stand in for a machine.
    if matches!(
        session,
        MachineSessionHandle::Dsp(_) | MachineSessionHandle::Galvo(_)
    ) {
        return Err(ServiceError::invalid_state(
            "Emulated DSP and galvo sessions are test fixtures and cannot be connected",
        ));
    }
    let profile_sync = match &session {
        MachineSessionHandle::Grbl(grbl) if !grbl.experimental_mode() => {
            sync_active_profile_from_grbl_settings(ctx, grbl.settings(), baud_rate_for_profile)?
        }
        MachineSessionHandle::Grbl(_)
        | MachineSessionHandle::Marlin(_)
        | MachineSessionHandle::Smoothieware(_)
        | MachineSessionHandle::Ruida(_)
        | MachineSessionHandle::Lihuiyu(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_)
        | MachineSessionHandle::AliencellWifi(_)
        | MachineSessionHandle::Dsp(_)
        | MachineSessionHandle::Galvo(_)
        | MachineSessionHandle::Bsl(_) => None,
    };
    if let MachineSessionHandle::Grbl(grbl) = &mut session {
        let jog_mode = active_profile(ctx)
            .map(|profile| profile.grbl_jog_mode)
            .unwrap_or_default();
        grbl.apply_jog_mode(jog_mode);
    }
    let state = session.session_state();
    let family = session.controller_family();
    let model = session.controller_model();
    let driver = session.controller_driver();
    let experimental_mode = session.experimental_mode();
    let product_tier = session.controller_product_tier();
    let evidence_state = session.controller_evidence_state();
    let transport = session.transport_kind();
    let capabilities = session.capabilities();
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    if session_lock.is_some() {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    let controller_info = session.controller_info().unwrap_or_default();
    let firmware = controller_info
        .get("VER")
        .or_else(|| controller_info.get("Banner"));
    ctx.push_connection_event_entry(DiagnosticConnectionEvent {
        ts: chrono::Utc::now().to_rfc3339(),
        stage: "connected".to_owned(),
        port_name: session.port_name(),
        baud_rate: baud_rate_for_profile.filter(|_| transport == TransportKind::Serial),
        transport_kind: serde_json::to_value(transport)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned)),
        message: Some(format!(
            "Controller handshake succeeded: {model:?} via {transport:?}{}",
            firmware
                .map(|version| format!(", firmware: {version}"))
                .unwrap_or_default(),
        )),
        error_code: None,
        vendor_id: None,
        product_id: None,
        usb_driver: None,
        error: None,
    });
    ctx.session_epoch.fetch_add(1, Ordering::AcqRel);
    if matches!(
        session,
        MachineSessionHandle::Jcz(_) | MachineSessionHandle::Bsl(_)
    ) {
        // Re-sample safety inputs even when reconnecting to the same profile.
        let mut io = ctx.galvo_io.lock().map_err(|e| lock_err("galvo_io", e))?;
        io.state_machine.reset();
        io.armed = false;
    }
    if let Ok(mut endpoint) = ctx.xtool_stop_endpoint.lock() {
        *endpoint = match &session {
            MachineSessionHandle::XToolM1(xtool) => {
                let (host, port) = xtool.endpoint();
                Some((host, port, ControllerDriverId::XToolM1))
            }
            MachineSessionHandle::XToolD1(xtool)
                if xtool.transport_kind() == TransportKind::Tcp =>
            {
                let (host, port) = xtool.endpoint();
                Some((host, port, ControllerDriverId::XToolD1))
            }
            _ => None,
        };
    }
    if let Ok(mut stop) = ctx.xtool_d1_serial_stop.lock() {
        *stop = match &session {
            MachineSessionHandle::XToolD1(d1) => d1.serial_stop_handle(),
            _ => None,
        };
    }
    if let Ok(mut stop) = ctx.xtool_v2_stop_flag.lock() {
        *stop = match &session {
            MachineSessionHandle::XToolV2(v2) => Some(v2.stop_flag()),
            _ => None,
        };
    }
    *session_lock = Some(session);
    drop(session_lock);
    // This is reached once per completed serial/TCP connection, including
    // controller-choice continuations. Hydration/status polling never homes.
    home_after_connect(ctx)?;
    let state = ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .as_ref()
        .map_or(state, MachineSessionHandle::session_state);
    ctx.emit_event(
        "machine.connected",
        json!({
            "controller_family": family,
            "controller_model": model,
            "controller_driver": driver,
            "experimental_mode": experimental_mode,
            "product_tier": product_tier,
            "evidence_state": evidence_state,
            "transport_kind": transport,
            "capabilities": capabilities,
            "session_state": state,
            "connection": event_payload,
            "controller_choice": choice,
            "profile_sync": profile_sync,
        }),
    );
    Ok(state)
}

fn home_after_connect(ctx: &ServiceContext) -> ServiceResult<()> {
    let profile = active_profile(ctx)?;
    if !profile.home_on_connect || profile.rotary_enabled {
        return Ok(());
    }
    {
        let session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        match session.as_ref() {
            Some(MachineSessionHandle::Grbl(grbl)) => {
                // A profile's Homing checkbox is not a firmware setting. An explicit
                // opt-in can use OEM firmware that omits $22, but never overrides $22=0.
                if grbl.settings().get(22) == Some(0.0) {
                    ctx.push_connection_event("home_on_connect_skipped", None, None,
                        Some("Home on connect skipped: controller homing is disabled ($22=0). Configure homing in Machine Settings.".to_string()), None);
                    return Ok(());
                }
            }
            Some(MachineSessionHandle::Marlin(_) | MachineSessionHandle::Smoothieware(_)) => {
                if !profile.homing_enabled {
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
    }
    // Reuse all manual Home guards and completion tracking. A failure to home
    // must not turn a successful connection into a misleading connection error.
    if let Err(error) = home(ctx) {
        ctx.push_connection_event(
            "home_on_connect_failed",
            None,
            None,
            None,
            Some(error.message),
        );
    } else {
        ctx.push_connection_event(
            "home_on_connect_started",
            None,
            None,
            Some("Homing requested by this profile's Home on connect setting".to_string()),
            None,
        );
    }
    Ok(())
}

fn validate_resolved_controller_adapter(
    pending: &PendingControllerConnection,
    choice: &ResolvedControllerChoice,
) -> ServiceResult<()> {
    match choice.driver {
        ControllerDriverId::Grbl => match &pending.session {
            PendingControllerSession::Grbl { .. } => Ok(()),
            PendingControllerSession::Marlin { .. } => Err(ServiceError::invalid_state(
                "The resolved GRBL driver does not match the open Marlin session",
            )),
            PendingControllerSession::Smoothieware { .. } => Err(ServiceError::invalid_state(
                "The resolved GRBL driver does not match the open Smoothieware session",
            )),
        },
        ControllerDriverId::LaserPecker => match &pending.session {
            PendingControllerSession::Grbl { .. } => Ok(()),
            PendingControllerSession::Marlin { .. }
            | PendingControllerSession::Smoothieware { .. } => Err(ServiceError::invalid_state(
                "The resolved LaserPecker driver does not match the open session",
            )),
        },
        ControllerDriverId::FluidNc => {
            // A user-directed compatibility override deliberately runs the
            // shared GRBL sender after a fresh status handshake. A named,
            // non-override FluidNC session additionally requires exact `$I`
            // identity evidence owned by the backend probe.
            if !choice.requires_experimental_compatibility_handshake {
                let PendingControllerSession::Grbl { probe, .. } = &pending.session else {
                    return Err(ServiceError::invalid_state(
                        "The resolved FluidNC driver does not match the open session",
                    ));
                };
                match pending.endpoint.transport_kind() {
                    TransportKind::Serial => FluidNcSerialAdapter::new().validate_probe(probe),
                    TransportKind::Tcp => FluidNcNetworkAdapter::new().validate_probe(probe),
                    TransportKind::UsbPacket => unreachable!(
                        "controller-choice endpoints cannot represent USB packet transports"
                    ),
                    TransportKind::Udp => {
                        unreachable!("GRBL-family adapters cannot use UDP controller endpoints")
                    }
                }
                .map_err(|error| {
                    ServiceError::machine(format!("FluidNC adapter validation failed: {error}"))
                })?;
            }
            Ok(())
        }
        ControllerDriverId::GrblHal => {
            // Named grblHAL activation requires the exact firmware identity
            // evidence captured by the backend-owned `$I`/`$I+` probe.
            if !choice.requires_experimental_compatibility_handshake {
                let PendingControllerSession::Grbl { probe, .. } = &pending.session else {
                    return Err(ServiceError::invalid_state(
                        "The resolved grblHAL driver does not match the open session",
                    ));
                };
                match pending.endpoint.transport_kind() {
                    TransportKind::Serial => GrblHalSerialAdapter::new().validate_probe(probe),
                    TransportKind::Tcp => GrblHalNetworkAdapter::new().validate_probe(probe),
                    TransportKind::UsbPacket => unreachable!(
                        "controller-choice endpoints cannot represent USB packet transports"
                    ),
                    TransportKind::Udp => {
                        unreachable!("GRBL-family adapters cannot use UDP controller endpoints")
                    }
                }
                .map_err(|error| {
                    ServiceError::machine(format!("grblHAL adapter validation failed: {error}"))
                })?;
            }
            Ok(())
        }
        ControllerDriverId::Marlin | ControllerDriverId::Snapmaker => match &pending.session {
            PendingControllerSession::Marlin { .. } => Ok(()),
            PendingControllerSession::Grbl { .. } => Err(ServiceError::invalid_state(
                "The resolved Marlin-derived driver does not match the open GRBL session",
            )),
            PendingControllerSession::Smoothieware { .. } => Err(ServiceError::invalid_state(
                "The resolved Marlin-derived driver does not match the open Smoothieware session",
            )),
        },
        ControllerDriverId::Smoothieware => match &pending.session {
            PendingControllerSession::Smoothieware { .. } => Ok(()),
            PendingControllerSession::Grbl { .. } | PendingControllerSession::Marlin { .. } => {
                Err(ServiceError::invalid_state(
                    "The resolved Smoothieware driver does not match the open session",
                ))
            }
        },
        ControllerDriverId::Ruida => Err(ServiceError::invalid_state(
            "The resolved Ruida driver requires a dedicated Ruida session",
        )),
        ControllerDriverId::Lihuiyu => Err(ServiceError::invalid_state(
            "The resolved Lihuiyu driver requires a dedicated CH341 USB session",
        )),
        ControllerDriverId::JczGalvo => Err(ServiceError::invalid_state(
            "The resolved JCZ galvo driver requires a dedicated USB session",
        )),
        ControllerDriverId::XToolD1 | ControllerDriverId::XToolM1 | ControllerDriverId::XToolV2 => {
            Err(ServiceError::invalid_state(
                "The resolved xTool driver requires its dedicated native network session",
            ))
        }
        ControllerDriverId::AliencellWifi => Err(ServiceError::invalid_state(
            "The resolved Aliencell Wi-Fi driver requires its dedicated ZMTP network session",
        )),
        ControllerDriverId::Unknown => Err(ServiceError::invalid_state(
            "The resolved controller driver is not available in this build",
        )),
    }
}

fn finish_controller_connection_resolution(
    ctx: &ServiceContext,
    mut pending: PendingControllerConnection,
    resolution: beambench_common::controller_choice::ControllerChoiceResolution,
) -> ServiceResult<ControllerConnectionResult> {
    match &resolution.outcome {
        ControllerChoiceOutcome::Resolved { choice } => {
            if let Err(error) = validate_resolved_controller_adapter(&pending, choice) {
                pending.session.disconnect();
                return Err(error);
            }
            let endpoint = pending.endpoint.clone();
            let endpoint_name = endpoint.display_name();
            let baud_rate = endpoint.baud_rate();
            let transport_kind = endpoint.transport_kind();
            let handle = match pending.session {
                PendingControllerSession::Grbl { session, .. } => {
                    let query_settings = choice.driver != ControllerDriverId::LaserPecker;
                    let session = finish_grbl_connection(
                        ctx,
                        session,
                        &endpoint_name,
                        baud_rate,
                        true,
                        true,
                        query_settings,
                    )?;
                    MachineSessionHandle::Grbl(GrblRuntimeSession::from_choice_with_transport(
                        *session,
                        choice,
                        transport_kind,
                    ))
                }
                PendingControllerSession::Marlin { mut session, .. } => {
                    match choice.driver {
                        ControllerDriverId::Snapmaker => session.activate_snapmaker(),
                        _ => session.activate(),
                    }
                    .map_err(|error| {
                        ServiceError::machine(format!(
                            "{:?} adapter validation failed: {error}",
                            choice.driver
                        ))
                    })?;
                    ctx.push_connection_event(
                        "ready",
                        Some(endpoint_name.clone()),
                        baud_rate,
                        Some(format!("{:?} session is ready", choice.driver)),
                        None,
                    );
                    MachineSessionHandle::Marlin(MarlinRuntimeSession::from_choice(session, choice))
                }
                PendingControllerSession::Smoothieware { mut session, .. } => {
                    session.activate().map_err(|error| {
                        ServiceError::machine(format!(
                            "Smoothieware adapter validation failed: {error}"
                        ))
                    })?;
                    ctx.push_connection_event(
                        "ready",
                        Some(endpoint_name),
                        baud_rate,
                        Some("Smoothieware session is ready".to_string()),
                        None,
                    );
                    MachineSessionHandle::Smoothieware(SmoothiewareRuntimeSession::from_choice(
                        session, choice,
                    ))
                }
            };
            let state = register_machine_session(
                ctx,
                handle,
                json!({
                    "target": endpoint,
                    "selection": choice.selection,
                }),
                baud_rate,
                Some(choice),
            )?;
            Ok(ControllerConnectionResult::Connected {
                session_state: state,
                endpoint,
                choice: choice.clone(),
            })
        }
        ControllerChoiceOutcome::Cancelled => {
            pending.session.disconnect();
            Ok(ControllerConnectionResult::Cancelled)
        }
        ControllerChoiceOutcome::SelectionRequired
        | ControllerChoiceOutcome::MismatchDecisionRequired { .. }
        | ControllerChoiceOutcome::Blocked { .. } => {
            let attempt_id = pending.attempt_id.clone();
            let endpoint = pending.endpoint.clone();
            let detected_identity = pending.session.detected_identity();
            *ctx.pending_controller_connection
                .lock()
                .map_err(|e| lock_err("pending_controller_connection", e))? = Some(pending);
            Ok(ControllerConnectionResult::Challenge {
                attempt_id,
                endpoint,
                detected_identity,
                resolution: Box::new(resolution),
            })
        }
    }
}

fn continue_auto_detection_after_grbl(
    ctx: &ServiceContext,
    port_name: String,
    baud_rate: u32,
    device_identity: DeviceIdentity,
    grbl_error: Option<ServiceError>,
) -> ServiceResult<ControllerConnectionResult> {
    // Only a completed, inconclusive protocol probe warrants trying another
    // protocol. Opening/reading the transport can fail before any bytes arrive.
    // Preserve that error instead of claiming an unsupported controller replied.
    if let Some(error) = &grbl_error
        && !error.message.contains("[serial_open_no_response]")
        && !error.message.contains("[serial_protocol_unrecognized]")
    {
        return Err(error.clone());
    }
    let grbl_probe_failed = grbl_error.is_some();
    let grbl_port_was_silent = grbl_error
        .as_ref()
        .is_some_and(|error| error.message.contains("[serial_open_no_response]"));
    clear_pending_controller_connection(ctx)?;
    ctx.push_connection_event(
        "protocol_retry",
        Some(port_name.clone()),
        Some(baud_rate),
        Some("GRBL identity was not established; trying Marlin M115".to_string()),
        grbl_error.map(|error| error.to_string()),
    );
    let marlin_bauds = marlin_detection_baud_rates(baud_rate);
    for &candidate_baud in &marlin_bauds {
        ctx.push_connection_event(
            "protocol_probe",
            Some(port_name.clone()),
            Some(candidate_baud),
            Some("Trying the read-only Marlin M115 identity query".to_string()),
            None,
        );
        match finish_marlin_connection_attempt(
            ctx,
            port_name.clone(),
            candidate_baud,
            ControllerSelection::AutoDetect,
            device_identity.clone(),
        ) {
            Ok(ControllerConnectionResult::Challenge { resolution, .. })
                if matches!(
                    resolution.outcome,
                    ControllerChoiceOutcome::SelectionRequired
                ) =>
            {
                clear_pending_controller_connection(ctx)?;
                ctx.push_connection_event(
                    "probe_no_response",
                    Some(port_name.clone()),
                    Some(candidate_baud),
                    Some("No exact Marlin identity was returned".to_string()),
                    None,
                );
            }
            Ok(result) => return Ok(result),
            Err(error) => {
                ctx.push_connection_event(
                    "probe_no_response",
                    Some(port_name.clone()),
                    Some(candidate_baud),
                    Some("Marlin identity probe did not succeed".to_string()),
                    Some(error.to_string()),
                );
            }
        }
    }

    let smoothieware_bauds = smoothieware_detection_baud_rates(baud_rate);
    for &candidate_baud in &smoothieware_bauds {
        ctx.push_connection_event(
            "protocol_probe",
            Some(port_name.clone()),
            Some(candidate_baud),
            Some("Trying Smoothieware firmware and laser configuration probes".to_string()),
            None,
        );
        match finish_smoothieware_connection_attempt(
            ctx,
            port_name.clone(),
            candidate_baud,
            ControllerSelection::AutoDetect,
            device_identity.clone(),
        ) {
            Ok(ControllerConnectionResult::Challenge { resolution, .. })
                if matches!(
                    resolution.outcome,
                    ControllerChoiceOutcome::SelectionRequired
                ) =>
            {
                clear_pending_controller_connection(ctx)?;
                ctx.push_connection_event(
                    "probe_no_response",
                    Some(port_name.clone()),
                    Some(candidate_baud),
                    Some("No exact Smoothieware identity was returned".to_string()),
                    None,
                );
            }
            Ok(result) => return Ok(result),
            Err(error) => {
                ctx.push_connection_event(
                    "probe_no_response",
                    Some(port_name.clone()),
                    Some(candidate_baud),
                    Some("Smoothieware identity probe did not succeed".to_string()),
                    Some(error.to_string()),
                );
            }
        }
    }

    if grbl_probe_failed {
        clear_pending_controller_connection(ctx)?;
        let grbl_bauds = grbl_detection_baud_rates(baud_rate)
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let marlin_bauds = marlin_bauds
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let smoothieware_bauds = smoothieware_bauds
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let error = if grbl_port_was_silent {
            format!(
                "[serial_open_no_response] The serial port opened, but no supported controller replied. GRBL-family baud rates: {grbl_bauds}. Marlin baud rates: {marlin_bauds}. Smoothieware baud rates: {smoothieware_bauds}. Confirm the controller model, power, and selected port."
            )
        } else {
            format!(
                "[serial_protocol_unrecognized] The serial port returned data, but no supported controller protocol was recognized. GRBL-family baud rates: {grbl_bauds}. Marlin baud rates: {marlin_bauds}. Smoothieware baud rates: {smoothieware_bauds}. Confirm the controller model and its documented serial settings."
            )
        };
        ctx.push_connection_event(
            "auto_detect_failed",
            Some(port_name),
            Some(baud_rate),
            None,
            Some(error.clone()),
        );
        return Err(ServiceError::machine(error));
    }

    // GRBL answered but did not provide an exact identity. Reopen that
    // non-resetting session so the user can choose a compatible adapter.
    clear_pending_controller_connection(ctx)?;
    match finish_grbl_connection_attempt(
        ctx,
        port_name.clone(),
        baud_rate,
        ControllerSelection::AutoDetect,
        device_identity,
    ) {
        Ok(result) => Ok(result),
        Err(error) => {
            ctx.push_connection_event(
                "auto_detect_failed",
                Some(port_name),
                Some(baud_rate),
                None,
                Some(error.to_string()),
            );
            Err(error)
        }
    }
}

pub fn begin_controller_connection(
    ctx: &ServiceContext,
    input: BeginControllerConnectionInput,
) -> ServiceResult<ControllerConnectionResult> {
    if input.port_name.trim().is_empty() {
        if matches!(
            input.selection,
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Ruida
            }
        ) {
            return Err(ServiceError::invalid_input(format!(
                "Serial port is required. {RUIDA_USB_WINDOWS_DRIVER_GUIDANCE}"
            )));
        }
        return Err(ServiceError::invalid_input("Serial port is required"));
    }
    if input.baud_rate == 0 {
        return Err(ServiceError::invalid_input(
            "Baud rate must be greater than zero",
        ));
    }
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    clear_pending_controller_connection(ctx)?;
    reset_serial_traffic();
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);

    let port_name = input.port_name;
    let device_identity = serial_device_identity(&port_name);
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolD1
        }
    ) {
        if input.baud_rate != beambench_xtool::D1_SERIAL_BAUD {
            return Err(ServiceError::invalid_input(
                "xTool D1 / D1 Pro USB requires 230400 baud",
            ));
        }
        let session =
            XToolD1RuntimeSession::connect_serial(&port_name).map_err(ServiceError::machine)?;
        let endpoint = ControllerConnectionEndpoint::Serial {
            port_name,
            baud_rate: input.baud_rate,
        };
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::XToolD1,
            },
            driver: ControllerDriverId::XToolD1,
            source:
                beambench_common::controller_choice::ControllerChoiceSource::KnownDriverSelection,
            detected_identity: Some(session.detected_identity()),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let state = register_machine_session(
            ctx,
            MachineSessionHandle::XToolD1(session),
            json!({ "target": endpoint, "device": device_identity, "selection": choice.selection }),
            Some(input.baud_rate),
            Some(&choice),
        )?;
        return Ok(ControllerConnectionResult::Connected {
            session_state: state,
            endpoint,
            choice,
        });
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Ruida
        }
    ) {
        if input.baud_rate != RUIDA_USB_BAUD_RATE {
            return Err(ServiceError::invalid_input(
                "Ruida USB requires 115200 baud",
            ));
        }
        return finish_ruida_usb_connection(ctx, port_name, input.baud_rate, device_identity);
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Lihuiyu
        }
    ) {
        return Err(ServiceError::invalid_input(
            "Lihuiyu M2/M3 Nano uses the Direct USB connection",
        ));
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::JczGalvo
        }
    ) {
        return Err(ServiceError::invalid_input(
            "JCZ galvo uses the Direct USB connection",
        ));
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolM1
        }
    ) {
        return Err(ServiceError::invalid_input(
            "The original xTool M1 uses the Network connection on port 8080",
        ));
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Marlin | ControllerDriverId::Snapmaker
        }
    ) {
        return finish_marlin_connection_attempt(
            ctx,
            port_name,
            input.baud_rate,
            input.selection,
            device_identity,
        );
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Smoothieware
        }
    ) {
        return finish_smoothieware_connection_attempt(
            ctx,
            port_name,
            input.baud_rate,
            input.selection,
            device_identity,
        );
    }
    if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::LaserPecker
        }
    ) {
        return finish_laserpecker_serial_connection_attempt(
            ctx,
            port_name,
            input.baud_rate,
            input.selection,
            device_identity,
        );
    }
    match finish_grbl_connection_attempt(
        ctx,
        port_name.clone(),
        input.baud_rate,
        input.selection.clone(),
        device_identity.clone(),
    ) {
        Ok(ControllerConnectionResult::Challenge { resolution, .. })
            if input.selection == ControllerSelection::AutoDetect
                && matches!(
                    resolution.outcome,
                    ControllerChoiceOutcome::SelectionRequired
                ) =>
        {
            continue_auto_detection_after_grbl(
                ctx,
                port_name,
                input.baud_rate,
                device_identity,
                None,
            )
        }
        Ok(result) => Ok(result),
        Err(grbl_error) if input.selection == ControllerSelection::AutoDetect => {
            continue_auto_detection_after_grbl(
                ctx,
                port_name,
                input.baud_rate,
                device_identity,
                Some(grbl_error),
            )
        }
        Err(error) => Err(error),
    }
}

pub fn connect_serial_manually(
    ctx: &ServiceContext,
    input: ManualSerialConnectionInput,
) -> ServiceResult<ControllerConnectionResult> {
    let transport = RealSerialTransport::with_dtr_override(
        &input.port_name,
        input.baud_rate,
        active_profile_serial_dtr_override(ctx),
        false,
    )
    .with_initial_write_timeout(GRBL_INITIAL_WRITE_TIMEOUT);
    connect_serial_manually_with(ctx, input, transport)
}

/// Connect at exactly the port and speed the user chose, for when the normal
/// connection's detection fails on their adapter.
///
/// Nothing is detected: one opening at one speed, no reset, no speed sweep,
/// no identity or settings queries. What detection would have learned is
/// supplied by explicit choices instead. The controller type is chosen, and
/// the power scale is the active machine profile's maximum S value, which the
/// user must have confirmed. One read-only status query remains: without a
/// fresh status report the stop handling, the status watchdog and the job
/// completion check would all be working blind, and a machine that is moving
/// or firing must not be taken over.
fn connect_serial_manually_with(
    ctx: &ServiceContext,
    input: ManualSerialConnectionInput,
    transport: impl SerialTransport + 'static,
) -> ServiceResult<ControllerConnectionResult> {
    let ManualSerialConnectionInput {
        port_name,
        baud_rate,
        controller: ManualSerialController::Grbl,
        confirmed_s_value_max,
    } = input;
    if port_name.trim().is_empty() {
        return Err(ServiceError::invalid_input("Serial port is required"));
    }
    if baud_rate == 0 {
        return Err(ServiceError::invalid_input(
            "Baud rate must be greater than zero",
        ));
    }
    let profile = {
        let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        settings
            .active_profile_id
            .and_then(|id| settings.machine_profiles.iter().find(|p| p.id == id))
            .cloned()
    }
    .ok_or_else(|| {
        ServiceError::invalid_state("[no_active_machine_profile] No active machine profile")
    })?;
    // The controller's own maximum is not read, so a profile value that is
    // higher than the controller's would run every job at full power.
    if profile.s_value_max != confirmed_s_value_max {
        return Err(ServiceError::invalid_input(format!(
            "[manual_connect_power_scale_unconfirmed] The machine profile \"{}\" sends power as S0 to S{}, but S{confirmed_s_value_max} was confirmed. Check the maximum power value again before connecting.",
            profile.name, profile.s_value_max
        )));
    }

    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    clear_pending_controller_connection(ctx)?;
    reset_serial_traffic();
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);

    let device_identity = serial_device_identity(&port_name);
    ctx.push_connection_event(
        "manual_connect",
        Some(port_name.clone()),
        Some(baud_rate),
        Some(format!(
            "Manual connection: GRBL at {baud_rate} baud, maximum power S{confirmed_s_value_max} from the machine profile, no detection"
        )),
        None,
    );
    let session = match try_grbl_status_handshake(ctx, baud_rate, transport)? {
        GrblStatusAttempt::Connected(session) => session,
        GrblStatusAttempt::NoResponse { .. } => {
            let error = format!(
                "[manual_connect_no_status] {port_name} opened at {baud_rate} baud, but the controller did not send a GRBL status report. Check that the laser is switched on and that {baud_rate} is its speed."
            );
            ctx.push_connection_event(
                "manual_connect_failed",
                Some(port_name),
                Some(baud_rate),
                None,
                Some(error.clone()),
            );
            return Err(ServiceError::machine(error));
        }
    };

    // One fresh status report proved the GRBL protocol. That is what an
    // explicit GRBL selection needs; no identity claim is made.
    let resolution = controller_choice::resolve_controller_choice(
        &controller_choice::ResolveControllerChoiceInput {
            selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            detected_identity: None,
            protocol_compatible: true,
            transport_kind: TransportKind::Serial,
            fingerprint: None,
            remembered_override: None,
            decision: None,
        },
    );
    let ControllerChoiceOutcome::Resolved { choice } = resolution.outcome else {
        let mut session = session;
        let _ = session.disconnect();
        return Err(ServiceError::internal(
            "The manual GRBL selection did not resolve to the GRBL driver",
        ));
    };
    // Skips the `$I` and `$$` queries but keeps the fresh-status check that
    // refuses a machine that is moving or has its output on.
    let session =
        finish_grbl_connection(ctx, session, &port_name, Some(baud_rate), true, true, false)?;
    let endpoint = ControllerConnectionEndpoint::Serial {
        port_name,
        baud_rate,
    };
    let state = register_machine_session(
        ctx,
        MachineSessionHandle::Grbl(GrblRuntimeSession::from_choice_with_transport(
            *session,
            &choice,
            TransportKind::Serial,
        )),
        json!({
            "target": endpoint,
            "device": device_identity,
            "selection": choice.selection,
            "manual": true,
        }),
        Some(baud_rate),
        Some(&choice),
    )?;
    Ok(ControllerConnectionResult::Connected {
        session_state: state,
        endpoint,
        choice,
    })
}

pub fn begin_network_controller_connection(
    ctx: &ServiceContext,
    input: BeginNetworkControllerConnectionInput,
) -> ServiceResult<ControllerConnectionResult> {
    // Network controllers can accept concurrent senders. Extra desktop copies
    // support independently claimed USB devices; the first retains network access.
    if beambench_common::desktop_instance::number() > 1 {
        return Err(ServiceError::invalid_state(
            "Use the first Beam Bench window for network controllers. Connect a separate USB laser in this window.",
        ));
    }
    let mut host = input.host.trim().to_string();
    if host.starts_with('[') && host.ends_with(']') && host.len() > 2 {
        host = host[1..host.len() - 1].to_string();
    }
    if host.is_empty() {
        return Err(ServiceError::invalid_input("Network host is required"));
    }
    if host.chars().any(char::is_control) {
        return Err(ServiceError::invalid_input(
            "Network host cannot contain control characters",
        ));
    }
    if host.len() > 255 {
        return Err(ServiceError::invalid_input(
            "Network host must be 255 bytes or fewer",
        ));
    }
    if input.port == 0 {
        return Err(ServiceError::invalid_input(
            "Network port must be greater than zero",
        ));
    }
    match input.selection {
        ControllerSelection::AutoDetect
        | ControllerSelection::GenericGrblCompatible
        | ControllerSelection::KnownDriver {
            driver:
                ControllerDriverId::Grbl
                | ControllerDriverId::FluidNc
                | ControllerDriverId::GrblHal
                | ControllerDriverId::LaserPecker
                | ControllerDriverId::Ruida
                | ControllerDriverId::XToolD1
                | ControllerDriverId::XToolM1
                | ControllerDriverId::XToolV2
                | ControllerDriverId::AliencellWifi,
        } => {}
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Lihuiyu,
        } => {
            return Err(ServiceError::invalid_input(
                "Lihuiyu M2/M3 Nano uses the Direct USB connection",
            ));
        }
        ControllerSelection::KnownDriver { driver } => {
            return Err(ServiceError::invalid_input(format!(
                "Controller {driver:?} is not available over the Network connection"
            )));
        }
        ControllerSelection::Unknown => {
            return Err(ServiceError::invalid_input(
                "A known Network controller or Auto-detect selection is required",
            ));
        }
    }
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    clear_pending_controller_connection(ctx)?;
    reset_serial_traffic();
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);

    let endpoint = if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Ruida
        }
    ) {
        ControllerConnectionEndpoint::Udp {
            host: host.clone(),
            port: input.port,
        }
    } else {
        ControllerConnectionEndpoint::Tcp {
            host: host.clone(),
            port: input.port,
        }
    };
    ctx.push_endpoint_connection_event("connection_attempt", &endpoint, None, None);
    let result = if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Ruida
        }
    ) {
        finish_ruida_network_connection(ctx, host, input.port)
    } else if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolD1
        }
    ) {
        finish_xtool_d1_network_connection(ctx, host, input.port)
    } else if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolM1
        }
    ) {
        finish_xtool_m1_network_connection(ctx, host, input.port)
    } else if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolV2
        }
    ) {
        finish_xtool_v2_network_connection(ctx, host, input.port)
    } else if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::AliencellWifi
        }
    ) {
        finish_aliencell_wifi_network_connection(ctx, host, input.port)
    } else if matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::LaserPecker
        }
    ) {
        let device_identity = network_device_identity(&host, input.port);
        finish_laserpecker_network_connection_attempt(
            ctx,
            host,
            input.port,
            input.selection,
            device_identity,
        )
    } else {
        let device_identity = network_device_identity(&host, input.port);
        finish_grbl_network_connection_attempt(
            ctx,
            host,
            input.port,
            input.selection,
            device_identity,
        )
    };
    if let Err(error) = &result {
        ctx.push_endpoint_connection_event(
            "connection_failed",
            &endpoint,
            None,
            Some(error.to_string()),
        );
    }
    result
}

pub fn list_lihuiyu_usb_devices() -> ServiceResult<Vec<LihuiyuUsbDeviceInfo>> {
    enumerate_lihuiyu_usb_devices().map_err(|error| {
        ServiceError::machine(format!("Lihuiyu USB device enumeration failed: {error}"))
    })
}

/// Attached JCZ LMC boards. Read-only: no board is opened.
pub fn list_jcz_usb_devices() -> ServiceResult<Vec<JczUsbDeviceInfo>> {
    enumerate_jcz_usb_devices().map_err(|error| {
        ServiceError::machine(format!("JCZ USB device enumeration failed: {error}"))
    })
}

fn begin_jcz_usb_connection(
    ctx: &ServiceContext,
    input: BeginUsbControllerConnectionInput,
) -> ServiceResult<ControllerConnectionResult> {
    let options = input.galvo.clone().ok_or_else(|| {
        ServiceError::invalid_input(
            "Choose the laser source of the galvo machine before connecting",
        )
    })?;
    let galvo = jcz_galvo_settings(&active_profile(ctx)?, &options)?;
    let selector = JczUsbSelector {
        bus_id: input.bus_id,
        device_address: input.device_address,
        port_numbers: input.port_numbers,
    };
    let endpoint_name = selector.to_string();
    ctx.push_usb_connection_event(
        "transport_open",
        endpoint_name.clone(),
        beambench_galvo::jcz::protocol::USB_VENDOR_ID,
        beambench_galvo::jcz::protocol::USB_PRODUCT_ID,
        None,
        Some("Opening JCZ LMC USB transport".to_string()),
        None,
        None,
    );
    let io = match NativeJczUsbIo::open(&selector) {
        Ok(io) => io,
        Err(error) => {
            let error_code = match &error {
                JczUsbError::NeedsFirmware(_) => Some("jcz_board_needs_firmware".to_owned()),
                JczUsbError::IncompatibleWindowsDriver { .. } => {
                    Some("jcz_incompatible_windows_driver".to_owned())
                }
                error if error.access_refused() => {
                    Some(crate::ops::usb_access::ACCESS_REFUSED_CODE.to_owned())
                }
                _ => None,
            };
            let detail = match &error_code {
                Some(code) => format!("[{code}] {error}"),
                None => format!("JCZ USB transport failed: {error}"),
            };
            ctx.push_usb_connection_event(
                "open_failed",
                endpoint_name,
                beambench_galvo::jcz::protocol::USB_VENDOR_ID,
                beambench_galvo::jcz::protocol::USB_PRODUCT_ID,
                None,
                None,
                error_code,
                Some(detail.clone()),
            );
            return Err(ServiceError::machine(detail));
        }
    };
    let device = io.device_info().clone();
    ctx.push_usb_connection_event(
        "transport_opened",
        device.stable_id(),
        device.vendor_id,
        device.product_id,
        device.driver.clone(),
        Some("Claimed JCZ LMC USB interface".to_owned()),
        None,
        None,
    );
    finish_jcz_usb_connection(ctx, io, device, galvo, &options)
}

pub fn begin_usb_controller_connection(
    ctx: &ServiceContext,
    input: BeginUsbControllerConnectionInput,
) -> ServiceResult<ControllerConnectionResult> {
    if input.bus_id.trim().is_empty() {
        return Err(ServiceError::invalid_input("USB bus ID is required"));
    }
    let galvo_selected = match &input.selection {
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Lihuiyu,
        } => false,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::JczGalvo,
        } => true,
        _ => {
            return Err(ServiceError::invalid_input(
                "The USB connection supports Lihuiyu M2/M3 Nano and JCZ galvo",
            ));
        }
    };
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    clear_pending_controller_connection(ctx)?;
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);

    if galvo_selected {
        return begin_jcz_usb_connection(ctx, input);
    }
    let selector = LihuiyuUsbSelector {
        bus_id: input.bus_id,
        device_address: input.device_address,
        port_numbers: input.port_numbers,
    };
    let endpoint_name = selector.to_string();
    ctx.push_usb_connection_event(
        "transport_open",
        endpoint_name.clone(),
        USB_VENDOR_ID,
        USB_PRODUCT_ID,
        None,
        Some("Opening Lihuiyu CH341 USB transport".to_string()),
        None,
        None,
    );
    let io = match NativeLihuiyuUsbIo::open(&selector) {
        Ok(io) => io,
        Err(error) => {
            let (error_code, usb_driver) = match &error {
                LihuiyuUsbError::IncompatibleWindowsDriver { driver, .. } => (
                    Some("lihuiyu_incompatible_windows_driver".to_owned()),
                    Some(driver.clone()),
                ),
                error if error.access_refused() => (
                    Some(crate::ops::usb_access::ACCESS_REFUSED_CODE.to_owned()),
                    None,
                ),
                _ => (None, None),
            };
            let detail = match &error_code {
                Some(code) => format!("[{code}] {error}"),
                None => format!("Lihuiyu USB transport failed: {error}"),
            };
            ctx.push_usb_connection_event(
                "open_failed",
                endpoint_name,
                USB_VENDOR_ID,
                USB_PRODUCT_ID,
                usb_driver,
                None,
                error_code,
                Some(detail.clone()),
            );
            return Err(ServiceError::machine(detail));
        }
    };
    let device = io.device_info().clone();
    ctx.push_usb_connection_event(
        "transport_opened",
        device.stable_id(),
        device.vendor_id,
        device.product_id,
        device.driver.clone(),
        Some("Claimed Lihuiyu CH341 USB interface".to_owned()),
        None,
        None,
    );
    finish_lihuiyu_usb_connection(ctx, io, device)
}

pub fn continue_controller_connection(
    ctx: &ServiceContext,
    input: ContinueControllerConnectionInput,
) -> ServiceResult<ControllerConnectionResult> {
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    let mut pending_guard = ctx
        .pending_controller_connection
        .lock()
        .map_err(|e| lock_err("pending_controller_connection", e))?;
    let Some(mut pending) = pending_guard.take() else {
        return Err(ServiceError::invalid_state(
            "No controller connection decision is pending",
        ));
    };
    if pending.attempt_id != input.attempt_id {
        *pending_guard = Some(pending);
        return Err(ServiceError::invalid_input(
            "Controller connection challenge token does not match",
        ));
    }
    drop(pending_guard);
    if pending.created_at.elapsed() > CONTROLLER_CONNECTION_CHALLENGE_TTL {
        pending.session.disconnect();
        return Err(ServiceError::invalid_state(
            "Controller connection decision expired; connect again",
        ));
    }
    let selected_protocol = protocol_for_selection(&input.selection);
    let pending_protocol = protocol_for_pending(&pending.session);
    let laserpecker_selected = matches!(
        input.selection,
        ControllerSelection::KnownDriver {
            driver: ControllerDriverId::LaserPecker
        }
    );
    if input.decision != Some(ControllerMismatchDecision::Cancel)
        && (selected_protocol.is_some_and(|selected| selected != pending_protocol)
            || laserpecker_selected)
        && let ControllerConnectionEndpoint::Serial {
            port_name,
            baud_rate,
        } = pending.endpoint.clone()
    {
        let device_identity = pending.device_identity.clone();
        pending.session.disconnect();
        ctx.push_connection_event(
            "protocol_switch",
            Some(port_name.clone()),
            Some(baud_rate),
            Some("Reopening the connection with the selected controller protocol".to_string()),
            None,
        );
        return match selected_protocol.expect("protocol mismatch requires an explicit selection") {
            SerialControllerProtocol::Grbl => {
                if laserpecker_selected {
                    finish_laserpecker_serial_connection_attempt(
                        ctx,
                        port_name,
                        baud_rate,
                        input.selection,
                        device_identity,
                    )
                } else {
                    finish_grbl_connection_attempt(
                        ctx,
                        port_name,
                        baud_rate,
                        input.selection,
                        device_identity,
                    )
                }
            }
            SerialControllerProtocol::Marlin => finish_marlin_connection_attempt(
                ctx,
                port_name,
                baud_rate,
                input.selection,
                device_identity,
            ),
            SerialControllerProtocol::Smoothieware => finish_smoothieware_connection_attempt(
                ctx,
                port_name,
                baud_rate,
                input.selection,
                device_identity,
            ),
        };
    }
    pending.selection = input.selection.clone();
    let resolution = match &pending.session {
        PendingControllerSession::Grbl { probe, .. } => {
            controller_choice::resolve_grbl_family_probe_choice(
                &controller_choice::ResolveGrblFamilyProbeChoiceInput {
                    selection: input.selection,
                    device_identity: pending.device_identity.clone(),
                    transport_kind: pending.endpoint.transport_kind(),
                    remembered_override: None,
                    decision: input.decision,
                },
                probe.clone(),
            )
            .resolution
        }
        PendingControllerSession::Marlin { probe, .. } => {
            controller_choice::resolve_marlin_probe_choice(
                &controller_choice::ResolveMarlinProbeChoiceInput {
                    selection: input.selection,
                    device_identity: pending.device_identity.clone(),
                    remembered_override: None,
                    decision: input.decision,
                },
                probe.clone(),
            )
            .resolution
        }
        PendingControllerSession::Smoothieware { probe, .. } => {
            controller_choice::resolve_smoothieware_probe_choice(
                &controller_choice::ResolveSmoothiewareProbeChoiceInput {
                    selection: input.selection,
                    device_identity: pending.device_identity.clone(),
                    remembered_override: None,
                    decision: input.decision,
                },
                probe.clone(),
            )
            .resolution
        }
    };
    finish_controller_connection_resolution(ctx, pending, resolution)
}

/// Close a still-pending desktop controller challenge after its bounded
/// lifetime. A resolved, cancelled, replaced, or newer attempt is untouched.
pub fn expire_controller_connection(ctx: &ServiceContext, attempt_id: &str) -> ServiceResult<bool> {
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    let mut pending_guard = ctx
        .pending_controller_connection
        .lock()
        .map_err(|e| lock_err("pending_controller_connection", e))?;
    let should_expire = pending_guard.as_ref().is_some_and(|pending| {
        pending.attempt_id == attempt_id
            && pending.created_at.elapsed() >= CONTROLLER_CONNECTION_CHALLENGE_TTL
    });
    if !should_expire {
        return Ok(false);
    }
    let pending = pending_guard.take();
    drop(pending_guard);
    if let Some(mut pending) = pending {
        pending.session.disconnect();
        ctx.push_connection_event(
            "controller_choice_expired",
            Some(pending.endpoint.display_name()),
            pending.endpoint.baud_rate(),
            Some("Controller connection choice expired".to_string()),
            None,
        );
    }
    Ok(true)
}

fn runtime_summary(
    session: Option<&MachineSessionHandle>,
    job_progress: Option<JobProgress>,
    machine_coordinates_valid: bool,
) -> MachineRuntimeState {
    match session {
        Some(session) => MachineRuntimeState {
            controller_family: Some(session.controller_family()),
            controller_model: Some(session.controller_model()),
            controller_driver: session.controller_driver(),
            controller_selection: session.controller_selection(),
            detected_controller_identity: session.detected_controller_identity(),
            experimental_mode: session.experimental_mode(),
            product_tier: session.controller_product_tier(),
            evidence_state: session.controller_evidence_state(),
            transport_kind: Some(session.transport_kind()),
            capabilities: Some(session.capabilities()),
            session_state: session.session_state(),
            machine_status: Some(session.machine_status()),
            machine_coordinates_valid,
            controller_info: session.controller_info(),
            controller_settings: session.controller_settings(),
            job_active: job_progress.is_some(),
            job_progress,
            job_tick_error: None,
        },
        None => MachineRuntimeState {
            controller_family: None,
            controller_model: None,
            controller_driver: None,
            controller_selection: None,
            detected_controller_identity: None,
            experimental_mode: false,
            product_tier: None,
            evidence_state: None,
            transport_kind: None,
            capabilities: None,
            session_state: SessionState::Disconnected,
            machine_status: None,
            machine_coordinates_valid: false,
            controller_info: None,
            controller_settings: None,
            job_active: false,
            job_progress: None,
            job_tick_error: None,
        },
    }
}

pub fn list_serial_ports_op() -> ServiceResult<Vec<PortInfo>> {
    list_available_ports().map_err(|e| ServiceError::machine(e.to_string()))
}

fn refresh_idle_session_once(session: &mut MachineSessionHandle) -> ServiceResult<()> {
    session
        .poll()
        .map_err(|error| ServiceError::machine(format!("Controller polling failed: {error}")))?;
    recover_ready_if_idle_after_validation(session)?;
    session.query_status().map_err(|error| {
        ServiceError::machine(format!("Controller status query failed: {error}"))
    })?;
    Ok(())
}

/// Refresh an idle controller and perform a short automatic recheck before
/// declaring the connection lost. Immediate transport errors get one retry;
/// a GRBL controller that accepts writes but has stopped answering gets three
/// bounded status rechecks. Jobs use their stricter streamer error path.
fn refresh_idle_session_health_with_timeout(
    session: &mut MachineSessionHandle,
    response_timeout: Duration,
) -> ServiceResult<()> {
    if matches!(session, MachineSessionHandle::Grbl(grbl) if grbl.is_homing()) {
        // Stock GRBL may ignore real-time status queries throughout `$H` and
        // only acknowledge the command after the cycle finishes. Poll the
        // transport, but do not apply the much shorter idle-response watchdog
        // while homing is legitimately silent.
        if let Err(first_error) = session.poll() {
            std::thread::sleep(IDLE_HEALTH_RECHECK_INTERVAL);
            session.poll().map_err(|recheck_error| {
                ServiceError::machine(format!(
                    "[controller_connection_lost] Controller polling failed during homing and the automatic recheck also failed. Initial error: {first_error}. Recheck error: {recheck_error}"
                ))
            })?;
        }
        if let MachineSessionHandle::Grbl(grbl) = session
            && grbl.is_homing()
        {
            if grbl
                .homing_elapsed()
                .is_some_and(|elapsed| elapsed > HOMING_STATUS_RESPONSE_TIMEOUT)
            {
                return Err(ServiceError::machine(
                    "[controller_connection_lost] The controller did not finish or report an alarm within ten minutes of starting homing.",
                ));
            }
            grbl.poll_status().map_err(|error| {
                ServiceError::machine(format!(
                    "Controller status query failed during homing: {error}"
                ))
            })?;
        }
        return Ok(());
    }

    if let Err(first_error) = refresh_idle_session_once(session) {
        std::thread::sleep(IDLE_HEALTH_RECHECK_INTERVAL);
        return refresh_idle_session_once(session).map_err(|recheck_error| {
            ServiceError::machine(format!(
                "[controller_connection_lost] Controller communication failed and the automatic recheck also failed. Initial error: {first_error}. Recheck error: {recheck_error}"
            ))
        });
    }

    let Some(age) = session.status_response_wait_age() else {
        return Ok(());
    };
    if age <= response_timeout {
        return Ok(());
    }

    let status_report_count = session.status_report_count();
    for _ in 0..IDLE_HEALTH_RECHECK_ATTEMPTS {
        std::thread::sleep(IDLE_HEALTH_RECHECK_INTERVAL);
        refresh_idle_session_once(session).map_err(|error| {
            ServiceError::machine(format!(
                "[controller_connection_lost] Controller stopped responding during an automatic health recheck: {error}"
            ))
        })?;
        if session.status_report_count() > status_report_count {
            return Ok(());
        }
    }

    Err(ServiceError::machine(
        "[controller_connection_lost] The controller did not answer routine status checks or three automatic rechecks. Beam Bench disconnected it; reconnect the controller before continuing.",
    ))
}

/// A controller connection found dead by a routine check while no job of
/// ours was running.
#[derive(Debug)]
struct IdleConnectionLoss {
    error: ServiceError,
    /// The machine reported motion or output before the connection failed.
    machine_was_busy: bool,
}

/// Whether the machine reports motion or output although no job of ours is
/// running: work started at the machine or by another program, homing, a jog,
/// or a command typed in the console.
fn machine_busy_without_a_job(session: &MachineSessionHandle) -> bool {
    // An xTool V2 may still hold a job from an upload that ended badly.
    if matches!(session, MachineSessionHandle::XToolV2(v2) if v2.has_active_output()) {
        return true;
    }
    match session.machine_status().run_state {
        MachineRunState::Run
        | MachineRunState::Jog
        | MachineRunState::Home
        | MachineRunState::Hold => true,
        // The xTool D1 reports an alarm while it cannot tell what the machine
        // is doing. Other controllers in alarm have halted.
        MachineRunState::Alarm => matches!(session, MachineSessionHandle::XToolD1(_)),
        _ => false,
    }
}

fn refresh_idle_session_health(
    session: &mut MachineSessionHandle,
) -> Result<(), IdleConnectionLoss> {
    // A job can start after the caller's job tick but before it locks the
    // session. Recheck under that lock so only the streamer consumes its replies.
    if let MachineSessionHandle::Grbl(grbl) = session
        && matches!(
            grbl.session_state(),
            SessionState::Running | SessionState::Paused
        )
    {
        return Ok(());
    }
    // Read before the check: a failed check can itself change the reported state.
    let machine_was_busy = machine_busy_without_a_job(session);
    refresh_idle_session_health_with_timeout(session, IDLE_STATUS_RESPONSE_TIMEOUT).map_err(
        |error| IdleConnectionLoss {
            error,
            machine_was_busy,
        },
    )
}

fn handle_idle_connection_loss(ctx: &ServiceContext, loss: &IdleConnectionLoss) {
    let message = loss.error.to_string();
    // No job was running, but the machine may still have been moving or
    // firing: work started at the machine, a jog, or a test fire.
    let machine_was_active = loss.machine_was_busy
        || ctx.active_jog.load(Ordering::Acquire)
        || ctx
            .active_laser_fire
            .lock()
            .is_ok_and(|fire| fire.is_some());
    let stop_error = drop_stale_machine_session_reporting(ctx);
    // With the machine idle a failed stop carries no risk and is not worth an
    // alarm: an unplugged cable fails it every time. With the machine active
    // it means the machine may still be running.
    let stop_warning = stop_error.filter(|_| machine_was_active).map(|error| {
        format!(
            "[emergency_stop_unconfirmed] The connection was lost while the machine was working and Beam Bench could not confirm it stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
        )
    });
    ctx.push_error(message.clone());
    ctx.emit_event(
        "machine.disconnected",
        json!({
            "reason": "controller_connection_lost",
            "message": message,
            "stop_warning": stop_warning,
        }),
    );
}

/// A finished homing cycle makes the GRBL machine position trusted; an alarm
/// that may have lost the position takes that trust away again.
fn update_grbl_position_trust(ctx: &ServiceContext, session: &mut MachineSessionHandle) {
    let MachineSessionHandle::Grbl(grbl) = session else {
        return;
    };
    if grbl.take_homing_completed() {
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        ctx.emit_event("machine.homed", json!({}));
    }
    distrust_position_after_grbl_alarm(ctx, grbl);
}

/// After a hard limit or a reset during motion, GRBL's step position may no
/// longer match the machine. Unlocking (`$X`) ends the alarm but not that
/// doubt: only a new homing cycle makes the position trusted again. Alarms
/// that keep the position, such as a soft limit, change nothing.
fn distrust_position_after_grbl_alarm(ctx: &ServiceContext, grbl: &mut GrblRuntimeSession) {
    if grbl.take_position_lost() {
        ctx.machine_coordinates_valid
            .store(false, Ordering::Release);
    }
}

pub fn runtime_state(ctx: &ServiceContext) -> ServiceResult<MachineRuntimeState> {
    let (job_progress, job_busy, job_tick_error) = match read_job_status(ctx) {
        Ok(read) => (read.progress, read.busy, None),
        Err(e) => {
            tracing::warn!(error = %e, "tick_job failed");
            (None, false, Some(e.to_string()))
        }
    };
    let active_job = job_busy || job_is_active(job_progress.as_ref());
    let mut session_guard = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    if !active_job && let Some(session) = session_guard.as_mut() {
        // Read pending data (including response from previous `?` query).
        if let Err(loss) = refresh_idle_session_health(session) {
            drop(session_guard);
            handle_idle_connection_loss(ctx, &loss);
            return Ok(runtime_summary(None, None, false));
        }
        update_grbl_position_trust(ctx, session);
    }
    let machine_coordinates_valid = ctx.machine_coordinates_valid.load(Ordering::Acquire);
    let mut state = runtime_summary(
        session_guard.as_ref(),
        job_progress,
        machine_coordinates_valid,
    );
    state.job_tick_error = job_tick_error;
    let run_state = state.machine_status.as_ref().map(|status| status.run_state);
    drop(session_guard);
    if run_state.is_some_and(|state| state != MachineRunState::Idle) {
        let _ = force_laser_fire_stop(ctx, "run_state_change");
    }
    Ok(state)
}

fn clear_relative_frame_confirmation(ctx: &ServiceContext) -> ServiceResult<()> {
    *ctx.relative_frame_confirmation
        .lock()
        .map_err(|e| lock_err("relative_frame_confirmation", e))? = None;
    *ctx.pending_relative_frame_confirmation
        .lock()
        .map_err(|e| lock_err("pending_relative_frame_confirmation", e))? = None;
    Ok(())
}

pub fn connect_machine(
    ctx: &ServiceContext,
    input: ConnectMachineInput,
) -> ServiceResult<SessionState> {
    connect_machine_with_record_id(ctx, input, None)
}

pub fn connect_machine_with_record_id(
    ctx: &ServiceContext,
    input: ConnectMachineInput,
    record_id: Option<&str>,
) -> ServiceResult<SessionState> {
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    if ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(
            "Already connected. Disconnect first.",
        ));
    }
    clear_pending_controller_connection(ctx)?;
    reset_serial_traffic();
    clear_relative_frame_confirmation(ctx)?;
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);

    let (session, event_payload, baud_rate_for_profile) = match input.target.clone() {
        MachineConnectionTarget::GrblSerial {
            port_name,
            baud_rate,
        } => {
            // The connect may have succeeded at a fallback baud rate; the
            // working rate is what gets persisted to the profile.
            let (session, actual_baud) = connect_grbl(ctx, port_name.clone(), baud_rate)?;
            (
                session,
                json!({
                    "target": { "type": "grbl_serial", "port_name": port_name, "baud_rate": actual_baud },
                }),
                Some(actual_baud),
            )
        }
        MachineConnectionTarget::DiscoveryCandidate { candidate_id } => {
            let candidate = discovery::find_candidate(ctx, &candidate_id)?;
            let (session, baud_rate_for_profile) =
                connect_from_candidate(ctx, &candidate_id, record_id)?;
            (
                session,
                json!({
                    "target": { "type": "discovery_candidate", "candidate_id": candidate_id },
                    "candidate": candidate,
                }),
                baud_rate_for_profile,
            )
        }
    };

    register_machine_session(ctx, session, event_payload, baud_rate_for_profile, None)
}

pub fn disconnect_machine(ctx: &ServiceContext) -> ServiceResult<()> {
    // A crash elsewhere must not leave the machine unstoppable.
    ctx.recover_machine_locks();
    super::galvo_io::disarm_foot_pedal(ctx);
    interrupt_d1_serial(ctx);
    interrupt_xtool_v2(ctx);
    let _connection_gate = ctx
        .controller_connection_gate
        .lock()
        .map_err(|e| lock_err("controller_connection_gate", e))?;
    // A failed M5 must not be silently dropped: fall back to a controller
    // reset below, and clear the fire state either way once disconnected.
    let fire_stop_failed = force_laser_fire_stop(ctx, "disconnect").is_err();
    clear_pending_controller_connection(ctx)?;
    clear_relative_frame_confirmation(ctx)?;
    let mut disconnect_warning: Option<String> = None;
    // Hold the job lock for the whole disconnect (job before session lock
    // order). Releasing it between clearing the session and the job let a
    // status tick see a job with no session and report a spurious failure.
    // A running macro is ended here, not waited for: it can take minutes.
    let (mut job_lock, macro_interrupted) = lock_job_interrupting_macro(ctx)?;
    let job_active = job_lock.is_some();
    {
        // Another hold could start between the initial stop and taking the job
        // lock. Include it in the disconnect reset, in job -> fire -> session order.
        let mut fire = ctx
            .active_laser_fire
            .lock()
            .map_err(|e| lock_err("active_laser_fire", e))?;
        let reset_fire = fire_stop_failed || fire.is_some();
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        // JCZ disconnect writes the inactive port mask even in recovery,
        // when a separate output write would be refused.
        let is_jcz = matches!(session_lock.as_ref(), Some(MachineSessionHandle::Jcz(_)));
        if !is_jcz
            && let Err(error) = super::galvo_io::clear_done_locked(ctx, &mut session_lock, true)
        {
            disconnect_warning = Some(format!(
                "Could not confirm completion output reset. Check the external equipment. {}",
                error.message
            ));
        }
        // Closing the port does not stop a streaming controller: commands it
        // already buffered keep running, possibly with the laser on. Stop it
        // first. An unconfirmed stop still releases the session, with the same
        // physical-stop guidance as Emergency Stop. (Ruida and Lihuiyu stop
        // inside their own disconnect; the xTool M1 runs its uploaded file
        // standalone.)
        let stop_result = match session_lock.as_mut() {
            Some(MachineSessionHandle::Grbl(grbl))
                if job_active
                    || macro_interrupted
                    || ctx.active_jog.load(Ordering::Acquire)
                    // A failed continuation can end the gesture before the
                    // outstanding move has stopped.
                    || grbl.last_status().run_state == MachineRunState::Jog
                    || reset_fire =>
            {
                Some(send_grbl_emergency_stop(grbl))
            }
            Some(
                session @ (MachineSessionHandle::Marlin(_) | MachineSessionHandle::Smoothieware(_)),
            ) if job_active || reset_fire => Some(stop_session_output(session)),
            _ => None,
        };
        if job_active
            && matches!(
                session_lock.as_ref(),
                Some(MachineSessionHandle::XToolM1(_))
            )
        {
            // The M1 runs its uploaded file standalone; disconnecting does not
            // and cannot stop it.
            disconnect_warning = Some(
                "The xTool M1 keeps running its job after Beam Bench disconnects. Use the machine's button to stop it, or reconnect and stop it."
                    .to_string(),
            );
        }
        // The xTool D1 and V2 are stopped by their own disconnect below. When
        // one was working, a stop that fails there means it may still be working.
        let xtool_was_working = matches!(
            session_lock.as_ref(),
            Some(session @ (MachineSessionHandle::XToolD1(_) | MachineSessionHandle::XToolV2(_)))
                if job_active || machine_busy_without_a_job(session)
        );
        if let Some(Err(error)) = stop_result {
            disconnect_warning = Some(format!(
                "[emergency_stop_unconfirmed] Beam Bench disconnected during an active job but could not confirm the machine stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
            ));
        }
        fire.take();
        retain_frame_stop_diagnostic(
            ctx,
            "frame_disconnected",
            job_lock.as_ref(),
            session_lock.as_ref(),
            disconnect_warning.clone(),
        );
        let mut reset_confirmed = false;
        if let Some(ref mut session) = *session_lock {
            // Disconnect must always release the session: the phases where the
            // controller refuses a software stop (recovery, unowned activity,
            // power fault) are exactly the ones whose remedy is reconnecting.
            // Surface the failed stop as a warning instead of trapping the
            // user with an undroppable session.
            let result = session.disconnect();
            reset_confirmed = is_jcz && result.is_ok();
            if let Err(error) = result
                && disconnect_warning.is_none()
            {
                disconnect_warning = Some(if xtool_was_working {
                    format!(
                        "[emergency_stop_unconfirmed] Beam Bench disconnected while the machine was working but could not confirm it stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
                    )
                } else {
                    error
                });
            }
        }
        super::galvo_io::finish_done_tracking(ctx, reset_confirmed);
        *session_lock = None;
    }
    if let Ok(mut endpoint) = ctx.xtool_stop_endpoint.lock() {
        *endpoint = None;
    }
    if let Ok(mut stop) = ctx.xtool_d1_serial_stop.lock() {
        *stop = None;
    }
    if let Ok(mut stop) = ctx.xtool_v2_stop_flag.lock() {
        *stop = None;
    }
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);
    *job_lock = None;
    clear_job_resources(ctx);
    drop(job_lock);
    remember_job_progress(ctx, None)?;
    ctx.emit_event(
        "machine.disconnected",
        json!({ "stop_warning": disconnect_warning }),
    );
    Ok(())
}

pub fn machine_status(ctx: &ServiceContext) -> ServiceResult<MachineStatus> {
    let job = read_job_status(ctx)?;
    let active_job = job.busy || job_is_active(job.progress.as_ref());
    let fire_active = ctx
        .active_laser_fire
        .lock()
        .is_ok_and(|fire| fire.is_some());
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if !active_job {
        if let Err(loss) = refresh_idle_session_health(session) {
            drop(session_lock);
            handle_idle_connection_loss(ctx, &loss);
            return Err(loss.error);
        }
        if !fire_active {
            match session {
                MachineSessionHandle::Marlin(marlin)
                    if marlin.session_state() == SessionState::Ready =>
                {
                    marlin
                        .refresh_position_with_timeout(Duration::from_secs(1))
                        .map_err(ServiceError::machine)?;
                }
                MachineSessionHandle::Smoothieware(smooth)
                    if smooth.session_state() == SessionState::Ready =>
                {
                    smooth
                        .refresh_position_with_timeout(Duration::from_secs(1))
                        .map_err(ServiceError::machine)?;
                }
                _ => {}
            }
        }
        update_grbl_position_trust(ctx, session);
    }
    let status = session.machine_status();
    drop(session_lock);
    if status.run_state != MachineRunState::Idle {
        let _ = force_laser_fire_stop(ctx, "run_state_change");
    }
    Ok(status)
}

pub fn machine_coordinates_valid(ctx: &ServiceContext) -> bool {
    ctx.machine_coordinates_valid.load(Ordering::Acquire)
}

pub fn session_state(ctx: &ServiceContext) -> ServiceResult<SessionState> {
    let job = read_job_status(ctx)?;
    let active_job = job.busy || job_is_active(job.progress.as_ref());
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    match &mut *session_lock {
        Some(session) => {
            if !active_job {
                if let Err(loss) = refresh_idle_session_health(session) {
                    drop(session_lock);
                    handle_idle_connection_loss(ctx, &loss);
                    return Ok(SessionState::Disconnected);
                }
                update_grbl_position_trust(ctx, session);
            }
            Ok(session.session_state())
        }
        None => Ok(SessionState::Disconnected),
    }
}

pub fn home(ctx: &ServiceContext) -> ServiceResult<()> {
    // Keep the job lock through dispatch, as Start and Frame do, so a job
    // cannot begin between the eligibility check and the homing command.
    let job_lock = lock_job_unless_macro(ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot home while a job is active. Cancel the job or wait for it to finish.",
        ));
    }
    let profile = active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Homing is disabled while rotary mode is active. Disable rotary mode and reconnect the normal axes before homing.",
        ));
    }
    let _fire_guard = refuse_motion_during_test_fire(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if !session.supports_home() {
        return Err(invalid_capability("Home", session.controller_family()));
    }
    if let MachineSessionHandle::Grbl(grbl) = session {
        // Drain earlier acknowledgements and use the latest state before
        // deciding whether a new homing cycle can start.
        grbl.poll()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        if grbl.settings().get(22) == Some(0.0) {
            return Err(ServiceError::invalid_state(
                "Cannot home because controller homing is disabled ($22=0). Machines without homing switches can use Current Position or User Origin.",
            ));
        }
    }
    // GRBL deliberately starts in Alarm when homing is required. `$H` is
    // allowed there without `$X`; ordinary motion still requires Ready/Idle.
    let grbl_homing_lock = matches!(session, MachineSessionHandle::Grbl(_))
        && session.session_state() == SessionState::Alarm
        && session.machine_status().run_state == MachineRunState::Alarm;
    if !grbl_homing_lock {
        require_idle_ready_for_motion(session, "Home")?;
    }
    let emit_completed = match session {
        MachineSessionHandle::Grbl(session) => {
            ctx.machine_coordinates_valid
                .store(false, Ordering::Release);
            session
                .home()
                .map_err(|e| ServiceError::machine(e.to_string()))?;
            false
        }
        MachineSessionHandle::Marlin(session) => {
            if !profile.homing_enabled {
                return Err(ServiceError::invalid_state(
                    "Homing is disabled in the active machine profile. Enable homing in Device Settings if your machine has limit switches.",
                ));
            }
            ctx.machine_coordinates_valid
                .store(false, Ordering::Release);
            let home_z =
                session.driver() == ControllerDriverId::Snapmaker || profile.supports_z_moves;
            session.home(home_z).map_err(ServiceError::machine)?;
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            true
        }
        MachineSessionHandle::Smoothieware(session) => {
            if !profile.homing_enabled {
                return Err(ServiceError::invalid_state(
                    "Homing is disabled in the active machine profile. Enable homing in Device Settings if your machine has limit switches.",
                ));
            }
            ctx.machine_coordinates_valid
                .store(false, Ordering::Release);
            session
                .home(profile.supports_z_moves)
                .map_err(ServiceError::machine)?;
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            true
        }
        MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_)
        | MachineSessionHandle::AliencellWifi(_) => {
            return Err(invalid_capability("Home", ControllerFamily::Gcode));
        }
        MachineSessionHandle::Ruida(session) => {
            session.home().map_err(ServiceError::machine)?;
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            true
        }
        MachineSessionHandle::Lihuiyu(session) => {
            session.home().map_err(ServiceError::machine)?;
            ctx.machine_coordinates_valid
                .store(false, Ordering::Release);
            true
        }
        MachineSessionHandle::Dsp(session) => {
            session.home();
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            true
        }
        MachineSessionHandle::Bsl(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::Galvo(_) => {
            return Err(invalid_capability("Home", ControllerFamily::Galvo));
        }
    };
    if emit_completed {
        ctx.emit_event("machine.homed", json!({}));
    }
    drop(job_lock);
    Ok(())
}

/// How often an unlock is sent to a laser that stays locked, and how many
/// status reports each one is given to show it worked.
const UNLOCK_ATTEMPTS: usize = 4;
const UNLOCK_STATUS_CHECKS: usize = 4;

/// Unlock, and send it again while the laser still reports the same alarm: an
/// Ortur Aufero 2 S2 drops an unlock that arrives right after a stop. A new
/// alarm ends the attempts, since that one is for the user to look at.
/// Returns whether the laser is unlocked, as far as it says.
fn unlock_grbl(session: &mut GrblRuntimeSession) -> ServiceResult<bool> {
    for _ in 0..UNLOCK_ATTEMPTS {
        session
            .unlock()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        let reports_before = session.status_report_count();
        for _ in 0..UNLOCK_STATUS_CHECKS {
            let _ = session.poll_status();
            std::thread::sleep(Duration::from_millis(100));
            let replies = session.poll().unwrap_or_default();
            if replies
                .iter()
                .any(|reply| matches!(reply, GrblResponse::Alarm(_) | GrblResponse::AlarmText(_)))
            {
                return Ok(false);
            }
            // A laser that reports nothing gets the benefit of the doubt.
            if session.status_report_count() == reports_before
                || session.last_status().run_state != MachineRunState::Alarm
            {
                return Ok(true);
            }
        }
    }
    tracing::warn!("The laser stayed in alarm after {UNLOCK_ATTEMPTS} unlocks");
    Ok(false)
}

pub fn unlock(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    match session {
        MachineSessionHandle::Grbl(session) => {
            // Read an alarm that arrived after the last status poll.
            let _ = session.poll();
            distrust_position_after_grbl_alarm(ctx, session);
            let unlocked = unlock_grbl(session)?;
            distrust_position_after_grbl_alarm(ctx, session);
            if !unlocked {
                // Still in alarm, which the machine state already shows.
                return Ok(());
            }
            if session.session_state() != SessionState::Ready {
                session
                    .mark_ready()
                    .map_err(|e| ServiceError::machine(e.to_string()))?;
            }
        }
        MachineSessionHandle::Marlin(_)
        | MachineSessionHandle::Smoothieware(_)
        | MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_)
        | MachineSessionHandle::AliencellWifi(_) => {
            return Err(invalid_capability("Unlock", ControllerFamily::Gcode));
        }
        MachineSessionHandle::Ruida(_) => {
            return Err(invalid_capability("Unlock", ControllerFamily::Dsp));
        }
        MachineSessionHandle::Lihuiyu(session) => {
            session.unlock().map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::Dsp(session) => {
            session.machine_status.run_state = MachineRunState::Idle;
        }
        MachineSessionHandle::Bsl(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::Galvo(_) => {
            return Err(invalid_capability("Unlock", ControllerFamily::Galvo));
        }
    }
    ctx.emit_event("machine.unlocked", json!({}));
    Ok(())
}

pub fn jog(ctx: &ServiceContext, input: JogMachineInput) -> ServiceResult<()> {
    dispatch_jog(ctx, input, JogDispatch::Single).map(|_| ())
}

enum JogDispatch {
    Single,
    Held { previous: Option<uuid::Uuid> },
}

/// A held dial never commits the entire remaining travel to the controller.
/// At most 150 ms of commanded feed, capped at 2 mm of surface travel, can
/// be outstanding if the UI disappears or the cancel byte is ignored.
pub fn held_jog_step(
    ctx: &ServiceContext,
    input: JogMachineInput,
    previous: Option<uuid::Uuid>,
) -> ServiceResult<uuid::Uuid> {
    if !input.continuous || input.z_mm.is_some() {
        return Err(ServiceError::invalid_input(
            "Held jogging requires an XY direction",
        ));
    }
    let length = input.x_mm.hypot(input.y_mm);
    require_positive_finite(length, "jog distance")?;
    dispatch_jog(ctx, input, JogDispatch::Held { previous })?
        .ok_or_else(|| ServiceError::invalid_state("No held jog step"))
}

// Bound the surface step by the requested feed and each motor's configured
// maximum rate. A rotary attachment can require far more motor travel than
// the surface distance, particularly when mapped to Z.
fn held_step_scale(
    input: &JogMachineInput,
    settings: &beambench_grbl::GrblSettings,
    rotary: Option<(beambench_core::RotaryAxis, f64)>,
) -> f64 {
    use beambench_core::RotaryAxis;
    let (x, y) = (input.x_mm, input.y_mm);
    let motor = match rotary {
        Some((RotaryAxis::X, scale)) => [x * scale, y, 0.0],
        Some((RotaryAxis::Y, scale)) => [x, y * scale, 0.0],
        Some((RotaryAxis::Z, scale)) => [x, 0.0, y * scale],
        Some((RotaryAxis::A, _scale)) => [x, 0.0, 0.0],
        None => [x, y, 0.0],
    };
    let max_step = |rate: f64| rate * 0.15 / 60.0;
    let mut scale = (max_step(input.feed_rate).min(2.0) / x.hypot(y)).min(1.0);
    for (setting, distance) in [110, 111, 112].into_iter().zip(motor) {
        if distance != 0.0
            && let Some(rate) = positive_finite(settings.get(setting))
        {
            scale = scale.min(max_step(rate) / distance.abs());
        }
    }
    scale
}

fn dispatch_jog(
    ctx: &ServiceContext,
    input: JogMachineInput,
    dispatch: JogDispatch,
) -> ServiceResult<Option<uuid::Uuid>> {
    require_positive_finite(input.feed_rate, "feed_rate")?;
    require_finite(input.x_mm, "x_mm")?;
    require_finite(input.y_mm, "y_mm")?;
    let profile = active_profile(ctx)?;
    if input.z_mm.is_some_and(|value| !value.is_finite()) {
        return Err(ServiceError::invalid_input("z must be a finite number"));
    }
    let continuing = matches!(dispatch, JogDispatch::Held { previous: Some(_) });
    if !continuing && input.continuous && ctx.active_jog.load(Ordering::Acquire) {
        return Err(ServiceError::busy("A continuous jog is already active"));
    }
    let _fire_guard = refuse_motion_during_test_fire(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if let JogDispatch::Held {
        previous: Some(token),
    } = dispatch
        && !matches!(session, MachineSessionHandle::Grbl(grbl) if grbl.held_jog_owner() == Some(token))
    {
        return Err(ServiceError::invalid_state("Jog step is no longer current"));
    }
    // Check ownership and release it under the same session lock. A delayed
    // request from an earlier step must never unlock a newer press.
    let result = dispatch_locked_jog(ctx, session, &profile, input, dispatch);
    if continuing
        && result.is_err()
        && let MachineSessionHandle::Grbl(grbl) = session
    {
        grbl.forget_held_jog();
        ctx.active_jog.store(false, Ordering::Release);
    }
    result
}

fn check_pending_grbl_replies(
    ctx: &ServiceContext,
    session: &mut MachineSessionHandle,
) -> ServiceResult<()> {
    // Motion must not race a pending alarm, reset or updated
    // position. Never consume replies owned by an active job.
    if let MachineSessionHandle::Grbl(grbl) = session
        && grbl.session_state() == SessionState::Ready
    {
        let replies = grbl.poll();
        distrust_position_after_grbl_alarm(ctx, grbl);
        let replies = replies.map_err(|error| ServiceError::machine(error.to_string()))?;
        if replies.iter().any(|reply| {
            matches!(
                reply,
                GrblResponse::Banner(_) | GrblResponse::Alarm(_) | GrblResponse::AlarmText(_)
            ) || matches!(reply, GrblResponse::Status(status) if status.run_state == MachineRunState::Alarm)
        }) {
            return Err(ServiceError::invalid_state(
                "Controller interrupted before motion. Check the machine position.",
            ));
        }
    }
    Ok(())
}

fn dispatch_locked_jog(
    ctx: &ServiceContext,
    session: &mut MachineSessionHandle,
    profile: &MachineProfile,
    input: JogMachineInput,
    dispatch: JogDispatch,
) -> ServiceResult<Option<uuid::Uuid>> {
    let continuing = matches!(dispatch, JogDispatch::Held { previous: Some(_) });
    check_pending_grbl_replies(ctx, session)?;
    if let JogDispatch::Held { previous } = dispatch {
        let MachineSessionHandle::Grbl(grbl) = session else {
            return Err(invalid_capability("Held jog", session.controller_family()));
        };
        if !grbl.capabilities().can_jog_continuous || grbl.session_state() != SessionState::Ready {
            return Err(ServiceError::invalid_state(
                "Held jog requires a ready controller",
            ));
        }
        if previous.is_none() && !grbl.machine_position_valid() && !grbl.work_position_valid() {
            return Err(ServiceError::invalid_state(
                "Held jog requires a position report.",
            ));
        }
        if let Some(token) = previous {
            if !ctx.active_jog.load(Ordering::Acquire) {
                return Err(ServiceError::invalid_state("Jog was stopped"));
            }
            if !grbl
                .held_step_complete(token)
                .map_err(|error| ServiceError::machine(error.to_string()))?
            {
                grbl.poll_status()
                    .map_err(|error| ServiceError::machine(error.to_string()))?;
                return Ok(Some(token));
            }
        }
    }
    let mut step_token = None;
    require_idle_ready_for_motion(session, "Jog")?;
    let mut ruida_table_axis = None;
    match session {
        MachineSessionHandle::Grbl(session) => {
            if input.continuous && !session.capabilities().can_jog_continuous {
                return Err(ServiceError::invalid_state(
                    "Continuous jogging is unavailable in G91 fallback jog mode; use finite jog steps.",
                ));
            }
            if profile.rotary_enabled && !session.capabilities().supports_rotary {
                return Err(ServiceError::invalid_state(
                    "The connected controller does not support Beam Bench's generic rotary workflow",
                ));
            }
            if profile.rotary_enabled && input.z_mm.is_some() {
                return Err(ServiceError::invalid_state(
                    "Manual Z jogging is unavailable while rotary mode is active",
                ));
            }
            validate_optional_z(profile, input.z_mm, "Jog")?;
            let rotary_scale = if profile.rotary_enabled {
                Some(profile.rotary_command_scale().ok_or_else(|| {
                    ServiceError::invalid_state(
                        "Rotary calibration is invalid; check mm per rotation and diameter values",
                    )
                })?)
            } else {
                None
            };
            let mut x_mm = input.x_mm;
            let mut y_mm = input.y_mm;
            if matches!(dispatch, JogDispatch::Held { .. }) {
                let scale = held_step_scale(
                    &input,
                    session.settings(),
                    rotary_scale.map(|s| (profile.rotary_axis, s)),
                );
                x_mm *= scale;
                y_mm *= scale;
            }
            let mut remaining = if continuing {
                session
                    .held_jog_remaining()
                    .ok_or_else(|| ServiceError::invalid_state("No held jog step"))?
            } else {
                [f64::MAX.copysign(x_mm), f64::MAX.copysign(y_mm)]
            };
            if input.continuous {
                if !continuing && ctx.active_jog.swap(true, Ordering::AcqRel) {
                    return Err(ServiceError::busy("A continuous jog is already active"));
                }
                let status = session.last_status();
                let settings = session.settings();
                // $13 affects status reports, not $130/$131 or our G21 jog.
                let scale = if settings.get(13) == Some(1.0) {
                    25.4
                } else {
                    1.0
                };
                // With homing disabled the controller's power-on zero can be
                // anywhere on the bed. Enforce the smaller travel in work space.
                let use_machine = session.machine_position_valid() && settings.get(22) != Some(0.0);
                let work = if session.work_position_valid() {
                    status.work_position
                } else {
                    status.machine_position
                };
                let (work_sides, machine_sides) = session.jog_negative_axes();
                // A fresh report can reduce the remaining travel, never extend
                // it. Reaching zero must not start another bed's worth of travel.
                let mut limit =
                    |axis: usize, requested: f64, work: f64, bed: f64, position: f64, travel| {
                        let left = &mut remaining[axis];
                        if requested == 0.0 || requested.signum() != left.signum() {
                            *left = 0.0;
                            return 0.0;
                        }
                        let work = work * scale;
                        let position = position * scale;
                        let work_side = if session.work_position_valid() {
                            work_sides[axis]
                        } else {
                            machine_sides[axis]
                        };
                        // Work zero can be inside the travel. Use the machine
                        // position even when the controller omits $130/$131.
                        let travel = positive_finite(travel);
                        let at_machine_zero = position.abs() <= JOG_ZERO_MM;
                        let offset = work - position;
                        let high_end = at_machine_zero
                            && ((offset - bed).abs() <= JOG_ZERO_MM
                                || travel.is_some_and(|size| (offset - size).abs() <= JOG_ZERO_MM));
                        let known_side = machine_sides[axis];
                        let machine_bound = use_machine
                            && (!at_machine_zero
                                || high_end
                                || known_side.is_some()
                                || travel.is_some());
                        let (coordinate, negative) = if machine_bound {
                            (position, known_side.unwrap_or(high_end))
                        } else {
                            // With only work coordinates or homing disabled,
                            // crossing zero requires a fresh press. Never extend
                            // the current press's remaining travel.
                            let cross_zero =
                                !continuing && work.abs() <= JOG_ZERO_MM && requested > 0.;
                            (work, !cross_zero && work_side.unwrap_or(false))
                        };
                        let mut room = continuous_jog_travel(coordinate, bed, *left, negative);
                        if let Some(size) = travel {
                            room = continuous_jog_travel(coordinate, size, room, negative);
                        }
                        // An offset can put a configured work edge closer than
                        // the machine edge. Respect both in the outward direction.
                        if machine_bound
                            && work.abs() > JOG_ZERO_MM
                            && work.signum() == requested.signum()
                        {
                            room = continuous_jog_travel(work, bed, room, work < 0.);
                        }
                        let step = requested.abs().min(room.abs()).copysign(requested);
                        // GRBL receives three decimal places in millimetres.
                        let sent = (step.abs() * 1000.0).round() / 1000.0;
                        *left = (room.abs() - sent).max(0.0).copysign(requested);
                        step
                    };
                let rotary_x =
                    profile.rotary_enabled && profile.rotary_axis == beambench_core::RotaryAxis::X;
                let rotary_y =
                    profile.rotary_enabled && profile.rotary_axis != beambench_core::RotaryAxis::X;
                if !rotary_x {
                    x_mm = limit(
                        0,
                        x_mm,
                        work.x,
                        profile.bed_width_mm,
                        status.machine_position.x,
                        settings.max_travel_x(),
                    );
                }
                if !rotary_y {
                    y_mm = limit(
                        1,
                        y_mm,
                        work.y,
                        profile.bed_height_mm,
                        status.machine_position.y,
                        settings.max_travel_y(),
                    );
                }
            }
            // Numeric steps either run at the requested distance or are
            // refused. Check known physical travel after homing, independently
            // of the profile dimensions and any work offset.
            if !input.continuous
                && machine_coordinates_valid(ctx)
                && session.machine_position_valid()
                && let Some(units) = session.settings().get(13)
                && matches!(units, 0.0 | 1.0)
            {
                let scale = if units == 1.0 { 25.4 } else { 1.0 };
                let pos = session.last_status().machine_position;
                let (_, sides) = session.jog_negative_axes();
                let rotary_x =
                    profile.rotary_enabled && profile.rotary_axis == beambench_core::RotaryAxis::X;
                let rotary_y = profile.rotary_enabled && !rotary_x;
                for (step, position, travel, side, rotary) in [
                    (
                        x_mm,
                        pos.x,
                        session.settings().max_travel_x(),
                        sides[0],
                        rotary_x,
                    ),
                    (
                        y_mm,
                        pos.y,
                        session.settings().max_travel_y(),
                        sides[1],
                        rotary_y,
                    ),
                ] {
                    if rotary || step == 0.0 {
                        continue;
                    }
                    let Some(size) = positive_finite(travel) else {
                        continue;
                    };
                    let position = position * scale;
                    let sent = (step * 1000.0).round() / 1000.0;
                    let room =
                        continuous_jog_travel(position, size, sent, side.unwrap_or(sent < 0.0));
                    if sent.abs() > room.abs() + 1e-7 {
                        return Err(ServiceError::invalid_state(
                            "Jog exceeds controller travel. Choose a smaller step or move away from the limit.",
                        ));
                    }
                }
            }
            let mut z_mm = input.z_mm;
            let mut a_mm: Option<f64> = None;
            let mut feed_rate = input.feed_rate;
            if let Some(scale) = rotary_scale {
                let surface_distance = x_mm.hypot(y_mm);
                let (command_x, command_y, command_z, command_a) = match profile.rotary_axis {
                    beambench_core::RotaryAxis::X => (x_mm * scale, y_mm, None, None),
                    beambench_core::RotaryAxis::Y => (x_mm, y_mm * scale, None, None),
                    beambench_core::RotaryAxis::Z => (x_mm, 0.0, Some(y_mm * scale), None),
                    beambench_core::RotaryAxis::A => (x_mm, 0.0, None, Some(y_mm * scale)),
                };
                if command_a.is_some()
                    && !controller_supports_rotary_axis_a(session.controller_model())
                {
                    if input.continuous {
                        ctx.active_jog.store(false, Ordering::Release);
                    }
                    return Err(ServiceError::invalid_state(
                        "4th-axis A rotary requires grblHAL, FluidNC, Marlin, or Smoothieware",
                    ));
                }
                if surface_distance > f64::EPSILON {
                    let command_distance = (command_x * command_x
                        + command_y * command_y
                        + command_z.unwrap_or(0.0).powi(2)
                        + command_a.unwrap_or(0.0).powi(2))
                    .sqrt();
                    feed_rate *= command_distance / surface_distance;
                }
                x_mm = command_x;
                y_mm = command_y;
                z_mm = command_z;
                a_mm = command_a;
                if feed_rate > profile.max_speed_mm_min + f64::EPSILON {
                    if input.continuous {
                        ctx.active_jog.store(false, Ordering::Release);
                    }
                    return Err(ServiceError::invalid_state(format!(
                        "Rotary feed compensation requires {feed_rate:.0} mm/min, above the machine profile limit of {:.0} mm/min. Lower the jog speed or correct the machine maximum speed.",
                        profile.max_speed_mm_min
                    )));
                }
            }
            let mut measured_axes = [0.0; 3];
            if matches!(dispatch, JogDispatch::Held { .. }) {
                // Never queue another step on an unchanged position. Reject
                // requests smaller than one motor step or one reporting unit
                // up front instead of waiting for progress that cannot be seen.
                let settings = session.settings();
                let resolution = if settings.get(13) == Some(1.0) {
                    0.0254
                } else {
                    0.001
                };
                for (axis, (setting, distance)) in [100, 101, 102]
                    .into_iter()
                    .zip([x_mm, y_mm, z_mm.unwrap_or_default()])
                    .enumerate()
                {
                    let unit = positive_finite(settings.get(setting))
                        .map_or(resolution, |steps| (1.0 / steps).max(resolution));
                    if (distance.abs() * 1000.0).round() / 1000.0 >= unit {
                        measured_axes[axis] = distance;
                    }
                }
                if measured_axes == [0.0; 3] {
                    ctx.active_jog.store(false, Ordering::Release);
                    return Err(ServiceError::invalid_state(
                        "No measurable jog step remains. Check the travel limit and jog speed.",
                    ));
                }
            }
            let jog_result = if let Some(a_val) = a_mm {
                session.send_command(&format!("$J=G21G91X{x_mm:.3}A{a_val:.3}F{feed_rate:.0}"))
            } else {
                session.jog(x_mm, y_mm, z_mm, feed_rate)
            };
            jog_result.map_err(|e| {
                if input.continuous {
                    ctx.active_jog.store(false, Ordering::Release);
                }
                ServiceError::machine(e.to_string())
            })?;
            if matches!(dispatch, JogDispatch::Held { .. }) {
                step_token = Some(session.track_held_step(remaining, measured_axes));
            } else if input.continuous {
                session.forget_held_jog();
            }
        }
        MachineSessionHandle::Marlin(session) => {
            if input.continuous {
                return Err(ServiceError::invalid_state(
                    "Continuous press-and-hold jogging is not available for Marlin; use finite jog steps",
                ));
            }
            let (x_mm, y_mm, z_mm, feed_rate) = prepare_acknowledged_gcode_jog(profile, &input)?;
            session
                .jog(x_mm, y_mm, z_mm, feed_rate)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::Smoothieware(session) => {
            if input.continuous {
                return Err(ServiceError::invalid_state(
                    "Continuous press-and-hold jogging is not available for Smoothieware; use finite jog steps",
                ));
            }
            let (x_mm, y_mm, z_mm, feed_rate) = prepare_acknowledged_gcode_jog(profile, &input)?;
            session
                .jog(x_mm, y_mm, z_mm, feed_rate)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_) => {
            validate_optional_z(profile, input.z_mm, "Jog")?;
            return Err(invalid_capability("Jog", ControllerFamily::Gcode));
        }
        MachineSessionHandle::AliencellWifi(session) => {
            session
                .jog(input.x_mm, input.y_mm, input.feed_rate)
                .map_err(ServiceError::invalid_state)?;
        }
        MachineSessionHandle::Ruida(session) => {
            if input.continuous {
                return Err(ServiceError::invalid_state(
                    "Continuous press-and-hold jogging is not available for Ruida; use finite jog steps",
                ));
            }
            if let Some(distance_mm) = input.z_mm {
                if input.x_mm != 0.0 || input.y_mm != 0.0 {
                    return Err(ServiceError::invalid_input(
                        "Ruida lift-table jogging cannot be combined with X or Y motion",
                    ));
                }
                let axis = match profile.ruida_table_axis {
                    RuidaTableAxis::Disabled => {
                        return Err(ServiceError::invalid_state(
                            "Select the Ruida lift-table axis in the active machine profile",
                        ));
                    }
                    RuidaTableAxis::Z => RuidaJogAxis::Z,
                    RuidaTableAxis::U => RuidaJogAxis::U,
                };
                ruida_table_axis = Some(profile.ruida_table_axis);
                session
                    .jog_table(axis, distance_mm, input.feed_rate)
                    .map_err(ServiceError::machine)?;
            } else {
                session
                    .jog(input.x_mm, input.y_mm, input.feed_rate)
                    .map_err(ServiceError::machine)?;
            }
        }
        MachineSessionHandle::Lihuiyu(session) => {
            if input.continuous {
                return Err(ServiceError::invalid_state(
                    "Continuous press-and-hold jogging is not available for Lihuiyu; use finite jog steps",
                ));
            }
            if input.z_mm.is_some() {
                return Err(ServiceError::invalid_state(
                    "Lihuiyu Experimental jogging supports X and Y only",
                ));
            }
            session
                .jog(input.x_mm, input.y_mm)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::Dsp(session) => {
            validate_optional_z(profile, input.z_mm, "Jog")?;
            session.machine_status.work_position.x += input.x_mm;
            session.machine_status.work_position.y += input.y_mm;
            if let Some(z) = input.z_mm {
                session.machine_status.work_position.z += z;
            }
        }
        MachineSessionHandle::Bsl(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::Galvo(_) => {
            return Err(invalid_capability("Jog", ControllerFamily::Galvo));
        }
    }
    ctx.emit_event(
        "machine.jogged",
        json!({
            "x_mm": input.x_mm,
            "y_mm": input.y_mm,
            "z_mm": input.z_mm,
            "feed_rate": input.feed_rate,
            "continuous": input.continuous,
            "ruida_table_axis": ruida_table_axis,
        }),
    );
    Ok(step_token)
}

fn prepare_acknowledged_gcode_jog(
    profile: &MachineProfile,
    input: &JogMachineInput,
) -> ServiceResult<(f64, f64, Option<f64>, f64)> {
    if profile.rotary_enabled {
        if input.z_mm.is_some() {
            return Err(ServiceError::invalid_state(
                "Manual Z jogging is unavailable while rotary mode is active",
            ));
        }
        let scale = profile.rotary_command_scale().ok_or_else(|| {
            ServiceError::invalid_state(
                "Rotary calibration is invalid; check mm per rotation and diameter values",
            )
        })?;
        let surface_distance = input.x_mm.hypot(input.y_mm);
        let (command_x, command_y, command_z) = match profile.rotary_axis {
            beambench_core::RotaryAxis::X => (input.x_mm * scale, input.y_mm, None),
            beambench_core::RotaryAxis::Y => (input.x_mm, input.y_mm * scale, None),
            beambench_core::RotaryAxis::Z => (input.x_mm, 0.0, Some(input.y_mm * scale)),
            beambench_core::RotaryAxis::A => {
                if input.y_mm.abs() > f64::EPSILON {
                    return Err(ServiceError::invalid_state(
                        "Manual rotary-axis jogging on 4th-axis A is not supported on this controller; use X jogging instead.",
                    ));
                }
                (input.x_mm, 0.0, None)
            }
        };
        let mut feed_rate = input.feed_rate;
        if surface_distance > f64::EPSILON {
            let command_distance = command_x.hypot(command_y).hypot(command_z.unwrap_or(0.0));
            feed_rate *= command_distance / surface_distance;
        }
        if feed_rate > profile.max_speed_mm_min + f64::EPSILON {
            return Err(ServiceError::invalid_state(format!(
                "Rotary feed compensation requires {feed_rate:.0} mm/min, above the machine profile limit of {:.0} mm/min. Lower the jog speed or correct the machine maximum speed.",
                profile.max_speed_mm_min
            )));
        }
        return Ok((command_x, command_y, command_z, feed_rate));
    }

    validate_optional_z(profile, input.z_mm, "Jog")?;
    let bounded_feed = input.feed_rate.min(profile.max_speed_mm_min.max(1.0));
    Ok((input.x_mm, input.y_mm, input.z_mm, bounded_feed))
}

const JOG_ZERO_MM: f64 = 0.001;

/// Limit a press-and-hold jog to the travel left inside the bed.
///
/// GRBL machines use either 0..size coordinates or, with the standard homing
/// convention, -size..0. Work offsets can put the position outside both; then
/// the frame of reference is unknown and one press never travels more than the
/// bed size. Controller soft limits remain the final guard.
fn continuous_jog_travel(position: f64, size: f64, requested: f64, negative_at_zero: bool) -> f64 {
    let negative = if position.abs() <= JOG_ZERO_MM {
        negative_at_zero
    } else {
        position < 0.0
    };
    let (room_positive, room_negative) = if position.abs() > size + JOG_ZERO_MM {
        (size, size)
    } else if negative {
        ((-position).max(0.0), (size + position).max(0.0))
    } else {
        ((size - position).max(0.0), position.max(0.0))
    };
    if requested > 0.0 {
        requested.min(room_positive)
    } else if requested < 0.0 {
        -(-requested).min(room_negative)
    } else {
        0.0
    }
}

pub fn jog_cancel(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    match session {
        MachineSessionHandle::Grbl(session) => {
            if !session.capabilities().can_jog_continuous {
                ctx.active_jog.store(false, Ordering::Release);
                return Err(ServiceError::invalid_state(
                    "GRBL G91 fallback uses finite jog moves; there is no realtime jog to cancel",
                ));
            }
            let held = session.held_jog_owner().is_some();
            let result = session.jog_cancel();
            if held || result.is_ok() {
                ctx.active_jog.store(false, Ordering::Release);
            }
            result.map_err(|e| ServiceError::machine(e.to_string()))?;
        }
        MachineSessionHandle::Marlin(_) => {
            return Err(ServiceError::invalid_state(
                "Marlin uses finite acknowledged jog steps; there is no active continuous jog to cancel",
            ));
        }
        MachineSessionHandle::Smoothieware(_) => {
            return Err(ServiceError::invalid_state(
                "Smoothieware uses finite acknowledged jog steps; there is no active continuous jog to cancel",
            ));
        }
        MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_)
        | MachineSessionHandle::AliencellWifi(_) => {
            return Err(invalid_capability("Jog cancel", ControllerFamily::Gcode));
        }
        MachineSessionHandle::Ruida(_) => {
            return Err(ServiceError::invalid_state(
                "Ruida uses finite acknowledged jog steps; there is no active continuous jog to cancel",
            ));
        }
        MachineSessionHandle::Lihuiyu(_) => {
            return Err(ServiceError::invalid_state(
                "Lihuiyu uses finite acknowledged jog steps; there is no active continuous jog to cancel",
            ));
        }
        MachineSessionHandle::Dsp(session) => {
            session.machine_status.run_state = MachineRunState::Idle;
            ctx.active_jog.store(false, Ordering::Release);
        }
        MachineSessionHandle::Bsl(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::Galvo(_) => {
            return Err(invalid_capability("Jog cancel", ControllerFamily::Galvo));
        }
    }
    ctx.emit_event("machine.jog.cancelled", json!({}));
    Ok(())
}

pub fn run_preflight_check(ctx: &ServiceContext) -> ServiceResult<PreflightReport> {
    run_preflight_check_with_options(ctx, &planning::SessionJobOptions::default())
}

fn relative_frame_fingerprint(
    ctx: &ServiceContext,
    project: &Project,
    profile: &MachineProfile,
) -> ServiceResult<Option<String>> {
    let runtime = ctx
        .optimization_runtime
        .lock()
        .map_err(|e| lock_err("optimization_runtime", e))?;
    if project.start_from == StartFromMode::AbsoluteCoords || runtime.coordinates_trusted {
        return Ok(None);
    }
    let target = match project.start_from {
        StartFromMode::CurrentPosition => runtime.current_position,
        StartFromMode::UserOrigin => project.user_origin,
        StartFromMode::AbsoluteCoords => None,
    }
    .ok_or_else(|| ServiceError::invalid_state("Relative positioning target is unavailable"))?;
    let (offset_x, offset_y) = profile.active_laser_offset_mm().unwrap_or((0.0, 0.0));
    Ok(Some(format!(
        "{}:{:?}:{:?}:{:.3}:{:.3}:{}:{:.3}:{:.3}",
        planning::revision_hash(project)?,
        project.start_from,
        project.job_origin,
        target.0,
        target.1,
        profile.id,
        offset_x,
        offset_y,
    )))
}

/// Image burn-run limit for controllers whose output is built in memory
/// (everything except spooled GRBL). Matches the planner's pre-spool cap.
const IN_MEMORY_CONTROLLER_MAX_RASTER_RUNS: usize = 1_000_000;

/// Returns the running total once it exceeds `limit`, without visiting the rest.
fn raster_runs_over(plan: &ExecutionPlan, limit: usize) -> Option<usize> {
    let mut total = 0usize;
    for segment in &plan.segments {
        if let beambench_planner::PlanSegment::Raster { scanlines, .. } = segment {
            for scanline in scanlines {
                total += scanline.runs.len();
                if total > limit {
                    return Some(total);
                }
            }
        }
    }
    None
}

/// Work-to-machine offset for controllers that execute absolute moves in work coordinates.
pub(super) fn trusted_gcode_work_offset(
    ctx: &ServiceContext,
    session: &MachineSessionHandle,
) -> Option<(f64, f64)> {
    if ctx.machine_coordinates_valid.load(Ordering::Acquire)
        && matches!(
            session,
            MachineSessionHandle::Grbl(_)
                | MachineSessionHandle::Marlin(_)
                | MachineSessionHandle::Smoothieware(_)
        )
    {
        session.work_to_machine_offset()
    } else {
        None
    }
}

fn controller_output_plan(
    ctx: &ServiceContext,
    plan: &ExecutionPlan,
    project: &Project,
    session: &MachineSessionHandle,
) -> ExecutionPlan {
    let offset = trusted_gcode_work_offset(ctx, session);
    planning::plan_in_grbl_coordinates(plan, project, offset).into_owned()
}

fn raster_overscan_advisory(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
) -> Option<PreflightAdvisory> {
    let acceleration = profile.acceleration_mm_s2;
    if !acceleration.is_finite() || acceleration <= 0.0 {
        return None;
    }
    let mut max_required = 0.0_f64;
    let mut configured_for_max_required = 0.0_f64;
    let mut minimum_safe_speed = f64::INFINITY;
    let mut has_shortfall = false;
    for segment in &plan.segments {
        let beambench_planner::PlanSegment::Raster {
            speed_mm_min,
            overscan_mm,
            ..
        } = segment
        else {
            continue;
        };
        let effective_speed = if profile.max_speed_mm_min > 0.0 {
            speed_mm_min.min(profile.max_speed_mm_min)
        } else {
            *speed_mm_min
        };
        let velocity = effective_speed / 60.0;
        let required = velocity * velocity / (2.0 * acceleration);
        if required > *overscan_mm + 0.01 {
            has_shortfall = true;
            if required > max_required {
                max_required = required;
                configured_for_max_required = *overscan_mm;
            }
            let safe_speed = (2.0 * acceleration * overscan_mm.max(0.0)).sqrt() * 60.0;
            minimum_safe_speed = minimum_safe_speed.min(safe_speed);
        }
    }
    has_shortfall.then(|| {
        PreflightAdvisory {
            code: "raster_overscan".to_string(),
            description: "Raster acceleration needs more overscan".to_string(),
            message: format!(
                "Raster overscan is {configured_for_max_required:.1} mm, but this machine needs approximately {max_required:.1} mm at the requested speed."
            ),
            recommended_overscan_mm: Some((max_required * 10.0).ceil() / 10.0),
            recommended_speed_mm_min: Some(minimum_safe_speed.floor().max(1.0)),
        }
    })
}

pub fn run_preflight_check_with_options(
    ctx: &ServiceContext,
    job_options: &planning::SessionJobOptions,
) -> ServiceResult<PreflightReport> {
    run_preflight_check_with_plan(ctx, job_options).map(|(report, _)| report)
}

/// The plan a preflight check built, with the project and machine profile it
/// was built from, so Start can reuse it.
type PreflightPlan = (
    ExecutionPlan,
    Project,
    MachineProfile,
    Option<crate::bsl_runtime::PreparedBslJob>,
);

fn run_preflight_check_with_plan(
    ctx: &ServiceContext,
    job_options: &planning::SessionJobOptions,
) -> ServiceResult<(PreflightReport, Option<PreflightPlan>)> {
    // Check tool layers before plan generation — this must run even if the
    // plan is empty (e.g. all enabled layers are tool layers).
    let (has_project, tool_layer_check) = {
        let project_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        match project_guard.as_ref() {
            Some(p) => (true, check_tool_layers(p)),
            None => (false, None),
        }
    };

    // Try to generate a plan. If plan generation fails for a loaded project
    // (e.g. all enabled layers are tool layers → EmptyPlan), return a Fail
    // report that still includes the tool-layer informational warning.
    // If no project is loaded, let the error propagate normally.
    let (plan, project_for_controller, profile) =
        match planning::prepare_job_snapshot(ctx, job_options) {
            Ok(p) => p,
            Err(plan_err) if has_project => {
                let mut checks = vec![PreflightCheck {
                    category: "plan".to_string(),
                    description: "Plan generation".to_string(),
                    passed: false,
                    message: format!("{plan_err}"),
                    detail: None,
                }];
                if let Some(tool_check) = tool_layer_check {
                    checks.push(tool_check);
                }
                let report = PreflightReport {
                    outcome: PreflightOutcome::Fail,
                    checks,
                    advisories: Vec::new(),
                };
                ctx.emit_event(
                    "job.preflight.completed",
                    json!({
                        "outcome": report.outcome,
                        "check_count": report.checks.len(),
                    }),
                );
                return Ok((report, None));
            }
            Err(e) => return Err(e),
        };
    run_preflight_for_snapshot(ctx, (plan, project_for_controller, profile))
}

/// A plan with the project and machine profile it was built from.
pub(crate) type JobSnapshot = (ExecutionPlan, Project, MachineProfile);

/// Check a built plan against the connected machine. The plan can come from
/// the open project or from a generated one, such as a material test.
fn run_preflight_for_snapshot(
    ctx: &ServiceContext,
    (plan, project_for_controller, profile): JobSnapshot,
) -> ServiceResult<(PreflightReport, Option<PreflightPlan>)> {
    let tool_layer_check = check_tool_layers(&project_for_controller);
    let mut session_guard = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_guard
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if let MachineSessionHandle::XToolD1(d1) = session {
        validate_d1_scope(&project_for_controller, &profile, d1)?;
        let (width_mm, height_mm) = profile.workspace_dimensions_mm();
        let plan_bounds = calculate_plan_bounds(&plan.segments);
        validate_d1_plan_bounds(&plan_bounds, width_mm, height_mm, None)?;
    }
    // A stale or auto-detected profile must not send a depth stack down
    // another controller's ordinary image path.
    if plan.has_depth_passes() {
        let supported = match session {
            MachineSessionHandle::Grbl(grbl) => {
                profile.galvo.is_none() && planning::grbl_depth_driver(grbl.driver())
            }
            MachineSessionHandle::Jcz(_) | MachineSessionHandle::Bsl(_) => profile.galvo.is_some(),
            _ => false,
        };
        if !supported {
            return Err(ServiceError::invalid_state(
                beambench_planner::depth::DEPTH_MAP_UNSUPPORTED,
            ));
        }
    }
    let relative_fingerprint = relative_frame_fingerprint(ctx, &project_for_controller, &profile)?;
    let relative_untrusted = relative_fingerprint.is_some();
    let mut adjusted_plan;
    let plan_for_checks = if relative_untrusted {
        adjusted_plan = plan.clone();
        let work_bounds = calculate_work_bounds(&adjusted_plan.segments);
        let (machine_width_mm, machine_height_mm) = profile.workspace_dimensions_mm();
        let dx = machine_width_mm * 0.5 - (work_bounds.min.x + work_bounds.max.x) * 0.5;
        let dy = machine_height_mm * 0.5 - (work_bounds.min.y + work_bounds.max.y) * 0.5;
        translate_segments(&mut adjusted_plan.segments, dx, dy);
        adjusted_plan.bounds = calculate_work_bounds(&adjusted_plan.segments);
        &adjusted_plan
    } else if project_for_controller.start_from != StartFromMode::AbsoluteCoords
        && let Some((dx, dy)) = session.work_to_machine_offset()
    {
        adjusted_plan = plan.clone();
        translate_segments(&mut adjusted_plan.segments, dx, dy);
        adjusted_plan.bounds = calculate_plan_bounds(&adjusted_plan.segments);
        &adjusted_plan
    } else {
        &plan
    };
    if !matches!(session, MachineSessionHandle::Grbl(_))
        && let Some(runs) = raster_runs_over(plan_for_checks, IN_MEMORY_CONTROLLER_MAX_RASTER_RUNS)
    {
        // Only GRBL output is spooled to disk. Every other controller builds
        // the whole job in memory, so keep the pre-spool image detail limit
        // and fail here, before any controller compile allocates for it.
        let report = PreflightReport {
            outcome: PreflightOutcome::Fail,
            checks: vec![PreflightCheck {
                category: "plan".to_string(),
                description: "Image detail fits the connected controller".to_string(),
                passed: false,
                message: format!(
                    "Images in this job need more than {runs} separate burn runs. This controller supports up to {IN_MEMORY_CONTROLLER_MAX_RASTER_RUNS}. Reduce the image DPI, physical size, or dithering detail."
                ),
                detail: None,
            }],
            advisories: Vec::new(),
        };
        ctx.emit_event(
            "job.preflight.completed",
            json!({
                "outcome": report.outcome,
                "check_count": report.checks.len(),
            }),
        );
        return Ok((report, None));
    }
    let bsl_bed_plan = matches!(session, MachineSessionHandle::Bsl(_))
        .then(|| planning::bsl_plan_for_bed_checks(&plan, &project_for_controller, &profile));
    let plan_for_checks = bsl_bed_plan.as_deref().unwrap_or(plan_for_checks);
    let mut report = match session {
        MachineSessionHandle::Grbl(session) => run_preflight(session, plan_for_checks, &profile),
        MachineSessionHandle::Ruida(session) => {
            run_ruida_preflight(session, plan_for_checks, &project_for_controller, &profile)
        }
        MachineSessionHandle::Lihuiyu(session) => {
            run_lihuiyu_preflight(session, plan_for_checks, &project_for_controller, &profile)
        }
        MachineSessionHandle::Jcz(session) => {
            run_jcz_preflight(session, plan_for_checks, &project_for_controller, &profile)
        }
        _ => {
            let (mut checks, basics_ok) = generic_preflight_checks(
                session.session_state(),
                session.machine_status().run_state,
                plan_for_checks,
                &profile,
            );
            let can_run_job = session.capabilities().can_run_job;
            checks.push(PreflightCheck {
                category: "controller".to_string(),
                description: "Controller supports job start".to_string(),
                passed: can_run_job,
                message: if let MachineSessionHandle::Bsl(board) = session
                    && !can_run_job
                {
                    if profile.galvo.is_some() && !board.marking_sources_supported {
                        crate::bsl_runtime::UNSUPPORTED_MARKING_SOURCE.into()
                    } else {
                        "Jobs need this laser's own settings. Run Set up galvo laser.".into()
                    }
                } else {
                    format!("{:?}", session.controller_family())
                },
                detail: None,
            });
            PreflightReport {
                outcome: if basics_ok && can_run_job {
                    PreflightOutcome::Pass
                } else {
                    PreflightOutcome::Fail
                },
                checks,
                advisories: Vec::new(),
            }
        }
    };

    // A project can intentionally remain unbound when artwork is imported
    // before a machine connects. Its canvas may therefore be larger than the
    // controller-synchronized active profile. Always validate the final
    // motion against the machine as a second, independent safety boundary.
    let (machine_width_mm, machine_height_mm) = profile.workspace_dimensions_mm();
    if !relative_untrusted
        && let Err(error) = beambench_planner::validate::validate_job_bounds(
            &plan_for_checks.segments,
            machine_width_mm,
            machine_height_mm,
        )
    {
        let message = match error {
            PlannerError::BoundsExceeded(violation) => {
                planning::machine_bounds_exceeded_error(
                    &project_for_controller,
                    &profile,
                    violation,
                    ctx.settings
                        .lock()
                        .map_err(|e| lock_err("settings", e))?
                        .display_unit,
                )
                .message
            }
            other => format!("Machine workspace validation failed: {other}"),
        };
        report.checks.push(PreflightCheck {
            category: "machine_workspace".to_string(),
            description: "Planned motion fits the active machine profile".to_string(),
            passed: false,
            message,
            detail: None,
        });
        report.outcome = PreflightOutcome::Fail;
    }

    if !profile.gcode_sources.is_empty()
        && let Err(message) = beambench_planner::validate::validate_gcode_sources(
            &plan,
            &project_for_controller,
            &profile,
        )
    {
        report.checks.push(PreflightCheck {
            category: "laser_source".to_string(),
            description: "All layer laser sources match the active machine profile".to_string(),
            passed: false,
            message,
            detail: None,
        });
        report.outcome = PreflightOutcome::Fail;
    }

    if let Err(err) = enforce_custom_gcode_dialect_live_policy(&profile) {
        report.checks.push(PreflightCheck {
            category: "custom_gcode_dialect".to_string(),
            description: "Custom G-Code Dialect allows live streaming".to_string(),
            passed: false,
            message: err.message,
            detail: None,
        });
        report.outcome = PreflightOutcome::Fail;
    }

    if let Some(fingerprint) = relative_fingerprint {
        let framed = ctx
            .relative_frame_confirmation
            .lock()
            .map_err(|e| lock_err("relative_frame_confirmation", e))?
            .as_ref()
            == Some(&fingerprint);
        report.checks.push(PreflightCheck {
            category: "positioning".to_string(),
            description: "Relative placement was framed at the current position".to_string(),
            passed: framed,
            message: if framed {
                "Frame completed for this exact project and placement".to_string()
            } else {
                "This controller is not homed, so Beam Bench cannot verify physical bed edges. Frame the job after positioning the laser, then recheck before starting."
                    .to_string()
            },
            detail: None,
        });
        if !framed {
            report.outcome = PreflightOutcome::Fail;
        }
    }

    if profile.rotary_enabled {
        let is_galvo_session = matches!(
            session,
            MachineSessionHandle::Bsl(_) | MachineSessionHandle::Jcz(_)
        );
        if is_galvo_session {
            let controller_ok = session.capabilities().supports_rotary;
            let positioning_ok = project_for_controller.start_from == StartFromMode::AbsoluteCoords;
            let galvo_settings = match session {
                MachineSessionHandle::Jcz(jcz) => Some(jcz.settings().clone()),
                _ => profile.galvo.clone(),
            };
            let rotary_cfg = galvo_settings.as_ref().map(|settings| {
                beambench_galvo::GalvoRotaryConfig::from_profile(&profile, settings)
            });
            let calibration_ok = matches!(rotary_cfg, Some(Ok(_)));
            let cylinder_ok = !project_for_controller
                .cylinder_correction
                .as_ref()
                .is_some_and(|c| c.enabled);
            let rotary_ok = controller_ok && positioning_ok && calibration_ok && cylinder_ok;
            let message = if !controller_ok {
                "The connected galvo controller does not support rotary marking".to_string()
            } else if !positioning_ok {
                "Galvo rotary jobs require Absolute Coordinates".to_string()
            } else if let Some(Err(error)) = rotary_cfg {
                error.to_string()
            } else if !calibration_ok {
                "Check galvo rotary steps-per-rotation and diameter settings".to_string()
            } else if !cylinder_ok {
                "Disable static cylinder correction while galvo rotary mode is active".to_string()
            } else {
                let width = rotary_cfg
                    .and_then(Result::ok)
                    .map(|c| c.effective_strip_width_mm())
                    .unwrap_or_else(|| profile.galvo_rotary_strip_width_value());
                format!("Galvo rotary strip-splitting is calibrated ({width:.1} mm strips)")
            };
            report.checks.push(PreflightCheck {
                category: "rotary".to_string(),
                description: "Rotary configuration is safe to run".to_string(),
                passed: rotary_ok,
                message,
                detail: None,
            });
            if !rotary_ok {
                report.outcome = PreflightOutcome::Fail;
            }
        } else if matches!(session, MachineSessionHandle::Ruida(_)) {
            let controller_ok = session.capabilities().supports_rotary;
            let positioning_ok =
                project_for_controller.start_from == StartFromMode::CurrentPosition;
            let calibration = validate_ruida_rotary_calibration(&profile);
            let rotary_ok = controller_ok && positioning_ok && calibration.is_ok();
            let axis_label = match profile.ruida_rotary_axis {
                beambench_core::RuidaRotaryAxis::Y => "Y",
                beambench_core::RuidaRotaryAxis::U => "U",
            };
            let message = if !controller_ok {
                "The connected Ruida controller does not support rotary mode".to_string()
            } else if !positioning_ok {
                "Choose Start From Current Position before running a Ruida rotary job".to_string()
            } else if let Err(message) = calibration {
                message.to_string()
            } else {
                format!(
                    "Ruida rotary ({axis_label} axis, {} steps/rev) is ready in Current Position mode",
                    profile.ruida_rotary_steps_per_rotation
                )
            };
            report.checks.push(PreflightCheck {
                category: "rotary".to_string(),
                description: "Rotary configuration is safe to run".to_string(),
                passed: rotary_ok,
                message,
                detail: None,
            });
            if !rotary_ok {
                report.outcome = PreflightOutcome::Fail;
            }
        } else {
            let controller_ok = matches!(
                session,
                MachineSessionHandle::Grbl(_)
                    | MachineSessionHandle::Marlin(_)
                    | MachineSessionHandle::Smoothieware(_)
            ) && session.capabilities().supports_rotary;
            let axis_a_ok = profile.rotary_axis != beambench_core::RotaryAxis::A
                || controller_supports_rotary_axis_a(session.controller_model());
            let positioning_ok =
                project_for_controller.start_from == StartFromMode::CurrentPosition;
            let calibration_ok = profile.rotary_command_scale().is_some();
            let z_offset_ok = profile.rotary_axis != beambench_core::RotaryAxis::Z
                || project_for_controller
                    .layers
                    .iter()
                    .flat_map(|layer| layer.entries.iter())
                    .all(|entry| {
                        entry.z_offset_mm.abs() <= f64::EPSILON
                            && entry.z_step_per_pass_mm.abs() <= f64::EPSILON
                    });
            let feed_error = super::output::validate_rotary_feed_limit(&plan, &profile).err();
            let feed_ok = feed_error.is_none();
            let rotary_ok = controller_ok
                && axis_a_ok
                && positioning_ok
                && calibration_ok
                && z_offset_ok
                && feed_ok;
            let message = if matches!(session, MachineSessionHandle::Grbl(_))
                && !session.capabilities().supports_rotary
            {
                "The connected controller uses a different rotary workflow".to_string()
            } else if !controller_ok {
                "Rotary mode is currently supported only for GRBL-family, Marlin/Snapmaker, Smoothieware, and BSL/JCZ galvo sessions"
                    .to_string()
            } else if !axis_a_ok {
                "4th-axis A rotary requires grblHAL, FluidNC, Marlin, or Smoothieware".to_string()
            } else if !positioning_ok {
                "Choose Start From Current Position before running a rotary job".to_string()
            } else if !calibration_ok {
                "Check rotary mm-per-rotation and diameter settings".to_string()
            } else if !z_offset_ok {
                "Z-axis rotary mode cannot be combined with layer Z offsets".to_string()
            } else if let Some(error) = feed_error {
                error
            } else {
                format!(
                    "Rotary {:?} axis is calibrated and anchored to the current position",
                    profile.rotary_axis
                )
            };
            report.checks.push(PreflightCheck {
                category: "rotary".to_string(),
                description: "Rotary configuration is safe to run".to_string(),
                passed: rotary_ok,
                message,
                detail: None,
            });
            if !rotary_ok {
                report.outcome = PreflightOutcome::Fail;
            }
        }
    }

    let mut bsl_job = None;
    if let MachineSessionHandle::Bsl(board) = session {
        let port = board.port_path.clone();
        // Compiling a large job uses only the snapshot and local calibration files.
        // Release the controller so status polling and Stop can proceed.
        drop(session_guard);
        let prepared =
            planning::check_bsl_job_instructions(&plan, &project_for_controller, &profile, None);
        let mut add_check = |description: &str, result: ServiceResult<String>| {
            if result.is_err() {
                report.outcome = PreflightOutcome::Fail;
            }
            report.checks.push(PreflightCheck {
                category: "controller".into(),
                description: description.into(),
                passed: result.is_ok(),
                message: result.unwrap_or_else(|error| error.message),
                detail: None,
            });
        };
        add_check(
            "Galvo job uses absolute coordinates",
            require_absolute_coordinates_for_galvo(&project_for_controller)
                .map(|()| "Absolute coordinates.".to_owned()),
        );
        match prepared {
            Ok((job, snapshot)) => {
                let encoded = snapshot.encode_native();
                add_check(
                    "Galvo job can be sent from this computer",
                    encoded
                        .as_ref()
                        .map(|_| "Lens maps found for the sources this job uses.".to_owned())
                        .map_err(Clone::clone),
                );
                let session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
                let cover = match session.as_ref() {
                    Some(MachineSessionHandle::Bsl(board)) if board.port_path == port => {
                        board.cover_preflight(&profile)
                    }
                    _ => Err(ServiceError::invalid_state(
                        "Connection changed during preflight.",
                    )),
                };
                drop(session);
                if let Ok((_, input)) = &cover {
                    add_check(
                        "Previous fiber job shutdown",
                        beambench_galvo::bsl::sdk::check_fiber_shutdown(
                            input.controller_fingerprint(),
                        )
                        .map(|()| "No previous fiber shutdown is pending.".to_owned())
                        .map_err(ServiceError::invalid_state),
                    );
                }
                add_check(
                    "Door input before engraving",
                    cover.map(|(message, cover)| {
                        if let Ok(encoded) = encoded {
                            let lift_pulses_per_mm = profile
                                .focus_step_pulses_per_mm()
                                .filter(|_| snapshot.moves_lift());
                            bsl_job = Some(crate::bsl_runtime::PreparedBslJob {
                                focus_test: project_for_controller.g3_focus_test_step_mm.and_then(
                                    |step| {
                                        let entry = project_for_controller
                                            .layers
                                            .first()?
                                            .entries
                                            .first()?;
                                        Some((
                                            profile.clone(),
                                            entry.galvo.as_ref()?.source_id.clone()?,
                                            step,
                                        ))
                                    },
                                ),
                                plan: snapshot,
                                encoded,
                                cover,
                                lift_pulses_per_mm,
                            });
                        }
                        message
                    }),
                );
                if let Some(message) = job.power_notice {
                    report.advisories.push(PreflightAdvisory {
                        code: "fiber_power_precision".into(),
                        description: "Fiber power uses whole percentages".into(),
                        message,
                        recommended_overscan_mm: None,
                        recommended_speed_mm_min: None,
                    });
                }
                add_check("Run supports the selected sources", job.marking_sources);
                add_check("Marking list instructions", Ok(job.instructions));
                add_check("Galvo job uses a single focus height", job.fixed_focus);
                add_check("Source selection", job.source_selection);
                if let Some(staging) = job.calibrated_staging {
                    add_check("Calibrated list staging", staging);
                }
            }
            Err(error) => add_check("Marking list instructions", Err(error)),
        }
        // Which check stopped the job, kept for a bug report.
        let stopped: Vec<_> = report
            .checks
            .iter()
            .filter(|check| check.category == "controller" && !check.passed)
            .map(|check| json!({ "check": check.description, "message": check.message }))
            .collect();
        if !stopped.is_empty() {
            ctx.record_support_diagnostic(BSL_LOG, "failed", json!({ "job_checks": stopped }));
        }
    }

    // Separate correctable quality advisories from blocking omissions and
    // safety failures. Missing geometry remains a hard stop; overscan and
    // speeds above the profile limit can be corrected or explicitly accepted.
    if !plan.warnings.is_empty() {
        for w in &plan.warnings {
            if w.message.starts_with("Raster overscan is ") {
                if profile.galvo.is_none()
                    && report
                        .advisories
                        .iter()
                        .all(|item| item.code != "raster_overscan")
                    && let Some(advisory) = raster_overscan_advisory(&plan, &profile)
                {
                    report.advisories.push(advisory);
                }
            } else if w.message.starts_with("Requested speed ") {
                if report
                    .advisories
                    .iter()
                    .all(|item| item.code != "speed_limited")
                {
                    report.advisories.push(PreflightAdvisory {
                        code: "speed_limited".to_string(),
                        description: "Requested speed exceeds the machine limit".to_string(),
                        message: w.message.clone(),
                        recommended_overscan_mm: None,
                        recommended_speed_mm_min: Some(profile.max_speed_mm_min),
                    });
                }
            } else {
                report.checks.push(PreflightCheck {
                    category: "planner".to_string(),
                    description: w.message.clone(),
                    passed: false,
                    message: w.message.clone(),
                    detail: None,
                });
                report.outcome = PreflightOutcome::Fail;
            }
        }
    }
    if report.outcome == PreflightOutcome::Pass && !report.advisories.is_empty() {
        report.outcome = PreflightOutcome::PassWithWarnings;
    }

    if !plan.failed_entries.is_empty() {
        for failure in &plan.failed_entries {
            let message = match &failure.reason {
                beambench_planner::PlanEntryFailureReason::ImageMaskSkipped {
                    object_id,
                    message,
                } => format!("Image mask issue on object '{}': {}", object_id, message),
                beambench_planner::PlanEntryFailureReason::OffsetFillTimedOut {
                    iterations,
                    elapsed_ms,
                } => format!(
                    "Offset Fill entry was omitted after timing out at {} iterations ({:.1}s)",
                    iterations,
                    *elapsed_ms as f64 / 1000.0
                ),
                beambench_planner::PlanEntryFailureReason::OffsetFillEmergencyCeiling {
                    iterations,
                } => format!(
                    "Offset Fill entry was omitted after hitting the {}-iteration emergency limit",
                    iterations
                ),
                beambench_planner::PlanEntryFailureReason::DepthMapUnsupported => {
                    beambench_planner::depth::DEPTH_MAP_UNSUPPORTED.to_string()
                }
            };
            report.checks.push(PreflightCheck {
                category: "planner".to_string(),
                description: format!(
                    "Layer {} entry {} was omitted for safety",
                    failure.layer_id,
                    failure.cut_entry_id.as_deref().unwrap_or("unknown")
                ),
                passed: false,
                message,
                detail: None,
            });
        }
        report.outcome = PreflightOutcome::Fail;
    }

    // Tool layer informational check (pre-computed before plan generation)
    if let Some(tool_check) = tool_layer_check {
        report.checks.push(tool_check);
        if report.outcome == PreflightOutcome::Pass {
            report.outcome = PreflightOutcome::PassWithWarnings;
        }
    }
    ctx.emit_event(
        "job.preflight.completed",
        json!({
            "outcome": report.outcome,
            "check_count": report.checks.len(),
        }),
    );
    Ok((
        report,
        Some((plan, project_for_controller, profile, bsl_job)),
    ))
}

/// What job output depends on from the connected session, read under the
/// session lock so the output can be built without it.
enum JobSessionInputs {
    Grbl(Box<job_recovery::GrblRecoveryFacts>),
    Marlin(ControllerDriverId),
    Smoothieware(Option<f64>),
    Ruida,
    Lihuiyu,
    Jcz(Box<JczJobInputs>),
    Bsl(Box<crate::bsl_runtime::PreparedBslJob>),
    XToolM1,
    XToolD1,
    XToolV2(beambench_xtool::XToolV2Model),
    AliencellWifi(String),
    Dsp,
    Galvo,
}

/// Controller output built outside the session lock.
enum BuiltJob {
    Grbl(Box<JobController>),
    Marlin(ControllerDriverId, Vec<String>),
    Smoothieware(Vec<String>),
    Ruida(RuidaCompiledJob),
    Lihuiyu(Vec<LihuiyuCompiledJob>),
    Jcz(Box<JczBuiltJob>),
    Bsl(Box<crate::bsl_runtime::PreparedBslJob>),
    XToolM1(M1CompiledJob),
    XToolD1(D1CompiledJob),
    XToolV2(Box<beambench_xtool::XToolV2CompiledJob>, bool),
    AliencellWifi(AliencellCompiledJob),
    Dsp,
    Galvo,
}

pub fn start_job(ctx: &ServiceContext) -> ServiceResult<JobProgress> {
    start_job_with_options(ctx, &planning::SessionJobOptions::default())
}

pub fn start_job_with_options(
    ctx: &ServiceContext,
    job_options: &planning::SessionJobOptions,
) -> ServiceResult<JobProgress> {
    start_job_with_options_confirming_advisories(ctx, job_options, false)
}

pub fn start_job_with_options_confirming_advisories(
    ctx: &ServiceContext,
    job_options: &planning::SessionJobOptions,
    allow_advisories: bool,
) -> ServiceResult<JobProgress> {
    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    start_job_at_generation(ctx, job_options, allow_advisories, generation)
}

/// The job lock and sleep protection of a job that is about to take over
/// the machine.
pub(crate) struct JobLaunchGate<'a> {
    pub(crate) sleep: Result<crate::power::SleepGuard, String>,
    pub(crate) job_lock: JobLock<'a>,
    /// The Emergency Stop count the launch was checked against.
    pub(crate) estop_generation: u64,
}

/// The checks every job start passes before anything is prepared or sent,
/// then the job lock, held until the job is installed.
pub(crate) fn begin_job_launch(
    ctx: &ServiceContext,
    estop_generation: u64,
) -> ServiceResult<JobLaunchGate<'_>> {
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    force_laser_fire_stop(ctx, "job_start")?;
    // Acquired before any lock: the OS call can block for seconds, and status,
    // jog and E-stop must not wait on it.
    let sleep = crate::power::SleepGuard::acquire();
    let job_lock = lock_job_unless_macro(ctx)?;
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state("Beam Bench is shutting down"));
    }
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job is already active. Cancel or wait for it to finish.",
        ));
    }
    super::galvo_io::require_done_inactive(ctx)?;
    require_test_fire_released(ctx, "Release Test Fire before starting a job.")?;
    Ok(JobLaunchGate {
        sleep,
        job_lock,
        estop_generation,
    })
}

/// Bind a queued remote Start to the stop generation the operator reviewed.
pub fn start_job_at_generation(
    ctx: &ServiceContext,
    job_options: &planning::SessionJobOptions,
    allow_advisories: bool,
    estop_generation: u64,
) -> ServiceResult<JobProgress> {
    let gate = begin_job_launch(ctx, estop_generation)?;
    if let Ok(profile) = active_profile(ctx) {
        enforce_custom_gcode_dialect_live_policy(&profile)?;
    }
    refuse_finished_serial(ctx, job_options)?;

    let session_epoch = ctx.session_epoch.load(Ordering::Acquire);
    let (preflight, preflight_plan) = run_preflight_check_with_plan(ctx, job_options)?;
    match preflight.outcome {
        PreflightOutcome::Pass => {}
        PreflightOutcome::PassWithWarnings if allow_advisories => {}
        PreflightOutcome::PassWithWarnings => {
            return Err(ServiceError::invalid_state(
                "Preflight passed with warnings; resolve warnings before starting the job",
            )
            .with_details(json!({ "preflight": preflight })));
        }
        PreflightOutcome::Fail => {
            return Err(
                ServiceError::invalid_state("Preflight failed; the job cannot be started")
                    .with_details(json!({ "preflight": preflight })),
            );
        }
    }

    let run = preflight_plan.as_ref().and_then(|(_, project, _, _)| {
        run_record_for(
            ctx,
            *project.metadata.project_id.as_uuid(),
            planning::advancing_text_ids(project, job_options),
        )
    });
    launch_preflighted_job(
        ctx,
        gate,
        session_epoch,
        preflight_plan,
        estop_generation,
        None,
        run,
        job_options.pause_between_layers,
    )
}

/// Start a job from a plan that was built elsewhere, through the same checks
/// and launch as a job from the open project. Used for generated jobs such
/// as a material test on a galvo laser. Advisories do not stop it: there is
/// no report on screen to accept them in.
pub(super) fn start_prepared_job(
    ctx: &ServiceContext,
    snapshot: JobSnapshot,
    launch: &super::quality_test::QualityTestLaunch,
) -> ServiceResult<JobProgress> {
    launch.check(ctx)?;
    let estop_generation = launch.generation;
    let gate = begin_job_launch(ctx, estop_generation)?;
    let session_epoch = launch.epoch;
    launch.check(ctx)?;
    let (preflight, preflight_plan) = run_preflight_for_snapshot(ctx, snapshot)?;
    if preflight.outcome == PreflightOutcome::Fail {
        let reasons: Vec<&str> = preflight
            .checks
            .iter()
            .filter(|check| !check.passed)
            .map(|check| check.message.as_str())
            .collect();
        return Err(ServiceError::invalid_state(reasons.join(" "))
            .with_details(json!({ "preflight": preflight })));
    }
    launch_preflighted_job(
        ctx,
        gate,
        session_epoch,
        preflight_plan,
        estop_generation,
        Some(launch),
        // A generated test is not a part of the open project.
        None,
        false,
    )
}

/// Build the controller output for a plan that passed its checks and start
/// it on the connected machine.
#[allow(clippy::too_many_arguments)]
fn launch_preflighted_job(
    ctx: &ServiceContext,
    gate: JobLaunchGate<'_>,
    session_epoch: u64,
    preflight_plan: Option<PreflightPlan>,
    estop_generation: u64,
    test: Option<&super::quality_test::QualityTestLaunch>,
    run: Option<RunRecord>,
    pause_between_layers: bool,
) -> ServiceResult<JobProgress> {
    *ctx.pending_relative_frame_confirmation
        .lock()
        .map_err(|e| lock_err("pending_relative_frame_confirmation", e))? = None;

    let (plan, project_for_gcode, profile, bsl_job) = preflight_plan.ok_or_else(|| {
        ServiceError::invalid_state("Preflight did not produce an executable plan")
    })?;
    enforce_custom_gcode_dialect_live_policy(&profile)?;

    // Build GcodeConfig from the project's persisted optimization + active machine profile.
    // Runtime overlay (current_position) isn't read here — G-code emission
    // only needs the finish-position fields; the planner consumed the
    // runtime overlay upstream via the offset pass.
    let mut gcode_config =
        super::output::build_gcode_config(&project_for_gcode.optimization, &profile);
    if gcode_config
        .custom_dialect
        .as_ref()
        .is_some_and(|d| d.enabled)
    {
        gcode_config.transfer_mode = beambench_core::TransferMode::Synchronous;
    }
    super::output::apply_project_gcode_metadata(&mut gcode_config, &project_for_gcode);
    super::output::validate_rotary_feed_limit(&plan, &profile)
        .map_err(ServiceError::invalid_state)?;

    // Read what the controller output depends on, then build it without the
    // session lock: compiling a large raster takes seconds, and Emergency Stop
    // needs that lock to reach the machine.
    let (output_plan, session_inputs) = {
        let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        ensure_no_emergency_stop_since(ctx, estop_generation)?;
        if let Some(test) = test {
            test.check(ctx)?;
        }
        let session = session_lock
            .as_ref()
            .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
        bind_live_gcode(&mut gcode_config, &profile, session)?;
        let output_plan = controller_output_plan(ctx, &plan, &project_for_gcode, session);
        let work_offset = trusted_gcode_work_offset(ctx, session);
        let inputs = match session {
            MachineSessionHandle::Grbl(session) => {
                if profile.rotary_enabled && !session.capabilities().supports_rotary {
                    return Err(ServiceError::invalid_state(
                        "The connected controller does not support Beam Bench's generic rotary workflow",
                    ));
                }
                super::output::apply_rotary_runtime(
                    &mut gcode_config,
                    &project_for_gcode,
                    &profile,
                    session.last_status(),
                )
                .map_err(ServiceError::invalid_state)?;
                JobSessionInputs::Grbl(Box::new(job_recovery::GrblRecoveryFacts::read(
                    session,
                    ctx.machine_coordinates_valid.load(Ordering::Acquire),
                    work_offset,
                )))
            }
            MachineSessionHandle::Marlin(session) => {
                super::output::apply_rotary_runtime(
                    &mut gcode_config,
                    &project_for_gcode,
                    &profile,
                    session.machine_status(),
                )
                .map_err(ServiceError::invalid_state)?;
                JobSessionInputs::Marlin(session.driver())
            }
            MachineSessionHandle::Smoothieware(session) => {
                super::output::apply_rotary_runtime(
                    &mut gcode_config,
                    &project_for_gcode,
                    &profile,
                    session.machine_status(),
                )
                .map_err(ServiceError::invalid_state)?;
                JobSessionInputs::Smoothieware(session.laser_maximum_s_value())
            }
            MachineSessionHandle::Ruida(_) => JobSessionInputs::Ruida,
            MachineSessionHandle::Lihuiyu(_) => JobSessionInputs::Lihuiyu,
            MachineSessionHandle::Jcz(session) => {
                require_absolute_coordinates_for_galvo(&project_for_gcode)?;
                JobSessionInputs::Jcz(Box::new(session.job_inputs()))
            }
            MachineSessionHandle::XToolM1(_) => JobSessionInputs::XToolM1,
            MachineSessionHandle::XToolD1(_) => JobSessionInputs::XToolD1,
            MachineSessionHandle::XToolV2(session) => JobSessionInputs::XToolV2(session.model()),
            MachineSessionHandle::AliencellWifi(session) => {
                JobSessionInputs::AliencellWifi(session.laser_model().to_string())
            }
            MachineSessionHandle::Dsp(_) => JobSessionInputs::Dsp,
            MachineSessionHandle::Bsl(_) => {
                JobSessionInputs::Bsl(Box::new(bsl_job.ok_or_else(|| {
                    ServiceError::invalid_state("Galvo job was not prepared for this connection.")
                })?))
            }
            MachineSessionHandle::Galvo(_) => JobSessionInputs::Galvo,
        };
        (output_plan, inputs)
    };

    // The previous job's recovery files go now that this job passed its
    // checks: a refused Start keeps them.
    job_recovery::discard_for_new_job(ctx);
    let mut recording = job_recovery::NewJobRecording::none();
    let built = match session_inputs {
        JobSessionInputs::Bsl(prepared) => BuiltJob::Bsl(prepared),
        JobSessionInputs::Grbl(facts) => {
            let new_job = job_recovery::NewGrblJob {
                plan: &plan,
                output_plan: &output_plan,
                project: &project_for_gcode,
                profile: &profile,
                config: &gcode_config,
                advancing_text_ids: run
                    .as_ref()
                    .map_or(&[], |run| run.advancing_text_ids.as_slice()),
            };
            let (job, new_recording) = job_recovery::prepare_grbl_job(&new_job, *facts)?;
            recording = new_recording;
            BuiltJob::Grbl(Box::new(job))
        }
        JobSessionInputs::Marlin(driver) => BuiltJob::Marlin(
            driver,
            acknowledged_gcode_commands_for_profile(driver, &output_plan, gcode_config, &profile)
                .map_err(ServiceError::machine)?,
        ),
        JobSessionInputs::Smoothieware(scale) => BuiltJob::Smoothieware(
            smoothieware_gcode_commands_for_scale(scale, &output_plan, gcode_config)
                .map_err(ServiceError::machine)?,
        ),
        JobSessionInputs::Ruida => BuiltJob::Ruida(
            compile_ruida_execution_plan(&output_plan, &project_for_gcode, &profile)
                .map_err(ServiceError::machine)?,
        ),
        JobSessionInputs::Lihuiyu => BuiltJob::Lihuiyu(
            compile_lihuiyu_execution_plan_stages(
                &output_plan,
                &project_for_gcode,
                &profile,
                pause_between_layers,
            )
            .map_err(ServiceError::machine)?,
        ),
        JobSessionInputs::Jcz(inputs) => {
            if profile.rotary_enabled {
                let rotary_cfg =
                    beambench_galvo::GalvoRotaryConfig::from_profile(&profile, &inputs.settings)
                        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
                BuiltJob::Jcz(Box::new(
                    build_jcz_rotary_mark_job(
                        &inputs,
                        &output_plan,
                        &project_for_gcode.layers,
                        &rotary_cfg,
                    )
                    .map_err(ServiceError::invalid_state)?,
                ))
            } else {
                let cylinder = jcz_cylinder_warp(&project_for_gcode, &profile)?;
                BuiltJob::Jcz(Box::new(
                    build_jcz_mark_job(
                        &inputs,
                        &output_plan,
                        &project_for_gcode.layers,
                        cylinder.as_ref(),
                    )
                    .map_err(ServiceError::invalid_state)?,
                ))
            }
        }
        JobSessionInputs::XToolD1 => BuiltJob::XToolD1(
            compile_d1_job(
                &output_plan,
                &gcode_config,
                d1_compile_config(&profile, false),
            )
            .map_err(ServiceError::invalid_state)?,
        ),
        JobSessionInputs::XToolM1 => {
            let material_thickness_mm = project_for_gcode.material_height_mm.ok_or_else(|| {
                ServiceError::invalid_state(
                    "Set Material Thickness before sending a job to the xTool M1 so Beam Bench can calculate the focus height",
                )
            })?;
            BuiltJob::XToolM1(
                compile_m1_job(
                    &output_plan,
                    &gcode_config,
                    M1CompileConfig {
                        material_thickness_mm,
                        ..M1CompileConfig::default()
                    },
                )
                .map_err(|error| {
                    ServiceError::machine(format!("xTool M1 job prepare failed: {error}"))
                })?,
            )
        }
        JobSessionInputs::XToolV2(model) => {
            let material_thickness_mm =
                resolve_v2_material_thickness_mm(model, project_for_gcode.material_height_mm)
                    .map_err(ServiceError::invalid_state)?;
            let (compiled, is_engraving) = compile_v2_job_for_profile(
                &output_plan,
                &profile,
                model,
                material_thickness_mm,
                Some(&project_for_gcode.layers),
            )
            .map_err(ServiceError::machine)?;
            BuiltJob::XToolV2(Box::new(compiled), is_engraving)
        }
        JobSessionInputs::AliencellWifi(laser_model) => {
            super::output::require_planar_output(
                &output_plan,
                &project_for_gcode.layers,
                "Aliencell",
            )
            .map_err(ServiceError::invalid_state)?;
            BuiltJob::AliencellWifi(
                compile_aliencell_job(&output_plan, &gcode_config, &profile, &laser_model)
                    .map_err(ServiceError::machine)?,
            )
        }
        JobSessionInputs::Dsp => BuiltJob::Dsp,
        JobSessionInputs::Galvo => BuiltJob::Galvo,
    };

    // GRBL jobs are installed and sent by `launch_grbl_job`, which Continue
    // shares.
    let built = match built {
        BuiltJob::Grbl(job) => {
            return launch_grbl_job(ctx, gate, *job, session_epoch, &profile, recording, run);
        }
        other => other,
    };
    let JobLaunchGate {
        sleep,
        mut job_lock,
        estop_generation,
    } = gate;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    if ctx.session_epoch.load(Ordering::Acquire) != session_epoch {
        return Err(ServiceError::invalid_state(
            "The machine connection changed while the job was being prepared. Start the job again.",
        ));
    }
    if let Some(test) = test {
        test.check(ctx)?;
    }
    // Everything that can fail happens before the first byte is sent, so a
    // started job is always tracked.
    clear_retained_terminal_job(ctx)?;
    install_job_resources(ctx, sleep, None, estop_generation, false)?;
    credit_job_to(ctx, run);
    let session = match session_lock.as_mut() {
        Some(session) => session,
        None => {
            clear_job_resources(ctx);
            return Err(ServiceError::invalid_state("Not connected"));
        }
    };
    let started = match (session, built) {
        (MachineSessionHandle::Bsl(session), BuiltJob::Bsl(prepared)) => session
            .start_marking_job(
                *prepared,
                plan.estimated_duration_secs,
                ctx,
                estop_generation,
            )
            .map(ActiveJobHandle::Bsl),
        (MachineSessionHandle::Marlin(session), BuiltJob::Marlin(driver, commands)) => {
            MarlinRuntimeJob::start_with_duration(
                commands,
                session,
                Some(plan.estimated_duration_secs),
            )
            .map(ActiveJobHandle::Marlin)
            .map_err(|error| ServiceError::machine(format!("{driver:?} job start failed: {error}")))
        }
        (MachineSessionHandle::Smoothieware(session), BuiltJob::Smoothieware(commands)) => {
            SmoothiewareRuntimeJob::start_with_duration(
                commands,
                session,
                Some(plan.estimated_duration_secs),
            )
            .map(ActiveJobHandle::Smoothieware)
            .map_err(|error| {
                ServiceError::machine(format!("Smoothieware job start failed: {error}"))
            })
        }
        (MachineSessionHandle::Ruida(session), BuiltJob::Ruida(compiled)) => session
            .start_job(&compiled, false)
            .map(ActiveJobHandle::Ruida)
            .map_err(|error| ServiceError::machine(format!("Ruida job start failed: {error}"))),
        (MachineSessionHandle::Lihuiyu(session), BuiltJob::Lihuiyu(stages)) => session
            .start_staged_job(stages, false)
            .map(ActiveJobHandle::Lihuiyu)
            .map_err(|error| ServiceError::machine(format!("Lihuiyu job start failed: {error}"))),
        (MachineSessionHandle::Jcz(session), BuiltJob::Jcz(built)) => {
            if let Err(error) = super::galvo_io::check_jcz_start_interlocks(session, &profile) {
                Err(ServiceError::invalid_state(error))
            } else {
                session
                    .start_job(*built)
                    .map(ActiveJobHandle::Jcz)
                    .map_err(ServiceError::invalid_state)
            }
        }
        (MachineSessionHandle::XToolD1(session), BuiltJob::XToolD1(compiled)) => {
            // No bed-relative position is reported. Spend this frame proof
            // once, even when the ensuing upload or job is cancelled.
            clear_relative_frame_confirmation(ctx)?;
            start_d1_job(
                ctx,
                &compiled,
                session,
                Some(plan.estimated_duration_secs),
                estop_generation,
            )
        }
        (MachineSessionHandle::XToolM1(session), BuiltJob::XToolM1(compiled)) => {
            XToolM1RuntimeJob::start(&compiled, session, Some(plan.estimated_duration_secs))
                .map(ActiveJobHandle::XToolM1)
                .map_err(|error| {
                    ServiceError::machine(format!("xTool M1 job upload failed: {error}"))
                })
        }
        (MachineSessionHandle::XToolV2(session), BuiltJob::XToolV2(compiled, is_engraving)) => {
            XToolV2RuntimeJob::start(
                &compiled,
                is_engraving,
                session,
                Some(compiled.estimated_secs.max(plan.estimated_duration_secs)),
            )
            .map(ActiveJobHandle::XToolV2)
            .map_err(|error| xtool_v2_upload_error("job", error))
        }
        (MachineSessionHandle::AliencellWifi(session), BuiltJob::AliencellWifi(compiled)) => {
            AliencellRuntimeJob::start_job(&compiled, session, Some(plan.estimated_duration_secs))
                .map(ActiveJobHandle::AliencellWifi)
                .map_err(|error| {
                    ServiceError::machine(format!("Aliencell Wi-Fi job upload failed: {error}"))
                })
        }
        (MachineSessionHandle::Dsp(session), BuiltJob::Dsp) => {
            Ok(ActiveJobHandle::Dsp(session.start_job(&output_plan)))
        }
        (MachineSessionHandle::Galvo(session), BuiltJob::Galvo) => {
            Ok(ActiveJobHandle::Galvo(session.start_job(&output_plan)))
        }
        _ => Err(ServiceError::invalid_state(
            "The machine connection changed while the job was being prepared. Start the job again.",
        )),
    };
    let job = match started {
        Ok(job) => job,
        Err(error) => {
            clear_job_resources(ctx);
            return Err(error);
        }
    };
    let mut progress = job.progress();
    progress.part = part_progress(ctx);
    *job_lock = Some(job);
    drop(session_lock);
    recording.install(ctx);
    drop(job_lock);
    remember_job_progress(ctx, Some(progress.clone()))?;
    ctx.emit_event("job.started", events::job_summary(&progress));
    Ok(progress)
}

/// Install a prepared GRBL job and send its first lines. Shared by Start and
/// Continue. Everything that can fail happens before the first byte is sent,
/// so a started job is always tracked. `recording` is dropped, with whatever
/// that does to its set, if the job does not start.
pub(crate) fn launch_grbl_job(
    ctx: &ServiceContext,
    gate: JobLaunchGate<'_>,
    mut job: JobController,
    session_epoch: u64,
    profile: &MachineProfile,
    recording: job_recovery::NewJobRecording,
    run: Option<RunRecord>,
) -> ServiceResult<JobProgress> {
    let JobLaunchGate {
        sleep,
        mut job_lock,
        estop_generation,
    } = gate;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    if ctx.session_epoch.load(Ordering::Acquire) != session_epoch {
        return Err(ServiceError::invalid_state(
            "The machine connection changed while the job was being prepared. Start the job again.",
        ));
    }
    // Compiling the job can take seconds. A restart or alarm since
    // preflight invalidates the position used to prepare it.
    if let Some(session) = session_lock.as_mut() {
        check_pending_grbl_replies(ctx, session)?;
        require_idle_ready_for_motion(session, "Start")?;
        ensure_no_emergency_stop_since(ctx, estop_generation)?;
    }
    if recording.is_continuation() {
        crate::ops::job_recovery::continue_job::recheck_at_launch(ctx, session_lock.as_ref())?;
    }
    if let Some(MachineSessionHandle::Grbl(session)) = session_lock.as_mut() {
        match recording.saved_overrides() {
            Some((feed, spindle)) => restore_overrides(session, feed, spindle)?,
            None => clear_changed_overrides(session)?,
        }
    }
    clear_retained_terminal_job(ctx)?;
    install_job_resources(ctx, sleep, None, estop_generation, false)?;
    credit_job_to(ctx, run);
    let session = match session_lock.as_mut() {
        Some(MachineSessionHandle::Grbl(session)) => session,
        Some(_) => {
            clear_job_resources(ctx);
            return Err(ServiceError::invalid_state(
                "The machine connection changed while the job was being prepared. Start the job again.",
            ));
        }
        None => {
            clear_job_resources(ctx);
            return Err(ServiceError::invalid_state("Not connected"));
        }
    };
    let separate_status_queries = session.separate_status_queries(profile);
    if let Err(error) = job.start_with_status_query_separation(session, separate_status_queries) {
        let error = ServiceError::machine(format!("Job start failed: {error}"));
        let job = ActiveJobHandle::Grbl(job);
        retain_terminal_job_diagnostic(
            ctx,
            "initial_send_failed",
            Some(job.progress()),
            Some(error.to_string()),
            Some(&job),
            session_lock.as_ref(),
        );
        clear_job_resources(ctx);
        drop(session_lock);
        drop(job_lock);
        // The first batch can already be partially transmitted. Use the
        // same stop/disconnect path as a later streaming failure.
        disconnect_failed_active_job(ctx, error.to_string());
        let _ = remember_job_progress(ctx, None);
        return Err(error);
    }
    let job = ActiveJobHandle::Grbl(job);
    let mut progress = job.progress();
    progress.part = part_progress(ctx);
    *job_lock = Some(job);
    drop(session_lock);
    recording.install(ctx);
    drop(job_lock);
    remember_job_progress(ctx, Some(progress.clone()))?;
    ctx.emit_event("job.started", events::job_summary(&progress));
    Ok(progress)
}

fn failed_job_stop_warning(error: String) -> String {
    format!(
        "[emergency_stop_unconfirmed] The job stopped with an error and Beam Bench could not confirm the machine stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
    )
}

/// Stop and drop the session, returning why the stop attempt failed, if it did.
fn drop_stale_machine_session_reporting(ctx: &ServiceContext) -> Option<String> {
    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let mut session = ctx
        .session
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    stop_stale_session_locked(ctx, &mut session, generation)
}

// Some controllers send a restart banner, a few acknowledgements and
// then the reason for the restart. Inspect only immediately available
// replies. The ordinary pre-reset drain and stop confirmation still run.
fn alarm_after_restart(session: &mut Option<MachineSessionHandle>) -> Option<u8> {
    let Some(MachineSessionHandle::Grbl(grbl)) = session else {
        return None;
    };
    for _ in 0..8 {
        match grbl.poll_response().ok()?? {
            GrblResponse::Alarm(code) => return Some(code),
            GrblResponse::Status(status) if status.run_state == MachineRunState::Alarm => {
                return status.run_substate;
            }
            GrblResponse::Ok | GrblResponse::Message(_) | GrblResponse::Feedback(_) => {}
            _ => break,
        }
    }
    None
}

fn stop_stale_session_locked(
    ctx: &ServiceContext,
    session_lock: &mut Option<MachineSessionHandle>,
    generation: u64,
) -> Option<String> {
    let mut stop_error = None;
    if let Some(MachineSessionHandle::Grbl(session)) = session_lock.as_mut() {
        // A successful write alone cannot tell us whether a paused job
        // is still buffered. Keep the best-effort M5 even if reset fails.
        let _ = session.poll();
        let baseline = session.status_report_count();
        let reset = session.soft_reset().map_err(|error| error.to_string());
        let _ = session.send_command("M5");
        let requested = || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation;
        let mut result =
            reset.and_then(|()| confirm_grbl_reset_until(session, baseline, requested));
        if requested() {
            // The caller cannot take the same serial handle. Give its Stop
            // priority over waiting for a failed job's reset to settle.
            if result.is_err() {
                result = send_grbl_emergency_stop(session).or_else(|initial| {
                    reconnect_and_recheck_grbl_emergency_stop(ctx, session)
                        .map_err(|retry| format!("{initial}. Stop recheck failed: {retry}"))
                });
            }
            let request = ctx.emergency_stop_generation.load(Ordering::Acquire);
            *ctx.failed_grbl_stop
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some((request, result.clone()));
        }
        stop_error = result.err();
    }
    if let Some(session) = session_lock.as_mut()
        && let Err(error) = session.disconnect()
    {
        stop_error.get_or_insert(error);
    }
    super::galvo_io::disarm_foot_pedal(ctx);
    super::galvo_io::finish_done_tracking(ctx, false);
    *session_lock = None;
    if let Ok(mut stop) = ctx.xtool_v2_stop_flag.lock() {
        *stop = None;
    }
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);
    let _ = clear_relative_frame_confirmation(ctx);
    stop_error
}

fn handle_fatal_job_tick_error(ctx: &ServiceContext, message: String) {
    // Taken before the cleanup below; finished once the machine is stopped.
    let recording = job_recovery::take_recorder(ctx);
    let stop_warning = drop_stale_machine_session_reporting(ctx).map(failed_job_stop_warning);

    if let Ok(mut job) = ctx.job.lock() {
        *job = None;
        clear_job_resources(ctx);
    }
    let _ = remember_job_progress(ctx, None);
    ctx.push_error(message.clone());
    ctx.emit_event(
        "job.tick_failed",
        json!({
            "message": message,
        }),
    );
    ctx.emit_event(
        "machine.disconnected",
        json!({ "reason": "job_tick_failed", "stop_warning": stop_warning }),
    );
    // The last periodic bookmark, at most about a second old, is a safe
    // place to continue from.
    if let Some(recorder) = recording {
        recorder.finish();
    }
}

fn disconnect_failed_active_job(ctx: &ServiceContext, message: String) {
    let stop_warning = drop_stale_machine_session_reporting(ctx).map(failed_job_stop_warning);
    report_failed_active_job(ctx, message, stop_warning);
}

fn report_failed_active_job(ctx: &ServiceContext, message: String, stop_warning: Option<String>) {
    ctx.push_error(message);
    ctx.emit_event(
        "machine.disconnected",
        json!({ "reason": "job_failed_while_active", "stop_warning": stop_warning }),
    );
}

/// What a status read learned about the job without waiting for it.
struct JobStatusRead {
    progress: Option<JobProgress>,
    /// The job lock was held elsewhere: Start or Frame is preparing a job, or
    /// the tick loop is mid-step. The machine must not be polled as idle.
    busy: bool,
}

/// How long one macro line may go unanswered before the macro gives up.
/// Homing is the slow case: the controller answers only when it has finished.
const MACRO_LINE_TIMEOUT: Duration = Duration::from_secs(120);
/// How often a caller waiting for the job lock looks again.
const JOB_LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(1);
const MACRO_REPLY_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Stable codes the frontend localizes for macro failures.
pub const MACRO_RUNNING_CODE: &str = "macro_running";
pub const MACRO_LINE_FAILED_CODE: &str = "macro_line_failed";
pub const MACRO_NO_REPLY_CODE: &str = "macro_no_reply";
pub const MACRO_INTERRUPTED_CODE: &str = "macro_interrupted";

/// Send a macro to the controller one line at a time, waiting for each line
/// to be acknowledged before sending the next. Returns how many lines were
/// sent and acknowledged.
///
/// Writing every line at once overruns the controller's small receive
/// buffer, and lines are then lost without any error. Waiting for each `ok`
/// is the one way of sending that is safe for every kind of line, including
/// homing and settings writes.
pub fn run_macro_commands(ctx: &ServiceContext, commands: &[String]) -> ServiceResult<usize> {
    run_macro_commands_within(ctx, commands, MACRO_LINE_TIMEOUT)
}

/// Clears the "macro running" mark when the macro ends, however it ends.
struct MacroRunning<'a>(&'a ServiceContext);

impl Drop for MacroRunning<'_> {
    fn drop(&mut self) {
        self.0.macro_running.store(false, Ordering::Release);
    }
}

fn macro_running_error() -> ServiceError {
    ServiceError::invalid_state(format!(
        "[{MACRO_RUNNING_CODE}] A macro is running. Wait for it to finish, or stop it with Emergency Stop."
    ))
}

type JobLock<'a> = std::sync::MutexGuard<'a, Option<ActiveJobHandle>>;

/// The job lock for an action the user asked for, refused at once while a
/// macro runs.
///
/// A macro holds the job lock until its last line is acknowledged, which can
/// take minutes. Several actions run on the window's main thread, and waiting
/// there would freeze the window with Emergency Stop out of reach. A lock
/// that is busy for any other reason (a job being prepared) is waited for as
/// before.
fn lock_job_unless_macro(ctx: &ServiceContext) -> ServiceResult<JobLock<'_>> {
    loop {
        match ctx.job.try_lock() {
            Ok(job_lock) => return Ok(job_lock),
            Err(std::sync::TryLockError::Poisoned(error)) => return Err(lock_err("job", error)),
            Err(std::sync::TryLockError::WouldBlock) => {
                if ctx.macro_running.load(Ordering::Acquire) {
                    return Err(macro_running_error());
                }
                std::thread::sleep(JOB_LOCK_RETRY_INTERVAL);
            }
        }
    }
}

/// The job lock for Disconnect, which ends a running macro instead of waiting
/// for it. Returns whether a macro was interrupted.
fn lock_job_interrupting_macro(ctx: &ServiceContext) -> ServiceResult<(JobLock<'_>, bool)> {
    let mut interrupted = false;
    loop {
        match ctx.job.try_lock() {
            Ok(job_lock) => return Ok((job_lock, interrupted)),
            Err(std::sync::TryLockError::Poisoned(error)) => return Err(lock_err("job", error)),
            Err(std::sync::TryLockError::WouldBlock) => {
                if ctx.macro_running.load(Ordering::Acquire) {
                    ctx.macro_interrupt_requests.fetch_add(1, Ordering::AcqRel);
                    interrupted = true;
                }
                std::thread::sleep(JOB_LOCK_RETRY_INTERVAL);
            }
        }
    }
}

fn run_macro_commands_within(
    ctx: &ServiceContext,
    commands: &[String],
    line_timeout: Duration,
) -> ServiceResult<usize> {
    if ctx.macro_running.swap(true, Ordering::AcqRel) {
        return Err(macro_running_error());
    }
    let running = MacroRunning(ctx);
    let interrupt_requests = ctx.macro_interrupt_requests.load(Ordering::Acquire);
    // The job lock is held for the whole macro. No job can start part way
    // through, and status reads see the machine as busy, so their idle
    // polling does not take the replies this loop is waiting for.
    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot run a macro while a job is active. Cancel the job or wait for it to finish first.",
        ));
    }
    let stop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let session_epoch = ctx.session_epoch.load(Ordering::Acquire);
    let interrupted = |line: usize| {
        (ctx.emergency_stop_generation.load(Ordering::Acquire) != stop_generation
            || ctx.session_epoch.load(Ordering::Acquire) != session_epoch
            || ctx.macro_interrupt_requests.load(Ordering::Acquire) != interrupt_requests
            || ctx.shutting_down.load(Ordering::Acquire))
        .then(|| {
            ServiceError::invalid_state(format!(
                "[{MACRO_INTERRUPTED_CODE}] The macro was interrupted before line {line} was acknowledged. Later lines were not sent."
            ))
        })
    };
    // The session lock is taken only for one write or one read at a time, so
    // Emergency Stop never waits behind a slow line.
    let with_grbl = |action: &mut dyn FnMut(
        &mut GrblRuntimeSession,
    ) -> Result<Vec<GrblResponse>, GrblError>| {
        let mut session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        match session.as_mut() {
            Some(MachineSessionHandle::Grbl(grbl)) => {
                action(grbl).map_err(|e| ServiceError::machine(e.to_string()))
            }
            Some(_) => Err(ServiceError::invalid_state(
                "Only GRBL sessions support sending arbitrary G-code",
            )),
            None => Err(ServiceError::invalid_state(
                "[machine_not_connected] No active machine session",
            )),
        }
    };
    // Replies to anything sent earlier must not be counted for this macro.
    with_grbl(&mut |grbl| grbl.poll())?;

    let mut acknowledged = 0;
    for (index, command) in commands.iter().enumerate() {
        let line = index + 1;
        if let Some(error) = interrupted(line) {
            return Err(error);
        }
        with_grbl(&mut |grbl| grbl.send_command(command).map(|()| Vec::new()))?;
        let failed = |reason: String| {
            ServiceError::machine(format!(
                "[{MACRO_LINE_FAILED_CODE}] The macro stopped at line {line} ({}): the controller answered {reason}. Later lines were not sent.",
                command.trim()
            ))
        };
        let deadline = Instant::now() + line_timeout;
        'reply: loop {
            if let Some(error) = interrupted(line) {
                return Err(error);
            }
            for response in with_grbl(&mut |grbl| grbl.poll())? {
                match response {
                    GrblResponse::Ok => break 'reply,
                    GrblResponse::Error(code) => return Err(failed(format!("error:{code}"))),
                    GrblResponse::ErrorText(text) => return Err(failed(format!("error: {text}"))),
                    GrblResponse::Alarm(code) => return Err(failed(format!("ALARM:{code}"))),
                    GrblResponse::AlarmText(text) => return Err(failed(format!("ALARM: {text}"))),
                    _ => {}
                }
            }
            if Instant::now() >= deadline {
                return Err(ServiceError::machine(format!(
                    "[{MACRO_NO_REPLY_CODE}] The controller did not answer line {line} ({}) of the macro within {} seconds. Later lines were not sent.",
                    command.trim(),
                    line_timeout.as_secs().max(1)
                )));
            }
            std::thread::sleep(MACRO_REPLY_POLL_INTERVAL);
        }
        acknowledged += 1;
    }
    drop(job_lock);
    drop(running);
    // Show the exchange in the console. A failure here loses nothing sent.
    let _ = ctx.get_console_log(0);
    Ok(acknowledged)
}

/// Job progress for a status read, advancing the job when that is possible
/// without waiting.
///
/// Start and Frame hold the job lock while they plan, which takes seconds on
/// a large job. A status read that waited for it would freeze whatever asked:
/// the window when the question came from its main thread, and with it every
/// command queued behind, Emergency Stop included. So a busy lock is answered
/// from the last progress the job reported.
fn read_job_status(ctx: &ServiceContext) -> ServiceResult<JobStatusRead> {
    match ctx.job.try_lock() {
        Ok(job_lock) => Ok(JobStatusRead {
            progress: tick_job_holding(ctx, job_lock)?,
            busy: false,
        }),
        Err(std::sync::TryLockError::WouldBlock) => Ok(JobStatusRead {
            progress: ctx
                .last_job_progress
                .lock()
                .map_err(|e| lock_err("last_job_progress", e))?
                .clone(),
            busy: true,
        }),
        Err(std::sync::TryLockError::Poisoned(error)) => Err(lock_err("job", error)),
    }
}

/// Job progress for a status read. Never waits for a job being prepared.
pub fn job_progress(ctx: &ServiceContext) -> ServiceResult<Option<JobProgress>> {
    Ok(read_job_status(ctx)?.progress)
}

/// Advance the active job by one step.
pub fn tick_job(ctx: &ServiceContext) -> ServiceResult<Option<JobProgress>> {
    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    tick_job_holding(ctx, job_lock)
}

/// Advance the active job by one step, given the job lock.
///
/// A panic inside a step must not unwind into the caller: it would kill the
/// tick thread with the job still marked running and the machine locks
/// poisoned. It is treated as a fatal tick error instead: the machine is
/// stopped, the session is dropped and the job fails.
fn tick_job_holding(
    ctx: &ServiceContext,
    job_lock: std::sync::MutexGuard<'_, Option<ActiveJobHandle>>,
) -> ServiceResult<Option<JobProgress>> {
    // The guard moves into the step so it is released before the failure
    // path below needs the lock.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        tick_job_step(ctx, job_lock)
    })) {
        Ok(result) => result,
        Err(panic) => Err(fail_job_after_tick_panic(ctx, panic.as_ref())),
    }
}

fn fail_job_after_tick_panic(
    ctx: &ServiceContext,
    panic: &(dyn std::any::Any + Send),
) -> ServiceError {
    let detail = panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
    let message = format!("Job streaming stopped after an internal error: {detail}");
    ctx.recover_machine_locks();
    // Taking the job stops local streaming before the controller is stopped.
    let job = ctx.job.lock().ok().and_then(|mut job| job.take());
    // The crashed step may have left the job half updated, so reading its
    // progress is guarded as well.
    let progress = job
        .as_ref()
        .and_then(|job| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.progress())).ok()
        })
        .map(|mut progress| {
            progress.state = JobState::Failed;
            progress.error_message = Some(message.clone());
            progress
        });
    retain_terminal_job_diagnostic(
        ctx,
        "job_tick_panic",
        progress,
        Some(message.clone()),
        None,
        None,
    );
    handle_fatal_job_tick_error(ctx, message.clone());
    ServiceError::machine(message)
}

fn tick_job_step(
    ctx: &ServiceContext,
    job_lock: std::sync::MutexGuard<'_, Option<ActiveJobHandle>>,
) -> ServiceResult<Option<JobProgress>> {
    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let mut job_lock = job_lock;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;

    let is_frame_job = ctx
        .job_resources
        .lock()
        .ok()
        .is_some_and(|resources| resources.is_frame);
    let mut jcz_interlock_event: Option<&'static str> = None;
    let mut progress = match (&mut *job_lock, &mut *session_lock) {
        (Some(ActiveJobHandle::Jcz(job)), Some(MachineSessionHandle::Jcz(jcz))) => {
            if let Some((event_type, message)) =
                super::galvo_io::check_jcz_running_interlocks(jcz, !is_frame_job)
            {
                let _ = jcz.emergency_stop();
                jcz_interlock_event = Some(event_type);
                let mut stopped = job.progress();
                stopped.state = JobState::Failed;
                stopped.error_message = Some(message);
                Some(stopped)
            } else {
                Some(job.tick(jcz))
            }
        }
        (Some(job), Some(session)) => match job.tick(Some(session)) {
            Ok(progress) => Some(progress),
            Err(err) => {
                let error = ServiceError::machine(err.to_string());
                let message = format!("Job streaming tick failed: {error}");
                retain_terminal_job_diagnostic(
                    ctx,
                    "fatal_tick_error",
                    Some(job.progress()),
                    Some(message.clone()),
                    Some(job),
                    Some(session),
                );
                drop(session_lock);
                drop(job_lock);
                handle_fatal_job_tick_error(ctx, message);
                return Err(error);
            }
        },
        (Some(job), None) => match job.tick(None) {
            Ok(progress) => Some(progress),
            Err(err) => {
                let error = ServiceError::machine(err.to_string());
                let message = format!("Job streaming tick failed: {error}");
                retain_terminal_job_diagnostic(
                    ctx,
                    "fatal_tick_error",
                    Some(job.progress()),
                    Some(message.clone()),
                    Some(job),
                    None,
                );
                drop(session_lock);
                drop(job_lock);
                handle_fatal_job_tick_error(ctx, message);
                return Err(error);
            }
        },
        _ => None,
    };
    if let Some(progress) = progress.as_ref() {
        if progress.state == JobState::Failed
            && let Some(MachineSessionHandle::Grbl(grbl)) = session_lock.as_mut()
        {
            distrust_position_after_grbl_alarm(ctx, grbl);
        }
        job_recovery::note_tick(ctx, progress, session_lock.as_ref());
    }

    if progress
        .as_ref()
        .is_some_and(|p| p.state == JobState::Completed)
    {
        let mut resources = ctx
            .job_resources
            .lock()
            .map_err(|e| lock_err("job_resources", e))?;
        if let Some(frame) = resources.repeat.as_ref()
            && let Some(session) = session_lock.as_mut()
            && !ctx.shutting_down.load(Ordering::Acquire)
            && ctx.emergency_stop_generation.load(Ordering::Acquire) == resources.estop_generation
        {
            // Hold job/session throughout the pass boundary. Stop or disconnect
            // cannot slip between a completion and a queued restart.
            match frame.start(ctx, session, resources.estop_generation) {
                Ok(next) => {
                    if let Some(fingerprint) = ctx
                        .pending_relative_frame_confirmation
                        .lock()
                        .map_err(|e| lock_err("pending_relative_frame_confirmation", e))?
                        .take()
                    {
                        *ctx.relative_frame_confirmation
                            .lock()
                            .map_err(|e| lock_err("relative_frame_confirmation", e))? =
                            Some(fingerprint);
                    }
                    progress = Some(next.progress());
                    *job_lock = Some(next);
                }
                Err(FrameStartError { error, sent }) => {
                    resources.repeat = None;
                    drop(resources);
                    drop(session_lock);
                    let mut message = error.to_string();
                    if !message.starts_with("[emergency_stop_unconfirmed]") {
                        message = format!("Continuous framing stopped: {message}");
                    }
                    if sent {
                        drop(job_lock);
                        handle_fatal_job_tick_error(ctx, message);
                    } else {
                        // Nothing reached the controller; the previous pass
                        // finished cleanly, so keep the connection.
                        *job_lock = None;
                        clear_job_resources(ctx);
                        drop(job_lock);
                        let _ = remember_job_progress(ctx, None);
                        ctx.push_error(message.clone());
                        ctx.emit_event("job.tick_failed", json!({ "message": message }));
                    }
                    return Err(error);
                }
            }
        }
    }

    // A GRBL pause can fail after sending hold but before changing the
    // local session state. Ready alone cannot rule out a buffered job.
    let failed_active_message = progress.as_mut().and_then(|progress| {
        let failed_while_session_active = progress.state == JobState::Failed
            && session_lock.as_ref().is_some_and(|session| {
                matches!(
                    session.session_state(),
                    SessionState::Running | SessionState::Paused
                ) || matches!(session, MachineSessionHandle::Grbl(grbl)
                    if grbl.session_state() == SessionState::Ready)
            });
        failed_while_session_active.then(|| {
            // Decide to stop before draining. A pending alarm must not
            // bypass stop confirmation or replace an unrelated job error.
            if progress
                .error_message
                .as_deref()
                .is_some_and(|s| s.starts_with("[grbl_restart]"))
                && let Some(code) = alarm_after_restart(&mut session_lock)
            {
                progress.error_message = Some(format!("GRBL alarm {code}"));
            }
            progress.error_message.clone().unwrap_or_else(|| {
                "Job failed while the machine session was still active".to_string()
            })
        })
    });

    let mut ended_recording = None;
    let mut completed_run = None;
    if let Some(progress) = progress.as_mut() {
        progress.continuous_frame = continuous_frame_progress(ctx)?;
        progress.part = part_progress(ctx);
        emit_job_progress_if_changed(ctx, progress)?;
        let terminal = matches!(
            progress.state,
            beambench_common::machine::JobState::Completed
                | beambench_common::machine::JobState::Failed
                | beambench_common::machine::JobState::Cancelled
        );
        if terminal {
            let reason = if failed_active_message.is_some() {
                "failed_while_session_active"
            } else {
                "terminal_progress"
            };
            retain_terminal_job_diagnostic(
                ctx,
                reason,
                Some(progress.clone()),
                progress
                    .error_message
                    .clone()
                    .or_else(|| failed_active_message.clone()),
                job_lock.as_ref(),
                session_lock.as_ref(),
            );
            let pending_frame = ctx
                .pending_relative_frame_confirmation
                .lock()
                .map_err(|e| lock_err("pending_relative_frame_confirmation", e))?
                .take();
            if progress.state == beambench_common::machine::JobState::Completed
                && let Some(fingerprint) = pending_frame
            {
                *ctx.relative_frame_confirmation
                    .lock()
                    .map_err(|e| lock_err("relative_frame_confirmation", e))? = Some(fingerprint);
            }
            ended_recording = job_recovery::take_ended(ctx, progress, session_lock.as_ref());
            if progress.state == JobState::Completed
                && let Some(MachineSessionHandle::Grbl(session)) = session_lock.as_mut()
                && let Err(error) = clear_changed_overrides(session)
            {
                // The job itself is done, and the next one checks again.
                tracing::warn!(%error, "could not put speed and power back to 100% after the job");
            }
            *job_lock = None;
            if progress.state == beambench_common::machine::JobState::Completed {
                completed_run = ctx
                    .job_resources
                    .lock()
                    .ok()
                    .and_then(|mut resources| resources.run.take());
            }
            clear_job_resources(ctx);
        }
    }

    let completed_galvo_mark_job = progress
        .as_ref()
        .is_some_and(|p| p.state == beambench_common::machine::JobState::Completed)
        && !is_frame_job
        && matches!(
            session_lock.as_ref(),
            Some(MachineSessionHandle::Jcz(_) | MachineSessionHandle::Bsl(_))
        );

    let terminal_event = progress.as_ref().and_then(|progress| match progress.state {
        beambench_common::machine::JobState::Completed => Some("job.completed"),
        beambench_common::machine::JobState::Failed => Some("job.failed"),
        beambench_common::machine::JobState::Cancelled => Some("job.cancelled"),
        _ => None,
    });

    if terminal_event == Some("job.failed") {
        super::galvo_io::disarm_foot_pedal(ctx);
    }
    if completed_galvo_mark_job {
        super::galvo_io::begin_done_pulse(ctx, &mut session_lock, generation);
    }
    // The terminal job and resources have been removed. Keep exclusive
    // ownership of the port, but release the job lock before waiting for USB.
    drop(job_lock);
    let failed_disconnect = failed_active_message.map(|message| {
        let warning = stop_stale_session_locked(ctx, &mut session_lock, generation)
            .map(failed_job_stop_warning);
        (message, warning)
    });
    drop(session_lock);
    if let Some(ended) = ended_recording {
        ended.close();
    }
    if terminal_event.is_some() {
        remember_job_progress(ctx, None)?;
    }
    // Before the terminal event, so a listener that reloads the project on
    // `job.completed` already sees the new count.
    if let Some(run) = completed_run.as_ref() {
        let laser_secs = progress
            .as_ref()
            .map_or(0.0, |progress| progress.elapsed_secs);
        record_completed_run(ctx, run, laser_secs);
    }
    if let (Some(event_type), Some(progress)) = (terminal_event, progress.as_ref()) {
        ctx.emit_event(event_type, events::job_summary(progress));
    }
    if let Some(event_type) = jcz_interlock_event {
        ctx.emit_event(
            event_type,
            json!({
                "message": progress.as_ref().and_then(|p| p.error_message.clone()),
            }),
        );
    }
    if let Some((message, warning)) = failed_disconnect {
        report_failed_active_job(ctx, message, warning);
    }

    Ok(progress)
}

/// Tick cadence for the active job. Acknowledged-G-code sessions send at
/// most one line per protocol round. GRBL also needs a fast cadence: its
/// 127-byte window is only refilled by `tick_job`, so a 50 ms interval caps
/// throughput far below a normal 115200-baud serial link and starves dense
/// raster motion.
fn job_tick_interval(ctx: &ServiceContext) -> Duration {
    let xtool_m1_job = ctx.job.lock().ok().is_some_and(|guard| {
        matches!(
            guard.as_ref(),
            Some(
                ActiveJobHandle::XToolD1(_)
                    | ActiveJobHandle::XToolM1(_)
                    | ActiveJobHandle::XToolV2(_)
                    | ActiveJobHandle::AliencellWifi(_),
            )
        )
    });
    if xtool_m1_job {
        // The M1 exposes job state through HTTP rather than a streaming
        // serial buffer. Two polls per second is responsive without
        // needlessly loading the embedded controller.
        return Duration::from_millis(500);
    }
    let fast_tick = ctx.job.lock().ok().is_some_and(|guard| {
        matches!(
            guard.as_ref(),
            // Streaming controllers, and the JCZ galvo board, whose job
            // advances by one exchange per tick: the tick rate is the rate
            // the board is fed at.
            Some(
                ActiveJobHandle::Grbl(_)
                    | ActiveJobHandle::Marlin(_)
                    | ActiveJobHandle::Smoothieware(_)
                    | ActiveJobHandle::Jcz(_)
            )
        )
    }) || ctx.session.lock().ok().is_some_and(|guard| {
        // Staged Lihuiyu/Ruida transfers advance one bounded step per tick;
        // their throughput is bounded by this cadence.
        match guard.as_ref() {
            Some(MachineSessionHandle::Lihuiyu(session)) => session.is_transferring(),
            Some(MachineSessionHandle::Ruida(session)) => session.is_uploading(),
            _ => false,
        }
    });
    if fast_tick {
        Duration::from_millis(5)
    } else {
        Duration::from_millis(50)
    }
}

pub fn spawn_job_tick_loop(ctx: Arc<ServiceContext>) {
    if ctx.job_tick_loop_running.swap(true, Ordering::AcqRel) {
        return;
    }

    std::thread::spawn(move || {
        loop {
            match tick_job(&ctx) {
                Ok(Some(progress)) => {
                    if matches!(
                        progress.state,
                        beambench_common::machine::JobState::Completed
                            | beambench_common::machine::JobState::Failed
                            | beambench_common::machine::JobState::Cancelled
                    ) {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    tracing::warn!(error = %err, "tick_job failed");
                    break;
                }
            }

            std::thread::sleep(job_tick_interval(&ctx));
        }

        super::galvo_io::spawn_done_pulse_clear_if_pending(&ctx);
        finish_job_tick_loop(ctx);
    });
}

fn finish_job_tick_loop(ctx: Arc<ServiceContext>) {
    // Publish vacancy before checking for a replacement job. A concurrent start
    // either acquires the flag itself or is picked up by this final check.
    ctx.job_tick_loop_running.store(false, Ordering::Release);
    if ctx.job.lock().is_ok_and(|job| job.is_some()) {
        spawn_job_tick_loop(ctx);
    }
}

pub fn pause_job(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut job_lock = lock_job_unless_macro(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let job = job_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("No active job"))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let mut progress = job.pause(session).map_err(ServiceError::invalid_state)?;
    progress.continuous_frame = continuous_frame_progress(ctx)?;
    progress.part = part_progress(ctx);
    drop(session_lock);
    drop(job_lock);
    remember_job_progress(ctx, Some(progress.clone()))?;
    // A galvo laser reports the pause once its controller shows it, as job progress.
    if progress.state == beambench_common::machine::JobState::Paused {
        ctx.emit_event("job.paused", events::job_summary(&progress));
    }
    Ok(())
}

pub fn resume_job(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut job_lock = lock_job_unless_macro(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let job = job_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("No active job"))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let mut progress = job.resume(session).map_err(ServiceError::invalid_state)?;
    progress.continuous_frame = continuous_frame_progress(ctx)?;
    progress.part = part_progress(ctx);
    drop(session_lock);
    drop(job_lock);
    remember_job_progress(ctx, Some(progress.clone()))?;
    if progress.state == beambench_common::machine::JobState::Running {
        ctx.emit_event("job.resumed", events::job_summary(&progress));
    }
    Ok(())
}

pub fn cancel_job(ctx: &ServiceContext) -> ServiceResult<()> {
    cancel_job_inner(ctx, None)
}

/// A calibration dialog may finish closing after another job has started.
/// Cancel its frame immediately, without interrupting the replacement job.
pub fn cancel_job_if_frame(ctx: &ServiceContext, frame_id: uuid::Uuid) -> ServiceResult<()> {
    cancel_job_inner(ctx, Some(frame_id))
}

fn cancel_job_inner(
    ctx: &ServiceContext,
    expected_frame_id: Option<uuid::Uuid>,
) -> ServiceResult<()> {
    // A crash elsewhere must not leave the machine unstoppable.
    ctx.recover_machine_locks();
    let estop_generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let interrupted_xtool_v2 = expected_frame_id.is_none() && interrupt_xtool_v2(ctx);
    let mut job_lock = lock_job_unless_macro(ctx)?;
    {
        let mut resources = ctx
            .job_resources
            .lock()
            .map_err(|e| lock_err("job_resources", e))?;
        if expected_frame_id.is_some()
            && (job_lock.is_none() || resources.continuous_frame_id != expected_frame_id)
        {
            return Ok(());
        }
        resources.repeat = None;
    }
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let Some(job) = job_lock.as_mut() else {
        // An upload that ended badly can leave a job on the machine that Beam
        // Bench has no record of.
        if let Some(MachineSessionHandle::XToolV2(session)) = session_lock.as_mut()
            && session.has_active_output()
        {
            return session.emergency_stop().map_err(|error| {
                let message = format!(
                    "[emergency_stop_unconfirmed] Beam Bench could not confirm the machine stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
                );
                ctx.push_error(message.clone());
                ServiceError::machine(message)
            });
        }
        if interrupted_xtool_v2
            && ctx.emergency_stop_generation.load(Ordering::Acquire) == estop_generation
            && let Some(MachineSessionHandle::XToolV2(session)) = session_lock.as_mut()
        {
            session.reset_stop_requested();
        }
        return Err(ServiceError::invalid_state("No active job"));
    };
    let Some(session) = session_lock.as_mut() else {
        // Without a connection there is nothing to stop. Drop the stale job
        // now rather than leaving it for the next tick to report as a failure.
        *job_lock = None;
        clear_job_resources(ctx);
        drop(session_lock);
        drop(job_lock);
        remember_job_progress(ctx, None)?;
        return Err(ServiceError::invalid_state("Not connected"));
    };
    if matches!(session, MachineSessionHandle::XToolD1(_)) {
        clear_relative_frame_confirmation(ctx)?;
    }
    // Cancel is a soft reset on GRBL. A reset during motion may lose the step
    // position, and GRBL then reports ALARM 3 (handled below). A machine last
    // seen moving is not trusted even if its controller stays silent. Idle, or
    // paused with the hold finished, keeps the position.
    if let MachineSessionHandle::Grbl(grbl) = session
        && !matches!(
            (
                grbl.last_status().run_state,
                grbl.last_status().run_substate
            ),
            (MachineRunState::Idle, _) | (MachineRunState::Hold, Some(0))
        )
    {
        ctx.machine_coordinates_valid
            .store(false, Ordering::Release);
    }
    let progress = job.cancel(session).map_err(|err| {
        ctx.push_error(format!(
            "Job cancellation failed; stop is not confirmed: {err}"
        ));
        ServiceError::machine(err)
    })?;
    // GRBL cancel writes the reset without waiting for an answer. Confirm it
    // the same way Emergency Stop does, so a dead link is reported instead of
    // a Cancelled job on a machine that may still be running.
    let unconfirmed = match session {
        MachineSessionHandle::Grbl(grbl) => {
            let unconfirmed = send_grbl_emergency_stop(grbl).err();
            if unconfirmed.is_some() {
                ctx.machine_coordinates_valid
                    .store(false, Ordering::Release);
            }
            distrust_position_after_grbl_alarm(ctx, grbl);
            unconfirmed
        }
        _ => None,
    };
    retain_terminal_job_diagnostic(
        ctx,
        "cancelled",
        Some(progress.clone()),
        progress.error_message.clone(),
        Some(job),
        Some(session),
    );
    let ended_recording = job_recovery::take_cancelled(ctx, &progress, Some(session));
    *job_lock = None;
    clear_job_resources(ctx);
    drop(session_lock);
    drop(job_lock);
    if let Some(ended) = ended_recording {
        ended.close();
    }
    remember_job_progress(ctx, None)?;
    ctx.emit_event("job.cancelled", events::job_summary(&progress));
    if let Some(error) = unconfirmed {
        let message = format!(
            "[emergency_stop_unconfirmed] The job was cancelled, but Beam Bench could not confirm the machine stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
        );
        ctx.push_error(message.clone());
        return Err(ServiceError::machine(message));
    }
    Ok(())
}

pub fn finish_framing(ctx: &ServiceContext, frame_id: uuid::Uuid) -> ServiceResult<()> {
    let mut resources = ctx
        .job_resources
        .lock()
        .map_err(|e| lock_err("job_resources", e))?;
    if resources.continuous_frame_id == Some(frame_id) {
        // The active lap owns its return path and completion barrier. Only
        // disarm the next lap; sending any motion here would race that path.
        resources.repeat = None;
    }
    Ok(())
}

/// No frame is running that an update could reach: it has not started yet,
/// it is finishing, or it has stopped. The app tells these apart by whether
/// it still shows the frame as running.
pub(crate) fn frame_not_running() -> ServiceError {
    ServiceError::invalid_state("[frame_not_running] Framing has stopped.")
        .with_details(json!({ "kind": "frame_not_running" }))
}

/// Have the continuous galvo frame `frame_id` trace the open project as it
/// is now, from its next lap on. `false` when its outline has not changed.
///
/// The new outline goes through the planning and every check a frame start
/// runs. One that is refused leaves the frame tracing the outline it has. A
/// frame that is finishing, or that an emergency stop ended, is never
/// started again from here.
pub fn update_frame(
    ctx: &ServiceContext,
    frame_id: uuid::Uuid,
    project_id: uuid::Uuid,
    frame_mode: &str,
    selected_object_ids: &[String],
    feed_rate: Option<f64>,
) -> ServiceResult<bool> {
    let stopped = frame_not_running;
    let follows = |resources: &crate::job_lifecycle::JobResources| {
        resources.continuous_frame_id == Some(frame_id)
            && matches!(resources.repeat, Some(PreparedFrame::Jcz(_)))
            && !ctx.shutting_down.load(Ordering::Acquire)
            && ctx.emergency_stop_generation.load(Ordering::Acquire) == resources.estop_generation
    };
    if !follows(
        &*ctx
            .job_resources
            .lock()
            .map_err(|e| lock_err("job_resources", e))?,
    ) {
        return Err(stopped());
    }
    let frame_feed_rate = feed_rate.unwrap_or(DEFAULT_MOVE_FEED_RATE_MM_MIN);
    require_positive_finite(frame_feed_rate, "feed_rate")?;
    let project = planning::current_project(ctx)?;
    // The frame of one project never takes the outline of another, however
    // late an update for it arrives.
    if project.metadata.project_id.as_uuid() != &project_id {
        return Err(ServiceError::invalid_state(
            "The open project changed while framing.",
        ));
    }
    let profile = active_profile(ctx)?;
    require_absolute_coordinates_for_galvo(&project)?;
    let subject = frame_subject(&project, selected_object_ids)?;
    // A galvo frame is traced by the pointer with the source closed, always.
    let (frame_plan, _) = plan_frame_motion(
        ctx,
        &project,
        &profile,
        frame_mode,
        &subject,
        0.0,
        frame_feed_rate,
    )?;
    // The session lock is let go before the job's resources are taken: a
    // tick takes them in that order while it holds the job.
    let built = {
        let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        let Some(session @ MachineSessionHandle::Jcz(jcz)) = session_lock.as_ref() else {
            return Err(stopped());
        };
        let output_plan = controller_output_plan(ctx, &frame_plan, &project, session);
        let cylinder = jcz_cylinder_warp(&project, &profile)?;
        build_jcz_frame_job(&jcz.job_inputs(), &output_plan, cylinder.as_ref())
            .map_err(ServiceError::invalid_state)?
    };
    let mut resources = ctx
        .job_resources
        .lock()
        .map_err(|e| lock_err("job_resources", e))?;
    if !follows(&resources) {
        return Err(stopped());
    }
    if let Some(PreparedFrame::Jcz(traced)) = resources.repeat.as_ref()
        && traced.job == built.job
    {
        return Ok(false);
    }
    resources.repeat = Some(PreparedFrame::Jcz(Box::new(built)));
    Ok(true)
}

/// Which objects to include in frame job bounds and physical frame motion.
fn frame_objects(
    project: &Project,
    selected_object_ids: &[String],
) -> ServiceResult<(
    Vec<beambench_core::ProjectObject>,
    Vec<beambench_core::ProjectObject>,
)> {
    let (bounds_objects, physical_objects): (Vec<_>, Vec<_>) = if selected_object_ids.is_empty() {
        let frameable: Vec<_> = project
            .objects
            .iter()
            .filter(|object| object_contributes_to_job(project, object))
            .cloned()
            .collect();
        (frameable.clone(), frameable)
    } else {
        let selected = planning::selected_objects_with_children(project, selected_object_ids);
        let physical = selected
            .iter()
            .filter(|object| !matches!(object.data, ObjectData::Group { .. }))
            .cloned()
            .collect();
        (selected, physical)
    };
    if physical_objects.is_empty() {
        return Err(ServiceError::invalid_state("No objects to frame"));
    }
    let physical_objects = physical_objects
        .into_iter()
        .map(|object| {
            if matches!(object.data, ObjectData::VirtualClone { .. }) {
                project.resolve_clone(&object).ok_or_else(|| {
                    ServiceError::invalid_state("Cannot frame a clone whose source is missing")
                })
            } else {
                Ok(object)
            }
        })
        .collect::<ServiceResult<Vec<_>>>()?;
    Ok((bounds_objects, physical_objects))
}

/// The corners of the outline stretched tight around `objects`, in order.
/// Empty when the objects have no area to go around.
pub(crate) fn rubber_band_points(objects: &[beambench_core::ProjectObject]) -> Vec<Point2D> {
    beambench_core::rubber_band_outline(objects)
        .subpaths
        .first()
        .map(|sp| {
            sp.commands
                .iter()
                .filter_map(|cmd| match cmd {
                    beambench_common::path::PathCommand::MoveTo { x, y }
                    | beambench_common::path::PathCommand::LineTo { x, y } => {
                        Some(Point2D::new(*x, *y))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The outline stretched tight around everything a whole-job frame goes around.
pub(crate) fn job_rubber_band_points(project: &Project) -> ServiceResult<Vec<Point2D>> {
    let (_, physical_objects) = frame_objects(project, &[])?;
    Ok(rubber_band_points(&physical_objects))
}

/// The closed loop that traces the real edges of everything a whole-job
/// frame goes around.
pub(crate) fn job_contour_loop(project: &Project) -> ServiceResult<Vec<Point2D>> {
    let (_, physical_objects) = frame_objects(project, &[])?;
    planning::contour_loop(&physical_objects)
}

fn world_bounds_of(objects: &[beambench_core::ProjectObject]) -> Option<Bounds> {
    objects
        .iter()
        .map(|object| {
            beambench_core::vector::convert::object_to_world_vecpath(object)
                .and_then(|path| path.visual_bounds())
                .unwrap_or_else(|| object.world_bounds())
        })
        .reduce(|acc, bounds| acc.union(&bounds))
}

fn bounds_of(objects: &[beambench_core::ProjectObject]) -> Bounds {
    objects
        .iter()
        .map(beambench_core::ProjectObject::world_bounds)
        .reduce(|a, b| a.union(&b))
        .unwrap_or_else(|| Bounds::new(Point2D::zero(), Point2D::zero()))
}

/// True when framing would run with the laser on at low power: asked for,
/// or set on the active machine profile.
pub fn framing_fires_laser(ctx: &ServiceContext, laser_on_override: bool) -> ServiceResult<bool> {
    Ok(laser_on_override || active_profile(ctx)?.laser_on_when_framing)
}

fn frame_power_percent(laser_on_override: bool, profile: &MachineProfile) -> f64 {
    if laser_on_override || profile.laser_on_when_framing {
        1.0
    } else {
        0.0
    }
}

pub(crate) fn ensure_no_emergency_stop_since(
    ctx: &ServiceContext,
    generation: u64,
) -> ServiceResult<()> {
    if ctx.emergency_stop_generation.load(Ordering::Acquire) != generation {
        return Err(ServiceError::invalid_state(
            "[job_preparation_stopped] Emergency stop was pressed while the job was being prepared. Nothing was sent.",
        ));
    }
    Ok(())
}

/// Call only while holding `job`. Reports a sleep-protection failure only for
/// a job that actually started.
pub(crate) fn install_job_resources(
    ctx: &ServiceContext,
    sleep: Result<crate::power::SleepGuard, String>,
    repeat: Option<PreparedFrame>,
    estop_generation: u64,
    is_frame: bool,
) -> ServiceResult<Option<ContinuousFrameProgress>> {
    let sleep = match sleep {
        Ok(guard) => Some(guard),
        Err(error) => {
            let message = format!(
                "[sleep_protection_failed] Could not prevent computer sleep during this job. Keep the computer awake until the job ends. {error}"
            );
            ctx.push_error(message.clone());
            ctx.emit_event("job.sleep_protection_failed", json!({ "message": message }));
            None
        }
    };
    let resources = crate::job_lifecycle::JobResources {
        _sleep: sleep,
        continuous_frame_id: repeat.as_ref().map(|_| uuid::Uuid::new_v4()),
        repeat,
        estop_generation,
        is_frame,
        red_dot_alignment: false,
        run: None,
    };
    let continuous_frame = resources.continuous_frame();
    *ctx.job_resources
        .lock()
        .map_err(|e| lock_err("job_resources", e))? = resources;
    Ok(continuous_frame)
}

pub(crate) fn clear_job_resources(ctx: &ServiceContext) {
    // Call only while holding `job`, so cleanup cannot release a new job's guard.
    if let Ok(mut resources) = ctx.job_resources.lock() {
        *resources = Default::default();
    }
    // A recorder never outlives its job. The paths with their own hook have
    // already taken it; on the others its set keeps the last bookmark.
    job_recovery::release_after_job_cleared(ctx);
}

/// Safety messages keep their tag at the front, where the app looks for it.
fn xtool_v2_upload_error(what: &str, error: String) -> ServiceError {
    ServiceError::machine(if error.starts_with("[emergency_stop_unconfirmed]") {
        error
    } else {
        format!("xTool V2 {what} upload failed: {error}")
    })
}

pub(crate) enum PreparedFrame {
    Grbl {
        plan: ExecutionPlan,
        config: Box<beambench_grbl::GcodeConfig>,
        separate_status_queries: bool,
    },
    Marlin(Vec<String>, f64),
    Smoothieware(Vec<String>, f64),
    Ruida(RuidaCompiledJob),
    Lihuiyu(LihuiyuCompiledJob),
    Jcz(Box<JczBuiltJob>),
    XToolD1(D1CompiledJob),
    XToolV2(XToolV2CompiledFrame),
    AliencellWifi(AliencellCompiledFrame),
    Dsp,
    Galvo,
}

pub(crate) struct FrameStartError {
    error: ServiceError,
    /// True when part of the frame may already be in the controller.
    sent: bool,
}

impl From<ServiceError> for FrameStartError {
    fn from(error: ServiceError) -> Self {
        Self { error, sent: false }
    }
}

impl PreparedFrame {
    fn start(
        &self,
        ctx: &ServiceContext,
        session: &mut MachineSessionHandle,
        estop_generation: u64,
    ) -> Result<ActiveJobHandle, FrameStartError> {
        ensure_no_emergency_stop_since(ctx, estop_generation)?;
        match (self, &mut *session) {
            (
                Self::Grbl {
                    plan,
                    config,
                    separate_status_queries,
                },
                MachineSessionHandle::Grbl(grbl),
            ) => {
                let mut job = JobController::prepare(plan, config)
                    .map_err(|e| ServiceError::machine(format!("Frame prepare failed: {e}")))?;
                ensure_no_emergency_stop_since(ctx, estop_generation)?;
                if let Err(error) =
                    job.start_with_status_query_separation(grbl, *separate_status_queries)
                {
                    let error = ServiceError::machine(format!("Frame start failed: {error}"));
                    let job = ActiveJobHandle::Grbl(job);
                    retain_terminal_job_diagnostic(
                        ctx,
                        "initial_send_failed",
                        Some(job.progress()),
                        Some(error.to_string()),
                        Some(&job),
                        Some(session),
                    );
                    return Err(FrameStartError { error, sent: true });
                }
                Ok(ActiveJobHandle::Grbl(job))
            }
            (Self::XToolD1(compiled), MachineSessionHandle::XToolD1(session)) => {
                start_d1_job(ctx, compiled, session, None, estop_generation).map_err(|error| {
                    FrameStartError {
                        error,
                        sent: session.has_pending_file(),
                    }
                })
            }
            (Self::XToolV2(compiled), MachineSessionHandle::XToolV2(session)) => {
                XToolV2RuntimeJob::start_frame(compiled, session)
                    .map(ActiveJobHandle::XToolV2)
                    .map_err(|error| FrameStartError {
                        error: xtool_v2_upload_error("frame", error),
                        // The upload stops the machine itself. If that is not
                        // confirmed, the connection must stay so Cancel can retry.
                        sent: false,
                    })
            }
            (Self::AliencellWifi(compiled), MachineSessionHandle::AliencellWifi(session)) => {
                AliencellRuntimeJob::start_frame(compiled, session)
                    .map(ActiveJobHandle::AliencellWifi)
                    .map_err(|error| FrameStartError {
                        error: ServiceError::machine(format!(
                            "Aliencell Wi-Fi frame upload failed: {error}"
                        )),
                        sent: true,
                    })
            }
            (Self::Marlin(commands, duration), MachineSessionHandle::Marlin(session)) => {
                MarlinRuntimeJob::start_with_duration(commands.clone(), session, Some(*duration))
                    .map(ActiveJobHandle::Marlin)
                    .map_err(|e| ServiceError::machine(e).into())
            }
            (
                Self::Smoothieware(commands, duration),
                MachineSessionHandle::Smoothieware(session),
            ) => SmoothiewareRuntimeJob::start_with_duration(
                commands.clone(),
                session,
                Some(*duration),
            )
            .map(ActiveJobHandle::Smoothieware)
            .map_err(|e| ServiceError::machine(e).into()),
            (Self::Ruida(compiled), MachineSessionHandle::Ruida(session)) => session
                .start_job(compiled, true)
                .map(ActiveJobHandle::Ruida)
                .map_err(|e| ServiceError::machine(e).into()),
            (Self::Lihuiyu(compiled), MachineSessionHandle::Lihuiyu(session)) => session
                .start_job(compiled, true)
                .map(ActiveJobHandle::Lihuiyu)
                .map_err(|e| ServiceError::machine(e).into()),
            (Self::Jcz(built), MachineSessionHandle::Jcz(session)) => session
                .start_job((**built).clone())
                .map(ActiveJobHandle::Jcz)
                .map_err(|e| ServiceError::invalid_state(e).into()),
            (Self::Dsp, MachineSessionHandle::Dsp(session)) => {
                Ok(ActiveJobHandle::Dsp(session.frame_job()))
            }
            (Self::Galvo, MachineSessionHandle::Galvo(session)) => {
                Ok(ActiveJobHandle::Galvo(session.frame_job()))
            }
            _ => Err(ServiceError::invalid_state(
                "Frame no longer matches the connected controller",
            )
            .into()),
        }
    }
}

/// Start a closed frame at the nearest point on its boundary. For a job
/// origin on an edge, this closes the lap at the placement point itself,
/// without retracing an edge to return there between continuous passes.
fn position_frame_start(plan: &mut beambench_planner::ExecutionPlan, target: Point2D) {
    let Some(path) = plan.segments.iter_mut().find_map(|segment| match segment {
        beambench_planner::PlanSegment::Frame { path, .. } => Some(path),
        _ => None,
    }) else {
        return;
    };
    if path.len() < 3 || path.first() != path.last() {
        return;
    }
    let nearest = path
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| {
            let dx = pair[1].x - pair[0].x;
            let dy = pair[1].y - pair[0].y;
            let length_squared = dx * dx + dy * dy;
            if length_squared <= f64::EPSILON {
                return None;
            }
            let t = (((target.x - pair[0].x) * dx + (target.y - pair[0].y) * dy) / length_squared)
                .clamp(0.0, 1.0);
            let point = Point2D::new(pair[0].x + t * dx, pair[0].y + t * dy);
            Some((index, point, point.distance_to(&target)))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2));
    let Some((edge, first, _)) = nearest else {
        return;
    };
    let count = path.len() - 1;
    let mut reordered = Vec::with_capacity(count + 2);
    reordered.push(first);
    for offset in 1..=count {
        let point = path[(edge + offset) % count];
        if reordered.last().unwrap().distance_to(&point) > 1e-9 {
            reordered.push(point);
        }
    }
    if reordered.last().unwrap().distance_to(&first) > 1e-9 {
        reordered.push(first);
    }
    *path = reordered;
    if let Some(beambench_planner::PlanSegment::Travel { start, end }) = plan.segments.first_mut() {
        *start = first;
        *end = first;
    }
}

pub fn frame_job(
    ctx: &ServiceContext,
    frame_mode: &str,
    selected_object_ids: &[String],
    laser_on_override: bool,
    feed_rate: Option<f64>,
) -> ServiceResult<JobProgress> {
    frame_job_with_visible_source(
        ctx,
        frame_mode,
        selected_object_ids,
        laser_on_override,
        feed_rate,
        None,
    )
}

pub fn frame_job_with_visible_source(
    ctx: &ServiceContext,
    frame_mode: &str,
    selected_object_ids: &[String],
    laser_on_override: bool,
    feed_rate: Option<f64>,
    use_visible_source: Option<bool>,
) -> ServiceResult<JobProgress> {
    frame_job_with_policy(
        ctx,
        frame_mode,
        selected_object_ids,
        laser_on_override,
        feed_rate,
        false,
        None,
        use_visible_source.unwrap_or(true),
    )
}

/// Remote framing is one laser-off pass, regardless of a host profile's local
/// laser-on/continuous framing preferences or custom job start/end commands.
pub fn frame_job_laser_off_once(
    ctx: &ServiceContext,
    selected_object_ids: &[String],
    estop_generation: u64,
) -> ServiceResult<JobProgress> {
    frame_job_with_policy(
        ctx,
        "rectangular",
        selected_object_ids,
        false,
        None,
        true,
        Some(estop_generation),
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn frame_job_with_policy(
    ctx: &ServiceContext,
    frame_mode: &str,
    selected_object_ids: &[String],
    laser_on_override: bool,
    feed_rate: Option<f64>,
    laser_off_once: bool,
    expected_generation: Option<u64>,
    use_visible_source: bool,
) -> ServiceResult<JobProgress> {
    let requested_at = chrono::Utc::now();
    let mut context = json!({
        "requested_at": requested_at.to_rfc3339(),
        "frame_mode": frame_mode.chars().take(64).collect::<String>(),
        "selected_object_count": selected_object_ids.len(),
        "laser_on_override": laser_on_override,
        "laser_off_once": laser_off_once,
        "feed_rate": feed_rate.unwrap_or(DEFAULT_MOVE_FEED_RATE_MM_MIN),
        "session_epoch": ctx.session_epoch.load(Ordering::Acquire),
        "document_epoch": ctx.document_epoch.load(Ordering::Acquire),
        "machine_coordinates_valid": ctx.machine_coordinates_valid.load(Ordering::Acquire),
    });
    // Observation must never wait for document/session locks or gate motion.
    if let Ok(project) = ctx.project.try_lock()
        && let Some(project) = project.as_ref()
    {
        context["start_from"] = json!(project.start_from);
        context["job_origin"] = json!(project.job_origin);
        context["workspace_origin"] = json!(project.workspace.origin);
    }
    if let Ok(settings) = ctx.settings.try_lock()
        && let Some(profile) = settings
            .machine_profiles
            .iter()
            .find(|profile| Some(profile.id) == settings.active_profile_id)
    {
        context["profile_homing_enabled"] = json!(profile.homing_enabled);
        context["profile_rotary_enabled"] = json!(profile.rotary_enabled);
        context["profile_laser_on_when_framing"] = json!(profile.laser_on_when_framing);
        context["profile_frame_continuously"] = json!(profile.frame_continuously);
    }
    if let Ok(session) = ctx.session.try_lock()
        && let Some(session) = session.as_ref()
    {
        context["session_state"] = json!(session.session_state());
        context["machine_status"] = json!(session.machine_status());
        if let MachineSessionHandle::Grbl(grbl) = session {
            context["controller_homing_enabled"] = json!(grbl.settings().get(22));
        }
    }
    record_frame_attempt(ctx, context, requested_at, || {
        start_frame_with_policy(
            ctx,
            frame_mode,
            selected_object_ids,
            laser_on_override,
            feed_rate,
            laser_off_once,
            expected_generation,
            use_visible_source,
        )
    })
}

/// Record a frame start in the frame diagnostics: the request, then how it
/// ended, with the job and session evidence available at that point.
fn record_frame_attempt(
    ctx: &ServiceContext,
    mut context: serde_json::Value,
    requested_at: chrono::DateTime<chrono::Utc>,
    start: impl FnOnce() -> ServiceResult<JobProgress>,
) -> ServiceResult<JobProgress> {
    ctx.record_frame_diagnostic("requested", context.clone());
    let result = start();
    match &result {
        Ok(progress) => {
            context["progress"] = json!(progress);
            if let Ok(job) = ctx.job.try_lock()
                && let Some(job) = job.as_ref()
            {
                context["job_console"] = json!(job.console_entries(TERMINAL_JOB_CONSOLE_LIMIT));
            }
        }
        Err(error) => {
            context["error"] = json!(error);
            // A partial initial write can already have disconnected the session.
            // Preserve the richer evidence captured before that teardown.
            if let Ok(terminal) = ctx.last_terminal_job.try_lock()
                && let Some(terminal) = terminal.as_ref()
                && terminal.reason == "initial_send_failed"
                && terminal.error.as_deref() == Some(error.message.as_str())
                && chrono::DateTime::parse_from_rfc3339(&terminal.captured_at)
                    .is_ok_and(|time| time >= requested_at)
            {
                context["terminal_job"] = json!(terminal);
            }
        }
    }
    let result_epoch = ctx.session_epoch.load(Ordering::Acquire);
    context["result_session_epoch"] = json!(result_epoch);
    if context["session_epoch"] == json!(result_epoch)
        && let Ok(session) = ctx.session.try_lock()
        && let Some(session) = session.as_ref()
    {
        context["session_console"] = json!(session.console_entries(TERMINAL_JOB_CONSOLE_LIMIT));
    }
    ctx.record_frame_diagnostic(
        if result.is_ok() {
            "started"
        } else {
            "rejected"
        },
        context,
    );
    result
}

/// The positioning light of a galvo can follow artwork edges quickly enough
/// to show them. A moving head cannot. A galvo laser frames from its own card, and
/// says so where every frame mode reaches it.
fn require_galvo_for_traced_frame(session: &MachineSessionHandle) -> ServiceResult<()> {
    if matches!(
        session,
        MachineSessionHandle::Jcz(_)
            | MachineSessionHandle::Galvo(_)
            | MachineSessionHandle::Bsl(_)
    ) {
        return Ok(());
    }
    Err(ServiceError::invalid_state(
        "[frame_trace_galvo_only] The Trace frame is for galvo lasers. Use the Outline or Box frame instead.",
    )
    .with_details(json!({ "kind": "frame_trace_galvo_only" })))
}

/// The objects a frame was asked to go around, as the app sends them: none
/// given is the whole job, and a selection with nothing in it is refused
/// instead of quietly framing everything.
pub fn frame_selection(selected_object_ids: Option<Vec<String>>) -> ServiceResult<Vec<String>> {
    match selected_object_ids {
        Some(ids) if ids.is_empty() => Err(ServiceError::invalid_state(
            "[frame_nothing_selected] Select something to frame, or switch Selection only off.",
        )
        .with_details(json!({ "kind": "frame_nothing_selected" }))),
        ids => Ok(ids.unwrap_or_default()),
    }
}

/// What a frame goes around: the objects and the area they cover.
pub(crate) struct FrameSubject {
    pub(crate) physical_objects: Vec<beambench_core::ProjectObject>,
    raw_bounds: Bounds,
    pub(crate) physical_bounds: Bounds,
}

pub(crate) fn frame_subject(
    project: &Project,
    selected_object_ids: &[String],
) -> ServiceResult<FrameSubject> {
    let (bounds_objects, physical_objects) = frame_objects(project, selected_object_ids)?;
    let raw_bounds = if selected_object_ids.is_empty() {
        calculate_job_origin_bounds(project).unwrap_or_else(|| bounds_of(&physical_objects))
    } else {
        bounds_of(&bounds_objects)
    };
    let physical_bounds = world_bounds_of(&physical_objects)
        .ok_or_else(|| ServiceError::invalid_state("No geometry to frame"))?;
    Ok(FrameSubject {
        physical_objects,
        raw_bounds,
        physical_bounds,
    })
}

/// The frame's path where the job will run, checked against the project
/// workspace and the machine, and the area it covers. Nothing is sent.
fn plan_frame_motion(
    ctx: &ServiceContext,
    project: &Project,
    profile: &MachineProfile,
    frame_mode: &str,
    subject: &FrameSubject,
    frame_power: f64,
    frame_feed_rate: f64,
) -> ServiceResult<(ExecutionPlan, Bounds)> {
    let FrameSubject {
        physical_objects,
        raw_bounds,
        physical_bounds,
    } = subject;
    let raw_bounds = *raw_bounds;
    let mut frame_plan = match frame_mode {
        "rubber_band" => {
            let hull_points = rubber_band_points(physical_objects);
            build_hull_frame_plan(&hull_points, physical_bounds, frame_power, frame_feed_rate)
        }
        "contour" => build_hull_frame_plan(
            &planning::contour_loop(physical_objects)?,
            physical_bounds,
            frame_power,
            frame_feed_rate,
        ),
        _ => build_frame_plan(physical_bounds, frame_power, frame_feed_rate),
    };

    // Apply the same coordinate transforms the real plan uses so the frame
    // traces the area the actual job will engrave.
    if project.start_from == StartFromMode::UserOrigin && project.user_origin.is_none() {
        return Err(ServiceError::invalid_state(
            "[user_origin_not_set] User Origin is selected, but no user origin has been set. Move the laser to the intended origin and choose Set Here before framing.",
        )
        .with_details(json!({ "kind": "user_origin_not_set" })));
    }

    if let Some(alignment) = crate::ops::print_and_cut::active_alignment(ctx)? {
        beambench_planner::apply_transform_to_segments(
            &mut frame_plan.segments,
            &alignment,
            beambench_planner::RasterRotationPolicy::RotateScanAngle,
        )
        .map_err(|err| ServiceError::invalid_state(err.to_string()))?;
        let display_unit = ctx
            .settings
            .lock()
            .map_err(|e| lock_err("settings", e))?
            .display_unit;
        beambench_planner::validate_transformed_canvas_bounds(
            &frame_plan.segments,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        )
        .map_err(|error| match error {
            PlannerError::BoundsExceeded(violation) => {
                planning::bounds_exceeded_error(project, violation, display_unit)
            }
            other => ServiceError::invalid_state(format!("Frame validation failed: {other}")),
        })?;
    }

    apply_workspace_origin_transform(
        &mut frame_plan.segments,
        project.workspace.origin,
        project.workspace.bed_width_mm,
        project.workspace.bed_height_mm,
    );

    let (current_pos, coordinates_trusted) = {
        let runtime = ctx
            .optimization_runtime
            .lock()
            .map_err(|e| lock_err("optimization_runtime", e))?;
        (runtime.current_position, runtime.coordinates_trusted)
    };

    let pointer_offset = profile.active_laser_offset_mm();
    let framing_with_beam = frame_power > 0.0;

    if project.start_from == StartFromMode::CurrentPosition && current_pos.is_none() {
        return Err(ServiceError::invalid_state(
            "[current_position_unavailable] Current Position requires a connected machine with a reported work position.",
        )
        .with_details(json!({ "kind": "current_position_unavailable" })));
    } else if project.start_from == StartFromMode::AbsoluteCoords {
        // In Absolute Coordinates the bed coordinate system is referenced to
        // the burning laser beam. During laser-off framing, shift by -offset
        // so the offset pointer traces the exact area the beam will burn.
        if !framing_with_beam && let Some((ox, oy)) = pointer_offset {
            translate_segments(&mut frame_plan.segments, -ox, -oy);
        }
    } else {
        // Anchor the frame in controller work space:
        // - Laser-off framing traces with the pointer, which is already at
        //   `target` (zero shift).
        // - Laser-on framing traces with the burning beam, so it shifts to
        //   `target + pointer_offset` to match the burn placement.
        // In both cases the head returns to unshifted `target` so the pointer
        // stays on the placement origin for subsequent Frame/Start runs.
        let content_bounds = transform_bounds_for_origin(
            &raw_bounds,
            project.workspace.origin,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        );
        let target = if project.start_from == StartFromMode::CurrentPosition {
            current_pos.unwrap_or((0.0, 0.0))
        } else {
            project.user_origin.unwrap_or((0.0, 0.0))
        };
        let frame_anchor = if framing_with_beam && let Some((ox, oy)) = pointer_offset {
            (target.0 + ox, target.1 + oy)
        } else {
            target
        };
        anchor_segments_to_target_for_origin(
            &mut frame_plan.segments,
            project.job_origin,
            &content_bounds,
            project.workspace.origin,
            frame_anchor,
        );
        position_frame_start(
            &mut frame_plan,
            Point2D::new(frame_anchor.0, frame_anchor.1),
        );

        // Framing must return to the exact placement target. Otherwise a
        // Current Position job would be re-anchored to the frame's final
        // corner when the plan is regenerated for Start.
        if let Some(last) = frame_plan
            .segments
            .last()
            .and_then(|segment| segment.motion_end())
        {
            let target_point = Point2D::new(target.0, target.1);
            if last.distance_to(&target_point) > 0.001 {
                frame_plan
                    .segments
                    .push(beambench_planner::PlanSegment::Travel {
                        start: last,
                        end: target_point,
                    });
            }
        }
    }

    // Recompute bounds after transforms
    let bounds = calculate_plan_bounds(&frame_plan.segments);
    frame_plan.bounds = bounds;

    let display_unit = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .display_unit;
    let work_to_machine_offset =
        if project.start_from != StartFromMode::AbsoluteCoords && coordinates_trusted {
            ctx.session
                .lock()
                .map_err(|e| lock_err("session", e))?
                .as_ref()
                .and_then(MachineSessionHandle::work_to_machine_offset)
        } else {
            None
        };
    let relative_untrusted =
        project.start_from != StartFromMode::AbsoluteCoords && work_to_machine_offset.is_none();
    let mut machine_segments;
    let segments_for_validation = if let Some((dx, dy)) = work_to_machine_offset {
        machine_segments = frame_plan.segments.clone();
        translate_segments(&mut machine_segments, dx, dy);
        &machine_segments
    } else {
        &frame_plan.segments
    };
    let (tolerance_x_mm, tolerance_y_mm) = profile.workspace_tolerance_mm();
    if relative_untrusted {
        let work_bounds = calculate_work_bounds(&frame_plan.segments);
        if work_bounds.width() > project.workspace.bed_width_mm + tolerance_x_mm + 1e-6
            || work_bounds.height() > project.workspace.bed_height_mm + tolerance_y_mm + 1e-6
        {
            return Err(ServiceError::invalid_state(format!(
                "The framed job is {:.1} x {:.1} mm, larger than the {:.1} x {:.1} mm project workspace.",
                work_bounds.width(),
                work_bounds.height(),
                project.workspace.bed_width_mm,
                project.workspace.bed_height_mm,
            )));
        }
    } else {
        beambench_planner::validate::validate_bounds(
            segments_for_validation,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        )
        .map_err(|error| match error {
            PlannerError::BoundsExceeded(violation) => {
                planning::bounds_exceeded_error(project, violation, display_unit)
            }
            other => ServiceError::invalid_state(format!("Frame validation failed: {other}")),
        })?;
    }

    let (machine_width_mm, machine_height_mm) = profile.workspace_dimensions_mm();
    if relative_untrusted {
        let work_bounds = calculate_work_bounds(&frame_plan.segments);
        if work_bounds.width() > machine_width_mm + tolerance_x_mm + 1e-6
            || work_bounds.height() > machine_height_mm + tolerance_y_mm + 1e-6
        {
            return Err(ServiceError::invalid_state(format!(
                "The framed job is {:.1} x {:.1} mm, larger than the {:.1} x {:.1} mm active machine profile.",
                work_bounds.width(),
                work_bounds.height(),
                machine_width_mm,
                machine_height_mm,
            )));
        }
    } else {
        beambench_planner::validate::validate_bounds(
            segments_for_validation,
            machine_width_mm,
            machine_height_mm,
        )
        .map_err(|error| match error {
            PlannerError::BoundsExceeded(violation) => {
                planning::machine_bounds_exceeded_error(project, profile, violation, display_unit)
            }
            other => ServiceError::invalid_state(format!(
                "Machine workspace frame validation failed: {other}"
            )),
        })?;
    }

    Ok((frame_plan, bounds))
}

#[allow(clippy::too_many_arguments)]
fn start_frame_with_policy(
    ctx: &ServiceContext,
    frame_mode: &str,
    selected_object_ids: &[String],
    laser_on_override: bool,
    feed_rate: Option<f64>,
    laser_off_once: bool,
    expected_generation: Option<u64>,
    use_visible_source: bool,
) -> ServiceResult<JobProgress> {
    let estop_generation = expected_generation
        .unwrap_or_else(|| ctx.emergency_stop_generation.load(Ordering::Acquire));
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    force_laser_fire_stop(ctx, "frame_start")?;
    let frame_feed_rate = feed_rate.unwrap_or(DEFAULT_MOVE_FEED_RATE_MM_MIN);
    require_positive_finite(frame_feed_rate, "feed_rate")?;
    let sleep = crate::power::SleepGuard::acquire();
    let job_lock = lock_job_unless_macro(ctx)?;
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state("Beam Bench is shutting down"));
    }
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job is already active. Cancel or wait for it to finish.",
        ));
    }

    require_test_fire_released(ctx, "Release test fire before moving the laser")?;
    super::galvo_io::require_done_inactive(ctx)?;
    // Check Export-Only Custom G-Code Dialect policy before touching the controller.
    enforce_custom_gcode_dialect_live_policy(&active_profile(ctx)?)?;

    // Rotary jobs start at the head, so a controller that cannot run them
    // must say so before any placement or position message.
    if active_profile(ctx)?.rotary_enabled {
        let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        if session_lock.as_ref().is_some_and(|session| {
            !matches!(
                session,
                MachineSessionHandle::Grbl(_)
                    | MachineSessionHandle::Marlin(_)
                    | MachineSessionHandle::Smoothieware(_)
                    | MachineSessionHandle::Ruida(_)
            )
        }) {
            return Err(ServiceError::invalid_state(
                "Rotary mode is currently supported only for GRBL-family, Marlin/Snapmaker, Smoothieware, and Ruida sessions",
            ));
        }
    }

    // Sync live machine position so CurrentPosition mode uses fresh data
    planning::sync_current_position(ctx)?;

    let project = planning::current_project(ctx)?;
    let subject = frame_subject(&project, selected_object_ids)?;

    let profile = active_profile(ctx)?;
    enforce_custom_gcode_dialect_live_policy(&profile)?;
    let ruida_frame = {
        let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        matches!(
            session_lock.as_ref(),
            Some(
                MachineSessionHandle::Ruida(_)
                    | MachineSessionHandle::Lihuiyu(_)
                    | MachineSessionHandle::Jcz(_)
                    | MachineSessionHandle::XToolD1(_)
                    | MachineSessionHandle::XToolV2(_)
                    | MachineSessionHandle::AliencellWifi(_)
            )
        )
    };
    if frame_mode == "contour"
        && let Some(session) = ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .as_ref()
    {
        require_galvo_for_traced_frame(session)?;
    }
    let frame_power = if ruida_frame || laser_off_once {
        0.0
    } else {
        frame_power_percent(laser_on_override, &profile)
    };

    let (frame_plan, bounds) = plan_frame_motion(
        ctx,
        &project,
        &profile,
        frame_mode,
        &subject,
        frame_power,
        frame_feed_rate,
    )?;

    // Frame G-code must honor the active profile: constant-power machines
    // need M3 (M4 dims toward zero at framing speeds) and the profile's
    // s_value_max caps laser-on framing power.
    let mut frame_gcode_config = super::output::build_gcode_config(&project.optimization, &profile);
    if frame_gcode_config.custom_dialect.is_some() {
        super::output::apply_project_gcode_metadata(&mut frame_gcode_config, &project);
        beambench_grbl::custom_dialect::validate_custom_mapping(
            &frame_gcode_config,
            profile.rotary_enabled,
        )
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    }
    if laser_off_once {
        frame_gcode_config.gcode_prefix.clear();
        frame_gcode_config.gcode_suffix.clear();
        frame_gcode_config.gcode_sources.clear();
        frame_gcode_config.frame_gcode_source_id = None;
    } else {
        super::output::apply_frame_gcode_source(
            &mut frame_gcode_config,
            &profile,
            &project,
            use_visible_source,
        );
    }

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if frame_mode == "contour" {
        // Again, now that the session cannot change under the frame.
        require_galvo_for_traced_frame(session)?;
    }
    if profile.rotary_enabled
        && !matches!(
            session,
            MachineSessionHandle::Grbl(_)
                | MachineSessionHandle::Marlin(_)
                | MachineSessionHandle::Smoothieware(_)
                | MachineSessionHandle::Ruida(_)
        )
    {
        return Err(ServiceError::invalid_state(
            "Rotary mode is currently supported only for GRBL-family, Marlin/Snapmaker, Smoothieware, and Ruida sessions",
        ));
    }
    if profile.rotary_enabled && !session.capabilities().supports_rotary {
        return Err(ServiceError::invalid_state(
            "The connected controller does not support Beam Bench's generic rotary workflow",
        ));
    }
    super::output::validate_rotary_feed_limit(&frame_plan, &profile)
        .map_err(ServiceError::invalid_state)?;
    bind_live_gcode(&mut frame_gcode_config, &profile, session)?;
    let output_plan = controller_output_plan(ctx, &frame_plan, &project, session);
    let prepared = match session {
        MachineSessionHandle::Grbl(grbl) => {
            let mut config = frame_gcode_config;
            if config.custom_dialect.as_ref().is_some_and(|d| d.enabled) {
                config.transfer_mode = beambench_core::TransferMode::Synchronous;
            } else {
                // The framing control is in mm/min even if a previous console
                // command or custom header selected inverse-time feed mode.
                config.gcode_prefix.push_str("\nG94");
            }
            super::output::apply_rotary_runtime(
                &mut config,
                &project,
                &profile,
                grbl.last_status(),
            )
            .map_err(ServiceError::invalid_state)?;
            PreparedFrame::Grbl {
                plan: output_plan,
                config: Box::new(config),
                separate_status_queries: grbl.separate_status_queries(&profile),
            }
        }
        MachineSessionHandle::Marlin(marlin) => {
            let mut config = frame_gcode_config;
            super::output::apply_rotary_runtime(
                &mut config,
                &project,
                &profile,
                marlin.machine_status(),
            )
            .map_err(ServiceError::invalid_state)?;
            PreparedFrame::Marlin(
                acknowledged_gcode_commands_for_profile(
                    marlin.driver(),
                    &output_plan,
                    config,
                    &profile,
                )
                .map_err(ServiceError::machine)?,
                frame_plan.estimated_duration_secs,
            )
        }
        MachineSessionHandle::Smoothieware(smooth) => {
            let mut config = frame_gcode_config;
            super::output::apply_rotary_runtime(
                &mut config,
                &project,
                &profile,
                smooth.machine_status(),
            )
            .map_err(ServiceError::invalid_state)?;
            PreparedFrame::Smoothieware(
                smoothieware_gcode_commands(smooth, &output_plan, config)
                    .map_err(ServiceError::machine)?,
                frame_plan.estimated_duration_secs,
            )
        }
        MachineSessionHandle::Ruida(_) => PreparedFrame::Ruida(
            compile_ruida_execution_plan(&output_plan, &project, &profile)
                .map_err(ServiceError::machine)?,
        ),
        MachineSessionHandle::Lihuiyu(_) => PreparedFrame::Lihuiyu(
            compile_lihuiyu_execution_plan(&output_plan, &project, &profile)
                .map_err(ServiceError::machine)?,
        ),
        MachineSessionHandle::Jcz(session) => {
            require_absolute_coordinates_for_galvo(&project)?;
            let cylinder = jcz_cylinder_warp(&project, &profile)?;
            PreparedFrame::Jcz(Box::new(
                build_jcz_frame_job(&session.job_inputs(), &output_plan, cylinder.as_ref())
                    .map_err(ServiceError::invalid_state)?,
            ))
        }
        MachineSessionHandle::XToolD1(session) => {
            validate_d1_scope(&project, &profile, session)?;
            let (width_mm, height_mm) = profile.workspace_dimensions_mm();
            validate_d1_plan_bounds(
                &bounds,
                width_mm,
                height_mm,
                profile.active_laser_offset_mm(),
            )?;
            clear_relative_frame_confirmation(ctx)?;
            PreparedFrame::XToolD1(
                compile_d1_job(
                    &output_plan,
                    &frame_gcode_config,
                    d1_compile_config(&profile, true),
                )
                .map_err(ServiceError::invalid_state)?,
            )
        }
        MachineSessionHandle::XToolM1(_) => {
            return Err(invalid_capability("Frame", ControllerFamily::Gcode));
        }
        MachineSessionHandle::XToolV2(session) => {
            if !session.capabilities().can_frame {
                return Err(ServiceError::invalid_state(
                    crate::xtool_v2_runtime::XTOOL_V2_P2_NO_FRAME_MESSAGE,
                ));
            }
            let material_thickness_mm =
                resolve_v2_material_thickness_mm(session.model(), project.material_height_mm)
                    .map_err(ServiceError::invalid_state)?;
            PreparedFrame::XToolV2(
                compile_v2_frame_for_profile(
                    &output_plan,
                    &profile,
                    session.model(),
                    material_thickness_mm,
                )
                .map_err(ServiceError::machine)?,
            )
        }
        MachineSessionHandle::AliencellWifi(_) => PreparedFrame::AliencellWifi(
            compile_aliencell_frame(&output_plan, &profile, frame_feed_rate)
                .map_err(ServiceError::machine)?,
        ),
        MachineSessionHandle::Dsp(_) => PreparedFrame::Dsp,
        MachineSessionHandle::Bsl(_) => {
            return Err(invalid_capability("Frame", ControllerFamily::Galvo));
        }
        MachineSessionHandle::Galvo(_) => PreparedFrame::Galvo,
    };
    finish_frame_start(
        ctx,
        prepared,
        session_lock,
        job_lock,
        sleep,
        estop_generation,
        FrameStartOptions {
            repeat: profile.frame_continuously && !laser_off_once,
            relative_fingerprint: Some(&|| relative_frame_fingerprint(ctx, &project, &profile)),
            bounds,
        },
    )
}

struct FrameStartOptions<'a> {
    /// Repeat the frame until finished (continuous framing).
    repeat: bool,
    /// The confirmation a project-relative frame asks for before Start. `None`
    /// leaves that confirmation alone.
    relative_fingerprint: Option<&'a dyn Fn() -> ServiceResult<Option<String>>>,
    bounds: Bounds,
}

/// The end of every frame start: start the prepared frame on the session, then
/// install the job and its bookkeeping. Takes the locks the caller holds.
fn finish_frame_start(
    ctx: &ServiceContext,
    prepared: PreparedFrame,
    mut session_lock: std::sync::MutexGuard<'_, Option<MachineSessionHandle>>,
    mut job_lock: JobLock<'_>,
    sleep: Result<crate::power::SleepGuard, String>,
    estop_generation: u64,
    options: FrameStartOptions<'_>,
) -> ServiceResult<JobProgress> {
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let job = match prepared.start(ctx, session, estop_generation) {
        Ok(job) => job,
        Err(FrameStartError { error, sent: false }) => return Err(error),
        Err(FrameStartError { error, sent: true }) => {
            // Part of the first batch may be in the controller. Use the same
            // stop/disconnect path as a later streaming failure.
            drop(session_lock);
            drop(job_lock);
            disconnect_failed_active_job(ctx, error.to_string());
            let _ = remember_job_progress(ctx, None);
            return Err(error);
        }
    };
    let mut progress = job.progress();
    clear_retained_terminal_job(ctx)?;
    if let Some(fingerprint) = options.relative_fingerprint {
        *ctx.pending_relative_frame_confirmation
            .lock()
            .map_err(|e| lock_err("pending_relative_frame_confirmation", e))? = fingerprint()?;
    }
    progress.continuous_frame = install_job_resources(
        ctx,
        sleep,
        options.repeat.then_some(prepared),
        estop_generation,
        true,
    )?;
    *job_lock = Some(job);
    drop(session_lock);
    drop(job_lock);
    remember_job_progress(ctx, Some(progress.clone()))?;
    ctx.emit_event(
        "job.frame.started",
        json!({
            "bounds": options.bounds,
            "progress": events::job_summary(&progress),
        }),
    );
    Ok(progress)
}

/// Frame a rectangle given in the controller's own work coordinates, laser
/// off. Unlike `start_frame_with_policy` this reads no project: the caller
/// has already worked out where the frame goes (a stopped job continuing from
/// its saved G-code). It starts through the same tail as any frame, and is
/// recorded in the frame diagnostics like one. `session_epoch` is the
/// connection the caller verified; a different one refuses with nothing sent.
pub(crate) fn start_grbl_frame_in_work_coordinates(
    ctx: &ServiceContext,
    bounds: &Bounds,
    estop_generation: u64,
    session_epoch: u64,
) -> ServiceResult<JobProgress> {
    let requested_at = chrono::Utc::now();
    let context = json!({
        "requested_at": requested_at.to_rfc3339(),
        "frame_mode": "continue_remainder",
        "laser_off_once": true,
        "feed_rate": DEFAULT_MOVE_FEED_RATE_MM_MIN,
        "session_epoch": session_epoch,
        "document_epoch": ctx.document_epoch.load(Ordering::Acquire),
        "machine_coordinates_valid": ctx.machine_coordinates_valid.load(Ordering::Acquire),
    });
    record_frame_attempt(ctx, context, requested_at, || {
        start_grbl_frame_in_work_coordinates_inner(ctx, bounds, estop_generation, session_epoch)
    })
}

fn start_grbl_frame_in_work_coordinates_inner(
    ctx: &ServiceContext,
    bounds: &Bounds,
    estop_generation: u64,
    session_epoch: u64,
) -> ServiceResult<JobProgress> {
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    force_laser_fire_stop(ctx, "frame_start")?;
    let sleep = crate::power::SleepGuard::acquire();
    let job_lock = lock_job_unless_macro(ctx)?;
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state("Beam Bench is shutting down"));
    }
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job is already active. Cancel or wait for it to finish.",
        ));
    }
    require_test_fire_released(ctx, "Release test fire before moving the laser")?;
    let profile = active_profile(ctx)?;
    enforce_custom_gcode_dialect_live_policy(&profile)?;
    let frame_plan = build_frame_plan(bounds, 0.0, DEFAULT_MOVE_FEED_RATE_MM_MIN);

    // No job header or footer: this frame is not a job, and the saved job's
    // own start is rebuilt when it continues.
    let mut config = super::output::build_gcode_config(&Default::default(), &profile);
    config.gcode_prefix = "\nG94".to_string();
    config.gcode_suffix.clear();

    let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    if ctx.session_epoch.load(Ordering::Acquire) != session_epoch {
        return Err(ServiceError::invalid_state(
            "The machine connection changed while the frame was being prepared. Try again.",
        ));
    }
    // The saved job was checked without this lock: check the laser again.
    crate::ops::job_recovery::continue_job::recheck_at_launch(ctx, session_lock.as_ref())?;
    let Some(session @ MachineSessionHandle::Grbl(grbl)) = session_lock.as_ref() else {
        return Err(ServiceError::invalid_state(
            "Only a GRBL-family machine can continue a stopped job.",
        ));
    };
    bind_live_gcode(&mut config, &profile, session)?;
    let prepared = PreparedFrame::Grbl {
        plan: frame_plan.clone(),
        config: Box::new(config),
        separate_status_queries: grbl.separate_status_queries(&profile),
    };
    finish_frame_start(
        ctx,
        prepared,
        session_lock,
        job_lock,
        sleep,
        estop_generation,
        FrameStartOptions {
            repeat: false,
            // The relative-frame confirmation guards a frame of the open
            // project placed relative to the laser; this frame is not one, so
            // it is left as it was.
            relative_fingerprint: None,
            bounds: frame_plan.bounds,
        },
    )
}

/// Trace a rectangle given in bed coordinates with a JCZ galvo board, source
/// off. Like `start_grbl_frame_in_work_coordinates` this reads no project:
/// the caller knows where the frame goes (a generated test). It starts
/// through the same tail as any frame.
pub(super) fn start_jcz_frame_of_bounds(
    ctx: &ServiceContext,
    bounds: &Bounds,
    launch: &super::quality_test::QualityTestLaunch,
) -> ServiceResult<JobProgress> {
    launch.check(ctx)?;
    let estop_generation = launch.generation;
    let JobLaunchGate {
        sleep, job_lock, ..
    } = begin_job_launch(ctx, estop_generation)?;
    let frame_plan = build_frame_plan(bounds, 0.0, DEFAULT_MOVE_FEED_RATE_MM_MIN);
    let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    launch.check(ctx)?;
    let Some(MachineSessionHandle::Jcz(session)) = session_lock.as_ref() else {
        return Err(ServiceError::invalid_state(
            "Connect the galvo laser before framing.",
        ));
    };
    let prepared = PreparedFrame::Jcz(Box::new(
        // A material test is marked flat: no cylinder correction.
        build_jcz_frame_job(&session.job_inputs(), &frame_plan, None)
            .map_err(ServiceError::invalid_state)?,
    ));
    launch.check(ctx)?;
    finish_frame_start(
        ctx,
        prepared,
        session_lock,
        job_lock,
        sleep,
        estop_generation,
        FrameStartOptions {
            repeat: false,
            relative_fingerprint: None,
            bounds: frame_plan.bounds,
        },
    )
}

/// Start (or live-update) a continuous laser-off JCZ red-dot alignment square
/// frame. If a red-dot alignment frame is already running, atomically swaps the
/// next lap's compiled frame job without stopping or flickering the pointer.
pub(super) fn start_or_update_jcz_red_dot_frame(
    ctx: &ServiceContext,
    built: crate::jcz_runtime::JczBuiltJob,
    bounds: Bounds,
    estop_generation: u64,
) -> ServiceResult<JobProgress> {
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    // Fast path: if a red-dot alignment frame is already looping on this JCZ
    // session, swap the next lap's compiled frame job in place.
    {
        let mut resources = ctx
            .job_resources
            .lock()
            .map_err(|e| lock_err("job_resources", e))?;
        if resources.red_dot_alignment
            && matches!(resources.repeat, Some(PreparedFrame::Jcz(_)))
            && !ctx.shutting_down.load(Ordering::Acquire)
            && ctx.emergency_stop_generation.load(Ordering::Acquire) == resources.estop_generation
        {
            resources.repeat = Some(PreparedFrame::Jcz(Box::new(built)));
            let continuous_frame = resources.continuous_frame();
            drop(resources);
            if let Ok(job_lock) = ctx.job.lock()
                && let Some(active) = job_lock.as_ref()
            {
                let mut progress = active.progress();
                progress.continuous_frame = continuous_frame;
                return Ok(progress);
            }
            return Err(frame_not_running());
        }
    }

    let sleep = crate::power::SleepGuard::acquire();
    let job_lock = lock_job_unless_macro(ctx)?;
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state("Beam Bench is shutting down"));
    }
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job is already active. Cancel or wait for it to finish.",
        ));
    }
    super::galvo_io::require_done_inactive(ctx)?;
    let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    let Some(MachineSessionHandle::Jcz(session)) = session_lock.as_ref() else {
        return Err(ServiceError::invalid_state(
            "Red-dot alignment framing requires a connected BSL or JCZ galvo laser.",
        ));
    };
    if session.session_state() != SessionState::Ready {
        return Err(ServiceError::invalid_state(
            "The laser must be idle before starting red-dot alignment framing.",
        ));
    }
    let prepared = PreparedFrame::Jcz(Box::new(built));
    let progress = finish_frame_start(
        ctx,
        prepared,
        session_lock,
        job_lock,
        sleep,
        estop_generation,
        FrameStartOptions {
            repeat: true,
            relative_fingerprint: None,
            bounds,
        },
    )?;
    if let Ok(mut resources) = ctx.job_resources.lock()
        && resources.continuous_frame_id == progress.continuous_frame.as_ref().map(|c| c.id)
    {
        resources.red_dot_alignment = true;
    }
    Ok(progress)
}

/// Start a continuous laser-off JCZ static frame (field-calibration boundary
/// square or center crosshair). Fails closed if any job or framing loop is
/// already active or the controller is not connected and idle.
pub(super) fn start_jcz_static_frame(
    ctx: &ServiceContext,
    built: crate::jcz_runtime::JczBuiltJob,
    bounds: Bounds,
    estop_generation: u64,
) -> ServiceResult<JobProgress> {
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    let sleep = crate::power::SleepGuard::acquire();
    let job_lock = lock_job_unless_macro(ctx)?;
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state("Beam Bench is shutting down"));
    }
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job or framing loop is already active. Stop it before starting a new frame.",
        ));
    }
    super::galvo_io::require_done_inactive(ctx)?;
    let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    let Some(MachineSessionHandle::Jcz(session)) = session_lock.as_ref() else {
        return Err(ServiceError::invalid_state(
            "Galvo framing requires a connected BSL or JCZ galvo laser.",
        ));
    };
    if session.session_state() != SessionState::Ready {
        return Err(ServiceError::invalid_state(
            "The laser must be idle before starting framing.",
        ));
    }
    let prepared = PreparedFrame::Jcz(Box::new(built));
    finish_frame_start(
        ctx,
        prepared,
        session_lock,
        job_lock,
        sleep,
        estop_generation,
        FrameStartOptions {
            repeat: true,
            relative_fingerprint: None,
            bounds,
        },
    )
}

pub fn move_laser_to_project_point(
    ctx: &ServiceContext,
    input: MoveLaserInput,
) -> ServiceResult<()> {
    require_finite(input.x, "x")?;
    require_finite(input.y, "y")?;
    planning::sync_current_position(ctx)?;
    let project = planning::current_project(ctx)?;
    if input.x < 0.0
        || input.y < 0.0
        || input.x > project.workspace.bed_width_mm
        || input.y > project.workspace.bed_height_mm
    {
        return Err(ServiceError::invalid_input(
            "The requested canvas point is outside the project workspace",
        ));
    }

    let (machine_x, machine_y) = project.workspace.origin.transform_xy(
        input.x,
        input.y,
        project.workspace.bed_width_mm,
        project.workspace.bed_height_mm,
    );
    let mut mapped = MoveLaserInput {
        x: machine_x,
        y: machine_y,
        ..input
    };

    if project.start_from != StartFromMode::AbsoluteCoords {
        let canvas_bounds = calculate_job_origin_bounds(&project).ok_or_else(|| {
            ServiceError::invalid_state(
                "[no_enabled_output_to_position] The project has no enabled output to position",
            )
        })?;
        let machine_bounds = transform_bounds_for_origin(
            &canvas_bounds,
            project.workspace.origin,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        );
        let anchor = job_anchor_point_for_origin(
            project.job_origin,
            &machine_bounds,
            project.workspace.origin,
        );
        let target = match project.start_from {
            StartFromMode::CurrentPosition => ctx
                .optimization_runtime
                .lock()
                .map_err(|e| lock_err("optimization_runtime", e))?
                .current_position
                .ok_or_else(|| {
                    ServiceError::invalid_state(
                        "Current Position is selected, but no live machine position is available",
                    )
                })?,
            StartFromMode::UserOrigin => project.user_origin.ok_or_else(|| {
                ServiceError::invalid_state(
                    "[user_origin_not_set] User Origin is selected, but no user origin has been set",
                )
            })?,
            StartFromMode::AbsoluteCoords => unreachable!(),
        };
        mapped.x += target.0 - anchor.0;
        mapped.y += target.1 - anchor.1;
        return move_laser_to(ctx, mapped);
    }

    let machine_coordinates = matches!(
        ctx.session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .as_ref(),
        Some(
            MachineSessionHandle::Grbl(_)
                | MachineSessionHandle::Marlin(_)
                | MachineSessionHandle::Smoothieware(_)
        )
    );
    if machine_coordinates {
        move_laser_to_machine(ctx, mapped)
    } else {
        move_laser_to(ctx, mapped)
    }
}

fn move_ruida_absolute(
    ctx: &ServiceContext,
    session: &mut RuidaRuntimeSession,
    profile: &MachineProfile,
    input: &MoveLaserInput,
) -> ServiceResult<()> {
    if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state(
            "Absolute Ruida motion requires a known machine position.",
        ));
    }
    let table = match (input.z, profile.ruida_table_axis) {
        (None, _) => None,
        (Some(z), RuidaTableAxis::Z) => Some((RuidaJogAxis::Z, z)),
        (Some(z), RuidaTableAxis::U) => Some((RuidaJogAxis::U, z)),
        (Some(_), RuidaTableAxis::Disabled) => {
            return Err(ServiceError::invalid_state(
                "Select a Ruida table axis before moving the table.",
            ));
        }
    };
    session
        .move_to(
            input.x,
            input.y,
            table,
            input.feed_rate.min(profile.max_speed_mm_min.max(1.0)),
            profile.bed_width_mm,
            profile.bed_height_mm,
        )
        .map_err(ServiceError::machine)
}

pub fn move_laser_to(ctx: &ServiceContext, input: MoveLaserInput) -> ServiceResult<()> {
    require_finite(input.x, "x")?;
    require_finite(input.y, "y")?;
    require_positive_finite(input.feed_rate, "feed_rate")?;
    let profile = active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Absolute laser positioning is disabled in rotary mode. Use the jog controls to align the linear and rotary axes.",
        ));
    }
    validate_optional_z(&profile, input.z, "Go")?;
    let _fire_guard = refuse_motion_during_test_fire(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    check_pending_grbl_replies(ctx, session)?;
    require_idle_ready_for_motion(session, "Go")?;
    match session {
        MachineSessionHandle::Grbl(session) => {
            session
                .send_command(&grbl_commands::move_to(
                    input.x,
                    input.y,
                    input.z,
                    input.feed_rate,
                ))
                .map_err(|e| ServiceError::machine(e.to_string()))?;
        }
        MachineSessionHandle::Marlin(session) => {
            let bounded_feed = input.feed_rate.min(profile.max_speed_mm_min.max(1.0));
            session
                .move_to(input.x, input.y, input.z, bounded_feed)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::Smoothieware(session) => {
            let bounded_feed = input.feed_rate.min(profile.max_speed_mm_min.max(1.0));
            session
                .move_to(input.x, input.y, input.z, bounded_feed)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_)
        | MachineSessionHandle::AliencellWifi(_) => {
            return Err(invalid_capability("Go", ControllerFamily::Gcode));
        }
        MachineSessionHandle::Ruida(session) => {
            move_ruida_absolute(ctx, session, &profile, &input)?
        }
        MachineSessionHandle::Lihuiyu(_) => {
            return Err(ServiceError::invalid_state(
                "Absolute Go moves are not available for Lihuiyu; use finite X/Y jog steps",
            ));
        }
        MachineSessionHandle::Dsp(session) => {
            session.machine_status.work_position.x = input.x;
            session.machine_status.work_position.y = input.y;
            if let Some(z) = input.z {
                session.machine_status.work_position.z = z;
            }
        }
        MachineSessionHandle::Bsl(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::Galvo(_) => {
            return Err(invalid_capability("Go", ControllerFamily::Galvo));
        }
    }
    ctx.emit_event(
        "machine.move.started",
        json!({
            "x": input.x,
            "y": input.y,
            "z": input.z,
            "feed_rate": input.feed_rate,
            "coordinate_system": "work",
        }),
    );
    Ok(())
}

/// Return to the measured post-homing endpoint without moving Z or using work offsets.
pub fn return_to_homed_xy(ctx: &ServiceContext, feed_rate: f64) -> ServiceResult<()> {
    let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let job_lock = lock_job_unless_macro(ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot return to homed XY while a job is active",
        ));
    }
    let _fire_guard = refuse_motion_during_test_fire(ctx)?;
    require_positive_finite(feed_rate, "feed_rate")?;
    let profile = active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Return to homed XY is disabled while rotary mode is active",
        ));
    }
    require_positive_finite(profile.max_speed_mm_min, "machine maximum speed")?;
    let feed_rate = feed_rate.min(profile.max_speed_mm_min);
    if feed_rate < 1.0 {
        return Err(ServiceError::invalid_input(
            "Return feed must be at least 1 mm/min",
        ));
    }
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    if let MachineSessionHandle::Grbl(grbl) = session {
        // Apply pending alarms/restarts before trusting the saved reference.
        grbl.poll()
            .map_err(|e| ServiceError::machine(e.to_string()))?;
    }
    update_grbl_position_trust(ctx, session);
    require_idle_ready_for_motion(session, "Return to homed XY")?;
    let target = match session {
        MachineSessionHandle::Grbl(grbl) => {
            if !ctx.machine_coordinates_valid.load(Ordering::Acquire)
                || grbl.homed_position().is_none()
            {
                return Err(ServiceError::invalid_state(
                    "[machine_zero_requires_home] Home the machine again to establish a verified return position",
                ));
            }
            ensure_no_emergency_stop_since(ctx, generation)?;
            grbl.return_to_homed_xy(feed_rate)
                .map_err(|e| ServiceError::machine(e.to_string()))?
        }
        MachineSessionHandle::Marlin(marlin) => {
            if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
                return Err(ServiceError::invalid_state(
                    "[machine_zero_requires_home] Home the machine again to establish a verified return position",
                ));
            }
            ensure_no_emergency_stop_since(ctx, generation)?;
            let offset = marlin.work_to_machine_offset().unwrap_or((0.0, 0.0));
            marlin
                .move_to(-offset.0, -offset.1, None, feed_rate)
                .map_err(ServiceError::machine)?;
            beambench_common::machine::MachinePosition {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }
        }
        MachineSessionHandle::Smoothieware(smooth) => {
            if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
                return Err(ServiceError::invalid_state(
                    "[machine_zero_requires_home] Home the machine again to establish a verified return position",
                ));
            }
            ensure_no_emergency_stop_since(ctx, generation)?;
            let offset = smooth.work_to_machine_offset().unwrap_or((0.0, 0.0));
            smooth
                .move_to(-offset.0, -offset.1, None, feed_rate)
                .map_err(ServiceError::machine)?;
            beambench_common::machine::MachinePosition {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }
        }
        MachineSessionHandle::Ruida(ruida) => {
            if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
                return Err(ServiceError::invalid_state(
                    "[machine_zero_requires_home] Home the machine again to establish a verified return position",
                ));
            }
            ensure_no_emergency_stop_since(ctx, generation)?;
            ruida
                .move_to(
                    0.0,
                    0.0,
                    None,
                    feed_rate,
                    profile.bed_width_mm,
                    profile.bed_height_mm,
                )
                .map_err(ServiceError::machine)?;
            beambench_common::machine::MachinePosition {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }
        }
        _ => {
            return Err(ServiceError::invalid_state(
                "Return to homed XY is only supported on GCode controllers",
            ));
        }
    };
    ctx.emit_event(
        "machine.move.started",
        json!({
            "x": target.x, "y": target.y, "z": null, "feed_rate": feed_rate,
            "coordinate_system": "machine",
        }),
    );
    Ok(())
}

pub fn move_laser_to_machine(ctx: &ServiceContext, input: MoveLaserInput) -> ServiceResult<()> {
    let _fire_guard = refuse_motion_during_test_fire(ctx)?;
    require_finite(input.x, "x")?;
    require_finite(input.y, "y")?;
    require_positive_finite(input.feed_rate, "feed_rate")?;
    let profile = active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Machine-coordinate positioning is disabled while rotary mode is active",
        ));
    }
    validate_optional_z(&profile, input.z, "Absolute machine move")?;
    if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
        let controller_homing_disabled = ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .as_ref()
            .is_some_and(|session| {
                matches!(session, MachineSessionHandle::Grbl(grbl) if grbl.settings().get(22) == Some(0.0))
            });
        if controller_homing_disabled {
            return Err(ServiceError::invalid_state(
                "[absolute_move_homing_disabled] Absolute machine-coordinate moves require homing, but controller homing is disabled ($22=0)",
            ));
        }
        return Err(ServiceError::invalid_state(
            "[absolute_move_requires_home] Absolute machine-coordinate moves require homing in the current session first",
        ));
    }
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    check_pending_grbl_replies(ctx, session)?;
    if !ctx.machine_coordinates_valid.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state(
            "Machine position is no longer trusted. Home the machine again.",
        ));
    }
    require_idle_ready_for_motion(session, "Absolute machine move")?;
    // Marlin and Smoothieware accept absolute moves in the G92 work frame.
    // Resolve and apply the offset while the same session is locked.
    let offset = trusted_gcode_work_offset(ctx, session);
    let work_target = || -> ServiceResult<(f64, f64)> {
        let (dx, dy) = offset.ok_or_else(|| {
            ServiceError::invalid_state(
                "Cannot confirm the current work offset. Home the machine again.",
            )
        })?;
        Ok((input.x - dx, input.y - dy))
    };
    let bounded_feed = input.feed_rate.min(profile.max_speed_mm_min.max(1.0));
    match session {
        MachineSessionHandle::Grbl(session) => {
            session
                .send_command(&grbl_commands::move_to_machine(
                    input.x,
                    input.y,
                    input.z,
                    input.feed_rate,
                ))
                .map_err(|e| ServiceError::machine(e.to_string()))?;
        }
        MachineSessionHandle::Marlin(marlin) => {
            let (x, y) = work_target()?;
            marlin
                .move_to(x, y, input.z, bounded_feed)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::Smoothieware(smooth) => {
            let (x, y) = work_target()?;
            smooth
                .move_to(x, y, input.z, bounded_feed)
                .map_err(ServiceError::machine)?;
        }
        MachineSessionHandle::Ruida(session) => {
            move_ruida_absolute(ctx, session, &profile, &input)?
        }
        _ => {
            return Err(ServiceError::invalid_state(
                "This controller does not support machine-coordinate moves.",
            ));
        }
    }
    ctx.emit_event(
        "machine.move.started",
        json!({
            "x": input.x,
            "y": input.y,
            "z": input.z,
            "feed_rate": input.feed_rate,
            "coordinate_system": "machine",
        }),
    );
    Ok(())
}

fn fire_s_value(profile: &MachineProfile, power_percent: f64) -> u32 {
    let capped_percent = power_percent
        .min(profile.max_power_percent)
        .clamp(0.0, 100.0);
    ((profile.s_value_max as f64 * capped_percent / 100.0).round() as u32)
        .clamp(1, profile.s_value_max.max(1))
}

/// Moving with test fire on would drag a live beam across the work. Refuse
/// motion until the fire button is released.
fn refuse_motion_during_test_fire(
    ctx: &ServiceContext,
) -> ServiceResult<std::sync::MutexGuard<'_, Option<LaserFireState>>> {
    let guard = ctx
        .active_laser_fire
        .lock()
        .map_err(|e| lock_err("active_laser_fire", e))?;
    if guard.is_some() {
        return Err(ServiceError::invalid_state(
            "Release test fire before moving the laser",
        ));
    }
    // Keep the guard through motion dispatch: fire start takes this same lock.
    Ok(guard)
}

/// Test fire starts under the job lock, so with that lock held this is settled.
/// A hold that began after the last forced stop must not run into a job or
/// frame, where its deadman would later send M5 mid-stream.
pub(super) fn require_test_fire_released(ctx: &ServiceContext, message: &str) -> ServiceResult<()> {
    if ctx
        .active_laser_fire
        .lock()
        .map_err(|e| lock_err("active_laser_fire", e))?
        .is_some()
    {
        return Err(ServiceError::conflict(message));
    }
    Ok(())
}

pub(super) fn force_laser_fire_stop(ctx: &ServiceContext, reason: &str) -> ServiceResult<()> {
    stop_laser_fire(ctx, reason, None)
}

fn stop_laser_fire(ctx: &ServiceContext, reason: &str, token: Option<&str>) -> ServiceResult<()> {
    ctx.fire_stop_generation.fetch_add(1, Ordering::AcqRel);
    // A crash elsewhere must not leave the laser firing.
    ctx.recover_machine_locks();
    // Use the same fire -> session order as start. Keep ownership through
    // the off command and its state change. A competing release or retry
    // must not remove the guard for a later hold.
    let mut guard = ctx
        .active_laser_fire
        .lock()
        .map_err(|e| lock_err("active_laser_fire", e))?;
    let Some(active) = guard.as_mut() else {
        return Ok(());
    };
    if token.is_some_and(|expected| expected != active.token) {
        return Err(ServiceError::invalid_state(
            "Manual fire token does not match",
        ));
    }
    active.stop_requested = true;
    active.expires_at = Instant::now();

    {
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        match session_lock.as_mut() {
            Some(MachineSessionHandle::Grbl(session)) => {
                session
                    .send_command(grbl_commands::laser_fire_off())
                    .map_err(|e| ServiceError::machine(e.to_string()))?;
            }
            Some(MachineSessionHandle::Marlin(session)) => {
                session.manual_fire_off().map_err(ServiceError::machine)?;
            }
            Some(MachineSessionHandle::Smoothieware(session)) => {
                session.manual_fire_off().map_err(ServiceError::machine)?;
            }
            _ => {}
        }
    }

    guard.take();
    drop(guard);
    ctx.emit_event(
        "machine.fire.stopped",
        json!({
            "reason": reason,
        }),
    );
    Ok(())
}

fn spawn_laser_fire_deadman(ctx: Arc<ServiceContext>, token: String) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(FIRE_DEADMAN_POLL);
            let should_stop = {
                // The deadman is the last line of defence for test fire, so
                // it keeps running after a crash poisoned this lock.
                let guard = ctx.active_laser_fire.lock().unwrap_or_else(|poisoned| {
                    ctx.active_laser_fire.clear_poison();
                    poisoned.into_inner()
                });
                match guard.as_ref() {
                    Some(active) if active.token == token => {
                        let now = Instant::now();
                        active.stop_requested
                            || now >= active.expires_at
                            || now >= active.max_expires_at
                    }
                    _ => return,
                }
            };
            if should_stop && stop_laser_fire(&ctx, "deadman_timeout", Some(&token)).is_ok() {
                return;
            }
        }
    });
}

pub fn laser_fire_start(
    ctx: Arc<ServiceContext>,
    power_percent: Option<f64>,
) -> ServiceResult<LaserFireStartResult> {
    let generation = ctx.fire_stop_generation.load(Ordering::Acquire);
    laser_fire_start_if_current(ctx, power_percent, generation)
}

/// Confirm laser-off and the known visible selector before starting the hold.
fn select_manual_fire_source(
    session: &mut GrblSession,
    profile: &MachineProfile,
    percent: f64,
    expired: impl Fn() -> bool,
) -> ServiceResult<u32> {
    let source = profile
        .visible_framing_gcode_source()
        .filter(|source| source.kind == beambench_core::GcodeSourceKind::Diode)
        .ok_or_else(|| {
            ServiceError::invalid_state("Manual fire requires a visible diode source.")
        })?;
    let selector = source.select_gcode.trim();
    // Never run a job header or arbitrary imported G-code during a manual hold.
    if !matches!(selector, "M500 D12" | "M3010" | "M18S1") {
        return Err(ServiceError::invalid_state(
            "Manual fire is unavailable for this source selector.",
        ));
    }
    let scale = source.power_scale_max.unwrap_or(profile.s_value_max);
    if scale == 0 {
        return Err(ServiceError::invalid_state("Invalid source power scale."));
    }
    let check_deadline = || {
        if expired() {
            Err(ServiceError::invalid_state(
                "Visible laser source selection expired.",
            ))
        } else {
            Ok(())
        }
    };
    for command in ["M5", selector] {
        check_deadline()?;
        session
            .send_command(command)
            .map_err(|e| ServiceError::machine(e.to_string()))?;
        loop {
            check_deadline()?;
            match session
                .poll_response()
                .map_err(|e| ServiceError::machine(e.to_string()))?
            {
                Some(GrblResponse::Ok) => break,
                Some(
                    GrblResponse::Message(_) | GrblResponse::Feedback(_) | GrblResponse::Status(_),
                ) if session.last_status().run_state == MachineRunState::Idle => {}
                None => std::thread::sleep(Duration::from_millis(2)),
                _ => {
                    return Err(ServiceError::invalid_state(
                        "Could not confirm the visible laser source.",
                    ));
                }
            }
        }
    }
    Ok(((scale as f64 * percent / 100.).round() as u32).clamp(1, scale))
}

/// Capture the stop generation before queueing work on a blocking worker.
pub fn laser_fire_start_if_current(
    ctx: Arc<ServiceContext>,
    power_percent: Option<f64>,
    generation: u64,
) -> ServiceResult<LaserFireStartResult> {
    let cancelled = || {
        ctx.shutting_down.load(Ordering::Acquire)
            || ctx.fire_stop_generation.load(Ordering::Acquire) != generation
    };
    if cancelled() {
        return Err(ServiceError::invalid_state(
            "Manual fire request expired before dispatch.",
        ));
    }
    // Keep job eligibility stable through fire dispatch, using job -> fire -> session.
    let job_lock = lock_job_unless_macro(&ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state("MACHINE_BUSY_JOB_RUNNING"));
    }

    let profile = active_profile(&ctx)?;
    if !profile.enable_laser_fire_button {
        return Err(ServiceError::invalid_state(
            "Manual fire is disabled in the active machine profile",
        ));
    }
    let requested_percent = power_percent.unwrap_or(profile.default_fire_power_percent);
    if !requested_percent.is_finite() || requested_percent <= 0.0 || requested_percent > 100.0 {
        return Err(ServiceError::invalid_input(
            "fire power must be greater than 0 and no more than 100 percent",
        ));
    }
    let effective_percent = requested_percent.min(profile.max_power_percent).min(100.0);
    if effective_percent <= 0.0 {
        return Err(ServiceError::invalid_input(
            "active profile maximum power prevents manual fire",
        ));
    }
    let mut s_value = fire_s_value(&profile, effective_percent);
    let token = uuid::Uuid::new_v4().to_string();
    let now = Instant::now();
    {
        let mut active_guard = ctx
            .active_laser_fire
            .lock()
            .map_err(|e| lock_err("active_laser_fire", e))?;
        if active_guard.is_some() {
            return Err(ServiceError::busy("Manual fire is already active"));
        }
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        let session = session_lock
            .as_mut()
            .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
        if !session.capabilities().can_manual_fire {
            return Err(invalid_capability(
                "Manual fire",
                session.controller_family(),
            ));
        }
        check_pending_grbl_replies(&ctx, session)?;
        require_idle_ready_for_motion(session, "Manual fire")?;
        if profile.is_multi_source_gcode()
            && let MachineSessionHandle::Grbl(grbl) = session
        {
            let selected = select_manual_fire_source(grbl, &profile, effective_percent, || {
                cancelled() || now.elapsed() >= Duration::from_millis(150)
            });
            distrust_position_after_grbl_alarm(&ctx, grbl);
            s_value = selected?;
        }
        if cancelled() || now.elapsed() >= FIRE_KEEPALIVE_GRACE {
            return Err(ServiceError::invalid_state(
                "Manual fire request expired before dispatch.",
            ));
        }
        *active_guard = Some(LaserFireState {
            token: token.clone(),
            expires_at: now + FIRE_KEEPALIVE_GRACE,
            max_expires_at: now + FIRE_MAX_HOLD,
            stop_requested: false,
        });
        let start_and_fallback: Result<(), (String, Result<(), String>)> = match session {
            MachineSessionHandle::Grbl(session) => session
                .send_command(&grbl_commands::laser_fire_on(s_value))
                .map_err(|error| {
                    (
                        error.to_string(),
                        session
                            .send_command(grbl_commands::laser_fire_off())
                            .map_err(|e| e.to_string()),
                    )
                }),
            MachineSessionHandle::Marlin(session) => {
                let (mode, scale) = if session.driver() == ControllerDriverId::Snapmaker {
                    (MarlinLaserMode::Standard, MarlinPowerScale::Pwm255)
                } else if profile.marlin_laser_command_mode == MarlinLaserCommandMode::FanPwm {
                    (MarlinLaserMode::FanPwm, MarlinPowerScale::Pwm255)
                } else {
                    (
                        MarlinLaserMode::Standard,
                        MarlinPowerScale::Custom {
                            maximum: profile.s_value_max.max(1),
                        },
                    )
                };
                match session.manual_fire_on(mode, scale, effective_percent, &cancelled) {
                    Ok(actual_s) => {
                        s_value = actual_s;
                        Ok(())
                    }
                    Err(error) => Err((error, session.fire_stop_result())),
                }
            }
            MachineSessionHandle::Smoothieware(session) => session
                .manual_fire_on(effective_percent, &cancelled)
                .map_err(|error| (error, session.fire_stop_result())),
            _ => {
                *active_guard = None;
                return Err(ServiceError::invalid_state(
                    "Manual fire is not supported by the connected controller",
                ));
            }
        };
        if let Err((error, fallback)) = start_and_fallback {
            // The fire-on line may have reached the controller before the write
            // reported failure (for example a flush timeout). Stop now,
            // retaining the armed state for retries if the stop also fails.
            return Err(match fallback {
                Ok(()) => {
                    *active_guard = None;
                    ServiceError::machine(format!("Manual fire could not start: {error}"))
                }
                Err(stop_error) => {
                    let active = active_guard
                        .as_mut()
                        .expect("fire stop responsibility is armed");
                    active.stop_requested = true;
                    active.expires_at = Instant::now();
                    spawn_laser_fire_deadman(Arc::clone(&ctx), token.clone());
                    ServiceError::machine(format!(
                        "[emergency_stop_unconfirmed] Manual fire failed to start and the laser-off command also failed: {error}; {stop_error}. Use the machine's physical emergency stop or disconnect laser power now."
                    ))
                }
            });
        }
    }

    spawn_laser_fire_deadman(Arc::clone(&ctx), token.clone());
    ctx.emit_event(
        "machine.fire.started",
        json!({
            "power_percent": effective_percent,
            "s_value": s_value,
            "keepalive_interval_ms": FIRE_KEEPALIVE_INTERVAL_MS,
            "max_duration_ms": FIRE_MAX_HOLD.as_millis() as u64,
        }),
    );
    Ok(LaserFireStartResult {
        token,
        power_percent: effective_percent,
        s_value,
        keepalive_interval_ms: FIRE_KEEPALIVE_INTERVAL_MS,
        max_duration_ms: FIRE_MAX_HOLD.as_millis() as u64,
    })
}

pub fn laser_fire_keepalive(ctx: &ServiceContext, token: &str) -> ServiceResult<()> {
    let now = Instant::now();
    let mut active_guard = ctx
        .active_laser_fire
        .lock()
        .map_err(|e| lock_err("active_laser_fire", e))?;
    let active = active_guard
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Manual fire is not active"))?;
    if active.token != token {
        return Err(ServiceError::invalid_state(
            "Manual fire token does not match",
        ));
    }
    if active.stop_requested {
        return Err(ServiceError::invalid_state("Manual fire is stopping"));
    }
    if now >= active.expires_at || now >= active.max_expires_at {
        let reason = if now >= active.max_expires_at {
            "max_duration"
        } else {
            "deadman_timeout"
        };
        drop(active_guard);
        stop_laser_fire(ctx, reason, Some(token))?;
        return Err(ServiceError::invalid_state(
            "Manual fire keepalive or maximum duration elapsed",
        ));
    }
    active.expires_at = (now + FIRE_KEEPALIVE_GRACE).min(active.max_expires_at);
    Ok(())
}

pub fn laser_fire_stop(ctx: &ServiceContext, token: &str) -> ServiceResult<()> {
    stop_laser_fire(ctx, "frontend_release", Some(token))
}

/// Presses of the "10 percent" and "1 percent" override keys that take an
/// override from 100 to `target`. Negative counts press the decrease keys.
fn override_presses(target: u8) -> (i32, i32) {
    let change = i32::from(target.clamp(10, 200)) - 100;
    let tens = change / 10;
    (tens, change - tens * 10)
}

/// Bring the controller's feed and spindle overrides to the given percentages,
/// as they were when a stopped job stopped: reset, then step to the target.
fn restore_overrides(session: &mut GrblRuntimeSession, feed: u8, spindle: u8) -> ServiceResult<()> {
    let keys: [(u8, [&'static [u8]; 5]); 2] = [
        (
            feed,
            [
                grbl_commands::feed_override_reset(),
                grbl_commands::feed_override_increase_10(),
                grbl_commands::feed_override_decrease_10(),
                grbl_commands::feed_override_increase_1(),
                grbl_commands::feed_override_decrease_1(),
            ],
        ),
        (
            spindle,
            [
                grbl_commands::spindle_override_reset(),
                grbl_commands::spindle_override_increase_10(),
                grbl_commands::spindle_override_decrease_10(),
                grbl_commands::spindle_override_increase_1(),
                grbl_commands::spindle_override_decrease_1(),
            ],
        ),
    ];
    for (target, [reset, up_10, down_10, up_1, down_1]) in keys {
        let (tens, ones) = override_presses(target);
        let presses = std::iter::once(reset)
            .chain(std::iter::repeat_n(
                if tens >= 0 { up_10 } else { down_10 },
                tens.unsigned_abs() as usize,
            ))
            .chain(std::iter::repeat_n(
                if ones >= 0 { up_1 } else { down_1 },
                ones.unsigned_abs() as usize,
            ));
        for key in presses {
            session
                .send_realtime(key)
                .map_err(|e| ServiceError::machine(e.to_string()))?;
        }
    }
    Ok(())
}

/// Put a changed speed or power back to 100%, so that a change made during one
/// job is not still there for the next one. GRBL keeps it until a reset. Only a
/// laser that reported a change is sent anything, as older boards do not know
/// these commands.
fn clear_changed_overrides(session: &mut GrblRuntimeSession) -> ServiceResult<()> {
    let status = session.last_status();
    // GRBL never reports an override of 0; it stands for an unreported one.
    let changed = |percent: u8| percent != 0 && percent != 100;
    let resets = [
        (
            changed(status.feed_override),
            grbl_commands::feed_override_reset(),
        ),
        (
            changed(status.spindle_override),
            grbl_commands::spindle_override_reset(),
        ),
    ];
    for (_, reset) in resets.into_iter().filter(|(changed, _)| *changed) {
        session
            .send_realtime(reset)
            .map_err(|e| ServiceError::machine(e.to_string()))?;
    }
    Ok(())
}

pub fn set_feed_override(ctx: &ServiceContext, action: &str) -> ServiceResult<()> {
    let bytes = match action {
        "reset" => grbl_commands::feed_override_reset(),
        "increase_10" => grbl_commands::feed_override_increase_10(),
        "decrease_10" => grbl_commands::feed_override_decrease_10(),
        "increase_1" => grbl_commands::feed_override_increase_1(),
        "decrease_1" => grbl_commands::feed_override_decrease_1(),
        _ => {
            return Err(ServiceError::invalid_input(format!(
                "Unknown feed override action: {action}"
            )));
        }
    };
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Grbl(session) = session else {
        return Err(ServiceError::invalid_state(
            "Feed override is only supported on GCode/GRBL controllers",
        ));
    };
    session
        .send_realtime(bytes)
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    ctx.emit_event(
        "machine.override.feed_changed",
        json!({
            "action": action,
        }),
    );
    Ok(())
}

pub fn set_spindle_override(ctx: &ServiceContext, action: &str) -> ServiceResult<()> {
    let bytes = match action {
        "reset" => grbl_commands::spindle_override_reset(),
        "increase_10" => grbl_commands::spindle_override_increase_10(),
        "decrease_10" => grbl_commands::spindle_override_decrease_10(),
        "increase_1" => grbl_commands::spindle_override_increase_1(),
        "decrease_1" => grbl_commands::spindle_override_decrease_1(),
        _ => {
            return Err(ServiceError::invalid_input(format!(
                "Unknown spindle override action: {action}"
            )));
        }
    };
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Grbl(session) = session else {
        return Err(ServiceError::invalid_state(
            "Spindle override is only supported on GCode/GRBL controllers",
        ));
    };
    session
        .send_realtime(bytes)
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    ctx.emit_event(
        "machine.override.spindle_changed",
        json!({
            "action": action,
        }),
    );
    Ok(())
}

pub fn reset_all_overrides(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Grbl(session) = session else {
        return Err(ServiceError::invalid_state(
            "Overrides reset is only supported on GCode/GRBL controllers",
        ));
    };
    session
        .send_realtime(grbl_commands::feed_override_reset())
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    session
        .send_realtime(grbl_commands::spindle_override_reset())
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    ctx.emit_event("machine.override.reset", json!({}));
    Ok(())
}

fn send_grbl_emergency_stop(session: &mut GrblRuntimeSession) -> Result<(), String> {
    // Drain pre-existing responses so only traffic observed after Ctrl-X can
    // confirm delivery of this stop. The drain is best effort: a read error
    // must never prevent the reset write on a handle that may still accept it.
    // The status count is taken either way, so stale traffic still cannot
    // count as confirmation.
    let _ = session.poll();
    let status_report_count = session.status_report_count();
    session.soft_reset().map_err(|error| error.to_string())?;
    confirm_grbl_reset(session, status_report_count)?;
    if session.session_state() != SessionState::Alarm {
        let _ = session.request_settings();
        std::thread::sleep(Duration::from_millis(200));
        let _ = session.poll();
        let _ = session.poll_status();
        std::thread::sleep(Duration::from_millis(100));
        let _ = session.poll();
    }
    Ok(())
}

fn confirm_grbl_reset(
    session: &mut GrblRuntimeSession,
    status_report_count: u64,
) -> Result<(), String> {
    confirm_grbl_reset_until(session, status_report_count, || false)
}

fn confirm_grbl_reset_until(
    session: &mut GrblRuntimeSession,
    status_report_count: u64,
    interrupted: impl Fn() -> bool,
) -> Result<(), String> {
    const QUERY_AFTER: usize = 5;
    for poll_index in 0..EMERGENCY_STOP_CONFIRM_POLLS {
        if interrupted() {
            return Err("Emergency Stop requested during reset confirmation.".into());
        }
        let responses = session.poll().map_err(|error| error.to_string())?;
        // A Hold or Run following a banner in the same read overrides it.
        // Ignore acknowledgements and other lines that say nothing about motion.
        for response in responses.iter().rev() {
            match response {
                GrblResponse::Banner(_) | GrblResponse::Alarm(_) | GrblResponse::AlarmText(_) => {
                    return Ok(());
                }
                GrblResponse::Status(_) => {
                    let status = session.last_status();
                    // A reply already in transit can arrive before the reset
                    // banner. Never count an active reply as confirmation.
                    // Wait for newer evidence unless this batch already
                    // established reset or the explicit query has gone out.
                    if poll_index <= QUERY_AFTER
                        && responses.iter().all(|reply| {
                            !matches!(
                                reply,
                                GrblResponse::Banner(_)
                                    | GrblResponse::Alarm(_)
                                    | GrblResponse::AlarmText(_)
                            )
                        })
                        && (!matches!(
                            status.run_state,
                            MachineRunState::Idle | MachineRunState::Alarm
                        ) || status.spindle_speed > 0.0)
                    {
                        break;
                    }
                    if !matches!(
                        status.run_state,
                        MachineRunState::Idle | MachineRunState::Alarm
                    ) {
                        return Err("controller still reports active motion after the stop".into());
                    }
                    if status.spindle_speed > 0.0 {
                        return Err(
                            "controller still reports active laser output after the stop".into(),
                        );
                    }
                    if session.session_state() == SessionState::WaitingForBanner {
                        session
                            .begin_validation_from_fresh_status(status_report_count)
                            .map_err(|error| error.to_string())?;
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
        // Some GRBL-family controllers do not emit a banner after Ctrl-X. Ask
        // for an explicit status once the reset has had time to settle, then
        // accept only the resulting fresh response as confirmation.
        if poll_index == QUERY_AFTER {
            session.poll_status().map_err(|error| error.to_string())?;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(
        "controller did not confirm the stop with a reset banner, alarm, or fresh status response"
            .to_string(),
    )
}

fn reconnect_and_recheck_grbl_emergency_stop(
    ctx: &ServiceContext,
    session: &mut GrblRuntimeSession,
) -> Result<(), String> {
    session.disconnect().map_err(|error| error.to_string())?;
    let mut last_open_error = None;
    for (index, delay) in EMERGENCY_STOP_RECONNECT_DELAYS.iter().enumerate() {
        std::thread::sleep(*delay);
        let attempt = index + 1;
        ctx.push_connection_event(
            "emergency_stop_reconnect_attempt",
            Some(session.port_name().to_string()),
            None,
            Some(format!(
                "Emergency Stop reconnect attempt {attempt} of {}",
                EMERGENCY_STOP_RECONNECT_DELAYS.len()
            )),
            None,
        );
        match session.connect() {
            Ok(()) => {
                ctx.push_connection_event(
                    "emergency_stop_reconnect_opened",
                    Some(session.port_name().to_string()),
                    None,
                    Some(format!(
                        "Emergency Stop reconnect opened the controller on attempt {attempt}"
                    )),
                    None,
                );
                return send_grbl_emergency_stop(session).map_err(|error| {
                    ctx.push_connection_event(
                        "emergency_stop_recheck_failed",
                        Some(session.port_name().to_string()),
                        None,
                        None,
                        Some(error.clone()),
                    );
                    format!(
                        "controller reopened on attempt {attempt}, but the stop recheck failed: {error}"
                    )
                });
            }
            Err(error) => {
                let error = error.to_string();
                ctx.push_connection_event(
                    "emergency_stop_reconnect_failed",
                    Some(session.port_name().to_string()),
                    None,
                    Some(format!(
                        "Emergency Stop reconnect attempt {attempt} of {} failed",
                        EMERGENCY_STOP_RECONNECT_DELAYS.len()
                    )),
                    Some(error.clone()),
                );
                last_open_error = Some(error);
            }
        }
    }
    Err(format!(
        "controller reconnect failed after {} attempts; last error: {}",
        EMERGENCY_STOP_RECONNECT_DELAYS.len(),
        last_open_error.unwrap_or_else(|| "unknown connection error".to_string())
    ))
}

fn stop_session_output(session: &mut MachineSessionHandle) -> Result<(), String> {
    match session {
        MachineSessionHandle::Grbl(session) => send_grbl_emergency_stop(session),
        MachineSessionHandle::Marlin(session) => session
            .emergency_shutdown()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::Smoothieware(session) => session
            .emergency_shutdown()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::Ruida(session) => session
            .emergency_stop()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::Lihuiyu(session) => session
            .emergency_stop()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::Bsl(session) => session.stop_now(),
        MachineSessionHandle::Jcz(session) => session
            .emergency_stop()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::XToolD1(session) => session
            .emergency_stop()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::XToolM1(session) => session
            .emergency_stop()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::XToolV2(session) => session
            .emergency_stop()
            .map_err(|error| format!("Emergency stop failed: {error}")),
        MachineSessionHandle::AliencellWifi(session) => session.emergency_stop(),
        MachineSessionHandle::Dsp(session) => {
            session.machine_status.run_state = MachineRunState::Idle;
            Ok(())
        }
        MachineSessionHandle::Galvo(session) => {
            session.machine_status.run_state = MachineRunState::Idle;
            Ok(())
        }
    }
}

/// Stop output before allowing the desktop to close. A failed stop retains
/// the connection so the open window can offer retry/reconnect controls.
pub fn prepare_shutdown(ctx: &ServiceContext) -> ServiceResult<()> {
    // A crash elsewhere must not leave the machine unstoppable.
    ctx.recover_machine_locks();
    super::galvo_io::disarm_foot_pedal(ctx);
    interrupt_d1_serial(ctx);
    interrupt_xtool_v2(ctx);
    ctx.shutting_down.store(true, Ordering::Release);
    ctx.fire_stop_generation.fetch_add(1, Ordering::AcqRel);
    let result = (|| {
        let _connection_gate = ctx
            .controller_connection_gate
            .lock()
            .map_err(|e| lock_err("controller_connection_gate", e))?;
        clear_pending_controller_connection(ctx)?;
        let mut job = ctx.job.lock().map_err(|e| lock_err("job", e))?;
        // If shutdown cannot confirm a stop, keep blocking motion and leave
        // the deadman responsible for retries on the retained session.
        let mut fire = ctx
            .active_laser_fire
            .lock()
            .map_err(|e| lock_err("active_laser_fire", e))?;
        if let Some(active) = fire.as_mut() {
            active.stop_requested = true;
            active.expires_at = Instant::now();
        }
        // Stop local streaming first, even if the controller refuses the stop.
        let mut progress = job.take().map(|job| job.progress());
        clear_job_resources(ctx);
        let mut session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        let stop_result = if let Some(handle) = session.as_mut() {
            let is_jcz = matches!(handle, MachineSessionHandle::Jcz(_));
            // A BSL connection can be a read-only monitor of an external job.
            // Only stop local work before trying to restore an idle output.
            let stopped = match handle {
                MachineSessionHandle::Bsl(board) => {
                    if board.has_active_operation() {
                        board.stop_now()
                    } else {
                        Ok(())
                    }
                }
                _ => stop_session_output(handle),
            };
            if is_jcz && stopped.is_ok() {
                super::galvo_io::finish_done_tracking(ctx, true);
            }
            if stopped.is_ok() {
                // The stop was delivered, so no off command is still owed even
                // if closing the connection fails below.
                fire.take();
            }
            let reset = super::galvo_io::clear_done_locked(ctx, &mut session, true)
                .map(|_| ())
                .map_err(|e| e.message);
            stopped
                .and(reset)
                .and_then(|()| session.as_mut().unwrap().disconnect())
        } else {
            Ok(())
        };
        if stop_result.is_ok() {
            fire.take();
            super::galvo_io::finish_done_tracking(ctx, false);
            *session = None;
            if let Ok(mut stop) = ctx.xtool_v2_stop_flag.lock() {
                *stop = None;
            }
        }
        ctx.active_jog.store(false, Ordering::Release);
        ctx.machine_coordinates_valid
            .store(false, Ordering::Release);
        drop(session);
        drop(fire);
        drop(job);
        if let Some(progress) = progress.as_mut() {
            progress.state = if stop_result.is_ok() {
                JobState::Cancelled
            } else {
                JobState::Failed
            };
            progress.error_message = stop_result.as_ref().err().cloned();
        }
        remember_job_progress(ctx, progress)?;
        stop_result.map_err(|error| ServiceError::machine(format!(
            "The machine stop could not be confirmed. Beam Bench will stay open. Use the physical emergency stop or disconnect laser power, then retry. {error}"
        )))?;
        ctx.emit_event("machine.disconnected", json!({ "reason": "app_shutdown" }));
        Ok(())
    })();
    if result.is_err() {
        // Discard requests queued during a failed close attempt.
        ctx.fire_stop_generation.fetch_add(1, Ordering::AcqRel);
        ctx.shutting_down.store(false, Ordering::Release);
    }
    result
}

fn interrupt_d1_serial(ctx: &ServiceContext) -> bool {
    if let Ok(stop) = ctx.xtool_d1_serial_stop.lock()
        && let Some(stop) = stop.as_ref()
    {
        stop.interrupt();
        return true;
    }
    false
}

fn interrupt_xtool_v2(ctx: &ServiceContext) -> bool {
    let flag = ctx
        .xtool_v2_stop_flag
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().cloned());
    if let Some(flag) = flag {
        flag.store(true, Ordering::Release);
        return true;
    }
    false
}

pub fn emergency_stop(ctx: &ServiceContext) -> ServiceResult<()> {
    // A crash elsewhere must not leave the machine unstoppable.
    ctx.recover_machine_locks();
    // Signal cancellation before any helper can wait for a controller lock.
    let request = ctx
        .emergency_stop_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    beambench_serial::interrupt_busy_waits();
    super::galvo_io::disarm_foot_pedal(ctx);
    let d1_serial_connected = interrupt_d1_serial(ctx);
    let _ = interrupt_xtool_v2(ctx);
    let _ = force_laser_fire_stop(ctx, "emergency_stop");
    // Still set only if the off command could not be confirmed.
    let unconfirmed_fire = ctx
        .active_laser_fire
        .lock()
        .ok()
        .and_then(|fire| fire.as_ref().map(|fire| fire.token.clone()));
    ctx.machine_coordinates_valid
        .store(false, Ordering::Release);
    ctx.active_jog.store(false, Ordering::Release);
    // An xTool status poll or job upload can hold the session for seconds.
    // Deliver the stop on its own connection first; the session path below
    // still confirms it.
    let xtool_endpoint = ctx
        .xtool_stop_endpoint
        .lock()
        .ok()
        .and_then(|endpoint| endpoint.clone());
    if d1_serial_connected || matches!(xtool_endpoint, Some((_, _, ControllerDriverId::XToolD1))) {
        clear_relative_frame_confirmation(ctx)?;
    }
    if let Some((host, port, driver)) = xtool_endpoint
        && let Err(error) = send_xtool_independent_stop(&host, port, driver)
    {
        tracing::warn!(error = %error, "xTool direct stop failed; using the session path");
    }
    // Do not take `job` here: start/frame hold it through planning, which can
    // take seconds. The stop only needs the session.
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let Some(session) = session_lock.as_mut() else {
        let mut cleanup = ctx
            .failed_grbl_stop
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, result)) = cleanup.take_if(|(id, _)| *id == request) {
            return result.map_err(|error| ServiceError::machine(failed_job_stop_warning(error)));
        }
        return Err(ServiceError::invalid_state("Not connected"));
    };

    let mut recovered_after_reopen = false;
    let stop_result: Result<(), String> = match session {
        MachineSessionHandle::Grbl(session) => match send_grbl_emergency_stop(session) {
            Ok(()) => Ok(()),
            Err(initial_error) => {
                // USB serial resets can invalidate an open handle or briefly
                // remove the endpoint on any desktop platform. Retry the
                // connection for a bounded period, then resend only the stop.
                // Never rebuild or resume the interrupted job.
                let recheck_result = reconnect_and_recheck_grbl_emergency_stop(ctx, session);
                match recheck_result {
                    Ok(()) => {
                        recovered_after_reopen = true;
                        Ok(())
                    }
                    Err(recheck_error) => Err(format!(
                        "[emergency_stop_unconfirmed] Beam Bench could not confirm that the controller received the Emergency Stop. The automatic reconnect and recheck also failed. Initial error: {initial_error}. Recheck error: {recheck_error}. Use the machine's physical emergency stop or disconnect laser power now."
                    )),
                }
            }
        },
        _ => stop_session_output(session),
    };
    if stop_result.is_ok() && matches!(session_lock.as_ref(), Some(MachineSessionHandle::Jcz(_))) {
        super::galvo_io::finish_done_tracking(ctx, true);
    }
    let reset = super::galvo_io::clear_done_locked(ctx, &mut session_lock, true)
        .map(|_| ())
        .map_err(|e| e.message);
    let stop_result = stop_result.and(reset);
    let stop_result = stop_result.map_err(|error| {
        if error.contains("[emergency_stop_unconfirmed]")
            || error.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG)
        {
            error
        } else {
            format!(
                "[emergency_stop_unconfirmed] Beam Bench could not confirm that the controller received the Emergency Stop: {error}. Use the machine's physical emergency stop or disconnect laser power now."
            )
        }
    });

    // A failed stop must never leave Beam Bench holding a stale session. A
    // successful stop delivered through the recovery reopen is also closed so
    // the user must deliberately reconnect before issuing another command.
    let disconnect_session = stop_result.is_err() || recovered_after_reopen;
    if disconnect_session {
        if let Some(session) = session_lock.as_mut() {
            let _ = session.disconnect();
        }
        super::galvo_io::finish_done_tracking(ctx, false);
        *session_lock = None;
        if let Ok(mut stop) = ctx.xtool_v2_stop_flag.lock() {
            *stop = None;
        }
    }
    // Lock-order invariant: job is always acquired BEFORE session (see
    // tick_job), so the session lock must drop first.
    drop(session_lock);
    if stop_result.is_ok()
        && let Some(token) = unconfirmed_fire
        && let Ok(mut fire) = ctx.active_laser_fire.lock()
    {
        // The stop itself ended this hold. Its deadman has nothing left to
        // retry, and a halted controller would refuse the off command.
        let _ = fire.take_if(|fire| fire.token == token);
    }
    let recording = {
        let mut job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
        let session = ctx.session.try_lock().ok();
        retain_frame_stop_diagnostic(
            ctx,
            "frame_emergency_stop",
            job_lock.as_ref(),
            session.as_deref().and_then(Option::as_ref),
            stop_result.as_ref().err().cloned(),
        );
        let recording = job_recovery::take_recorder(ctx);
        *job_lock = None;
        clear_job_resources(ctx);
        recording
    };
    // The last periodic bookmark, at most about a second old, is a safe
    // place to continue from.
    if let Some(recorder) = recording {
        recorder.finish();
    }
    remember_job_progress(ctx, None)?;
    if disconnect_session {
        ctx.emit_event(
            "machine.disconnected",
            json!({
                "reason": if recovered_after_reopen {
                    "emergency_stop_recovered"
                } else {
                    "emergency_stop_unconfirmed"
                },
            }),
        );
    }
    match stop_result {
        Ok(()) => {
            ctx.emit_event(
                "machine.emergency_stop",
                json!({ "recovered_after_reopen": recovered_after_reopen }),
            );
            Ok(())
        }
        Err(error) => Err(ServiceError::machine(error)),
    }
}

/// Capture the current work position and store it as user_origin on the project.
/// Returns the captured (x, y) coordinates.
pub fn set_work_origin(ctx: &ServiceContext) -> ServiceResult<(f64, f64)> {
    ctx.atomic_edit(|| {
        // Capture a position reported after the button press. A cached status can
        // predate the user's most recent jog on controllers that report slowly.
        let captured = {
            let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
            let session = session_lock
                .as_mut()
                .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
            match session {
                session @ MachineSessionHandle::Grbl(_) => {
                    let position = session
                        .fresh_work_position(Duration::from_secs(1))
                        .map_err(|error| {
                            ServiceError::machine(format!("Could not set the user origin: {error}"))
                        })?
                        .ok_or_else(|| {
                            ServiceError::invalid_state(
                                "The connected controller does not report a work position",
                            )
                        })?;
                    (position.x, position.y)
                }
                MachineSessionHandle::Marlin(session) => {
                    if session.session_state() != SessionState::Ready {
                        return Err(ServiceError::invalid_state(
                            "Set work origin requires a ready idle controller",
                        ));
                    }
                    let position = session.set_user_origin().map_err(|error| {
                        ServiceError::machine(format!("Could not set the user origin: {error}"))
                    })?;
                    (position.x, position.y)
                }
                MachineSessionHandle::Smoothieware(session) => {
                    if session.session_state() != SessionState::Ready {
                        return Err(ServiceError::invalid_state(
                            "Set work origin requires a ready idle controller",
                        ));
                    }
                    let position = session.set_user_origin().map_err(|error| {
                        ServiceError::machine(format!("Could not set the user origin: {error}"))
                    })?;
                    (position.x, position.y)
                }
                MachineSessionHandle::XToolD1(_)
                | MachineSessionHandle::XToolM1(_)
                | MachineSessionHandle::XToolV2(_)
                | MachineSessionHandle::AliencellWifi(_) => {
                    return Err(invalid_capability(
                        "Set work origin",
                        ControllerFamily::Gcode,
                    ));
                }
                MachineSessionHandle::Ruida(_) => {
                    return Err(invalid_capability("Set work origin", ControllerFamily::Dsp));
                }
                MachineSessionHandle::Lihuiyu(_) => {
                    return Err(invalid_capability("Set work origin", ControllerFamily::Dsp));
                }
                MachineSessionHandle::Dsp(session) => {
                    let wp = &session.machine_status.work_position;
                    (wp.x, wp.y)
                }
                MachineSessionHandle::Bsl(_)
                | MachineSessionHandle::Jcz(_)
                | MachineSessionHandle::Galvo(_) => {
                    return Err(invalid_capability(
                        "Set work origin",
                        ControllerFamily::Galvo,
                    ));
                }
            }
        };

        // Store as user_origin on the project (with undo snapshot)
        {
            let mut proj_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
            let project = proj_guard
                .as_mut()
                .ok_or_else(|| ServiceError::not_found("No project open"))?;
            ctx.push_project_undo_snapshot(project)
                .map_err(ServiceError::internal)?;
            project.user_origin = Some(captured);
            project.dirty = true;
        }

        ctx.emit_event("machine.origin.set", json!({ "position": captured }));
        Ok(captured)
    })
}

pub fn reset_work_origin(ctx: &ServiceContext) -> ServiceResult<()> {
    ctx.atomic_edit(|| {
        // Verify connected (release lock before touching project)
        {
            let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
            let session = session_lock
                .as_mut()
                .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
            match session {
                MachineSessionHandle::Grbl(_) | MachineSessionHandle::Dsp(_) => {}
                MachineSessionHandle::Marlin(session) => {
                    if session.session_state() != SessionState::Ready {
                        return Err(ServiceError::invalid_state(
                            "Reset work origin requires a ready idle controller",
                        ));
                    }
                    session.reset_user_origin().map_err(|error| {
                        ServiceError::machine(format!("Could not reset the user origin: {error}"))
                    })?;
                }
                MachineSessionHandle::Smoothieware(session) => {
                    if session.session_state() != SessionState::Ready {
                        return Err(ServiceError::invalid_state(
                            "Reset work origin requires a ready idle controller",
                        ));
                    }
                    session.reset_user_origin().map_err(|error| {
                        ServiceError::machine(format!("Could not reset the user origin: {error}"))
                    })?;
                }
                MachineSessionHandle::XToolD1(_)
                | MachineSessionHandle::XToolM1(_)
                | MachineSessionHandle::XToolV2(_)
                | MachineSessionHandle::AliencellWifi(_) => {
                    return Err(invalid_capability(
                        "Reset work origin",
                        ControllerFamily::Gcode,
                    ));
                }
                MachineSessionHandle::Ruida(_) => {
                    return Err(invalid_capability(
                        "Reset work origin",
                        ControllerFamily::Dsp,
                    ));
                }
                MachineSessionHandle::Lihuiyu(_) => {
                    return Err(invalid_capability(
                        "Reset work origin",
                        ControllerFamily::Dsp,
                    ));
                }
                MachineSessionHandle::Bsl(_)
                | MachineSessionHandle::Jcz(_)
                | MachineSessionHandle::Galvo(_) => {
                    return Err(invalid_capability(
                        "Reset work origin",
                        ControllerFamily::Galvo,
                    ));
                }
            }
        }

        // Clear user_origin on the project (with undo snapshot)
        {
            let mut proj_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
            let project = proj_guard
                .as_mut()
                .ok_or_else(|| ServiceError::not_found("No project open"))?;
            ctx.push_project_undo_snapshot(project)
                .map_err(ServiceError::internal)?;
            project.user_origin = None;
            project.dirty = true;
        }

        ctx.emit_event("machine.origin.reset", json!({}));
        Ok(())
    })
}

/// The longest an air-assist test may run. The call waits this long with the
/// machine held, so it must not be open-ended.
const TEST_AIR_ASSIST_MAX_MS: u64 = 30_000;

pub fn test_air_assist(
    ctx: &ServiceContext,
    duration_ms: u64,
) -> ServiceResult<TestAirAssistResult> {
    if duration_ms > TEST_AIR_ASSIST_MAX_MS {
        return Err(ServiceError::invalid_input(format!(
            "An air-assist test can run for at most {} seconds",
            TEST_AIR_ASSIST_MAX_MS / 1000
        )));
    }
    let job_lock = lock_job_unless_macro(ctx)?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state("MACHINE_BUSY_JOB_RUNNING"));
    }

    let profile = active_profile(ctx)?;
    let on_gcode = profile.air_assist_on_gcode.clone();
    let off_gcode = profile.air_assist_off_gcode.clone();
    if on_gcode.trim().is_empty() || off_gcode.trim().is_empty() {
        return Err(ServiceError::invalid_input(
            "Active profile air-assist on/off G-code must not be empty",
        ));
    }
    let advisory_text = if profile.preset_id.as_deref() == Some("sculpfun_s30_pro_max_20w") {
        crate::ops::profiles::profile_presets()
            .into_iter()
            .find(|preset| preset.id == "sculpfun_s30_pro_max_20w")
            .and_then(|preset| preset.advisory_text.map(std::borrow::Cow::into_owned))
    } else {
        None
    };

    send_air_assist_lines(ctx, &on_gcode)?;
    std::thread::sleep(Duration::from_millis(duration_ms));
    send_air_assist_lines(ctx, &off_gcode)?;
    drop(job_lock);

    Ok(TestAirAssistResult {
        tested: true,
        duration_ms,
        air_assist_on_gcode: on_gcode,
        air_assist_off_gcode: off_gcode,
        advisory_text,
    })
}

fn send_air_assist_lines(ctx: &ServiceContext, gcode: &str) -> ServiceResult<()> {
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    match session {
        MachineSessionHandle::Grbl(session) => {
            for line in gcode.lines().map(str::trim).filter(|line| !line.is_empty()) {
                session
                    .send_command(line)
                    .map_err(|e| ServiceError::machine(e.to_string()))?;
            }
            Ok(())
        }
        MachineSessionHandle::Marlin(_)
        | MachineSessionHandle::Smoothieware(_)
        | MachineSessionHandle::Ruida(_)
        | MachineSessionHandle::Lihuiyu(_)
        | MachineSessionHandle::Jcz(_)
        | MachineSessionHandle::XToolD1(_)
        | MachineSessionHandle::XToolM1(_)
        | MachineSessionHandle::XToolV2(_)
        | MachineSessionHandle::AliencellWifi(_)
        | MachineSessionHandle::Dsp(_)
        | MachineSessionHandle::Bsl(_)
        | MachineSessionHandle::Galvo(_) => Err(ServiceError::invalid_state(
            "Air-assist G-code diagnostics are only supported for GRBL sessions",
        )),
    }
}

pub fn save_profile(
    ctx: &ServiceContext,
    profile: MachineProfile,
) -> ServiceResult<MachineProfile> {
    crate::ops::profiles::save_profile(
        ctx,
        crate::ops::profiles::SaveProfileInput {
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
}

/// Turn the connected BSL or JCZ galvo rotary motor by `steps` motor steps
/// (for rotary calibration and test turns). Interruptible by Stop/Emergency Stop.
pub fn galvo_rotary_turn(
    ctx: &ServiceContext,
    steps: i64,
    steps_per_rotation: Option<f64>,
    generation: u64,
    epoch: u64,
) -> ServiceResult<bool> {
    if steps == 0 {
        return Ok(true);
    }
    if steps.unsigned_abs() > beambench_galvo::jcz::rotary::MAX_AXIS_POSITION {
        return Err(ServiceError::invalid_input(
            "Requested rotary turn exceeds the controller step limit.",
        ));
    }
    let profile = active_profile(ctx)?;
    let spr = match steps_per_rotation {
        Some(v) if v.is_finite() && v > 0.0 => v,
        Some(_) => {
            return Err(ServiceError::invalid_input(
                "Rotary steps per rotation must be a positive number.",
            ));
        }
        None => profile.galvo_rotary_steps_per_rotation_value(),
    };
    let is_bsl = {
        let session = ctx.session.try_lock().map_err(|_| {
            ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
        })?;
        match session.as_ref() {
            Some(MachineSessionHandle::Bsl(_)) => true,
            Some(MachineSessionHandle::Jcz(_)) => false,
            _ => {
                return Err(ServiceError::invalid_state(
                    "Galvo rotary turning requires a connected BSL or JCZ galvo laser.",
                ));
            }
        }
    };
    if is_bsl {
        return crate::bsl_runtime::turn_rotary(ctx, steps, spr, generation, epoch);
    }
    let job = ctx
        .job
        .try_lock()
        .map_err(|_| ServiceError::busy("The laser is busy."))?;
    if job.is_some()
        || ctx.session_epoch.load(Ordering::Acquire) != epoch
        || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    {
        return Err(ServiceError::invalid_state(
            "The laser is busy or its connection changed.",
        ));
    }
    let mut handle = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    let Some(MachineSessionHandle::Jcz(jcz)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Galvo rotary turning requires a connected BSL or JCZ galvo laser.",
        ));
    };
    let cancelled = || {
        ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
    };
    jcz.turn_rotary(steps, spr, &cancelled)
        .map_err(ServiceError::machine)
}

/// Result of a manual generic galvo Z-axis jog (`move_galvo_z_axis`).
#[derive(Debug, Clone, Serialize)]
pub struct GalvoZMoveResult {
    /// Cumulative Z offset from session start in millimetres (`+` up, `-` down).
    /// `None` on non-G3 BSL controllers where `03 a0` is open-loop downward-only.
    pub offset_mm: Option<f64>,
    /// True when the move completed; false if interrupted by Stop.
    pub completed: bool,
}

/// Manually jog a generic galvo motorized Z-axis (JCZ LMC or non-G3 BSL) by
/// `delta_mm` millimetres (`+` = up/away from material, `-` = down/closer).
/// Refuses Gweike G3 profiles (which use calibrated focus lift), refuses when
/// rotary mode is active, enforces `max_travel_mm`, and enforces downward-only
/// + `MAX_DOWN_MM = 20.0` on non-G3 BSL boards.
pub fn move_galvo_z_axis(
    ctx: &ServiceContext,
    delta_mm: f64,
    generation: u64,
    epoch: u64,
) -> ServiceResult<GalvoZMoveResult> {
    if !delta_mm.is_finite() || delta_mm == 0.0 {
        return Err(ServiceError::invalid_input(
            "Z-axis jog distance must be a non-zero finite number.",
        ));
    }
    let profile = active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Disable rotary mode before moving the galvo Z axis.",
        ));
    }
    if profile.focus_step_pulses_per_mm().is_some() {
        return Err(ServiceError::invalid_state(
            "Use the calibrated G3 focus lift controls on this machine.",
        ));
    }
    if !profile.is_generic_galvo_z_profile() {
        return Err(ServiceError::invalid_state(
            "Generic galvo Z-axis control is available only on JCZ and non-G3 BSL galvo profiles.",
        ));
    }
    let galvo = profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Missing galvo settings on active profile."))?;
    if !galvo.z_axis.enabled {
        return Err(ServiceError::invalid_state(
            "Enable the motorized Z-axis in Device Settings before jogging Z.",
        ));
    }
    galvo
        .z_axis
        .validate()
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;

    let is_bsl = {
        let session = ctx.session.try_lock().map_err(|_| {
            ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
        })?;
        match session.as_ref() {
            Some(MachineSessionHandle::Bsl(_)) => true,
            Some(MachineSessionHandle::Jcz(_)) => false,
            _ => {
                return Err(ServiceError::invalid_state(
                    "Connect to a JCZ or BSL galvo laser before moving its Z axis.",
                ));
            }
        }
    };
    if is_bsl {
        if delta_mm > 0.0 {
            return Err(ServiceError::invalid_input(
                "Generic BSL Z-stepping supports downward moves only (toward the material). Raise the head manually on the column.",
            ));
        }
        let down_mm = -delta_mm;
        beambench_galvo::bsl::z_axis::validate_downward_z_step(
            0.0,
            down_mm,
            galvo.z_axis.max_travel_mm,
        )
        .map_err(ServiceError::invalid_input)?;
        let completed =
            crate::bsl_runtime::step_generic_z(ctx, down_mm, &galvo.z_axis, generation, epoch)?;
        return Ok(GalvoZMoveResult {
            offset_mm: None,
            completed,
        });
    }

    let job = ctx
        .job
        .try_lock()
        .map_err(|_| ServiceError::busy("The laser is busy."))?;
    if job.is_some()
        || ctx.session_epoch.load(Ordering::Acquire) != epoch
        || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    {
        return Err(ServiceError::invalid_state(
            "The laser is busy or its connection changed.",
        ));
    }
    let mut handle = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    let Some(MachineSessionHandle::Jcz(jcz)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to a JCZ or BSL galvo laser before moving its Z axis.",
        ));
    };
    jcz.sync_z_axis_config(galvo.z_axis);
    let cancelled = || {
        ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
    };
    let offset_mm = jcz
        .move_z_axis(delta_mm, &cancelled)
        .map_err(ServiceError::machine)?;
    Ok(GalvoZMoveResult {
        offset_mm: Some(offset_mm),
        completed: true,
    })
}

/// Trace the rotary apex centerline and active strip window with the red dot
/// on a connected BSL or JCZ galvo machine while `rotary_enabled` is true.
pub fn frame_galvo_rotary_centerline(
    ctx: &ServiceContext,
    estop_generation: u64,
) -> ServiceResult<Option<JobProgress>> {
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    let profile = active_profile(ctx)?;
    if !profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Enable rotary mode before framing the rotary centerline.",
        ));
    }
    let settings = profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Active profile has no galvo settings."))?;
    let rotary_cfg = beambench_galvo::GalvoRotaryConfig::from_profile(&profile, settings)
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;

    // Use the open project's artwork span along the non-rotary axis when
    // available; fall back to the central 80% of the field otherwise.
    let artwork_span = ctx
        .project
        .try_lock()
        .ok()
        .and_then(|proj| proj.as_ref().and_then(calculate_job_origin_bounds))
        .map(|b| {
            if rotary_cfg.front_to_back {
                (b.min.y, b.max.y)
            } else {
                (b.min.x, b.max.x)
            }
        });
    let points = beambench_galvo::rotary_centerline_frame_points(&rotary_cfg, artwork_span);

    let is_bsl = {
        let session = ctx.session.try_lock().map_err(|_| {
            ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
        })?;
        match session.as_ref() {
            Some(MachineSessionHandle::Bsl(_)) => true,
            Some(MachineSessionHandle::Jcz(_)) => false,
            _ => {
                return Err(ServiceError::invalid_state(
                    "Rotary centerline framing requires a connected BSL or JCZ galvo laser.",
                ));
            }
        }
    };
    if is_bsl {
        crate::ops::planning::preview_bsl_rotary_centerline(
            ctx,
            &profile,
            settings,
            &points,
            estop_generation,
        )?;
        return Ok(None);
    }

    let sleep = crate::power::SleepGuard::acquire();
    let job_lock = lock_job_unless_macro(ctx)?;
    if ctx.shutting_down.load(Ordering::Acquire) {
        return Err(ServiceError::invalid_state("Beam Bench is shutting down"));
    }
    if job_lock.is_some() {
        return Err(ServiceError::conflict(
            "A job is already active. Cancel or wait for it to finish.",
        ));
    }
    super::galvo_io::require_done_inactive(ctx)?;
    let bounds = points
        .iter()
        .map(|&p| Bounds::new(p, p))
        .reduce(|a, b| a.union(&b))
        .unwrap_or_else(|| {
            Bounds::new(
                Point2D::new(0.0, 0.0),
                Point2D::new(settings.field_width_mm, settings.field_height_mm),
            )
        });
    let frame_plan = ExecutionPlan {
        id: uuid::Uuid::new_v4(),
        project_id: uuid::Uuid::nil(),
        revision_hash: "galvo-rotary-centerline".to_string(),
        created_at: chrono::Utc::now(),
        bounds,
        total_distance_mm: 0.0,
        estimated_duration_secs: 0.25,
        segments: vec![beambench_planner::PlanSegment::Frame {
            path: points,
            power_percent: 0.0,
            speed_mm_min: 6000.0,
        }],
        layer_order: Vec::new(),
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    };
    let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    ensure_no_emergency_stop_since(ctx, estop_generation)?;
    let Some(MachineSessionHandle::Jcz(jcz)) = session_lock.as_ref() else {
        return Err(ServiceError::invalid_state(
            "Rotary centerline framing requires a connected BSL or JCZ galvo laser.",
        ));
    };
    if jcz.session_state() != SessionState::Ready {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to frame the rotary centerline.",
        ));
    }
    let prepared = PreparedFrame::Jcz(Box::new(
        build_jcz_frame_job(&jcz.job_inputs(), &frame_plan, None)
            .map_err(ServiceError::invalid_state)?,
    ));
    let progress = finish_frame_start(
        ctx,
        prepared,
        session_lock,
        job_lock,
        sleep,
        estop_generation,
        FrameStartOptions {
            repeat: true,
            relative_fingerprint: None,
            bounds,
        },
    )?;
    Ok(Some(progress))
}

/// Perform a laser-off 1-rotation (`+360°` / `-360°`) test turn on the
/// connected G-code controller's rotary axis using `M5`, `G21`, `G91`, a
/// controlled `G1` move of `±mm_per_rotation`, and mandatory `G90` restoration.
pub fn gcode_rotary_test_turn(
    ctx: &ServiceContext,
    direction: i8,
    axis_override: Option<beambench_core::RotaryAxis>,
    mm_per_rotation_override: Option<f64>,
    reverse_override: Option<bool>,
) -> ServiceResult<()> {
    if direction != 1 && direction != -1 {
        return Err(ServiceError::invalid_input(
            "Rotary test turn direction must be +1 or -1.",
        ));
    }
    let profile = active_profile(ctx)?;
    let axis = axis_override.unwrap_or(profile.rotary_axis);
    let mm_per_rotation = mm_per_rotation_override.unwrap_or(profile.rotary_mm_per_rotation);
    if !mm_per_rotation.is_finite() || mm_per_rotation <= 0.0 || mm_per_rotation > 10_000.0 {
        return Err(ServiceError::invalid_input(
            "Rotary mm per rotation must be a finite positive number up to 10,000 mm.",
        ));
    }
    let reverse = reverse_override.unwrap_or(profile.rotary_reverse_direction);
    let sign = f64::from(direction) * if reverse { -1.0 } else { 1.0 };
    let signed_distance = mm_per_rotation * sign;
    let feed_mm_min = profile.max_speed_mm_min.clamp(60.0, 1200.0);

    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    if job_lock.is_some() {
        return Err(ServiceError::busy(
            "Cannot run rotary test turn while a job is active.",
        ));
    }
    let _fire_guard = refuse_motion_during_test_fire(ctx)?;
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    check_pending_grbl_replies(ctx, session)?;
    let MachineSessionHandle::Grbl(grbl) = session else {
        return Err(ServiceError::invalid_state(
            "G-code rotary test turn requires a connected GRBL-family G-code controller.",
        ));
    };
    if !grbl.capabilities().supports_rotary {
        return Err(ServiceError::invalid_state(
            "The connected controller does not support Beam Bench's rotary workflow.",
        ));
    }
    if grbl.session_state() != SessionState::Ready
        || grbl.last_status().run_state != MachineRunState::Idle
    {
        return Err(ServiceError::busy(
            "The laser must be idle before running a rotary test turn.",
        ));
    }
    if axis == beambench_core::RotaryAxis::A
        && !controller_supports_rotary_axis_a(grbl.controller_model())
    {
        return Err(ServiceError::invalid_state(
            "4th-axis A rotary requires grblHAL, FluidNC, Marlin, or Smoothieware.",
        ));
    }
    let axis_letter = match axis {
        beambench_core::RotaryAxis::X => 'X',
        beambench_core::RotaryAxis::Y => 'Y',
        beambench_core::RotaryAxis::Z => 'Z',
        beambench_core::RotaryAxis::A => 'A',
    };
    // Always ensure laser off + millimetres before switching to G91.
    grbl.send_command("M5")
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    grbl.send_command("G21")
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    grbl.send_command("G91")
        .map_err(|e| ServiceError::machine(e.to_string()))?;
    let move_cmd = format!("G1 {axis_letter}{signed_distance:.3} F{feed_mm_min:.0}");
    let move_res = grbl.send_command(&move_cmd);
    if move_res.is_ok() {
        // A second click must not queue another turn against a stale Idle.
        grbl.mark_motion_dispatched();
    }
    // Always restore G90 absolute coordinates even if the G1 move fails.
    let restore_res = grbl.send_command("G90");
    move_res.map_err(|e| ServiceError::machine(e.to_string()))?;
    restore_res.map_err(|e| ServiceError::machine(e.to_string()))?;

    ctx.emit_event(
        "machine.rotary.test_turn",
        json!({
            "axis": axis,
            "direction": direction,
            "distance_mm": signed_distance,
            "feed_mm_min": feed_mm_min,
        }),
    );
    Ok(())
}

pub fn delete_profile(ctx: &ServiceContext, profile_id: MachineProfileId) -> ServiceResult<()> {
    crate::ops::profiles::delete_profile(ctx, profile_id)
}

pub fn set_active_profile(
    ctx: &ServiceContext,
    profile_id: Option<MachineProfileId>,
) -> ServiceResult<()> {
    crate::ops::profiles::set_active_profile(ctx, profile_id)
}

pub fn list_profiles(ctx: &ServiceContext) -> ServiceResult<Vec<MachineProfile>> {
    crate::ops::profiles::list_profiles(ctx)
}

pub fn persist_profiles(ctx: &ServiceContext) {
    persist_settings_to_disk(ctx);
}

fn start_d1_job(
    ctx: &ServiceContext,
    compiled: &D1CompiledJob,
    session: &mut XToolD1RuntimeSession,
    duration: Option<f64>,
    generation: u64,
) -> ServiceResult<ActiveJobHandle> {
    ensure_no_emergency_stop_since(ctx, generation)?;
    let mut job =
        XToolD1RuntimeJob::start(compiled, session, duration).map_err(ServiceError::machine)?;
    if let Err(interrupted) = ensure_no_emergency_stop_since(ctx, generation) {
        return match job.cancel(session) {
            Ok(_) => Err(interrupted),
            Err(stop) => Err(ServiceError::machine(format!(
                "{interrupted}. Stop could not be confirmed. Use the physical stop now. {stop}"
            ))),
        };
    }
    Ok(ActiveJobHandle::XToolD1(job))
}

fn d1_compile_config(profile: &MachineProfile, frame: bool) -> D1CompileConfig {
    let (width_mm, height_mm) = profile.workspace_dimensions_mm();
    D1CompileConfig {
        width_mm,
        height_mm,
        frame,
    }
}

fn validate_d1_scope(
    project: &beambench_core::Project,
    profile: &MachineProfile,
    session: &XToolD1RuntimeSession,
) -> ServiceResult<()> {
    let (width, height) = profile.workspace_dimensions_mm();
    let (stock_width, stock_height) = session.stock_workspace_mm();
    if project.start_from != StartFromMode::CurrentPosition {
        return Err(ServiceError::invalid_state(
            "xTool D1 requires Start From: Current Position. Position the laser spot manually, then complete a laser-off Frame before Start.",
        ));
    }
    if width > stock_width || height > stock_height {
        return Err(ServiceError::invalid_state(
            "The profile workspace exceeds the connected xTool D1 laser module. Apply the matching stock USB or Wi-Fi preset.",
        ));
    }
    if profile.origin != beambench_core::WorkspaceOrigin::TopLeft
        || project.workspace.origin != beambench_core::WorkspaceOrigin::TopLeft
    {
        return Err(ServiceError::invalid_state(
            "xTool D1 requires a top-left workspace origin. Apply its USB or Wi-Fi preset and use a top-left project workspace.",
        ));
    }
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "xTool D1 currently supports flat work only. Disable rotary mode.",
        ));
    }
    if profile.enable_laser_offset
        && (!profile.laser_offset_x.is_finite() || !profile.laser_offset_y.is_finite())
    {
        return Err(ServiceError::invalid_state(
            "xTool D1 laser pointer offset must be finite.",
        ));
    }
    Ok(())
}

/// Fail-closed D1 stock-workspace bounds check from the local `(0, 0)` head
/// anchor. When `shifted_offset` is supplied (during laser-off crosshair
/// framing), also verifies that the subsequent offset-shifted burn travel will
/// stay inside the D1 bed.
fn validate_d1_plan_bounds(
    bounds: &beambench_common::geometry::Bounds,
    width_mm: f64,
    height_mm: f64,
    shifted_offset: Option<(f64, f64)>,
) -> ServiceResult<()> {
    let fits = |min_x: f64, max_x: f64, min_y: f64, max_y: f64| {
        [min_x, max_x, min_y, max_y].iter().all(|v| v.is_finite())
            && max_x.max(0.0) - min_x.min(0.0) <= width_mm + 1e-6
            && max_y.max(0.0) - min_y.min(0.0) <= height_mm + 1e-6
    };
    if !fits(bounds.min.x, bounds.max.x, bounds.min.y, bounds.max.y) {
        return Err(ServiceError::invalid_state(
            "xTool D1 output exceeds the stock workspace.",
        ));
    }
    if let Some((ox, oy)) = shifted_offset
        && !fits(
            bounds.min.x + ox,
            bounds.max.x + ox,
            bounds.min.y + oy,
            bounds.max.y + oy,
        )
    {
        return Err(ServiceError::invalid_state(
            "xTool D1 burn motion with the active laser pointer offset exceeds the stock workspace.",
        ));
    }
    Ok(())
}

fn send_xtool_independent_stop(
    host: &str,
    port: u16,
    driver: ControllerDriverId,
) -> Result<(), String> {
    if driver == ControllerDriverId::XToolD1 {
        crate::xtool_d1_runtime::send_independent_stop(host, port)
    } else {
        crate::xtool_runtime::send_independent_stop(host, port)
    }
}

#[cfg(test)]
pub(crate) mod tests {

    /// Cancel as test cleanup. A mock that never answers a reset leaves the
    /// stop unconfirmed, which still releases the job.
    pub(crate) fn cancel_job_for_cleanup(ctx: &ServiceContext) {
        if let Err(error) = cancel_job(ctx) {
            assert!(
                error.message.contains("[emergency_stop_unconfirmed]"),
                "{error}"
            );
        }
        assert!(ctx.job.lock().unwrap().is_none());
    }
    use super::*;
    use crate::runtime::MachineSessionHandle;
    use crate::test_support::PersistTestGuard;
    use beambench_common::ConsoleDirection;
    use beambench_common::feedback::DiagnosticTerminalJob;
    use beambench_common::machine::{DeviceIdentity, DiscoveryCandidate};
    use beambench_core::object::ShapeKind;
    use beambench_core::{AppSettings, ObjectData, Project, ProjectObject};
    use beambench_dsp::DspSession;
    use beambench_grbl::GcodeConfig;
    use beambench_planner::{DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis};
    use beambench_serial::{MockSerialTransport, SerialError, SerialTransport};
    use chrono::Utc;
    use std::collections::VecDeque;
    use std::io::{ErrorKind, Read, Write};
    use std::net::{TcpListener, UdpSocket};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    static RUIDA_UDP_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn virtual_lihuiyu_uses_the_same_registered_usb_product_path() {
        let ctx = ServiceContext::new();
        let device = LihuiyuUsbDeviceInfo {
            bus_id: "virtual".to_string(),
            device_address: 4,
            port_numbers: vec![1, 2],
            vendor_id: beambench_lihuiyu::USB_VENDOR_ID,
            product_id: beambench_lihuiyu::USB_PRODUCT_ID,
            manufacturer: Some("Lihuiyu Studio Labs".to_string()),
            product: Some("M2 Nano".to_string()),
            serial_number: None,
            has_required_bulk_endpoints: Some(true),
            driver: Some("virtual-usb".to_string()),
            windows_driver_compatible: None,
        };
        let result = finish_lihuiyu_usb_connection(
            &ctx,
            beambench_lihuiyu::LihuiyuVirtualUsbIo::m2_nano(),
            device,
        )
        .unwrap();
        let ControllerConnectionResult::Connected {
            endpoint, choice, ..
        } = result
        else {
            panic!("explicit Lihuiyu USB selection must connect directly");
        };
        assert!(matches!(
            endpoint,
            ControllerConnectionEndpoint::Usb {
                vendor_id: beambench_lihuiyu::USB_VENDOR_ID,
                product_id: beambench_lihuiyu::USB_PRODUCT_ID,
                ..
            }
        ));
        assert_eq!(choice.driver, ControllerDriverId::Lihuiyu);
        assert!(!choice.requires_experimental_compatibility_handshake);

        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_model, Some(ControllerModel::LihuiyuM2Nano));
        assert_eq!(state.transport_kind, Some(TransportKind::UsbPacket));
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert!(!state.experimental_mode);
        assert!(state.capabilities.unwrap().can_run_job);

        home(&ctx).unwrap();
        unlock(&ctx).unwrap();
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 2.54,
                y_mm: -1.27,
                z_mm: None,
                feed_rate: 1_000.0,
                continuous: false,
            },
        )
        .unwrap();
        assert_eq!(machine_status(&ctx).unwrap().machine_position.x, 2.54);
        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn emergency_stop_reaches_a_lihuiyu_job_mid_transfer() {
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let device = LihuiyuUsbDeviceInfo {
            bus_id: "virtual".to_string(),
            device_address: 4,
            port_numbers: vec![1, 2],
            vendor_id: beambench_lihuiyu::USB_VENDOR_ID,
            product_id: beambench_lihuiyu::USB_PRODUCT_ID,
            manufacturer: Some("Lihuiyu Studio Labs".to_string()),
            product: Some("M2 Nano".to_string()),
            serial_number: None,
            has_required_bulk_endpoints: Some(true),
            driver: Some("virtual-usb".to_string()),
            windows_driver_compatible: None,
        };
        finish_lihuiyu_usb_connection(
            &ctx,
            beambench_lihuiyu::LihuiyuVirtualUsbIo::m2_nano(),
            device,
        )
        .unwrap();

        let mut project = Project::new("Lihuiyu mid-transfer stop");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        // Starting the job stages the transfer without uploading anything;
        // one tick advances it by at most one packet.
        let progress = start_job(&ctx).unwrap();
        assert_eq!(progress.state, JobState::Preparing);
        tick_job(&ctx).unwrap().unwrap();
        {
            let mut session_lock = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Lihuiyu(session)) = session_lock.as_mut() else {
                panic!("expected Lihuiyu session");
            };
            assert!(
                session.is_transferring(),
                "one tick must not upload the whole job"
            );
        }

        // Emergency stop between ticks: previously the synchronous upload
        // held the session lock for the whole burn, making this unreachable.
        emergency_stop(&ctx).unwrap();
        let mut session_lock = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Lihuiyu(session)) = session_lock.as_mut() else {
            panic!("expected Lihuiyu session");
        };
        assert!(!session.is_transferring());
        assert_eq!(session.machine_status().spindle_speed, 0.0);
    }

    #[test]
    fn emergency_stop_does_not_deadlock_against_a_concurrent_tick_loop() {
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = Arc::new(ServiceContext::with_settings(settings));
        let device = LihuiyuUsbDeviceInfo {
            bus_id: "virtual".to_string(),
            device_address: 4,
            port_numbers: vec![1, 2],
            vendor_id: beambench_lihuiyu::USB_VENDOR_ID,
            product_id: beambench_lihuiyu::USB_PRODUCT_ID,
            manufacturer: Some("Lihuiyu Studio Labs".to_string()),
            product: Some("M2 Nano".to_string()),
            serial_number: None,
            has_required_bulk_endpoints: Some(true),
            driver: Some("virtual-usb".to_string()),
            windows_driver_compatible: None,
        };
        finish_lihuiyu_usb_connection(
            &ctx,
            beambench_lihuiyu::LihuiyuVirtualUsbIo::m2_nano(),
            device,
        )
        .unwrap();

        let mut project = Project::new("Lihuiyu tick vs stop");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);
        start_job(&ctx).unwrap();

        // tick_job locks job -> session; emergency_stop used to hold session
        // while locking job. Hammer both concurrently: an inversion deadlocks
        // within these loops and trips the watchdog below.
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let ticker = {
            let ctx = Arc::clone(&ctx);
            std::thread::spawn(move || {
                for _ in 0..5_000 {
                    let _ = tick_job(&ctx);
                }
            })
        };
        let stopper = {
            let ctx = Arc::clone(&ctx);
            std::thread::spawn(move || {
                for _ in 0..500 {
                    let _ = emergency_stop(&ctx);
                }
            })
        };
        std::thread::spawn(move || {
            ticker.join().unwrap();
            stopper.join().unwrap();
            let _ = done_tx.send(());
        });
        done_rx
            .recv_timeout(Duration::from_secs(20))
            .expect("deadlock: emergency_stop and tick_job did not finish");
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn grbl_emergency_stop_reopens_once_and_disconnects_after_recovery() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        {
            let mut state = transport.lock().unwrap();
            state.fail_byte_writes = 1;
            state.banner_on_reopen = true;
        }

        emergency_stop(&ctx).unwrap();

        let state = transport.lock().unwrap();
        assert_eq!(state.open_count, 2, "the stale handle should reopen once");
        assert!(state.close_count >= 2, "recovered sessions must be closed");
        assert_eq!(
            state
                .bytes
                .iter()
                .filter(|bytes| bytes.as_slice() == grbl_commands::soft_reset())
                .count(),
            2,
            "the failed reset should be resent on the reopened endpoint"
        );
        drop(state);
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn grbl_emergency_stop_retries_transient_reopen_failures() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        {
            let mut state = transport.lock().unwrap();
            state.fail_byte_writes = 1;
            state.fail_open_attempts = 2;
            state.banner_on_reopen = true;
        }

        emergency_stop(&ctx).unwrap();

        let state = transport.lock().unwrap();
        assert_eq!(
            state.open_count, 4,
            "the initial connection plus three recovery opens should be attempted"
        );
        assert_eq!(state.fail_open_attempts, 0);
        drop(state);
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn grbl_emergency_stop_bounds_reopen_failures() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        {
            let mut state = transport.lock().unwrap();
            state.fail_byte_writes = 1;
            state.fail_open_attempts = EMERGENCY_STOP_RECONNECT_DELAYS.len();
        }

        let error = emergency_stop(&ctx).unwrap_err();

        assert!(error.message.contains("reconnect failed after 4 attempts"));
        assert!(error.message.contains("physical emergency stop"));
        assert_eq!(transport.lock().unwrap().open_count, 5);
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn grbl_emergency_stop_failure_clears_stale_state_and_requires_physical_stop() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport.lock().unwrap().fail_byte_writes = 2;

        let error = emergency_stop(&ctx).unwrap_err();

        assert!(error.message.contains("[emergency_stop_unconfirmed]"));
        assert!(
            error
                .message
                .contains("automatic reconnect and recheck also failed")
        );
        assert!(error.message.contains("physical emergency stop"));
        assert!(error.message.contains("disconnect laser power"));
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn idle_polling_recovers_from_one_transient_read_error() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport.lock().unwrap().fail_reads = 1;

        let status = machine_status(&ctx).unwrap();

        assert_eq!(status.run_state, MachineRunState::Idle);
        assert!(ctx.session.lock().unwrap().is_some());
    }

    #[test]
    fn idle_polling_disconnects_after_transport_error_recheck_fails() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport.lock().unwrap().fail_reads = 2;

        let error = machine_status(&ctx).unwrap_err();

        assert!(error.message.contains("[controller_connection_lost]"));
        assert!(error.message.contains("automatic recheck also failed"));
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn silent_grbl_session_gets_three_bounded_health_rechecks() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut session_lock = ctx.session.lock().unwrap();
        let session = session_lock.as_mut().unwrap();
        let bytes_before = transport.lock().unwrap().bytes.len();

        let error = refresh_idle_session_health_with_timeout(session, Duration::ZERO).unwrap_err();

        assert!(
            error
                .message
                .contains("did not answer routine status checks")
        );
        let status_queries = transport.lock().unwrap().bytes.len() - bytes_before;
        assert_eq!(status_queries, 4, "one routine query plus three rechecks");
    }

    #[test]
    fn manual_home_refuses_controller_disabled_homing_without_sending_motion() {
        for profile_homing in [false, true] {
            let (ctx, transport) = ready_grbl_context(MachineProfile {
                homing_enabled: profile_homing,
                ..MachineProfile::default()
            });
            transport.lock().unwrap().rx.push_back("$22=0".into());
            ctx.machine_coordinates_valid.store(true, Ordering::Release);

            let error = home(&ctx).unwrap_err();

            assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidState);
            assert!(error.message.contains("$22=0"));
            assert!(sent_lines(&transport).is_empty());
            assert!(ctx.machine_coordinates_valid.load(Ordering::Acquire));
            let session = ctx.session.lock().unwrap();
            assert_eq!(
                session.as_ref().unwrap().machine_status().run_state,
                MachineRunState::Idle
            );
        }
    }

    #[test]
    fn home_on_connect_runs_once_and_does_not_trust_the_profile_homing_flag() {
        let profile = MachineProfile {
            home_on_connect: true,
            homing_enabled: false,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        let session = ctx.session.lock().unwrap().take().unwrap();
        register_machine_session(&ctx, session, json!({}), None, None).unwrap();
        assert_eq!(transport.lock().unwrap().lines, vec!["$H"]);
        assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
        machine_status(&ctx).unwrap();
        session_state(&ctx).unwrap();
        assert_eq!(transport.lock().unwrap().lines, vec!["$H"]);
    }

    #[test]
    fn home_on_connect_respects_opt_in_rotary_and_controller_settings() {
        for (enabled, rotary, setting) in [
            (false, false, "$22=1"),
            (true, true, "$22=1"),
            (true, false, "$22=0"),
        ] {
            let (ctx, transport) = ready_grbl_context(MachineProfile {
                home_on_connect: enabled,
                rotary_enabled: rotary,
                ..MachineProfile::default()
            });
            transport.lock().unwrap().rx.push_back(setting.into());
            machine_status(&ctx).unwrap();
            let session = ctx.session.lock().unwrap().take().unwrap();
            register_machine_session(&ctx, session, json!({}), None, None).unwrap();
            assert!(transport.lock().unwrap().lines.is_empty());
            assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
        }
    }

    #[test]
    fn home_on_connect_works_from_startup_alarm_without_unlocking() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            home_on_connect: true,
            ..MachineProfile::default()
        });
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Alarm|MPos:0,0,0|FS:0,0>".into());
        machine_status(&ctx).unwrap();
        let session = ctx.session.lock().unwrap().take().unwrap();
        register_machine_session(&ctx, session, json!({}), None, None).unwrap();
        assert_eq!(transport.lock().unwrap().lines, vec!["$H"]);
        assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
    }

    #[test]
    fn homing_from_startup_alarm_sends_home_without_unlock_and_waits_for_completion() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Alarm|MPos:10,20,0|FS:0,0>".into());
        assert_eq!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Alarm
        );

        home(&ctx).unwrap();
        assert_eq!(transport.lock().unwrap().lines, vec!["$H"]);
        assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:10,20,0|FS:0,0>".into());
        assert_eq!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Home
        );
        assert!(
            home(&ctx).is_err(),
            "a second click must not send another $H"
        );
        assert_eq!(transport.lock().unwrap().lines, vec!["$H"]);

        transport.lock().unwrap().rx.push_back("ok".into());
        assert_eq!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Home
        );
        assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:0,0,0|WCO:0,0,0|FS:0,0>".into());
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.session_state, SessionState::Ready);
        assert!(state.machine_coordinates_valid);
    }

    #[test]
    fn homing_rechecks_pending_controller_state_before_sending_home() {
        for state in ["Run", "Jog", "Hold:0", "Door:0", "Home", "Check", "Sleep"] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            transport
                .lock()
                .unwrap()
                .rx
                .push_back(format!("<{state}|MPos:10,20,0|FS:0,0>"));
            assert!(home(&ctx).is_err(), "Home must reject {state}");
            assert!(transport.lock().unwrap().lines.is_empty());
        }
    }

    #[test]
    fn homing_from_alarm_rejects_an_active_job() {
        for job_state in [JobState::Preparing, JobState::Running, JobState::Paused] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
            if job_state != JobState::Preparing {
                let mut guard = ctx.session.lock().unwrap();
                let MachineSessionHandle::Grbl(session) = guard.as_mut().unwrap() else {
                    unreachable!()
                };
                job.start(session).unwrap();
                if job_state == JobState::Paused {
                    job.pause(session).unwrap();
                }
            }
            *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
            transport
                .lock()
                .unwrap()
                .rx
                .push_back("<Alarm|MPos:10,20,0|FS:0,0>".into());
            {
                let mut guard = ctx.session.lock().unwrap();
                guard.as_mut().unwrap().poll().unwrap();
            }
            let error = home(&ctx).unwrap_err();
            assert!(error.message.contains("job"), "{job_state:?}: {error}");
            assert!(
                !transport
                    .lock()
                    .unwrap()
                    .lines
                    .iter()
                    .any(|line| line == "$H" || line == "$X")
            );
        }
    }

    #[test]
    fn compatibility_sessions_expose_and_dispatch_manual_and_connection_homing() {
        use beambench_common::controller_choice::ControllerChoiceSource;
        for selection in [
            ExplicitControllerSelection::GenericGrblCompatible,
            ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::FluidNc,
            },
            ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::GrblHal,
            },
        ] {
            for transport_kind in [TransportKind::Serial, TransportKind::Tcp] {
                for (auto_home, status) in [(false, "Idle"), (true, "Alarm")] {
                    let profile = MachineProfile {
                        home_on_connect: auto_home,
                        ..MachineProfile::default()
                    };
                    let ctx = ServiceContext::with_settings(AppSettings {
                        active_profile_id: Some(profile.id),
                        machine_profiles: vec![profile],
                        ..AppSettings::default()
                    });
                    let transport = MockSerialTransport::new("generic-homing");
                    let handle = transport.handle();
                    let mut session = GrblSession::new(Box::new(transport));
                    session.connect().unwrap();
                    handle.enqueue_response("Grbl 1.3a ['$' for help]");
                    handle.enqueue_response("$22=1");
                    handle.enqueue_response("$23=7");
                    handle.enqueue_response(&format!("<{status}|MPos:100,75,0|FS:0,0>"));
                    session.poll().unwrap();
                    if status == "Idle" {
                        session.mark_ready().unwrap();
                    }
                    let choice = ResolvedControllerChoice {
                        selection: selection.clone(),
                        driver: match selection {
                            ExplicitControllerSelection::KnownDriver { driver } => driver,
                            _ => ControllerDriverId::Grbl,
                        },
                        source: ControllerChoiceSource::UserExperimentalOverride,
                        detected_identity: None,
                        requires_experimental_mode: true,
                        mismatch: false,
                        override_scope: None,
                        requires_experimental_compatibility_handshake: true,
                    };
                    register_machine_session(
                        &ctx,
                        MachineSessionHandle::Grbl(GrblRuntimeSession::from_choice_with_transport(
                            session,
                            &choice,
                            transport_kind,
                        )),
                        json!({}),
                        None,
                        Some(&choice),
                    )
                    .unwrap();
                    assert!(
                        runtime_state(&ctx).unwrap().capabilities.unwrap().can_home,
                        "{selection:?} via {transport_kind:?}"
                    );
                    if !auto_home {
                        home(&ctx).unwrap();
                    }
                    assert!(!machine_coordinates_valid(&ctx));
                    machine_status(&ctx).unwrap();
                    let sent: Vec<_> = ctx
                        .session
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .console_entries(100)
                        .into_iter()
                        .filter(|entry| entry.direction == beambench_common::ConsoleDirection::Sent)
                        .map(|entry| entry.content)
                        .collect();
                    assert_eq!(
                        sent,
                        vec!["$H"],
                        "{selection:?} via {transport_kind:?}, auto={auto_home}"
                    );
                    handle.enqueue_response("ok");
                    handle.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");
                    machine_status(&ctx).unwrap();
                    assert!(machine_coordinates_valid(&ctx));
                }
            }
        }
    }

    #[test]
    fn homing_from_alarm_remains_unavailable_in_rotary_mode() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            rotary_enabled: true,
            ..MachineProfile::default()
        });
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Alarm|MPos:0,0,0|FS:0,0>".into());
        machine_status(&ctx).unwrap();
        assert!(home(&ctx).unwrap_err().message.contains("rotary"));
        assert!(transport.lock().unwrap().lines.is_empty());
    }

    #[test]
    fn homing_from_alarm_failure_does_not_validate_coordinates() {
        for failure in ["ALARM:9", "error:5"] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            transport
                .lock()
                .unwrap()
                .rx
                .push_back("<Alarm|MPos:10,20,0|FS:0,0>".into());
            machine_status(&ctx).unwrap();
            home(&ctx).unwrap();
            transport.lock().unwrap().rx.push_back(failure.into());
            machine_status(&ctx).unwrap();
            assert!(
                !ctx.machine_coordinates_valid.load(Ordering::Acquire),
                "{failure}"
            );
        }
    }

    #[test]
    fn a_move_to_machine_zero_before_homing_is_refused_with_a_stable_code() {
        let (ctx, _transport) = ready_grbl_context(MachineProfile::default());
        let mut project = frame_project();
        project.start_from = StartFromMode::AbsoluteCoords;
        *ctx.project.lock().unwrap() = Some(project);

        let return_error = return_to_homed_xy(&ctx, 1000.0).unwrap_err();
        assert!(
            return_error
                .message
                .starts_with("[machine_zero_requires_home] "),
            "{return_error}"
        );

        let machine_move_error = move_laser_to_machine(
            &ctx,
            MoveLaserInput {
                x: 10.0,
                y: 10.0,
                z: None,
                feed_rate: 1000.0,
            },
        )
        .unwrap_err();
        assert!(
            machine_move_error
                .message
                .starts_with("[absolute_move_requires_home] "),
            "{machine_move_error}"
        );

        let project_point_error = move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 10.0,
                y: 10.0,
                z: None,
                feed_rate: 1000.0,
            },
        )
        .unwrap_err();
        assert!(
            project_point_error
                .message
                .starts_with("[absolute_move_requires_home] "),
            "{project_point_error}"
        );

        _transport.lock().unwrap().rx.push_back("$22=0".into());
        machine_status(&ctx).unwrap();
        let homing_disabled_error = move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 10.0,
                y: 10.0,
                z: None,
                feed_rate: 1000.0,
            },
        )
        .unwrap_err();
        assert!(
            homing_disabled_error
                .message
                .starts_with("[absolute_move_homing_disabled] "),
            "{homing_disabled_error}"
        );

        for mode in [StartFromMode::CurrentPosition, StartFromMode::UserOrigin] {
            _transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back("<Idle|MPos:0.000,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>".into());
            let mut empty_project = Project::new("Empty");
            empty_project.start_from = mode;
            *ctx.project.lock().unwrap() = Some(empty_project);
            let empty_error = move_laser_to_project_point(
                &ctx,
                MoveLaserInput {
                    x: 10.0,
                    y: 10.0,
                    z: None,
                    feed_rate: 1000.0,
                },
            )
            .unwrap_err();
            assert!(
                empty_error
                    .message
                    .starts_with("[no_enabled_output_to_position] "),
                "{mode:?}: {empty_error}"
            );
        }
    }

    #[test]
    fn a_move_on_a_machine_in_alarm_is_refused_with_a_stable_code() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let start = Instant::now();
        while session_state(&ctx).unwrap() == SessionState::Ready {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "the alarm was never noticed"
            );
            transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back("<Alarm|MPos:0,0,0|FS:0,0>".into());
        }

        let error = jog(
            &ctx,
            JogMachineInput {
                x_mm: 1.0,
                y_mm: 0.0,
                z_mm: None,
                feed_rate: 1000.0,
                continuous: false,
            },
        )
        .unwrap_err();

        assert!(
            error.message.starts_with("[machine_session_not_ready] "),
            "{error}"
        );
    }

    #[test]
    fn silent_homing_is_not_disconnected_by_the_idle_status_watchdog() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);

        home(&ctx).unwrap();
        assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
        let repeated_home = home(&ctx).unwrap_err();
        assert!(
            repeated_home.message.starts_with("[machine_not_idle] "),
            "{repeated_home}"
        );
        assert_eq!(
            transport
                .lock()
                .unwrap()
                .lines
                .iter()
                .filter(|line| line.as_str() == "$H")
                .count(),
            1
        );
        {
            let mut session_lock = ctx.session.lock().unwrap();
            let session = session_lock.as_mut().unwrap();
            refresh_idle_session_health_with_timeout(session, Duration::ZERO).unwrap();
        }
        assert!(ctx.session.lock().unwrap().is_some());

        // `$H` may remain completely silent until it returns `ok`. The next
        // explicit status confirms Idle and only then restores coordinate trust.
        {
            let mut state = transport.lock().unwrap();
            state.rx.push_back("ok".to_string());
            state.status_on_query.push_back(
                "<Idle|MPos:0.000,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>".to_string(),
            );
        }
        assert_eq!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Home
        );
        assert_eq!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Idle
        );
        assert!(ctx.machine_coordinates_valid.load(Ordering::Acquire));
    }

    #[test]
    fn set_origin_and_current_position_use_fresh_post_jog_coordinates() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut project = Project::new("Fresh position placement");
        project.start_from = StartFromMode::CurrentPosition;
        *ctx.project.lock().unwrap() = Some(project);
        {
            let mut state = transport.lock().unwrap();
            state.status_on_query.extend([
                "<Idle|MPos:80.710,59.650,0.000|FS:0,0>".to_string(),
                "<Idle|MPos:125.000,140.000,0.000|FS:0,0>".to_string(),
            ]);
        }

        let captured = set_work_origin(&ctx).unwrap();
        assert_eq!(captured, (80.71, 59.65));
        assert_eq!(
            ctx.project.lock().unwrap().as_ref().unwrap().user_origin,
            Some((80.71, 59.65))
        );

        planning::sync_current_position(&ctx).unwrap();
        assert_eq!(
            ctx.optimization_runtime.lock().unwrap().current_position,
            Some((125.0, 140.0))
        );
    }

    #[test]
    fn disconnect_always_releases_the_session_even_when_stop_is_unavailable() {
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let device = LihuiyuUsbDeviceInfo {
            bus_id: "virtual".to_string(),
            device_address: 4,
            port_numbers: vec![1, 2],
            vendor_id: beambench_lihuiyu::USB_VENDOR_ID,
            product_id: beambench_lihuiyu::USB_PRODUCT_ID,
            manufacturer: Some("Lihuiyu Studio Labs".to_string()),
            product: Some("M2 Nano".to_string()),
            serial_number: None,
            has_required_bulk_endpoints: Some(true),
            driver: Some("virtual-usb".to_string()),
            windows_driver_compatible: None,
        };
        let mut io = beambench_lihuiyu::LihuiyuVirtualUsbIo::m2_nano();
        io.fail_next_packet_writes(1);
        finish_lihuiyu_usb_connection(&ctx, io, device).unwrap();

        let mut project = Project::new("Lihuiyu stuck disconnect");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        // The ambiguous packet write fails the tick-driven transfer and
        // leaves the session in RecoveryRequired, where a software stop is
        // refused. Disconnect must still release the session; otherwise the
        // user is trapped until app restart.
        start_job(&ctx).unwrap();
        let mut guard = 0;
        loop {
            let progress = tick_job(&ctx).unwrap().unwrap();
            if progress.state == JobState::Failed {
                break;
            }
            guard += 1;
            assert!(guard < 10_000, "job did not fail: {progress:?}");
        }
        disconnect_machine(&ctx).unwrap();
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn grbl_detection_sweeps_known_rates_after_the_selected_rate() {
        assert_eq!(
            grbl_detection_baud_rates(921_600),
            vec![
                921_600, 115_200, 460_800, 230_400, 57_600, 38_400, 19_200, 9_600
            ]
        );
    }

    #[test]
    fn grbl_detection_includes_silent_legacy_rates() {
        let rates = grbl_detection_baud_rates(115_200);
        assert!(rates.contains(&9_600));
        assert!(rates.contains(&57_600));
    }

    #[test]
    fn marlin_detection_includes_its_documented_default_rate() {
        assert_eq!(marlin_detection_baud_rates(115_200), vec![115_200, 250_000]);
    }

    #[test]
    fn selected_baud_is_not_duplicated_in_detection_order() {
        assert_eq!(smoothieware_detection_baud_rates(115_200), vec![115_200]);
    }

    fn rejected_grbl_settings() -> ServiceError {
        ServiceError::machine(
            "transport error: connection failed: SetCommState failed: O parâmetro está incorreto. (Windows error 87)",
        )
    }

    fn connected_grbl_probe() -> GrblStatusAttempt {
        GrblStatusAttempt::Connected(Box::new(GrblSession::new(Box::new(
            beambench_serial::MockSerialTransport::new("baud-fallback-controller"),
        ))))
    }

    fn silent_grbl_probe() -> GrblStatusAttempt {
        GrblStatusAttempt::NoResponse {
            garbage_seen: false,
            readable_data_seen: false,
        }
    }

    #[test]
    fn atomstack_swift_uses_the_preset_baud_before_any_reset_or_fallback() {
        let ctx = ServiceContext::new();
        let preset = crate::ops::profiles::profile_presets()
            .into_iter()
            .find(|preset| preset.id == "atomstack_swift_7w")
            .unwrap();
        let mut attempts = Vec::new();
        let (_, baud) = detect_grbl_connection(
            &ctx,
            "COM3",
            preset.default_baud_rate,
            false,
            |baud, reset| {
                attempts.push((baud, reset));
                assert_eq!(baud, 460_800);
                assert!(!reset, "use the normal non-resetting status probe first");
                Ok(connected_grbl_probe())
            },
        )
        .unwrap();
        assert_eq!(baud, 460_800);
        assert_eq!(attempts, [(460_800, false)]);
    }

    #[test]
    fn grbl_detection_continues_when_a_labelled_ch340_recovery_step_rejects_a_rate() {
        // The CH340 opening recovery names its SetCommState steps. A rejected
        // rate reported from one of them is still a settings rejection.
        for step in [
            "SetCommState (CH340 initialization at 9600 baud)",
            "SetCommState (after CH340 initialization)",
        ] {
            let ctx = ServiceContext::new();
            let mut attempts = Vec::new();
            let (_, baud) = detect_grbl_connection(&ctx, "COM1", 115_200, false, |baud, reset| {
                assert!(!reset);
                attempts.push(baud);
                match baud {
                    115_200 => Ok(silent_grbl_probe()),
                    57_600 => Ok(connected_grbl_probe()),
                    _ => Err(ServiceError::machine(format!(
                        "transport error: connection failed: {step} failed: O parâmetro está incorreto. (Windows error 87)"
                    ))),
                }
            })
            .expect("a rejected rate in a recovery step must not end detection");
            assert_eq!(baud, 57_600);
            assert_eq!(attempts.first(), Some(&115_200));
        }
    }

    #[test]
    fn grbl_detection_reaches_lower_baud_after_windows_rejects_high_rates() {
        let ctx = ServiceContext::new();
        let mut attempts = Vec::new();
        let (_, baud) = detect_grbl_connection(&ctx, "COM1", 115_200, false, |baud, reset| {
            assert!(!reset);
            attempts.push(baud);
            match baud {
                115_200 => Ok(silent_grbl_probe()),
                57_600 => Ok(connected_grbl_probe()),
                _ => Err(rejected_grbl_settings()),
            }
        })
        .expect("unsupported fallback rates must not prevent a supported connection");
        assert_eq!(baud, 57_600);
        assert_eq!(attempts, [115_200, 921_600, 460_800, 230_400, 57_600]);
    }

    #[test]
    fn grbl_detection_reaches_classic_reset_after_rejected_baud_rates() {
        for (configured_baud, expected_resets) in
            [(115_200, vec![115_200]), (921_600, vec![921_600, 115_200])]
        {
            let ctx = ServiceContext::new();
            let mut resets = Vec::new();
            let (_, baud) =
                detect_grbl_connection(&ctx, "COM1", configured_baud, true, |baud, reset| {
                    if reset {
                        resets.push(baud);
                    }
                    if baud != 115_200 {
                        Err(rejected_grbl_settings())
                    } else if reset {
                        Ok(connected_grbl_probe())
                    } else {
                        Ok(silent_grbl_probe())
                    }
                })
                .expect("classic GRBL reset must remain reachable");
            assert_eq!(baud, 115_200);
            assert_eq!(resets, expected_resets);
            assert_eq!(ctx.recent_connection_events()[0].stage, "reset_retry");
        }
    }

    #[test]
    fn grbl_detection_recovers_from_an_unsupported_selected_baud() {
        let ctx = ServiceContext::new();
        let mut attempts = Vec::new();
        let (_, baud) = detect_grbl_connection(&ctx, "COM1", 921_600, false, |baud, reset| {
            assert!(!reset);
            attempts.push(baud);
            if baud == 921_600 {
                Err(rejected_grbl_settings())
            } else {
                Ok(connected_grbl_probe())
            }
        })
        .expect("the standard rate should still be tried");
        assert_eq!(baud, 115_200);
        assert_eq!(attempts, [921_600, 115_200]);
    }

    #[test]
    fn grbl_detection_keeps_auto_detection_non_resetting_after_rejected_rates() {
        let ctx = ServiceContext::new();
        let mut attempts = Vec::new();
        let error = detect_grbl_connection(&ctx, "COM1", 115_200, false, |baud, reset| {
            assert!(!reset);
            attempts.push(baud);
            if baud == 115_200 {
                Ok(silent_grbl_probe())
            } else {
                Err(rejected_grbl_settings())
            }
        })
        .err()
        .expect("silent port must not connect");
        assert_eq!(attempts, GRBL_DETECTION_BAUD_RATES);
        assert!(error.message.contains("[serial_open_no_response]"));
        assert!(
            !ctx.recent_connection_events()
                .iter()
                .any(|event| event.stage == "reset_retry")
        );
    }

    #[test]
    fn grbl_detection_retains_the_native_error_when_no_settings_are_accepted() {
        let ctx = ServiceContext::new();
        let original = rejected_grbl_settings().with_details(json!({"native_code": 87}));
        let error = detect_grbl_connection(&ctx, "COM1", 115_200, true, |_, reset| {
            assert!(!reset);
            Err(original.clone())
        })
        .err()
        .expect("port never opened");
        assert_eq!(error.message, original.message);
        assert_eq!(error.details, original.details);
    }

    #[test]
    fn grbl_detection_stops_on_transport_failures_during_a_baud_sweep() {
        for message in [
            "SetCommState failed: Device failure (Windows error 31)",
            "transport error: [serial_device_not_functioning] Could not start COM1: SetCommState (CH340 initialization at 9600 baud) failed: Device failure (Windows error 31). Windows reported that the USB serial adapter is not functioning.",
            "CreateFileW failed: Access denied (Windows error 5)",
            "CreateFileW failed: File not found (Windows error 2)",
            "CreateFileW failed: Invalid parameter (Windows error 87)",
            "GetCommState failed: Invalid parameter (Windows error 87)",
            "ReadFile failed: Invalid parameter (Windows error 87)",
        ] {
            let ctx = ServiceContext::new();
            let original = ServiceError::machine(message).with_details(json!({"port": "COM1"}));
            let mut attempts = Vec::new();
            let error = detect_grbl_connection(&ctx, "COM1", 115_200, true, |baud, reset| {
                assert!(!reset);
                attempts.push(baud);
                if baud == 115_200 {
                    Ok(silent_grbl_probe())
                } else {
                    Err(original.clone())
                }
            })
            .err()
            .expect("native transport failure must stop detection");
            assert_eq!(attempts, [115_200, 921_600]);
            assert_eq!(error.message, original.message);
            assert_eq!(error.details, original.details);
        }
    }

    #[test]
    fn auto_detection_preserves_transport_errors_without_protocol_retries() {
        for message in [
            "transport error: connection failed: Invalid argument",
            "[serial_port_unavailable] Could not open COM5: Access denied",
            "I/O error: device disconnected during status query",
        ] {
            let ctx = ServiceContext::new();
            let original = ServiceError::machine(message).with_details(json!({"errno": 22}));
            let error = continue_auto_detection_after_grbl(
                &ctx,
                "beambench-missing-serial-port".to_owned(),
                115_200,
                DeviceIdentity::default(),
                Some(original.clone()),
            )
            .unwrap_err();
            assert_eq!(error.message, original.message);
            assert_eq!(error.code, original.code);
            assert_eq!(error.details, original.details);
            assert!(ctx.recent_connection_events().is_empty());
            assert!(ctx.pending_controller_connection.lock().unwrap().is_none());
        }
    }

    const IDLE: &str = "<Idle|MPos:0.000,0.000,0.000|FS:0,0>";

    fn profile_with_power_scale(s_value_max: u32) -> MachineProfile {
        MachineProfile {
            s_value_max,
            ..MachineProfile::default()
        }
    }

    fn context_with_active_profile(profile: MachineProfile) -> ServiceContext {
        ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        })
    }

    fn manual_input(baud_rate: u32, confirmed_s_value_max: u32) -> ManualSerialConnectionInput {
        ManualSerialConnectionInput {
            port_name: "COM7".to_string(),
            baud_rate,
            controller: ManualSerialController::Grbl,
            confirmed_s_value_max,
        }
    }

    fn controller_answering(statuses: &[&str]) -> Arc<Mutex<RecordingTransportState>> {
        Arc::new(Mutex::new(RecordingTransportState {
            status_on_query: statuses
                .iter()
                .map(|status| (*status).to_string())
                .collect(),
            ..RecordingTransportState::default()
        }))
    }

    #[test]
    fn a_manual_connection_opens_the_chosen_speed_once_and_sends_only_status_queries() {
        let ctx = context_with_active_profile(profile_with_power_scale(255));
        let controller = controller_answering(&[IDLE, IDLE]);

        let result = connect_serial_manually_with(
            &ctx,
            manual_input(57_600, 255),
            RecordingTransport::new(Arc::clone(&controller)),
        )
        .unwrap();

        let ControllerConnectionResult::Connected {
            endpoint, choice, ..
        } = result
        else {
            panic!("expected a connection, got {result:?}");
        };
        assert_eq!(
            endpoint,
            ControllerConnectionEndpoint::Serial {
                port_name: "COM7".to_string(),
                baud_rate: 57_600
            }
        );
        assert_eq!(choice.driver, ControllerDriverId::Grbl);
        assert!(!choice.requires_experimental_mode);
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Ready);
        let controller = controller.lock().unwrap();
        // One port opening at one speed. No reset, no settings or identity
        // queries: only the read-only status query.
        assert_eq!(controller.open_count, 1);
        assert!(
            controller
                .bytes
                .iter()
                .all(|bytes| bytes.as_slice() == grbl_commands::status_query()),
            "{:?}",
            controller.bytes
        );
        assert!(controller.lines.is_empty(), "{:?}", controller.lines);
        // The power scale stays the confirmed one from the profile.
        assert_eq!(active_profile(&ctx).unwrap().s_value_max, 255);
    }

    #[test]
    fn a_manual_connection_needs_the_power_scale_confirmed_against_the_profile() {
        let ctx = context_with_active_profile(profile_with_power_scale(1000));
        let controller = controller_answering(&[IDLE, IDLE]);

        let error = connect_serial_manually_with(
            &ctx,
            manual_input(115_200, 255),
            RecordingTransport::new(Arc::clone(&controller)),
        )
        .unwrap_err();

        assert!(
            error
                .message
                .starts_with("[manual_connect_power_scale_unconfirmed] "),
            "{error}"
        );
        assert_eq!(controller.lock().unwrap().open_count, 0);
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn a_manual_connection_without_a_machine_profile_is_refused() {
        let ctx = ServiceContext::new();
        let controller = controller_answering(&[IDLE, IDLE]);

        let error = connect_serial_manually_with(
            &ctx,
            manual_input(115_200, 1000),
            RecordingTransport::new(Arc::clone(&controller)),
        )
        .unwrap_err();

        assert!(
            error.message.starts_with("[no_active_machine_profile] "),
            "{error}"
        );
        assert_eq!(controller.lock().unwrap().open_count, 0);
    }

    #[test]
    fn a_silent_controller_is_not_connected_manually_and_no_other_speed_is_tried() {
        let ctx = context_with_active_profile(profile_with_power_scale(1000));
        let controller = controller_answering(&[]);

        let error = connect_serial_manually_with(
            &ctx,
            manual_input(115_200, 1000),
            RecordingTransport::new(Arc::clone(&controller)),
        )
        .unwrap_err();

        assert!(
            error.message.starts_with("[manual_connect_no_status] "),
            "{error}"
        );
        assert!(error.message.contains("115200"), "{error}");
        let controller = controller.lock().unwrap();
        assert_eq!(controller.open_count, 1);
        assert_eq!(controller.close_count, 1);
        assert!(controller.lines.is_empty());
        drop(controller);
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn a_machine_that_is_moving_or_firing_is_not_connected_manually() {
        for status in [
            "<Run|MPos:1.000,0.000,0.000|FS:500,0>",
            "<Idle|MPos:0.000,0.000,0.000|FS:0,300>",
        ] {
            let ctx = context_with_active_profile(profile_with_power_scale(1000));
            let controller = controller_answering(&[status, status]);

            let error = connect_serial_manually_with(
                &ctx,
                manual_input(115_200, 1000),
                RecordingTransport::new(Arc::clone(&controller)),
            )
            .unwrap_err();

            assert!(error.message.contains("before connecting"), "{error}");
            assert!(ctx.session.lock().unwrap().is_none());
        }
    }

    #[test]
    fn a_manual_connection_is_refused_while_another_connection_is_open() {
        let (ctx, _transport) = ready_grbl_context(profile_with_power_scale(1000));
        let controller = controller_answering(&[IDLE, IDLE]);

        let error = connect_serial_manually_with(
            &ctx,
            manual_input(115_200, 1000),
            RecordingTransport::new(Arc::clone(&controller)),
        )
        .unwrap_err();

        assert!(error.message.contains("Disconnect first"), "{error}");
        assert_eq!(controller.lock().unwrap().open_count, 0);
    }

    fn manually_connected(
        statuses: &[&str],
    ) -> (ServiceContext, Arc<Mutex<RecordingTransportState>>) {
        let ctx = context_with_active_profile(profile_with_power_scale(1000));
        let controller = controller_answering(statuses);
        connect_serial_manually_with(
            &ctx,
            manual_input(115_200, 1000),
            RecordingTransport::new(Arc::clone(&controller)),
        )
        .unwrap();
        (ctx, controller)
    }

    #[test]
    fn emergency_stop_resets_a_manually_connected_controller() {
        let (ctx, controller) = manually_connected(&[IDLE, IDLE, IDLE]);

        emergency_stop(&ctx).unwrap();

        assert_eq!(sent_soft_resets(&controller), 1);
    }

    #[test]
    fn a_manually_connected_controller_that_stops_answering_is_reported_lost() {
        let (ctx, _controller) = manually_connected(&[IDLE, IDLE]);
        let mut session = ctx.session.lock().unwrap();
        let session = session.as_mut().expect("the manual connection is open");
        session.query_status().unwrap();
        std::thread::sleep(Duration::from_millis(20));

        let lost = refresh_idle_session_health_with_timeout(session, Duration::ZERO)
            .expect_err("a silent controller must be reported");

        assert!(
            lost.message.starts_with("[controller_connection_lost]"),
            "{lost}"
        );
    }

    #[test]
    fn serial_hold_ends_detection_before_identity_or_reset() {
        for allow_reset in [false, true] {
            let ctx = ServiceContext::new();
            let transport = MockSerialTransport::new("COM3");
            let handle = transport.handle();
            handle.enqueue_response("<Hold:0|MPos:0,0,0|FS:0,0>");
            let mut port = Some(transport);
            let error =
                detect_grbl_connection(&ctx, "COM3", 115_200, allow_reset, |baud, reset| {
                    assert!(!reset);
                    try_grbl_status_handshake(&ctx, baud, port.take().unwrap())
                })
                .err()
                .unwrap();
            assert!(error.message.contains("[controller_paused_on_connect]"));
            assert_eq!(handle.sent_bytes(), [b"?"]);
            assert!(handle.sent_lines().is_empty());
        }
    }

    #[test]
    fn initial_grbl_status_write_recovers_from_one_failure() {
        let ctx = ServiceContext::new();
        let transport = MockSerialTransport::new("COM3");
        let handle = transport.handle();
        handle.fail_next_byte_writes(1);
        handle.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");

        let result = try_grbl_status_handshake(&ctx, 115_200, transport).unwrap();
        assert!(matches!(result, GrblStatusAttempt::Connected(_)));
        assert_eq!(handle.sent_bytes(), [b"?"]);
        assert!(handle.sent_lines().is_empty());
        let events = ctx.recent_connection_events();
        assert!(
            events
                .iter()
                .any(|event| event.stage == "status_query_retry")
        );
        assert_eq!(events.last().unwrap().stage, "protocol_response");
    }

    #[test]
    fn initial_grbl_status_connects_when_port_becomes_writable_after_500ms() {
        let ctx = ServiceContext::new();
        let state = Arc::new(Mutex::new(RecordingTransportState {
            initial_write_delay: Duration::from_millis(500),
            status_on_query: ["<Idle|MPos:0,0,0|FS:0,0>".to_owned()].into(),
            ..Default::default()
        }));
        let result =
            try_grbl_status_handshake(&ctx, 115_200, RecordingTransport::new(state.clone()))
                .unwrap();
        assert!(matches!(result, GrblStatusAttempt::Connected(_)));
        let state = state.lock().unwrap();
        assert_eq!(state.open_count, 1);
        assert!(state.bytes.len() > 1);
        assert!(state.bytes.iter().all(|bytes| bytes == b"?"));
        assert!(state.lines.is_empty());
        assert!(state.status_on_query.is_empty());
    }

    #[test]
    fn initial_grbl_status_times_out_when_port_accepts_query_but_never_replies() {
        let ctx = ServiceContext::new();
        let state = Arc::new(Mutex::new(RecordingTransportState::default()));
        let start = Instant::now();
        let result =
            try_grbl_status_handshake(&ctx, 115_200, RecordingTransport::new(state.clone()))
                .unwrap();
        assert!(matches!(
            result,
            GrblStatusAttempt::NoResponse {
                garbage_seen: false,
                readable_data_seen: false
            }
        ));
        assert!(start.elapsed() < Duration::from_secs(5));
        let state = state.lock().unwrap();
        assert_eq!(state.bytes, [b"?"]);
        assert!(state.lines.is_empty());
        assert_eq!(state.close_count, 1);
        assert_eq!(
            ctx.recent_connection_events().last().unwrap().stage,
            "probe_no_response"
        );
    }

    #[test]
    fn persistent_grbl_status_write_failure_reaches_connection_diagnostics() {
        let ctx = ServiceContext::new();
        let transport = MockSerialTransport::new("COM3");
        let handle = transport.handle();
        handle.fail_next_byte_writes(usize::MAX);

        let start = Instant::now();
        let error = try_grbl_status_handshake(&ctx, 115_200, transport)
            .err()
            .expect("the port never became writable");
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(error.message.contains("injected byte write failure"));
        assert!(handle.sent_bytes().is_empty());
        assert!(handle.sent_lines().is_empty());
        let diagnostics = crate::ops::feedback::get_connection_diagnostics(&ctx).unwrap();
        let events = ctx.recent_connection_events();
        let stages: Vec<_> = events.iter().map(|event| event.stage.as_str()).collect();
        assert_eq!(
            stages,
            [
                "open_attempt",
                "transport_open",
                "status_query",
                "status_query_retry",
                "status_query_failed"
            ]
        );
        let failure = events.last().unwrap();
        assert_eq!(
            failure.error_code.as_deref(),
            Some("serial_status_write_failed")
        );
        assert_eq!(failure.error.as_deref(), Some(error.message.as_str()));
        assert_eq!(failure.port_name.as_deref(), Some("COM3"));
        assert_eq!(failure.baud_rate, Some(115_200));
        assert_eq!(diagnostics.machine.handshake_message, failure.message);
        assert!(
            diagnostics
                .known_issues
                .iter()
                .any(|issue| issue.code == "serial_status_write_failed")
        );
        assert!(
            diagnostics
                .known_issues
                .iter()
                .all(|issue| issue.code != "no_grbl_response")
        );
    }

    #[test]
    fn auto_detection_of_a_missing_port_reports_the_open_failure() {
        let ctx = ServiceContext::new();
        let error = begin_controller_connection(
            &ctx,
            BeginControllerConnectionInput {
                port_name: "beambench-missing-serial-port".to_owned(),
                baud_rate: 115_200,
                selection: ControllerSelection::AutoDetect,
            },
        )
        .unwrap_err();
        assert!(!error.message.contains("serial_protocol_unrecognized"));
        assert!(!error.message.contains("serial_open_no_response"));
        let events = ctx.recent_connection_events();
        assert_eq!(events.len(), 2, "Unexpected protocol retries: {events:?}");
        assert_eq!(events[0].stage, "open_attempt");
        assert_eq!(events[1].stage, "open_failed");
        assert_eq!(events[1].error.as_deref(), Some(error.message.as_str()));
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn auto_detection_still_probes_other_protocols_after_inconclusive_grbl() {
        for code in ["serial_open_no_response", "serial_protocol_unrecognized"] {
            let ctx = ServiceContext::new();
            let error = continue_auto_detection_after_grbl(
                &ctx,
                "beambench-missing-serial-port".to_owned(),
                115_200,
                DeviceIdentity::default(),
                Some(ServiceError::machine(format!(
                    "[{code}] GRBL probe inconclusive"
                ))),
            )
            .unwrap_err();
            let events = ctx.recent_connection_events();
            assert_eq!(events[0].stage, "protocol_retry");
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.stage == "protocol_probe")
                    .count(),
                3
            );
            assert_eq!(events.last().unwrap().error_code.as_deref(), Some(code));
            assert!(error.message.contains(&format!("[{code}]")));
            assert!(ctx.pending_controller_connection.lock().unwrap().is_none());
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum NetworkGrblFixture {
        Grbl,
        FluidNc,
        GrblHal,
        OemGrbl,
        LaserPecker,
    }

    struct NetworkRuidaFixture {
        port: u16,
        controller: Arc<Mutex<beambench_ruida::RuidaVirtualController>>,
        stop: Arc<AtomicBool>,
        server: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for NetworkRuidaFixture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let _ = UdpSocket::bind(("127.0.0.1", 0))
                .and_then(|socket| socket.send_to(&[0], ("127.0.0.1", self.port)));
            if let Some(server) = self.server.take() {
                server.join().unwrap();
            }
        }
    }

    fn spawn_network_ruida_fixture() -> NetworkRuidaFixture {
        spawn_network_ruida_fixture_with(beambench_ruida::RuidaVirtualController::rdc6442s())
    }

    fn spawn_network_ruida_fixture_with(
        virtual_controller: beambench_ruida::RuidaVirtualController,
    ) -> NetworkRuidaFixture {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let port = socket.local_addr().unwrap().port();
        let controller = Arc::new(Mutex::new(virtual_controller));
        let controller_for_server = Arc::clone(&controller);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_for_server = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            let mut buffer = vec![0_u8; beambench_ruida::MAX_UDP_DATAGRAM_SIZE];
            while !stop_for_server.load(Ordering::Acquire) {
                match socket.recv_from(&mut buffer) {
                    Ok((length, peer)) => {
                        if stop_for_server.load(Ordering::Acquire) {
                            break;
                        }
                        let response = controller_for_server
                            .lock()
                            .unwrap()
                            .receive_datagram(&buffer[..length]);
                        for datagram in response.datagrams {
                            socket.send_to(&datagram, peer).unwrap();
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(error) => panic!("Ruida UDP fixture read failed: {error}"),
                }
            }
        });
        NetworkRuidaFixture {
            port,
            controller,
            stop,
            server: Some(server),
        }
    }

    fn spawn_network_grbl_fixture(
        fixture: NetworkGrblFixture,
    ) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        spawn_network_grbl_fixture_with_status_delay(fixture, Duration::ZERO, false)
    }

    fn spawn_network_grbl_fixture_with_status_delay(
        fixture: NetworkGrblFixture,
        first_status_delay: Duration,
        ignore_first_query: bool,
    ) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = Vec::new();
            if matches!(fixture, NetworkGrblFixture::OemGrbl) {
                stream.write_all(b"Grbl 1.3a ['$' for help]\n").unwrap();
            }
            let mut line = Vec::new();
            let mut byte = [0_u8; 1];
            loop {
                match stream.read(&mut byte) {
                    Ok(0) => break,
                    Ok(_) if byte[0] == b'?' && line.is_empty() => {
                        commands.push("?".to_string());
                        if commands.len() == 1 {
                            if ignore_first_query {
                                continue;
                            }
                            std::thread::sleep(first_status_delay);
                        }
                        stream
                            .write_all(b"<Idle|MPos:0.000,0.000,0.000|FS:0,0>\n")
                            .unwrap();
                    }
                    Ok(_) if byte[0] == b'\n' => {
                        let command = String::from_utf8(std::mem::take(&mut line)).unwrap();
                        commands.push(command.clone());
                        match (fixture, command.as_str()) {
                            (NetworkGrblFixture::Grbl, "$I") => stream
                                .write_all(b"[VER:1.1h.20190825:]\n[OPT:V,15,128]\nok\n").unwrap(),
                            (NetworkGrblFixture::OemGrbl, "$I") => stream
                                .write_all(b"[VER:1.3a.20211103:]\nok\n").unwrap(),
                            (NetworkGrblFixture::OemGrbl, "$$") => stream
                                .write_all(b"$22=1\n$23=7\n$30=1000\n$32=1\n$130=200\n$131=150\nok\n").unwrap(),
                            (NetworkGrblFixture::OemGrbl, "$H") => stream
                                .write_all(b"<Home|MPos:100,75,0|FS:0,0>\nok\n<Idle|MPos:0,0,0|FS:0,0>\n").unwrap(),
                            (NetworkGrblFixture::FluidNc, "$I") => stream
                                .write_all(
                                    b"[VER:4.0 FluidNC v4.0.3 (esp32-wifi) :]\n[OPT:PHSW,15,128]\nok\n",
                                )
                                .unwrap(),
                            (NetworkGrblFixture::GrblHal, "$I") => stream
                                .write_all(
                                    b"[VER:1.1f.20260712:Beam Bench grblHAL fixture]\n[OPT:VN,35,1024]\nok\n",
                                )
                                .unwrap(),
                            (NetworkGrblFixture::GrblHal, "$I+") => stream
                                .write_all(
                                    b"[VER:1.1f.20260712:Beam Bench grblHAL fixture]\n[FIRMWARE:grblHAL]\n[COMPATIBILITY LEVEL:1]\nok\n",
                                )
                                .unwrap(),
                            (_, "$$") => stream
                                .write_all(b"$10=3\n$30=1000\n$32=1\nok\n")
                                .unwrap(),
                            _ => stream.write_all(b"error:3\n").unwrap(),
                        }
                    }
                    Ok(_) if byte[0] == b'\r' => {}
                    Ok(_) => line.push(byte[0]),
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                        ) =>
                    {
                        break;
                    }
                    Err(error) => panic!("network fixture read failed: {error}"),
                }
            }
            commands
        });
        (port, server)
    }

    fn assert_network_grbl_connection(
        fixture: NetworkGrblFixture,
        expected_driver: ControllerDriverId,
        expected_model: ControllerModel,
    ) {
        let (port, server) = spawn_network_grbl_fixture(fixture);
        let ctx = ServiceContext::new();
        let result = begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port,
                selection: ControllerSelection::AutoDetect,
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                endpoint: ControllerConnectionEndpoint::Tcp {
                    ref host,
                    port: connected_port,
                },
                ref choice,
            } if host == "127.0.0.1"
                && connected_port == port
                && choice.driver == expected_driver
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_driver, Some(expected_driver));
        assert_eq!(state.controller_model, Some(expected_model));
        assert_eq!(state.transport_kind, Some(TransportKind::Tcp));
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));

        disconnect_machine(&ctx).unwrap();
        let diagnostics = crate::ops::feedback::get_connection_diagnostics(&ctx).unwrap();
        assert_eq!(diagnostics.machine.transport_kind.as_deref(), Some("tcp"));
        assert_eq!(diagnostics.machine.baud_rate, None);
        assert!(
            diagnostics
                .machine
                .handshake_message
                .as_deref()
                .unwrap()
                .contains("firmware:")
        );
        assert!(
            diagnostics
                .known_issues
                .iter()
                .all(|issue| issue.code != "no_grbl_response")
        );
        let commands = server.join().unwrap();
        assert_eq!(commands.first().map(String::as_str), Some("?"));
        assert!(commands.iter().any(|command| command == "$I"));
        assert!(commands.iter().any(|command| command == "$$"));
    }

    #[test]
    fn grbl_tcp_connects_via_auto_explicit_and_generic_selections_without_motion() {
        for selection in [
            ControllerSelection::AutoDetect,
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            ControllerSelection::GenericGrblCompatible,
        ] {
            let (port, server) = spawn_network_grbl_fixture(NetworkGrblFixture::Grbl);
            let ctx = ServiceContext::new();
            let result = begin_network_controller_connection(
                &ctx,
                BeginNetworkControllerConnectionInput {
                    host: "127.0.0.1".to_string(),
                    port,
                    selection: selection.clone(),
                },
            )
            .unwrap();
            let result = match result {
                ControllerConnectionResult::Challenge {
                    attempt_id,
                    resolution,
                    ..
                } => {
                    // A silent GRBL endpoint can prove its protocol without
                    // identifying its firmware. Keep the user's explicit choice.
                    assert_eq!(selection, ControllerSelection::AutoDetect);
                    assert_eq!(
                        resolution.outcome,
                        ControllerChoiceOutcome::SelectionRequired
                    );
                    continue_controller_connection(
                        &ctx,
                        ContinueControllerConnectionInput {
                            attempt_id,
                            selection: ControllerSelection::KnownDriver {
                                driver: ControllerDriverId::Grbl,
                            },
                            decision: None,
                        },
                    )
                    .unwrap()
                }
                result => result,
            };
            assert!(matches!(result, ControllerConnectionResult::Connected {
                session_state: SessionState::Ready, ref choice, ..
            } if choice.driver == ControllerDriverId::Grbl
                && choice.requires_experimental_compatibility_handshake));
            assert_eq!(
                runtime_state(&ctx).unwrap().transport_kind,
                Some(TransportKind::Tcp)
            );
            disconnect_machine(&ctx).unwrap();
            let commands = server.join().unwrap();
            assert_eq!(commands.first().map(String::as_str), Some("?"));
            assert!(commands.iter().any(|command| command == "$I"));
            assert!(
                commands
                    .iter()
                    .all(|command| matches!(command.as_str(), "?" | "$I" | "$I+" | "$$")),
                "connection must only query the controller: {commands:?}"
            );
        }
    }

    #[test]
    fn grbl_tcp_retries_ignored_query_and_accepts_delayed_status() {
        for (delay, ignore_first_query) in
            [(Duration::from_millis(1200), false), (Duration::ZERO, true)]
        {
            let (port, server) = spawn_network_grbl_fixture_with_status_delay(
                NetworkGrblFixture::Grbl,
                delay,
                ignore_first_query,
            );
            let ctx = ServiceContext::new();
            let result = begin_network_controller_connection(
                &ctx,
                BeginNetworkControllerConnectionInput {
                    host: "127.0.0.1".to_string(),
                    port,
                    selection: ControllerSelection::KnownDriver {
                        driver: ControllerDriverId::Grbl,
                    },
                },
            )
            .unwrap();
            assert!(matches!(
                result,
                ControllerConnectionResult::Connected {
                    session_state: SessionState::Ready,
                    ..
                }
            ));
            disconnect_machine(&ctx).unwrap();
            let commands = server.join().unwrap();
            assert!(
                commands
                    .iter()
                    .take_while(|command| *command == "?")
                    .count()
                    >= 2
            );
            assert!(
                commands
                    .iter()
                    .all(|command| matches!(command.as_str(), "?" | "$I" | "$I+" | "$$"))
            );
        }
    }

    #[test]
    fn grbl_tcp_accepts_cr_only_and_fragmented_status_replies() {
        for chunks in [
            vec![b"<Idle|MPos:0,0,0|FS:0,0>\r".as_slice()],
            vec![
                b"startup\r".as_slice(),
                b"\n<Idle|MPos:0,0,0|FS:0,",
                b"0>\r",
                b"\n",
            ],
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let (sent, received) = std::sync::mpsc::channel();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut query = [0; 1];
                stream.read_exact(&mut query).unwrap();
                assert_eq!(query, [b'?']);
                for chunk in chunks {
                    stream.write_all(chunk).unwrap();
                    std::thread::sleep(Duration::from_millis(40));
                }
                sent.send(()).unwrap();
                let mut bytes = Vec::new();
                // Windows can reset a socket closed with unread reply bytes.
                // The handshake assertions above cover the controller reply;
                // this read only checks that no motion commands were sent.
                if let Err(error) = stream.read_to_end(&mut bytes) {
                    assert!(matches!(
                        error.kind(),
                        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                    ));
                }
                assert!(bytes.iter().all(|byte| *byte == b'?'));
            });
            let ctx = ServiceContext::new();
            let mut session = open_grbl_network_for_connection(&ctx, "127.0.0.1", port).unwrap();
            assert_eq!(session.status_report_count(), 1);
            assert!(session.received_byte_count().unwrap() > 0);
            received.recv_timeout(Duration::from_secs(2)).unwrap();
            session.disconnect().unwrap();
            server.join().unwrap();
        }
    }

    #[test]
    fn grbl_tcp_unrecognized_and_unterminated_replies_are_distinguished_from_silence() {
        for reply in [
            b"not a GRBL controller\r".as_slice(),
            b"<Idle|MPos:0,0,0|FS:0,0>",
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut query = [0; 1];
                stream.read_exact(&mut query).unwrap();
                assert_eq!(query, [b'?']);
                stream.write_all(reply).unwrap();
                let mut bytes = Vec::new();
                stream.read_to_end(&mut bytes).unwrap();
                assert!(bytes.iter().all(|byte| *byte == b'?'));
            });
            let ctx = ServiceContext::new();
            let error = open_grbl_network_for_connection(&ctx, "127.0.0.1", port)
                .err()
                .expect("unrecognized reply must be rejected");
            assert!(
                error
                    .message
                    .contains("received data, but no recognizable GRBL status reply"),
                "{}",
                error.message
            );
            assert!(ctx.session.lock().unwrap().is_none());
            server.join().unwrap();
        }
    }

    #[test]
    fn grbl_tcp_silent_controller_times_out_and_closes_transport() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let started = Instant::now();
        let ctx = ServiceContext::new();
        let error = open_grbl_network_for_connection(&ctx, "127.0.0.1", port)
            .err()
            .expect("silent controller must be rejected");
        assert!(
            error.message.starts_with("[network_grbl_no_status] "),
            "{error}"
        );
        assert!(error.message.contains("no response bytes were received"));
        assert!(started.elapsed() >= NETWORK_STATUS_TIMEOUT);
        assert!(started.elapsed() < Duration::from_secs(5));
        let bytes = server.join().unwrap();
        assert!(bytes.len() >= 2 && bytes.len() <= 12, "{bytes:?}");
        assert!(bytes.iter().all(|byte| *byte == b'?'));
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn grbl_tcp_controller_that_answers_differently_is_kept_for_a_bug_report() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            // Answers every status query, but never with a status report.
            let mut byte = [0u8; 1];
            while matches!(stream.read(&mut byte), Ok(1)) {
                if stream.write_all(b"ok\r\n[MADE-UP:reply]\r\n").is_err() {
                    break;
                }
            }
        });
        let ctx = ServiceContext::new();
        let error = open_grbl_network_for_connection(&ctx, "127.0.0.1", port)
            .err()
            .expect("a controller without status reports must be rejected");
        assert!(
            error.message.starts_with("[network_grbl_no_status] "),
            "{error}"
        );
        server.join().unwrap();

        let entries = ctx.frame_diagnostics.lock().unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.target == GRBL_NETWORK_LOG)
            .expect("the failed connection is recorded");
        assert_eq!(entry.level, "WARN");
        let message: serde_json::Value = serde_json::from_str(&entry.message).unwrap();
        let kept = &message["context"]["no_status_reply"];
        assert_eq!(kept["port"], port);
        assert!(kept["received_bytes"].as_u64().unwrap() > 0);
        let lines: Vec<&str> = kept["received_lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        assert!(lines.contains(&"ok"), "{lines:?}");
        assert!(lines.contains(&"[MADE-UP:reply]"), "{lines:?}");
        assert!(lines.len() <= NETWORK_REPLY_LINES_KEPT);
    }

    #[test]
    fn fluidnc_tcp_connection_uses_network_adapter_and_runtime() {
        assert_network_grbl_connection(
            NetworkGrblFixture::FluidNc,
            ControllerDriverId::FluidNc,
            ControllerModel::FluidNc,
        );
    }

    #[test]
    fn grblhal_tcp_connection_uses_extended_identity_and_network_runtime() {
        assert_network_grbl_connection(
            NetworkGrblFixture::GrblHal,
            ControllerDriverId::GrblHal,
            ControllerModel::GrblHal,
        );
    }

    #[test]
    fn oem_grbl_tcp_connection_homes_through_compatibility_choice() {
        let (port, server) = spawn_network_grbl_fixture(NetworkGrblFixture::OemGrbl);
        let profile = MachineProfile {
            home_on_connect: true,
            ..MachineProfile::default()
        };
        let ctx = ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        });
        let selection = ControllerSelection::KnownDriver {
            driver: ControllerDriverId::GrblHal,
        };
        let result = begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port,
                selection: selection.clone(),
            },
        )
        .unwrap();
        let result = match result {
            ControllerConnectionResult::Challenge { attempt_id, .. } => {
                continue_controller_connection(
                    &ctx,
                    ContinueControllerConnectionInput {
                        attempt_id,
                        selection,
                        decision: Some(ControllerMismatchDecision::ContinueSelectedExperimentally),
                    },
                )
                .unwrap()
            }
            result => result,
        };
        assert!(
            matches!(result, ControllerConnectionResult::Connected { ref choice, .. }
            if choice.requires_experimental_compatibility_handshake)
        );
        assert!(runtime_state(&ctx).unwrap().capabilities.unwrap().can_home);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !machine_coordinates_valid(&ctx) && Instant::now() < deadline {
            machine_status(&ctx).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(machine_coordinates_valid(&ctx));
        assert!(
            crate::ops::feedback::get_connection_diagnostics(&ctx)
                .unwrap()
                .known_issues
                .is_empty()
        );
        disconnect_machine(&ctx).unwrap();
        let commands = server.join().unwrap();
        assert_eq!(
            commands
                .iter()
                .filter(|command| command.as_str() == "$H")
                .count(),
            1
        );
        assert!(
            !commands
                .iter()
                .any(|command| command == "$X" || command.contains('='))
        );
    }

    #[test]
    fn grbl_tcp_selections_reject_motion_and_active_output() {
        for selection in [
            ControllerSelection::AutoDetect,
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            ControllerSelection::GenericGrblCompatible,
        ] {
            for (status, expected) in [
                ("<Run|MPos:0,0,0|FS:100,0>\n", "stop the machine"),
                ("<Idle|MPos:0,0,0|FS:0,100>\n", "active output"),
            ] {
                let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
                let port = listener.local_addr().unwrap().port();
                let (release, hold) = std::sync::mpsc::channel::<()>();
                let server = std::thread::spawn(move || {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut query = [0_u8; 1];
                    stream.read_exact(&mut query).unwrap();
                    assert_eq!(query, [b'?']);
                    stream.write_all(status.as_bytes()).unwrap();
                    let _ = hold.recv_timeout(Duration::from_secs(5));
                });
                let ctx = ServiceContext::new();
                let result = begin_network_controller_connection(
                    &ctx,
                    BeginNetworkControllerConnectionInput {
                        host: "127.0.0.1".to_string(),
                        port,
                        selection: selection.clone(),
                    },
                );
                let _ = release.send(());
                server.join().unwrap();
                let error = result.unwrap_err();
                assert!(error.message.contains(expected), "{error}");
                assert!(ctx.session.lock().unwrap().is_none());
            }
        }
    }

    /// A serial session that has already answered one status query, as the
    /// reset-free opening leaves it, with a second answer queued for the
    /// compatibility handshake.
    fn serial_session_reporting(status: &str) -> Box<GrblSession> {
        let transport = MockSerialTransport::new("mock-port");
        let handle = transport.handle();
        let mut session = Box::new(GrblSession::new(Box::new(transport)));
        session.connect().unwrap();
        let before = session.status_report_count();
        handle.enqueue_response(status);
        session.poll().unwrap();
        session.begin_validation_from_fresh_status(before).unwrap();
        handle.enqueue_response(status);
        session
    }

    #[test]
    fn grbl_connection_distinguishes_hold_from_motion() {
        let ctx = ServiceContext::new();
        for (state, code) in [
            ("Hold:0", "[controller_paused_on_connect]"),
            ("Hold:1", "[controller_paused_on_connect]"),
            ("Hold", "[controller_paused_on_connect]"),
            ("Run", "[controller_busy_on_connect]"),
            ("Jog", "[controller_busy_on_connect]"),
        ] {
            let session = serial_session_reporting(&format!("<{state}|MPos:0,0,0|FS:0,0>"));
            let error =
                finish_grbl_connection(&ctx, session, "mock-port", Some(115_200), true, true, true)
                    .err()
                    .unwrap();
            assert!(error.message.contains(code), "{state}: {error}");
        }
    }

    #[test]
    fn grbl_tcp_refuses_hold_without_reset_or_resume() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut first = [0];
            stream.read_exact(&mut first).unwrap();
            assert_eq!(&first, b"?");
            stream.write_all(b"<Hold:0|MPos:0,0,0|FS:0,0>\n").unwrap();
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            assert!(rest.iter().all(|byte| *byte == b'?'), "{rest:?}");
        });
        let error = open_grbl_network_for_connection(&ServiceContext::new(), "127.0.0.1", port)
            .err()
            .unwrap();
        server.join().unwrap();
        assert!(
            error.message.contains("[controller_paused_on_connect]"),
            "{error}"
        );
    }

    #[test]
    fn an_alarmed_controller_that_still_reports_power_can_be_connected() {
        // After a hard limit the controller waits for a reset and keeps
        // repeating the last programmed power. Refusing to connect would take
        // away the only way to send that reset from the app.
        let ctx = ServiceContext::new();
        let session = serial_session_reporting("<Alarm|MPos:-637.900,-684.000,0.000|FS:0,10>");

        let session =
            finish_grbl_connection(&ctx, session, "mock-port", Some(115_200), true, true, true)
                .unwrap();

        assert_eq!(session.session_state(), SessionState::Alarm);
    }

    #[test]
    fn an_idle_controller_that_reports_power_is_still_refused() {
        let ctx = ServiceContext::new();
        let session = serial_session_reporting("<Idle|MPos:0.000,0.000,0.000|FS:0,10>");

        let error =
            finish_grbl_connection(&ctx, session, "mock-port", Some(115_200), true, true, true)
                .err()
                .unwrap();

        assert!(error.message.contains("active output"), "{error}");
    }

    #[test]
    fn a_power_value_counts_as_live_output_only_outside_alarm() {
        let reporting = |run_state| MachineStatus {
            run_state,
            spindle_speed: 10.0,
            ..MachineStatus::default()
        };

        assert!(reports_live_output(&reporting(MachineRunState::Idle)));
        assert!(!reports_live_output(&reporting(MachineRunState::Alarm)));
        assert!(!reports_live_output(&MachineStatus::default()));
    }

    #[test]
    fn failed_tcp_handshake_is_reported_as_a_network_failure() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut query = [0_u8; 1];
            stream.read_exact(&mut query).unwrap();
            assert_eq!(query, [b'?']);
            stream.write_all(b"not a controller\n").unwrap();
        });
        let ctx = ServiceContext::new();
        let error = begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_owned(),
                port,
                selection: ControllerSelection::AutoDetect,
            },
        )
        .unwrap_err();
        server.join().unwrap();
        let diagnostics = crate::ops::feedback::get_connection_diagnostics(&ctx).unwrap();
        assert_eq!(diagnostics.machine.transport_kind.as_deref(), Some("tcp"));
        assert_eq!(diagnostics.machine.baud_rate, None);
        assert_eq!(
            diagnostics.machine.handshake_message.as_deref(),
            Some(error.to_string().as_str())
        );
        assert!(
            diagnostics
                .known_issues
                .iter()
                .any(|issue| issue.code == "network_connection_failed")
        );
        assert!(diagnostics.known_issues.iter().all(|issue| issue.code
            != "serial_port_unavailable"
            && issue.code != "no_grbl_response"));
    }

    #[test]
    fn laserpecker_tcp_connection_uses_status_only_and_skips_settings_queries() {
        let (port, server) = spawn_network_grbl_fixture(NetworkGrblFixture::LaserPecker);
        let ctx = ServiceContext::new();
        let result = begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::LaserPecker,
                },
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                ref choice,
                ..
            } if choice.driver == ControllerDriverId::LaserPecker
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(
            state.controller_driver,
            Some(ControllerDriverId::LaserPecker)
        );
        assert_eq!(state.controller_model, Some(ControllerModel::LaserPecker));
        assert_eq!(state.transport_kind, Some(TransportKind::Tcp));
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        let capabilities = state.capabilities.unwrap();
        assert!(capabilities.can_run_job);
        assert!(!capabilities.supports_rotary);

        disconnect_machine(&ctx).unwrap();
        let commands = server.join().unwrap();
        assert!(commands.iter().all(|command| command == "?"));
        assert!(commands.len() >= 2);
    }

    #[test]
    fn ruida_udp_connection_uses_exact_identity_and_real_runtime() {
        let _udp_guard = RUIDA_UDP_TEST_LOCK.lock().unwrap();
        let fixture = spawn_network_ruida_fixture();
        let ctx = ServiceContext::new();

        let result = begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port: fixture.port,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                endpoint: ControllerConnectionEndpoint::Udp {
                    ref host,
                    port,
                },
                ref choice,
            } if host == "127.0.0.1"
                && port == fixture.port
                && choice.driver == ControllerDriverId::Ruida
                && choice.detected_identity.as_ref().is_some_and(|identity| {
                    identity.family == ControllerFamily::Dsp
                        && identity.model == ControllerModel::Ruida
                        && identity.firmware_identity.as_deref() == Some("RDC6442S")
                })
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_driver, Some(ControllerDriverId::Ruida));
        assert_eq!(state.controller_model, Some(ControllerModel::Ruida));
        assert_eq!(state.transport_kind, Some(TransportKind::Udp));
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert_eq!(
            state.evidence_state,
            Some(ControllerEvidenceState::Emulated)
        );
        assert!(!state.experimental_mode);

        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn rdc6445g_connects_through_the_experimental_ruida_path() {
        let _udp_guard = RUIDA_UDP_TEST_LOCK.lock().unwrap();
        let unknown_target = beambench_ruida::RuidaCompatibilityTarget {
            model: "unverified-test-target",
            card_id: 0x1234_5678,
            transport: "ethernet_udp",
            port: beambench_ruida::RUIDA_UDP_PORT,
            magic: beambench_ruida::DEFAULT_MAGIC,
            known_machine_status_bits: beambench_ruida::KNOWN_MACHINE_STATUS_BITS,
        };
        let fixture = spawn_network_ruida_fixture_with(
            beambench_ruida::RuidaVirtualController::for_target(unknown_target, "RDC6445G-V1.0"),
        );
        let ctx = ServiceContext::new();

        let result = begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port: fixture.port,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected { ref choice, .. }
                if choice.detected_identity.as_ref().is_some_and(|identity| {
                    identity.firmware_identity.as_deref() == Some("RDC6445G")
                })
        ));
        let state = runtime_state(&ctx).unwrap();
        let capabilities = state.capabilities.unwrap();
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert!(capabilities.can_run_job);
        assert!(capabilities.can_frame);
        assert!(capabilities.can_home);
        assert!(capabilities.can_jog);
        assert_eq!(
            state
                .controller_info
                .as_ref()
                .unwrap()
                .get("Card ID")
                .map(String::as_str),
            Some("0x12345678")
        );
        assert_eq!(
            state
                .controller_info
                .unwrap()
                .get("Mainboard version")
                .map(String::as_str),
            Some("RDC6445G-V1.0")
        );
        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn rdc6445g_public_job_path_uploads_runs_and_confirms_completion() {
        let _udp_guard = RUIDA_UDP_TEST_LOCK.lock().unwrap();
        let target = beambench_ruida::RuidaCompatibilityTarget {
            model: "unverified-test-target",
            card_id: 0x1234_5678,
            transport: "ethernet_udp",
            port: beambench_ruida::RUIDA_UDP_PORT,
            magic: beambench_ruida::DEFAULT_MAGIC,
            known_machine_status_bits: beambench_ruida::KNOWN_MACHINE_STATUS_BITS,
        };
        let fixture = spawn_network_ruida_fixture_with(
            beambench_ruida::RuidaVirtualController::for_target(target, "RDC6445G-V1.0"),
        );
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port: fixture.port,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap();

        let mut project = Project::new("Ruida public path");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let progress = start_job(&ctx).unwrap();
        assert_eq!(progress.state, JobState::Preparing);
        // The upload is tick-driven; pump until the controller is executing.
        let mut guard = 0;
        while !fixture.controller.lock().unwrap().output_active() {
            let progress = tick_job(&ctx).unwrap().unwrap();
            assert_ne!(
                progress.state,
                JobState::Failed,
                "staged upload failed: {:?}",
                progress.error_message
            );
            guard += 1;
            assert!(guard < 10_000, "controller never started executing");
        }
        assert!(fixture.controller.lock().unwrap().selected_file().is_some());

        assert!(fixture.controller.lock().unwrap().complete_execution());
        let verifying = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(verifying.state, JobState::Running);
        assert!(fixture.controller.lock().unwrap().settle_completion());
        let completed = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(completed.state, JobState::Completed);
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(fixture.controller.lock().unwrap().files().is_empty());

        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn ruida_mid_upload_cancel_and_pause_have_clean_semantics() {
        let _udp_guard = RUIDA_UDP_TEST_LOCK.lock().unwrap();
        let fixture = spawn_network_ruida_fixture();
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port: fixture.port,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap();

        let mut project = Project::new("Ruida mid-upload cancel");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        // Advance past the announcement so the controller is mid-upload.
        start_job(&ctx).unwrap();
        tick_job(&ctx).unwrap().unwrap();
        assert!(fixture.controller.lock().unwrap().has_pending_upload());

        {
            let mut job_lock = ctx.job.lock().unwrap();
            let mut session_lock = ctx.session.lock().unwrap();
            let Some(ActiveJobHandle::Ruida(job)) = job_lock.as_mut() else {
                panic!("expected Ruida job");
            };
            let Some(MachineSessionHandle::Ruida(session)) = session_lock.as_mut() else {
                panic!("expected Ruida session");
            };
            // Pause cannot apply to an upload; the error must say so instead
            // of surfacing an invalid-phase failure.
            let error = job.pause(session).unwrap_err();
            assert!(
                error.contains("uploading"),
                "unexpected pause error: {error}"
            );
            // Cancel mid-upload performs a verified abort with no false
            // cleanup-failure diagnostic.
            let cancelled = job.cancel(session).unwrap();
            assert_eq!(cancelled.state, JobState::Cancelled);
            assert_eq!(cancelled.error_message, None);
        }
        {
            let controller = fixture.controller.lock().unwrap();
            assert!(
                !controller.has_pending_upload(),
                "cancel must close the controller's pending upload"
            );
            assert!(controller.files().is_empty());
        }

        // The connection remains fully usable: a fresh job starts executing.
        *ctx.job.lock().unwrap() = None;
        start_job(&ctx).unwrap();
        let mut guard = 0;
        while !fixture.controller.lock().unwrap().output_active() {
            let progress = tick_job(&ctx).unwrap().unwrap();
            assert_ne!(
                progress.state,
                JobState::Failed,
                "post-cancel upload failed: {:?}",
                progress.error_message
            );
            guard += 1;
            assert!(guard < 10_000, "post-cancel job never started");
        }
        cancel_job(&ctx).unwrap();
        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn ruida_public_motion_frame_pause_resume_and_cancel_are_native() {
        let _udp_guard = RUIDA_UDP_TEST_LOCK.lock().unwrap();
        let fixture = spawn_network_ruida_fixture();
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            laser_on_when_framing: true,
            ..MachineProfile::default()
        };
        let mut settings = AppSettings::default();
        settings.active_profile_id = Some(profile.id);
        settings.machine_profiles.push(profile.clone());
        let ctx = ServiceContext::with_settings(settings);
        begin_network_controller_connection(
            &ctx,
            BeginNetworkControllerConnectionInput {
                host: "127.0.0.1".to_string(),
                port: fixture.port,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap();

        home(&ctx).unwrap();
        assert!(ctx.machine_coordinates_valid.load(Ordering::Acquire));
        assert!(fixture.controller.lock().unwrap().settle_manual_motion());
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Ready);
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 2.5,
                y_mm: -1.25,
                z_mm: None,
                feed_rate: 600.0,
                continuous: false,
            },
        )
        .unwrap();
        assert_eq!(
            fixture.controller.lock().unwrap().position_micrometres(),
            (2_500, -1_250)
        );
        assert!(fixture.controller.lock().unwrap().settle_manual_motion());
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Ready);
        let status = machine_status(&ctx).unwrap();
        assert!((status.machine_position.x - 2.5).abs() < 1e-6);
        assert!((status.machine_position.y - (-1.25)).abs() < 1e-6);
        assert!((status.work_position.x - 2.5).abs() < 1e-6);
        assert!((status.work_position.y - (-1.25)).abs() < 1e-6);

        // Absolute Go within bed dimensions moves controller and updates readback;
        // out-of-bounds target fails closed.
        assert!(
            move_laser_to(
                &ctx,
                MoveLaserInput {
                    x: 505.0,
                    y: 20.0,
                    z: None,
                    feed_rate: 3_000.0,
                }
            )
            .is_err()
        );
        move_laser_to(
            &ctx,
            MoveLaserInput {
                x: 42.5,
                y: 18.25,
                z: None,
                feed_rate: 3_000.0,
            },
        )
        .unwrap();
        assert_eq!(
            fixture.controller.lock().unwrap().position_micrometres(),
            (42_500, 18_250)
        );
        assert!(fixture.controller.lock().unwrap().settle_manual_motion());
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Ready);
        let status_after_go = machine_status(&ctx).unwrap();
        assert!((status_after_go.machine_position.x - 42.5).abs() < 1e-6);
        assert!((status_after_go.machine_position.y - 18.25).abs() < 1e-6);

        let mut registration = Project::new("Registration");
        registration.workspace.bed_width_mm = 500.;
        registration.workspace.bed_height_mm = 500.;
        registration.workspace.origin = beambench_core::WorkspaceOrigin::TopRight;
        *ctx.project.lock().unwrap() = Some(registration);
        let pin = crate::ops::pin_point::capture_pin_point_position(&ctx, None, None).unwrap();
        assert_eq!(pin.x_mm, 457.5);
        fixture
            .controller
            .lock()
            .unwrap()
            .set_position_micrometres(61_000, 22_000);
        let captured =
            crate::ops::print_and_cut::capture_print_and_cut_machine_position(&ctx, 1, None, None)
                .unwrap();
        assert_eq!(captured.machine_position_1.unwrap().x, 439.);
        let mut project = Project::new("Ruida zero-output frame");
        let layer_id = project.ensure_default_layer();
        let bounds = Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0));
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            bounds,
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project.clone());

        let progress = frame_job(&ctx, "rectangular", &[], true, Some(3_000.0)).unwrap();
        assert_eq!(progress.state, JobState::Preparing);
        // The frame upload is tick-driven; pump until the file is selected
        // and executing on the controller.
        let mut guard = 0;
        while fixture.controller.lock().unwrap().selected_file().is_none()
            || fixture.controller.lock().unwrap().execution_state()
                != beambench_ruida::RuidaVirtualExecutionState::Running
        {
            let progress = tick_job(&ctx).unwrap().unwrap();
            assert_ne!(
                progress.state,
                JobState::Failed,
                "staged frame upload failed: {:?}",
                progress.error_message
            );
            guard += 1;
            assert!(guard < 10_000, "frame never started executing");
        }
        let mut expected_plan = build_frame_plan(&bounds, 0.0, 3_000.0);
        apply_workspace_origin_transform(
            &mut expected_plan.segments,
            project.workspace.origin,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        );
        expected_plan.bounds = calculate_plan_bounds(&expected_plan.segments);
        let expected = compile_ruida_execution_plan(&expected_plan, &project, &profile).unwrap();
        assert_eq!(
            fixture
                .controller
                .lock()
                .unwrap()
                .selected_file()
                .unwrap()
                .clear_bytes,
            expected.clear_bytes
        );

        pause_job(&ctx).unwrap();
        assert_eq!(
            fixture.controller.lock().unwrap().execution_state(),
            beambench_ruida::RuidaVirtualExecutionState::Paused
        );
        resume_job(&ctx).unwrap();
        assert_eq!(
            fixture.controller.lock().unwrap().execution_state(),
            beambench_ruida::RuidaVirtualExecutionState::Running
        );
        cancel_job(&ctx).unwrap();
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(fixture.controller.lock().unwrap().files().is_empty());

        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn ruida_usb_serial_supports_full_lifecycle_and_rejects_grbl_and_missing_ports() {
        use std::collections::VecDeque;

        // Missing COM port gives actionable Windows RDWorks / FTDI VCP guidance.
        let missing_err = begin_controller_connection(
            &ServiceContext::new(),
            BeginControllerConnectionInput {
                port_name: "   ".to_string(),
                baud_rate: RUIDA_USB_BAUD_RATE,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap_err();
        assert_eq!(
            missing_err.code,
            crate::error::ServiceErrorCode::InvalidInput
        );
        assert!(missing_err.message.contains("RDWorks"));
        assert!(missing_err.message.contains("FTDI"));
        assert!(missing_err.message.contains("VCP"));
        assert!(missing_err.message.contains("Ethernet"));

        // Non-115200 baud rate is rejected before opening the serial port.
        let baud_err = begin_controller_connection(
            &ServiceContext::new(),
            BeginControllerConnectionInput {
                port_name: "COM7".to_string(),
                baud_rate: 9_600,
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Ruida,
                },
            },
        )
        .unwrap_err();
        assert_eq!(baud_err.code, crate::error::ServiceErrorCode::InvalidInput);
        assert!(baud_err.message.contains("115200"));

        // Non-Ruida FTDI GRBL serial port is rejected with [ruida_usb_probe_inconclusive].
        struct GrblFtdiPort {
            rx: VecDeque<u8>,
        }
        impl RuidaUsbPort for GrblFtdiPort {
            fn write_all(&mut self, _bytes: &[u8]) -> std::io::Result<()> {
                self.rx.extend(b"Grbl 1.1h ['$' for help]\r\nerror:1\r\n");
                Ok(())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
            fn read(
                &mut self,
                buf: &mut [u8],
                _timeout: std::time::Duration,
            ) -> std::io::Result<usize> {
                let Some(byte) = self.rx.pop_front() else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "grbl timeout",
                    ));
                };
                buf[0] = byte;
                Ok(1)
            }
        }
        let grbl_ctx = ServiceContext::new();
        let grbl_err = finish_ruida_usb_connection_with_port(
            &grbl_ctx,
            GrblFtdiPort {
                rx: VecDeque::new(),
            },
            "COM9".to_string(),
            RUIDA_USB_BAUD_RATE,
            serial_device_identity("COM9"),
        )
        .unwrap_err();
        assert!(
            grbl_err.message.contains("[ruida_usb_probe_inconclusive]"),
            "unexpected error: {}",
            grbl_err.message
        );
        assert!(grbl_ctx.session.lock().unwrap().is_none());

        // Full Ruida USB session through service ops: connect, lift-table jog,
        // upload/start, pause, resume, cancel, cleanup, and disconnect.
        let mut profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            firmware_type: "ruida".to_string(),
            ruida_table_axis: RuidaTableAxis::Z,
            ..MachineProfile::default()
        };
        profile.default_baud_rate = RUIDA_USB_BAUD_RATE;
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let connected = finish_ruida_usb_connection_with_port(
            &ctx,
            beambench_ruida::RuidaVirtualUsbPort::rdc6442s(),
            "COM4".to_string(),
            RUIDA_USB_BAUD_RATE,
            serial_device_identity("COM4"),
        )
        .unwrap();
        assert!(matches!(
            connected,
            ControllerConnectionResult::Connected { ref choice, .. }
                if choice.driver == ControllerDriverId::Ruida && !choice.requires_experimental_mode
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_driver, Some(ControllerDriverId::Ruida));
        assert_eq!(state.transport_kind, Some(TransportKind::Serial));
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert!(!state.experimental_mode);
        let info = state.controller_info.unwrap();
        assert_eq!(
            info.get("Transport").map(String::as_str),
            Some("USB Serial (FTDI VCP)")
        );
        assert_eq!(info.get("Support tier").map(String::as_str), Some("Beta"));

        let target = MoveLaserInput {
            x: 10.,
            y: 10.,
            z: None,
            feed_rate: 600.,
        };
        ctx.machine_coordinates_valid
            .store(false, Ordering::Release);
        assert!(
            move_laser_to(&ctx, target.clone())
                .unwrap_err()
                .message
                .contains("known machine position")
        );
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.supports_z_moves = true;
            profile.ruida_table_axis = RuidaTableAxis::Disabled;
        }
        for go in [move_laser_to, move_laser_to_machine] {
            let err = go(
                &ctx,
                MoveLaserInput {
                    z: Some(1.),
                    ..target.clone()
                },
            )
            .unwrap_err();
            assert!(err.message.contains("Select a Ruida table axis"), "{err:?}");
        }

        let mut project = Project::new("Ruida USB job");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(30.0, 25.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.0,
                height: 15.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        start_job(&ctx).unwrap();
        for _ in 0..20 {
            let progress = tick_job(&ctx).unwrap().unwrap();
            if progress.state == JobState::Running {
                break;
            }
        }
        assert_eq!(
            job_progress(&ctx).unwrap().unwrap().state,
            JobState::Running
        );
        pause_job(&ctx).unwrap();
        assert_eq!(job_progress(&ctx).unwrap().unwrap().state, JobState::Paused);
        resume_job(&ctx).unwrap();
        assert_eq!(
            job_progress(&ctx).unwrap().unwrap().state,
            JobState::Running
        );
        cancel_job(&ctx).unwrap();
        assert!(ctx.job.lock().unwrap().is_none());

        disconnect_machine(&ctx).unwrap();
    }

    #[test]
    fn network_controller_connection_rejects_invalid_endpoints_before_opening_transport() {
        for input in [
            BeginNetworkControllerConnectionInput {
                host: "   ".to_string(),
                port: 23,
                selection: ControllerSelection::AutoDetect,
            },
            BeginNetworkControllerConnectionInput {
                host: "laser.local\nforged".to_string(),
                port: 23,
                selection: ControllerSelection::AutoDetect,
            },
            BeginNetworkControllerConnectionInput {
                host: "laser.local".to_string(),
                port: 0,
                selection: ControllerSelection::AutoDetect,
            },
        ] {
            let error = begin_network_controller_connection(&ServiceContext::new(), input)
                .expect_err("invalid network endpoint must fail before transport open");
            assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidInput);
        }
    }

    #[test]
    fn network_controller_connection_rejects_serial_only_choices_before_opening_transport() {
        for selection in [
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Snapmaker,
            },
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Smoothieware,
            },
        ] {
            let error = begin_network_controller_connection(
                &ServiceContext::new(),
                BeginNetworkControllerConnectionInput {
                    host: "127.0.0.1".to_string(),
                    port: 23,
                    selection,
                },
            )
            .expect_err("serial-only selection must fail before transport open");
            assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidInput);
        }
    }

    #[test]
    fn controller_connection_challenge_rejects_the_wrong_token_without_losing_attempt() {
        let ctx = ServiceContext::new();
        let pending = PendingControllerConnection {
            attempt_id: "attempt-owned-by-backend".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-port".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity {
                display_name: "Mock controller".to_string(),
                port_name: Some("mock-port".to_string()),
                ..DeviceIdentity::default()
            },
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Grbl {
                probe: beambench_grbl::GrblFamilyIdentityProbeResult {
                    identity: beambench_common::GrblFamilyIdentity::default(),
                    controller_info: beambench_grbl::GrblFamilyIdentityProbeOutcome::Succeeded,
                    extended_controller_info:
                        beambench_grbl::GrblFamilyIdentityProbeOutcome::Rejected(3),
                },
                session: Box::new(GrblSession::new(Box::new(MockSerialTransport::new(
                    "mock-port",
                )))),
            },
            created_at: Instant::now(),
        };
        *ctx.pending_controller_connection.lock().unwrap() = Some(pending);

        let error = continue_controller_connection(
            &ctx,
            ContinueControllerConnectionInput {
                attempt_id: "frontend-invented-token".to_string(),
                selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Grbl,
                },
                decision: None,
            },
        )
        .unwrap_err();

        assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidInput);
        assert_eq!(
            ctx.pending_controller_connection
                .lock()
                .unwrap()
                .as_ref()
                .map(|pending| pending.attempt_id.as_str()),
            Some("attempt-owned-by-backend")
        );
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn expired_controller_connection_challenge_is_closed_and_removed() {
        let ctx = ServiceContext::new();
        *ctx.pending_controller_connection.lock().unwrap() = Some(PendingControllerConnection {
            attempt_id: "expired-attempt".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-port".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Grbl {
                probe: beambench_grbl::GrblFamilyIdentityProbeResult {
                    identity: beambench_common::GrblFamilyIdentity::default(),
                    controller_info: beambench_grbl::GrblFamilyIdentityProbeOutcome::TimedOut,
                    extended_controller_info:
                        beambench_grbl::GrblFamilyIdentityProbeOutcome::NotAttempted,
                },
                session: Box::new(GrblSession::new(Box::new(MockSerialTransport::new(
                    "mock-port",
                )))),
            },
            created_at: Instant::now() - CONTROLLER_CONNECTION_CHALLENGE_TTL,
        });

        assert!(expire_controller_connection(&ctx, "expired-attempt").unwrap());
        assert!(ctx.pending_controller_connection.lock().unwrap().is_none());
        assert!(!expire_controller_connection(&ctx, "expired-attempt").unwrap());
    }

    #[test]
    fn exact_fluidnc_resolution_registers_an_experimental_named_session() {
        use beambench_common::controller_choice::{
            ControllerChoiceResolution, ControllerChoiceSource, ControllerOverrideUpdate,
        };
        use beambench_common::{
            GrblFamilyDialect, GrblFamilyIdentity, GrblFamilyIdentityEvidence,
            GrblFamilyIdentityStatus,
        };
        use beambench_grbl::{GrblFamilyIdentityProbeOutcome, GrblFamilyIdentityProbeResult};

        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock-fluidnc");
        transport.enqueue_response("Grbl 4.0 [FluidNC v4.0.3 (esp32-wifi) '$' for help]");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Validating);
        handle.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        let settings_handle = handle.clone();
        let settings_producer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            settings_handle.enqueue_response("$22=1");
            settings_handle.enqueue_response("$32=1");
            settings_handle.enqueue_response("ok");
        });

        let probe = GrblFamilyIdentityProbeResult {
            identity: GrblFamilyIdentity {
                dialect: GrblFamilyDialect::FluidNc,
                status: GrblFamilyIdentityStatus::Identified,
                firmware_identity: Some("FluidNC".to_string()),
                firmware_version: Some("4.0.3".to_string()),
                evidence: vec![GrblFamilyIdentityEvidence::ControllerInfoVersion],
            },
            controller_info: GrblFamilyIdentityProbeOutcome::Succeeded,
            extended_controller_info: GrblFamilyIdentityProbeOutcome::NotNeeded,
        };
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::FluidNc,
            },
            driver: ControllerDriverId::FluidNc,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: probe.identity.positive_identity(),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let pending = PendingControllerConnection {
            attempt_id: "fluidnc-attempt".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-fluidnc".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Grbl {
                probe,
                session: Box::new(session),
            },
            created_at: Instant::now(),
        };

        let result = finish_controller_connection_resolution(
            &ctx,
            pending,
            ControllerChoiceResolution {
                outcome: ControllerChoiceOutcome::Resolved {
                    choice: choice.clone(),
                },
                override_update: ControllerOverrideUpdate::Keep,
                replacement_override: None,
            },
        )
        .unwrap();
        settings_producer.join().unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                choice: connected_choice,
                ..
            } if connected_choice == choice
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_model, Some(ControllerModel::FluidNc));
        assert_eq!(state.controller_driver, Some(ControllerDriverId::FluidNc));
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert_eq!(
            state.evidence_state,
            Some(ControllerEvidenceState::Emulated)
        );
        assert!(state.capabilities.unwrap().can_home);
    }

    #[test]
    fn exact_grblhal_resolution_registers_an_experimental_named_session() {
        use beambench_common::controller_choice::{
            ControllerChoiceResolution, ControllerChoiceSource, ControllerOverrideUpdate,
        };
        use beambench_common::{
            GrblFamilyDialect, GrblFamilyIdentity, GrblFamilyIdentityEvidence,
            GrblFamilyIdentityStatus,
        };
        use beambench_grbl::{GrblFamilyIdentityProbeOutcome, GrblFamilyIdentityProbeResult};

        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock-grblhal");
        transport.enqueue_response("Grbl 1.1f ['$' for help]");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Validating);
        handle.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0|FW:grblHAL>");
        let settings_handle = handle.clone();
        let settings_producer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            settings_handle.enqueue_response("$22=1");
            settings_handle.enqueue_response("$32=1");
            settings_handle.enqueue_response("ok");
        });

        let probe = GrblFamilyIdentityProbeResult {
            identity: GrblFamilyIdentity {
                dialect: GrblFamilyDialect::GrblHal,
                status: GrblFamilyIdentityStatus::Identified,
                firmware_identity: Some("grblHAL".to_string()),
                firmware_version: Some("1.1f.20260712".to_string()),
                evidence: vec![GrblFamilyIdentityEvidence::FirmwareIdentityMessage],
            },
            controller_info: GrblFamilyIdentityProbeOutcome::Succeeded,
            extended_controller_info: GrblFamilyIdentityProbeOutcome::Succeeded,
        };
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::GrblHal,
            },
            driver: ControllerDriverId::GrblHal,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: probe.identity.positive_identity(),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let pending = PendingControllerConnection {
            attempt_id: "grblhal-attempt".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-grblhal".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Grbl {
                probe,
                session: Box::new(session),
            },
            created_at: Instant::now(),
        };

        let result = finish_controller_connection_resolution(
            &ctx,
            pending,
            ControllerChoiceResolution {
                outcome: ControllerChoiceOutcome::Resolved {
                    choice: choice.clone(),
                },
                override_update: ControllerOverrideUpdate::Keep,
                replacement_override: None,
            },
        )
        .unwrap();
        settings_producer.join().unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                choice: connected_choice,
                ..
            } if connected_choice == choice
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_model, Some(ControllerModel::GrblHal));
        assert_eq!(state.controller_driver, Some(ControllerDriverId::GrblHal));
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert_eq!(
            state.evidence_state,
            Some(ControllerEvidenceState::Emulated)
        );
        assert!(state.capabilities.unwrap().can_home);
    }

    #[test]
    fn marlin_preflight_reports_a_real_outcome_instead_of_hardcoded_pass() {
        use beambench_common::controller_choice::{
            ControllerChoiceResolution, ControllerChoiceSource, ControllerOverrideUpdate,
        };

        let profile = MachineProfile {
            bed_width_mm: 100.0,
            bed_height_mm: 100.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        let mut transport = MockSerialTransport::new("mock-marlin");
        transport.enqueue_response(
            "FIRMWARE_NAME:Marlin 2.1.3 SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Laser Cutter",
        );
        transport.enqueue_response("Cap:EMERGENCY_PARSER:1");
        transport.enqueue_response("ok");
        let mut session = MarlinSerialSession::new(
            Box::new(transport),
            MarlinSerialSessionConfig {
                poll_interval: Duration::ZERO,
                ..MarlinSerialSessionConfig::default()
            },
        );
        session.connect().unwrap();
        let probe = session.probe_identity().unwrap();
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
            driver: ControllerDriverId::Marlin,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: probe.identity.positive_identity(),
            requires_experimental_mode: true,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let pending = PendingControllerConnection {
            attempt_id: "marlin-preflight".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-marlin".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Marlin { probe, session },
            created_at: Instant::now(),
        };
        finish_controller_connection_resolution(
            &ctx,
            pending,
            ControllerChoiceResolution {
                outcome: ControllerChoiceOutcome::Resolved { choice },
                override_update: ControllerOverrideUpdate::Keep,
                replacement_override: None,
            },
        )
        .unwrap();

        // Geometry far outside the 100x100 bed must fail preflight; the
        // catch-all controller arm used to hardcode Pass.
        let mut project = Project::new("Marlin preflight");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(150.0, 150.0), Point2D::new(250.0, 250.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 100.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let report = run_preflight_check(&ctx).unwrap();
        assert_eq!(report.outcome, PreflightOutcome::Fail);
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.category == "bounds" && !check.passed),
            "expected a failing bed-bounds row, got: {:?}",
            report.checks
        );
    }

    #[test]
    fn exact_marlin_resolution_registers_and_completes_an_acknowledged_job() {
        use beambench_common::controller_choice::{
            ControllerChoiceResolution, ControllerChoiceSource, ControllerOverrideUpdate,
        };

        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock-marlin");
        transport.enqueue_response(
            "FIRMWARE_NAME:Marlin 2.1.3 SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Laser Cutter",
        );
        transport.enqueue_response("Cap:EMERGENCY_PARSER:1");
        transport.enqueue_response("ok");
        let transport_handle = transport.handle();
        let mut session = MarlinSerialSession::new(
            Box::new(transport),
            MarlinSerialSessionConfig {
                poll_interval: Duration::ZERO,
                ..MarlinSerialSessionConfig::default()
            },
        );
        session.connect().unwrap();
        let probe = session.probe_identity().unwrap();
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
            driver: ControllerDriverId::Marlin,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: probe.identity.positive_identity(),
            requires_experimental_mode: true,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let pending = PendingControllerConnection {
            attempt_id: "marlin-attempt".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-marlin".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Marlin { probe, session },
            created_at: Instant::now(),
        };

        let result = finish_controller_connection_resolution(
            &ctx,
            pending,
            ControllerChoiceResolution {
                outcome: ControllerChoiceOutcome::Resolved {
                    choice: choice.clone(),
                },
                override_update: ControllerOverrideUpdate::Keep,
                replacement_override: None,
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                choice: connected_choice,
                ..
            } if connected_choice == choice
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_model, Some(ControllerModel::Marlin));
        assert_eq!(state.controller_driver, Some(ControllerDriverId::Marlin));
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        let capabilities = state.capabilities.unwrap();
        assert!(capabilities.can_run_job);
        assert!(capabilities.can_frame);
        assert!(capabilities.can_jog);
        assert!(!capabilities.can_jog_continuous);
        assert!(capabilities.can_home);
        assert!(capabilities.reports_absolute_position);
        assert!(capabilities.can_set_origin);
        assert!(capabilities.can_pause_resume);
        assert!(capabilities.can_manual_fire);
        assert!(capabilities.supports_rotary);

        let mut session_guard = ctx.session.lock().unwrap();
        let MachineSessionHandle::Marlin(session) = session_guard.as_mut().unwrap() else {
            panic!("expected Marlin runtime session");
        };
        let mut job =
            MarlinRuntimeJob::start(vec!["M5".to_string(), "M400".to_string()], session).unwrap();
        transport_handle.enqueue_response("ok");
        assert_eq!(job.tick(session).state, JobState::Running);
        transport_handle.enqueue_response("ok");
        assert_eq!(job.tick(session).state, JobState::Completed);
        assert_eq!(session.session_state(), SessionState::Ready);
        for line in [
            "X:10.00 Y:20.00 Z:0.00",
            "ok",
            "ok",
            "X:0.00 Y:0.00 Z:0.00",
            "ok",
        ] {
            transport_handle.enqueue_response(line);
        }
        session.set_user_origin().unwrap();
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        let connected = session_guard.as_ref().unwrap();
        assert_eq!(trusted_gcode_work_offset(&ctx, connected), Some((10., 20.)));
        let mut project = Project::new("registered");
        project.start_from = StartFromMode::AbsoluteCoords;
        let translated = controller_output_plan(&ctx, &dummy_plan(), &project, connected);
        assert_eq!(translated.bounds.min, Point2D::new(-10., -20.));
        drop(session_guard);
        project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
        *ctx.project.lock().unwrap() = Some(project);
        for line in ["ok", "ok", "ok", "X:15.00 Y:20.00 Z:0.00", "ok"] {
            transport_handle.enqueue_response(line);
        }
        move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 25.,
                y: 40.,
                z: None,
                feed_rate: 600.,
            },
        )
        .unwrap();
        let sent = transport_handle.sent_lines();
        assert!(
            sent.iter()
                .any(|line| line.starts_with("G0 X15.000 Y20.000 ")),
            "{sent:?}"
        );
    }

    #[test]
    fn exact_snapmaker_resolution_registers_and_completes_an_acknowledged_job() {
        use beambench_common::controller_choice::{
            ControllerChoiceResolution, ControllerChoiceSource, ControllerOverrideUpdate,
        };

        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock-snapmaker");
        transport.enqueue_response(
            "FIRMWARE_NAME:Marlin SM2-4.7.2 SOURCE_CODE_URL:https://github.com/whimsycwd/SnapmakerMarlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:GD32F305VGT6",
        );
        transport.enqueue_response("Cap:EMERGENCY_PARSER:0");
        transport.enqueue_response("ok");
        let transport_handle = transport.handle();
        let mut session = MarlinSerialSession::new(
            Box::new(transport),
            MarlinSerialSessionConfig {
                poll_interval: Duration::ZERO,
                ..MarlinSerialSessionConfig::default()
            },
        );
        session.connect().unwrap();
        let probe = session.probe_identity().unwrap();
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Snapmaker,
            },
            driver: ControllerDriverId::Snapmaker,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: probe.identity.positive_identity(),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let pending = PendingControllerConnection {
            attempt_id: "snapmaker-attempt".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-snapmaker".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Marlin { probe, session },
            created_at: Instant::now(),
        };

        let result = finish_controller_connection_resolution(
            &ctx,
            pending,
            ControllerChoiceResolution {
                outcome: ControllerChoiceOutcome::Resolved {
                    choice: choice.clone(),
                },
                override_update: ControllerOverrideUpdate::Keep,
                replacement_override: None,
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                choice: connected_choice,
                ..
            } if connected_choice == choice
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_model, Some(ControllerModel::Snapmaker));
        assert_eq!(state.controller_driver, Some(ControllerDriverId::Snapmaker));
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        let capabilities = state.capabilities.unwrap();
        assert!(capabilities.can_run_job);
        assert!(capabilities.can_frame);
        assert!(capabilities.can_jog);
        assert!(!capabilities.can_jog_continuous);
        assert!(capabilities.can_home);
        assert!(capabilities.reports_absolute_position);
        assert!(capabilities.can_set_origin);
        assert!(capabilities.can_pause_resume);
        assert!(capabilities.can_manual_fire);
        assert!(capabilities.supports_rotary);

        let mut session_guard = ctx.session.lock().unwrap();
        let MachineSessionHandle::Marlin(session) = session_guard.as_mut().unwrap() else {
            panic!("expected Snapmaker runtime session");
        };
        assert_eq!(session.driver(), ControllerDriverId::Snapmaker);
        let mut job =
            MarlinRuntimeJob::start(vec!["M5".to_string(), "M400".to_string()], session).unwrap();
        transport_handle.enqueue_response("ok");
        assert_eq!(job.tick(session).state, JobState::Running);
        transport_handle.enqueue_response("ok");
        assert_eq!(job.tick(session).state, JobState::Completed);
        assert_eq!(session.session_state(), SessionState::Ready);
    }

    #[test]
    fn exact_smoothieware_resolution_registers_and_completes_an_acknowledged_job() {
        use beambench_common::controller_choice::{
            ControllerChoiceResolution, ControllerChoiceSource, ControllerOverrideUpdate,
        };

        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock-smoothieware");
        for line in [
            "FIRMWARE_NAME:Smoothieware, FIRMWARE_VERSION:edge-6ce309b, PROTOCOL_VERSION:1.0, X-GRBL_MODE:0, X-ARCS:1",
            "ok",
            "cached: laser_module_enable is set to true",
            "ok",
            "cached: laser_module_maximum_s_value is set to 1.0",
            "ok",
            "cached: laser_module_proportional_power is set to true",
            "ok",
        ] {
            transport.enqueue_response(line);
        }
        let transport_handle = transport.handle();
        let mut session = SmoothiewareSerialSession::new(
            Box::new(transport),
            SmoothiewareSerialSessionConfig {
                poll_interval: Duration::ZERO,
                ..SmoothiewareSerialSessionConfig::default()
            },
        );
        session.connect().unwrap();
        let probe = session.probe_identity().unwrap();
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Smoothieware,
            },
            driver: ControllerDriverId::Smoothieware,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: probe.identity.positive_identity(),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let pending = PendingControllerConnection {
            attempt_id: "smoothieware-attempt".to_string(),
            endpoint: ControllerConnectionEndpoint::Serial {
                port_name: "mock-smoothieware".to_string(),
                baud_rate: 115_200,
            },
            device_identity: DeviceIdentity::default(),
            selection: ControllerSelection::AutoDetect,
            session: PendingControllerSession::Smoothieware { probe, session },
            created_at: Instant::now(),
        };

        let result = finish_controller_connection_resolution(
            &ctx,
            pending,
            ControllerChoiceResolution {
                outcome: ControllerChoiceOutcome::Resolved {
                    choice: choice.clone(),
                },
                override_update: ControllerOverrideUpdate::Keep,
                replacement_override: None,
            },
        )
        .unwrap();

        assert!(matches!(
            result,
            ControllerConnectionResult::Connected {
                session_state: SessionState::Ready,
                choice: connected_choice,
                ..
            } if connected_choice == choice
        ));
        let state = runtime_state(&ctx).unwrap();
        assert_eq!(state.controller_model, Some(ControllerModel::Smoothieware));
        assert_eq!(
            state.controller_driver,
            Some(ControllerDriverId::Smoothieware)
        );
        assert!(!state.experimental_mode);
        assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
        assert_eq!(
            state
                .controller_info
                .as_ref()
                .and_then(|info| info.get("laser_maximum_s_value"))
                .map(String::as_str),
            Some("1")
        );
        let capabilities = state.capabilities.unwrap();
        assert!(capabilities.can_run_job);
        assert!(capabilities.can_frame);
        assert!(capabilities.can_jog);
        assert!(!capabilities.can_jog_continuous);
        assert!(capabilities.can_home);
        assert!(capabilities.reports_absolute_position);
        assert!(capabilities.can_set_origin);
        assert!(capabilities.can_pause_resume);
        assert!(capabilities.can_manual_fire);
        assert!(capabilities.supports_rotary);

        let mut session_guard = ctx.session.lock().unwrap();
        let MachineSessionHandle::Smoothieware(session) = session_guard.as_mut().unwrap() else {
            panic!("expected Smoothieware runtime session");
        };
        let mut job = SmoothiewareRuntimeJob::start(
            vec!["G1 X1 S0.5".to_string(), "M400".to_string()],
            session,
        )
        .unwrap();
        transport_handle.enqueue_response("ok");
        assert_eq!(job.tick(session).state, JobState::Running);
        transport_handle.enqueue_response("ok");
        assert_eq!(job.tick(session).state, JobState::Completed);
        assert_eq!(session.session_state(), SessionState::Ready);
        for line in [
            "X:10.00 Y:20.00 Z:0.00",
            "ok",
            "ok",
            "X:0.00 Y:0.00 Z:0.00",
            "ok",
        ] {
            transport_handle.enqueue_response(line);
        }
        session.set_user_origin().unwrap();
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        let connected = session_guard.as_ref().unwrap();
        assert_eq!(trusted_gcode_work_offset(&ctx, connected), Some((10., 20.)));
        let mut project = Project::new("registered");
        project.start_from = StartFromMode::AbsoluteCoords;
        let translated = controller_output_plan(&ctx, &dummy_plan(), &project, connected);
        assert_eq!(translated.bounds.min, Point2D::new(-10., -20.));
        drop(session_guard);
        project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
        *ctx.project.lock().unwrap() = Some(project);
        for line in ["ok", "ok", "ok", "X:15.00 Y:20.00 Z:0.00", "ok"] {
            transport_handle.enqueue_response(line);
        }
        move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 25.,
                y: 40.,
                z: None,
                feed_rate: 600.,
            },
        )
        .unwrap();
        let sent = transport_handle.sent_lines();
        assert!(
            sent.iter()
                .any(|line| line.starts_with("G0 X15.000 Y20.000 ")),
            "{sent:?}"
        );
    }

    #[derive(Default)]
    struct DelayedAckState {
        open: bool,
        read_calls_after_initial_responses: usize,
        delayed_ok_sent: bool,
        initial_responses: VecDeque<String>,
        tx_log: Vec<String>,
    }

    struct DelayedAckTransport {
        state: Arc<Mutex<DelayedAckState>>,
        delayed_ok_after_empty_reads: usize,
    }

    impl DelayedAckTransport {
        fn new(state: Arc<Mutex<DelayedAckState>>, delayed_ok_after_empty_reads: usize) -> Self {
            Self {
                state,
                delayed_ok_after_empty_reads,
            }
        }
    }

    impl SerialTransport for DelayedAckTransport {
        fn open(&mut self) -> Result<(), SerialError> {
            self.state.lock().unwrap().open = true;
            Ok(())
        }

        fn close(&mut self) -> Result<(), SerialError> {
            self.state.lock().unwrap().open = false;
            Ok(())
        }

        fn is_open(&self) -> bool {
            self.state.lock().unwrap().open
        }

        fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
            Ok(data.len())
        }

        fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
            self.state.lock().unwrap().tx_log.push(line.to_string());
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            Ok(Vec::new())
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            let mut state = self.state.lock().unwrap();
            if let Some(line) = state.initial_responses.pop_front() {
                return Ok(Some(line));
            }
            state.read_calls_after_initial_responses += 1;
            if state.read_calls_after_initial_responses >= self.delayed_ok_after_empty_reads
                && !state.delayed_ok_sent
            {
                state.delayed_ok_sent = true;
                return Ok(Some("ok".to_string()));
            }
            Ok(None)
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            Ok(())
        }

        fn port_name(&self) -> &str {
            "delayed-ack"
        }
    }

    #[test]
    fn grbl_settings_query_waits_for_delayed_dump_completion() {
        let mut transport = MockSerialTransport::new("delayed-settings");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();

        // A stale acknowledgement followed by only part of the dump must not
        // complete the transaction. The setting needed by preflight arrives
        // later, just like the field report that required a manual `$$`.
        handle.enqueue_response("ok");
        handle.enqueue_response("$22=1");
        let delayed = handle.clone();
        let producer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            delayed.enqueue_response("$32=1");
            delayed.enqueue_response("ok");
        });

        request_grbl_settings_and_wait(&mut session).unwrap();
        producer.join().unwrap();

        assert_eq!(session.settings().get(22), Some(1.0));
        assert_eq!(session.settings().get(32), Some(1.0));
        assert_eq!(
            session.get_console_log(10)[0].content,
            "ok",
            "the terminal acknowledgement must be consumed before returning"
        );
    }

    #[derive(Default)]
    pub(crate) struct RecordingTransportState {
        open: bool,
        initial_write_delay: Duration,
        writable_at: Option<Instant>,
        open_count: usize,
        fail_open_attempts: usize,
        fail_open_reason: Option<&'static str>,
        close_count: usize,
        pub(crate) rx: VecDeque<String>,
        pub(crate) status_on_query: VecDeque<String>,
        pub(crate) lines: Vec<String>,
        pub(crate) bytes: Vec<Vec<u8>>,
        motion_write_gate: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
        source_replies: VecDeque<String>,
        fail_m5_writes: usize,
        pub(crate) fail_line_writes: usize,
        fail_line_after: Option<usize>,
        fail_byte_writes: usize,
        fail_reads: usize,
        fail_reads_after_rx: bool,
        banner_on_reopen: bool,
        /// Panic once inside the next read, as a bug in machine code would.
        panic_on_next_read: bool,
    }

    pub(crate) struct RecordingTransport {
        state: Arc<Mutex<RecordingTransportState>>,
    }

    impl RecordingTransport {
        pub(crate) fn new(state: Arc<Mutex<RecordingTransportState>>) -> Self {
            Self { state }
        }
    }

    impl SerialTransport for RecordingTransport {
        fn open(&mut self) -> Result<(), SerialError> {
            let mut state = self.state.lock().unwrap();
            state.open_count += 1;
            if state.fail_open_attempts > 0 {
                state.fail_open_attempts -= 1;
                state.open = false;
                return Err(SerialError::ConnectionFailed(
                    state
                        .fail_open_reason
                        .unwrap_or("injected Invalid argument")
                        .to_string(),
                ));
            }
            state.open = true;
            state.writable_at = Some(Instant::now() + state.initial_write_delay);
            Ok(())
        }

        fn close(&mut self) -> Result<(), SerialError> {
            let mut state = self.state.lock().unwrap();
            state.open = false;
            state.close_count += 1;
            Ok(())
        }

        fn is_open(&self) -> bool {
            self.state.lock().unwrap().open
        }

        fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
            let mut state = self.state.lock().unwrap();
            state.bytes.push(data.to_vec());
            if state
                .writable_at
                .is_some_and(|ready| Instant::now() < ready)
            {
                return Err(SerialError::WriteFailed(
                    "failed to write whole buffer".into(),
                ));
            }
            if state.fail_byte_writes > 0 {
                state.fail_byte_writes -= 1;
                return Err(SerialError::WriteFailed(
                    "injected byte write failure".to_string(),
                ));
            }
            if data == grbl_commands::soft_reset() && state.open_count > 1 && state.banner_on_reopen
            {
                state.rx.push_back("Grbl 1.1h".to_string());
            }
            if data == grbl_commands::status_query()
                && let Some(status) = state.status_on_query.pop_front()
            {
                state.rx.push_back(status);
            }
            Ok(data.len())
        }

        fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
            if line.starts_with("G1 ") || line == "M5" {
                let gate = self.state.lock().unwrap().motion_write_gate.take();
                if let Some((entered, release)) = gate {
                    entered.send(()).unwrap();
                    release.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            }
            let mut state = self.state.lock().unwrap();
            state.lines.push(line.to_string());
            if let Some(remaining) = state.fail_line_after.as_mut() {
                if *remaining == 0 {
                    state.fail_line_after = None;
                    return Err(SerialError::WriteFailed("injected OS write failure".into()));
                }
                *remaining -= 1;
            }
            if state.fail_line_writes > 0 {
                state.fail_line_writes -= 1;
                return Err(SerialError::WriteFailed("injected OS write failure".into()));
            }
            if matches!(line, "M5" | "M3010")
                && let Some(reply) = state.source_replies.pop_front()
            {
                state.rx.push_back(reply);
            }
            if line == "M5" && state.fail_m5_writes > 0 {
                state.fail_m5_writes -= 1;
                return Err(SerialError::WriteFailed("injected M5 failure".to_string()));
            }
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            Ok(Vec::new())
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            let mut state = self.state.lock().unwrap();
            if std::mem::take(&mut state.panic_on_next_read) {
                // Release the fixture's own lock first so only the service
                // locks are poisoned.
                drop(state);
                panic!("injected panic inside the job tick");
            }
            if state.fail_reads > 0 && (!state.fail_reads_after_rx || state.rx.is_empty()) {
                state.fail_reads -= 1;
                return Err(SerialError::IoError(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected read failure",
                )));
            }
            Ok(state.rx.pop_front())
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            Ok(())
        }

        fn port_name(&self) -> &str {
            "recording"
        }
    }

    fn dummy_plan() -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "dummy".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(1.0, 1.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: vec![],
            layer_order: vec![],
            failed_entries: vec![],
            warnings: vec![],
        }
    }

    fn raster_segment(speed_mm_min: f64, overscan_mm: f64) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min,
            layer_id: "raster".to_string(),
            cut_entry_id: "entry".to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
        }
    }

    #[test]
    fn raster_overscan_advisory_recommends_values_safe_for_every_active_raster() {
        let mut profile = MachineProfile::default();
        profile.acceleration_mm_s2 = 100.0;
        profile.max_speed_mm_min = 10_000.0;
        let mut plan = dummy_plan();
        plan.segments = vec![raster_segment(2_000.0, 2.5), raster_segment(1_500.0, 1.0)];

        let advisory = raster_overscan_advisory(&plan, &profile).unwrap();

        assert_eq!(advisory.code, "raster_overscan");
        assert_eq!(advisory.recommended_overscan_mm, Some(5.6));
        assert_eq!(advisory.recommended_speed_mm_min, Some(848.0));
    }

    #[test]
    fn ruida_compilation_maps_all_start_from_modes_to_reference_points() {
        let profile = MachineProfile {
            firmware_type: "ruida".to_string(),
            bed_width_mm: 500.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let mut plan = dummy_plan();
        plan.segments.push(beambench_planner::PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(10.0, 10.0),
                Point2D::new(20.0, 10.0),
                Point2D::new(20.0, 20.0),
                Point2D::new(10.0, 20.0),
            ],
            closed: true,
            power_percent: 40.0,
            speed_mm_min: 1_200.0,
            layer_id: "layer-1".to_string(),
            cut_entry_id: "cut-1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        });
        for (mode, expected_opcode) in [
            (StartFromMode::AbsoluteCoords, [0xD8, 0x10]),
            (StartFromMode::UserOrigin, [0xD8, 0x11]),
            (StartFromMode::CurrentPosition, [0xD8, 0x12]),
        ] {
            let mut project = Project::new("Ruida reference point placement");
            let layer = beambench_core::layer::Layer::new(
                "cut",
                beambench_core::layer::OperationType::Line,
            );
            if let beambench_planner::PlanSegment::Vector { cut_entry_id, .. } =
                &mut plan.segments[0]
            {
                *cut_entry_id = layer.entries[0].id.to_string();
            }
            project.layers.push(layer);
            project.start_from = mode;
            let compiled = compile_ruida_execution_plan(&plan, &project, &profile).unwrap();
            assert_eq!(&compiled.clear_bytes[..2], &expected_opcode);
            for minimum in [0.0, 15.0] {
                project.layers.last_mut().unwrap().entries[0].power_min_percent = minimum;
                let compiled = compile_ruida_execution_plan(&plan, &project, &profile).unwrap();
                let [hi, lo] = beambench_ruida::encode_power_percent(if minimum == 0.0 {
                    40.0
                } else {
                    minimum
                })
                .unwrap();
                assert!(
                    compiled
                        .clear_bytes
                        .windows(4)
                        .any(|w| w == [0xc6, 0x01, hi, lo])
                );
            }
        }
    }

    #[test]
    fn export_ruida_rd_writes_swizzled_rd_for_all_start_from_modes() {
        let dir = tempfile::tempdir().unwrap();
        let profile = MachineProfile {
            name: "Ruida CO2".to_string(),
            firmware_type: "ruida".to_string(),
            bed_width_mm: 500.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        for (mode, expected_opcode) in [
            (StartFromMode::AbsoluteCoords, [0xD8, 0x10]),
            (StartFromMode::UserOrigin, [0xD8, 0x11]),
            (StartFromMode::CurrentPosition, [0xD8, 0x12]),
        ] {
            let ctx = ServiceContext::new();
            {
                let mut settings = ctx.settings.lock().unwrap();
                settings.active_profile_id = Some(profile.id);
                settings.machine_profiles = vec![profile.clone()];
            }
            let mut project = frame_project();
            project.workspace.bed_width_mm = 500.0;
            project.workspace.bed_height_mm = 300.0;
            project.start_from = mode;
            project.job_origin = beambench_common::AnchorPoint::Center;
            *ctx.project.lock().unwrap() = Some(project);

            let out_path = dir.path().join(format!("job_{mode:?}.rd"));
            let result =
                export_ruida_rd(&ctx, &out_path, &planning::SessionJobOptions::default()).unwrap();
            assert_eq!(result.layers, 1);
            let written = std::fs::read(&out_path).unwrap();
            assert_eq!(written.len(), result.bytes);
            let clear = beambench_ruida::RuidaCodec::default().unswizzle(&written);
            assert_eq!(&clear[..2], &expected_opcode);
            assert_eq!(clear.last(), Some(&0xD7));
        }
    }

    fn discovery_candidate(
        id: &str,
        family: ControllerFamily,
        model: ControllerModel,
        unsupported_reason: Option<&str>,
    ) -> DiscoveryCandidate {
        let transport_kind = match family {
            ControllerFamily::Unknown => TransportKind::Serial,
            ControllerFamily::Gcode => TransportKind::Serial,
            ControllerFamily::Dsp => TransportKind::Tcp,
            ControllerFamily::Galvo => TransportKind::UsbPacket,
        };
        DiscoveryCandidate {
            id: id.to_string(),
            controller_family: family,
            controller_model: model,
            transport_kind,
            identity: DeviceIdentity {
                display_name: format!("{model:?} test candidate"),
                ..DeviceIdentity::default()
            },
            confidence: 1.0,
            capabilities: if model == ControllerModel::Grbl {
                DeviceCapabilities::legacy_grbl()
            } else {
                DeviceCapabilities::default()
            },
            product_tier: None,
            evidence_state: None,
            status_text: "Test candidate".to_string(),
            unsupported_reason: unsupported_reason.map(str::to_string),
        }
    }

    fn assert_candidate_connection_rejected(candidate: DiscoveryCandidate, expected_message: &str) {
        let candidate_id = candidate.id.clone();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        ctx.discovery_state.lock().unwrap().candidates = vec![candidate];
        let mut events = ctx.events.subscribe();

        let err = connect_machine(
            &ctx,
            ConnectMachineInput {
                target: MachineConnectionTarget::DiscoveryCandidate { candidate_id },
            },
        )
        .unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(
            err.message.contains(expected_message),
            "unexpected rejection message: {}",
            err.message
        );
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
        while let Ok(raw) = events.try_recv() {
            let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_ne!(
                event["type"].as_str(),
                Some("machine.connected"),
                "rejected candidate must not emit machine.connected"
            );
        }
    }

    #[test]
    fn discovery_candidate_connect_rejects_unavailable_controller_families() {
        for (id, family, model) in [
            ("dsp", ControllerFamily::Dsp, ControllerModel::Ruida),
            ("galvo", ControllerFamily::Galvo, ControllerModel::Ezcad2),
        ] {
            assert_candidate_connection_rejected(
                discovery_candidate(id, family, model, None),
                "Controller support is not available",
            );
        }
    }

    #[test]
    fn discovery_candidate_connect_rejects_unknown_identity() {
        assert_candidate_connection_rejected(
            discovery_candidate(
                "unknown",
                ControllerFamily::Unknown,
                ControllerModel::Unknown,
                None,
            ),
            "Controller support is not available",
        );
    }

    #[test]
    fn discovery_candidate_connect_rejects_explicit_unsupported_reason() {
        assert_candidate_connection_rejected(
            discovery_candidate(
                "unsupported-grbl",
                ControllerFamily::Gcode,
                ControllerModel::Grbl,
                Some("This firmware has not been qualified"),
            ),
            "This firmware has not been qualified",
        );
    }

    #[test]
    fn discovery_candidate_connect_rejects_non_grbl_gcode_tuples() {
        let wrong_model = discovery_candidate(
            "gcode-wrong-model",
            ControllerFamily::Gcode,
            ControllerModel::Ruida,
            None,
        );
        let mut wrong_transport = discovery_candidate(
            "gcode-wrong-transport",
            ControllerFamily::Gcode,
            ControllerModel::Grbl,
            None,
        );
        wrong_transport.transport_kind = TransportKind::Tcp;

        for candidate in [wrong_model, wrong_transport] {
            assert_candidate_connection_rejected(candidate, "Controller support is not available");
        }
    }

    fn ready_grbl_context_with_status(
        profile: MachineProfile,
        status: &str,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = Arc::new(ServiceContext::with_settings(settings));
        let state = Arc::new(Mutex::new(RecordingTransportState {
            rx: VecDeque::from(["Grbl 1.1h".to_string(), status.to_string()]),
            ..RecordingTransportState::default()
        }));
        let transport = RecordingTransport::new(Arc::clone(&state));
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
        (ctx, state)
    }

    fn ready_grbl_context(
        profile: MachineProfile,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        ready_grbl_context_with_status(
            profile,
            "<Idle|MPos:10.000,20.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>",
        )
    }

    #[test]
    fn shutdown_stops_controller_before_disconnecting() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(
            beambench_streamer::JobController::prepare(
                &dummy_plan(),
                &beambench_grbl::GcodeConfig::default(),
            )
            .unwrap(),
        ));
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        prepare_shutdown(&ctx).unwrap();
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.shutting_down.load(Ordering::Acquire));
        assert!(ctx.job.lock().unwrap().is_none());
        let rejected = register_machine_session(
            &ctx,
            MachineSessionHandle::Grbl(
                GrblSession::new(Box::new(beambench_serial::MockSerialTransport::new("late")))
                    .into(),
            ),
            json!({}),
            None,
            None,
        );
        assert!(rejected.is_err());
        assert!(
            sent_bytes(&transport)
                .iter()
                .any(|bytes| bytes == grbl_commands::soft_reset())
        );
        assert_eq!(transport.lock().unwrap().close_count, 1);
    }

    #[test]
    fn shutdown_rejects_a_controller_that_still_reports_running() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Run|MPos:0,0,0|FS:100,10>".into());
        assert!(prepare_shutdown(&ctx).is_err());
        assert!(ctx.session.lock().unwrap().is_some());
        assert_eq!(transport.lock().unwrap().close_count, 0);
    }

    #[test]
    fn shutdown_rejects_new_fire() {
        let (ctx, wire) = ready_grbl_context(fire_profile());
        ctx.shutting_down.store(true, Ordering::Release);
        assert!(laser_fire_start(Arc::clone(&ctx), None).is_err());
        assert!(sent_lines(&wire).is_empty());
    }

    #[test]
    fn shutdown_keeps_retrying_an_unconfirmed_stop() {
        let (ctx, wire) = ready_grbl_context(fire_profile());
        let queued = ctx.fire_stop_generation.load(Ordering::Acquire);
        let fire = laser_fire_start(Arc::clone(&ctx), None).unwrap();
        {
            let mut state = wire.lock().unwrap();
            state.fail_byte_writes = 1;
            state.fail_m5_writes = usize::MAX;
        }
        assert!(prepare_shutdown(&ctx).is_err());
        assert!(!ctx.shutting_down.load(Ordering::Acquire));
        assert!(
            ctx.active_laser_fire
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .stop_requested
        );
        assert!(refuse_motion_during_test_fire(&ctx).is_err());
        assert!(laser_fire_keepalive(&ctx, &fire.token).is_err());
        let next = {
            let mut state = wire.lock().unwrap();
            state.fail_m5_writes = 0;
            state.lines.iter().filter(|line| *line == "M5").count() + 1
        };
        assert!(wait_for_sent_line_count(
            &wire,
            "M5",
            next,
            Duration::from_secs(2)
        ));
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
        assert!(laser_fire_start_if_current(ctx, None, queued).is_err());
    }

    #[test]
    fn shutdown_failure_keeps_connection_available_for_retry() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport.lock().unwrap().fail_byte_writes = 1;
        assert!(prepare_shutdown(&ctx).is_err());
        assert!(ctx.session.lock().unwrap().is_some());
        assert!(!ctx.shutting_down.load(Ordering::Acquire));
        assert_eq!(transport.lock().unwrap().close_count, 0);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        prepare_shutdown(&ctx).unwrap();
        assert!(ctx.session.lock().unwrap().is_none());
    }

    /// Poison a lock the way a crash in machine code would: panic while
    /// holding it.
    fn poison<T: Send>(mutex: &Mutex<T>) {
        let crashed = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _guard = mutex.lock().unwrap();
                    panic!("injected panic while holding a machine lock");
                })
                .join()
        });
        assert!(crashed.is_err());
        assert!(mutex.is_poisoned());
    }

    fn grbl_context_with_running_job() -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>)
    {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut session = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(grbl)) = session.as_mut() else {
                panic!("expected GRBL session");
            };
            job.start(grbl).unwrap();
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        (ctx, transport)
    }

    #[test]
    fn emergency_stop_reaches_the_controller_after_a_crash_poisoned_the_machine_locks() {
        let (ctx, transport) = grbl_context_with_running_job();
        poison(&ctx.job);
        poison(&ctx.session);

        emergency_stop(&ctx).unwrap();

        assert_eq!(
            sent_soft_resets(&transport),
            1,
            "no stop reached the controller"
        );
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn cancel_reaches_the_controller_after_a_crash_poisoned_the_machine_locks() {
        let (ctx, transport) = grbl_context_with_running_job();
        poison(&ctx.job);
        poison(&ctx.session);
        poison(&ctx.job_resources);

        cancel_job(&ctx).unwrap();

        assert!(
            sent_soft_resets(&transport) >= 1,
            "no stop reached the controller"
        );
        assert!(ctx.job.lock().unwrap().is_none());
    }

    /// A running GRBL job whose controller last reported `status`.
    fn grbl_job_last_reporting(
        status: &str,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        let (ctx, transport) = grbl_context_with_running_job();
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        transport.lock().unwrap().rx.push_back(status.into());
        let mut session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(grbl)) = session.as_mut() else {
            panic!("expected GRBL session");
        };
        grbl.poll().unwrap();
        drop(session);
        (ctx, transport)
    }

    #[test]
    fn cancel_during_a_move_marks_the_machine_position_untrusted() {
        // Cancel soft-resets GRBL. A reset during motion loses the step
        // position. Do not wait for the controller to say so.
        let (ctx, _transport) = grbl_job_last_reporting("<Run|MPos:5,5,0|FS:1000,100>");

        cancel_job(&ctx).unwrap();

        assert!(!machine_coordinates_valid(&ctx));
    }

    #[test]
    fn cancel_that_the_controller_says_cut_a_move_short_marks_the_position_untrusted() {
        let (ctx, transport) = grbl_job_last_reporting("<Idle|MPos:5,5,0|FS:0,0>");
        // GRBL answers a reset during motion with ALARM 3.
        transport.lock().unwrap().rx.push_back("ALARM:3".into());

        cancel_job(&ctx).unwrap();

        assert!(!machine_coordinates_valid(&ctx));
    }

    #[test]
    fn cancelling_while_decelerating_distrusts_the_position() {
        let (ctx, _transport) = grbl_job_last_reporting("<Hold:1|MPos:5,5,0|FS:100,0>");
        cancel_job(&ctx).unwrap();
        assert!(!machine_coordinates_valid(&ctx));
    }

    #[test]
    fn cancel_after_pause_keeps_the_machine_position() {
        // The hold has finished, so the machine is not moving. GRBL keeps its
        // position through this reset and raises no alarm.
        let (ctx, _transport) = grbl_job_last_reporting("<Hold:0|MPos:5,5,0|FS:0,0>");

        cancel_job(&ctx).unwrap();

        assert!(machine_coordinates_valid(&ctx));
    }

    #[test]
    fn unlock_after_a_soft_limit_alarm_keeps_the_machine_position() {
        // ALARM 2: the job would leave the bed. GRBL refuses the move before
        // it starts, so the position is kept.
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        {
            let mut transport = transport.lock().unwrap();
            transport.rx.push_back("ALARM:2".into());
            transport
                .status_on_query
                .push_back("<Alarm|MPos:5,5,0|FS:0,0>".into());
        }
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Alarm);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:5,5,0|FS:0,0>".into());

        unlock(&ctx).unwrap();

        assert!(machine_coordinates_valid(&ctx));
    }

    #[test]
    fn unlock_after_an_alarm_does_not_trust_the_old_position() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        // A hard limit stops the machine mid-move. The session reads the
        // alarm, but no status poll of the service has run since.
        transport.lock().unwrap().rx.push_back("ALARM:1".into());
        {
            let mut session = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(grbl)) = session.as_mut() else {
                panic!("expected GRBL session");
            };
            grbl.poll().unwrap();
            assert_eq!(grbl.session_state(), SessionState::Alarm);
        }
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());

        unlock(&ctx).unwrap();

        assert!(!machine_coordinates_valid(&ctx));
    }

    /// A laser in alarm that answers each status query in turn with `replies`.
    fn locked_grbl_answering(
        replies: impl IntoIterator<Item = &'static str>,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        {
            let mut transport = transport.lock().unwrap();
            transport.rx.push_back("ALARM:3".into());
            transport.status_on_query.push_back(LOCKED.into());
        }
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Alarm);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .extend(replies.into_iter().map(String::from));
        (ctx, transport)
    }

    const LOCKED: &str = "<Alarm|MPos:5.000,5.000,0.000|FS:0,0>";

    fn unlocks_sent(transport: &Arc<Mutex<RecordingTransportState>>) -> usize {
        let transport = transport.lock().unwrap();
        transport.lines.iter().filter(|line| *line == "$X").count()
    }

    #[test]
    fn unlock_is_sent_once_when_it_works() {
        // The first report can still be from before the unlock.
        let (ctx, transport) = locked_grbl_answering([LOCKED, IDLE]);

        unlock(&ctx).unwrap();

        assert_eq!(unlocks_sent(&transport), 1);
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Ready);
    }

    #[test]
    fn unlock_is_sent_again_while_the_laser_stays_locked() {
        // An Ortur Aufero 2 S2 drops an unlock that comes right after a stop.
        let replies = [LOCKED; UNLOCK_STATUS_CHECKS].into_iter().chain([IDLE]);
        let (ctx, transport) = locked_grbl_answering(replies);

        unlock(&ctx).unwrap();

        assert_eq!(unlocks_sent(&transport), 2);
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Ready);
    }

    #[test]
    fn a_laser_that_will_not_unlock_stays_in_alarm() {
        let (ctx, transport) = locked_grbl_answering([LOCKED; 100]);

        unlock(&ctx).unwrap();

        assert_eq!(unlocks_sent(&transport), UNLOCK_ATTEMPTS);
        let session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(grbl)) = session.as_ref() else {
            panic!("expected GRBL session");
        };
        assert_eq!(grbl.session_state(), SessionState::Alarm);
    }

    #[test]
    fn unlock_is_not_repeated_over_a_new_alarm() {
        let (ctx, transport) = locked_grbl_answering(["ALARM:1", LOCKED, LOCKED, LOCKED, LOCKED]);

        unlock(&ctx).unwrap();

        assert_eq!(unlocks_sent(&transport), 1);
        assert!(!machine_coordinates_valid(&ctx));
    }

    #[test]
    fn numbered_alarm_status_updates_position_trust_even_without_an_alarm_line() {
        for code in [1, 2, 3, 4, 5] {
            for running in [false, true] {
                let (ctx, transport) = if running {
                    grbl_context_with_running_job()
                } else {
                    ready_grbl_context(MachineProfile::default())
                };
                ctx.machine_coordinates_valid.store(true, Ordering::Release);
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .push_back(format!("<Alarm:{code}|MPos:0,0,0|FS:0,0>"));
                if running {
                    let progress = tick_job(&ctx).unwrap().unwrap();
                    assert_eq!(progress.state, JobState::Failed);
                } else {
                    assert_eq!(session_state(&ctx).unwrap(), SessionState::Alarm);
                }
                assert_eq!(
                    machine_coordinates_valid(&ctx),
                    matches!(code, 2 | 4 | 5),
                    "Alarm:{code}, running={running}"
                );
            }
        }
    }

    #[test]
    fn an_alarm_seen_while_idle_marks_the_machine_position_untrusted() {
        // A raw `$X` typed in the console skips Unlock, so the alarm itself
        // must withdraw trust when the status poll sees it.
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        {
            let mut transport = transport.lock().unwrap();
            transport.rx.push_back("ALARM:3".into());
            transport
                .status_on_query
                .push_back("<Alarm|MPos:0,0,0|FS:0,0>".into());
        }

        assert_eq!(session_state(&ctx).unwrap(), SessionState::Alarm);

        assert!(!machine_coordinates_valid(&ctx));
    }

    #[test]
    fn disconnect_reaches_the_controller_after_a_crash_poisoned_the_machine_locks() {
        let (ctx, transport) = grbl_context_with_running_job();
        poison(&ctx.job);
        poison(&ctx.session);
        poison(&ctx.controller_connection_gate);

        disconnect_machine(&ctx).unwrap();

        assert_eq!(
            sent_soft_resets(&transport),
            1,
            "no stop sent before closing"
        );
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
        assert_eq!(transport.lock().unwrap().close_count, 1);
    }

    #[test]
    fn shutdown_reaches_the_controller_after_a_crash_poisoned_the_machine_locks() {
        let (ctx, transport) = grbl_context_with_running_job();
        poison(&ctx.job);
        poison(&ctx.session);
        poison(&ctx.active_laser_fire);

        prepare_shutdown(&ctx).unwrap();

        assert_eq!(
            sent_soft_resets(&transport),
            1,
            "no stop reached the controller"
        );
        assert!(ctx.session.lock().unwrap().is_none());
        assert_eq!(transport.lock().unwrap().close_count, 1);
    }

    #[test]
    fn test_fire_deadman_turns_the_laser_off_after_a_crash_poisoned_the_machine_locks() {
        let profile = MachineProfile {
            enable_laser_fire_button: true,
            default_fire_power_percent: 1.0,
            s_value_max: 1000,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        laser_fire_start(Arc::clone(&ctx), None).unwrap();
        poison(&ctx.active_laser_fire);
        poison(&ctx.session);

        assert!(
            wait_for_sent_line(&transport, "M5", Duration::from_secs(2)),
            "the deadman must still send M5 after a crash poisoned its locks"
        );
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
    }

    #[test]
    fn a_crash_inside_the_job_tick_fails_the_job_and_stops_the_machine() {
        let (ctx, transport) = grbl_context_with_running_job();
        transport.lock().unwrap().panic_on_next_read = true;

        let error = tick_job(&ctx).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("injected panic inside the job tick")
        );
        assert!(
            sent_soft_resets(&transport) >= 1,
            "the controller was not stopped after the crash"
        );
        assert!(
            sent_lines(&transport).iter().any(|line| line == "M5"),
            "laser-off was not sent after the crash"
        );
        assert!(!ctx.job.is_poisoned() && !ctx.session.is_poisoned());
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(ctx.session.lock().unwrap().is_none());
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
        assert_eq!(retained.reason, "job_tick_panic");
        assert_eq!(
            retained.progress.map(|progress| progress.state),
            Some(beambench_common::machine::JobState::Failed)
        );
        assert!(
            retained
                .error
                .as_deref()
                .is_some_and(|error| error.contains("injected panic inside the job tick"))
        );
    }

    #[test]
    fn the_tick_loop_ends_cleanly_after_a_crash_inside_a_tick() {
        let (ctx, transport) = grbl_context_with_running_job();
        transport.lock().unwrap().panic_on_next_read = true;

        spawn_job_tick_loop(Arc::clone(&ctx));

        let deadline = Instant::now() + Duration::from_secs(2);
        while ctx.job_tick_loop_running.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !ctx.job_tick_loop_running.load(Ordering::Acquire),
            "the tick loop never reported that it stopped"
        );
        assert!(sent_soft_resets(&transport) >= 1);
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(ctx.session.lock().unwrap().is_none());
    }

    /// Run a status read while the job lock is held the way Start and Frame
    /// hold it while they plan a large job. The read must come back without
    /// waiting for that lock.
    fn read_while_a_job_is_being_prepared<T: Send + 'static>(
        ctx: &Arc<ServiceContext>,
        read: impl FnOnce(&ServiceContext) -> T + Send + 'static,
    ) -> T {
        let preparing = ctx.job.lock().unwrap();
        let reader_ctx = Arc::clone(ctx);
        let (done, result) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let _ = done.send(read(&reader_ctx));
        });
        let result = result
            .recv_timeout(Duration::from_secs(2))
            .expect("the status read waited for job preparation to finish");
        drop(preparing);
        reader.join().unwrap();
        result
    }

    fn status_queries(transport: &Arc<Mutex<RecordingTransportState>>) -> usize {
        sent_bytes(transport)
            .iter()
            .filter(|bytes| bytes.as_slice() == grbl_commands::status_query())
            .count()
    }

    fn last_known_progress(ctx: &ServiceContext) -> JobProgress {
        let progress = JobController::prepare(&dummy_plan(), &GcodeConfig::default())
            .unwrap()
            .progress();
        remember_job_progress(ctx, Some(progress.clone())).unwrap();
        progress
    }

    #[test]
    fn session_state_does_not_wait_for_job_preparation() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let queries_before = status_queries(&transport);

        let state = read_while_a_job_is_being_prepared(&ctx, |ctx| session_state(ctx).unwrap());

        assert_eq!(state, SessionState::Ready);
        // A machine about to start a job is not polled as if it were idle.
        assert_eq!(status_queries(&transport), queries_before);
    }

    #[test]
    fn runtime_state_reports_the_last_known_progress_during_job_preparation() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let known = last_known_progress(&ctx);
        let queries_before = status_queries(&transport);

        let state = read_while_a_job_is_being_prepared(&ctx, |ctx| runtime_state(ctx).unwrap());

        assert_eq!(state.job_progress, Some(known));
        assert_eq!(status_queries(&transport), queries_before);
    }

    #[test]
    fn machine_status_does_not_wait_for_job_preparation() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let queries_before = status_queries(&transport);

        read_while_a_job_is_being_prepared(&ctx, |ctx| machine_status(ctx).unwrap());

        assert_eq!(status_queries(&transport), queries_before);
    }

    #[test]
    fn job_progress_reads_the_last_known_progress_during_job_preparation() {
        let (ctx, _transport) = ready_grbl_context(MachineProfile::default());
        let known = last_known_progress(&ctx);

        let progress = read_while_a_job_is_being_prepared(&ctx, |ctx| job_progress(ctx).unwrap());

        assert_eq!(progress, Some(known));
    }

    #[test]
    fn a_status_read_still_advances_the_job_when_nothing_is_preparing() {
        let (ctx, _transport) = grbl_context_with_running_job();

        let progress = job_progress(&ctx).unwrap().unwrap();

        assert_eq!(progress.state, JobState::Running);
        assert_eq!(*ctx.last_job_progress.lock().unwrap(), Some(progress));
    }

    fn macro_lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_string()).collect()
    }

    /// Run a macro on its own thread, as a command from the interface does.
    fn run_macro_in_background(
        ctx: &Arc<ServiceContext>,
        lines: &[&str],
    ) -> std::thread::JoinHandle<ServiceResult<usize>> {
        let ctx = Arc::clone(ctx);
        let lines = macro_lines(lines);
        std::thread::spawn(move || run_macro_commands(&ctx, &lines))
    }

    fn wait_until_lines_sent(
        transport: &Arc<Mutex<RecordingTransportState>>,
        count: usize,
    ) -> Vec<String> {
        let start = Instant::now();
        loop {
            let lines = sent_lines(transport);
            if lines.len() >= count {
                return lines;
            }
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "expected {count} sent lines, got {lines:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn controller_replies(transport: &Arc<Mutex<RecordingTransportState>>, reply: &str) {
        transport.lock().unwrap().rx.push_back(reply.to_string());
    }

    #[test]
    fn a_macro_sends_each_line_only_after_the_one_before_is_acknowledged() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let running = run_macro_in_background(&ctx, &["M8", "G4 P0.5", "M9"]);

        for expected in ["M8", "G4 P0.5", "M9"] {
            let lines = wait_until_lines_sent(&transport, lines_before + 1);
            assert_eq!(lines.last().map(String::as_str), Some(expected));
            // Nothing more goes out until the controller answers this line.
            std::thread::sleep(Duration::from_millis(40));
            assert_eq!(
                sent_lines(&transport).last().map(String::as_str),
                Some(expected)
            );
            assert_eq!(
                sent_lines(&transport)
                    .iter()
                    .filter(|line| ["M8", "G4 P0.5", "M9"].contains(&line.as_str()))
                    .count(),
                ["M8", "G4 P0.5", "M9"]
                    .iter()
                    .position(|line| *line == expected)
                    .unwrap()
                    + 1
            );
            controller_replies(&transport, "ok");
            if expected != "M9" {
                let next = lines.len() + 1;
                wait_until_lines_sent(&transport, next);
            }
        }

        assert_eq!(running.join().unwrap().unwrap(), 3);
    }

    #[test]
    fn a_macro_stops_at_the_line_the_controller_rejects() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let running = run_macro_in_background(&ctx, &["M8", "G999", "M9"]);

        wait_until_lines_sent(&transport, lines_before + 1);
        controller_replies(&transport, "ok");
        wait_until_lines_sent(&transport, lines_before + 2);
        controller_replies(&transport, "error:20");

        let error = running.join().unwrap().unwrap_err();
        assert!(error.message.starts_with("[macro_line_failed]"), "{error}");
        assert!(error.message.contains("line 2"), "{error}");
        assert!(error.message.contains("G999"), "{error}");
        assert!(error.message.contains("error:20"), "{error}");
        // The line after the rejected one was never sent.
        assert!(!sent_lines(&transport).iter().any(|line| line == "M9"));
    }

    #[test]
    fn a_macro_reports_a_controller_that_never_answers() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());

        let error =
            run_macro_commands_within(&ctx, &macro_lines(&["M8", "M9"]), Duration::from_millis(60))
                .unwrap_err();

        assert!(error.message.starts_with("[macro_no_reply]"), "{error}");
        assert!(error.message.contains("line 1"), "{error}");
        assert!(!sent_lines(&transport).iter().any(|line| line == "M9"));
        // The machine is free again afterwards.
        assert!(!ctx.macro_running.load(Ordering::Acquire));
        assert!(ctx.job.try_lock().is_ok());
    }

    #[test]
    fn emergency_stop_interrupts_a_macro_that_is_waiting() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let running = run_macro_in_background(&ctx, &["G4 P30", "M9"]);
        wait_until_lines_sent(&transport, lines_before + 1);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());

        emergency_stop(&ctx).unwrap();

        assert_eq!(sent_soft_resets(&transport), 1);
        let error = running.join().unwrap().unwrap_err();
        assert!(error.message.starts_with("[macro_interrupted]"), "{error}");
        assert!(!sent_lines(&transport).iter().any(|line| line == "M9"));
    }

    #[test]
    fn status_checks_leave_a_running_macro_s_replies_alone() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let queries_before = sent_bytes(&transport)
            .iter()
            .filter(|bytes| bytes.as_slice() == grbl_commands::status_query())
            .count();
        let running = run_macro_in_background(&ctx, &["M8", "M9"]);
        wait_until_lines_sent(&transport, lines_before + 1);

        // The interface keeps asking for status while the macro waits.
        for _ in 0..5 {
            runtime_state(&ctx).unwrap();
            session_state(&ctx).unwrap();
            ctx.get_console_log(10).unwrap();
        }
        assert_eq!(
            sent_bytes(&transport)
                .iter()
                .filter(|bytes| bytes.as_slice() == grbl_commands::status_query())
                .count(),
            queries_before,
            "the machine was polled as idle during a macro"
        );

        controller_replies(&transport, "ok");
        wait_until_lines_sent(&transport, lines_before + 2);
        controller_replies(&transport, "ok");
        assert_eq!(running.join().unwrap().unwrap(), 2);
    }

    #[test]
    fn a_macro_is_refused_while_a_job_is_active_and_console_lines_while_a_macro_runs() {
        let (ctx, transport) = grbl_context_with_running_job();
        let error = run_macro_commands(&ctx, &macro_lines(&["M8"])).unwrap_err();
        assert!(error.message.contains("job is active"), "{error}");
        assert!(!sent_lines(&transport).iter().any(|line| line == "M8"));

        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let running = run_macro_in_background(&ctx, &["M8"]);
        wait_until_lines_sent(&transport, lines_before + 1);
        let error = ctx.send_gcode_line("M5").unwrap_err();
        assert!(error.starts_with("[macro_running]"), "{error}");
        let second = run_macro_commands(&ctx, &macro_lines(&["M9"])).unwrap_err();
        assert!(second.message.starts_with("[macro_running]"), "{second}");
        controller_replies(&transport, "ok");
        assert_eq!(running.join().unwrap().unwrap(), 1);
        assert!(
            !sent_lines(&transport)
                .iter()
                .any(|line| line == "M5" || line == "M9")
        );
    }

    #[test]
    fn machine_actions_are_refused_at_once_while_a_macro_runs() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let running = run_macro_in_background(&ctx, &["G4 P30"]);
        wait_until_lines_sent(&transport, lines_before + 1);

        // Several of these run on the window's main thread. Waiting there for
        // the macro to end would freeze the window, Emergency Stop included.
        let (answered, answers) = std::sync::mpsc::channel();
        let asking = Arc::clone(&ctx);
        std::thread::spawn(move || {
            let ctx = asking;
            let refusals = vec![
                ("home", home(&ctx).map(|_| ())),
                (
                    "fire",
                    laser_fire_start(Arc::clone(&ctx), Some(1.0)).map(|_| ()),
                ),
                ("air assist", test_air_assist(&ctx, 100).map(|_| ())),
                (
                    "return to home",
                    return_to_homed_xy(&ctx, 1000.0).map(|_| ()),
                ),
                ("start", start_job(&ctx).map(|_| ())),
                (
                    "frame",
                    frame_job(&ctx, "rectangular", &[], false, None).map(|_| ()),
                ),
                ("pause", pause_job(&ctx)),
                ("resume", resume_job(&ctx)),
                ("cancel", cancel_job(&ctx)),
            ];
            let _ = answered.send(refusals);
        });
        let refusals = answers
            .recv_timeout(Duration::from_secs(2))
            .expect("a machine action waited for the macro to end");

        for (action, result) in refusals {
            let error = result.expect_err(action);
            assert!(
                error.message.starts_with("[macro_running]"),
                "{action}: {error}"
            );
        }
        assert_eq!(sent_lines(&transport).len(), lines_before + 1);
        controller_replies(&transport, "ok");
        assert_eq!(running.join().unwrap().unwrap(), 1);
    }

    #[test]
    fn disconnect_interrupts_a_macro_and_stops_the_controller() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let lines_before = sent_lines(&transport).len();
        let running = run_macro_in_background(&ctx, &["G4 P30", "M9"]);
        wait_until_lines_sent(&transport, lines_before + 1);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());

        let (finished, disconnected) = std::sync::mpsc::channel();
        let disconnecting = Arc::clone(&ctx);
        std::thread::spawn(move || {
            let _ = finished.send(disconnect_machine(&disconnecting));
        });
        disconnected
            .recv_timeout(Duration::from_secs(2))
            .expect("Disconnect waited for the macro to end")
            .unwrap();

        // The line in flight may still be moving the machine.
        assert_eq!(
            sent_soft_resets(&transport),
            1,
            "no stop sent before closing"
        );
        let error = running.join().unwrap().unwrap_err();
        assert!(error.message.starts_with("[macro_interrupted]"), "{error}");
        assert!(!sent_lines(&transport).iter().any(|line| line == "M9"));
        assert!(ctx.session.lock().unwrap().is_none());
    }

    fn sent_lines(state: &Arc<Mutex<RecordingTransportState>>) -> Vec<String> {
        state.lock().unwrap().lines.clone()
    }

    fn contains_xy(lines: &[String], expected_x: f64, expected_y: f64) -> bool {
        lines.iter().any(|line| {
            let mut x = None;
            let mut y = None;
            for token in line.split_whitespace() {
                if let Some(value) = token.strip_prefix('X') {
                    x = value.parse::<f64>().ok();
                } else if let Some(value) = token.strip_prefix('Y') {
                    y = value.parse::<f64>().ok();
                }
            }
            x.zip(y).is_some_and(|(x, y)| {
                (x - expected_x).abs() < 0.002 && (y - expected_y).abs() < 0.002
            })
        })
    }

    fn acknowledge_until_idle(
        ctx: &ServiceContext,
        transport: &Arc<Mutex<RecordingTransportState>>,
        status: &str,
        mut progress: JobProgress,
    ) {
        for _ in 0..50 {
            let mut wire = transport.lock().unwrap();
            wire.rx
                .extend((progress.acknowledged_lines..progress.sent_lines).map(|_| "ok".into()));
            wire.rx.push_back(status.into());
            drop(wire);
            progress = tick_job(ctx).unwrap().unwrap();
            if progress.state == JobState::Completed {
                break;
            }
        }
        assert_eq!(progress.state, JobState::Completed, "{progress:?}");
        assert!(tick_job(ctx).unwrap().is_none());
    }

    fn finish_recorded_job(ctx: &ServiceContext, transport: &Arc<Mutex<RecordingTransportState>>) {
        transport
            .lock()
            .unwrap()
            .rx
            .extend((0..100).map(|_| "ok".to_string()));
        for _ in 0..100 {
            let Some(progress) = tick_job(ctx).unwrap() else {
                break;
            };
            if progress.state == JobState::Completed {
                break;
            }
        }
    }

    fn sent_bytes(state: &Arc<Mutex<RecordingTransportState>>) -> Vec<Vec<u8>> {
        state.lock().unwrap().bytes.clone()
    }

    fn wait_for_sent_line(
        state: &Arc<Mutex<RecordingTransportState>>,
        expected: &str,
        timeout: Duration,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if sent_lines(state).iter().any(|line| line == expected) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    fn wait_for_sent_line_count(
        state: &Arc<Mutex<RecordingTransportState>>,
        expected: &str,
        count: usize,
        timeout: Duration,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if sent_lines(state)
                .iter()
                .filter(|line| line.as_str() == expected)
                .count()
                >= count
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    pub(crate) fn frame_project() -> Project {
        let mut project = Project::new("Frame");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        project
    }

    fn relative_frame_project(start_from: StartFromMode) -> Project {
        let mut project = frame_project();
        project.workspace = Workspace {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            origin: beambench_core::WorkspaceOrigin::BottomLeft,
        };
        project.objects[0].bounds = Bounds::new(
            Point2D::new(94.218, 116.188),
            Point2D::new(211.842, 233.812),
        );
        project.start_from = start_from;
        project.job_origin = beambench_common::AnchorPoint::Center;
        if start_from == StartFromMode::UserOrigin {
            project.user_origin = Some((80.0, 80.0));
        }
        project
    }

    fn frame_diagnostic_events(ctx: &ServiceContext) -> Vec<serde_json::Value> {
        ctx.frame_diagnostics
            .lock()
            .unwrap()
            .iter()
            .map(|entry| serde_json::from_str(&entry.message).unwrap())
            .collect()
    }

    #[test]
    fn frame_diagnostics_preserve_predispatch_rejection_without_sending_motion() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut project = frame_project();
        project.start_from = StartFromMode::UserOrigin;
        project.user_origin = None;
        *ctx.project.lock().unwrap() = Some(project);

        let error = frame_job(&ctx, "rectangular", &[], false, Some(1200.0)).unwrap_err();

        assert!(sent_lines(&transport).is_empty());
        let events = frame_diagnostic_events(&ctx);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["stage"], "requested");
        assert_eq!(events[1]["stage"], "rejected");
        let context = &events[1]["context"];
        assert_eq!(context["error"]["message"], error.message);
        assert_eq!(context["error"]["code"], "invalid_state");
        assert_eq!(context["start_from"], "user_origin");
        assert_eq!(context["frame_mode"], "rectangular");
        assert_eq!(context["feed_rate"], 1200.0);
        assert_eq!(context["machine_coordinates_valid"], false);
        assert_eq!(context["session_state"], "ready");
        assert!(context["job_console"].is_null());
    }

    #[test]
    fn frame_diagnostics_keep_completed_unhomed_trace_after_polling_and_disconnect() {
        let status = "<Idle|MPos:100,100,0|WCO:0,0,0|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile {
                homing_enabled: true,
                ..MachineProfile::default()
            },
            status,
        );
        transport.lock().unwrap().rx.push_back("$22=0".into());
        machine_status(&ctx).unwrap();
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back(status.into());
        let mut project = frame_project();
        project.start_from = StartFromMode::CurrentPosition;
        *ctx.project.lock().unwrap() = Some(project);

        frame_job(&ctx, "rubber_band", &[], false, Some(1500.0)).unwrap();
        for _ in 0..20 {
            let Some(progress) = ctx.job.lock().unwrap().as_ref().map(|job| job.progress()) else {
                break;
            };
            let mut wire = transport.lock().unwrap();
            wire.rx
                .extend((progress.acknowledged_lines..progress.sent_lines).map(|_| "ok".into()));
            wire.rx.push_back(status.into());
            drop(wire);
            tick_job(&ctx).unwrap();
        }
        assert!(ctx.job.lock().unwrap().is_none());
        let events = frame_diagnostic_events(&ctx);
        assert_eq!(
            events
                .iter()
                .map(|event| event["stage"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["requested", "started", "terminal"]
        );
        assert_eq!(events[0]["context"]["profile_homing_enabled"], true);
        assert_eq!(events[0]["context"]["controller_homing_enabled"], 0.0);
        assert_eq!(
            events[2]["context"]["diagnostic"]["progress"]["state"],
            "completed"
        );
        assert!(
            events[2]["context"]["diagnostic"]["job_console"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["content"].as_str().unwrap().starts_with("G1 X"))
        );

        // Idle polling must not evict the frozen frame trace.
        transport
            .lock()
            .unwrap()
            .rx
            .extend((0..1100).map(|_| status.to_owned()));
        machine_status(&ctx).unwrap();
        disconnect_machine(&ctx).unwrap();
        assert_eq!(frame_diagnostic_events(&ctx), events);
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(
            sent_lines(&transport)
                .iter()
                .all(|line| !line.contains("$H") && !line.contains("G53"))
        );
    }

    #[test]
    fn frame_diagnostics_preserve_partial_initial_send_before_teardown() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        });
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        *ctx.project.lock().unwrap() = Some(frame_project());
        transport.lock().unwrap().fail_line_after = Some(2);

        let error = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();
        assert!(error.message.contains("injected"), "{error}");

        assert!(ctx.session.lock().unwrap().is_none());
        let events = frame_diagnostic_events(&ctx);
        let rejected = &events.last().unwrap();
        assert_eq!(rejected["stage"], "rejected");
        assert_eq!(
            rejected["context"]["terminal_job"]["reason"],
            "initial_send_failed"
        );
        assert!(
            !rejected["context"]["terminal_job"]["job_console"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            !rejected["context"]["terminal_job"]["session_console"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn frame_diagnostics_log_invalid_feed_without_changing_the_rejection() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let error = frame_job(&ctx, "rectangular", &[], false, Some(f64::NAN)).unwrap_err();
        assert_eq!(error.code, crate::ServiceErrorCode::InvalidInput);
        assert!(sent_lines(&transport).is_empty());
        assert_eq!(
            frame_diagnostic_events(&ctx)[1]["context"]["error"]["message"],
            error.message
        );
    }

    #[test]
    fn frame_diagnostics_keep_commands_when_operator_stops_or_disconnects() {
        for stop in [true, false] {
            let (ctx, transport) = ready_grbl_context(MachineProfile {
                bed_width_mm: 400.0,
                bed_height_mm: 400.0,
                ..MachineProfile::default()
            });
            *ctx.project.lock().unwrap() = Some(frame_project());
            frame_job(&ctx, "rectangular", &[], false, None).unwrap();
            transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back("<Idle|MPos:10,20,0|FS:0,0>".into());
            if stop {
                emergency_stop(&ctx).unwrap();
            } else {
                disconnect_machine(&ctx).unwrap();
            }
            assert!(ctx.job.lock().unwrap().is_none());
            let events = frame_diagnostic_events(&ctx);
            let terminal = &events.last().unwrap()["context"]["diagnostic"];
            assert_eq!(
                terminal["reason"],
                if stop {
                    "frame_emergency_stop"
                } else {
                    "frame_disconnected"
                }
            );
            assert!(
                terminal["job_console"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|line| line["content"].as_str().unwrap().starts_with("G1 X"))
            );
            assert!(
                sent_bytes(&transport)
                    .iter()
                    .any(|bytes| bytes == grbl_commands::soft_reset())
            );
        }
    }

    #[test]
    fn frame_power_defaults_off_and_arms_from_override_or_profile() {
        let mut profile = MachineProfile::default();
        assert_eq!(frame_power_percent(false, &profile), 0.0);
        assert_eq!(frame_power_percent(true, &profile), 1.0);

        profile.laser_on_when_framing = true;
        assert_eq!(frame_power_percent(false, &profile), 1.0);
        assert_eq!(frame_power_percent(true, &profile), 1.0);
    }

    fn sent_soft_resets(transport: &Arc<Mutex<RecordingTransportState>>) -> usize {
        sent_bytes(transport)
            .iter()
            .filter(|bytes| bytes.as_slice() == grbl_commands::soft_reset())
            .count()
    }

    #[test]
    fn emergency_stop_sends_reset_even_when_the_first_read_fails() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        {
            let mut state = transport.lock().unwrap();
            state.fail_reads = 1;
            state
                .status_on_query
                .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        }
        let opens_before = transport.lock().unwrap().open_count;
        emergency_stop(&ctx).unwrap();
        assert_eq!(sent_soft_resets(&transport), 1);
        assert_eq!(
            transport.lock().unwrap().open_count,
            opens_before,
            "the stop must go out on the original handle, not after a reconnect"
        );
    }

    #[test]
    fn emergency_stop_tries_the_original_handle_before_giving_up() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        {
            let mut state = transport.lock().unwrap();
            state.fail_reads = 1_000;
            state.fail_open_attempts = 4;
        }
        let error = emergency_stop(&ctx).unwrap_err();
        assert!(
            error.message.contains("emergency_stop_unconfirmed"),
            "{error}"
        );
        assert!(
            sent_soft_resets(&transport) >= 1,
            "Ctrl-X was never attempted on the writable original handle"
        );
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn stop_confirmation_rejects_idle_with_active_laser_output() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,1000>".into());
        let error = prepare_shutdown(&ctx).unwrap_err();
        assert!(error.message.contains("could not be confirmed"), "{error}");
        assert!(!ctx.shutting_down.load(Ordering::Acquire));
        assert!(
            ctx.session.lock().unwrap().is_some(),
            "window must stay connected"
        );

        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,1000>".into());
        let error = emergency_stop(&ctx).unwrap_err();
        assert!(
            error.message.contains("emergency_stop_unconfirmed"),
            "{error}"
        );
    }

    #[test]
    fn disconnect_during_a_grbl_job_stops_the_machine_first() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut session = ctx.session.lock().unwrap();
            if let Some(MachineSessionHandle::Grbl(grbl)) = session.as_mut() {
                job.start(grbl).unwrap();
            }
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        disconnect_machine(&ctx).unwrap();
        assert_eq!(
            sent_soft_resets(&transport),
            1,
            "no stop sent before closing"
        );
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn disconnect_during_a_marlin_job_sends_the_shutdown_first() {
        use beambench_common::controller_choice::{
            ControllerChoiceSource, ExplicitControllerSelection, ResolvedControllerChoice,
        };
        let mut transport = beambench_serial::MockSerialTransport::new("marlin");
        for line in [
            "FIRMWARE_NAME:Marlin 2.1.3 SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Laser Cutter",
            "Cap:EMERGENCY_PARSER:1",
            "ok",
        ] {
            transport.enqueue_response(line);
        }
        let handle = transport.handle();
        let mut serial = MarlinSerialSession::new(
            Box::new(transport),
            MarlinSerialSessionConfig {
                identity_timeout: Duration::from_millis(200),
                poll_interval: Duration::ZERO,
                ..MarlinSerialSessionConfig::default()
            },
        );
        serial.connect().unwrap();
        serial.probe_identity().unwrap();
        serial.activate().unwrap();
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
            driver: ControllerDriverId::Marlin,
            source: ControllerChoiceSource::KnownDriverSelection,
            detected_identity: None,
            requires_experimental_mode: true,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let mut session = MarlinRuntimeSession::from_choice(serial, &choice);
        let job = MarlinRuntimeJob::start_with_duration(
            vec!["G1 X10 F1000".into(), "M5".into(), "M400".into()],
            &mut session,
            None,
        )
        .unwrap();
        let ctx = ServiceContext::new();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Marlin(session));
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Marlin(job));

        disconnect_machine(&ctx).unwrap();
        assert_eq!(
            handle.sent_lines().last().map(String::as_str),
            Some("M112"),
            "disconnect must halt a running Marlin job, not just close the port"
        );
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn idle_disconnect_does_not_reset_the_controller() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        disconnect_machine(&ctx).unwrap();
        assert_eq!(sent_soft_resets(&transport), 0);
        assert!(ctx.session.lock().unwrap().is_none());
    }

    fn held_up() -> JogMachineInput {
        JogMachineInput {
            x_mm: 0.0,
            y_mm: 100_000.0,
            z_mm: None,
            feed_rate: 1000.0,
            continuous: true,
        }
    }

    #[test]
    fn held_jog_rejects_an_interruption_even_if_idle_follows() {
        for interruption in ["Grbl 1.1h", "ALARM:1", "<Alarm:1|MPos:0,0,0>"] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            transport
                .lock()
                .unwrap()
                .rx
                .extend([interruption, "<Idle|MPos:0,0,0>"].map(String::from));
            assert!(
                held_jog_step(&ctx, held_up(), None).is_err(),
                "{interruption}"
            );
            assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
            assert!(sent_lines(&transport).is_empty());
        }
    }

    #[test]
    fn jog_cannot_reuse_idle_from_before_a_restart() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport.lock().unwrap().rx.push_back("Grbl 1.1h".into());
        let jog = || {
            jog(
                &ctx,
                JogMachineInput {
                    continuous: false,
                    y_mm: 1.,
                    ..held_up()
                },
            )
        };
        assert!(jog().is_err());
        assert!(jog().is_err());
        assert!(sent_lines(&transport).is_empty());
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:0,0,0>".into());
        jog().unwrap();
    }

    #[test]
    fn held_jog_waits_for_progress_in_the_commanded_direction() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let token = held_jog_step(&ctx, held_up(), None).unwrap();
        for reply in ["ok", "<Idle|MPos:11,20,0>", "<Idle|MPos:10,19,0>"] {
            transport.lock().unwrap().rx.push_back(reply.into());
            assert_eq!(held_jog_step(&ctx, held_up(), Some(token)).unwrap(), token);
        }
        assert_eq!(sent_lines(&transport).len(), 1);
    }

    #[test]
    fn held_dial_never_queues_another_move_before_ack_and_fresh_idle_progress() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let first = held_jog_step(&ctx, held_up(), None).unwrap();
        let step = "$J=G21G91X0.000Y2.000F1000";
        assert_eq!(sent_lines(&transport), vec![step]);
        // Neither buffered receipt nor a stale Idle is proof of completion.
        for reply in [
            "<Idle|MPos:10,21,0>",
            "ok",
            "<Idle|MPos:10,20,0>",
            "<Jog|MPos:10,21,0>",
            "<Idle|FS:0,0>",
        ] {
            transport.lock().unwrap().rx.push_back(reply.into());
            assert_eq!(held_jog_step(&ctx, held_up(), Some(first)).unwrap(), first);
            assert_eq!(sent_lines(&transport), vec![step]);
        }
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:10,22,0>".into());
        let second = held_jog_step(&ctx, held_up(), Some(first)).unwrap();
        assert_ne!(first, second);
        assert!(held_jog_step(&ctx, held_up(), Some(first)).is_err());
        assert!(ctx.active_jog.load(Ordering::Acquire));
        assert_eq!(
            held_jog_step(&ctx, held_up(), Some(second)).unwrap(),
            second
        );
        jog_cancel(&ctx).unwrap();
        // A controller may have ignored the cancel and finished the short move.
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:10,24,0>"].map(String::from));
        assert!(held_jog_step(&ctx, held_up(), Some(second)).is_err());
        assert_eq!(sent_lines(&transport), vec![step, step]);
        assert_eq!(sent_bytes(&transport).last().unwrap(), &[0x85]);
    }

    #[test]
    fn held_dial_stops_on_rejection_alarm_reset_or_intervening_motion() {
        for reply in [
            "error:1",
            "error: bad command",
            "ALARM:1",
            "Grbl 1.1h",
            "<Run|MPos:10,21,0>",
            "<Hold:0|MPos:10,21,0>",
        ] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            let token = held_jog_step(&ctx, held_up(), None).unwrap();
            transport
                .lock()
                .unwrap()
                .rx
                .extend([reply, "ok", "<Idle|MPos:10,22,0>"].map(String::from));
            // The normal background poll can consume the rejection first.
            machine_status(&ctx).unwrap();
            let error = held_jog_step(&ctx, held_up(), Some(token)).unwrap_err();
            assert!(!ctx.active_jog.load(Ordering::Acquire), "{reply}");
            if reply == "error:1" {
                assert!(error.message.contains("GRBL error 1"), "{error}");
            }
            assert_eq!(sent_lines(&transport).len(), 1, "{reply}");
        }
    }

    #[test]
    fn held_dial_io_failure_releases_only_the_failed_press_without_ui_cleanup() {
        for fail_read in [true, false] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            let token = held_jog_step(&ctx, held_up(), None).unwrap();
            if fail_read {
                transport.lock().unwrap().fail_reads = 1;
            } else {
                transport.lock().unwrap().fail_byte_writes = 1;
            }
            assert!(held_jog_step(&ctx, held_up(), Some(token)).is_err());
            assert!(!ctx.active_jog.load(Ordering::Acquire));
            // The controller still has to finish the outstanding move.
            assert!(held_jog_step(&ctx, held_up(), None).is_err());
            transport
                .lock()
                .unwrap()
                .rx
                .extend(["ok", "<Idle|MPos:10,22,0>"].map(String::from));
            assert!(held_jog_step(&ctx, held_up(), Some(token)).is_err());
            let next = held_jog_step(&ctx, held_up(), None).unwrap();
            assert_ne!(next, token);
            assert_eq!(sent_lines(&transport).len(), 2);
        }
    }

    #[test]
    fn failed_cancel_ends_the_held_press_but_does_not_claim_the_controller_is_idle() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let token = held_jog_step(&ctx, held_up(), None).unwrap();
        transport.lock().unwrap().fail_byte_writes = 1;
        assert!(jog_cancel(&ctx).is_err());
        assert!(!ctx.active_jog.load(Ordering::Acquire));
        assert!(held_jog_step(&ctx, held_up(), Some(token)).is_err());
        assert!(held_jog_step(&ctx, held_up(), None).is_err());
        assert_eq!(sent_lines(&transport).len(), 1);
        assert_eq!(sent_bytes(&transport), vec![vec![0x85]]);
    }

    #[test]
    fn failed_held_step_and_cancel_keep_disconnect_stop_protection() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let token = held_jog_step(&ctx, held_up(), None).unwrap();
        transport.lock().unwrap().fail_reads = 1;
        assert!(held_jog_step(&ctx, held_up(), Some(token)).is_err());
        transport.lock().unwrap().fail_byte_writes = 1;
        assert!(jog_cancel(&ctx).is_err());
        assert!(!ctx.active_jog.load(Ordering::Acquire));
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:10,22,0|FS:0,0>".into());
        disconnect_machine(&ctx).unwrap();
        assert_eq!(sent_soft_resets(&transport), 1);
    }

    #[test]
    fn held_dial_stops_at_zero_from_negative_machine_coordinates() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile::default(),
            "<Idle|MPos:-10,-1,0|WCO:0,0,0|FS:0,0>",
        );
        transport.lock().unwrap().rx.push_back("$131=300".into());
        let first = held_jog_step(&ctx, held_up(), None).unwrap();
        assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y1.000F1000"]);
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:-10,0,0|WCO:0,0,0|FS:0,0>"].map(String::from));
        assert!(held_jog_step(&ctx, held_up(), Some(first)).is_err());
        assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y1.000F1000"]);
        assert!(!ctx.active_jog.load(Ordering::Acquire));
    }

    #[test]
    fn held_dial_counts_travel_across_steps_even_with_a_work_offset_outside_the_bed() {
        let profile = MachineProfile {
            bed_height_mm: 3.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) =
            ready_grbl_context_with_status(profile, "<Idle|MPos:0,10,0|WCO:0,-90,0|FS:0,0>");
        let first = held_jog_step(&ctx, held_up(), None).unwrap();
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:0,12,0|WCO:0,-90,0|FS:0,0>"].map(String::from));
        let second = held_jog_step(&ctx, held_up(), Some(first)).unwrap();
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:0,13,0|WCO:0,-90,0|FS:0,0>"].map(String::from));
        assert!(held_jog_step(&ctx, held_up(), Some(second)).is_err());
        assert_eq!(
            sent_lines(&transport),
            vec!["$J=G21G91X0.000Y2.000F1000", "$J=G21G91X0.000Y1.000F1000"]
        );
    }

    #[test]
    fn held_dial_stops_at_the_controller_limit_even_if_work_coordinates_have_room() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile::default(),
            "<Idle|MPos:0,-1,0|WCO:0,-50,0|FS:0,0>",
        );
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$131=300", "<Idle|MPos:0,-0.001,0|WCO:0,-50,0|FS:0,0>"].map(String::from));
        let first = held_jog_step(&ctx, held_up(), None).unwrap();
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:0,0,0|WCO:0,-50,0|FS:0,0>"].map(String::from));
        assert!(held_jog_step(&ctx, held_up(), Some(first)).is_err());
        assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y0.001F1000"]);
    }

    #[test]
    fn held_dial_uses_the_observed_side_after_release_and_repress_at_zero() {
        for (start, end) in [
            (
                "<Idle|MPos:0,-2,0|WCO:0,0,0>",
                "<Idle|MPos:0,0,0|WCO:0,0,0>",
            ),
            (
                "<Idle|MPos:0,-2,0|WCO:0,-50,0>",
                "<Idle|MPos:0,0,0|WCO:0,-50,0>",
            ),
            (
                "<Idle|MPos:0,0,0|WCO:0,-300,0>",
                "<Idle|MPos:0,0,0|WCO:0,-300,0>",
            ),
        ] {
            let (ctx, transport) = ready_grbl_context_with_status(
                MachineProfile {
                    bed_height_mm: 300.0,
                    ..MachineProfile::default()
                },
                start,
            );
            transport
                .lock()
                .unwrap()
                .rx
                .extend(["$131=300", "$22=1", end, end].map(String::from));
            assert!(held_jog_step(&ctx, held_up(), None).is_err());
            assert!(sent_lines(&transport).is_empty());
            held_jog_step(
                &ctx,
                JogMachineInput {
                    y_mm: -2.0,
                    ..held_up()
                },
                None,
            )
            .unwrap();
            assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y-2.000F1000"]);
        }
    }

    #[test]
    fn held_dial_treats_small_negative_noise_on_a_positive_bed_as_zero() {
        for end in [
            "<Idle|MPos:0,-0.001,0|WCO:0,0,0>",
            "<Idle|MPos:0,-0.0004,0|WCO:0,0,0>",
        ] {
            let (ctx, transport) = ready_grbl_context_with_status(MachineProfile::default(), end);
            transport.lock().unwrap().rx.push_back("$131=300".into());
            assert!(
                held_jog_step(
                    &ctx,
                    JogMachineInput {
                        y_mm: -2.0,
                        ..held_up()
                    },
                    None
                )
                .is_err()
            );
            held_jog_step(&ctx, held_up(), None).unwrap();
            assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y2.000F1000"]);
        }
    }

    #[test]
    fn held_dial_crosses_an_interior_work_zero_without_extending_machine_travel() {
        for travel in [None, Some("$131=300")] {
            for (start, end) in [
                (
                    "<Idle|MPos:0,-52,0|WCO:0,-50,0>",
                    "<Idle|MPos:0,-50,0|WCO:0,-50,0>",
                ),
                (
                    "<Idle|MPos:0,98,0|WCO:0,100,0>",
                    "<Idle|MPos:0,100,0|WCO:0,100,0>",
                ),
            ] {
                let (ctx, transport) =
                    ready_grbl_context_with_status(MachineProfile::default(), start);
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .extend(std::iter::once("$22=1").chain(travel).map(String::from));
                let first = held_jog_step(&ctx, held_up(), None).unwrap();
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .extend(["ok", end].map(String::from));
                held_jog_step(&ctx, held_up(), Some(first)).unwrap();
                assert_eq!(
                    sent_lines(&transport),
                    vec!["$J=G21G91X0.000Y2.000F1000"; 2]
                );
            }
        }
    }

    #[test]
    fn work_zero_requires_a_new_press_when_only_relative_travel_is_known() {
        for (setting, start, end) in [
            (
                "$22=0",
                "<Idle|MPos:0,-2,0|WCO:0,0,0>",
                "<Idle|MPos:0,0,0|WCO:0,0,0>",
            ),
            ("$22=0", "<Idle|MPos:0,-2,0>", "<Idle|MPos:0,0,0>"),
            ("$22=1", "<Idle|WPos:0,-2,0>", "<Idle|WPos:0,0,0>"),
        ] {
            let (ctx, transport) = ready_grbl_context_with_status(MachineProfile::default(), start);
            transport
                .lock()
                .unwrap()
                .rx
                .extend([setting, "$131=300"].map(String::from));
            let first = held_jog_step(&ctx, held_up(), None).unwrap();
            transport
                .lock()
                .unwrap()
                .rx
                .extend(["ok", end].map(String::from));
            assert!(held_jog_step(&ctx, held_up(), Some(first)).is_err());
            assert_eq!(sent_lines(&transport).len(), 1);
            held_jog_step(&ctx, held_up(), None).unwrap();
            assert_eq!(sent_lines(&transport).len(), 2);
        }
    }

    #[test]
    fn resetting_a_work_offset_at_stationary_zero_does_not_latch_the_old_work_side() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile::default(),
            "<Idle|MPos:0,0,0|WCO:0,50,0>",
        );
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$22=1", "<Idle|MPos:0,0,0|WCO:0,0,0>"].map(String::from));
        held_jog_step(&ctx, held_up(), None).unwrap();
        assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y2.000F1000"]);
    }

    #[test]
    fn held_dial_honors_the_profile_end_even_when_controller_travel_differs() {
        for (position, expected) in [
            ("<Idle|MPos:0,0,0|WCO:0,-300,0>", None),
            ("<Idle|MPos:0,-0.0004,0|WCO:0,-300,0>", None),
            (
                "<Idle|MPos:0,100,0|WCO:0,-199,0>",
                Some("$J=G21G91X0.000Y1.000F1000"),
            ),
        ] {
            let (ctx, transport) = ready_grbl_context_with_status(
                MachineProfile {
                    bed_height_mm: 300.,
                    ..Default::default()
                },
                position,
            );
            transport
                .lock()
                .unwrap()
                .rx
                .extend(["$22=1", "$131=305"].map(String::from));
            let result = held_jog_step(&ctx, held_up(), None);
            assert_eq!(result.is_ok(), expected.is_some());
            assert_eq!(sent_lines(&transport).last().map(String::as_str), expected);
        }
    }

    #[test]
    fn fractional_noise_at_the_high_end_does_not_grant_another_bed_of_travel() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile {
                bed_height_mm: 400.,
                ..Default::default()
            },
            "<Idle|MPos:0,-0.0004,0|WCO:0,-300,0>",
        );
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$22=1", "$131=300"].map(String::from));
        assert!(held_jog_step(&ctx, held_up(), None).is_err());
        assert!(sent_lines(&transport).is_empty());
    }

    #[test]
    fn held_dial_uses_work_origin_when_homing_is_disabled() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile::default(),
            "<Idle|MPos:0,-1,0|WCO:0,-10,0>",
        );
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$22=0", "$131=12"].map(String::from));
        let first = held_jog_step(&ctx, held_up(), None).unwrap();
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:0,1,0|WCO:0,-10,0>"].map(String::from));
        held_jog_step(&ctx, held_up(), Some(first)).unwrap();
        assert_eq!(
            sent_lines(&transport),
            vec!["$J=G21G91X0.000Y2.000F1000", "$J=G21G91X0.000Y1.000F1000"]
        );
    }

    #[test]
    fn held_dial_limits_rotary_motor_travel_to_the_configured_axis_rate() {
        let mut settings = beambench_grbl::GrblSettings::default();
        settings.set(112, 300.0);
        let input = JogMachineInput {
            y_mm: 2.0,
            ..held_up()
        };
        let scale = held_step_scale(
            &input,
            &settings,
            Some((beambench_core::RotaryAxis::Z, -10.0)),
        );
        assert!((scale * 2.0 * 10.0 - 0.75).abs() < 1e-9);
    }

    #[test]
    fn held_dial_rejects_steps_below_motor_or_status_resolution_before_dispatch() {
        for (setting, feed) in [("$101=80", 2.0), ("$13=1", 10.0)] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            transport.lock().unwrap().rx.push_back(setting.into());
            let result = held_jog_step(
                &ctx,
                JogMachineInput {
                    feed_rate: feed,
                    ..held_up()
                },
                None,
            );
            assert!(result.is_err());
            assert!(sent_lines(&transport).is_empty());
            assert!(!ctx.active_jog.load(Ordering::Acquire));
        }
    }

    #[test]
    fn held_dial_limits_feed_time_diagonals_and_remaining_axis_travel() {
        for (x, y, feed, expected) in [
            (0.0, 2.0, 100.0, "$J=G21G91X0.000Y0.250F100"),
            (2.0, 2.0, 5000.0, "$J=G21G91X1.414Y1.414F5000"),
            (0.0, 2.0, 1000.0, "$J=G21G91X0.000Y1.500F1000"),
        ] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            transport.lock().unwrap().rx.push_back("$131=21.5".into());
            held_jog_step(
                &ctx,
                JogMachineInput {
                    x_mm: x,
                    y_mm: y,
                    feed_rate: feed,
                    ..held_up()
                },
                None,
            )
            .unwrap();
            assert_eq!(sent_lines(&transport), vec![expected]);
        }
    }

    #[test]
    fn jog_respects_both_profile_and_controller_travel_for_continuous_motion_only() {
        let profile = MachineProfile {
            bed_width_mm: 305.0,
            bed_height_mm: 365.0,
            ..MachineProfile::default()
        };
        for (continuous, distance, expected) in [
            (false, 1.0, "$J=G21G91X1.000Y1.000F1000"),
            (false, 10.0, "$J=G21G91X10.000Y10.000F1000"),
            (false, 100.0, "$J=G21G91X100.000Y100.000F1000"),
            (true, 100_000.0, "$J=G21G91X295.000Y285.000F1000"),
        ] {
            let (ctx, transport) = ready_grbl_context(profile.clone());
            transport
                .lock()
                .unwrap()
                .rx
                .extend(["$13=0", "$130=365", "$131=305"].map(String::from));
            machine_status(&ctx).unwrap();
            jog(
                &ctx,
                JogMachineInput {
                    x_mm: distance,
                    y_mm: distance,
                    z_mm: None,
                    feed_rate: 1000.0,
                    continuous,
                },
            )
            .unwrap();
            assert_eq!(sent_lines(&transport), vec![expected]);
        }
    }

    #[test]
    fn continuous_jog_checks_controller_travel_in_machine_space_with_inch_reports() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile {
                bed_height_mm: 365.0,
                ..MachineProfile::default()
            },
            "<Idle|MPos:0,10,0|WCO:0,9,0|FS:0,0>",
        );
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$13=1", "$131=305"].map(String::from));
        machine_status(&ctx).unwrap();
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 0.0,
                y_mm: 100_000.0,
                z_mm: None,
                feed_rate: 1000.0,
                continuous: true,
            },
        )
        .unwrap();
        // MPos is 254 mm, even though work Y is only 25.4 mm.
        assert_eq!(sent_lines(&transport), vec!["$J=G21G91X0.000Y51.000F1000"]);
    }

    #[test]
    fn numeric_jog_checks_latest_homed_travel_before_writing_either_axis() {
        let profile = MachineProfile {
            bed_width_mm: 305.0,
            bed_height_mm: 365.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$13=0", "$22=1", "$130=365", "$131=305"].map(String::from));
        home(&ctx).unwrap();
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "<Idle|MPos:1,1,0|WCO:0,0,0>"].map(String::from));
        machine_status(&ctx).unwrap();
        assert!(machine_coordinates_valid(&ctx));
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:10,304,0|WCO:0,300,0>".into());
        let step = |y_mm| JogMachineInput {
            x_mm: 1.0,
            y_mm,
            z_mm: None,
            feed_rate: 1000.0,
            continuous: false,
        };
        assert!(jog(&ctx, step(10.0)).is_err());
        assert_eq!(sent_lines(&transport), ["$H"]);
        jog(&ctx, step(-1.0)).unwrap();
        assert_eq!(
            sent_lines(&transport),
            ["$H", "$J=G21G91X1.000Y-1.000F1000"]
        );
        transport.lock().unwrap().rx.push_back("Grbl 1.1h".into());
        assert!(jog(&ctx, step(1.0)).is_err());
        assert!(!machine_coordinates_valid(&ctx));
        assert_eq!(sent_lines(&transport).len(), 2);
    }

    #[test]
    fn rejected_home_does_not_validate_coordinates_or_retry_motion() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        home(&ctx).unwrap();
        transport.lock().unwrap().rx.push_back("error:1".into());
        assert_ne!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Idle
        );
        assert!(
            jog(
                &ctx,
                JogMachineInput {
                    continuous: false,
                    y_mm: 1.0,
                    ..held_up()
                }
            )
            .is_err()
        );
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:0,0,0|WCO:0,0,0>".into());
        assert_eq!(
            machine_status(&ctx).unwrap().run_state,
            MachineRunState::Idle
        );
        assert!(!machine_coordinates_valid(&ctx));
        assert_eq!(sent_lines(&transport), vec!["$H"]);
    }

    #[test]
    fn continuous_jog_handles_negative_and_offset_coordinates() {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        // Standard GRBL homing at the max corner: coordinates run 0 to -size.
        for (x, y, expected) in [
            (-1000.0, 0.0, "$J=G21G91X-200.000Y0.000F1000"),
            (1000.0, 0.0, "$J=G21G91X200.000Y0.000F1000"),
            (0.0, -1000.0, "$J=G21G91X0.000Y-200.000F1000"),
            (0.0, 1000.0, "$J=G21G91X0.000Y100.000F1000"),
        ] {
            let (ctx, transport) = ready_grbl_context_with_status(
                profile.clone(),
                "<Idle|MPos:-200.000,-100.000,0.000|WPos:-200.000,-100.000,0.000|FS:0,0>",
            );
            jog(
                &ctx,
                JogMachineInput {
                    x_mm: x,
                    y_mm: y,
                    z_mm: None,
                    feed_rate: 1000.0,
                    continuous: true,
                },
            )
            .unwrap();
            assert_eq!(
                sent_lines(&transport).last().map(String::as_str),
                Some(expected)
            );
        }
        // A work offset outside both conventions: never travel more than the
        // bed size in one press.
        let (ctx, transport) = ready_grbl_context_with_status(
            profile,
            "<Idle|MPos:0.000,0.000,0.000|WPos:900.000,-900.000,0.000|FS:0,0>",
        );
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 100_000.0,
                y_mm: -100_000.0,
                z_mm: None,
                feed_rate: 1000.0,
                continuous: true,
            },
        )
        .unwrap();
        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("$J=G21G91X400.000Y-300.000F1000")
        );
    }

    #[test]
    fn continuous_jog_clamps_to_travel_and_cancel_sends_realtime_byte() {
        let profile = MachineProfile {
            bed_width_mm: 100.0,
            bed_height_mm: 50.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);

        jog(
            &ctx,
            JogMachineInput {
                x_mm: 100_000.0,
                y_mm: -100_000.0,
                z_mm: None,
                feed_rate: 1000.0,
                continuous: true,
            },
        )
        .unwrap();

        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("$J=G21G91X90.000Y-20.000F1000")
        );
        assert!(ctx.active_jog.load(Ordering::Acquire));
        let err = jog(
            &ctx,
            JogMachineInput {
                x_mm: 1.0,
                y_mm: 0.0,
                z_mm: None,
                feed_rate: 1000.0,
                continuous: true,
            },
        )
        .unwrap_err();
        assert_eq!(err.code, crate::error::ServiceErrorCode::Busy);

        jog_cancel(&ctx).unwrap();

        assert_eq!(
            sent_bytes(&transport).last().map(Vec::as_slice),
            Some(&[0x85][..])
        );
        assert!(!ctx.active_jog.load(Ordering::Acquire));
    }

    #[test]
    fn move_laser_to_requires_idle_ready_state() {
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile::default(),
            "<Run|MPos:10.000,20.000,0.000|WPos:10.000,20.000,0.000|FS:0,0>",
        );

        let err = move_laser_to(
            &ctx,
            MoveLaserInput {
                x: 1.0,
                y: 2.0,
                z: None,
                feed_rate: 1500.0,
            },
        )
        .unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(sent_lines(&transport).is_empty());
    }

    #[test]
    fn move_laser_to_sends_optional_z_only_when_profile_supports_z() {
        let profile = MachineProfile {
            supports_z_moves: true,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);

        move_laser_to(
            &ctx,
            MoveLaserInput {
                x: 1.0,
                y: 2.0,
                z: Some(3.0),
                feed_rate: 1500.0,
            },
        )
        .unwrap();

        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("G1 X1.000 Y2.000 Z3.000 F1500")
        );
    }

    #[test]
    fn move_laser_to_rejects_z_when_profile_does_not_support_z() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());

        let err = move_laser_to(
            &ctx,
            MoveLaserInput {
                x: 1.0,
                y: 2.0,
                z: Some(3.0),
                feed_rate: 1500.0,
            },
        )
        .unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(sent_lines(&transport).is_empty());
    }

    #[test]
    fn machine_coordinate_move_requires_current_session_homing() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());

        let err = move_laser_to_machine(
            &ctx,
            MoveLaserInput {
                x: 0.0,
                y: 0.0,
                z: None,
                feed_rate: 3000.0,
            },
        )
        .unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(sent_lines(&transport).is_empty());
    }

    fn complete_recorded_homing(
        ctx: &ServiceContext,
        transport: &Arc<Mutex<RecordingTransportState>>,
    ) {
        transport.lock().unwrap().rx.push_back("$13=0".into());
        home(ctx).unwrap();
        transport.lock().unwrap().rx.extend([
            "ok".into(),
            "<Idle|MPos:-299,-179,-1|WCO:0,0,0|FS:0,0>".into(),
        ]);
        machine_status(ctx).unwrap();
    }

    #[test]
    fn return_to_homed_xy_uses_3018_endpoint_without_z_or_work_offsets() {
        let profile = MachineProfile {
            supports_z_moves: true,
            max_speed_mm_min: 2000.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        transport.lock().unwrap().rx.extend(
            [
                "$13=0", "$20=1", "$21=1", "$22=1", "$23=3", "$27=1", "$130=300", "$131=180",
                "$132=42",
            ]
            .map(String::from),
        );
        complete_recorded_homing(&ctx, &transport);
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:-150,-80,-5|WCO:-140,-60,-5|FS:0,0>".into());
        return_to_homed_xy(&ctx, 3000.0).unwrap();
        assert_eq!(
            sent_lines(&transport),
            vec!["$H", "G90 G21 G94 G53 G1 X-299.000 Y-179.000 F2000 M5"]
        );
        // The move becomes busy immediately; no second click queues stale motion.
        assert!(return_to_homed_xy(&ctx, 1500.0).is_err());
        assert_eq!(sent_lines(&transport).len(), 2);
    }

    #[test]
    fn return_to_homed_xy_requires_a_verified_capture_even_if_ui_validity_is_true() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        assert!(return_to_homed_xy(&ctx, 1500.0).is_err());
        assert!(sent_lines(&transport).is_empty());
    }

    #[test]
    fn a_failed_jog_restore_cannot_leave_the_session_idle() {
        let (ctx, wire) = ready_grbl_context(MachineProfile::default());
        let mut guard = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(grbl)) = guard.as_mut() else {
            panic!()
        };
        grbl.set_jog_strategy(beambench_grbl::session::GrblJogStrategy::G91Fallback);
        wire.lock().unwrap().fail_line_after = Some(1);
        assert!(grbl.jog(1., 0., None, 600.).is_err());
        assert_eq!(grbl.last_status().run_state, MachineRunState::Run);
    }
    #[test]
    fn pending_alarm_prevents_go_machine_go_and_rotary_turn() {
        for action in 0..3 {
            let (ctx, wire) = ready_grbl_context(MachineProfile::default());
            complete_recorded_homing(&ctx, &wire);
            wire.lock().unwrap().rx.push_back("ALARM:1".into());
            let movement = MoveLaserInput {
                x: 1.,
                y: 2.,
                z: None,
                feed_rate: 600.,
            };
            let result = match action {
                0 => move_laser_to(&ctx, movement),
                1 => move_laser_to_machine(&ctx, movement),
                _ => gcode_rotary_test_turn(&ctx, 1, None, Some(30.), None),
            };
            assert!(result.is_err());
            assert_eq!(sent_lines(&wire), vec!["$H"]);
        }
    }

    #[test]
    fn return_to_homed_xy_applies_pending_alarm_or_reset_before_dispatch() {
        for response in [
            "ALARM:2",
            "<Alarm|MPos:-299,-179,-1>",
            "Grbl 1.1f",
            "<Run|MPos:-150,-80,-5>",
        ] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            complete_recorded_homing(&ctx, &transport);
            transport.lock().unwrap().rx.push_back(response.into());
            assert!(return_to_homed_xy(&ctx, 1500.0).is_err(), "{response}");
            assert_eq!(sent_lines(&transport), vec!["$H"]);
        }
    }

    #[test]
    fn return_to_homed_xy_rejects_unsafe_dispatch_states_and_invalid_feed() {
        for reason in [
            "job", "fire", "rotary", "unhomed", "zero", "negative", "nan", "infinite", "tiny",
        ] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            complete_recorded_homing(&ctx, &transport);
            let mut feed = 1500.0;
            match reason {
                "job" => {
                    *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(
                        beambench_streamer::JobController::prepare(
                            &dummy_plan(),
                            &beambench_grbl::GcodeConfig::default(),
                        )
                        .unwrap(),
                    ))
                }
                "fire" => {
                    *ctx.active_laser_fire.lock().unwrap() = Some(LaserFireState {
                        token: "test".into(),
                        expires_at: Instant::now(),
                        max_expires_at: Instant::now(),
                        stop_requested: false,
                    })
                }
                "rotary" => ctx.settings.lock().unwrap().machine_profiles[0].rotary_enabled = true,
                "unhomed" => ctx
                    .machine_coordinates_valid
                    .store(false, Ordering::Release),
                "zero" => feed = 0.0,
                "negative" => feed = -1.0,
                "nan" => feed = f64::NAN,
                "infinite" => feed = f64::INFINITY,
                "tiny" => feed = 0.1,
                _ => unreachable!(),
            }
            assert!(return_to_homed_xy(&ctx, feed).is_err(), "{reason}");
            assert_eq!(sent_lines(&transport), vec!["$H"]);
        }
    }

    #[test]
    fn machine_coordinate_move_sends_g53_after_current_session_homing() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);

        move_laser_to_machine(
            &ctx,
            MoveLaserInput {
                x: 0.0,
                y: 0.0,
                z: None,
                feed_rate: 3000.0,
            },
        )
        .unwrap();

        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("G53 G0 X0.000 Y0.000 F3000")
        );
    }

    #[test]
    fn absolute_project_point_uses_physical_machine_coordinates() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        let mut project = frame_project();
        project.workspace.origin = beambench_core::WorkspaceOrigin::BottomLeft;
        *ctx.project.lock().unwrap() = Some(project);

        move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 25.0,
                y: 40.0,
                z: None,
                feed_rate: 1500.0,
            },
        )
        .unwrap();

        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("G53 G0 X25.000 Y360.000 F1500")
        );
    }

    #[test]
    fn current_position_project_point_uses_the_planners_job_anchor() {
        let profile = MachineProfile {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back(status.to_string());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        *ctx.project.lock().unwrap() = Some(relative_frame_project(StartFromMode::CurrentPosition));

        move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 153.03,
                y: 175.0,
                z: None,
                feed_rate: 1500.0,
            },
        )
        .unwrap();

        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("G1 X80.707 Y49.646 F1500")
        );
    }

    #[test]
    fn runtime_state_reports_current_session_machine_coordinate_validity() {
        let (ctx, _transport) = ready_grbl_context(MachineProfile::default());

        let state = runtime_state(&ctx).unwrap();
        assert!(!state.machine_coordinates_valid);

        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        let state = runtime_state(&ctx).unwrap();
        assert!(state.machine_coordinates_valid);
    }

    #[test]
    fn rubber_band_frame_does_not_visit_the_origin_to_close_the_path() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut project = frame_project();
        project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
        project.objects[0].bounds =
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(120.0, 110.0));
        *ctx.project.lock().unwrap() = Some(project);

        frame_job(&ctx, "rubber_band", &[], true, None).unwrap();
        finish_recorded_job(&ctx, &transport);
        let lines = sent_lines(&transport);
        assert!(
            !contains_xy(&lines, 0.0, 0.0),
            "unintended origin move: {lines:?}"
        );
        for (x, y) in [
            (100.0, 100.0),
            (120.0, 100.0),
            (120.0, 110.0),
            (100.0, 110.0),
        ] {
            assert!(contains_xy(&lines, x, y), "missing frame corner: {lines:?}");
        }
    }

    #[test]
    fn selected_group_frame_encloses_its_rotated_clone_in_both_modes() {
        for mode in ["rectangular", "rubber_band"] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            let mut project = frame_project();
            project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
            project.objects[0].visible = false;
            let source = &project.objects[0];
            let mut clone = ProjectObject::new(
                "Clone",
                source.layer_id,
                Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(120.0, 110.0)),
                ObjectData::VirtualClone {
                    source_id: source.id,
                },
            );
            clone.transform = beambench_common::Transform2D::rotate(std::f64::consts::FRAC_PI_2);
            let group = ProjectObject::new(
                "Group",
                clone.layer_id,
                clone.bounds,
                ObjectData::Group {
                    children: vec![clone.id],
                },
            );
            let group_id = group.id.to_string();
            project.add_object(clone);
            project.add_object(group);
            *ctx.project.lock().unwrap() = Some(project);

            frame_job(&ctx, mode, &[group_id], false, None).unwrap();
            finish_recorded_job(&ctx, &transport);
            let lines = sent_lines(&transport);
            for (x, y) in [(105.0, 95.0), (115.0, 95.0), (115.0, 115.0), (105.0, 115.0)] {
                assert!(
                    contains_xy(&lines, x, y),
                    "{mode} missing transformed corner: {lines:?}"
                );
            }
            assert!(!contains_xy(&lines, 0.0, 0.0), "{mode}: {lines:?}");
        }
    }

    #[test]
    fn rectangular_frame_encloses_rotated_artwork() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut project = frame_project();
        project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
        project.objects[0].bounds =
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(120.0, 110.0));
        project.objects[0].transform =
            beambench_common::Transform2D::rotate(std::f64::consts::FRAC_PI_2);
        *ctx.project.lock().unwrap() = Some(project);

        frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        finish_recorded_job(&ctx, &transport);
        let lines = sent_lines(&transport);
        for (x, y) in [(105.0, 95.0), (115.0, 95.0), (115.0, 115.0), (105.0, 115.0)] {
            assert!(
                contains_xy(&lines, x, y),
                "frame ignores rotation: {lines:?}"
            );
        }
    }

    #[test]
    fn continuous_frame_reuses_frozen_motion_and_releases_resources_on_all_stop_paths() {
        for stop in [
            "cancel",
            "disconnect",
            "emergency",
            "finish_then_emergency",
            "shutdown",
        ] {
            let (ctx, transport) = ready_grbl_context(MachineProfile {
                bed_width_mm: 400.0,
                bed_height_mm: 400.0,
                frame_continuously: true,
                ..MachineProfile::default()
            });
            *ctx.project.lock().unwrap() = Some(frame_project());
            let progress = frame_job(&ctx, "rectangular", &[], false, Some(1234.0)).unwrap();
            let frame = progress.continuous_frame.unwrap();
            assert!(ctx.job_resources.lock().unwrap()._sleep.is_some());
            // Editing the source after Start must not change a later pass.
            ctx.project.lock().unwrap().as_mut().unwrap().objects[0].bounds =
                Bounds::new(Point2D::new(201.0, 202.0), Point2D::new(211.0, 212.0));
            for _ in 0..8 {
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .extend((0..100).map(|_| "ok".into()));
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .push_back("<Idle|MPos:10,20,0|FS:0,0>".into());
                let progress = tick_job(&ctx).unwrap().unwrap();
                assert_ne!(progress.state, JobState::Completed);
                assert_eq!(progress.continuous_frame, Some(frame));
            }
            let lines = sent_lines(&transport);
            assert!(
                lines.iter().filter(|line| line.as_str() == "G21").count() >= 2,
                "{lines:?}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("X201") || line.contains("X211"))
            );
            assert!(ctx.job.lock().unwrap().is_some());
            transport
                .lock()
                .unwrap()
                .status_on_query
                .extend((0..5).map(|_| "<Idle|MPos:10,20,0|FS:0,0>".into()));
            match stop {
                "cancel" => cancel_job(&ctx).unwrap(),
                "disconnect" => disconnect_machine(&ctx).unwrap(),
                "emergency" => emergency_stop(&ctx).unwrap(),
                "finish_then_emergency" => {
                    finish_framing(&ctx, frame.id).unwrap();
                    emergency_stop(&ctx).unwrap();
                }
                _ => prepare_shutdown(&ctx).unwrap(),
            }
            assert!(ctx.job_resources.lock().unwrap().repeat.is_none(), "{stop}");
            assert!(ctx.job_resources.lock().unwrap()._sleep.is_none(), "{stop}");
            let count = sent_lines(&transport).len();
            assert!(tick_job(&ctx).unwrap().is_none());
            assert_eq!(
                sent_lines(&transport).len(),
                count,
                "{stop} restarted a frame"
            );
        }
    }

    #[test]
    fn finish_continuous_frame_waits_for_the_lap_and_return_without_restarting() {
        let idle = "<Idle|MPos:100,100,0|WCO:0,0,0|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(
            MachineProfile {
                frame_continuously: true,
                ..MachineProfile::default()
            },
            idle,
        );
        let mut project = frame_project();
        project.start_from = StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::Center;
        *ctx.project.lock().unwrap() = Some(project);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back(idle.into());
        let mut progress = frame_job(&ctx, "rectangular", &[], true, Some(1000.0)).unwrap();
        let frame = progress.continuous_frame.unwrap();
        assert!(!frame.finishing);

        let before = sent_bytes(&transport);
        finish_framing(&ctx, Uuid::nil()).unwrap();
        assert!(ctx.job_resources.lock().unwrap().repeat.is_some());
        finish_framing(&ctx, frame.id).unwrap();
        finish_framing(&ctx, frame.id).unwrap();
        assert_eq!(sent_bytes(&transport), before);

        for _ in 0..20 {
            let mut wire = transport.lock().unwrap();
            wire.rx
                .extend((progress.acknowledged_lines..progress.sent_lines).map(|_| "ok".into()));
            wire.rx.push_back("<Run|MPos:105,105,0|FS:1000,0>".into());
            drop(wire);
            progress = tick_job(&ctx).unwrap().unwrap();
            if progress.acknowledged_lines == progress.total_lines {
                break;
            }
        }
        assert_eq!(progress.acknowledged_lines, progress.total_lines);
        assert_eq!(progress.state, JobState::Running);
        assert_eq!(
            progress.continuous_frame,
            Some(ContinuousFrameProgress {
                id: frame.id,
                finishing: true
            })
        );
        assert!(ctx.job_resources.lock().unwrap()._sleep.is_some());
        assert!(
            start_job(&ctx)
                .unwrap_err()
                .message
                .contains("already active")
        );

        transport.lock().unwrap().rx.push_back(idle.into());
        let progress = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress.state, JobState::Completed);
        assert!(ctx.job_resources.lock().unwrap()._sleep.is_none());
        assert!(tick_job(&ctx).unwrap().is_none());
        let lines = sent_lines(&transport);
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == "G21").count(),
            1
        );
        assert_eq!(
            lines
                .iter()
                .rev()
                .find(|line| line.starts_with("G1 X"))
                .map(String::as_str),
            Some("G1 X100.000 Y100.000 F1000 S0")
        );
    }

    #[test]
    fn frame_failure_and_single_pass_completion_release_sleep_protection() {
        for fail in [false, true] {
            let (ctx, transport) = ready_grbl_context(MachineProfile {
                bed_width_mm: 400.0,
                bed_height_mm: 400.0,
                frame_continuously: fail,
                ..MachineProfile::default()
            });
            *ctx.project.lock().unwrap() = Some(frame_project());
            frame_job(&ctx, "rectangular", &[], false, None).unwrap();
            assert!(ctx.job_resources.lock().unwrap()._sleep.is_some());
            if fail {
                transport.lock().unwrap().fail_reads = 1;
            }
            for _ in 0..100 {
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .extend((0..100).map(|_| "ok".into()));
                transport
                    .lock()
                    .unwrap()
                    .rx
                    .push_back("<Idle|MPos:10,20,0|FS:0,0>".into());
                let _ = tick_job(&ctx);
                if ctx.job.lock().unwrap().is_none() {
                    break;
                }
            }
            assert!(ctx.job.lock().unwrap().is_none());
            assert!(ctx.job_resources.lock().unwrap()._sleep.is_none());
            assert!(ctx.job_resources.lock().unwrap().repeat.is_none());
        }
    }

    #[test]
    fn pending_emergency_stop_prevents_prepared_frame_from_sending() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".to_string());
        let ctx = Arc::new(ctx);
        let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
        let before = sent_lines(&transport);
        let mut session = ctx.session.lock().unwrap();
        // Also hold the fire lock: cancellation must be signalled before the
        // stop path waits for either lock held during preparation.
        let fire = ctx.active_laser_fire.lock().unwrap();
        let stop_ctx = Arc::clone(&ctx);
        let stopper = std::thread::spawn(move || emergency_stop(&stop_ctx));
        let deadline = Instant::now() + Duration::from_secs(2);
        while ctx.emergency_stop_generation.load(Ordering::Acquire) == generation {
            if Instant::now() >= deadline {
                drop(fire);
                drop(session);
                let _ = stopper.join();
                panic!("Emergency Stop waited for a preparation lock before cancelling");
            }
            std::thread::yield_now();
        }
        let frame = PreparedFrame::Grbl {
            plan: dummy_plan(),
            config: Box::new(GcodeConfig::default()),
            separate_status_queries: false,
        };
        let result = frame.start(&ctx, session.as_mut().unwrap(), generation);
        assert!(matches!(result, Err(FrameStartError { error, sent: false })
            if error.message.starts_with("[job_preparation_stopped]")));
        assert_eq!(
            sent_lines(&transport),
            before,
            "cancelled frame sent commands"
        );
        drop(fire);
        drop(session);
        stopper.join().unwrap().unwrap();
    }

    #[test]
    fn continuous_frame_does_not_restart_after_an_emergency_stop() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            frame_continuously: true,
            ..MachineProfile::default()
        });
        *ctx.project.lock().unwrap() = Some(frame_project());
        frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        // An E-stop bumps the generation before it can take the session.
        ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
        for _ in 0..100 {
            transport
                .lock()
                .unwrap()
                .rx
                .extend((0..100).map(|_| "ok".into()));
            transport
                .lock()
                .unwrap()
                .rx
                .push_back("<Idle|MPos:10,20,0|FS:0,0>".into());
            let _ = tick_job(&ctx);
            if ctx.job.lock().unwrap().is_none() {
                break;
            }
        }
        assert!(
            ctx.job.lock().unwrap().is_none(),
            "frame restarted after E-stop"
        );
        assert_eq!(
            sent_lines(&transport)
                .iter()
                .filter(|line| line.as_str() == "G21")
                .count(),
            1
        );
    }

    #[test]
    fn frame_that_fails_before_sending_keeps_the_connection() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            job_header_gcode: format!("; {}", "x".repeat(200)),
            ..MachineProfile::default()
        });
        *ctx.project.lock().unwrap() = Some(frame_project());
        let before = sent_lines(&transport).len();
        let error = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();
        assert!(error.to_string().contains("126 bytes"), "{error}");
        assert!(
            ctx.session.lock().unwrap().is_some(),
            "frame failure disconnected"
        );
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(ctx.job_resources.lock().unwrap()._sleep.is_none());
        assert_eq!(sent_lines(&transport).len(), before);
    }

    #[test]
    fn continuous_frame_waits_for_controller_ready_and_explicit_resume() {
        use beambench_common::machine::GrblPause;
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            frame_continuously: true,
            ..MachineProfile::default()
        });
        *ctx.project.lock().unwrap() = Some(frame_project());
        let start = frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        let before = sent_lines(&transport);
        let report = |state: &str| {
            transport
                .lock()
                .unwrap()
                .rx
                .push_back(format!("<{state}|MPos:1,2,0|FS:0,0>"));
            tick_job(&ctx).unwrap().unwrap()
        };
        let holding = report("Hold:1");
        assert_eq!(holding.state, JobState::Paused);
        assert_eq!(holding.grbl_pause, Some(GrblPause::Waiting));
        assert!(resume_job(&ctx).is_err());
        let held = report("Hold:0");
        assert_eq!(held.continuous_frame, start.continuous_frame);
        assert_eq!(held.grbl_pause, Some(GrblPause::Ready));
        assert_eq!(events::job_summary(&held)["grbl_pause"], "ready");
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Paused);
        resume_job(&ctx).unwrap();
        assert_eq!(
            job_progress(&ctx).unwrap().unwrap().grbl_pause,
            Some(GrblPause::Resuming)
        );
        assert_eq!(sent_lines(&transport), before);
        assert_eq!(report("Run").state, JobState::Running);
        cancel_job_for_cleanup(&ctx);
    }

    #[test]
    fn paused_frame_retains_sleep_protection_without_restarting() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            frame_continuously: true,
            ..MachineProfile::default()
        });
        *ctx.project.lock().unwrap() = Some(frame_project());
        frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        pause_job(&ctx).unwrap();
        let count = sent_lines(&transport).len();
        tick_job(&ctx).unwrap();
        assert_eq!(sent_lines(&transport).len(), count);
        assert!(ctx.job_resources.lock().unwrap()._sleep.is_some());
        cancel_job_for_cleanup(&ctx);
        assert!(ctx.job_resources.lock().unwrap()._sleep.is_none());
    }

    #[test]
    fn scaled_image_frames_use_transformed_origin_bounds() {
        let status = "<Idle|MPos:100,100,0|WCO:0,0,0|FS:0,0>";
        for mode in ["rectangular", "rubber_band"] {
            for selected in [false, true] {
                let (ctx, transport) = ready_grbl_context_with_status(
                    MachineProfile {
                        bed_width_mm: 400.0,
                        bed_height_mm: 400.0,
                        ..MachineProfile::default()
                    },
                    status,
                );
                transport
                    .lock()
                    .unwrap()
                    .status_on_query
                    .push_back(status.into());
                let mut project = frame_project();
                project.workspace = Workspace {
                    bed_width_mm: 400.0,
                    bed_height_mm: 400.0,
                    origin: beambench_core::WorkspaceOrigin::BottomLeft,
                };
                project.start_from = StartFromMode::CurrentPosition;
                project.job_origin = beambench_common::AnchorPoint::BottomLeft;
                project.objects[0].bounds =
                    Bounds::new(Point2D::zero(), Point2D::new(400.0, 500.0));
                project.objects[0].transform = beambench_common::Transform2D::scale(0.5, 0.5);
                project.objects[0].data = ObjectData::RasterImage {
                    asset_key: "image".into(),
                    original_width_px: 400,
                    original_height_px: 500,
                    adjustments: None,
                    masks: vec![],
                };
                let ids = if selected {
                    vec![project.objects[0].id.to_string()]
                } else {
                    vec![]
                };
                *ctx.project.lock().unwrap() = Some(project);
                frame_job(&ctx, mode, &ids, false, Some(1_000.0)).unwrap();
                finish_recorded_job(&ctx, &transport);
                let lines = sent_lines(&transport);
                for (x, y) in [
                    (100.0, 100.0),
                    (300.0, 100.0),
                    (300.0, 350.0),
                    (100.0, 350.0),
                ] {
                    assert!(
                        contains_xy(&lines, x, y),
                        "{mode}, selected={selected}: {lines:?}"
                    );
                }
                let motion: Vec<_> = lines
                    .iter()
                    .filter(|line| line.starts_with("G1 "))
                    .collect();
                assert_eq!(motion.len(), 5, "{lines:?}");
                assert!(motion.first().unwrap().contains("X100.000 Y100.000"));
                assert!(motion.last().unwrap().contains("X100.000 Y100.000"));
            }
        }
    }

    #[test]
    fn current_position_frames_close_at_perimeter_origins_without_retracing() {
        use beambench_common::AnchorPoint;
        for origin in [
            AnchorPoint::TopLeft,
            AnchorPoint::TopCenter,
            AnchorPoint::TopRight,
            AnchorPoint::CenterLeft,
            AnchorPoint::CenterRight,
            AnchorPoint::BottomLeft,
            AnchorPoint::BottomCenter,
            AnchorPoint::BottomRight,
        ] {
            for workspace in [
                beambench_core::WorkspaceOrigin::TopLeft,
                beambench_core::WorkspaceOrigin::BottomLeft,
            ] {
                for mode in ["rectangular", "rubber_band"] {
                    let status = "<Idle|MPos:200,200,0|WCO:0,0,0|FS:0,0>";
                    let (ctx, transport) =
                        ready_grbl_context_with_status(MachineProfile::default(), status);
                    transport
                        .lock()
                        .unwrap()
                        .status_on_query
                        .push_back(status.into());
                    let mut project = frame_project();
                    project.start_from = StartFromMode::CurrentPosition;
                    project.job_origin = origin;
                    project.workspace.origin = workspace;
                    *ctx.project.lock().unwrap() = Some(project);
                    frame_job(&ctx, mode, &[], false, Some(1_000.0)).unwrap();
                    finish_recorded_job(&ctx, &transport);
                    let lines = sent_lines(&transport);
                    assert!(
                        !lines.iter().any(|line| line.starts_with("G0 ")),
                        "{lines:?}"
                    );
                    let motion: Vec<_> = lines
                        .iter()
                        .filter(|line| line.starts_with("G1 "))
                        .collect();
                    assert!(
                        motion.iter().all(|line| line.contains(" F1000")),
                        "{lines:?}"
                    );
                    assert!(
                        motion.first().unwrap().contains("X200.000 Y200.000"),
                        "{origin:?}/{workspace:?}/{mode}: {lines:?}"
                    );
                    assert!(
                        motion.last().unwrap().contains("X200.000 Y200.000"),
                        "{lines:?}"
                    );
                    // One laser-off approach, then one traversal of each edge.
                    let midpoint = matches!(
                        origin,
                        AnchorPoint::TopCenter
                            | AnchorPoint::CenterLeft
                            | AnchorPoint::CenterRight
                            | AnchorPoint::BottomCenter
                    );
                    assert_eq!(
                        motion.len(),
                        if midpoint { 6 } else { 5 },
                        "{origin:?}/{mode}: {lines:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn frame_return_is_feed_limited_and_restores_units_per_minute() {
        let status = "<Idle|MPos:100,100,0|WCO:0,0,0|FS:0,0>";
        for continuous in [false, true] {
            let profile = MachineProfile {
                frame_continuously: continuous,
                job_header_gcode: "G93".into(),
                ..MachineProfile::default()
            };
            let (ctx, transport) = ready_grbl_context_with_status(profile, status);
            transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back(status.into());
            let mut project = frame_project();
            project.start_from = StartFromMode::CurrentPosition;
            project.job_origin = beambench_common::AnchorPoint::Center;
            *ctx.project.lock().unwrap() = Some(project);
            frame_job(&ctx, "rectangular", &[], true, Some(1_000.0)).unwrap();
            finish_recorded_job(&ctx, &transport);
            let lines = sent_lines(&transport);
            assert!(
                lines.iter().position(|line| line == "G94").unwrap()
                    < lines
                        .iter()
                        .position(|line| line.starts_with("G1 "))
                        .unwrap()
            );
            assert!(
                !lines.iter().any(|line| line.starts_with("G0 ")),
                "{lines:?}"
            );
            assert!(
                lines
                    .iter()
                    .filter(|line| line.starts_with("G1 "))
                    .all(|line| line.contains(" F1000"))
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line == "G1 X100.000 Y100.000 F1000 S0")
            );
            cancel_job_for_cleanup(&ctx);
        }
    }

    #[test]
    fn monport_presets_frame_and_stream_in_rear_left_coordinates() {
        let _guard = crate::test_support::PersistTestGuard::new();
        for preset_id in ["monport_k40_grbl_2_0", "monport_k40_pro"] {
            for start_from in [
                StartFromMode::AbsoluteCoords,
                StartFromMode::CurrentPosition,
            ] {
                let profile = MachineProfile::default();
                let profile_id = profile.id;
                let status = "<Idle|MPos:100,100,0|WCO:0,0,0|FS:0,0>";
                let ctx = Arc::new(ServiceContext::with_settings(AppSettings {
                    active_profile_id: Some(profile_id),
                    machine_profiles: vec![profile],
                    ..AppSettings::default()
                }));
                let transport = Arc::new(Mutex::new(RecordingTransportState {
                    rx: VecDeque::from(
                        [
                            "MonPort",
                            "Grbl 1.1f ['$' for help]",
                            "[VER:1.1f.20220618:]",
                            "[OPT:VML,35,254]",
                            "$22=1",
                            "$30=1000",
                            "$32=1",
                            status,
                        ]
                        .map(String::from),
                    ),
                    ..RecordingTransportState::default()
                }));
                let mut session =
                    GrblSession::new(Box::new(RecordingTransport::new(Arc::clone(&transport))));
                session.connect().unwrap();
                session.poll().unwrap();
                session.mark_ready().unwrap();
                *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
                let mut project = frame_project();
                project.machine_profile_id = Some(profile_id);
                project.start_from = start_from;
                project.job_origin = beambench_common::AnchorPoint::TopLeft;
                project.objects[0].bounds =
                    Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(20.0, 30.0));
                project.layers[0].primary_entry_mut().power_percent = 10.0;
                project.layers[0].primary_entry_mut().speed_mm_min = 1000.0;
                *ctx.project.lock().unwrap() = Some(project);
                super::super::profiles::apply_profile_preset(&ctx, profile_id, preset_id).unwrap();
                let project = ctx.project.lock().unwrap().clone().unwrap();
                assert_eq!(
                    project.workspace.origin,
                    beambench_core::WorkspaceOrigin::TopLeft
                );
                assert_eq!(
                    (
                        project.workspace.bed_width_mm,
                        project.workspace.bed_height_mm
                    ),
                    (300.0, 200.0)
                );
                ctx.machine_coordinates_valid.store(true, Ordering::Release);
                transport
                    .lock()
                    .unwrap()
                    .status_on_query
                    .push_back(status.into());

                let framed = frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
                acknowledge_until_idle(&ctx, &transport, status, framed.clone());
                let frame_lines = sent_lines(&transport);
                let corners = if start_from == StartFromMode::AbsoluteCoords {
                    [(10.0, 20.0), (10.0, 30.0), (20.0, 20.0), (20.0, 30.0)]
                } else {
                    [
                        (100.0, 100.0),
                        (100.0, 110.0),
                        (110.0, 100.0),
                        (110.0, 110.0),
                    ]
                };
                for (x, y) in corners {
                    assert!(
                        contains_xy(&frame_lines, x, y),
                        "{preset_id}/{start_from:?}: {frame_lines:?}"
                    );
                }
                assert!(frame_lines.iter().any(|line| line.contains("F1000")));
                assert!(
                    frame_lines
                        .iter()
                        .flat_map(|line| line.split_whitespace())
                        .filter_map(|word| word.strip_prefix('S'))
                        .all(|value| value.parse::<f64>().unwrap() == 0.0),
                    "{frame_lines:?}"
                );
                assert!(framed.continuous_frame.is_none());

                let frame_count = frame_lines.len();
                transport
                    .lock()
                    .unwrap()
                    .status_on_query
                    .push_back(status.into());
                let burning = start_job_with_options_confirming_advisories(
                    &ctx,
                    &planning::SessionJobOptions::default(),
                    true,
                )
                .unwrap();
                acknowledge_until_idle(&ctx, &transport, status, burning);
                let lines = sent_lines(&transport);
                let burn_lines = &lines[frame_count..];
                for (x, y) in corners {
                    assert!(
                        contains_xy(burn_lines, x, y),
                        "{preset_id}/{start_from:?}: {burn_lines:?}"
                    );
                }
                assert!(burn_lines.iter().any(|line| line.starts_with("M4 ")));
                assert!(
                    burn_lines
                        .iter()
                        .any(|line| line.split_whitespace().any(|word| word == "S100"))
                );
                assert!(burn_lines.iter().any(|line| line == "M5"));
                assert!(
                    lines.iter().all(|line| !line.starts_with('$')
                        && !matches!(line.as_str(), "M7" | "M8" | "M9")),
                    "{lines:?}"
                );

                transport
                    .lock()
                    .unwrap()
                    .status_on_query
                    .push_back(status.into());
                frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
                transport
                    .lock()
                    .unwrap()
                    .status_on_query
                    .extend((0..5).map(|_| status.into()));
                emergency_stop(&ctx).unwrap();
                assert!(sent_soft_resets(&transport) > 0);
                assert!(tick_job(&ctx).unwrap().is_none());
            }
        }
    }

    #[test]
    fn frame_job_uses_supplied_feed_rate() {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        *ctx.project.lock().unwrap() = Some(frame_project());

        frame_job(&ctx, "rectangular", &[], false, Some(1234.0)).unwrap();

        assert!(
            sent_lines(&transport)
                .iter()
                .any(|line| line.contains("F1234")),
            "frame job should stream commands with the requested move feed"
        );
    }

    #[test]
    fn absolute_frame_converts_machine_bed_coordinates_to_grbl_work_coordinates() {
        let profile = MachineProfile {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        let mut project = frame_project();
        project.workspace = Workspace {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            origin: beambench_core::WorkspaceOrigin::TopLeft,
        };
        project.objects[0].bounds =
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(110.0, 110.0));
        *ctx.project.lock().unwrap() = Some(project);

        frame_job(&ctx, "rectangular", &[], false, None).unwrap();

        assert!(
            sent_lines(&transport)
                .iter()
                .any(|line| line.starts_with("G1 X30.707 Y9.646")),
            "physical bed point (100,100) should be emitted in the active GRBL work frame"
        );
    }

    #[test]
    fn absolute_export_uses_the_connected_grbl_work_frame() {
        let profile = MachineProfile {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        let (ctx, _transport) = ready_grbl_context_with_status(profile, status);
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        let mut project = frame_project();
        project.workspace = Workspace {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            origin: beambench_core::WorkspaceOrigin::TopLeft,
        };
        project.objects[0].bounds =
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(110.0, 110.0));
        *ctx.project.lock().unwrap() = Some(project);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("absolute-offset.gcode");

        planning::export_gcode_to_path(&ctx, &path).unwrap();

        let gcode = std::fs::read_to_string(path).unwrap();
        assert!(
            gcode
                .lines()
                .any(|line| line.starts_with("G0 X30.707 Y9.646")),
            "physical bed point (100,100) should be exported in the active GRBL work frame"
        );
    }

    #[test]
    fn unhomed_user_origin_job_returns_to_the_framed_point() {
        use beambench_common::AnchorPoint;
        // The rectangle closes at its top left. Only a different anchor
        // should need a separate rapid after the last cut.
        for (anchor, expected_move) in [
            (AnchorPoint::TopLeft, "G1 X164.500 Y9.750"),
            (AnchorPoint::TopCenter, "G0 X164.500 Y9.750"),
        ] {
            let status = "<Idle|MPos:164.500,9.750,0|WCO:0,0,0|FS:0,0>";
            let (ctx, transport) =
                ready_grbl_context_with_status(MachineProfile::default(), status);
            let mut project = relative_frame_project(StartFromMode::UserOrigin);
            project.user_origin = Some((164.5, 9.75));
            project.job_origin = anchor;
            *ctx.project.lock().unwrap() = Some(project);
            assert!(!machine_coordinates_valid(&ctx));
            let frame = frame_job(&ctx, "rectangular", &[], false, None).unwrap();
            acknowledge_until_idle(&ctx, &transport, status, frame);
            let frame_count = sent_lines(&transport).len();
            let burn = start_job_with_options_confirming_advisories(
                &ctx,
                &planning::SessionJobOptions::default(),
                true,
            )
            .unwrap();
            acknowledge_until_idle(&ctx, &transport, status, burn);
            let lines = sent_lines(&transport);
            let job = &lines[frame_count..];
            assert!(!contains_xy(job, 0.0, 0.0));
            let last_move = job
                .iter()
                .rev()
                .find(|line| line.contains(" X") && line.contains(" Y"))
                .unwrap();
            assert!(last_move.starts_with(expected_move), "{job:?}");
        }
    }

    #[test]
    fn preflight_and_export_check_custom_finish_in_machine_coordinates() {
        let status = "<Idle|MPos:150,140,0|WPos:80,80,0|WCO:70,60,0|FS:0,0>";
        for (mode, finish_x, allowed) in [
            (StartFromMode::AbsoluteCoords, 301.0, false),
            // Work X250 is machine X320, while work X-10 is machine X60.
            (StartFromMode::UserOrigin, 250.0, false),
            (StartFromMode::UserOrigin, -10.0, true),
        ] {
            let profile = MachineProfile {
                bed_width_mm: 300.0,
                bed_height_mm: 300.0,
                ..MachineProfile::default()
            };
            let (ctx, _) = ready_grbl_context_with_status(profile, status);
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            let mut project = relative_frame_project(mode);
            project.optimization.finish_position = beambench_core::FinishPosition::CustomXY;
            project.optimization.finish_x = Some(finish_x);
            project.optimization.finish_y = Some(50.0);
            *ctx.project.lock().unwrap() = Some(project);
            let report = run_preflight_check(&ctx).unwrap();
            assert_eq!(
                report.outcome == PreflightOutcome::Fail,
                !allowed,
                "{report:?}"
            );
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("finish.gcode");
            let result = planning::export_gcode_to_path(&ctx, &path);
            assert_eq!(result.is_ok(), allowed, "{mode:?} / {finish_x}: {result:?}");
            assert_eq!(path.exists(), allowed);
            if allowed {
                let gcode = std::fs::read_to_string(path).unwrap();
                assert!(gcode.lines().any(|l| l.starts_with("G0 X-10.000 Y50.000")));
            }
        }
    }

    #[test]
    fn current_position_preview_uses_physical_machine_coordinates() {
        let profile = MachineProfile {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back(status.to_string());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        *ctx.project.lock().unwrap() = Some(relative_frame_project(StartFromMode::CurrentPosition));

        let preview = planning::generate_preview(&ctx).unwrap();

        assert!(
            (preview.bounds.min.x - 91.188).abs() < 0.01,
            "unexpected physical preview bounds: {:?}",
            preview.bounds
        );
        assert!((preview.bounds.max.x - 208.812).abs() < 0.01);
        assert!((preview.bounds.min.y - 81.188).abs() < 0.01);
        assert!((preview.bounds.max.y - 198.812).abs() < 0.01);
    }

    #[test]
    fn frame_and_burn_share_endpoints_for_every_start_mode_and_workspace_origin() {
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        for origin in [
            beambench_core::WorkspaceOrigin::TopLeft,
            beambench_core::WorkspaceOrigin::BottomLeft,
        ] {
            for start_from in [
                StartFromMode::AbsoluteCoords,
                StartFromMode::CurrentPosition,
                StartFromMode::UserOrigin,
            ] {
                let make_context = || {
                    let profile = MachineProfile {
                        bed_width_mm: 300.0,
                        bed_height_mm: 300.0,
                        ..MachineProfile::default()
                    };
                    let (ctx, transport) = ready_grbl_context_with_status(profile, status);
                    if start_from == StartFromMode::CurrentPosition {
                        transport
                            .lock()
                            .unwrap()
                            .status_on_query
                            .push_back(status.to_string());
                    }
                    ctx.machine_coordinates_valid.store(true, Ordering::Release);
                    let mut project = relative_frame_project(start_from);
                    project.workspace.origin = origin;
                    if start_from == StartFromMode::UserOrigin {
                        project.user_origin = Some((80.707, 49.646));
                    }
                    *ctx.project.lock().unwrap() = Some(project);
                    (ctx, transport)
                };

                let expected = if start_from == StartFromMode::AbsoluteCoords {
                    let (min_y, max_y) = if origin == beambench_core::WorkspaceOrigin::TopLeft {
                        (25.834, 143.458)
                    } else {
                        (-24.166, 93.458)
                    };
                    (24.925, 142.549, min_y, max_y)
                } else {
                    (21.895, 139.519, -9.166, 108.458)
                };
                let corners = [
                    (expected.0, expected.2),
                    (expected.0, expected.3),
                    (expected.1, expected.2),
                    (expected.1, expected.3),
                ];

                let (frame_ctx, frame_transport) = make_context();
                frame_job(&frame_ctx, "rectangular", &[], false, None).unwrap();
                finish_recorded_job(&frame_ctx, &frame_transport);
                let frame_lines = sent_lines(&frame_transport);

                let (burn_ctx, burn_transport) = make_context();
                start_job_with_options_confirming_advisories(
                    &burn_ctx,
                    &planning::SessionJobOptions::default(),
                    true,
                )
                .unwrap();
                finish_recorded_job(&burn_ctx, &burn_transport);
                let burn_lines = sent_lines(&burn_transport);

                if start_from != StartFromMode::AbsoluteCoords {
                    for lines in [&frame_lines, &burn_lines] {
                        let last_move = lines
                            .iter()
                            .rev()
                            .find(|line| line.contains(" X") && line.contains(" Y"))
                            .unwrap();
                        assert!(
                            contains_xy(std::slice::from_ref(last_move), 80.707, 49.646),
                            "wrong return for {start_from:?}/{origin:?}: {last_move}"
                        );
                    }
                }

                for (x, y) in corners {
                    assert!(
                        contains_xy(&frame_lines, x, y),
                        "frame missed ({x:.3},{y:.3}) for {start_from:?}/{origin:?}: {frame_lines:?}"
                    );
                    assert!(
                        contains_xy(&burn_lines, x, y),
                        "burn missed ({x:.3},{y:.3}) for {start_from:?}/{origin:?}: {burn_lines:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn pointer_offset_aligns_pointer_frame_laser_on_frame_and_burn() {
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        let ox = -16.0;
        let oy = 5.0;
        for start_from in [
            StartFromMode::AbsoluteCoords,
            StartFromMode::CurrentPosition,
            StartFromMode::UserOrigin,
        ] {
            let make_context = || {
                let profile = MachineProfile {
                    bed_width_mm: 300.0,
                    bed_height_mm: 300.0,
                    enable_laser_offset: true,
                    laser_offset_x: ox,
                    laser_offset_y: oy,
                    ..MachineProfile::default()
                };
                let (ctx, transport) = ready_grbl_context_with_status(profile, status);
                if start_from == StartFromMode::CurrentPosition {
                    transport
                        .lock()
                        .unwrap()
                        .status_on_query
                        .push_back(status.to_string());
                }
                ctx.machine_coordinates_valid.store(true, Ordering::Release);
                let mut project = relative_frame_project(start_from);
                project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
                if start_from == StartFromMode::UserOrigin {
                    project.user_origin = Some((80.707, 49.646));
                }
                *ctx.project.lock().unwrap() = Some(project);
                (ctx, transport)
            };

            let base = if start_from == StartFromMode::AbsoluteCoords {
                (24.925, 142.549, 25.834, 143.458)
            } else {
                (21.895, 139.519, -9.166, 108.458)
            };

            // Laser-OFF framing traces with the pointer:
            // - AbsoluteCoords: shifted by (-ox, -oy)
            // - CurrentPosition / UserOrigin: unshifted around pointer target
            let (off_frame_dx, off_frame_dy) = if start_from == StartFromMode::AbsoluteCoords {
                (-ox, -oy)
            } else {
                (0.0, 0.0)
            };
            // Laser-ON framing and burn trace with the beam:
            // - AbsoluteCoords: unshifted
            // - CurrentPosition / UserOrigin: shifted by (+ox, +oy)
            let (beam_dx, beam_dy) = if start_from == StartFromMode::AbsoluteCoords {
                (0.0, 0.0)
            } else {
                (ox, oy)
            };

            let (frame_off_ctx, frame_off_transport) = make_context();
            frame_job(&frame_off_ctx, "rectangular", &[], false, None).unwrap();
            finish_recorded_job(&frame_off_ctx, &frame_off_transport);
            let frame_off_lines = sent_lines(&frame_off_transport);

            let (frame_on_ctx, frame_on_transport) = make_context();
            frame_job(&frame_on_ctx, "rectangular", &[], true, None).unwrap();
            finish_recorded_job(&frame_on_ctx, &frame_on_transport);
            let frame_on_lines = sent_lines(&frame_on_transport);

            let (burn_ctx, burn_transport) = make_context();
            start_job_with_options_confirming_advisories(
                &burn_ctx,
                &planning::SessionJobOptions::default(),
                true,
            )
            .unwrap();
            finish_recorded_job(&burn_ctx, &burn_transport);
            let burn_lines = sent_lines(&burn_transport);

            for (x, y) in [
                (base.0, base.2),
                (base.0, base.3),
                (base.1, base.2),
                (base.1, base.3),
            ] {
                assert!(
                    contains_xy(&frame_off_lines, x + off_frame_dx, y + off_frame_dy),
                    "laser-off pointer frame missed ({:.3},{:.3}) for {start_from:?}: {frame_off_lines:?}",
                    x + off_frame_dx,
                    y + off_frame_dy
                );
                assert!(
                    contains_xy(&frame_on_lines, x + beam_dx, y + beam_dy),
                    "laser-on beam frame missed ({:.3},{:.3}) for {start_from:?}: {frame_on_lines:?}",
                    x + beam_dx,
                    y + beam_dy
                );
                assert!(
                    contains_xy(&burn_lines, x + beam_dx, y + beam_dy),
                    "burn missed ({:.3},{:.3}) for {start_from:?}: {burn_lines:?}",
                    x + beam_dx,
                    y + beam_dy
                );
            }

            // Relative modes must return to the unshifted pointer position (80.707, 49.646)
            // after both framing modes and after burning.
            if start_from != StartFromMode::AbsoluteCoords {
                for lines in [&frame_off_lines, &frame_on_lines, &burn_lines] {
                    let last_move = lines
                        .iter()
                        .rev()
                        .find(|line| line.contains(" X") && line.contains(" Y"))
                        .unwrap();
                    assert!(
                        contains_xy(std::slice::from_ref(last_move), 80.707, 49.646),
                        "expected return to unshifted pointer position for {start_from:?}: {last_move}"
                    );
                }
            }
        }
    }

    #[test]
    fn rotated_frame_and_burn_bounds_match_across_coordinate_modes() {
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.000,80.000,0.000|WCO:70.000,60.000,0.000|FS:0,0>";
        let motion_bounds = |lines: &[String]| {
            lines
                .iter()
                .filter_map(|line| {
                    let x = line
                        .split_whitespace()
                        .find_map(|word| word.strip_prefix('X')?.parse::<f64>().ok())?;
                    let y = line
                        .split_whitespace()
                        .find_map(|word| word.strip_prefix('Y')?.parse::<f64>().ok())?;
                    let point = Point2D::new(x, y);
                    Some(Bounds::new(point, point))
                })
                .reduce(|acc, bounds| acc.union(&bounds))
                .expect("job must emit motion")
        };
        for angle in [-90.0_f64, -30.0, 0.0, 30.0, 90.0, 180.0] {
            for origin in [
                beambench_core::WorkspaceOrigin::TopLeft,
                beambench_core::WorkspaceOrigin::BottomLeft,
            ] {
                for start_from in [
                    StartFromMode::AbsoluteCoords,
                    StartFromMode::CurrentPosition,
                    StartFromMode::UserOrigin,
                ] {
                    let make_context = || {
                        let profile = MachineProfile {
                            bed_width_mm: 300.0,
                            bed_height_mm: 300.0,
                            ..Default::default()
                        };
                        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
                        transport
                            .lock()
                            .unwrap()
                            .status_on_query
                            .push_back(status.to_string());
                        ctx.machine_coordinates_valid.store(true, Ordering::Release);
                        let mut project = relative_frame_project(start_from);
                        project.workspace.origin = origin;
                        // Compare artwork motion, excluding the optional
                        // laser-off return to the machine origin.
                        project.optimization.finish_position =
                            beambench_core::FinishPosition::DontMove;
                        project.objects[0].bounds =
                            Bounds::new(Point2D::new(140.0, 160.0), Point2D::new(160.0, 170.0));
                        project.objects[0].transform =
                            beambench_common::Transform2D::rotate(angle.to_radians());
                        *ctx.project.lock().unwrap() = Some(project);
                        (ctx, transport)
                    };
                    let (frame_ctx, frame_transport) = make_context();
                    frame_job(&frame_ctx, "rectangular", &[], false, None).unwrap();
                    finish_recorded_job(&frame_ctx, &frame_transport);
                    let (burn_ctx, burn_transport) = make_context();
                    start_job_with_options_confirming_advisories(
                        &burn_ctx,
                        &planning::SessionJobOptions::default(),
                        true,
                    )
                    .unwrap();
                    finish_recorded_job(&burn_ctx, &burn_transport);
                    let frame = motion_bounds(&sent_lines(&frame_transport));
                    let burn = motion_bounds(&sent_lines(&burn_transport));
                    for (actual, expected) in [
                        (frame.min.x, burn.min.x),
                        (frame.max.x, burn.max.x),
                        (frame.min.y, burn.min.y),
                        (frame.max.y, burn.max.y),
                    ] {
                        assert!(
                            (actual - expected).abs() < 0.002,
                            "angle={angle}, {origin:?}, {start_from:?}: frame {frame:?}, burn {burn:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn unhomed_current_position_frame_preserves_all_nine_job_origins() {
        use beambench_common::AnchorPoint;

        let origins = [
            (AnchorPoint::TopLeft, 0.0, 1.0),
            (AnchorPoint::TopCenter, 0.5, 1.0),
            (AnchorPoint::TopRight, 1.0, 1.0),
            (AnchorPoint::CenterLeft, 0.0, 0.5),
            (AnchorPoint::Center, 0.5, 0.5),
            (AnchorPoint::CenterRight, 1.0, 0.5),
            (AnchorPoint::BottomLeft, 0.0, 0.0),
            (AnchorPoint::BottomCenter, 0.5, 0.0),
            (AnchorPoint::BottomRight, 1.0, 0.0),
        ];
        for target in [(0.0, 0.0), (80.0, 60.0), (-20.0, -30.0)] {
            for (origin, fx, fy) in origins {
                for mode in ["rectangular", "rubber_band"] {
                    let profile = MachineProfile {
                        bed_width_mm: 400.0,
                        bed_height_mm: 400.0,
                        homing_enabled: false,
                        home_on_connect: false,
                        ..MachineProfile::default()
                    };
                    let status = format!(
                        "<Idle|MPos:{:.3},{:.3},0|WCO:70,60,0|FS:0,0>",
                        target.0 + 70.0,
                        target.1 + 60.0,
                    );
                    let (ctx, transport) = ready_grbl_context_with_status(profile, &status);
                    transport
                        .lock()
                        .unwrap()
                        .rx
                        .extend(["$21=0".into(), "$22=0".into()]);
                    transport.lock().unwrap().status_on_query.push_back(status);
                    let mut project = frame_project();
                    project.workspace = Workspace {
                        bed_width_mm: 400.0,
                        bed_height_mm: 400.0,
                        origin: beambench_core::WorkspaceOrigin::BottomLeft,
                    };
                    project.start_from = StartFromMode::CurrentPosition;
                    project.job_origin = origin;
                    project.objects[0].bounds =
                        Bounds::new(Point2D::new(80.0, 90.0), Point2D::new(100.0, 100.0));
                    project.objects[0].data = ObjectData::Shape {
                        kind: ShapeKind::Rectangle,
                        width: 20.0,
                        height: 10.0,
                        corner_radius: 0.0,
                    };
                    *ctx.project.lock().unwrap() = Some(project);

                    frame_job(&ctx, mode, &[], false, Some(1000.0)).unwrap();
                    finish_recorded_job(&ctx, &transport);
                    let lines = sent_lines(&transport);
                    let min_x = target.0 - fx * 20.0;
                    let min_y = target.1 - fy * 10.0;
                    for (x, y) in [
                        (min_x, min_y),
                        (min_x + 20.0, min_y),
                        (min_x + 20.0, min_y + 10.0),
                        (min_x, min_y + 10.0),
                    ] {
                        assert!(
                            contains_xy(&lines, x, y),
                            "{mode}/{origin:?}/{target:?}: {lines:?}"
                        );
                    }
                    for line in lines
                        .iter()
                        .filter(|line| line.contains(" X") && line.contains(" Y"))
                    {
                        let coord = |axis: char| {
                            line.split_whitespace()
                                .find_map(|word| word.strip_prefix(axis)?.parse::<f64>().ok())
                                .unwrap()
                        };
                        let (x, y) = (coord('X'), coord('Y'));
                        let on_boundary = x >= min_x - 0.002
                            && x <= min_x + 20.002
                            && y >= min_y - 0.002
                            && y <= min_y + 10.002
                            && ((x - min_x).abs() < 0.002
                                || (x - min_x - 20.0).abs() < 0.002
                                || (y - min_y).abs() < 0.002
                                || (y - min_y - 10.0).abs() < 0.002);
                        assert!(
                            on_boundary
                                || (x - target.0).abs() < 0.002 && (y - target.1).abs() < 0.002,
                            "unexpected frame move for {mode}/{origin:?}/{target:?}: {line}"
                        );
                    }
                    assert!(lines.iter().all(|line| !line.contains("$H")
                        && !line.contains("G53")
                        && !line.starts_with("M3")
                        && !line.starts_with("M4")));
                    let final_move = lines
                        .iter()
                        .rev()
                        .find(|line| line.contains(" X") && line.contains(" Y"))
                        .unwrap();
                    assert!(contains_xy(
                        std::slice::from_ref(final_move),
                        target.0,
                        target.1
                    ));
                    assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
                }
            }
        }
    }

    #[test]
    fn current_position_frame_accepts_safe_placement_before_and_after_homing() {
        for coordinates_trusted in [false, true] {
            let profile = MachineProfile {
                bed_width_mm: 300.0,
                bed_height_mm: 300.0,
                ..MachineProfile::default()
            };
            let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.000,80.000,0.000|WCO:70.000,60.000,0.000|FS:0,0>";
            let (ctx, transport) = ready_grbl_context_with_status(profile, status);
            transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back(status.to_string());
            ctx.machine_coordinates_valid
                .store(coordinates_trusted, Ordering::Release);
            *ctx.project.lock().unwrap() =
                Some(relative_frame_project(StartFromMode::CurrentPosition));

            frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        }
    }

    #[test]
    fn homed_frame_validates_offset_work_position_in_machine_coordinates() {
        let profile = MachineProfile {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let status = "<Idle|MPos:150.000,140.000,0.000|WPos:80.707,49.646,0.000|WCO:69.293,90.354,0.000|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back(status.to_string());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        *ctx.project.lock().unwrap() = Some(relative_frame_project(StartFromMode::CurrentPosition));

        frame_job(&ctx, "rectangular", &[], false, None).unwrap();
    }

    #[test]
    fn homed_frame_still_rejects_a_real_machine_edge_violation() {
        let profile = MachineProfile {
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let status = "<Idle|MPos:50.000,50.000,0.000|WPos:80.000,80.000,0.000|WCO:-30.000,-30.000,0.000|FS:0,0>";
        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back(status.to_string());
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        *ctx.project.lock().unwrap() = Some(relative_frame_project(StartFromMode::CurrentPosition));

        let error = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();
        let violation = &error.details.as_ref().unwrap()["violation"];

        assert_eq!(violation["axis"], "y");
        assert_eq!(violation["boundary"], "min");
        assert!((violation["amount_mm"].as_f64().unwrap() - 8.812).abs() < 0.01);
        assert!(error.message.contains("bottom edge"));
    }

    #[test]
    fn user_origin_frame_accepts_safe_placement_before_and_after_homing() {
        for coordinates_trusted in [false, true] {
            let profile = MachineProfile {
                bed_width_mm: 300.0,
                bed_height_mm: 300.0,
                ..MachineProfile::default()
            };
            let (ctx, _transport) = ready_grbl_context(profile);
            ctx.machine_coordinates_valid
                .store(coordinates_trusted, Ordering::Release);
            *ctx.project.lock().unwrap() = Some(relative_frame_project(StartFromMode::UserOrigin));

            frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        }
    }

    #[test]
    fn frame_job_rejects_planned_motion_outside_workspace_before_streaming() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut project = frame_project();
        project.objects[0].bounds =
            Bounds::new(Point2D::new(-20.0, 0.0), Point2D::new(-10.0, 10.0));
        *ctx.project.lock().unwrap() = Some(project);

        let error = frame_job(&ctx, "rectangular", &[], true, None).unwrap_err();

        assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidState);
        assert_eq!(
            error
                .details
                .as_ref()
                .and_then(|details| details.get("kind")),
            Some(&json!("bounds_exceeded"))
        );
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            !sent_lines(&transport)
                .iter()
                .any(|line| line.starts_with("G0") || line.starts_with("G1")),
            "out-of-bounds framing must not stream motion commands"
        );
    }

    #[test]
    fn frame_job_rejects_motion_inside_project_but_outside_active_machine_profile() {
        let profile = MachineProfile {
            name: "ACMER S2".to_string(),
            bed_width_mm: 300.0,
            bed_height_mm: 300.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        let mut project = frame_project();
        project.workspace = Workspace {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            origin: beambench_core::WorkspaceOrigin::BottomLeft,
        };
        project.objects[0].bounds =
            Bounds::new(Point2D::new(305.0, 20.0), Point2D::new(315.0, 30.0));
        *ctx.project.lock().unwrap() = Some(project);

        let error = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();

        assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidState);
        assert_eq!(
            error
                .details
                .as_ref()
                .and_then(|details| details.get("kind")),
            Some(&json!("machine_bounds_exceeded"))
        );
        assert!(error.message.contains("ACMER S2"));
        assert!(error.message.contains("300 × 300 mm"));
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            !sent_lines(&transport)
                .iter()
                .any(|line| line.starts_with("G0") || line.starts_with("G1")),
            "motion outside the active machine profile must not stream"
        );
    }

    #[test]
    fn rotary_frame_starts_at_the_head_when_the_project_uses_user_origin() {
        // Feedback 103: with Rotary Mode on and the project set to User
        // Origin, every Frame was refused and the user had no way forward.
        let profile = MachineProfile {
            rotary_enabled: true,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        transport
            .lock()
            .unwrap()
            .status_on_query
            .push_back("<Idle|MPos:140.000,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>".into());
        let mut project = frame_project();
        project.start_from = StartFromMode::UserOrigin;
        project.user_origin = Some((140.0, 0.0));
        *ctx.project.lock().unwrap() = Some(project);

        frame_job(&ctx, "rectangular", &[], false, None).unwrap();

        // The project keeps its own choice for when rotary is switched off.
        assert_eq!(
            ctx.project.lock().unwrap().as_ref().unwrap().start_from,
            StartFromMode::UserOrigin
        );
    }

    const ROTARY_TEST_DIAMETER_MM: f64 = 16.0;

    /// Rotary artwork of the given height around a 16 mm object (50.265 mm
    /// around, shown to the user as 50.27), on an unhomed controller.
    fn rotary_wrap_context(
        artwork_height_mm: f64,
        project_bed_height_mm: f64,
    ) -> Arc<ServiceContext> {
        let status = "<Idle|MPos:19.000,-40.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>";
        let profile = MachineProfile {
            rotary_enabled: true,
            rotary_object_diameter_mm: ROTARY_TEST_DIAMETER_MM,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context_with_status(profile, status);
        for _ in 0..6 {
            transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back(status.to_string());
        }
        let mut project = relative_frame_project(StartFromMode::AbsoluteCoords);
        project.workspace.bed_width_mm = 400.0;
        project.workspace.bed_height_mm = project_bed_height_mm;
        project.objects[0].bounds = Bounds::new(
            Point2D::new(100.0, 0.0),
            Point2D::new(208.0, artwork_height_mm),
        );
        project.objects[0].data = ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 108.0,
            height: artwork_height_mm,
            corner_radius: 0.0,
        };
        *ctx.project.lock().unwrap() = Some(project);
        ctx
    }

    fn failed_size_checks(ctx: &ServiceContext) -> Vec<String> {
        run_preflight_check(ctx)
            .unwrap()
            .checks
            .into_iter()
            .filter(|check| !check.passed && matches!(check.category.as_str(), "plan" | "bounds"))
            .map(|check| check.message)
            .collect()
    }

    // Feedback 139: artwork drawn to the circumference the app shows (rounded
    // to 0.01 mm) was refused for being 0.005 mm too tall. The canvas can be
    // the flat bed or, once it follows the profile, the circumference itself.
    fn rotary_canvas_heights() -> [f64; 2] {
        [400.0, std::f64::consts::PI * ROTARY_TEST_DIAMETER_MM]
    }

    #[test]
    fn rotary_frame_accepts_artwork_that_wraps_exactly_once() {
        for canvas in rotary_canvas_heights() {
            let ctx = rotary_wrap_context(50.27, canvas);
            if let Err(error) = frame_job(&ctx, "rectangular", &[], false, None) {
                panic!("canvas {canvas}: {}", error.message);
            }
        }
    }

    #[test]
    fn rotary_start_accepts_artwork_that_wraps_exactly_once() {
        for canvas in rotary_canvas_heights() {
            let ctx = rotary_wrap_context(50.27, canvas);
            assert_eq!(
                failed_size_checks(&ctx),
                Vec::<String>::new(),
                "canvas {canvas}"
            );
        }
    }

    #[test]
    fn rotary_frame_and_start_still_refuse_artwork_larger_than_one_wrap() {
        for canvas in rotary_canvas_heights() {
            let ctx = rotary_wrap_context(51.5, canvas);
            assert!(!failed_size_checks(&ctx).is_empty(), "canvas {canvas}");
            let error = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();
            assert!(
                error.message.contains("larger than"),
                "canvas {canvas}: {}",
                error.message
            );
        }
    }

    #[test]
    fn traced_frame_is_refused_on_a_moving_head_laser_before_anything_is_sent() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        *ctx.project.lock().unwrap() = Some(frame_project());

        let error = frame_job(&ctx, "contour", &[], false, None).unwrap_err();

        assert!(
            error.message.contains("[frame_trace_galvo_only]"),
            "{}",
            error.message
        );
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            sent_lines(&transport)
                .iter()
                .all(|line| !line.contains('X'))
        );
    }

    #[test]
    fn frame_job_rejects_rotary_mode_for_non_grbl_sessions() {
        let profile = MachineProfile {
            rotary_enabled: true,
            ..MachineProfile::default()
        };
        let project_workspace = workspace_from_profile(&profile);
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let mut project = frame_project();
        project.workspace = project_workspace;
        *ctx.project.lock().unwrap() = Some(project);
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Dsp(DspSession::connect(
            ControllerModel::Ruida,
            "mock".to_string(),
        )));

        let error = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();

        assert_eq!(error.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(
            error.message.contains("only for GRBL-family"),
            "{}",
            error.message
        );
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn frame_job_honors_profile_gcode_config() {
        // Constant-power profile with a non-default S scale: laser-on framing
        // must emit M3 (not M4) and never exceed the profile's s_value_max.
        let profile = MachineProfile {
            use_constant_power: true,
            s_value_max: 255,
            laser_on_when_framing: true,
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        *ctx.project.lock().unwrap() = Some(frame_project());

        frame_job(&ctx, "rectangular", &[], false, None).unwrap();

        let lines = sent_lines(&transport);
        assert!(
            lines.iter().any(|line| line.starts_with("M3")),
            "constant-power profile should frame with M3, got: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.starts_with("M4")),
            "constant-power profile must not emit M4: {lines:?}"
        );
        for line in &lines {
            if let Some(idx) = line.find('S') {
                let s_val: u32 = line[idx + 1..]
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                assert!(
                    s_val <= 255,
                    "S value must respect profile s_value_max=255, got line: {line}"
                );
            }
        }
    }

    fn fire_profile() -> MachineProfile {
        MachineProfile {
            enable_laser_fire_button: true,
            default_fire_power_percent: 1.0,
            s_value_max: 1000,
            ..MachineProfile::default()
        }
    }

    #[test]
    fn failed_fire_and_stop_block_motion_until_deadman_retry_succeeds() {
        let (ctx, transport) = ready_grbl_context(fire_profile());
        {
            let mut state = transport.lock().unwrap();
            state.fail_line_writes = 1;
            state.fail_m5_writes = 100;
        }
        let error = laser_fire_start(Arc::clone(&ctx), None).unwrap_err();
        assert!(error.message.contains("emergency_stop_unconfirmed"));
        assert!(
            ctx.active_laser_fire
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .stop_requested
        );
        let error = move_laser_to(
            &ctx,
            MoveLaserInput {
                x: 100.0,
                y: 20.0,
                z: None,
                feed_rate: 1000.0,
            },
        )
        .unwrap_err();
        assert!(error.message.contains("test fire"));
        assert!(laser_fire_start(Arc::clone(&ctx), None).is_err());
        assert!(
            !sent_lines(&transport)
                .iter()
                .any(|line| line.starts_with("G1"))
        );
        transport.lock().unwrap().fail_m5_writes = 0;
        assert!(wait_for_sent_line_count(
            &transport,
            "M5",
            2,
            Duration::from_secs(2)
        ));
        let deadline = Instant::now() + Duration::from_secs(2);
        while ctx.active_laser_fire.lock().unwrap().is_some() {
            assert!(
                Instant::now() < deadline,
                "stop responsibility was not cleared"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn fire_start_waits_until_go_dispatch_finishes() {
        let (ctx, transport) = ready_grbl_context(fire_profile());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        transport.lock().unwrap().motion_write_gate = Some((entered_tx, release_rx));
        let moving = Arc::clone(&ctx);
        let motion = std::thread::spawn(move || {
            move_laser_to(
                &moving,
                MoveLaserInput {
                    x: 100.0,
                    y: 20.0,
                    z: None,
                    feed_rate: 1000.0,
                },
            )
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            ctx.active_laser_fire.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        let firing = Arc::clone(&ctx);
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let fire = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            done_tx.send(laser_fire_start(firing, None)).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(done_rx.recv_timeout(Duration::from_millis(50)).is_err());
        release_tx.send(()).unwrap();
        motion.join().unwrap().unwrap();
        let result = done_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        fire.join().unwrap();
        assert_eq!(
            sent_lines(&transport),
            vec!["G1 X100.000 Y20.000 F1000", "M3 S10"]
        );
        laser_fire_stop(&ctx, &result.token).unwrap();
    }

    #[test]
    fn marlin_failed_automatic_halt_is_reported_and_can_be_retried() {
        use beambench_common::controller_choice::{
            ControllerChoiceSource, ResolvedControllerChoice,
        };
        let transport = Arc::new(Mutex::new(RecordingTransportState {
            rx: VecDeque::from([
                "FIRMWARE_NAME:Marlin 2.1.3 SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Laser Cutter".into(),
                "Cap:EMERGENCY_PARSER:1".into(), "ok".into(),
            ]),
            ..RecordingTransportState::default()
        }));
        let mut serial = MarlinSerialSession::new(
            Box::new(RecordingTransport::new(Arc::clone(&transport))),
            MarlinSerialSessionConfig {
                identity_timeout: Duration::from_millis(200),
                poll_interval: Duration::ZERO,
                ..MarlinSerialSessionConfig::default()
            },
        );
        serial.connect().unwrap();
        serial.probe_identity().unwrap();
        serial.activate().unwrap();
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
            driver: ControllerDriverId::Marlin,
            source: ControllerChoiceSource::KnownDriverSelection,
            detected_identity: None,
            requires_experimental_mode: true,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };
        let mut session = MarlinRuntimeSession::from_choice(serial, &choice);
        let job = MarlinRuntimeJob::start_with_duration(
            vec!["G1 X10 F1000".into(), "M5".into(), "M400".into()],
            &mut session,
            None,
        )
        .unwrap();
        let ctx = ServiceContext::new();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Marlin(session));
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Marlin(job));
        let mut events = ctx.events.subscribe();
        {
            let mut state = transport.lock().unwrap();
            state.fail_reads = 1;
            state.fail_line_after = Some(1); // G1 succeeds, emergency M112 fails.
        }
        let progress = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress.state, JobState::Failed);
        let message = progress.error_message.unwrap();
        assert!(message.contains("injected read failure"), "{message}");
        assert!(message.contains("emergency_stop_unconfirmed"), "{message}");
        assert!(message.contains("M112 failed"), "{message}");
        assert!(message.contains("physical emergency stop"), "{message}");
        let mut reported = false;
        while let Ok(raw) = events.try_recv() {
            reported |= raw.contains("emergency_stop_unconfirmed");
        }
        assert!(reported, "job progress must report the failed halt");
        assert!(ctx.session.lock().unwrap().is_some());
        emergency_stop(&ctx).unwrap();
        assert_eq!(
            sent_lines(&transport)
                .iter()
                .filter(|line| *line == "M112")
                .count(),
            2
        );
    }

    #[test]
    fn a_failed_fire_start_turns_the_laser_back_off() {
        let (ctx, transport) = ready_grbl_context(fire_profile());
        // The M3 line is written, then the write reports failure (as a flush
        // timeout after delivery would): the laser may be on.
        transport.lock().unwrap().fail_line_writes = 1;
        assert!(laser_fire_start(Arc::clone(&ctx), None).is_err());
        let lines = sent_lines(&transport);
        assert_eq!(lines.last().map(String::as_str), Some("M5"), "{lines:?}");
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
    }

    #[test]
    fn disconnect_resets_when_the_fire_stop_fails() {
        let (ctx, transport) = ready_grbl_context(fire_profile());
        laser_fire_start(Arc::clone(&ctx), None).unwrap();
        {
            let mut state = transport.lock().unwrap();
            state.fail_m5_writes = 100;
            state
                .status_on_query
                .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        }
        disconnect_machine(&ctx).unwrap();
        assert_eq!(
            sent_soft_resets(&transport),
            1,
            "a failed M5 must fall back to a reset"
        );
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
        assert!(ctx.session.lock().unwrap().is_none());
    }

    #[test]
    fn motion_is_refused_while_test_fire_is_active() {
        let (ctx, transport) = ready_grbl_context(fire_profile());
        laser_fire_start(Arc::clone(&ctx), None).unwrap();
        let before = sent_lines(&transport).len();
        let move_input = MoveLaserInput {
            x: 10.0,
            y: 10.0,
            z: None,
            feed_rate: 1000.0,
        };
        for result in [
            move_laser_to(&ctx, move_input.clone()),
            move_laser_to_machine(&ctx, move_input.clone()),
            jog(
                &ctx,
                JogMachineInput {
                    x_mm: 5.0,
                    y_mm: 0.0,
                    z_mm: None,
                    feed_rate: 1000.0,
                    continuous: false,
                },
            ),
            home(&ctx),
        ] {
            let error = result.unwrap_err();
            assert!(error.message.contains("test fire"), "{error}");
        }
        assert_eq!(
            sent_lines(&transport).len(),
            before,
            "no motion while firing"
        );
    }

    #[test]
    fn manual_fire_requires_visible_source_acknowledgement_before_power() {
        let source = beambench_core::GcodeLaserSource {
            id: "blue".into(),
            name: "blue".into(),
            wavelength_nm: 450,
            kind: beambench_core::GcodeSourceKind::Diode,
            select_gcode: "M3010".into(),
            visible_for_framing: true,
            power_scale_max: Some(255),
        };
        let other = beambench_core::GcodeLaserSource {
            id: "ir".into(),
            visible_for_framing: false,
            select_gcode: "M3011".into(),
            ..source.clone()
        };
        let profile = MachineProfile {
            enable_laser_fire_button: true,
            gcode_sources: vec![other, source],
            ..Default::default()
        };
        for interruption in ["ALARM:1", "Grbl 1.1h ['$' for help]"] {
            let (ctx, wire) = ready_grbl_context(profile.clone());
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            wire.lock().unwrap().source_replies = ["ok".into(), interruption.into()].into();
            assert!(laser_fire_start(ctx.clone(), Some(2.)).is_err());
            assert_eq!(sent_lines(&wire), vec!["M5", "M3010"]);
            assert!(
                !ctx.machine_coordinates_valid.load(Ordering::Acquire),
                "{interruption}"
            );
        }
        let (ctx, wire) = ready_grbl_context(profile);
        assert!(laser_fire_start(ctx.clone(), Some(2.)).is_err());
        assert_eq!(sent_lines(&wire), vec!["M5"]);
        wire.lock().unwrap().source_replies = ["ok".into(), "ok".into()].into();
        let fire = laser_fire_start(ctx.clone(), Some(2.)).unwrap();
        assert_eq!(sent_lines(&wire), vec!["M5", "M5", "M3010", "M3 S5"]);
        laser_fire_stop(&ctx, &fire.token).unwrap();
    }
    #[test]
    fn laser_fire_scales_percent_and_stops_on_frontend_release() {
        let profile = MachineProfile {
            enable_laser_fire_button: true,
            default_fire_power_percent: 1.0,
            s_value_max: 1000,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);

        let result = laser_fire_start(Arc::clone(&ctx), None).unwrap();
        assert_eq!(result.power_percent, 1.0);
        assert_eq!(result.s_value, 10);
        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("M3 S10")
        );

        assert!(gcode_rotary_test_turn(&ctx, 1, None, Some(50.), None).is_err());
        laser_fire_keepalive(&ctx, &result.token).unwrap();
        laser_fire_stop(&ctx, &result.token).unwrap();

        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("M5")
        );
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
    }

    #[test]
    fn expired_manual_fire_cannot_be_renewed_before_the_deadman_tick() {
        let (ctx, transport) = ready_grbl_context(MachineProfile {
            enable_laser_fire_button: true,
            default_fire_power_percent: 1.,
            ..Default::default()
        });
        let previous = ctx.fire_stop_generation.fetch_add(1, Ordering::AcqRel);
        assert!(laser_fire_start_if_current(Arc::clone(&ctx), None, previous).is_err());
        assert!(
            !sent_lines(&transport)
                .iter()
                .any(|line| line.starts_with("M3"))
        );
        let fire = laser_fire_start(Arc::clone(&ctx), None).unwrap();
        ctx.active_laser_fire
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .expires_at = Instant::now();
        assert!(laser_fire_keepalive(&ctx, &fire.token).is_err());
        assert_eq!(
            sent_lines(&transport).last().map(String::as_str),
            Some("M5")
        );
    }

    #[test]
    fn laser_fire_deadman_stops_after_missed_keepalive() {
        let profile = MachineProfile {
            enable_laser_fire_button: true,
            default_fire_power_percent: 1.0,
            s_value_max: 1000,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);

        laser_fire_start(Arc::clone(&ctx), None).unwrap();

        assert!(
            wait_for_sent_line(&transport, "M5", Duration::from_secs(2)),
            "deadman should emit M5 after the keepalive window expires"
        );
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
    }

    #[test]
    fn fire_stop_retains_ownership_until_the_off_write_completes() {
        let (ctx, transport) = ready_grbl_context(fire_profile());
        let fire = laser_fire_start(Arc::clone(&ctx), None).unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        transport.lock().unwrap().motion_write_gate = Some((entered_tx, release_rx));
        let worker = Arc::clone(&ctx);
        let first_token = fire.token.clone();
        let release = std::thread::spawn(move || laser_fire_stop(&worker, &first_token));
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let busy = matches!(
            ctx.active_laser_fire.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        );
        release_tx.send(()).unwrap();
        release.join().unwrap().unwrap();
        assert!(busy, "another stop must not enter during the off write");
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
        let next = laser_fire_start(Arc::clone(&ctx), None).unwrap();
        assert!(laser_fire_stop(&ctx, &fire.token).is_err());
        assert_eq!(sent_lines(&transport), vec!["M3 S10", "M5", "M3 S10"]);
        laser_fire_keepalive(&ctx, &next.token).unwrap();
        laser_fire_stop(&ctx, &next.token).unwrap();
    }

    #[test]
    fn laser_fire_deadman_retries_after_failed_m5() {
        let profile = MachineProfile {
            enable_laser_fire_button: true,
            default_fire_power_percent: 1.0,
            s_value_max: 1000,
            ..MachineProfile::default()
        };
        let (ctx, transport) = ready_grbl_context(profile);
        // Keep the transport failing until the test observes retained
        // responsibility. The worker may retry before this thread resumes.
        transport.lock().unwrap().fail_m5_writes = usize::MAX;
        let result = laser_fire_start(Arc::clone(&ctx), None).unwrap();
        assert!(laser_fire_stop(&ctx, &result.token).is_err());
        assert!(
            ctx.active_laser_fire
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .stop_requested
        );
        let next_write = {
            let mut wire = transport.lock().unwrap();
            wire.fail_m5_writes = 0;
            wire.lines.iter().filter(|line| *line == "M5").count() + 1
        };
        assert!(
            wait_for_sent_line_count(&transport, "M5", next_write, Duration::from_secs(2)),
            "deadman should retry M5 after a failed frontend stop"
        );
        assert!(ctx.active_laser_fire.lock().unwrap().is_none());
    }

    #[test]
    fn runtime_state_degrades_gracefully_on_poisoned_job_mutex() {
        let ctx = ServiceContext::new();
        // Poison the job mutex by panicking inside a lock
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = ctx.job.lock().unwrap();
            panic!("intentional poison");
        }));
        // The job mutex is now poisoned — tick_job will fail.
        // runtime_state should still return Ok with job_progress: None
        // and job_tick_error populated so callers can distinguish the failure.
        let result = runtime_state(&ctx);
        assert!(
            result.is_ok(),
            "runtime_state should not propagate tick_job errors"
        );
        let state = result.unwrap();
        assert!(state.job_progress.is_none());
        assert!(
            state.job_tick_error.is_some(),
            "job_tick_error should surface the failure"
        );
        assert!(state.job_tick_error.as_ref().unwrap().contains("lock"));
        assert_eq!(state.session_state, SessionState::Disconnected);
    }

    #[test]
    fn grbl_settings_sync_updates_active_profile() {
        let _guard = PersistTestGuard::new();
        let mut settings = AppSettings::default();
        let mut profile = MachineProfile {
            name: "Bench Laser".to_string(),
            bed_width_mm: 200.0,
            bed_height_mm: 200.0,
            max_speed_mm_min: 3000.0,
            s_value_max: 500,
            homing_enabled: false,
            ..MachineProfile::default()
        };
        let profile_id = profile.id;
        settings.active_profile_id = Some(profile_id);
        settings.machine_profiles.push(profile.clone());
        let ctx = ServiceContext::with_settings(settings);
        let mut grbl = GrblSettings::new();
        grbl.set(130, 400.0);
        grbl.set(131, 410.0);
        grbl.set(110, 6000.0);
        grbl.set(111, 5000.0);
        grbl.set(120, 450.0);
        grbl.set(121, 400.0);
        grbl.set(30, 1000.0);
        grbl.set(22, 1.0);

        let sync = sync_active_profile_from_grbl_settings(&ctx, &grbl, Some(115200))
            .unwrap()
            .unwrap();
        let stored = ctx.settings.lock().unwrap();
        profile = stored.machine_profiles[0].clone();

        assert_eq!(sync.profile_id, profile_id);
        assert!(!sync.created_profile);
        assert_eq!(sync.bed_width_mm, Some(400.0));
        assert_eq!(sync.bed_height_mm, Some(410.0));
        assert_eq!(sync.max_speed_mm_min, Some(5000.0));
        assert_eq!(sync.acceleration_mm_s2, Some(400.0));
        assert_eq!(sync.s_value_max, Some(1000));
        assert_eq!(sync.homing_enabled, Some(true));
        assert_eq!(profile.bed_width_mm, 400.0);
        assert_eq!(profile.bed_height_mm, 410.0);
        assert_eq!(profile.max_speed_mm_min, 5000.0);
        assert_eq!(profile.acceleration_mm_s2, 400.0);
        assert_eq!(profile.s_value_max, 1000);
        assert!(profile.homing_enabled);
        assert_eq!(profile.default_baud_rate, 115200);
        assert_eq!(profile.preset_id, None);
        assert_eq!(profile.preset_version, None);
    }

    #[test]
    fn grbl_settings_sync_preserves_preset_metadata() {
        let _guard = PersistTestGuard::new();
        let mut settings = AppSettings::default();
        let profile = MachineProfile {
            preset_id: Some("sculpfun_s30_pro_max_20w".to_string()),
            preset_version: Some(1),
            bed_width_mm: 370.0,
            bed_height_mm: 360.0,
            ..MachineProfile::default()
        };
        let profile_id = profile.id;
        settings.active_profile_id = Some(profile_id);
        settings.machine_profiles.push(profile);
        let ctx = ServiceContext::with_settings(settings);
        let mut grbl = GrblSettings::new();
        grbl.set(130, 400.0);
        grbl.set(131, 410.0);
        grbl.set(110, 6000.0);
        grbl.set(111, 6000.0);

        let sync = sync_active_profile_from_grbl_settings(&ctx, &grbl, Some(115200))
            .unwrap()
            .unwrap();
        let stored = ctx.settings.lock().unwrap();
        let profile = &stored.machine_profiles[0];

        assert_eq!(sync.bed_width_mm, Some(370.0));
        assert_eq!(sync.bed_height_mm, Some(360.0));
        assert_eq!(
            profile.preset_id.as_deref(),
            Some("sculpfun_s30_pro_max_20w")
        );
        assert_eq!(profile.preset_version, Some(1));
        assert_eq!(profile.bed_width_mm, 370.0);
        assert_eq!(profile.bed_height_mm, 360.0);
        assert_eq!(profile.max_speed_mm_min, 6000.0);
    }

    #[test]
    fn grbl_settings_sync_replaces_generic_preset_workspace_defaults() {
        let _guard = PersistTestGuard::new();
        let mut settings = AppSettings::default();
        let profile = MachineProfile {
            preset_id: Some("generic_grbl_diode".to_string()),
            preset_version: Some(1),
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        settings.active_profile_id = Some(profile.id);
        settings.machine_profiles.push(profile);
        let ctx = ServiceContext::with_settings(settings);
        let mut grbl = GrblSettings::new();
        grbl.set(130, 300.0);
        grbl.set(131, 300.0);

        let sync = sync_active_profile_from_grbl_settings(&ctx, &grbl, Some(115200))
            .unwrap()
            .unwrap();
        let stored = ctx.settings.lock().unwrap();
        let profile = &stored.machine_profiles[0];

        assert_eq!(sync.bed_width_mm, Some(300.0));
        assert_eq!(sync.bed_height_mm, Some(300.0));
        assert_eq!(profile.bed_width_mm, 300.0);
        assert_eq!(profile.bed_height_mm, 300.0);
        assert_eq!(profile.preset_id.as_deref(), Some("generic_grbl_diode"));
    }

    #[test]
    fn grbl_settings_sync_updates_open_project_bound_to_profile_without_undo() {
        let _guard = PersistTestGuard::new();
        let mut settings = AppSettings::default();
        let profile = MachineProfile {
            name: "Bench Laser".to_string(),
            bed_width_mm: 400.0,
            bed_height_mm: 200.0,
            ..MachineProfile::default()
        };
        let profile_id = profile.id;
        settings.active_profile_id = Some(profile_id);
        settings.machine_profiles.push(profile.clone());
        let ctx = ServiceContext::with_settings(settings);
        let mut project = Project::new("bound");
        project.machine_profile_id = Some(profile_id);
        project.machine_profile_snapshot = Some(profile.snapshot());
        project.workspace = Workspace {
            bed_width_mm: 400.0,
            bed_height_mm: 200.0,
            origin: profile.origin,
        };
        *ctx.project.lock().unwrap() = Some(project);

        let mut grbl = GrblSettings::new();
        grbl.set(130, 400.0);
        grbl.set(131, 410.0);
        let sync = sync_active_profile_from_grbl_settings(&ctx, &grbl, Some(115200))
            .unwrap()
            .unwrap();
        let project = ctx.project.lock().unwrap().as_ref().unwrap().clone();

        assert!(sync.project_workspace_synced);
        assert_eq!(project.workspace.bed_width_mm, 400.0);
        assert_eq!(project.workspace.bed_height_mm, 410.0);
        assert_eq!(
            project.machine_profile_snapshot.unwrap().bed_height_mm,
            410.0
        );
        assert!(project.dirty);
        assert!(!ctx.undo_state().unwrap().can_undo);
    }

    #[test]
    fn grbl_settings_sync_creates_profile_when_none_exists() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let mut grbl = GrblSettings::new();
        grbl.set(130, 400.0);
        grbl.set(131, 410.0);

        let sync = sync_active_profile_from_grbl_settings(&ctx, &grbl, Some(115200))
            .unwrap()
            .unwrap();
        let stored = ctx.settings.lock().unwrap();

        assert!(sync.created_profile);
        assert_eq!(stored.machine_profiles.len(), 1);
        assert_eq!(
            stored.active_profile_id,
            Some(stored.machine_profiles[0].id)
        );
        assert_eq!(stored.machine_profiles[0].name, "GRBL Auto-Detected");
        assert_eq!(stored.machine_profiles[0].bed_width_mm, 400.0);
        assert_eq!(stored.machine_profiles[0].bed_height_mm, 410.0);
    }

    #[test]
    fn grbl_settings_sync_creates_active_profile_when_profiles_exist_but_none_active() {
        let _guard = PersistTestGuard::new();
        let existing_profile = MachineProfile {
            name: "Inactive".to_string(),
            bed_width_mm: 300.0,
            bed_height_mm: 200.0,
            ..MachineProfile::default()
        };
        let mut settings = AppSettings::default();
        settings.machine_profiles.push(existing_profile);
        let ctx = ServiceContext::with_settings(settings);
        let mut grbl = GrblSettings::new();
        grbl.set(130, 400.0);
        grbl.set(131, 410.0);

        let sync = sync_active_profile_from_grbl_settings(&ctx, &grbl, Some(115200))
            .unwrap()
            .unwrap();

        assert!(sync.created_profile);
        let stored = ctx.settings.lock().unwrap();
        assert_eq!(stored.machine_profiles.len(), 2);
        let active_id = stored
            .active_profile_id
            .expect("new profile should be active");
        let active = stored
            .machine_profiles
            .iter()
            .find(|profile| profile.id == active_id)
            .unwrap();
        assert_eq!(active.name, "GRBL Auto-Detected");
        assert_eq!(active.bed_width_mm, 400.0);
        assert_eq!(active.bed_height_mm, 410.0);
    }

    /// A connected GRBL laser that has reported 390 x 410 mm of travel.
    fn connected_grbl_with_reported_travel(
        profile: MachineProfile,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        let (ctx, transport) = ready_grbl_context(profile);
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["$130=390", "$131=410", "ok"].map(String::from));
        machine_status(&ctx).unwrap();
        (ctx, transport)
    }

    fn active_bed_size(ctx: &ServiceContext) -> Option<(String, f64, f64)> {
        let settings = ctx.settings.lock().unwrap();
        let id = settings.active_profile_id?;
        settings
            .machine_profiles
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| {
                (
                    profile.name.clone(),
                    profile.bed_width_mm,
                    profile.bed_height_mm,
                )
            })
    }

    #[test]
    fn deleting_the_active_profile_while_connected_keeps_the_reported_bed_size() {
        let _guard = PersistTestGuard::new();
        let profile = MachineProfile::default();
        let profile_id = profile.id;
        let (ctx, _transport) = connected_grbl_with_reported_travel(profile);

        crate::ops::profiles::delete_profile(&ctx, profile_id).unwrap();

        // Without a profile the bounds check would fall back to a 200 x 200 mm
        // placeholder and refuse artwork that fits the real machine.
        assert_eq!(
            active_bed_size(&ctx),
            Some(("GRBL Auto-Detected".to_string(), 390.0, 410.0))
        );
        let checked = active_profile(&ctx).unwrap();
        assert_eq!(checked.workspace_dimensions_mm(), (390.0, 410.0));
    }

    #[test]
    fn deactivating_the_profile_while_connected_keeps_the_reported_bed_size() {
        let _guard = PersistTestGuard::new();
        let (ctx, _transport) = connected_grbl_with_reported_travel(MachineProfile::default());

        crate::ops::profiles::set_active_profile(&ctx, None).unwrap();

        assert_eq!(
            active_bed_size(&ctx),
            Some(("GRBL Auto-Detected".to_string(), 390.0, 410.0))
        );
    }

    #[test]
    fn deleting_the_active_profile_without_a_connection_leaves_none_active() {
        let _guard = PersistTestGuard::new();
        let profile = MachineProfile::default();
        let profile_id = profile.id;
        let settings = AppSettings {
            active_profile_id: Some(profile_id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        crate::ops::profiles::delete_profile(&ctx, profile_id).unwrap();

        assert_eq!(active_bed_size(&ctx), None);
    }

    #[test]
    fn runtime_state_no_error_when_job_mutex_healthy() {
        let ctx = ServiceContext::new();
        let result = runtime_state(&ctx);
        assert!(result.is_ok());
        let state = result.unwrap();
        assert!(state.job_progress.is_none());
        assert!(
            state.job_tick_error.is_none(),
            "no error when mutex is healthy"
        );
    }

    #[test]
    fn machine_status_does_not_poll_job_acknowledgements_outside_streamer() {
        let ctx = ServiceContext::new();
        let state = Arc::new(Mutex::new(DelayedAckState {
            initial_responses: VecDeque::from(["Grbl 1.1h".to_string()]),
            ..DelayedAckState::default()
        }));
        let transport = DelayedAckTransport::new(Arc::clone(&state), 3);
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();

        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));

        machine_status(&ctx).unwrap();

        {
            let state = state.lock().unwrap();
            assert_eq!(state.read_calls_after_initial_responses, 2);
            assert!(!state.delayed_ok_sent);
        }
        let progress_after_status = ctx.job.lock().unwrap().as_ref().unwrap().progress();
        assert_eq!(progress_after_status.acknowledged_lines, 0);

        let progress_after_streamer_tick = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress_after_streamer_tick.acknowledged_lines, 1);
    }

    #[test]
    fn stale_idle_poll_leaves_acknowledgements_for_the_job_that_just_started() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        assert!(tick_job(&ctx).unwrap().is_none());

        // Start wins the session lock after the status caller saw no job.
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        let mut job_lock = ctx.job.lock().unwrap();
        let mut session_lock = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(grbl)) = session_lock.as_mut() else {
            panic!("expected GRBL session");
        };
        job.start(grbl).unwrap();
        *job_lock = Some(ActiveJobHandle::Grbl(job));
        transport.lock().unwrap().rx.push_back("ok".into());
        drop(session_lock);
        drop(job_lock);

        // The status caller now takes the session lock with its stale snapshot.
        refresh_idle_session_health(ctx.session.lock().unwrap().as_mut().unwrap()).unwrap();

        let progress = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress.acknowledged_lines, 1);
    }

    #[test]
    fn fatal_job_tick_error_drops_stale_session_after_clearing_job() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut session_lock = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = session_lock.as_mut().unwrap() else {
                panic!("expected GRBL session");
            };
            job.start(session).unwrap();
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        transport.lock().unwrap().fail_reads = 1;

        let err = tick_job(&ctx).unwrap_err();

        assert!(err.to_string().contains("injected read failure"));
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            ctx.session.lock().unwrap().is_none(),
            "fatal streaming errors should drop the stale machine session so the UI can reconnect"
        );
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
        assert_eq!(retained.reason, "fatal_tick_error");
        assert!(
            retained
                .error
                .as_deref()
                .is_some_and(|error| error.contains("injected read failure"))
        );
        let progress = retained.progress.unwrap();
        assert_eq!(progress.state, JobState::Failed);
        assert!(
            progress
                .error_message
                .unwrap()
                .contains("injected read failure")
        );
        assert_eq!(retained.session_state, Some(SessionState::Running));
        assert!(
            retained
                .job_console
                .iter()
                .any(|entry| entry.direction == ConsoleDirection::Sent),
            "fatal teardown should retain job-stream sent command evidence"
        );
    }

    #[test]
    fn initial_job_write_failure_releases_connection_for_retry() {
        for frame in [false, true] {
            for sent_before_failure in [0, 2] {
                let ctx = profile_switch_preflight_context(100.0);
                let state = Arc::new(Mutex::new(RecordingTransportState {
                    fail_line_after: Some(sent_before_failure),
                    ..Default::default()
                }));
                let connect = || {
                    state.lock().unwrap().rx.extend(
                        [
                            "Grbl 1.1h",
                            "$32=1",
                            "$22=1",
                            "<Idle|MPos:0,0,0|WCO:0,0,0|FS:0,0>",
                        ]
                        .map(str::to_owned),
                    );
                    let mut session =
                        GrblSession::new(Box::new(RecordingTransport::new(state.clone())));
                    session.connect().unwrap();
                    session.poll().unwrap();
                    session.mark_ready().unwrap();
                    *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
                };
                connect();
                let error = if frame {
                    frame_job(&ctx, "bounds", &[], false, None)
                } else {
                    start_job(&ctx)
                }
                .unwrap_err();
                assert!(
                    error.to_string().contains("injected OS write failure"),
                    "{error}"
                );
                assert!(ctx.job.lock().unwrap().is_none());
                assert!(
                    ctx.session.lock().unwrap().is_none(),
                    "initial write failure left a stale session"
                );
                assert!(!state.lock().unwrap().open);
                let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
                assert_eq!(retained.progress.unwrap().sent_lines, sent_before_failure);
                assert!(
                    retained
                        .error
                        .unwrap()
                        .contains("injected OS write failure")
                );
                // A fresh session can start a new job; the failed batch is not
                // silently resumed or replayed when the port becomes available.
                connect();
                assert!(ctx.job.lock().unwrap().is_none());
                assert_eq!(start_job(&ctx).unwrap().state, JobState::Running);
                cancel_job_for_cleanup(&ctx);
                disconnect_machine(&ctx).unwrap();
                assert!(!state.lock().unwrap().open);
            }
        }
    }

    #[test]
    fn denied_open_can_be_retried_without_sending_job_commands() {
        let state = Arc::new(Mutex::new(RecordingTransportState {
            fail_open_attempts: 2,
            fail_open_reason: Some("Acesso negado. (os error 5)"),
            ..Default::default()
        }));
        let mut session = GrblSession::new(Box::new(RecordingTransport::new(state.clone())));
        for _ in 0..2 {
            assert!(
                session
                    .connect()
                    .unwrap_err()
                    .to_string()
                    .contains("Acesso negado")
            );
            assert_eq!(session.session_state(), SessionState::Error);
            assert!(!state.lock().unwrap().open);
            assert!(state.lock().unwrap().lines.is_empty());
            assert!(state.lock().unwrap().bytes.is_empty());
        }
        session.connect().unwrap();
        assert_eq!(session.session_state(), SessionState::WaitingForBanner);
        let baseline = session.status_report_count();
        state
            .lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
        session.poll().unwrap();
        session
            .begin_validation_from_fresh_status(baseline)
            .unwrap();
        session.mark_ready().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);
        assert!(state.lock().unwrap().lines.is_empty());
        session.disconnect().unwrap();
        assert!(!state.lock().unwrap().open);
    }

    #[test]
    fn a_failed_automatic_stop_after_a_job_error_is_reported() {
        for stop_write_fails in [false, true] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            let mut job = JobController::prepare(
                &dummy_plan(),
                &GcodeConfig {
                    transfer_mode: beambench_core::TransferMode::Synchronous,
                    ..Default::default()
                },
            )
            .unwrap();
            {
                let mut session_lock = ctx.session.lock().unwrap();
                let MachineSessionHandle::Grbl(session) = session_lock.as_mut().unwrap() else {
                    panic!("expected GRBL session");
                };
                job.start(session).unwrap();
            }
            *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
            let mut events = ctx.events.subscribe();
            {
                let mut state = transport.lock().unwrap();
                state.rx.push_back("ok".into());
                state.fail_line_writes = 1;
                if stop_write_fails {
                    state.fail_byte_writes = 100;
                } else {
                    state
                        .status_on_query
                        .push_back("<Idle|MPos:0,0,0|FS:0,0>".into());
                }
            }
            assert!(tick_job(&ctx).is_err());
            let mut warning = None;
            while let Ok(raw) = events.try_recv() {
                let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
                if event["type"] == "machine.disconnected" {
                    warning = event["payload"]["stop_warning"].as_str().map(str::to_owned);
                }
            }
            if stop_write_fails {
                let warning = warning.expect("an unconfirmed automatic stop must be reported");
                assert!(
                    warning.contains("[emergency_stop_unconfirmed]"),
                    "{warning}"
                );
            } else {
                assert_eq!(warning, None);
            }
        }
    }

    #[test]
    fn job_write_failure_releases_session_and_retains_acknowledged_progress() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let config = GcodeConfig {
            transfer_mode: beambench_core::TransferMode::Synchronous,
            ..Default::default()
        };
        let mut job = JobController::prepare(&dummy_plan(), &config).unwrap();
        {
            let mut session_lock = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = session_lock.as_mut().unwrap() else {
                panic!("expected GRBL session");
            };
            job.start(session).unwrap();
        }
        assert_eq!(job.progress().sent_lines, 1);
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        {
            let mut state = transport.lock().unwrap();
            state.rx.push_back("ok".into());
            state.fail_line_writes = 1;
        }
        assert!(
            tick_job(&ctx)
                .unwrap_err()
                .to_string()
                .contains("injected OS write failure")
        );
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(!transport.lock().unwrap().open);
        let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
        assert_eq!(retained.reason, "fatal_tick_error");
        let progress = retained.progress.unwrap();
        assert_eq!(
            progress.sent_lines, 1,
            "failed write must not count as sent"
        );
        assert_eq!(progress.acknowledged_lines, 1);
        assert!(
            retained
                .error
                .unwrap()
                .contains("injected OS write failure")
        );
    }

    /// What the "machine disconnected" event told the user about the stop.
    /// The outer `None` means no such event was sent.
    pub(super) fn disconnect_stop_warning(
        events: &mut tokio::sync::broadcast::Receiver<String>,
    ) -> Option<Option<String>> {
        let mut warning = None;
        while let Ok(raw) = events.try_recv() {
            let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
            if event["type"] == "machine.disconnected" {
                warning = Some(event["payload"]["stop_warning"].as_str().map(str::to_owned));
            }
        }
        warning
    }

    fn pull_the_cable(transport: &Arc<Mutex<RecordingTransportState>>) {
        let mut state = transport.lock().unwrap();
        state.fail_byte_writes = 100;
        state.fail_line_writes = 100;
        state.fail_reads = 100;
    }

    #[test]
    fn a_cable_pulled_from_an_idle_machine_raises_no_stop_warning() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut events = ctx.events.subscribe();

        pull_the_cable(&transport);

        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        // The stop attempt failed too, but an idle machine has nothing to stop.
        assert_eq!(disconnect_stop_warning(&mut events), Some(None));
    }

    #[test]
    fn a_cable_pulled_while_the_machine_moves_without_a_job_reports_an_unconfirmed_stop() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        // Motion that is not a job of ours, such as a command typed in the console.
        let start = Instant::now();
        while machine_status(&ctx).unwrap().run_state != MachineRunState::Run {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "the machine never reported motion"
            );
            transport
                .lock()
                .unwrap()
                .status_on_query
                .push_back("<Run|MPos:1,0,0|FS:500,0>".into());
        }
        let mut events = ctx.events.subscribe();

        pull_the_cable(&transport);

        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        let warning = disconnect_stop_warning(&mut events)
            .flatten()
            .expect("an unconfirmed stop must be reported");
        assert!(
            warning.starts_with("[emergency_stop_unconfirmed]"),
            "{warning}"
        );
        assert!(
            warning.contains("connection was lost while the machine was working"),
            "{warning}"
        );
    }

    #[test]
    fn restart_followed_by_a_hard_limit_preserves_alarm_and_still_stops() {
        for first in ["Grbl 1.1h", "error:2"] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
            {
                let mut guard = ctx.session.lock().unwrap();
                let Some(MachineSessionHandle::Grbl(session)) = guard.as_mut() else {
                    unreachable!()
                };
                job.start(session).unwrap();
                // All commands are accepted, but the final travel is still
                // running when the restart and alarm arrive.
                while job.progress().acknowledged_lines < job.progress().total_lines {
                    let progress = job.progress();
                    assert!(progress.sent_lines > progress.acknowledged_lines);
                    let mut io = transport.lock().unwrap();
                    for _ in progress.acknowledged_lines..progress.sent_lines {
                        io.rx.push_back("ok".into());
                    }
                    io.rx.push_back("<Run|MPos:13,14,0|FS:1000,0>".into());
                    drop(io);
                    job.tick(session).unwrap();
                }
                assert_eq!(job.progress().state, JobState::Running);
            }
            *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
            transport.lock().unwrap().rx.extend(
                [
                    "<Run|MPos:0.300,0.325,0|FS:0,0>",
                    first,
                    "ok",
                    "ok",
                    "ALARM:1",
                ]
                .map(String::from),
            );
            let progress = tick_job(&ctx).unwrap().unwrap();
            assert_eq!(progress.state, JobState::Failed);
            let error = progress.error_message.as_deref().unwrap();
            if first.starts_with("Grbl") {
                assert_eq!(error, "GRBL alarm 1");
            } else {
                assert!(error.contains("error"), "{error}");
            }
            let retained = ctx.last_terminal_job.lock().unwrap();
            assert_eq!(retained.as_ref().unwrap().error.as_deref(), Some(error));
            assert!(ctx.session.lock().unwrap().is_none());
            assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
            assert!(sent_lines(&transport).iter().any(|line| line == "M5"));
        }
    }

    #[test]
    fn grbl_error_failed_job_drops_stale_running_session() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut session_lock = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = session_lock.as_mut().unwrap() else {
                panic!("expected GRBL session");
            };
            job.start(session).unwrap();
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("error:2".to_string());

        let progress = tick_job(&ctx).unwrap().unwrap();

        assert_eq!(progress.state, JobState::Failed);
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            ctx.session.lock().unwrap().is_none(),
            "controller errors should not leave the session stuck in Running after the job fails"
        );
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
        assert_eq!(retained.reason, "failed_while_session_active");
        assert_eq!(
            retained.progress.as_ref().map(|progress| progress.state),
            Some(JobState::Failed)
        );
        assert!(
            retained
                .error
                .as_deref()
                .is_some_and(|error| error.to_ascii_lowercase().contains("error"))
        );
    }

    fn assert_received_evidence_survives_read_failure(rejected: bool) {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut guard = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = guard.as_mut().unwrap() else {
                panic!("expected GRBL session");
            };
            job.start(session).unwrap();
        }
        let sent = job.progress().sent_lines;
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        {
            let mut state = transport.lock().unwrap();
            state
                .rx
                .extend(["ok", if rejected { "error:20" } else { "ok" }].map(str::to_owned));
            state.fail_reads = 1;
            state.fail_reads_after_rx = true;
        }
        let result = tick_job(&ctx);
        if rejected {
            assert_eq!(result.unwrap().unwrap().state, JobState::Failed);
        } else {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("injected read failure")
            );
        }
        let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
        let progress = retained.progress.as_ref().unwrap();
        assert_eq!(progress.sent_lines, sent);
        assert_eq!(progress.acknowledged_lines, if rejected { 1 } else { 2 });
        if rejected {
            assert!(
                retained
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("G-code line 2: G21")
            );
        }
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn received_rejection_is_retained_when_the_next_read_fails() {
        assert_received_evidence_survives_read_failure(true);
    }

    #[test]
    fn received_acknowledgements_survive_a_later_read_failure() {
        assert_received_evidence_survives_read_failure(false);
    }

    #[test]
    fn failed_pause_resets_even_if_session_already_reports_ready() {
        let (ctx, transport) = grbl_context_with_running_job();
        if let Some(MachineSessionHandle::Grbl(grbl)) = ctx.session.lock().unwrap().as_mut() {
            grbl.stop().unwrap();
        }
        assert!(pause_job(&ctx).is_err());
        assert_eq!(tick_job(&ctx).unwrap().unwrap().state, JobState::Failed);
        assert!(ctx.session.lock().unwrap().is_none());
        assert_eq!(sent_soft_resets(&transport), 1);
    }

    #[test]
    fn failed_pause_cannot_be_revived_by_a_late_hold() {
        let (ctx, transport) = grbl_context_with_running_job();
        transport.lock().unwrap().fail_byte_writes = 1;
        assert!(pause_job(&ctx).is_err());
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("<Hold:0|MPos:0,0,0|FS:0,0>".into());
        let progress = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress.state, JobState::Failed);
        assert!(progress.error_message.unwrap().contains("Pause failed"));
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(ctx.session.lock().unwrap().is_none());
        assert_eq!(sent_soft_resets(&transport), 1);
    }

    #[test]
    fn paused_job_failure_warns_if_the_reset_leaves_the_controller_held() {
        let (ctx, transport) = grbl_context_with_running_job();
        pause_job(&ctx).unwrap();
        let mut events = ctx.events.subscribe();
        {
            let mut state = transport.lock().unwrap();
            state.rx.push_back("error:20".into());
            state.status_on_query = VecDeque::from(["<Hold:0|MPos:0,0,0|FS:0,0>".into()]);
        }
        assert_eq!(tick_job(&ctx).unwrap().unwrap().state, JobState::Failed);
        assert!(ctx.session.lock().unwrap().is_none());
        assert!(
            disconnect_stop_warning(&mut events)
                .flatten()
                .unwrap()
                .contains("[emergency_stop_unconfirmed]")
        );
    }

    #[test]
    fn a_delayed_hold_before_the_banner_waits_for_reset_evidence() {
        let (ctx, transport) = grbl_context_with_running_job();
        let mut lock = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(grbl)) = lock.as_mut() else {
            unreachable!()
        };
        let baseline = grbl.status_report_count();
        grbl.soft_reset().unwrap();
        // The empty line ends the first poll, separating the two reads.
        transport.lock().unwrap().rx.extend([
            "<Hold:0|MPos:0,0,0|FS:0,0>".into(),
            String::new(),
            "Grbl 1.1h".into(),
        ]);
        confirm_grbl_reset(grbl, baseline).unwrap();
    }

    #[test]
    fn emergency_stop_during_failed_job_cleanup_rechecks_before_disconnect() {
        let (ctx, transport) = grbl_context_with_running_job();
        {
            let mut state = transport.lock().unwrap();
            state.rx.push_back("error:20".into());
            state.status_on_query.clear();
            state.banner_on_reopen = true;
        }
        std::thread::scope(|scope| {
            let tick = scope.spawn(|| tick_job(&ctx).unwrap().unwrap());
            let start = Instant::now();
            while sent_soft_resets(&transport) == 0 {
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(ctx.job.try_lock().unwrap().is_none());
            transport.lock().unwrap().fail_byte_writes = 1;
            emergency_stop(&ctx).unwrap();
            assert_eq!(tick.join().unwrap().state, JobState::Failed);
        });
        assert!(ctx.session.lock().unwrap().is_none());
        assert_eq!(transport.lock().unwrap().open_count, 2);
        assert!(emergency_stop(&ctx).is_err());
    }

    #[test]
    fn a_hold_after_the_reset_banner_does_not_confirm_a_stop() {
        let (ctx, transport) = grbl_context_with_running_job();
        let mut guard = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(grbl)) = guard.as_mut() else {
            unreachable!()
        };
        let baseline = grbl.status_report_count();
        grbl.soft_reset().unwrap();
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["Grbl 1.1h".into(), "<Hold:0|MPos:0,0,0|FS:0,0>".into()]);
        assert!(confirm_grbl_reset(grbl, baseline).is_err());
    }

    #[test]
    fn disconnect_stops_a_paused_job_without_resuming() {
        let (ctx, transport) = grbl_context_with_running_job();
        pause_job(&ctx).unwrap();
        let mut events = ctx.events.subscribe();
        disconnect_machine(&ctx).unwrap();
        assert_eq!(disconnect_stop_warning(&mut events), Some(None));
        assert_eq!(sent_soft_resets(&transport), 1);
        let state = transport.lock().unwrap();
        assert!(!state.open);
        assert!(!state.bytes.iter().any(|b| b == b"~"));
    }

    #[test]
    fn parser_error_while_paused_releases_the_failed_session() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut guard = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = guard.as_mut().unwrap() else {
                panic!("expected GRBL session");
            };
            job.start(session).unwrap();
            job.pause(session).unwrap();
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        transport
            .lock()
            .unwrap()
            .rx
            .push_back("error:20".to_owned());
        assert_eq!(tick_job(&ctx).unwrap().unwrap().state, JobState::Failed);
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            ctx.session.lock().unwrap().is_none(),
            "failed paused job left the machine stranded in Paused"
        );
        assert!(
            transport
                .lock()
                .unwrap()
                .lines
                .iter()
                .any(|line| line == "M5")
        );
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        assert!(
            ctx.last_terminal_job
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .error
                .as_deref()
                .unwrap()
                .contains("G-code line 1: G90")
        );
    }

    #[test]
    fn missing_ack_failure_resets_the_controller_before_releasing_the_job() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        let mut job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
        {
            let mut guard = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = guard.as_mut().unwrap() else {
                panic!("expected GRBL session");
            };
            job.start(session).unwrap();
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        let mut failed = false;
        for _ in 0..10 {
            transport
                .lock()
                .unwrap()
                .rx
                .push_back("<Idle|MPos:0,0,0|FS:0,0>".to_owned());
            if tick_job(&ctx).unwrap().unwrap().state == JobState::Failed {
                failed = true;
                break;
            }
        }
        assert!(failed, "missing acknowledgements were never detected");
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(
            ctx.session.lock().unwrap().is_none(),
            "desynchronized controller was left available for another job"
        );
        let state = transport.lock().unwrap();
        assert!(
            state
                .bytes
                .iter()
                .any(|bytes| bytes == grbl_commands::soft_reset())
        );
        assert_eq!(state.lines.last().map(String::as_str), Some("M5"));
        assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
    }

    #[test]
    fn rejected_air_assist_retains_the_command_and_never_sends_following_motion() {
        let (ctx, transport) = ready_grbl_context(MachineProfile::default());
        ctx.push_connection_event(
            "ready",
            Some("mock".to_owned()),
            Some(115_200),
            Some("GRBL session is ready".to_owned()),
            None,
        );
        let mut job = JobController::prepare(
            &dummy_plan(),
            &GcodeConfig {
                gcode_prefix: "M7".to_owned(),
                ..GcodeConfig::default()
            },
        )
        .unwrap();
        {
            let mut guard = ctx.session.lock().unwrap();
            let MachineSessionHandle::Grbl(session) = guard.as_mut().unwrap() else {
                panic!("expected GRBL");
            };
            job.start(session).unwrap();
        }
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(job));
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["ok", "ok", "ok"].map(str::to_owned));
        let progress = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress.sent_lines, 4);
        transport
            .lock()
            .unwrap()
            .rx
            .extend(["[echo: M7]", "error:20"].map(str::to_owned));
        let progress = tick_job(&ctx).unwrap().unwrap();
        assert_eq!(progress.state, JobState::Failed);
        assert_eq!(session_state(&ctx).unwrap(), SessionState::Disconnected);
        let retained = ctx.last_terminal_job.lock().unwrap().clone().unwrap();
        assert!(
            retained
                .error
                .as_deref()
                .unwrap()
                .contains("G-code line 4: M7")
        );
        assert!(!retained.job_console.iter().any(|entry| entry.direction
            == beambench_common::ConsoleDirection::Sent
            && (entry.content.starts_with("G0")
                || entry.content.starts_with("G1")
                || entry.content.starts_with("M4"))));
        let diagnostics = crate::ops::feedback::get_connection_diagnostics(&ctx).unwrap();
        assert!(
            diagnostics
                .known_issues
                .iter()
                .all(|issue| issue.code != "no_grbl_response")
        );
    }

    #[test]
    fn starting_new_job_clears_retained_terminal_diagnostic() {
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: Utc::now().to_rfc3339(),
            age_ms: None,
            relevant_to_report: None,
            reason: "previous_failure".to_string(),
            progress: Some(JobProgress::default()),
            error: Some("old evidence".to_string()),
            job_tick_loop_running: false,
            session_state: Some(SessionState::Disconnected),
            machine_run_state: None,
            job_console: Vec::new(),
            session_console: Vec::new(),
        });

        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response("$32=1");
        transport.enqueue_response("$22=1");
        transport.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));

        let mut project = Project::new("Start Clears Diagnostic");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let progress = start_job(&ctx).unwrap();

        assert_eq!(progress.state, JobState::Running);
        assert!(
            ctx.last_terminal_job.lock().unwrap().is_none(),
            "successful new job start should clear stale retained diagnostics"
        );
        let input = beambench_common::feedback::FeedbackReportInput {
            kind: beambench_common::feedback::FeedbackKind::Bug,
            title: Some("Job error".into()),
            description: Some("Earlier job failed".into()),
            notes: None,
            reply_to_email: None,
            include_project_file: false,
            source_context: Some(beambench_common::feedback::FeedbackSourceContext {
                source: "error_toast".into(),
                feature: Some("job_failure".into()),
                correlation_ts: ctx
                    .previous_failed_job
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|job| job.captured_at.clone()),
                ..Default::default()
            }),
        };
        let bundle = crate::ops::feedback::build_bundle(&input, &ctx).unwrap();
        assert_eq!(
            bundle.terminal_job.unwrap().error.as_deref(),
            Some("old evidence")
        );
        assert_eq!(bundle.recent_serial, Default::default());
        let mut other = input;
        other.source_context.as_mut().unwrap().source = "help_menu".into();
        assert!(
            crate::ops::feedback::build_bundle(&other, &ctx)
                .unwrap()
                .terminal_job
                .is_none()
        );
        let source = other.source_context.as_mut().unwrap();
        source.source = "error_toast".into();
        source.correlation_ts = Some((Utc::now() + chrono::Duration::seconds(4)).to_rfc3339());
        assert!(
            crate::ops::feedback::build_bundle(&other, &ctx)
                .unwrap()
                .terminal_job
                .is_none()
        );
    }

    #[test]
    fn runtime_state_recovers_validating_grbl_session_when_controller_is_idle() {
        let ctx = ServiceContext::new();
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Validating);
        assert_eq!(session.last_status().run_state, MachineRunState::Idle);
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));

        let state = runtime_state(&ctx).unwrap();

        assert_eq!(state.session_state, SessionState::Ready);
        let session_state = ctx
            .session
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .session_state();
        assert_eq!(session_state, SessionState::Ready);
    }

    #[test]
    fn test_air_assist_disconnected_returns_not_connected() {
        let ctx = ServiceContext::new();

        let err = test_air_assist(&ctx, 0).unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(err.message.contains("Not connected"));
    }

    #[test]
    fn test_air_assist_rejects_active_job_before_touching_session() {
        let ctx = ServiceContext::new();
        let mut dsp = DspSession::connect(ControllerModel::Ruida, "mock".to_string());
        let job = dsp.start_job(&dummy_plan());
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Dsp(job));

        let err = test_air_assist(&ctx, 0).unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert_eq!(err.message, "MACHINE_BUSY_JOB_RUNNING");
    }

    #[test]
    fn send_gcode_line_rejects_active_job() {
        let ctx = ServiceContext::new();
        let mut dsp = DspSession::connect(ControllerModel::Ruida, "mock".to_string());
        let job = dsp.start_job(&dummy_plan());
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Dsp(job));

        let err = ctx.send_gcode_line("M5").unwrap_err();
        assert!(
            err.contains("job is active"),
            "console G-code must be blocked while a job is streaming, got: {err}"
        );
        assert!(
            !err.to_ascii_lowercase().contains("pause"),
            "pausing does not remove the active job and must not be suggested: {err}"
        );
        assert!(err.contains("Cancel the job or wait for it to finish"));
    }

    #[test]
    fn test_air_assist_rejects_empty_profile_commands() {
        let mut settings = AppSettings::default();
        let profile = MachineProfile {
            air_assist_on_gcode: String::new(),
            ..MachineProfile::default()
        };
        let profile_id = profile.id;
        settings.active_profile_id = Some(profile_id);
        settings.machine_profiles.push(profile);
        let ctx = ServiceContext::with_settings(settings);

        let err = test_air_assist(&ctx, 0).unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidInput);
        assert!(err.message.contains("must not be empty"));
    }

    #[test]
    fn test_air_assist_rejects_non_grbl_sessions() {
        let ctx = ServiceContext::new();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Dsp(DspSession::connect(
            ControllerModel::Ruida,
            "mock".to_string(),
        )));

        let err = test_air_assist(&ctx, 0).unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(err.message.contains("only supported for GRBL"));
    }

    /// When all enabled layers are tool layers, plan generation fails with
    /// EmptyPlan. `run_preflight_check` should still return a report (not
    /// propagate the error) without warning that tool layers are suspicious.
    #[test]
    fn preflight_with_only_tool_layers_returns_report_without_tool_warning() {
        use beambench_core::object::ShapeKind;
        use beambench_core::{Layer, OperationType, Project, ProjectObject};

        let ctx = ServiceContext::new();

        // Create a project with only a tool layer
        let mut project = Project::new("Tool Only");
        let mut tool_layer = Layer::new("T1", OperationType::Line);
        tool_layer.is_tool_layer = true;
        let tool_id = tool_layer.id;
        project.add_layer(tool_layer);
        project.add_object(ProjectObject::new(
            "Rect",
            tool_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            beambench_core::ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        *ctx.project.lock().unwrap() = Some(project);

        let result = run_preflight_check(&ctx);
        assert!(
            result.is_ok(),
            "should return Ok(report), not propagate plan error"
        );

        let report = result.unwrap();
        assert_eq!(report.outcome, PreflightOutcome::Fail);

        // Must contain the plan failure check
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.category == "plan" && !c.passed && c.description == "Plan generation"),
            "report should include plan generation failure check"
        );

        assert!(
            !report
                .checks
                .iter()
                .any(|c| c.description == "Tool layers present"),
            "tool layers should not be warned on as suspicious"
        );
    }

    #[test]
    fn frame_objects_ignores_tool_layers_for_whole_job_frame() {
        use beambench_core::{Layer, OperationType};

        let ctx = ServiceContext::new();
        let mut project = Project::new("Frame");
        project.layers.clear();

        let line_layer = Layer::new("Line", OperationType::Line);
        let line_layer_id = line_layer.id;
        let mut tool_layer = Layer::new("T1", OperationType::Line);
        tool_layer.is_tool_layer = true;
        let tool_layer_id = tool_layer.id;
        project.add_layer(line_layer);
        project.add_layer(tool_layer);

        let line_obj = ProjectObject::new(
            "Line",
            line_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(5.0, 5.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 5.0,
                height: 5.0,
                corner_radius: 0.0,
            },
        );
        let tool_obj = ProjectObject::new(
            "Tool",
            tool_layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(60.0, 60.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        project.add_object(line_obj);
        project.add_object(tool_obj);
        *ctx.project.lock().unwrap() = Some(project);

        let (bounds_objects, physical_objects) =
            frame_objects(&planning::current_project(&ctx).unwrap(), &[]).unwrap();

        assert_eq!(bounds_objects.len(), 1);
        assert_eq!(physical_objects.len(), 1);
        assert_eq!(physical_objects[0].layer_id, line_layer_id);
    }

    #[test]
    fn frame_objects_allows_selected_tool_layer_objects() {
        use beambench_core::{Layer, OperationType};

        let ctx = ServiceContext::new();
        let mut project = Project::new("Selected Tool Frame");
        project.layers.clear();
        let mut tool_layer = Layer::new("T1", OperationType::Line);
        tool_layer.is_tool_layer = true;
        let tool_layer_id = tool_layer.id;
        project.add_layer(tool_layer);
        let tool_obj = ProjectObject::new(
            "Tool",
            tool_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let tool_obj_id = tool_obj.id.to_string();
        project.add_object(tool_obj);
        *ctx.project.lock().unwrap() = Some(project);

        let (bounds_objects, physical_objects) =
            frame_objects(&planning::current_project(&ctx).unwrap(), &[tool_obj_id]).unwrap();

        assert_eq!(bounds_objects.len(), 1);
        assert_eq!(physical_objects.len(), 1);
        assert_eq!(physical_objects[0].layer_id, tool_layer_id);
    }

    #[test]
    fn frame_objects_tool_only_project_fails_cleanly() {
        use beambench_core::{Layer, OperationType};

        let ctx = ServiceContext::new();
        let mut project = Project::new("Tool Only Frame");
        project.layers.clear();
        let mut tool_layer = Layer::new("T1", OperationType::Line);
        tool_layer.is_tool_layer = true;
        let tool_layer_id = tool_layer.id;
        project.add_layer(tool_layer);
        project.add_object(ProjectObject::new(
            "Tool",
            tool_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let err = frame_objects(&planning::current_project(&ctx).unwrap(), &[]).unwrap_err();

        assert!(err.to_string().contains("No objects to frame"));
    }

    #[test]
    fn start_job_rechecks_preflight_and_blocks_non_passing_preflight_results() {
        let ctx = ServiceContext::new();

        let mut project = Project::new("Warning-tier Start");
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response("$32=0");
        transport.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));

        let err = start_job(&ctx).unwrap_err();
        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidState);
        assert!(
            err.message.contains("Preflight"),
            "expected non-passing preflight to block direct start, got: {}",
            err.message
        );
        assert_eq!(ctx.job.lock().unwrap().is_some(), false);
        let details = err.details.expect("preflight details should be attached");
        assert_ne!(details["preflight"]["outcome"], "pass");
    }

    #[test]
    fn job_launch_refuses_an_interruption_queued_after_preflight() {
        for message in ["Grbl 1.1h", "ALARM:1", "<Alarm:1|MPos:0,0,0>"] {
            let (ctx, transport) = ready_grbl_context(MachineProfile::default());
            ctx.machine_coordinates_valid.store(true, Ordering::Release);
            transport
                .lock()
                .unwrap()
                .rx
                .extend([message, "<Idle|MPos:0,0,0>"].map(String::from));
            let gate = begin_job_launch(&ctx, 0).unwrap();
            let job = JobController::prepare(&dummy_plan(), &GcodeConfig::default()).unwrap();
            let result = launch_grbl_job(
                &ctx,
                gate,
                job,
                0,
                &MachineProfile::default(),
                job_recovery::NewJobRecording::none(),
                None,
            );
            assert!(result.is_err(), "{message}");
            assert!(sent_lines(&transport).is_empty());
            assert!(!ctx.machine_coordinates_valid.load(Ordering::Acquire));
        }
    }

    #[test]
    fn falcon_serial_job_start_waits_for_outstanding_status_before_sending() {
        for preset_id in [None, Some(super::super::profiles::FALCON2_PRO_40W_PRESET)] {
            let ctx = profile_switch_preflight_context(100.0);
            ctx.settings.lock().unwrap().machine_profiles[0].preset_id =
                preset_id.map(str::to_owned);
            let mut session_lock = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(grbl)) = session_lock.as_mut() else {
                panic!("expected GRBL session");
            };
            grbl.poll_status().unwrap();
            drop(session_lock);

            let progress = start_job(&ctx).unwrap();
            assert_eq!(progress.state, JobState::Running);
            assert_eq!(progress.sent_lines == 0, preset_id.is_some());
        }
    }

    #[test]
    fn job_start_keeps_preflight_snapshot_when_profile_changes_before_emission() {
        let ctx = Arc::new(profile_switch_preflight_context(100.0));
        let mut events = ctx.events.subscribe();
        // Start pauses immediately after preflight while this mutex is held.
        let gate = ctx.pending_relative_frame_confirmation.lock().unwrap();
        let worker_ctx = ctx.clone();
        let worker = std::thread::spawn(move || start_job(&worker_ctx));
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(event) = events.try_recv() {
                if serde_json::from_str::<serde_json::Value>(&event).unwrap()["type"]
                    == "job.preflight.completed"
                {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "preflight did not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
        // This header would fail GRBL command validation if emission reread it.
        ctx.settings.lock().unwrap().machine_profiles[0].job_header_gcode = "x".repeat(130);
        *ctx.project.lock().unwrap() = Some(Project::new("replacement after preflight"));
        drop(gate);
        assert_eq!(
            worker.join().unwrap().unwrap().state,
            beambench_common::machine::JobState::Running
        );
        cancel_job_for_cleanup(&ctx);
    }

    fn profile_switch_preflight_context(design_height_mm: f64) -> ServiceContext {
        let active_profile = MachineProfile {
            name: "800 x 500 Laser".to_string(),
            bed_width_mm: 800.0,
            bed_height_mm: 500.0,
            homing_enabled: false,
            ..MachineProfile::default()
        };
        let original_profile = MachineProfile {
            name: "800 x 600 Laser".to_string(),
            bed_width_mm: 800.0,
            bed_height_mm: 600.0,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(active_profile.id),
            machine_profiles: vec![active_profile],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        let mut project = Project::new("Profile switch");
        project.workspace = Workspace {
            bed_width_mm: 800.0,
            bed_height_mm: 600.0,
            origin: beambench_core::WorkspaceOrigin::TopLeft,
        };
        project.machine_profile_id = Some(original_profile.id);
        project.machine_profile_snapshot = Some(original_profile.snapshot());
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Design",
            layer_id,
            Bounds::new(
                Point2D::new(0.0, 0.0),
                Point2D::new(300.0, design_height_mm),
            ),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 300.0,
                height: design_height_mm,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response("$32=1");
        transport.enqueue_response("$22=1");
        transport.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
        ctx
    }

    #[test]
    fn preflight_allows_project_from_different_bed_when_design_fits_active_machine() {
        let ctx = profile_switch_preflight_context(300.0);

        let report = run_preflight_check(&ctx).unwrap();

        assert_eq!(report.outcome, PreflightOutcome::Pass);
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.category == "bounds" && check.passed)
        );
        assert!(
            report
                .checks
                .iter()
                .all(|check| check.category != "profile")
        );
    }

    #[test]
    fn preflight_still_rejects_design_outside_active_machine_after_profile_switch() {
        let ctx = profile_switch_preflight_context(550.0);

        let report = run_preflight_check(&ctx).unwrap();

        assert_eq!(report.outcome, PreflightOutcome::Fail);
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.category == "bounds" && !check.passed)
        );
    }

    // ---- Recording jobs so they can be continued ----

    use crate::ops::job_recovery::store as recovery_store;

    pub(crate) const RECOVERY_IDLE: &str =
        "<Idle|MPos:0.000,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0|Ov:100,100,100>";
    pub(crate) const RECOVERY_RUN: &str = "<Run|MPos:5.000,6.000,0.000|FS:1000,0|Ov:110,100,100>";
    /// Where the head came to rest after a cancel.
    /// The same positions as the `RECOVERY_*` reports, in inches, with a work
    /// offset of 5.08 mm, 2.54 mm.
    pub(crate) const INCH_IDLE: &str =
        "<Idle|MPos:0.000,0.000,0.000|WCO:0.200,0.100,0.000|FS:0,0|Ov:100,100,100>";
    pub(crate) const INCH_RUN: &str = "<Run|MPos:0.200,0.250,0.000|FS:1000,0|Ov:110,100,100>";
    pub(crate) const INCH_STOPPED: &str = "<Idle|MPos:0.220,0.260,0.000|FS:0,0|Ov:110,100,100>";
    pub(crate) const RECOVERY_STOPPED: &str = "<Idle|MPos:5.500,6.500,0.000|FS:0,0|Ov:110,100,100>";

    /// A connected GRBL laser that homed on this connection, with a small
    /// project open. The profile has home switches when `homing_enabled`.
    pub(crate) fn homed_grbl_context(
        homing_enabled: bool,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        homed_grbl_context_reporting(homing_enabled, false)
    }

    /// `homed_grbl_context` for a controller that reports in inches (`$13=1`)
    /// when `inches` is set.
    pub(crate) fn homed_grbl_context_reporting(
        homing_enabled: bool,
        inches: bool,
    ) -> (Arc<ServiceContext>, Arc<Mutex<RecordingTransportState>>) {
        let idle = if inches { INCH_IDLE } else { RECOVERY_IDLE };
        let profile = MachineProfile {
            bed_width_mm: 500.0,
            bed_height_mm: 500.0,
            homing_enabled,
            ..MachineProfile::default()
        };
        let ctx = Arc::new(ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..AppSettings::default()
        }));
        let wire = Arc::new(Mutex::new(RecordingTransportState {
            rx: VecDeque::from(
                [
                    "Grbl 1.1h",
                    if inches { "$13=1" } else { "$13=0" },
                    "$22=1",
                    "$32=1",
                    "$130=500",
                    "$131=500",
                    idle,
                ]
                .map(String::from),
            ),
            ..RecordingTransportState::default()
        }));
        let mut session = GrblSession::new(Box::new(RecordingTransport::new(Arc::clone(&wire))));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        session.home().unwrap();
        wire.lock()
            .unwrap()
            .rx
            .extend(["ok", idle].map(String::from));
        session.poll().unwrap();
        assert!(session.homed_position().is_some());
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        *ctx.project.lock().unwrap() = Some(frame_project());
        (ctx, wire)
    }

    /// Acknowledge every line in flight, report `status`, then tick once.
    pub(crate) fn ack_and_tick(
        ctx: &ServiceContext,
        wire: &Arc<Mutex<RecordingTransportState>>,
        progress: &JobProgress,
        status: &str,
    ) -> JobProgress {
        let mut state = wire.lock().unwrap();
        state
            .rx
            .extend((progress.acknowledged_lines..progress.sent_lines).map(|_| "ok".to_string()));
        state.rx.push_back(status.to_string());
        drop(state);
        tick_job(ctx).unwrap().expect("job progress")
    }

    pub(crate) fn run_job_to_completion(
        ctx: &ServiceContext,
        wire: &Arc<Mutex<RecordingTransportState>>,
        mut progress: JobProgress,
    ) {
        for _ in 0..200 {
            progress = ack_and_tick(ctx, wire, &progress, RECOVERY_IDLE);
            if progress.state == JobState::Completed {
                return;
            }
        }
        panic!("the job never completed: {progress:?}");
    }

    const CHANGED_IDLE: &str = "<Idle|MPos:0.000,0.000,0.000|FS:0,0|Ov:80,100,50>";

    /// The one-byte speed and power commands sent since `mark`.
    fn override_bytes(wire: &Arc<Mutex<RecordingTransportState>>, mark: usize) -> Vec<u8> {
        wire.lock().unwrap().bytes[mark..]
            .iter()
            .flatten()
            .copied()
            .filter(|byte| *byte >= 0x80)
            .collect()
    }

    #[test]
    fn a_finished_job_puts_speed_and_power_back_to_100() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let started = start_job(&ctx).unwrap();
        let mark = wire.lock().unwrap().bytes.len();

        let mut progress = started;
        for _ in 0..200 {
            progress = ack_and_tick(&ctx, &wire, &progress, CHANGED_IDLE);
            if progress.state != JobState::Running {
                break;
            }
            assert!(override_bytes(&wire, mark).is_empty(), "the job keeps them");
        }
        assert_eq!(progress.state, JobState::Completed);

        assert_eq!(override_bytes(&wire, mark), vec![0x90, 0x99]);
    }

    /// The laser reports `status` while no job is running.
    fn report_while_idle(
        ctx: &ServiceContext,
        wire: &Arc<Mutex<RecordingTransportState>>,
        status: &str,
    ) {
        wire.lock().unwrap().rx.push_back(status.into());
        let mut session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(session)) = session.as_mut() else {
            panic!("GRBL session");
        };
        session.poll().unwrap();
    }

    #[test]
    fn a_new_job_starts_at_full_speed_and_power() {
        for (reported, expected) in [
            ("80,100,50", vec![0x90, 0x99]),
            ("80,100,100", vec![0x90]),
            ("100,100,50", vec![0x99]),
        ] {
            let _guard = PersistTestGuard::new();
            let (ctx, wire) = homed_grbl_context(true);
            let status = format!("<Idle|MPos:0.000,0.000,0.000|FS:0,0|Ov:{reported}>");
            report_while_idle(&ctx, &wire, &status);
            let mark = wire.lock().unwrap().bytes.len();

            let progress = start_job(&ctx).unwrap();

            assert_eq!(override_bytes(&wire, mark), expected, "{reported}");
            assert_eq!(progress.state, JobState::Running);
            cancel_job_for_cleanup(&ctx);
        }
    }

    #[test]
    fn restore_overrides_uses_tens_then_ones() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let mark = wire.lock().unwrap().bytes.len();
        let mut session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Grbl(session)) = session.as_mut() else {
            panic!("GRBL session");
        };

        restore_overrides(session, 85, 112).unwrap();

        assert_eq!(
            wire.lock().unwrap().bytes[mark..].concat(),
            vec![
                0x90, 0x92, 0x94, 0x94, 0x94, 0x94, 0x94, // feed 85
                0x99, 0x9A, 0x9C, 0x9C, // spindle 112
            ]
        );
    }

    #[test]
    fn full_speed_and_power_are_set_before_the_first_line_of_a_job() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        report_while_idle(&ctx, &wire, CHANGED_IDLE);
        let mark = wire.lock().unwrap().bytes.len();
        // The first line never goes out, so whatever did came before it.
        wire.lock().unwrap().fail_line_writes = 1;

        start_job(&ctx).unwrap_err();

        assert!(override_bytes(&wire, mark).starts_with(&[0x90, 0x99]));
    }

    /// Older boards do not know these commands, so they are only sent to a
    /// laser that reported a changed value.
    #[test]
    fn a_job_without_a_change_sends_no_override_commands() {
        for reported in [
            "<Idle|MPos:0.000,0.000,0.000|FS:0,0>",
            "<Idle|MPos:0.000,0.000,0.000|FS:0,0|Ov:100,100,100>",
        ] {
            let _guard = PersistTestGuard::new();
            let (ctx, wire) = homed_grbl_context(true);
            report_while_idle(&ctx, &wire, reported);
            let started = start_job(&ctx).unwrap();
            let progress = ack_and_tick(&ctx, &wire, &started, reported);
            run_job_to_completion(&ctx, &wire, progress);
            assert!(override_bytes(&wire, 0).is_empty(), "{reported}");
        }
    }

    /// Start an eligible job, acknowledge some of it, then cancel it.
    pub(crate) fn cancelled_recorded_job(
        ctx: &ServiceContext,
        wire: &Arc<Mutex<RecordingTransportState>>,
    ) -> (recovery_store::LoadedRecovery, JobProgress) {
        cancelled_recorded_job_reporting(ctx, wire, [RECOVERY_IDLE, RECOVERY_RUN, RECOVERY_STOPPED])
    }

    /// `cancelled_recorded_job` with the controller's idle, running and
    /// stopped reports given.
    pub(crate) fn cancelled_recorded_job_reporting(
        ctx: &ServiceContext,
        wire: &Arc<Mutex<RecordingTransportState>>,
        [idle, run, stopped]: [&str; 3],
    ) -> (recovery_store::LoadedRecovery, JobProgress) {
        let started = start_job(ctx).unwrap();
        let running = ack_and_tick(ctx, wire, &started, run);
        assert_eq!(running.state, JobState::Running);
        assert!(running.acknowledged_lines > 0);
        wire.lock()
            .unwrap()
            .status_on_query
            .push_back(stopped.into());
        cancel_job_for_cleanup(ctx);
        let saved = recovery_store::load()
            .unwrap()
            .expect("a cancelled job keeps its set");
        // The stop reset the controller; it reports again and is ready for
        // the next job.
        {
            let mut lock = ctx.session.lock().unwrap();
            let Some(MachineSessionHandle::Grbl(session)) = lock.as_mut() else {
                panic!("a connected GRBL session");
            };
            session.mark_ready().unwrap();
            session.home().unwrap();
            wire.lock()
                .unwrap()
                .rx
                .extend(["ok", idle].map(String::from));
            session.poll().unwrap();
            assert!(session.homed_position().is_some());
        }
        // Cancel mid-move distrusts the position; homing through the app
        // restores it, as homed_grbl_context does.
        ctx.machine_coordinates_valid.store(true, Ordering::Release);
        (saved, running)
    }

    pub(crate) fn recovery_folder() -> std::path::PathBuf {
        crate::persist::data_dir().unwrap().join("job-recovery")
    }

    #[test]
    fn eligible_job_start_writes_recovery_set() {
        let _guard = PersistTestGuard::new();
        let (ctx, _wire) = homed_grbl_context(true);

        let progress = start_job(&ctx).unwrap();

        assert_eq!(progress.state, JobState::Running);
        let saved = recovery_store::load().unwrap().expect("a recovery set");
        let record = &saved.record;
        assert_eq!(record.line_count, progress.total_lines);
        assert_eq!(
            record.segment_preview_sequence.len(),
            record.index.segment_first_line.len()
        );
        assert!(record.segment_preview_sequence.iter().any(Option::is_some));
        assert!(saved.gcode_path.is_file());
        assert_eq!(saved.bookmark.job_id, record.job_id);
        assert_eq!(saved.bookmark.acked_line, 0);
        assert_eq!(record.homed_position, [0.0, 0.0, 0.0]);
        assert_eq!(record.work_offset, [0.0, 0.0, 0.0]);
        assert_eq!(
            record.controller_settings.get("$22").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            record.controller_settings.get("$130").map(String::as_str),
            Some("500")
        );
        assert!(!record.controller_settings.contains_key("$110"));
        let profile_id = ctx.settings.lock().unwrap().active_profile_id.unwrap();
        assert_eq!(record.profile_id, profile_id.to_string());
        assert_eq!(record.project_name, "Frame");
        assert!(ctx.job_recovery.lock().unwrap().is_some());

        let deadline = Instant::now() + Duration::from_secs(5);
        let preview = loop {
            if let Ok(preview) = recovery_store::load_preview(record.job_id) {
                break preview;
            }
            assert!(Instant::now() < deadline, "the preview was never saved");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(
            preview.stats.segment_count,
            record.segment_preview_sequence.len()
        );

        cancel_job_for_cleanup(&ctx);
    }

    #[test]
    fn ineligible_job_start_runs_without_recovery() {
        let _guard = PersistTestGuard::new();
        let (ctx, _wire) = homed_grbl_context(false);

        let progress = start_job(&ctx).unwrap();

        assert_eq!(progress.state, JobState::Running);
        assert!(!recovery_folder().exists());
        assert!(ctx.job_recovery.lock().unwrap().is_none());
        cancel_job_for_cleanup(&ctx);
    }

    #[test]
    fn cancelled_job_keeps_recovery_with_bookmark() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);

        let (saved, running) = cancelled_recorded_job(&ctx, &wire);

        assert_eq!(saved.bookmark.job_id, saved.record.job_id);
        assert_eq!(saved.bookmark.acked_line, running.acknowledged_lines);
        // Where the head actually stopped, read after the stop.
        assert_eq!(saved.bookmark.last_machine_xy, Some([5.5, 6.5]));
        assert_eq!(saved.bookmark.feed_override, 110);
        assert!(!saved.bookmark.stopped_by_job_content);
        assert!(ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn completed_job_discards_recovery() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let progress = start_job(&ctx).unwrap();
        assert!(recovery_store::load().unwrap().is_some());

        run_job_to_completion(&ctx, &wire, progress);

        assert!(recovery_store::load().unwrap().is_none());
        assert!(!recovery_folder().exists());
        assert!(ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn job_refused_by_the_controller_can_still_be_continued() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        start_job(&ctx).unwrap();
        // A garbled line gives the same error; sending it again may work.
        wire.lock()
            .unwrap()
            .rx
            .extend(["ok", "error:20"].map(String::from));

        let failed = tick_job(&ctx).unwrap().unwrap();

        assert_eq!(failed.state, JobState::Failed);
        let saved = recovery_store::load()
            .unwrap()
            .expect("a failed job keeps its set");
        assert!(!saved.bookmark.stopped_by_job_content);
        assert_eq!(saved.bookmark.acked_line, 1);
        assert!(ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn soft_limit_alarm_marks_the_job_as_stopped_by_its_content() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        start_job(&ctx).unwrap();
        wire.lock()
            .unwrap()
            .rx
            .extend(["ok", "ALARM:2"].map(String::from));

        let failed = tick_job(&ctx).unwrap().unwrap();

        assert_eq!(failed.state, JobState::Failed);
        assert_eq!(failed.error_message.as_deref(), Some("GRBL alarm 2"));
        let saved = recovery_store::load()
            .unwrap()
            .expect("a failed job keeps its set");
        assert!(saved.bookmark.stopped_by_job_content);
    }

    #[test]
    fn refused_start_keeps_old_recovery() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let (before, _) = cancelled_recorded_job(&ctx, &wire);
        // Far beyond the 500 mm bed: preflight refuses this one.
        ctx.project.lock().unwrap().as_mut().unwrap().objects[0].bounds =
            Bounds::new(Point2D::new(900.0, 900.0), Point2D::new(910.0, 910.0));

        assert!(start_job(&ctx).is_err());

        let after = recovery_store::load().unwrap().expect("the old set stays");
        assert_eq!(after.record, before.record);
        assert_eq!(after.bookmark, before.bookmark);
    }

    #[test]
    fn frame_does_not_touch_recovery() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let (before, _) = cancelled_recorded_job(&ctx, &wire);
        std::fs::write(recovery_folder().join("frame-probe"), b"").unwrap();

        let framed = frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
        run_job_to_completion(&ctx, &wire, framed);

        let after = recovery_store::load()
            .unwrap()
            .expect("the set survives a frame");
        assert_eq!(after.record, before.record);
        assert_eq!(after.bookmark, before.bookmark);
        assert!(recovery_folder().join("frame-probe").exists());
    }

    #[test]
    fn emergency_stop_keeps_recovery_with_last_bookmark() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let started = start_job(&ctx).unwrap();
        ack_and_tick(&ctx, &wire, &started, RECOVERY_RUN);
        assert!(ctx.job_recovery.lock().unwrap().is_some());

        // The mock never confirms the stop, which is the harder case: the
        // set must stay either way.
        let _ = emergency_stop(&ctx);

        let saved = recovery_store::load().unwrap().expect("the set stays");
        assert_eq!(saved.bookmark.job_id, saved.record.job_id);
        assert!(ctx.job_recovery.lock().unwrap().is_none());
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn crash_in_the_job_tick_keeps_recovery() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        start_job(&ctx).unwrap();
        wire.lock().unwrap().panic_on_next_read = true;

        assert!(tick_job(&ctx).is_err());

        let saved = recovery_store::load().unwrap().expect("the set stays");
        assert_eq!(saved.bookmark.job_id, saved.record.job_id);
        assert!(ctx.job_recovery.lock().unwrap().is_none());
    }

    #[test]
    fn new_job_replaces_recovery() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(true);
        let (first, _) = cancelled_recorded_job(&ctx, &wire);
        let first_preview = recovery_folder().join(format!("preview-{}.json", first.record.job_id));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !first_preview.exists() {
            assert!(
                Instant::now() < deadline,
                "the first preview was never saved"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        start_job(&ctx).unwrap();

        let second = recovery_store::load().unwrap().expect("the new job's set");
        assert_ne!(second.record.job_id, first.record.job_id);
        assert_eq!(second.bookmark.job_id, second.record.job_id);
        assert_eq!(second.bookmark.acked_line, 0);
        assert!(!first_preview.exists());
        cancel_job_for_cleanup(&ctx);
    }

    fn parts(ctx: &ServiceContext) -> Option<beambench_core::project::ProductionRun> {
        ctx.project.lock().unwrap().as_ref().unwrap().production
    }

    fn count_parts(ctx: &ServiceContext, wanted: u32) {
        crate::ops::project::set_production_run(ctx, true, wanted).unwrap();
    }

    #[test]
    fn only_a_job_that_completes_counts_as_a_part() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        count_parts(&ctx, 3);

        let first = start_job(&ctx).unwrap();
        assert_eq!(
            first.part,
            Some(beambench_common::machine::PartProgress {
                number: 1,
                wanted: 3
            })
        );
        assert_eq!(job_progress(&ctx).unwrap().unwrap().part, first.part);
        run_job_to_completion(&ctx, &wire, first);
        assert_eq!(parts(&ctx).unwrap().parts_done, 1);

        // Stopped: the same part number is offered again.
        let second = start_job(&ctx).unwrap();
        assert_eq!(second.part.unwrap().number, 2);
        let running = ack_and_tick(&ctx, &wire, &second, RECOVERY_RUN);
        assert_eq!(running.part.unwrap().number, 2);
        cancel_job_for_cleanup(&ctx);
        assert_eq!(parts(&ctx).unwrap().parts_done, 1);
        // The next Start is part 2 again.
        assert_eq!(parts(&ctx).unwrap().next_part(), 2);
    }

    #[test]
    fn a_job_without_parts_counting_is_unchanged() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let before = ctx.project.lock().unwrap().clone().unwrap();

        let progress = start_job(&ctx).unwrap();
        assert_eq!(progress.part, None);
        assert!(events::job_summary(&progress).get("part").is_none());
        run_job_to_completion(&ctx, &wire, progress);

        let after = ctx.project.lock().unwrap().clone().unwrap();
        assert_eq!(after.production, None);
        assert_eq!(after.dirty, before.dirty);
        assert_eq!(
            after.document_value().unwrap(),
            before.document_value().unwrap()
        );
    }

    #[test]
    fn a_frame_is_not_a_part() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        count_parts(&ctx, 0);

        let framed = frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
        assert_eq!(framed.part, None);
        run_job_to_completion(&ctx, &wire, framed);

        assert_eq!(parts(&ctx).unwrap().parts_done, 0);
    }

    #[test]
    fn a_failed_job_is_not_a_part() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        count_parts(&ctx, 0);
        start_job(&ctx).unwrap();

        wire.lock()
            .unwrap()
            .rx
            .extend(["ok", "error:20"].map(String::from));
        let mut ended = None;
        for _ in 0..20 {
            match tick_job(&ctx) {
                Ok(Some(progress)) if progress.state == JobState::Running => continue,
                other => {
                    ended = Some(other);
                    break;
                }
            }
        }
        let ended = ended.expect("the job never ended");
        assert!(
            !matches!(&ended, Ok(Some(progress)) if progress.state == JobState::Completed),
            "{ended:?}"
        );
        if ctx.job.lock().unwrap().is_some() {
            cancel_job_for_cleanup(&ctx);
        }
        assert_eq!(parts(&ctx).unwrap().parts_done, 0);
    }

    #[test]
    fn an_emergency_stop_is_not_a_part() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        count_parts(&ctx, 0);
        let started = start_job(&ctx).unwrap();
        ack_and_tick(&ctx, &wire, &started, RECOVERY_RUN);

        let _ = emergency_stop(&ctx);

        assert!(ctx.job.lock().unwrap().is_none());
        assert_eq!(ctx.job_resources.lock().unwrap().run, None);
        assert_eq!(parts(&ctx).unwrap().parts_done, 0);
    }

    /// Add a serial text "SN-1" that advances after each job to the open project.
    fn add_serial(ctx: &ServiceContext) -> beambench_core::ObjectId {
        use crate::ops::project::tests::serial_text;
        let mut guard = ctx.project.lock().unwrap();
        serial_text(
            guard.as_mut().unwrap(),
            beambench_core::TextAlignment::Left,
            1,
            |_| {},
        )
    }

    fn serial(ctx: &ServiceContext, id: beambench_core::ObjectId) -> i64 {
        crate::ops::project::tests::serial_current(
            ctx.project.lock().unwrap().as_ref().unwrap(),
            id,
        )
    }

    #[test]
    fn a_serial_steps_after_a_completed_job_and_not_after_a_stopped_one() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let text = add_serial(&ctx);

        // The first part gets the start value: nothing steps before the run.
        let first = start_job(&ctx).unwrap();
        assert_eq!(serial(&ctx, text), 1);
        let running = ack_and_tick(&ctx, &wire, &first, RECOVERY_RUN);
        assert_eq!(serial(&ctx, text), 1);
        run_job_to_completion(&ctx, &wire, running);
        assert_eq!(serial(&ctx, text), 2);
        // Parts counting is off and stays off.
        assert_eq!(parts(&ctx), None);

        let second = start_job(&ctx).unwrap();
        ack_and_tick(&ctx, &wire, &second, RECOVERY_RUN);
        cancel_job_for_cleanup(&ctx);
        assert_eq!(serial(&ctx, text), 2);
    }

    #[test]
    fn a_job_is_refused_once_its_serial_has_passed_the_last_number() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let text = add_serial(&ctx);
        {
            let mut guard = ctx.project.lock().unwrap();
            let object = guard.as_mut().unwrap().find_object_mut(text).unwrap();
            if let beambench_core::ObjectData::Text {
                variable_text: Some(config),
                ..
            } = &mut object.data
            {
                config.source.last = Some(1);
            }
        }

        // Number 1 is the last one and is engraved.
        let only = start_job(&ctx).unwrap();
        run_job_to_completion(&ctx, &wire, only);
        assert_eq!(serial(&ctx, text), 2);

        let error = start_job(&ctx).unwrap_err();
        assert!(error.message.contains("[serial_range_done]"), "{error}");
        assert!(ctx.job.lock().unwrap().is_none());
        assert_eq!(serial(&ctx, text), 2);

        // A frame fires nothing and is still allowed.
        let framed = frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
        run_job_to_completion(&ctx, &wire, framed);

        // So is a job that leaves the finished serial out.
        let rect = ctx.project.lock().unwrap().as_ref().unwrap().objects[0].id;
        let only_rect = planning::SessionJobOptions {
            cut_selected_graphics: true,
            selected_object_ids: vec![rect.to_string()],
            ..Default::default()
        };
        let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
        let progress = start_job_at_generation(&ctx, &only_rect, true, generation).unwrap();
        run_job_to_completion(&ctx, &wire, progress);
    }

    #[test]
    fn an_emergency_stop_does_not_step_a_serial() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let text = add_serial(&ctx);
        let started = start_job(&ctx).unwrap();
        ack_and_tick(&ctx, &wire, &started, RECOVERY_RUN);

        let _ = emergency_stop(&ctx);

        assert!(ctx.job.lock().unwrap().is_none());
        assert_eq!(serial(&ctx, text), 1);
    }

    #[test]
    fn a_frame_does_not_step_a_serial() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let text = add_serial(&ctx);

        let framed = frame_job(&ctx, "rectangular", &[], false, Some(1000.0)).unwrap();
        run_job_to_completion(&ctx, &wire, framed);

        assert_eq!(serial(&ctx, text), 1);
    }

    #[test]
    fn a_selected_only_job_steps_only_the_serial_it_engraved() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let text = add_serial(&ctx);
        count_parts(&ctx, 0);
        let rect = ctx.project.lock().unwrap().as_ref().unwrap().objects[0].id;
        let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);

        let only_rect = planning::SessionJobOptions {
            cut_selected_graphics: true,
            selected_object_ids: vec![rect.to_string()],
            ..Default::default()
        };
        let progress = start_job_at_generation(&ctx, &only_rect, true, generation).unwrap();
        run_job_to_completion(&ctx, &wire, progress);
        // The run counts as a part; the serial was not engraved and keeps its number.
        assert_eq!(parts(&ctx).unwrap().parts_done, 1);
        assert_eq!(serial(&ctx, text), 1);

        let only_text = planning::SessionJobOptions {
            cut_selected_graphics: true,
            selected_object_ids: vec![text.to_string()],
            ..Default::default()
        };
        let progress = start_job_at_generation(&ctx, &only_text, true, generation).unwrap();
        run_job_to_completion(&ctx, &wire, progress);
        assert_eq!(parts(&ctx).unwrap().parts_done, 2);
        assert_eq!(serial(&ctx, text), 2);
    }

    #[test]
    fn a_job_finished_after_its_project_closed_is_not_counted() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        count_parts(&ctx, 0);
        let started = start_job(&ctx).unwrap();
        let mut other = Project::new("Something else");
        other.production = Some(Default::default());
        *ctx.project.lock().unwrap() = Some(other);

        run_job_to_completion(&ctx, &wire, started);

        assert_eq!(parts(&ctx).unwrap().parts_done, 0);
    }

    #[test]
    fn active_profile_serial_dtr_override_follows_profile_mode() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(beambench_core::AppSettings::default());
        assert_eq!(active_profile_serial_dtr_override(&ctx), None);

        let mut profile = MachineProfile {
            serial_dtr_mode: SerialDtrMode::Assert,
            ..Default::default()
        };
        let id = profile.id;
        save_profile(&ctx, profile.clone()).unwrap();
        crate::ops::profiles::set_active_profile(&ctx, Some(id)).unwrap();
        assert_eq!(active_profile_serial_dtr_override(&ctx), Some(true));

        profile.serial_dtr_mode = SerialDtrMode::Off;
        save_profile(&ctx, profile).unwrap();
        assert_eq!(active_profile_serial_dtr_override(&ctx), Some(false));
    }

    #[test]
    fn grbl_g91_fallback_jog_mode_emits_g91_g0_and_blocks_continuous_jog() {
        let _guard = PersistTestGuard::new();
        let (ctx, wire) = homed_grbl_context(false);
        let mut profile = active_profile(&ctx).unwrap();
        profile.grbl_jog_mode = GrblJogMode::G91Fallback;
        save_profile(&ctx, profile).unwrap();

        let caps = runtime_state(&ctx).unwrap().capabilities.unwrap();
        assert!(caps.can_jog);
        assert!(!caps.can_jog_continuous);

        let err = jog(
            &ctx,
            JogMachineInput {
                x_mm: 5.0,
                y_mm: 0.0,
                z_mm: None,
                feed_rate: 1200.0,
                continuous: true,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("G91 fallback"));

        let cancel_err = jog_cancel(&ctx).unwrap_err();
        assert!(cancel_err.to_string().contains("G91 fallback"));

        wire.lock().unwrap().lines.clear();
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 5.0,
                y_mm: 2.5,
                z_mm: None,
                feed_rate: 1200.0,
                continuous: false,
            },
        )
        .unwrap();
        assert_eq!(
            wire.lock().unwrap().lines,
            vec![
                "G21 G91 G0 X5.000 Y2.500 F1200 M5".to_string(),
                "G90 G21".to_string(),
            ]
        );
    }
}

#[cfg(test)]
mod worker_handoff_regressions {
    use super::*;
    #[test]
    fn replacement_job_gets_worker_when_old_worker_finishes() {
        let ctx = Arc::new(ServiceContext::with_settings(
            beambench_core::AppSettings::default(),
        ));
        let mut session = beambench_dsp::DspSession::connect(ControllerModel::Ruida, "mock".into());
        let job = session.frame_job();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Dsp(session));
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Dsp(job));
        // Deterministically enter the gap between old-job removal and worker exit.
        ctx.job_tick_loop_running.store(true, Ordering::Release);
        spawn_job_tick_loop(ctx.clone());
        assert_eq!(
            ctx.job
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .progress()
                .sent_lines,
            0
        );
        finish_job_tick_loop(ctx.clone());
        let deadline = Instant::now() + Duration::from_secs(3);
        while ctx.job_tick_loop_running.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "replacement job lost its worker");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ctx.job.lock().unwrap().is_none());
    }

    #[test]
    fn top_right_origin_frame_motion_and_move_to_project_point_flip_x_only() {
        let ctx = ServiceContext::new();
        let mut profile = MachineProfile::default();
        profile.bed_width_mm = 900.0;
        profile.bed_height_mm = 600.0;
        profile.origin = beambench_core::WorkspaceOrigin::TopRight;
        profile.firmware_type = "ruida".into();

        let mut project = Project::new("TopRight Frame");
        project.workspace.bed_width_mm = 900.0;
        project.workspace.bed_height_mm = 600.0;
        project.workspace.origin = beambench_core::WorkspaceOrigin::TopRight;
        let layer_id = project.ensure_default_layer();
        project.add_object(beambench_core::ProjectObject::new(
            "Sample Box",
            layer_id,
            Bounds::new(Point2D::new(100.0, 50.0), Point2D::new(150.0, 80.0)),
            beambench_core::ObjectData::Shape {
                kind: beambench_core::ShapeKind::Rectangle,
                width: 50.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.active_profile_id = Some(profile.id);
            settings.machine_profiles = vec![profile.clone()];
        }
        *ctx.project.lock().unwrap() = Some(project.clone());

        // Absolute framing maps canvas X 100..150, Y 50..80 -> machine X 750..800, Y 50..80.
        let subject = frame_subject(&project, &[]).unwrap();
        let (_frame_plan, bounds) = plan_frame_motion(
            &ctx,
            &project,
            &profile,
            "rectangular",
            &subject,
            0.0,
            3000.0,
        )
        .unwrap();
        assert!((bounds.min.x - 750.0).abs() < 1e-6);
        assert!((bounds.max.x - 800.0).abs() < 1e-6);
        assert!((bounds.min.y - 50.0).abs() < 1e-6);
        assert!((bounds.max.y - 80.0).abs() < 1e-6);

        // UserOrigin framing with TopLeft anchor at machine (200, 100) lands visual top-left
        // (machine max.x, min.y) at (200, 100), so frame spans machine X 150..200, Y 100..130.
        let mut rel_project = project.clone();
        rel_project.start_from = StartFromMode::UserOrigin;
        rel_project.user_origin = Some((200.0, 100.0));
        rel_project.job_origin = beambench_common::AnchorPoint::TopLeft;
        let (_rel_plan, rel_bounds) = plan_frame_motion(
            &ctx,
            &rel_project,
            &profile,
            "rectangular",
            &subject,
            0.0,
            3000.0,
        )
        .unwrap();
        assert!((rel_bounds.min.x - 150.0).abs() < 1e-6);
        assert!((rel_bounds.max.x - 200.0).abs() < 1e-6);
        assert!((rel_bounds.min.y - 100.0).abs() < 1e-6);
        assert!((rel_bounds.max.y - 130.0).abs() < 1e-6);

        // move_laser_to_project_point in AbsoluteCoords moves to (900 - 100, 50) = (800, 50).
        let session = beambench_dsp::DspSession::connect(ControllerModel::Ruida, "mock".into());
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Dsp(session));
        move_laser_to_project_point(
            &ctx,
            MoveLaserInput {
                x: 100.0,
                y: 50.0,
                z: None,
                feed_rate: 3000.0,
            },
        )
        .unwrap();
        let status = machine_status(&ctx).unwrap();
        assert!((status.work_position.x - 800.0).abs() < 1e-6);
        assert!((status.work_position.y - 50.0).abs() < 1e-6);
    }
}

#[cfg(test)]
mod rotary_and_lihuiyu_ergonomics_tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::layer::{Layer, OperationType};
    use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
    use beambench_core::{MachineProfile, RotaryAxis};

    #[test]
    fn gcode_rotary_test_turn_sends_laser_off_relative_move_and_restores_g90() {
        let (ctx, wire) = tests::homed_grbl_context(false);
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.rotary_enabled = true;
            profile.rotary_axis = RotaryAxis::Y;
            profile.rotary_mm_per_rotation = 62.5;
            profile.max_speed_mm_min = 900.0;
        }

        // Forward +360°
        gcode_rotary_test_turn(&ctx, 1, None, None, None).unwrap();
        {
            let state = wire.lock().unwrap();
            let tail: Vec<&str> = state
                .lines
                .iter()
                .rev()
                .take(5)
                .rev()
                .map(String::as_str)
                .collect();
            assert_eq!(tail, vec!["M5", "G21", "G91", "G1 Y62.500 F900", "G90"]);
        }

        // A second click before the next status report must not queue a turn.
        let sent = wire.lock().unwrap().lines.len();
        assert!(gcode_rotary_test_turn(&ctx, 1, None, None, None).is_err());
        assert_eq!(wire.lock().unwrap().lines.len(), sent);
        wire.lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:0.000,0.000,0.000|FS:0,0>".into());

        // Reverse -360° with reverse_override = true -> double negative = positive
        gcode_rotary_test_turn(&ctx, -1, Some(RotaryAxis::Z), Some(40.0), Some(true)).unwrap();
        {
            let state = wire.lock().unwrap();
            let tail: Vec<&str> = state
                .lines
                .iter()
                .rev()
                .take(5)
                .rev()
                .map(String::as_str)
                .collect();
            assert_eq!(tail, vec!["M5", "G21", "G91", "G1 Z40.000 F900", "G90"]);
        }

        wire.lock()
            .unwrap()
            .rx
            .push_back("<Idle|MPos:0.000,0.000,0.000|FS:0,0>".into());

        // 4th-axis A must be rejected on plain 3-axis GRBL (fail-closed)
        let err = gcode_rotary_test_turn(&ctx, 1, Some(RotaryAxis::A), Some(360.0), Some(false))
            .unwrap_err();
        assert!(err.message.contains("4th-axis A"));
    }

    #[test]
    fn quality_tests_follow_live_gcode_rules() {
        use crate::ops::quality_test::{QualityTestLaunch, quality_test_frame, quality_test_start};
        use beambench_core::QualityTestRequest;
        use beambench_core::{CustomGcodeBaseFlavor, CustomGcodeDialect};

        let (ctx, wire) = tests::homed_grbl_context(false);
        let request = QualityTestRequest::Material(Default::default());
        let set = |change: &dyn Fn(&mut MachineProfile)| {
            change(&mut ctx.settings.lock().unwrap().machine_profiles[0]);
        };
        let run = |frame: bool| {
            let launch = QualityTestLaunch::capture(&ctx);
            let result = if frame {
                quality_test_frame(&ctx, &request, launch)
            } else {
                quality_test_start(&ctx, &request, launch)
            };
            format!("{:?}", result.unwrap_err())
        };
        let sent = wire.lock().unwrap().lines.len();

        // Export-Only custom G-code never reaches the machine.
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.enabled = true;
        dialect.allow_live_streaming = false;
        set(&|profile| profile.custom_gcode_dialect = Some(dialect.clone()));
        assert!(run(false).contains("Export-Only"));
        assert!(run(true).contains("Export-Only"));

        // Neither does a dialect written for another controller family.
        let mut other = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Marlin);
        other.enabled = true;
        other.allow_live_streaming = true;
        set(&|profile| profile.custom_gcode_dialect = Some(other.clone()));
        assert!(run(false).contains("does not match the connected controller"));
        assert_eq!(wire.lock().unwrap().lines.len(), sent);

        // A held test fire is switched off before the test begins.
        set(&|profile| {
            profile.custom_gcode_dialect = None;
            profile.enable_laser_fire_button = true;
        });
        laser_fire_start(Arc::clone(&ctx), None).unwrap();
        assert!(require_test_fire_released(&ctx, "held").is_err());
        quality_test_start(&ctx, &request, QualityTestLaunch::capture(&ctx)).unwrap();
        assert!(require_test_fire_released(&ctx, "held").is_ok());
        let lines = wire.lock().unwrap().lines[sent..].to_vec();
        assert!(lines[0].starts_with("M3 S"), "{lines:?}");
        assert_eq!(lines[1], "M5");
    }

    #[test]
    fn quality_test_dwell_uses_the_connected_controllers_units() {
        use crate::ops::quality_test::{QualityTestLaunch, quality_test_start};
        use beambench_core::QualityTestRequest;

        let (ctx, wire) = tests::homed_grbl_context(false);
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.firmware_type = "marlin".into();
        }
        let mut settings = beambench_core::MaterialTestSettings::default();
        settings.enable_text = false;
        settings.enable_border = false;
        settings.sample_entry = beambench_core::CutEntry::new(OperationType::Line);
        let mut vector = beambench_core::VectorSettings::default();
        vector.start_pause_ms = 300;
        settings.sample_entry.vector_settings = Some(vector);
        quality_test_start(
            &ctx,
            &QualityTestRequest::Material(settings),
            QualityTestLaunch::capture(&ctx),
        )
        .unwrap();
        let lines = wire.lock().unwrap().lines.clone();
        let dwell: Vec<_> = lines.iter().filter(|line| line.starts_with("G4")).collect();
        assert!(!dwell.is_empty(), "{lines:?}");
        assert!(
            dwell
                .iter()
                .all(|line| *line == "G4 P0.3" || *line == "G4 P0.300"),
            "{dwell:?}"
        );
    }

    #[test]
    fn lihuiyu_stage_compiler_splits_distinct_layers_with_continuous_positions() {
        let mut project = Project::new("K40 Multi-Layer");
        project.workspace.bed_width_mm = 300.0;
        project.workspace.bed_height_mm = 200.0;
        let engrave = Layer::new("Engrave", OperationType::Line);
        let engrave_id = engrave.id;
        let cut = Layer::new("Cut", OperationType::Line);
        let cut_id = cut.id;
        project.layers.push(engrave);
        project.layers.push(cut);
        project.add_object(ProjectObject::new(
            "rect1",
            engrave_id,
            Bounds::new(Point2D::new(5.0, 5.0), Point2D::new(15.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        project.add_object(ProjectObject::new(
            "rect2",
            cut_id,
            Bounds::new(Point2D::new(20.0, 5.0), Point2D::new(30.0, 15.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        let mut profile = MachineProfile::default();
        profile.firmware_type = "lihuiyu".to_string();
        profile.bed_width_mm = 300.0;
        profile.bed_height_mm = 200.0;

        let plan = beambench_planner::build_plan(&project).unwrap();
        let unpaused =
            compile_lihuiyu_execution_plan_stages(&plan, &project, &profile, false).unwrap();
        assert_eq!(unpaused.len(), 1);

        let paused =
            compile_lihuiyu_execution_plan_stages(&plan, &project, &profile, true).unwrap();
        assert_eq!(paused.len(), 2);
        assert_eq!(
            paused[1].final_position_steps,
            unpaused[0].final_position_steps
        );
    }

    #[test]
    fn custom_gcode_dialect_export_only_refuses_live_job_and_frame_and_allows_opt_in_sync() {
        use beambench_core::{CustomGcodeBaseFlavor, CustomGcodeDialect, TransferMode};

        let (ctx, _wire) = tests::homed_grbl_context(false);
        let mut project = beambench_core::Project::new("Dialect Live Test");
        let layer = Layer::new("Cut", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        project.add_object(ProjectObject::new(
            "rect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.enabled = true;
        dialect.allow_live_streaming = false;
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles[0].transfer_mode = TransferMode::Buffered;
            settings.machine_profiles[0].custom_gcode_dialect = Some(dialect.clone());
        }

        // Export-Only refuses both start_job and frame_job.
        let job_err = start_job(&ctx).unwrap_err();
        assert!(
            job_err.message.contains("Export-Only"),
            "expected Export-Only refusal on start_job, got: {}",
            job_err.message
        );
        let frame_err = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();
        assert!(
            frame_err.message.contains("Export-Only"),
            "expected Export-Only refusal on frame_job, got: {}",
            frame_err.message
        );

        // Enabling allow_live_streaming passes live policy and forces Synchronous streaming.
        dialect.allow_live_streaming = true;
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles[0].custom_gcode_dialect = Some(dialect);
        }
        let profile = active_profile(&ctx).unwrap();
        enforce_custom_gcode_dialect_live_policy(&profile).expect("opt-in live streaming allowed");
        let cfg = crate::ops::output::build_gcode_config(&Default::default(), &profile);
        assert_eq!(cfg.transfer_mode, TransferMode::Synchronous);
        let mut cfg = cfg;
        cfg.dwell_milliseconds = true;
        let guard = ctx.session.lock().unwrap();
        let connected = guard.as_ref().unwrap();
        bind_live_gcode(&mut cfg, &profile, connected).unwrap();
        assert!(!cfg.dwell_milliseconds);
        cfg.custom_dialect.as_mut().unwrap().base_flavor = CustomGcodeBaseFlavor::Marlin;
        assert!(bind_live_gcode(&mut cfg, &profile, connected).is_err());
        let mut rotary = profile;
        rotary.rotary_enabled = true;
        rotary.rotary_axis = RotaryAxis::A;
        assert!(require_rotary_axis_support(&rotary, connected.controller_model()).is_err());
        assert!(require_rotary_axis_support(&rotary, ControllerModel::Marlin).is_ok());
    }
}

#[cfg(test)]
#[path = "machine_jcz_tests.rs"]
mod jcz_tests;
