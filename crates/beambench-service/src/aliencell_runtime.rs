//! Service runtime adapter for Aliencell X1 / X1 Lite / E1 Wi-Fi controllers.
//!
//! Enforces fail-closed safety gating: software Stop only cancels an armed job waiting
//! for the physical button (state 4) and returns `[aliencell_physical_stop_required]`
//! while a job is running or paused on the machine. Software Pause, Resume, and Jog
//! return `[aliencell_wifi_unsupported]`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use beambench_aliencell::{
    AlJobMeta, AliencellBedPhoto, AliencellError, AliencellJobPhase, AliencellMachineState,
    AliencellNetConfig, AliencellSession, AliencellSessionEvent, AliencellStopOutcome,
    DEFAULT_BED_PHOTO_PPM, PHOTO_CAPTURE_TIMEOUT, build_al, instructions_from_absolute_gcode,
};
use beambench_common::controller_choice::{
    ControllerDriverId, ExplicitControllerSelection, PositiveControllerIdentity,
};
use beambench_common::machine::{
    ControllerEvidenceState, ControllerFamily, ControllerModel, ControllerProductTier,
    DeviceCapabilities, JobProgress, JobState, MachinePosition, MachineRunState, MachineStatus,
    SessionState,
};
use beambench_core::{FinishPosition, MachineProfile, MachineProfileId};
use beambench_grbl::{GcodeConfig, generate_gcode};
use beambench_planner::ExecutionPlan;

/// Stable error code returned when software Stop is attempted while an Aliencell job is firing or paused.
pub const ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG: &str = "[aliencell_physical_stop_required]";
/// Stable error code returned when software Pause, Resume, or Jog is attempted over Aliencell Wi-Fi.
pub const ALIENCELL_WIFI_UNSUPPORTED_TAG: &str = "[aliencell_wifi_unsupported]";

fn format_aliencell_error(err: AliencellError) -> String {
    match err {
        AliencellError::Connect { host, port, source } => {
            let hint = match source.kind() {
                std::io::ErrorKind::ConnectionRefused => {
                    "Connection refused. Check the laser IP address, port and firmware support for third-party connections. A working manufacturer app alone does not confirm this service is available."
                }
                std::io::ErrorKind::TimedOut => {
                    "Connection timed out. Check that the laser is on, the address is current and both devices can communicate on the local network."
                }
                _ => return format!("no Aliencell response on {host}:{port}: {source}"),
            };
            format!("Aliencell {host} TCP port {port}: {hint} ({source})")
        }
        AliencellError::PhysicalStopRequired => {
            format!("{ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG} {err}")
        }
        AliencellError::UnsupportedOverWifi(_) => {
            format!("{ALIENCELL_WIFI_UNSUPPORTED_TAG} {err}")
        }
        other => other.to_string(),
    }
}

/// Compiled `.al` ZIP job payload ready for HTTP upload to `/ALFile/upload` + `ExecFile`.
#[derive(Debug, Clone)]
pub struct AliencellCompiledJob {
    laser_model: String,
    pub al_bytes: Vec<u8>,
    pub line_count: usize,
    pub estimated_secs: f64,
}

/// Bounding box frame trace parameters for `/Gcode/upload` (`border.gcode`) + `WalkBorder`.
#[derive(Debug, Clone)]
pub struct AliencellCompiledFrame {
    profile_id: MachineProfileId,
    laser_model: String,
    pub start_x: f64,
    pub start_y: f64,
    pub width_mm: f64,
    pub height_mm: f64,
    pub feed_mm_per_min: f64,
}

// A module can be changed without replacing the machine. The controller
// reports the fitted module, not which platform the operator installed.
fn module_area(model: &str) -> Result<(f64, f64), String> {
    let upper = model.trim().to_ascii_uppercase();
    let mut parts = upper.split('-');
    let family = parts.next().unwrap_or_default();
    let power = parts.next().unwrap_or_default();
    let (max_w, max_h) = match (family, power) {
        ("E1", "PW10" | "PW20") => (305., 305.),
        ("X1" | "X1L" | "X1LITE", "PW20" | "PW40") => (610., 465.),
        ("X1" | "X1L" | "X1LITE", "PW60") => (595., 455.),
        _ => {
            return Err(
                "Unknown Aliencell laser module. Check the fitted diode and reconnect.".into(),
            );
        }
    };
    Ok((max_w, max_h))
}

fn check_module(model: &str, [w, h]: [f64; 2]) -> Result<(), String> {
    let (max_w, max_h) = module_area(model)?;
    if !(w > 0. && h > 0. && w <= max_w && h <= max_h) {
        return Err(format!(
            "Aliencell work area exceeds {max_w} × {max_h} mm for the detected module. Select the matching head and platform."
        ));
    }
    Ok(())
}

fn check_wifi_profile(profile: &MachineProfile, model: &str) -> Result<(), String> {
    check_module(model, [profile.bed_width_mm, profile.bed_height_mm])?;
    if profile.rotary_enabled {
        return Err("Turn off rotary mode before using Aliencell Wi-Fi.".into());
    }
    if profile.origin != beambench_core::WorkspaceOrigin::TopLeft {
        return Err("Aliencell Wi-Fi requires a rear-left origin.".into());
    }
    let id = profile.preset_id.as_deref().unwrap_or_default();
    let Some([width, height]) = beambench_common::laser_catalog::aliencell_wifi_area(id) else {
        return Ok(());
    };
    let e1 = id == "aliencell_e1_wifi";
    let sixty = id.contains("_60w_");
    if e1 != model.trim().to_ascii_uppercase().starts_with("E1-")
        || sixty != (AlJobMeta::watts_from_laser_model(model) == 60.)
        || profile.bed_width_mm > width
        || profile.bed_height_mm > height
    {
        return Err("Aliencell module or platform does not match the preset. Select the matching head and bed.".into());
    }
    Ok(())
}

/// Compiles a Beam Bench [`ExecutionPlan`] into an Aliencell `.al` ZIP archive for Wi-Fi upload.
///
/// The laser reads the start corner, bed dimensions, preview PNGs, and relative `work.gcode`
/// from the `.al` archive when `ExecFile` runs with `start_x = -1, start_y = -1`.
pub fn compile_aliencell_job(
    plan: &ExecutionPlan,
    gcode_config: &GcodeConfig,
    profile: &MachineProfile,
    laser_model: &str,
) -> Result<AliencellCompiledJob, String> {
    compile_aliencell_with_instructions(plan, gcode_config, profile, laser_model)
        .map(|(job, _)| job)
}

pub(crate) fn compile_aliencell_with_instructions(
    plan: &ExecutionPlan,
    gcode_config: &GcodeConfig,
    profile: &MachineProfile,
    laser_model: &str,
) -> Result<
    (
        AliencellCompiledJob,
        Vec<beambench_aliencell::AlInstruction>,
    ),
    String,
> {
    check_wifi_profile(profile, laser_model)?;
    if !plan.failed_entries.is_empty() {
        return Err("Cannot prepare an Aliencell job with failed operations.".into());
    }
    if plan.requires_z_or_depth_passes() {
        return Err("Aliencell archives cannot represent Z stepping or 3D Sliced.".into());
    }
    if plan.has_pierce_pauses()
        || plan
            .segments
            .iter()
            .any(|seg| matches!(seg, beambench_planner::PlanSegment::Dot { .. }))
    {
        return Err(
            "Aliencell archives cannot represent Dot Mode or powered pierce pauses.".into(),
        );
    }
    // `.al` `work.gcode` appends its own park-and-home footer (`G0Z0 / G0X0Y0 / G28 / M2`),
    // so suppress GRBL's trailing return-to-origin move before computing job bounds.
    let mut al_gcode_config = gcode_config.clone();
    al_gcode_config.finish_position = FinishPosition::DontMove;
    let lines = generate_gcode(plan, &al_gcode_config)
        .map_err(|err| format!("Aliencell G-code generation failed: {err}"))?;
    if lines.is_empty() {
        return Err("Aliencell job produced no G-code commands".to_string());
    }
    let line_count = lines.len();
    let instructions = instructions_from_absolute_gcode(&lines, al_gcode_config.s_value_max)?;
    let now = chrono::Local::now();
    let meta = AlJobMeta {
        laser_model: laser_model.to_string(),
        laser_watts: AlJobMeta::watts_from_laser_model(laser_model),
        bed_width_mm: profile.bed_width_mm,
        bed_height_mm: profile.bed_height_mm,
        date: now.format("%Y-%m-%d").to_string(),
        time: now.format("%H:%M:%S").to_string(),
        software_version: env!("CARGO_PKG_VERSION").to_string(),
    };
    let al_bytes = build_al(&instructions, &meta)?;
    Ok((
        AliencellCompiledJob {
            laser_model: laser_model.to_owned(),
            al_bytes,
            line_count,
            estimated_secs: plan.estimated_duration_secs.max(0.0),
        },
        instructions,
    ))
}

/// Extracts rectangular frame bounds from an [`ExecutionPlan`] for `WalkBorder`.
pub fn compile_aliencell_frame(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    feed_mm_per_min: f64,
    laser_model: &str,
) -> Result<AliencellCompiledFrame, String> {
    check_wifi_profile(profile, laser_model)?;
    let bounds = &plan.bounds;
    if !bounds.min.x.is_finite()
        || !bounds.min.y.is_finite()
        || !bounds.max.x.is_finite()
        || !bounds.max.y.is_finite()
    {
        return Err("Aliencell frame bounds are not finite".to_string());
    }
    let width_mm = bounds.width().max(0.0);
    let height_mm = bounds.height().max(0.0);
    if bounds.min.x < -0.5
        || bounds.min.y < -0.5
        || bounds.max.x > profile.bed_width_mm + 0.5
        || bounds.max.y > profile.bed_height_mm + 0.5
    {
        return Err(format!(
            "Aliencell frame ({:.1}–{:.1} × {:.1}–{:.1} mm) extends outside the {:.0} × {:.0} mm bed",
            bounds.min.x,
            bounds.max.x,
            bounds.min.y,
            bounds.max.y,
            profile.bed_width_mm,
            profile.bed_height_mm
        ));
    }
    Ok(AliencellCompiledFrame {
        profile_id: profile.id,
        laser_model: laser_model.to_owned(),
        start_x: bounds.min.x.max(0.0),
        start_y: bounds.min.y.max(0.0),
        width_mm,
        height_mm,
        feed_mm_per_min: feed_mm_per_min.max(1.0),
    })
}

// WalkBorder acknowledges a request. Only a later status transition
// establishes that the controller entered framing and returned to idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FrameObservation {
    #[default]
    None,
    Unconfirmed,
    Accepted,
    Framing,
    ReturnedIdle,
    Refused,
    Cancelled,
}

impl FrameObservation {
    fn observe(&mut self, event: AliencellSessionEvent) {
        use AliencellMachineState::{Framing, Idle};
        use AliencellSessionEvent::{StateChanged, TaskRefused};
        *self = match (*self, event) {
            (Self::Accepted, StateChanged { state: Framing, .. }) => Self::Framing,
            (Self::Framing, StateChanged { state: Idle, .. }) => Self::ReturnedIdle,
            (Self::Accepted | Self::Framing, TaskRefused) => Self::Refused,
            (
                Self::Accepted,
                StateChanged {
                    state: Idle | AliencellMachineState::Uploading,
                    ..
                },
            ) => Self::Accepted,
            (Self::Accepted | Self::Framing, StateChanged { .. }) => Self::Unconfirmed,
            _ => *self,
        };
    }

    fn label(self) -> &'static str {
        match self {
            Self::None => "not requested",
            Self::Unconfirmed => "unconfirmed",
            Self::Accepted => "WalkBorder acknowledged, awaiting motion",
            Self::Framing => "framing state observed",
            Self::ReturnedIdle => "framing then idle observed",
            Self::Refused => "refused",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Live service-layer session wrapping [`beambench_aliencell::AliencellSession`].
pub struct AliencellRuntimeSession {
    session: AliencellSession,
    host: String,
    port: u16,
    machine_status: MachineStatus,
    frame_profile: Option<MachineProfileId>,
    last_frame: FrameObservation,
}

impl AliencellRuntimeSession {
    /// Connects to an Aliencell Wi-Fi controller on `host` using `port` as the ZMTP command port.
    pub fn connect(host: &str, port: u16) -> Result<Self, String> {
        let config = AliencellNetConfig::with_cmd_port(port);
        Self::connect_with_config(host, config)
    }

    /// Connects with explicit ports/timeouts (used by loopback integration tests).
    pub fn connect_with_config(host: &str, config: AliencellNetConfig) -> Result<Self, String> {
        let session =
            AliencellSession::connect_with_config(host, config).map_err(format_aliencell_error)?;
        let mut runtime = Self {
            host: session.host().to_string(),
            port: config.cmd_port,
            session,
            machine_status: MachineStatus::default(),
            frame_profile: None,
            last_frame: FrameObservation::None,
        };
        runtime.refresh_machine_status();
        Ok(runtime)
    }

    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::AliencellWifi
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::AliencellWifi
    }

    pub fn product_tier(&self) -> ControllerProductTier {
        let model = self.laser_model();
        if model.trim().to_ascii_uppercase().starts_with("X1") && module_area(model).is_ok() {
            ControllerProductTier::Beta
        } else {
            ControllerProductTier::Experimental
        }
    }

    pub(crate) fn frame_observation(&self, profile_id: Option<MachineProfileId>) -> &'static str {
        if self.frame_profile.is_some() && self.frame_profile == profile_id {
            self.last_frame.label()
        } else {
            FrameObservation::None.label()
        }
    }

    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        ControllerEvidenceState::Emulated
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        DeviceCapabilities::aliencell_wifi()
    }

    pub fn selection(&self) -> ExplicitControllerSelection {
        ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::AliencellWifi,
        }
    }

    pub fn detected_identity(&self) -> PositiveControllerIdentity {
        let info = self.session.info();
        let firmware_identity = if !info.laser_model.trim().is_empty() {
            Some(info.laser_model.clone())
        } else if !info.name.trim().is_empty() {
            Some(info.name.clone())
        } else {
            Some("Aliencell Wi-Fi".to_string())
        };
        let firmware_version =
            (!info.firmware_version.trim().is_empty()).then(|| info.firmware_version.clone());
        PositiveControllerIdentity {
            family: ControllerFamily::Gcode,
            model: ControllerModel::AliencellWifi,
            firmware_identity,
            firmware_version,
            evidence: vec![
                "Aliencell Wi-Fi identity confirmed over ZMTP 3.1 GetAllInfo".to_string(),
            ],
        }
    }

    pub fn session_state(&self) -> SessionState {
        if !self.session.snapshot().connected {
            return SessionState::Disconnected;
        }
        match self.session.machine_state() {
            AliencellMachineState::Idle
            | AliencellMachineState::Uploading
            | AliencellMachineState::TakingPhoto
            | AliencellMachineState::ArmedForButton
            | AliencellMachineState::Unknown(_) => SessionState::Ready,
            AliencellMachineState::Preparing
            | AliencellMachineState::Running
            | AliencellMachineState::Finishing
            | AliencellMachineState::Framing => SessionState::Running,
            AliencellMachineState::PausedByButton => SessionState::Paused,
        }
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let info = self.session.info();
        let mut map = HashMap::new();
        map.insert(
            "transport".to_string(),
            "Aliencell Wi-Fi (ZMTP 3.1)".to_string(),
        );
        map.insert("host".to_string(), self.host.clone());
        map.insert("port".to_string(), self.port.to_string());
        if !info.name.is_empty() {
            map.insert("device_name".to_string(), info.name.clone());
        }
        if !info.laser_model.is_empty() {
            map.insert("laser_model".to_string(), info.laser_model.clone());
        }
        if !info.firmware_version.is_empty() {
            map.insert(
                "firmware_version".to_string(),
                info.firmware_version.clone(),
            );
        }
        map.insert(
            "safety_notice".to_string(),
            "Software Stop, Pause, and Jog are unavailable over Wi-Fi; use the physical button or power switch on the laser."
                .to_string(),
        );
        map
    }

    pub fn endpoint_name(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn machine_status(&self) -> &MachineStatus {
        &self.machine_status
    }

    pub(crate) fn raw_state(&self) -> i32 {
        self.session.raw_state()
    }

    pub fn machine_state(&self) -> AliencellMachineState {
        self.session.machine_state()
    }

    pub fn job_phase(&self) -> AliencellJobPhase {
        self.session.job_phase()
    }

    pub fn poll(&mut self) -> Result<(), String> {
        let events = self.session.poll().map_err(format_aliencell_error)?;
        for event in events {
            self.last_frame.observe(event);
        }
        self.refresh_machine_status();
        Ok(())
    }

    pub(crate) fn refresh_idle_module(&mut self) -> Result<String, String> {
        if self.session.job_phase() == AliencellJobPhase::Unsure {
            return Err("Previous Aliencell job receipt is uncertain. Check the machine before reconnecting.".into());
        }
        let previous = self.laser_model().to_owned();
        let info = self
            .session
            .refresh_info()
            .map_err(format_aliencell_error)?;
        self.refresh_machine_status();
        if previous != info.laser_model {
            self.frame_profile = None;
            self.last_frame = FrameObservation::None;
        }
        if info.raw_state != 2 {
            return Err(
                "The Aliencell controller did not confirm idle. Check the machine before sending."
                    .into(),
            );
        }
        Ok(info.laser_model)
    }

    fn confirm_idle_module(&mut self, expected: &str) -> Result<(), String> {
        if expected.trim().is_empty() || self.refresh_idle_module()? != expected {
            return Err(
                "The Aliencell laser module changed. Check the preset and prepare the job again."
                    .into(),
            );
        }
        Ok(())
    }

    pub fn frame(&mut self, frame: &AliencellCompiledFrame) -> Result<String, String> {
        self.frame_profile = None;
        self.last_frame = FrameObservation::None;
        self.confirm_idle_module(&frame.laser_model)?;
        self.frame_profile = Some(frame.profile_id);
        self.last_frame = FrameObservation::Unconfirmed;
        let path = self
            .session
            .frame_bounds(
                frame.start_x,
                frame.start_y,
                frame.width_mm,
                frame.height_mm,
                frame.feed_mm_per_min,
            )
            .map_err(|err| {
                if matches!(err, AliencellError::DeviceRefused { .. }) {
                    self.last_frame = FrameObservation::Refused;
                }
                format_aliencell_error(err)
            })?;
        self.last_frame = FrameObservation::Accepted;
        self.refresh_machine_status();
        Ok(path)
    }

    pub fn upload_gcode_job(&mut self, filename: &str, gcode: &[u8]) -> Result<String, String> {
        let path = self
            .session
            .start_gcode_job(filename, gcode)
            .map_err(format_aliencell_error)?;
        self.refresh_machine_status();
        Ok(path)
    }

    pub fn upload_al_job(&mut self, filename: &str, al_bytes: &[u8]) -> Result<String, String> {
        let path = self
            .session
            .start_al_job(filename, al_bytes)
            .map_err(format_aliencell_error)?;
        self.refresh_machine_status();
        Ok(path)
    }

    pub fn laser_model(&self) -> &str {
        &self.session.info().laser_model
    }

    /// Stable camera identifier for storing bed overlay/alignment under the active profile.
    pub fn camera_id(&self) -> String {
        "aliencell:bed".to_string()
    }

    /// Triggers `TakePhoto`, waits for completion, and downloads the stitched/scaled bed JPEG.
    pub fn capture_camera(
        &mut self,
        bed_width_mm: f64,
        bed_height_mm: f64,
    ) -> Result<AliencellBedPhoto, String> {
        self.capture_camera_with_options(
            bed_width_mm,
            bed_height_mm,
            DEFAULT_BED_PHOTO_PPM,
            PHOTO_CAPTURE_TIMEOUT,
        )
    }

    pub fn capture_camera_with_options(
        &mut self,
        bed_width_mm: f64,
        bed_height_mm: f64,
        ppm: f64,
        timeout: Duration,
    ) -> Result<AliencellBedPhoto, String> {
        let result = self
            .session
            .capture_bed_photo(bed_width_mm, bed_height_mm, ppm, timeout)
            .map_err(format_aliencell_error);
        self.refresh_machine_status();
        result
    }

    pub fn stop(&mut self) -> Result<AliencellStopOutcome, String> {
        let result = self.session.stop().map_err(format_aliencell_error);
        self.refresh_machine_status();
        result
    }

    pub fn emergency_stop(&mut self) -> Result<(), String> {
        self.stop().map(|_| ())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.session.pause().map_err(format_aliencell_error)
    }

    pub fn resume(&mut self) -> Result<(), String> {
        self.session.resume().map_err(format_aliencell_error)
    }

    pub fn jog(&mut self, dx_mm: f64, dy_mm: f64, feed_mm_per_min: f64) -> Result<(), String> {
        self.session
            .jog(dx_mm, dy_mm, feed_mm_per_min)
            .map_err(format_aliencell_error)
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        // A device waiting for the start button can still fire after the
        // socket closes. Disarm it or surface physical-stop guidance.
        let stopped = self.emergency_stop();
        self.session.disconnect();
        self.refresh_machine_status();
        stopped
    }

    fn refresh_machine_status(&mut self) {
        self.machine_status.run_state = match self.session.machine_state() {
            AliencellMachineState::Preparing
            | AliencellMachineState::Running
            | AliencellMachineState::Finishing
            | AliencellMachineState::Framing => MachineRunState::Run,
            AliencellMachineState::PausedByButton => MachineRunState::Hold,
            AliencellMachineState::Idle
            | AliencellMachineState::Uploading
            | AliencellMachineState::TakingPhoto
            | AliencellMachineState::ArmedForButton
            | AliencellMachineState::Unknown(_) => MachineRunState::Idle,
        };
        if let Some((x, y)) = self.session.beam_position() {
            let pos = MachinePosition { x, y, z: 0.0 };
            self.machine_status.machine_position = pos;
            self.machine_status.work_position = pos;
        }
    }
}

/// Active job or frame handle for an Aliencell Wi-Fi controller.
pub struct AliencellRuntimeJob {
    is_frame: bool,
    total_lines: usize,
    started_at: Instant,
    state: JobState,
    seen_active: bool,
    error_message: Option<String>,
    planned_duration_secs: Option<f64>,
}

impl AliencellRuntimeJob {
    pub fn start_job(
        compiled: &AliencellCompiledJob,
        session: &mut AliencellRuntimeSession,
        planned_duration_secs: Option<f64>,
    ) -> Result<Self, String> {
        session.confirm_idle_module(&compiled.laser_model)?;
        session.upload_al_job("BeamBench.al", &compiled.al_bytes)?;
        Ok(Self {
            is_frame: false,
            total_lines: compiled.line_count.max(1),
            started_at: Instant::now(),
            state: JobState::ReadyToRun,
            seen_active: false,
            error_message: None,
            planned_duration_secs: planned_duration_secs
                .or(Some(compiled.estimated_secs))
                .filter(|v| *v > 0.0),
        })
    }

    pub fn start_frame(
        frame: &AliencellCompiledFrame,
        session: &mut AliencellRuntimeSession,
    ) -> Result<Self, String> {
        session.frame(frame)?;
        Ok(Self {
            is_frame: true,
            total_lines: 1,
            started_at: Instant::now(),
            state: JobState::Running,
            seen_active: false,
            error_message: None,
            planned_duration_secs: Some(
                120.0 * (frame.width_mm + frame.height_mm) / frame.feed_mm_per_min.max(1.0),
            ),
        })
    }

    pub fn progress(&self) -> JobProgress {
        let elapsed_secs = self.started_at.elapsed().as_secs_f64();
        let completed = self.state == JobState::Completed;
        let estimated_remaining_secs = if matches!(self.state, JobState::ReadyToRun) {
            self.planned_duration_secs.unwrap_or(0.0)
        } else if completed || matches!(self.state, JobState::Failed | JobState::Cancelled) {
            0.0
        } else {
            self.planned_duration_secs
                .map(|planned| (planned - elapsed_secs).max(0.0))
                .unwrap_or(0.0)
        };
        let acknowledged_lines = if completed { self.total_lines } else { 0 };
        JobProgress {
            state: self.state,
            grbl_pause: None,
            total_lines: self.total_lines,
            queued_lines: 0,
            sent_lines: self.total_lines,
            acknowledged_lines,
            elapsed_secs,
            estimated_remaining_secs,
            buffer_fill_bytes: 0,
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            depth_pass: None,
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }

    pub fn tick(&mut self, session: &mut AliencellRuntimeSession) -> JobProgress {
        if matches!(
            self.state,
            JobState::Completed | JobState::Failed | JobState::Cancelled
        ) {
            return self.progress();
        }
        if let Err(err) = session.poll() {
            if self.is_frame {
                session.last_frame = FrameObservation::Unconfirmed;
            }
            self.state = JobState::Failed;
            self.error_message = Some(err);
            return self.progress();
        }

        if self.is_frame {
            match session.last_frame {
                FrameObservation::ReturnedIdle => {
                    self.state = JobState::Completed;
                }
                FrameObservation::Refused => {
                    self.state = JobState::Failed;
                    self.error_message = Some("The Aliencell controller refused the frame.".into());
                }
                FrameObservation::Accepted
                    if self.started_at.elapsed() >= Duration::from_secs(15) =>
                {
                    session.last_frame = FrameObservation::Unconfirmed;
                    self.state = JobState::Failed;
                    self.error_message = Some("The laser acknowledged framing but did not report motion. Check the laser before retrying.".into());
                }
                // Allow for positioning and acceleration. A lost idle event
                // must never imply completion or keep the job running forever.
                FrameObservation::Framing
                    if self.started_at.elapsed().as_secs_f64()
                        > 60.0 + 2.0 * self.planned_duration_secs.unwrap_or_default() =>
                {
                    session.last_frame = FrameObservation::Unconfirmed;
                    self.state = JobState::Failed;
                    self.error_message = Some("The laser did not report idle after framing. Check the laser before continuing.".into());
                }
                FrameObservation::None | FrameObservation::Unconfirmed => {
                    self.state = JobState::Failed;
                    self.error_message = Some("Aliencell framing could not be confirmed. Check the laser before continuing.".into());
                }
                _ => {}
            }
            return self.progress();
        }

        match (session.machine_state(), session.job_phase()) {
            (AliencellMachineState::ArmedForButton, _) | (_, AliencellJobPhase::ArmedForButton) => {
                self.state = JobState::ReadyToRun;
            }
            (AliencellMachineState::Preparing, _)
            | (AliencellMachineState::Running, _)
            | (AliencellMachineState::Finishing, _) => {
                self.seen_active = true;
                self.state = JobState::Running;
            }
            (AliencellMachineState::PausedByButton, _) => {
                self.seen_active = true;
                self.state = JobState::Paused;
            }
            (AliencellMachineState::Idle, AliencellJobPhase::None) => {
                self.state = if self.seen_active {
                    JobState::Completed
                } else {
                    JobState::Cancelled
                };
            }
            _ => {}
        }
        self.progress()
    }

    pub fn cancel(&mut self, session: &mut AliencellRuntimeSession) -> Result<JobProgress, String> {
        if let Err(err) = session.stop() {
            match session.machine_state() {
                AliencellMachineState::Preparing
                | AliencellMachineState::Running
                | AliencellMachineState::Finishing => {
                    self.seen_active = true;
                    self.state = JobState::Running;
                }
                AliencellMachineState::PausedByButton => {
                    self.seen_active = true;
                    self.state = JobState::Paused;
                }
                _ => {}
            }
            return Err(err);
        }
        if self.is_frame {
            session.last_frame = FrameObservation::Cancelled;
        }
        self.state = JobState::Cancelled;
        Ok(self.progress())
    }

    pub fn pause(&mut self, session: &mut AliencellRuntimeSession) -> Result<JobProgress, String> {
        session.pause()?;
        Ok(self.progress())
    }

    pub fn resume(&mut self, session: &mut AliencellRuntimeSession) -> Result<JobProgress, String> {
        session.resume()?;
        Ok(self.progress())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use beambench_aliencell::mock::VirtualAliencell;

    use super::*;

    #[test]
    fn wifi_diagnostics_distinguish_refusal_from_timeout_on_the_attempted_port() {
        use std::io::ErrorKind;
        for (kind, port, hint) in [
            (ErrorKind::ConnectionRefused, 6688, "Connection refused"),
            (ErrorKind::TimedOut, 6699, "Connection timed out"),
        ] {
            let error = format_aliencell_error(AliencellError::Connect {
                host: "192.0.2.1".into(),
                port,
                source: kind.into(),
            });
            assert!(error.contains(&format!("192.0.2.1 TCP port {port}: {hint}")));
        }
    }

    fn wait_for_tick(
        job: &mut AliencellRuntimeJob,
        session: &mut AliencellRuntimeSession,
        expected: JobState,
    ) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let progress = job.tick(session);
            if progress.state == expected {
                return;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        panic!(
            "timed out waiting for job state {expected:?}; last={:?}",
            job.progress().state
        );
    }

    #[test]
    fn loopback_connect_status_frame_upload_and_running_stop_refusal() {
        let mock = VirtualAliencell::start().expect("start VirtualAliencell");
        let mut session = AliencellRuntimeSession::connect_with_config(mock.host(), mock.config())
            .expect("connect AliencellRuntimeSession");

        assert_eq!(session.driver(), ControllerDriverId::AliencellWifi);
        assert_eq!(session.controller_model(), ControllerModel::AliencellWifi);
        assert_eq!(session.product_tier(), ControllerProductTier::Beta);
        assert!(!session.capabilities().can_jog);
        assert!(!session.capabilities().can_pause_resume);
        assert!(session.capabilities().can_frame);
        assert!(session.capabilities().can_run_job);

        // Verify position polling applies cross_offset (25.5 - 10.5 = 15.0, 15.75 - (-4.25) = 20.0).
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            session.poll().expect("poll status");
            let pos = session.machine_status().machine_position;
            if (pos.x - 15.0).abs() < 1e-6 && (pos.y - 20.0).abs() < 1e-6 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!((session.machine_status().machine_position.x - 15.0).abs() < 1e-6);
        assert!((session.machine_status().machine_position.y - 20.0).abs() < 1e-6);

        // Unsupported Wi-Fi operations return [aliencell_wifi_unsupported].
        let jog_err = session
            .jog(5.0, 0.0, 3000.0)
            .expect_err("jog must fail closed");
        assert!(jog_err.contains(ALIENCELL_WIFI_UNSUPPORTED_TAG));

        // Frame using WalkBorder, then return mock to Idle.
        let frame = AliencellCompiledFrame {
            profile_id: MachineProfileId::new(),
            laser_model: session.laser_model().to_owned(),
            start_x: 10.0,
            start_y: 10.0,
            width_mm: 30.0,
            height_mm: 20.0,
            feed_mm_per_min: 9000.0,
        };
        let mut frame_job =
            AliencellRuntimeJob::start_frame(&frame, &mut session).expect("start frame");
        assert_eq!(frame_job.progress().state, JobState::Running);
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.last_frame != FrameObservation::Framing {
            frame_job.tick(&mut session);
            assert!(Instant::now() < deadline, "frame status missing");
            std::thread::sleep(Duration::from_millis(15));
        }
        mock.set_raw_state(2);
        wait_for_tick(&mut frame_job, &mut session, JobState::Completed);

        // Upload & arm an `.al` job, then cancel cleanly while armed (state 4).
        let compiled = compile_test_al_job(session.laser_model());
        assert_eq!(&compiled.al_bytes[..4], b"PK\x03\x04");
        let mut armed_job =
            AliencellRuntimeJob::start_job(&compiled, &mut session, Some(5.0)).expect("arm job");
        assert_eq!(armed_job.progress().state, JobState::ReadyToRun);
        assert!(
            mock.uploaded_files()
                .iter()
                .any(|f| f.endpoint == "/ALFile/upload"),
            "Aliencell Wi-Fi jobs must upload `.al` archives to /ALFile/upload"
        );
        let cancelled = armed_job
            .cancel(&mut session)
            .expect("cancel armed job before firing");
        assert_eq!(cancelled.state, JobState::Cancelled);

        // Upload & arm again, advance through button press (5 -> auto CancelReadyTask -> 6 Running).
        let mut running_job = AliencellRuntimeJob::start_job(&compiled, &mut session, Some(5.0))
            .expect("arm second job");
        mock.set_raw_state(5);
        wait_for_tick(&mut running_job, &mut session, JobState::Running);
        mock.set_raw_state(6);
        wait_for_tick(&mut running_job, &mut session, JobState::Running);

        // Software pause/resume must return [aliencell_wifi_unsupported].
        let pause_err = running_job
            .pause(&mut session)
            .expect_err("pause must fail closed");
        assert!(pause_err.contains(ALIENCELL_WIFI_UNSUPPORTED_TAG));
        let resume_err = running_job
            .resume(&mut session)
            .expect_err("resume must fail closed");
        assert!(resume_err.contains(ALIENCELL_WIFI_UNSUPPORTED_TAG));

        // Software Stop / Emergency Stop MUST refuse with [aliencell_physical_stop_required]!
        let cancel_err = running_job
            .cancel(&mut session)
            .expect_err("cancel MUST fail closed while running");
        assert!(cancel_err.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG));
        assert_eq!(running_job.progress().state, JobState::Running);

        let estop_err = session
            .emergency_stop()
            .expect_err("emergency_stop MUST fail closed while running");
        assert!(estop_err.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG));
    }

    #[test]
    fn disconnect_cancels_armed_job_and_reports_unconfirmed_physical_stop() {
        for running in [true, false] {
            let mock = VirtualAliencell::start().unwrap();
            let mut session =
                AliencellRuntimeSession::connect_with_config(mock.host(), mock.config()).unwrap();
            let compiled = compile_test_al_job(session.laser_model());
            let _job = AliencellRuntimeJob::start_job(&compiled, &mut session, None).unwrap();
            if running {
                mock.set_raw_state(6);
                assert!(
                    session
                        .disconnect()
                        .unwrap_err()
                        .contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG)
                );
            } else {
                session.disconnect().unwrap();
                assert_eq!(mock.state().lock().unwrap().raw_state, 2);
            }
        }
    }

    #[test]
    fn loopback_cancel_fails_closed_when_armed_job_silently_enters_running() {
        let mock = VirtualAliencell::start().expect("start VirtualAliencell");
        let mut session = AliencellRuntimeSession::connect_with_config(mock.host(), mock.config())
            .expect("connect AliencellRuntimeSession");

        let compiled = compile_test_al_job(session.laser_model());
        let mut armed_job =
            AliencellRuntimeJob::start_job(&compiled, &mut session, Some(5.0)).expect("arm job");
        assert_eq!(armed_job.progress().state, JobState::ReadyToRun);

        // Simulate physical button press transitioning to Running (6) without PUB delivery.
        {
            let state = mock.state();
            let mut guard = state.lock().unwrap();
            guard.suppress_feed_status = true;
            guard.raw_state = 6;
        }

        let cancel_err = armed_job
            .cancel(&mut session)
            .expect_err("cancel MUST query live GetAllInfo and fail closed");
        assert!(cancel_err.contains(ALIENCELL_PHYSICAL_STOP_REQUIRED_TAG));
        assert_eq!(armed_job.progress().state, JobState::Running);
        assert_eq!(session.machine_status().run_state, MachineRunState::Run);
    }

    #[test]
    fn frame_status_must_follow_the_current_request_even_when_batched() {
        let mut evidence = FrameObservation::None;
        let start = AliencellSessionEvent::StateChanged {
            previous_raw: 2,
            raw: 11,
            state: AliencellMachineState::Framing,
        };
        let idle = AliencellSessionEvent::StateChanged {
            previous_raw: 11,
            raw: 2,
            state: AliencellMachineState::Idle,
        };
        evidence.observe(start.clone());
        assert_eq!(evidence, FrameObservation::None);
        evidence = FrameObservation::Accepted;
        evidence.observe(idle.clone());
        assert_eq!(evidence, FrameObservation::Accepted);
        for event in [start.clone(), idle] {
            evidence.observe(event);
        }
        assert_eq!(evidence, FrameObservation::ReturnedIdle);
        evidence = FrameObservation::Accepted;
        evidence.observe(AliencellSessionEvent::TaskRefused);
        evidence.observe(start);
        assert_eq!(evidence, FrameObservation::Refused);
    }

    #[test]
    fn e1_frame_needs_observed_motion_and_never_executes_a_job() {
        let mock = VirtualAliencell::start().unwrap();
        {
            let state = mock.state();
            let mut state = state.lock().unwrap();
            state.laser_model = "E1-PW10-01".into();
            state.suppress_feed_status = true;
        }
        let mut session =
            AliencellRuntimeSession::connect_with_config(mock.host(), mock.config()).unwrap();
        assert_eq!(session.product_tier(), ControllerProductTier::Experimental);
        let profile = crate::ops::profiles::profile_from_preset_for_test("aliencell_e1_wifi");
        let plan = beambench_planner::build_frame_plan(
            &beambench_common::geometry::Bounds::new(
                beambench_common::geometry::Point2D::new(2., 4.),
                beambench_common::geometry::Point2D::new(8., 12.),
            ),
            0.,
            600.,
        );
        let frame = compile_aliencell_frame(&plan, &profile, 600., session.laser_model()).unwrap();
        assert!(mock.uploaded_files().is_empty());
        let mut job = AliencellRuntimeJob::start_frame(&frame, &mut session).unwrap();
        assert_eq!(job.tick(&mut session).state, JobState::Running);
        assert!(
            session
                .frame_observation(Some(profile.id))
                .contains("acknowledged")
        );
        assert_eq!(
            session.frame_observation(Some(MachineProfileId::new())),
            "not requested"
        );
        job.started_at -= Duration::from_secs(20);
        assert_eq!(job.tick(&mut session).state, JobState::Failed);
        assert_eq!(session.frame_observation(Some(profile.id)), "unconfirmed");
        assert_eq!(mock.uploaded_files().len(), 1);
        assert_eq!(mock.uploaded_files()[0].endpoint, "/Gcode/upload");
        assert_eq!(mock.asked_commands(), ["WalkBorder"]);
        mock.set_raw_state(2);
        mock.state().lock().unwrap().suppress_feed_status = false;
        let mut job = AliencellRuntimeJob::start_frame(&frame, &mut session).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.last_frame != FrameObservation::Framing {
            job.tick(&mut session);
            assert!(Instant::now() < deadline, "frame status missing");
        }
        assert!(job.cancel(&mut session).is_err());
        assert_eq!(job.progress().state, JobState::Running);
        job.started_at -= Duration::from_secs(120);
        assert_eq!(job.tick(&mut session).state, JobState::Failed);
        assert_eq!(session.frame_observation(Some(profile.id)), "unconfirmed");
        assert!(AliencellRuntimeJob::start_frame(&frame, &mut session).is_err());
        assert_eq!(session.frame_observation(Some(profile.id)), "not requested");
        mock.set_raw_state(2);
        mock.state().lock().unwrap().refuse_command = Some("WalkBorder".into());
        assert!(AliencellRuntimeJob::start_frame(&frame, &mut session).is_err());
        assert_eq!(session.frame_observation(Some(profile.id)), "refused");
        assert!(!mock.asked_commands().iter().any(|cmd| cmd == "ExecFile"));
    }

    #[test]
    fn aliencell_module_change_invalidates_both_prepared_transfers() {
        let mock = beambench_aliencell::mock::VirtualAliencell::start().unwrap();
        let mut session =
            AliencellRuntimeSession::connect_with_config(mock.host(), mock.config()).unwrap();
        let job = compile_test_al_job(session.laser_model());
        let frame = AliencellCompiledFrame {
            profile_id: MachineProfileId::new(),
            laser_model: session.laser_model().to_owned(),
            start_x: 1.,
            start_y: 1.,
            width_mm: 10.,
            height_mm: 10.,
            feed_mm_per_min: 9000.,
        };
        mock.state().lock().unwrap().laser_model = "X1-PW60-01".into();
        assert!(session.frame(&frame).is_err());
        assert!(session.frame(&frame).is_err());
        assert!(AliencellRuntimeJob::start_job(&job, &mut session, None).is_err());
        assert!(mock.uploaded_files().is_empty());
    }

    #[test]
    fn aliencell_presets_guard_head_platform_and_origin() {
        for (id, w, h, model, wrong) in [
            (
                "aliencell_x1_lite_wifi",
                610.,
                465.,
                "X1-PW40-01",
                "E1-PW20-01",
            ),
            (
                "aliencell_x1_base_wifi",
                593.,
                465.,
                "X1-PW20-01",
                "X1-PW60-01",
            ),
            (
                "aliencell_x1_lite_60w_base_wifi",
                581.,
                455.,
                "X1L-PW60-01",
                "X1L-PW40-01",
            ),
            (
                "aliencell_x1_60w_wifi",
                595.,
                455.,
                "X1-PW60-01",
                "X1-PW20-01",
            ),
            ("aliencell_e1_wifi", 305., 305., "E1-PW10-01", "E1-PW3-01"),
        ] {
            let mut p = MachineProfile {
                preset_id: Some(id.into()),
                bed_width_mm: w,
                bed_height_mm: h,
                origin: beambench_core::WorkspaceOrigin::TopLeft,
                ..Default::default()
            };
            check_wifi_profile(&p, model).unwrap();
            assert!(check_wifi_profile(&p, wrong).is_err());
            p.bed_width_mm += 1.;
            assert!(check_wifi_profile(&p, model).is_err());
            p.bed_width_mm = w;
            p.rotary_enabled = true;
            assert!(check_wifi_profile(&p, model).is_err());
            p.rotary_enabled = false;
            p.origin = beambench_core::WorkspaceOrigin::BottomLeft;
            assert!(check_wifi_profile(&p, model).is_err());
            p.preset_id = None;
            assert!(check_wifi_profile(&p, model).is_err());
        }
    }

    #[test]
    fn aliencell_module_limits_guard_jobs_and_frames() {
        for (model, bed) in [
            ("X1-PW60-01", [595., 455.]),
            ("X1-PW20-01", [610., 465.]),
            ("E1-PW20-01", [305., 305.]),
        ] {
            check_module(model, bed).unwrap();
            assert!(check_module(model, [bed[0] + 1., bed[1]]).is_err());
            assert!(check_module(model, [bed[0], bed[1] + 1.]).is_err());
        }
        for model in [
            "",
            "Other-PW20",
            "X1-PW20x",
            "E1-PW3-01",
            "E1-PW60-01",
            "X1-PW10-01",
        ] {
            assert!(check_module(model, [610., 465.]).is_err());
        }
    }

    fn compile_test_al_job(laser_model: &str) -> AliencellCompiledJob {
        use beambench_common::geometry::{Bounds, Point2D};
        use beambench_planner::PlanSegment;

        let mut profile = MachineProfile::default();
        profile.origin = beambench_core::WorkspaceOrigin::TopLeft;
        profile.bed_width_mm = 610.0;
        profile.bed_height_mm = 465.0;
        let polyline = vec![
            Point2D::new(20.0, 20.0),
            Point2D::new(60.0, 20.0),
            Point2D::new(60.0, 50.0),
            Point2D::new(20.0, 50.0),
        ];
        let plan = ExecutionPlan {
            id: uuid::Uuid::new_v4(),
            project_id: uuid::Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: chrono::Utc::now(),
            bounds: Bounds {
                min: Point2D::new(20.0, 20.0),
                max: Point2D::new(60.0, 50.0),
            },
            total_distance_mm: 140.0,
            estimated_duration_secs: 5.0,
            segments: vec![PlanSegment::Vector {
                polyline,
                closed: true,
                power_percent: 30.0,
                speed_mm_min: 3000.0,
                layer_id: "layer-1".to_string(),
                cut_entry_id: "entry-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
                wait: Default::default(),
            }],
            layer_order: vec!["layer-1".to_string()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };
        let mut unsupported = plan.clone();
        unsupported.segments[0].wait_mut().unwrap().start_pause_ms = 20;
        assert!(
            compile_aliencell_job(&unsupported, &GcodeConfig::default(), &profile, laser_model)
                .is_err()
        );
        unsupported.segments.push(PlanSegment::Dot {
            points: vec![Point2D::new(10., 20.)],
            dot_time_ms: 10.,
            speed_mm_min: 1000.,
            power_percent: 50.,
            layer_id: "l".into(),
            cut_entry_id: "e".into(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        });
        unsupported.segments.remove(0);
        assert!(
            compile_aliencell_job(&unsupported, &GcodeConfig::default(), &profile, laser_model)
                .is_err()
        );
        compile_aliencell_job(&plan, &GcodeConfig::default(), &profile, laser_model)
            .expect("compile .al job")
    }

    #[test]
    fn loopback_capture_camera_returns_valid_jpeg() {
        let mut combined_jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut combined_jpg)
            .encode_image(&image::RgbImage::from_pixel(
                64,
                48,
                image::Rgb([80, 160, 200]),
            ))
            .unwrap();
        let mock = VirtualAliencell::start().expect("start VirtualAliencell");
        mock.state()
            .lock()
            .unwrap()
            .named_photos
            .insert("combined.jpg".into(), combined_jpg);

        let mut session = AliencellRuntimeSession::connect_with_config(mock.host(), mock.config())
            .expect("connect AliencellRuntimeSession");
        let photo = session
            .capture_camera_with_options(305.0, 305.0, 0.5, Duration::from_secs(5))
            .expect("capture Aliencell camera");
        assert!(!photo.stitched_dual_camera);
        assert_eq!(session.camera_id(), "aliencell:bed");
        let img = image::load_from_memory(&photo.jpeg_bytes).expect("decode captured jpeg");
        assert_eq!((img.width(), img.height()), (153, 153));
    }
}
