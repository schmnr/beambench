use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant};

use beambench_common::ConsoleEntry;
use beambench_common::controller_choice::{
    ControllerConnectionEndpoint, ControllerDriverId, ControllerSelection,
    ExplicitControllerSelection, PositiveControllerIdentity, ResolvedControllerChoice,
};
use beambench_common::machine::{
    ControllerEvidenceState, ControllerFamily, ControllerModel, ControllerProductTier,
    DeviceCapabilities, DeviceIdentity, JobProgress, JobState, MachinePosition, MachineRunState,
    MachineStatus, SessionState, TransportKind,
};
use beambench_dsp::{DspJob, DspSession};
use beambench_galvo::{GalvoJob, GalvoSession};

use crate::jcz_runtime::{JczRuntimeJob, JczRuntimeSession};
use beambench_grbl::{
    FluidNcNetworkAdapter, FluidNcSerialAdapter, GrblFamilyAdapter, GrblFamilyIdentityProbeResult,
    GrblHalNetworkAdapter, GrblHalSerialAdapter, GrblJogStrategy, GrblSession,
    firmware_requires_g91_jog_fallback,
};
use beambench_marlin::{
    MarlinIdentityProbeResult, MarlinLaserMode, MarlinPowerScale, MarlinSerialAdapter,
    MarlinSerialSession, MarlinSessionError, MarlinSessionState, SnapmakerSerialAdapter,
};
use beambench_smoothieware::{
    SmoothiewareIdentityProbeResult, SmoothiewareSerialAdapter, SmoothiewareSerialSession,
    SmoothiewareSessionState,
};
use beambench_streamer::JobController;

use crate::{
    aliencell_runtime::{AliencellRuntimeJob, AliencellRuntimeSession},
    lihuiyu_runtime::{LihuiyuRuntimeJob, LihuiyuRuntimeSession},
    ruida_runtime::{RuidaRuntimeJob, RuidaRuntimeSession},
    xtool_d1_runtime::{XToolD1RuntimeJob, XToolD1RuntimeSession},
    xtool_runtime::{XToolM1RuntimeJob, XToolM1RuntimeSession},
    xtool_v2_runtime::{XToolV2RuntimeJob, XToolV2RuntimeSession},
};

pub(crate) fn laserpecker_capabilities() -> DeviceCapabilities {
    let mut capabilities = DeviceCapabilities::experimental_named_grbl_family();
    // LaserPecker accessory modes require vendor-specific mode commands.
    capabilities.supports_rotary = false;
    capabilities
}

fn grbl_capabilities() -> DeviceCapabilities {
    DeviceCapabilities::legacy_grbl()
}

fn dsp_capabilities() -> DeviceCapabilities {
    DeviceCapabilities::default()
}

fn galvo_capabilities() -> DeviceCapabilities {
    DeviceCapabilities::default()
}

/// Runtime policy carried alongside the shared GRBL protocol session.
///
/// This keeps the adapter implementation separate from the identity and
/// capability claims made for the connected controller. An explicit
/// Experimental fallback can therefore use GRBL-compatible wire commands
/// without being mislabeled as a stock GRBL controller.
pub struct GrblRuntimeSession {
    session: GrblSession,
    driver: ControllerDriverId,
    selection: ExplicitControllerSelection,
    detected_identity: Option<PositiveControllerIdentity>,
    controller_model: ControllerModel,
    capabilities: DeviceCapabilities,
    base_can_jog_continuous: bool,
    product_tier: Option<ControllerProductTier>,
    evidence_state: Option<ControllerEvidenceState>,
    experimental_mode: bool,
    transport_kind: TransportKind,
}

impl GrblRuntimeSession {
    pub fn legacy(session: GrblSession) -> Self {
        let capabilities = grbl_capabilities();
        let base_can_jog_continuous = capabilities.can_jog_continuous;
        Self {
            session,
            driver: ControllerDriverId::Grbl,
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            detected_identity: None,
            controller_model: ControllerModel::Grbl,
            capabilities,
            base_can_jog_continuous,
            product_tier: None,
            evidence_state: None,
            experimental_mode: false,
            transport_kind: TransportKind::Serial,
        }
    }

    pub fn from_choice(session: GrblSession, choice: &ResolvedControllerChoice) -> Self {
        Self::from_choice_with_transport(session, choice, TransportKind::Serial)
    }

    pub fn from_choice_with_transport(
        session: GrblSession,
        choice: &ResolvedControllerChoice,
        transport_kind: TransportKind,
    ) -> Self {
        let controller_model = choice
            .detected_identity
            .as_ref()
            .map(|identity| identity.model)
            .unwrap_or_else(|| {
                if choice.selection.is_generic() {
                    return ControllerModel::Unknown;
                }
                match choice.driver {
                    ControllerDriverId::Grbl => ControllerModel::Grbl,
                    ControllerDriverId::FluidNc => ControllerModel::FluidNc,
                    ControllerDriverId::GrblHal => ControllerModel::GrblHal,
                    ControllerDriverId::LaserPecker => ControllerModel::LaserPecker,
                    ControllerDriverId::XToolM1 => ControllerModel::XToolM1,
                    ControllerDriverId::XToolD1 => ControllerModel::XToolD1,
                    ControllerDriverId::XToolV2 => ControllerModel::XToolV2,
                    ControllerDriverId::Marlin => ControllerModel::Marlin,
                    ControllerDriverId::Snapmaker => ControllerModel::Snapmaker,
                    ControllerDriverId::Smoothieware => ControllerModel::Smoothieware,
                    ControllerDriverId::Ruida => ControllerModel::Ruida,
                    ControllerDriverId::Lihuiyu => ControllerModel::LihuiyuM2Nano,
                    ControllerDriverId::JczGalvo => ControllerModel::JczLmc,
                    ControllerDriverId::AliencellWifi => ControllerModel::AliencellWifi,
                    ControllerDriverId::Unknown => ControllerModel::Unknown,
                }
            });
        let adapter_descriptor = match (choice.driver, transport_kind) {
            (ControllerDriverId::FluidNc, TransportKind::Serial) => {
                Some(FluidNcSerialAdapter::new().descriptor())
            }
            (ControllerDriverId::FluidNc, TransportKind::Tcp) => {
                Some(FluidNcNetworkAdapter::new().descriptor())
            }
            (ControllerDriverId::GrblHal, TransportKind::Serial) => {
                Some(GrblHalSerialAdapter::new().descriptor())
            }
            (ControllerDriverId::GrblHal, TransportKind::Tcp) => {
                Some(GrblHalNetworkAdapter::new().descriptor())
            }
            _ => None,
        };
        let experimental_mode = choice.requires_experimental_mode
            || adapter_descriptor.as_ref().is_some_and(|descriptor| {
                descriptor.product_tier == ControllerProductTier::Experimental
            });
        let capabilities = match choice.driver {
            ControllerDriverId::FluidNc | ControllerDriverId::GrblHal
                if choice.requires_experimental_compatibility_handshake =>
            {
                DeviceCapabilities::experimental_grbl_compatible()
            }
            ControllerDriverId::FluidNc | ControllerDriverId::GrblHal => adapter_descriptor
                .as_ref()
                .map(|descriptor| descriptor.capabilities.clone())
                .unwrap_or_else(DeviceCapabilities::disabled),
            ControllerDriverId::Grbl
                if experimental_mode
                    || choice.selection.is_generic()
                    || choice.requires_experimental_compatibility_handshake =>
            {
                DeviceCapabilities::experimental_grbl_compatible()
            }
            ControllerDriverId::LaserPecker => laserpecker_capabilities(),
            ControllerDriverId::Grbl => grbl_capabilities(),
            ControllerDriverId::Marlin
            | ControllerDriverId::Snapmaker
            | ControllerDriverId::Smoothieware
            | ControllerDriverId::Ruida
            | ControllerDriverId::Lihuiyu
            | ControllerDriverId::JczGalvo
            | ControllerDriverId::XToolD1
            | ControllerDriverId::XToolM1
            | ControllerDriverId::XToolV2
            | ControllerDriverId::AliencellWifi
            | ControllerDriverId::Unknown => DeviceCapabilities::disabled(),
        };
        let (product_tier, evidence_state) = if experimental_mode {
            (
                Some(ControllerProductTier::Experimental),
                Some(ControllerEvidenceState::Emulated),
            )
        } else if let Some(descriptor) = adapter_descriptor {
            (
                Some(descriptor.product_tier),
                Some(descriptor.evidence_state),
            )
        } else if choice.driver == ControllerDriverId::LaserPecker
            || choice.selection.is_generic()
            || transport_kind == TransportKind::Tcp
        {
            (
                Some(ControllerProductTier::Beta),
                Some(ControllerEvidenceState::Emulated),
            )
        } else {
            (None, None)
        };
        let base_can_jog_continuous = capabilities.can_jog_continuous;
        Self {
            session,
            driver: choice.driver,
            selection: choice.selection.clone(),
            detected_identity: choice.detected_identity.clone(),
            controller_model,
            capabilities,
            base_can_jog_continuous,
            product_tier,
            evidence_state,
            experimental_mode,
            transport_kind,
        }
    }

    /// Apply the profile's GRBL jog mode to this runtime session, updating
    /// both the underlying jog command strategy and `can_jog_continuous`.
    pub fn apply_jog_mode(&mut self, mode: beambench_core::GrblJogMode) {
        let strategy = match mode {
            beambench_core::GrblJogMode::G91Fallback => GrblJogStrategy::G91Fallback,
            beambench_core::GrblJogMode::RealtimeJ => GrblJogStrategy::RealtimeJ,
            beambench_core::GrblJogMode::Auto => {
                let detected_version = self
                    .detected_identity
                    .as_ref()
                    .and_then(|identity| identity.firmware_version.as_deref());
                let family_identity = self.session.grbl_family_identity();
                let info = self.session.controller_info();
                let candidates = [
                    detected_version,
                    family_identity.firmware_version.as_deref(),
                    info.get("VER").map(String::as_str),
                    info.get("Banner").map(String::as_str),
                ];
                if candidates
                    .into_iter()
                    .flatten()
                    .any(firmware_requires_g91_jog_fallback)
                {
                    GrblJogStrategy::G91Fallback
                } else {
                    GrblJogStrategy::RealtimeJ
                }
            }
        };
        self.session.set_jog_strategy(strategy);
        self.capabilities.can_jog_continuous =
            self.base_can_jog_continuous && strategy != GrblJogStrategy::G91Fallback;
    }

    pub const fn driver(&self) -> ControllerDriverId {
        self.driver
    }

    pub fn selection(&self) -> ExplicitControllerSelection {
        self.selection.clone()
    }

    pub fn detected_identity(&self) -> Option<PositiveControllerIdentity> {
        self.detected_identity.clone()
    }

    pub const fn controller_model(&self) -> ControllerModel {
        self.controller_model
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.capabilities.clone()
    }

    pub const fn product_tier(&self) -> Option<ControllerProductTier> {
        self.product_tier
    }

    pub const fn evidence_state(&self) -> Option<ControllerEvidenceState> {
        self.evidence_state
    }

    pub const fn experimental_mode(&self) -> bool {
        self.experimental_mode
    }

    pub const fn transport_kind(&self) -> TransportKind {
        self.transport_kind
    }

    /// Falcon2 Pro 40W USB captures show status text joined to command replies.
    pub(crate) fn separate_status_queries(&self, profile: &beambench_core::MachineProfile) -> bool {
        self.driver == ControllerDriverId::Grbl
            && self.transport_kind == TransportKind::Serial
            && profile.preset_id.as_deref() == Some(crate::ops::profiles::FALCON2_PRO_40W_PRESET)
    }
}

/// Runtime metadata and coarse machine state for a Smoothieware session.
pub struct SmoothiewareRuntimeSession {
    session: SmoothiewareSerialSession,
    selection: ExplicitControllerSelection,
    detected_identity: Option<PositiveControllerIdentity>,
    capabilities: DeviceCapabilities,
    product_tier: ControllerProductTier,
    evidence_state: ControllerEvidenceState,
    machine_status: MachineStatus,
    g92_offset: (f64, f64),
    position_valid: bool,
}

impl SmoothiewareRuntimeSession {
    pub fn from_choice(
        session: SmoothiewareSerialSession,
        choice: &ResolvedControllerChoice,
    ) -> Self {
        let descriptor = SmoothiewareSerialAdapter::new().descriptor();
        Self {
            session,
            selection: choice.selection.clone(),
            detected_identity: choice.detected_identity.clone(),
            capabilities: descriptor.capabilities,
            product_tier: descriptor.product_tier,
            evidence_state: descriptor.evidence_state,
            machine_status: MachineStatus::default(),
            g92_offset: (0.0, 0.0),
            position_valid: false,
        }
    }

    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::Smoothieware
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::Smoothieware
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.capabilities.clone()
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        self.product_tier
    }

    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        self.evidence_state
    }

    pub fn selection(&self) -> ExplicitControllerSelection {
        self.selection.clone()
    }

    pub fn detected_identity(&self) -> Option<PositiveControllerIdentity> {
        self.detected_identity.clone()
    }

    pub fn session_state(&self) -> SessionState {
        match self.session.state() {
            SmoothiewareSessionState::Disconnected => SessionState::Disconnected,
            SmoothiewareSessionState::Validating => SessionState::Validating,
            SmoothiewareSessionState::Ready => SessionState::Ready,
            SmoothiewareSessionState::Running => SessionState::Running,
            SmoothiewareSessionState::Paused => SessionState::Paused,
            SmoothiewareSessionState::RecoveryRequired | SmoothiewareSessionState::Error => {
                SessionState::Error
            }
        }
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let identity = self.session.identity();
        let mut info = HashMap::new();
        if let Some(value) = identity.firmware_identity {
            info.insert("firmware_identity".to_string(), value);
        }
        if let Some(value) = identity.firmware_version {
            info.insert("firmware_version".to_string(), value);
        }
        if let Some(value) = identity.protocol_version {
            info.insert("protocol_version".to_string(), value);
        }
        if let Some(value) = identity.grbl_mode {
            info.insert("grbl_mode".to_string(), value.to_string());
        }
        if let Some(value) = identity.laser_module_enabled {
            info.insert("laser_module_enabled".to_string(), value.to_string());
        }
        if let Some(value) = identity.laser_maximum_s_value {
            info.insert("laser_maximum_s_value".to_string(), value.to_string());
        }
        if let Some(value) = identity.laser_proportional_power {
            info.insert("laser_proportional_power".to_string(), value.to_string());
        }
        info
    }

    pub fn laser_maximum_s_value(&self) -> Option<f64> {
        self.session.identity().laser_maximum_s_value
    }

    pub fn port_name(&self) -> &str {
        self.session.port_name()
    }

    pub fn machine_status(&self) -> &MachineStatus {
        &self.machine_status
    }

    pub fn work_to_machine_offset(&self) -> Option<(f64, f64)> {
        self.position_valid.then_some(self.g92_offset)
    }

    pub fn refresh_position_with_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<MachinePosition, String> {
        let pos = self
            .session
            .query_position_with_timeout(timeout)
            .map_err(|error| error.to_string())?;
        let work = MachinePosition {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        };
        self.machine_status.work_position = work;
        self.machine_status.machine_position = MachinePosition {
            x: work.x + self.g92_offset.0,
            y: work.y + self.g92_offset.1,
            z: work.z,
        };
        self.position_valid = true;
        Ok(work)
    }

    pub fn jog(
        &mut self,
        dx: f64,
        dy: f64,
        dz: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), String> {
        self.session
            .jog(dx, dy, dz, feed_mm_min)
            .map_err(|error| error.to_string())?;
        let _ = self.refresh_position_with_timeout(Duration::from_millis(500));
        Ok(())
    }

    pub fn move_to(
        &mut self,
        x: f64,
        y: f64,
        z: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), String> {
        self.session
            .move_to(x, y, z, feed_mm_min)
            .map_err(|error| error.to_string())?;
        let _ = self.refresh_position_with_timeout(Duration::from_millis(500));
        Ok(())
    }

    pub fn home(&mut self, home_z: bool) -> Result<(), String> {
        self.session
            .home(home_z)
            .map_err(|error| error.to_string())?;
        self.g92_offset = (0.0, 0.0);
        if self
            .refresh_position_with_timeout(Duration::from_millis(500))
            .is_err()
        {
            self.machine_status.work_position.x = 0.0;
            self.machine_status.work_position.y = 0.0;
            self.machine_status.machine_position.x = 0.0;
            self.machine_status.machine_position.y = 0.0;
            if home_z {
                self.machine_status.work_position.z = 0.0;
                self.machine_status.machine_position.z = 0.0;
            }
        }
        Ok(())
    }

    pub fn set_user_origin(&mut self) -> Result<MachinePosition, String> {
        self.refresh_position_with_timeout(Duration::from_secs(1))?;
        let prev_machine = self.machine_status.machine_position;
        self.session
            .set_user_origin()
            .map_err(|error| error.to_string())?;
        self.g92_offset = (prev_machine.x, prev_machine.y);
        self.refresh_position_with_timeout(Duration::from_secs(1))
    }

    pub fn reset_user_origin(&mut self) -> Result<(), String> {
        self.session
            .reset_user_origin()
            .map_err(|error| error.to_string())?;
        self.g92_offset = (0.0, 0.0);
        let _ = self.refresh_position_with_timeout(Duration::from_millis(500));
        Ok(())
    }

    pub fn manual_fire_on(
        &mut self,
        power_percent: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        self.session
            .manual_fire_on_until(power_percent, cancelled)
            .map_err(|error| error.to_string())
    }

    pub fn fire_stop_result(&self) -> Result<(), String> {
        if self.session.is_manual_fire_active() {
            Err("Controller did not confirm the laser-off command".into())
        } else {
            Ok(())
        }
    }

    pub fn manual_fire_off(&mut self) -> Result<(), String> {
        self.session
            .manual_fire_off()
            .map_err(|error| error.to_string())
    }

    pub fn start_job(&mut self, commands: Vec<String>) -> Result<(), String> {
        self.session
            .start_job(commands)
            .map_err(|error| error.to_string())?;
        self.machine_status.run_state = MachineRunState::Run;
        Ok(())
    }

    pub fn pause_job(&mut self) -> Result<(), String> {
        self.session
            .pause_job()
            .map_err(|error| error.to_string())?;
        if self.session.state() == SmoothiewareSessionState::Paused {
            self.machine_status.run_state = MachineRunState::Hold;
        }
        Ok(())
    }

    pub fn resume_job(&mut self) -> Result<(), String> {
        self.session
            .resume_job()
            .map_err(|error| error.to_string())?;
        self.machine_status.run_state = MachineRunState::Run;
        Ok(())
    }

    pub fn tick_job(&mut self) -> Result<(), String> {
        self.session
            .tick(Instant::now())
            .map_err(|error| error.to_string())?;
        match self.session.state() {
            SmoothiewareSessionState::Ready => {
                self.machine_status.run_state = MachineRunState::Idle
            }
            SmoothiewareSessionState::Paused => {
                self.machine_status.run_state = MachineRunState::Hold
            }
            _ => {}
        }
        Ok(())
    }

    pub fn cancel_job(&mut self) -> Result<(), String> {
        let result = self.session.cancel_job().map_err(|error| error.to_string());
        self.machine_status.run_state = MachineRunState::Alarm;
        result
    }

    pub fn emergency_shutdown(&mut self) -> Result<(), String> {
        let result = self
            .session
            .emergency_shutdown()
            .map_err(|error| error.to_string());
        self.machine_status.run_state = MachineRunState::Alarm;
        result
    }

    pub fn job_progress(&self) -> Option<beambench_gcode::AckFlowProgress> {
        self.session.job_progress()
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        self.session.disconnect().map_err(|error| error.to_string())
    }
}

/// Service-facing progress wrapper for a Smoothieware job owned by its session.
pub struct SmoothiewareRuntimeJob {
    total_lines: usize,
    started_at: Instant,
    state: JobState,
    sent_lines: usize,
    acknowledged_lines: usize,
    in_flight: bool,
    error_message: Option<String>,
    planned_duration_secs: Option<f64>,
}

impl SmoothiewareRuntimeJob {
    pub fn start(
        commands: Vec<String>,
        session: &mut SmoothiewareRuntimeSession,
    ) -> Result<Self, String> {
        Self::start_with_duration(commands, session, None)
    }

    pub fn start_with_duration(
        commands: Vec<String>,
        session: &mut SmoothiewareRuntimeSession,
        planned_duration_secs: Option<f64>,
    ) -> Result<Self, String> {
        let total_lines = commands.len();
        session.start_job(commands)?;
        Ok(Self {
            total_lines,
            started_at: Instant::now(),
            state: JobState::Running,
            sent_lines: 0,
            acknowledged_lines: 0,
            in_flight: false,
            error_message: None,
            planned_duration_secs: planned_duration_secs.filter(|value| *value > 0.0),
        })
    }

    pub fn tick(&mut self, session: &mut SmoothiewareRuntimeSession) -> JobProgress {
        if self.state != JobState::Running {
            return self.progress();
        }
        if let Err(error) = session.tick_job() {
            self.state = JobState::Failed;
            self.error_message = Some(error);
        } else {
            match session.session_state() {
                SessionState::Ready => self.state = JobState::Completed,
                SessionState::Paused => self.state = JobState::Paused,
                _ => {}
            }
        }
        self.capture_flow(session);
        self.progress()
    }

    pub fn pause(
        &mut self,
        session: &mut SmoothiewareRuntimeSession,
    ) -> Result<JobProgress, String> {
        if self.state != JobState::Running {
            return Err(format!(
                "Cannot pause Smoothieware job in state {:?}",
                self.state
            ));
        }
        session.pause_job()?;
        if session.session_state() == SessionState::Paused {
            self.state = JobState::Paused;
        }
        self.capture_flow(session);
        Ok(self.progress())
    }

    pub fn resume(
        &mut self,
        session: &mut SmoothiewareRuntimeSession,
    ) -> Result<JobProgress, String> {
        if self.state != JobState::Paused {
            return Err(format!(
                "Cannot resume Smoothieware job in state {:?}",
                self.state
            ));
        }
        session.resume_job()?;
        self.state = JobState::Running;
        self.capture_flow(session);
        Ok(self.progress())
    }

    pub fn cancel(
        &mut self,
        session: &mut SmoothiewareRuntimeSession,
    ) -> Result<JobProgress, String> {
        session.cancel_job()?;
        self.state = JobState::Cancelled;
        self.capture_flow(session);
        Ok(self.progress())
    }

    fn capture_flow(&mut self, session: &SmoothiewareRuntimeSession) {
        if let Some(flow) = session.job_progress() {
            self.sent_lines = flow.sent_lines;
            self.acknowledged_lines = flow.acknowledged_lines;
            self.in_flight = flow.in_flight_index.is_some();
        }
    }

    pub fn progress(&self) -> JobProgress {
        let elapsed_secs = self.started_at.elapsed().as_secs_f64();
        let estimated_remaining_secs =
            if self.state == JobState::Running && self.planned_duration_secs.is_some() {
                (self.planned_duration_secs.unwrap_or_default() - elapsed_secs).max(0.0)
            } else if self.acknowledged_lines > 0
                && self.acknowledged_lines < self.total_lines
                && self.state == JobState::Running
            {
                elapsed_secs * (self.total_lines - self.acknowledged_lines) as f64
                    / self.acknowledged_lines as f64
            } else {
                0.0
            };
        JobProgress {
            state: self.state,
            total_lines: self.total_lines,
            queued_lines: self.total_lines,
            sent_lines: self.sent_lines,
            acknowledged_lines: self.acknowledged_lines,
            elapsed_secs,
            estimated_remaining_secs,
            buffer_fill_bytes: usize::from(self.in_flight),
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            grbl_pause: None,
            depth_pass: None,
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }
}

impl From<GrblSession> for GrblRuntimeSession {
    fn from(session: GrblSession) -> Self {
        Self::legacy(session)
    }
}

impl Deref for GrblRuntimeSession {
    type Target = GrblSession;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl DerefMut for GrblRuntimeSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.session
    }
}

/// Runtime metadata and coarse machine state for a standard-Marlin session.
pub struct MarlinRuntimeSession {
    session: MarlinSerialSession,
    selection: ExplicitControllerSelection,
    detected_identity: Option<PositiveControllerIdentity>,
    driver: ControllerDriverId,
    controller_model: ControllerModel,
    capabilities: DeviceCapabilities,
    product_tier: ControllerProductTier,
    evidence_state: ControllerEvidenceState,
    machine_status: MachineStatus,
    g92_offset: (f64, f64),
    position_valid: bool,
}

impl MarlinRuntimeSession {
    pub fn from_choice(session: MarlinSerialSession, choice: &ResolvedControllerChoice) -> Self {
        let descriptor = match choice.driver {
            ControllerDriverId::Snapmaker => SnapmakerSerialAdapter::new().descriptor(),
            _ => MarlinSerialAdapter::new().descriptor(),
        };
        Self {
            session,
            selection: choice.selection.clone(),
            detected_identity: choice.detected_identity.clone(),
            driver: descriptor.driver,
            controller_model: descriptor.controller_model,
            capabilities: descriptor.capabilities,
            product_tier: descriptor.product_tier,
            evidence_state: descriptor.evidence_state,
            machine_status: MachineStatus::default(),
            g92_offset: (0.0, 0.0),
            position_valid: false,
        }
    }

    pub const fn driver(&self) -> ControllerDriverId {
        self.driver
    }

    pub const fn controller_model(&self) -> ControllerModel {
        self.controller_model
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.capabilities.clone()
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        self.product_tier
    }

    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        self.evidence_state
    }

    pub fn selection(&self) -> ExplicitControllerSelection {
        self.selection.clone()
    }

    pub fn detected_identity(&self) -> Option<PositiveControllerIdentity> {
        self.detected_identity.clone()
    }

    pub fn session_state(&self) -> SessionState {
        match self.session.state() {
            MarlinSessionState::Disconnected => SessionState::Disconnected,
            MarlinSessionState::Validating => SessionState::Validating,
            MarlinSessionState::Ready => SessionState::Ready,
            MarlinSessionState::Running => SessionState::Running,
            MarlinSessionState::Paused => SessionState::Paused,
            MarlinSessionState::RecoveryRequired | MarlinSessionState::Error => SessionState::Error,
        }
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let identity = self.session.identity();
        let mut info = HashMap::new();
        if let Some(value) = identity.firmware_identity {
            info.insert("firmware_identity".to_string(), value);
        }
        if let Some(value) = identity.firmware_version {
            info.insert("firmware_version".to_string(), value);
        }
        if let Some(value) = identity.machine_type {
            info.insert("machine_type".to_string(), value);
        }
        if let Some(value) = identity.protocol_version {
            info.insert("protocol_version".to_string(), value);
        }
        for (name, enabled) in identity.capabilities {
            info.insert(format!("capability.{name}"), enabled.to_string());
        }
        info
    }

    pub fn port_name(&self) -> &str {
        self.session.port_name()
    }

    pub fn machine_status(&self) -> &MachineStatus {
        &self.machine_status
    }

    pub fn work_to_machine_offset(&self) -> Option<(f64, f64)> {
        self.position_valid.then_some(self.g92_offset)
    }

    pub fn refresh_position_with_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<MachinePosition, String> {
        let pos = self
            .session
            .query_position_with_timeout(timeout)
            .map_err(|error| error.to_string())?;
        let work = MachinePosition {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        };
        self.machine_status.work_position = work;
        self.machine_status.machine_position = MachinePosition {
            x: work.x + self.g92_offset.0,
            y: work.y + self.g92_offset.1,
            z: work.z,
        };
        self.position_valid = true;
        Ok(work)
    }

    pub fn jog(
        &mut self,
        dx: f64,
        dy: f64,
        dz: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), String> {
        self.session
            .jog(dx, dy, dz, feed_mm_min)
            .map_err(|error| error.to_string())?;
        let _ = self.refresh_position_with_timeout(Duration::from_millis(500));
        Ok(())
    }

    pub fn move_to(
        &mut self,
        x: f64,
        y: f64,
        z: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), String> {
        self.session
            .move_to(x, y, z, feed_mm_min)
            .map_err(|error| error.to_string())?;
        let _ = self.refresh_position_with_timeout(Duration::from_millis(500));
        Ok(())
    }

    pub fn home(
        &mut self,
        home_z: bool,
        mode: MarlinLaserMode,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        self.session
            .home_with_output(home_z, mode, cancelled)
            .map_err(|error| error.to_string())?;
        self.g92_offset = (0.0, 0.0);
        if self
            .refresh_position_with_timeout(Duration::from_millis(500))
            .is_err()
        {
            self.machine_status.work_position.x = 0.0;
            self.machine_status.work_position.y = 0.0;
            self.machine_status.machine_position.x = 0.0;
            self.machine_status.machine_position.y = 0.0;
            if home_z {
                self.machine_status.work_position.z = 0.0;
                self.machine_status.machine_position.z = 0.0;
            }
        }
        Ok(())
    }

    pub fn set_user_origin(&mut self) -> Result<MachinePosition, String> {
        self.refresh_position_with_timeout(Duration::from_secs(1))?;
        let prev_machine = self.machine_status.machine_position;
        self.session
            .set_user_origin()
            .map_err(|error| error.to_string())?;
        self.g92_offset = (prev_machine.x, prev_machine.y);
        self.refresh_position_with_timeout(Duration::from_secs(1))
    }

    pub fn reset_user_origin(&mut self) -> Result<(), String> {
        match self.session.reset_user_origin() {
            Ok(()) => {}
            Err(MarlinSessionError::CommandRejected { message, .. })
                if message.to_ascii_lowercase().contains("unknown command") => {}
            Err(error) => return Err(error.to_string()),
        }
        self.g92_offset = (0.0, 0.0);
        let _ = self.refresh_position_with_timeout(Duration::from_millis(500));
        Ok(())
    }

    pub fn manual_fire_on(
        &mut self,
        mode: MarlinLaserMode,
        power_scale: MarlinPowerScale,
        power_percent: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u32, String> {
        self.session
            .manual_fire_on_until(mode, power_scale, power_percent, cancelled)
            .map_err(|error| error.to_string())
    }

    pub fn fire_stop_result(&self) -> Result<(), String> {
        if self.session.is_manual_fire_active() {
            Err("Controller did not confirm the laser-off command".into())
        } else {
            Ok(())
        }
    }

    pub fn manual_fire_off(&mut self) -> Result<(), String> {
        self.session
            .manual_fire_off()
            .map_err(|error| error.to_string())
    }

    pub fn start_job(&mut self, commands: Vec<String>) -> Result<(), String> {
        self.session
            .start_job(commands)
            .map_err(|error| error.to_string())?;
        self.machine_status.run_state = MachineRunState::Run;
        Ok(())
    }

    pub fn pause_job(&mut self) -> Result<(), String> {
        self.session
            .pause_job()
            .map_err(|error| error.to_string())?;
        if self.session.state() == MarlinSessionState::Paused {
            self.machine_status.run_state = MachineRunState::Hold;
        }
        Ok(())
    }

    pub fn resume_job(&mut self) -> Result<(), String> {
        self.session
            .resume_job()
            .map_err(|error| error.to_string())?;
        self.machine_status.run_state = MachineRunState::Run;
        Ok(())
    }

    pub fn tick_job(&mut self) -> Result<(), String> {
        self.session
            .tick(Instant::now())
            .map_err(|error| error.to_string())?;
        match self.session.state() {
            MarlinSessionState::Ready => self.machine_status.run_state = MachineRunState::Idle,
            MarlinSessionState::Paused => self.machine_status.run_state = MachineRunState::Hold,
            _ => {}
        }
        Ok(())
    }

    pub fn cancel_job(&mut self) -> Result<(), String> {
        let result = self.session.cancel_job().map_err(|error| error.to_string());
        self.machine_status.run_state = MachineRunState::Alarm;
        result
    }

    pub fn emergency_shutdown(&mut self) -> Result<(), String> {
        let result = self
            .session
            .emergency_shutdown()
            .map_err(|error| error.to_string());
        self.machine_status.run_state = MachineRunState::Alarm;
        result
    }

    pub fn job_progress(&self) -> Option<beambench_gcode::AckFlowProgress> {
        self.session.job_progress()
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        self.session.disconnect().map_err(|error| error.to_string())
    }
}

/// Service-facing progress wrapper for a Marlin job owned by its session.
pub struct MarlinRuntimeJob {
    total_lines: usize,
    started_at: Instant,
    state: JobState,
    sent_lines: usize,
    acknowledged_lines: usize,
    in_flight: bool,
    error_message: Option<String>,
    planned_duration_secs: Option<f64>,
}

impl MarlinRuntimeJob {
    pub fn start(
        commands: Vec<String>,
        session: &mut MarlinRuntimeSession,
    ) -> Result<Self, String> {
        Self::start_with_duration(commands, session, None)
    }

    pub fn start_with_duration(
        commands: Vec<String>,
        session: &mut MarlinRuntimeSession,
        planned_duration_secs: Option<f64>,
    ) -> Result<Self, String> {
        let total_lines = commands.len();
        session.start_job(commands)?;
        Ok(Self {
            total_lines,
            started_at: Instant::now(),
            state: JobState::Running,
            sent_lines: 0,
            acknowledged_lines: 0,
            in_flight: false,
            error_message: None,
            planned_duration_secs: planned_duration_secs.filter(|value| *value > 0.0),
        })
    }

    pub fn tick(&mut self, session: &mut MarlinRuntimeSession) -> JobProgress {
        if self.state != JobState::Running {
            return self.progress();
        }
        if let Err(error) = session.tick_job() {
            self.state = JobState::Failed;
            self.error_message = Some(error);
        } else {
            match session.session_state() {
                SessionState::Ready => self.state = JobState::Completed,
                SessionState::Paused => self.state = JobState::Paused,
                _ => {}
            }
        }
        self.capture_flow(session);
        self.progress()
    }

    pub fn pause(&mut self, session: &mut MarlinRuntimeSession) -> Result<JobProgress, String> {
        if self.state != JobState::Running {
            return Err(format!("Cannot pause Marlin job in state {:?}", self.state));
        }
        session.pause_job()?;
        if session.session_state() == SessionState::Paused {
            self.state = JobState::Paused;
        }
        self.capture_flow(session);
        Ok(self.progress())
    }

    pub fn resume(&mut self, session: &mut MarlinRuntimeSession) -> Result<JobProgress, String> {
        if self.state != JobState::Paused {
            return Err(format!(
                "Cannot resume Marlin job in state {:?}",
                self.state
            ));
        }
        session.resume_job()?;
        self.state = JobState::Running;
        self.capture_flow(session);
        Ok(self.progress())
    }

    pub fn cancel(&mut self, session: &mut MarlinRuntimeSession) -> Result<JobProgress, String> {
        session.cancel_job()?;
        self.state = JobState::Cancelled;
        self.capture_flow(session);
        Ok(self.progress())
    }

    fn capture_flow(&mut self, session: &MarlinRuntimeSession) {
        if let Some(flow) = session.job_progress() {
            self.sent_lines = flow.sent_lines;
            self.acknowledged_lines = flow.acknowledged_lines;
            self.in_flight = flow.in_flight_index.is_some();
        }
    }

    pub fn progress(&self) -> JobProgress {
        let elapsed_secs = self.started_at.elapsed().as_secs_f64();
        let estimated_remaining_secs =
            if self.state == JobState::Running && self.planned_duration_secs.is_some() {
                (self.planned_duration_secs.unwrap_or_default() - elapsed_secs).max(0.0)
            } else if self.acknowledged_lines > 0
                && self.acknowledged_lines < self.total_lines
                && self.state == JobState::Running
            {
                elapsed_secs * (self.total_lines - self.acknowledged_lines) as f64
                    / self.acknowledged_lines as f64
            } else {
                0.0
            };
        JobProgress {
            state: self.state,
            total_lines: self.total_lines,
            queued_lines: self.total_lines,
            sent_lines: self.sent_lines,
            acknowledged_lines: self.acknowledged_lines,
            elapsed_secs,
            estimated_remaining_secs,
            buffer_fill_bytes: usize::from(self.in_flight),
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            grbl_pause: None,
            depth_pass: None,
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }
}

pub enum PendingControllerSession {
    Grbl {
        probe: GrblFamilyIdentityProbeResult,
        session: Box<GrblSession>,
    },
    Marlin {
        probe: MarlinIdentityProbeResult,
        session: MarlinSerialSession,
    },
    Smoothieware {
        probe: SmoothiewareIdentityProbeResult,
        session: SmoothiewareSerialSession,
    },
}

impl PendingControllerSession {
    pub fn disconnect(&mut self) {
        match self {
            Self::Grbl { session, .. } => {
                let _ = session.disconnect();
            }
            Self::Marlin { session, .. } => {
                let _ = session.disconnect();
            }
            Self::Smoothieware { session, .. } => {
                let _ = session.disconnect();
            }
        }
    }

    pub fn detected_identity(&self) -> Option<PositiveControllerIdentity> {
        match self {
            Self::Grbl { probe, .. } => probe.identity.positive_identity(),
            Self::Marlin { probe, .. } => probe.identity.positive_identity(),
            Self::Smoothieware { probe, .. } => probe.identity.positive_identity(),
        }
    }
}

/// Open controller session awaiting a backend-owned desktop choice decision.
pub struct PendingControllerConnection {
    pub attempt_id: String,
    pub endpoint: ControllerConnectionEndpoint,
    pub device_identity: DeviceIdentity,
    pub selection: ControllerSelection,
    pub session: PendingControllerSession,
    pub created_at: Instant,
}

pub enum MachineSessionHandle {
    Bsl(crate::bsl_runtime::BslStatusSession),
    Grbl(GrblRuntimeSession),
    Marlin(MarlinRuntimeSession),
    Smoothieware(SmoothiewareRuntimeSession),
    Ruida(RuidaRuntimeSession),
    Lihuiyu(LihuiyuRuntimeSession),
    /// JCZ LMC galvo board. Experimental: never run on a physical machine.
    Jcz(JczRuntimeSession),
    XToolM1(XToolM1RuntimeSession),
    XToolD1(XToolD1RuntimeSession),
    XToolV2(Box<XToolV2RuntimeSession>),
    AliencellWifi(Box<AliencellRuntimeSession>),
    /// Emulated test fixture, not Ruida/DSP support: Emergency Stop and jog
    /// only change local state. No connection path creates it, and
    /// `register_machine_session` refuses it.
    Dsp(DspSession),
    /// Emulated test fixture, not galvo support. See `Dsp`.
    Galvo(GalvoSession),
}

impl MachineSessionHandle {
    pub fn controller_family(&self) -> ControllerFamily {
        match self {
            Self::Grbl(_)
            | Self::Marlin(_)
            | Self::Smoothieware(_)
            | Self::XToolD1(_)
            | Self::XToolM1(_)
            | Self::AliencellWifi(_) => ControllerFamily::Gcode,
            Self::XToolV2(session) => {
                if session.model().is_galvo() {
                    ControllerFamily::Galvo
                } else {
                    ControllerFamily::Gcode
                }
            }
            Self::Ruida(_) | Self::Lihuiyu(_) | Self::Dsp(_) => ControllerFamily::Dsp,
            Self::Bsl(_) | Self::Jcz(_) | Self::Galvo(_) => ControllerFamily::Galvo,
        }
    }

    pub fn controller_model(&self) -> ControllerModel {
        match self {
            Self::Grbl(session) => session.controller_model(),
            Self::Marlin(session) => session.controller_model(),
            Self::Smoothieware(session) => session.controller_model(),
            Self::Ruida(session) => session.controller_model(),
            Self::Lihuiyu(session) => session.controller_model(),
            Self::Bsl(_) => ControllerModel::Bsl,
            Self::Jcz(session) => session.controller_model(),
            Self::XToolD1(session) => session.controller_model(),
            Self::XToolM1(session) => session.controller_model(),
            Self::XToolV2(session) => session.controller_model(),
            Self::AliencellWifi(session) => session.controller_model(),
            Self::Dsp(session) => session.model,
            Self::Galvo(session) => session.model,
        }
    }

    pub fn transport_kind(&self) -> TransportKind {
        match self {
            Self::Grbl(session) => session.transport_kind(),
            Self::Marlin(_) | Self::Smoothieware(_) => TransportKind::Serial,
            Self::Ruida(session) => session.transport_kind(),
            Self::Lihuiyu(_) | Self::Jcz(_) => TransportKind::UsbPacket,
            Self::XToolD1(session) => session.transport_kind(),
            Self::XToolM1(_) | Self::XToolV2(_) | Self::AliencellWifi(_) => TransportKind::Tcp,
            Self::Dsp(_) => TransportKind::Tcp,
            Self::Bsl(_) | Self::Galvo(_) => TransportKind::UsbPacket,
        }
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        match self {
            Self::Grbl(session) => session.capabilities(),
            Self::Marlin(session) => session.capabilities(),
            Self::Smoothieware(session) => session.capabilities(),
            Self::Ruida(session) => session.capabilities(),
            Self::Lihuiyu(session) => session.capabilities(),
            Self::Bsl(session) => DeviceCapabilities {
                can_run_job: session.can_run_job(),
                can_pause_resume: session.can_run_job() && crate::bsl_runtime::pause_enabled(),
                supports_rotary: session.can_run_job(),
                ..DeviceCapabilities::disabled()
            },
            Self::Jcz(session) => session.capabilities(),
            Self::XToolD1(session) => session.capabilities(),
            Self::XToolM1(session) => session.capabilities(),
            Self::XToolV2(session) => session.capabilities(),
            Self::AliencellWifi(session) => session.capabilities(),
            Self::Dsp(_) => dsp_capabilities(),
            Self::Galvo(_) => galvo_capabilities(),
        }
    }

    pub fn controller_driver(&self) -> Option<ControllerDriverId> {
        match self {
            Self::Grbl(session) => Some(session.driver()),
            Self::Marlin(session) => Some(session.driver()),
            Self::Smoothieware(session) => Some(session.driver()),
            Self::Ruida(session) => Some(session.driver()),
            Self::Lihuiyu(session) => Some(session.driver()),
            Self::Jcz(session) => Some(session.driver()),
            Self::XToolD1(session) => Some(session.driver()),
            Self::XToolM1(session) => Some(session.driver()),
            Self::XToolV2(session) => Some(session.driver()),
            Self::AliencellWifi(session) => Some(session.driver()),
            Self::Dsp(_) | Self::Galvo(_) | Self::Bsl(_) => None,
        }
    }

    pub fn experimental_mode(&self) -> bool {
        match self {
            Self::Grbl(session) => session.experimental_mode(),
            Self::Ruida(session) => session.product_tier() == ControllerProductTier::Experimental,
            Self::Marlin(_)
            | Self::Smoothieware(_)
            | Self::Lihuiyu(_)
            | Self::Jcz(_)
            | Self::XToolD1(_)
            | Self::XToolM1(_)
            | Self::XToolV2(_)
            | Self::AliencellWifi(_) => false,
            Self::Bsl(session) => session.product_tier() == ControllerProductTier::Experimental,
            Self::Dsp(_) | Self::Galvo(_) => false,
        }
    }

    pub fn controller_product_tier(&self) -> Option<ControllerProductTier> {
        match self {
            Self::Grbl(session) => session.product_tier(),
            Self::Marlin(session) => Some(session.product_tier()),
            Self::Smoothieware(session) => Some(session.product_tier()),
            Self::Ruida(session) => Some(session.product_tier()),
            Self::Lihuiyu(session) => Some(session.product_tier()),
            Self::Bsl(session) => Some(session.product_tier()),
            Self::Jcz(session) => Some(session.product_tier()),
            Self::XToolD1(session) => Some(session.product_tier()),
            Self::XToolM1(session) => Some(session.product_tier()),
            Self::XToolV2(session) => Some(session.product_tier()),
            Self::AliencellWifi(session) => Some(session.product_tier()),
            Self::Dsp(_) | Self::Galvo(_) => Some(ControllerProductTier::Unavailable),
        }
    }

    pub fn controller_evidence_state(&self) -> Option<ControllerEvidenceState> {
        match self {
            Self::Grbl(session) => session.evidence_state(),
            Self::Marlin(session) => Some(session.evidence_state()),
            Self::Smoothieware(session) => Some(session.evidence_state()),
            Self::Ruida(session) => Some(session.evidence_state()),
            Self::Lihuiyu(session) => Some(session.evidence_state()),
            Self::Bsl(session) => Some(if session.other_machine {
                ControllerEvidenceState::Emulated
            } else {
                ControllerEvidenceState::HardwareObserved
            }),
            Self::Jcz(session) => Some(session.evidence_state()),
            Self::XToolD1(session) => Some(session.evidence_state()),
            Self::XToolM1(session) => Some(session.evidence_state()),
            Self::XToolV2(session) => Some(session.evidence_state()),
            Self::AliencellWifi(session) => Some(session.evidence_state()),
            Self::Dsp(_) | Self::Galvo(_) => Some(ControllerEvidenceState::Emulated),
        }
    }

    pub fn controller_selection(&self) -> Option<ExplicitControllerSelection> {
        match self {
            Self::Grbl(session) => Some(session.selection()),
            Self::Marlin(session) => Some(session.selection()),
            Self::Smoothieware(session) => Some(session.selection()),
            Self::Ruida(session) => Some(ExplicitControllerSelection::KnownDriver {
                driver: session.driver(),
            }),
            Self::Lihuiyu(session) => Some(ExplicitControllerSelection::KnownDriver {
                driver: session.driver(),
            }),
            Self::Jcz(session) => Some(ExplicitControllerSelection::KnownDriver {
                driver: session.driver(),
            }),
            Self::XToolD1(session) => Some(session.selection()),
            Self::XToolM1(session) => Some(session.selection()),
            Self::XToolV2(session) => Some(session.selection()),
            Self::AliencellWifi(session) => Some(session.selection()),
            Self::Dsp(_) | Self::Galvo(_) | Self::Bsl(_) => None,
        }
    }

    pub fn detected_controller_identity(&self) -> Option<PositiveControllerIdentity> {
        match self {
            Self::Grbl(session) => session.detected_identity(),
            Self::Marlin(session) => session.detected_identity(),
            Self::Smoothieware(session) => session.detected_identity(),
            Self::Ruida(session) => Some(session.detected_identity()),
            Self::Lihuiyu(session) => Some(session.detected_identity()),
            Self::Jcz(session) => Some(session.detected_identity()),
            Self::XToolD1(session) => Some(session.detected_identity()),
            Self::XToolM1(session) => Some(session.detected_identity()),
            Self::XToolV2(session) => Some(session.detected_identity()),
            Self::AliencellWifi(session) => Some(session.detected_identity()),
            Self::Dsp(_) | Self::Galvo(_) | Self::Bsl(_) => None,
        }
    }

    pub fn session_state(&self) -> SessionState {
        match self {
            Self::Grbl(session) => session.session_state(),
            Self::Marlin(session) => session.session_state(),
            Self::Smoothieware(session) => session.session_state(),
            Self::Ruida(session) => session.session_state(),
            Self::Lihuiyu(session) => session.session_state(),
            Self::Bsl(s) => s.state().0,
            Self::Jcz(session) => session.session_state(),
            Self::XToolD1(session) => session.session_state(),
            Self::XToolM1(session) => session.session_state(),
            Self::XToolV2(session) => session.session_state(),
            Self::AliencellWifi(session) => session.session_state(),
            Self::Dsp(session) => session.session_state,
            Self::Galvo(session) => session.session_state,
        }
    }

    pub fn machine_status(&self) -> MachineStatus {
        match self {
            Self::Grbl(session) => session.last_status().clone(),
            Self::Marlin(session) => session.machine_status().clone(),
            Self::Smoothieware(session) => session.machine_status().clone(),
            Self::Ruida(session) => session.machine_status().clone(),
            Self::Lihuiyu(session) => session.machine_status().clone(),
            Self::Bsl(s) => MachineStatus {
                run_state: s.state().1,
                ..Default::default()
            },
            Self::Jcz(session) => session.machine_status(),
            Self::XToolD1(session) => session.machine_status().clone(),
            Self::XToolM1(session) => session.machine_status().clone(),
            Self::XToolV2(session) => session.machine_status().clone(),
            Self::AliencellWifi(session) => session.machine_status().clone(),
            Self::Dsp(session) => session.status(),
            Self::Galvo(session) => session.status(),
        }
    }

    /// Offset that converts controller work coordinates to machine coordinates.
    pub fn work_to_machine_offset(&self) -> Option<(f64, f64)> {
        match self {
            Self::Grbl(session)
                if session.work_position_valid() && session.machine_position_valid() =>
            {
                let status = session.last_status();
                let scale = crate::ops::job_recovery::live::report_scale_mm(session.settings())
                    .unwrap_or(1.);
                Some((
                    (status.machine_position.x - status.work_position.x) * scale,
                    (status.machine_position.y - status.work_position.y) * scale,
                ))
            }
            Self::Grbl(_) => None,
            Self::Marlin(session) => session.work_to_machine_offset(),
            Self::Smoothieware(session) => session.work_to_machine_offset(),
            Self::XToolD1(_) | Self::XToolV2(_) | Self::AliencellWifi(_) | Self::Bsl(_) => None,
            _ => {
                let status = self.machine_status();
                Some((
                    status.machine_position.x - status.work_position.x,
                    status.machine_position.y - status.work_position.y,
                ))
            }
        }
    }

    pub fn controller_info(&self) -> Option<HashMap<String, String>> {
        match self {
            Self::Grbl(session) => Some(session.controller_info().clone()),
            Self::Marlin(session) => Some(session.controller_info()),
            Self::Smoothieware(session) => Some(session.controller_info()),
            Self::Ruida(session) => Some(session.controller_info()),
            Self::Lihuiyu(session) => Some(session.controller_info()),
            Self::Bsl(s) => Some(HashMap::from([
                ("Banner".into(), "BSL galvo laser USB status monitor".into()),
                ("USB port".into(), s.port_path.clone()),
            ])),
            Self::Jcz(session) => Some(session.controller_info()),
            Self::XToolD1(session) => Some(session.controller_info()),
            Self::XToolM1(session) => Some(session.controller_info()),
            Self::XToolV2(session) => Some(session.controller_info()),
            Self::AliencellWifi(session) => Some(session.controller_info()),
            Self::Dsp(_) | Self::Galvo(_) => None,
        }
    }

    pub fn port_name(&self) -> Option<String> {
        match self {
            Self::Grbl(session) => Some(session.port_name().to_owned()),
            Self::Marlin(session) => Some(session.port_name().to_owned()),
            Self::Smoothieware(session) => Some(session.port_name().to_owned()),
            Self::XToolD1(session) => Some(session.endpoint_name()),
            Self::XToolM1(session) => Some(session.endpoint_name()),
            Self::XToolV2(session) => Some(session.endpoint_name()),
            Self::AliencellWifi(session) => Some(session.endpoint_name()),
            Self::Ruida(_) | Self::Lihuiyu(_) | Self::Jcz(_) => None,
            Self::Dsp(_) | Self::Galvo(_) | Self::Bsl(_) => None,
        }
    }

    pub fn controller_settings(&self) -> Option<HashMap<String, String>> {
        match self {
            Self::Grbl(session) => Some(session.settings().as_string_map()),
            Self::Marlin(_) => None,
            Self::Smoothieware(_) => None,
            Self::Ruida(_)
            | Self::Lihuiyu(_)
            | Self::XToolD1(_)
            | Self::XToolM1(_)
            | Self::XToolV2(_)
            | Self::AliencellWifi(_) => None,
            Self::Jcz(_) | Self::Dsp(_) | Self::Galvo(_) | Self::Bsl(_) => None,
        }
    }

    pub fn poll(&mut self) -> Result<(), String> {
        match self {
            Self::Grbl(session) => session
                .poll()
                .map(|_| ())
                .map_err(|error| error.to_string()),
            Self::Ruida(session) => session.poll_between_jobs(),
            Self::Lihuiyu(session) => session
                .poll()
                .map(|_| ())
                .map_err(|error| error.to_string()),
            Self::Bsl(s) => s.poll(),
            Self::XToolD1(session) => session.poll_job().map(|_| ()),
            Self::XToolV2(session) => session.poll_events(Duration::from_millis(10)).map(|_| ()),
            Self::AliencellWifi(session) => session.poll(),
            Self::XToolM1(_) => Ok(()),
            _ => Ok(()),
        }
    }

    /// Send a `?` status query to the controller so the next `poll()` picks up
    /// the real-time machine state.  No-op for non-GRBL sessions.
    pub fn query_status(&mut self) -> Result<(), String> {
        if let Self::Grbl(session) = self {
            session.poll_status().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// How long the current GRBL status query has remained unanswered.
    pub fn status_response_wait_age(&self) -> Option<Duration> {
        match self {
            Self::Grbl(session) => session.status_response_wait_age(),
            _ => None,
        }
    }

    pub fn status_report_count(&self) -> Option<u64> {
        match self {
            Self::Grbl(session) => Some(session.status_report_count()),
            _ => None,
        }
    }

    /// Request and wait for a position reported after this call began.
    ///
    /// This is used at placement boundaries where a cached status is unsafe,
    /// such as Current Position planning and Set Origin after a jog.
    pub fn fresh_work_position(
        &mut self,
        timeout: Duration,
        stop_generation: &std::sync::atomic::AtomicU64,
    ) -> Result<Option<MachinePosition>, String> {
        match self {
            Self::Grbl(session) => {
                if session.is_homing() {
                    return Err(
                        "The controller is still homing. Wait for homing to finish before using its position."
                            .to_string(),
                    );
                }
                use beambench_grbl::GrblResponse;
                use std::sync::atomic::Ordering;
                let generation = stop_generation.load(Ordering::Acquire);
                let deadline = Instant::now() + timeout;
                let mut next_query = Instant::now();
                let mut baseline = None;
                loop {
                    if stop_generation.load(Ordering::Acquire) != generation {
                        return Err("Position capture interrupted by Emergency Stop.".into());
                    }
                    let reply = session.poll_response().map_err(|error| error.to_string())?;
                    if matches!(
                        reply,
                        Some(
                            GrblResponse::Banner(_)
                                | GrblResponse::Alarm(_)
                                | GrblResponse::AlarmText(_)
                        )
                    ) || session.is_homing()
                        || session.last_status().run_state == MachineRunState::Alarm
                    {
                        return Err("Controller restarted, is homing or entered alarm during position capture.".into());
                    }
                    let fresh =
                        baseline.is_some_and(|count| session.position_report_count() != count);
                    if reply.is_none() && fresh && session.work_position_valid() {
                        let scale =
                            crate::ops::job_recovery::live::report_scale_mm(session.settings())
                                .unwrap_or(1.);
                        return Ok(Some(crate::ops::job_recovery::live::position_in_mm(
                            session.last_status().work_position,
                            scale,
                        )));
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(if fresh && !session.work_position_valid() {
                            "The controller reported machine position without a usable work-coordinate offset. Recheck the connection and try again."
                        } else {
                            "The controller did not report a fresh position. Recheck the connection and try again."
                        }.to_owned());
                    }
                    if reply.is_some() {
                        continue;
                    }
                    // Drain the input before recording a baseline. A WCO-only
                    // report may complete a new sample, never a cached one.
                    // GRBL may send WCO only every tenth idle status.
                    if now >= next_query
                        && (baseline.is_none() || session.status_response_wait_age().is_none())
                    {
                        baseline.get_or_insert(session.position_report_count());
                        session.poll_status().map_err(|error| error.to_string())?;
                        next_query = now + Duration::from_millis(100);
                    } else {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }
            Self::Marlin(session) => session.refresh_position_with_timeout(timeout).map(Some),
            Self::Smoothieware(session) => session.refresh_position_with_timeout(timeout).map(Some),
            Self::Ruida(session) => session.fresh_position().map(Some),
            Self::Dsp(session) => Ok(Some(session.machine_status.work_position)),
            _ => Ok(None),
        }
    }

    pub fn console_entries(&self, limit: usize) -> Vec<ConsoleEntry> {
        match self {
            Self::Grbl(session) => session.get_console_log(limit),
            Self::Marlin(_) => Vec::new(),
            Self::Smoothieware(_) => Vec::new(),
            Self::Ruida(_)
            | Self::Lihuiyu(_)
            | Self::XToolD1(_)
            | Self::XToolM1(_)
            | Self::XToolV2(_)
            | Self::AliencellWifi(_) => Vec::new(),
            Self::Bsl(_) | Self::Jcz(_) | Self::Dsp(_) | Self::Galvo(_) => Vec::new(),
        }
    }

    pub fn clear_console_entries(&mut self) {
        if let Self::Grbl(session) = self {
            session.clear_console_log();
        }
    }

    pub fn disconnect(&mut self) -> Result<(), String> {
        match self {
            Self::Grbl(session) => session.disconnect().map_err(|e| e.to_string()),
            Self::Marlin(session) => session.disconnect(),
            Self::Smoothieware(session) => session.disconnect(),
            Self::Ruida(session) => session.disconnect(),
            Self::Lihuiyu(session) => session.disconnect(),
            Self::Bsl(session) => session.disconnect(),
            Self::Jcz(session) => session.disconnect(),
            Self::XToolM1(session) => {
                session.disconnect();
                Ok(())
            }
            Self::XToolD1(session) => session.disconnect(),
            Self::XToolV2(session) => session.disconnect(),
            Self::AliencellWifi(session) => session.disconnect(),
            Self::Dsp(session) => {
                session.disconnect();
                Ok(())
            }
            Self::Galvo(session) => {
                session.disconnect();
                Ok(())
            }
        }
    }

    pub fn supports_home(&self) -> bool {
        self.capabilities().can_home
    }

    pub fn supports_jog(&self) -> bool {
        self.capabilities().can_jog
    }

    pub fn supports_unlock(&self) -> bool {
        self.capabilities().can_unlock
    }

    pub fn supports_origin(&self) -> bool {
        self.capabilities().can_set_origin
    }

    pub fn set_running(&mut self) {
        match self {
            Self::Grbl(_) => {}
            Self::Marlin(session) => session.machine_status.run_state = MachineRunState::Run,
            Self::Smoothieware(session) => session.machine_status.run_state = MachineRunState::Run,
            Self::Ruida(_)
            | Self::Lihuiyu(_)
            | Self::Bsl(_)
            | Self::Jcz(_)
            | Self::XToolD1(_)
            | Self::XToolM1(_)
            | Self::XToolV2(_)
            | Self::AliencellWifi(_) => {}
            Self::Dsp(session) => session.machine_status.run_state = MachineRunState::Run,
            Self::Galvo(session) => session.machine_status.run_state = MachineRunState::Run,
        }
    }
}

#[allow(clippy::large_enum_variant)]
pub enum ActiveJobHandle {
    Bsl(crate::bsl_runtime::BslRuntimeJob),
    Grbl(JobController),
    Marlin(MarlinRuntimeJob),
    Smoothieware(SmoothiewareRuntimeJob),
    Ruida(RuidaRuntimeJob),
    Lihuiyu(LihuiyuRuntimeJob),
    Jcz(JczRuntimeJob),
    XToolM1(XToolM1RuntimeJob),
    XToolD1(XToolD1RuntimeJob),
    XToolV2(XToolV2RuntimeJob),
    AliencellWifi(AliencellRuntimeJob),
    Dsp(DspJob),
    Galvo(GalvoJob),
}

impl ActiveJobHandle {
    pub fn progress(&self) -> JobProgress {
        match self {
            Self::Grbl(job) => job.progress(),
            Self::Marlin(job) => job.progress(),
            Self::Smoothieware(job) => job.progress(),
            Self::Ruida(job) => job.progress(),
            Self::Lihuiyu(job) => job.progress(),
            Self::Bsl(job) => job.progress(),
            Self::Jcz(job) => job.progress(),
            Self::XToolD1(job) => job.progress(),
            Self::XToolM1(job) => job.progress(),
            Self::XToolV2(job) => job.progress(),
            Self::AliencellWifi(job) => job.progress(),
            Self::Dsp(job) => job.progress(),
            Self::Galvo(job) => job.progress(),
        }
    }

    pub fn cancel(&mut self, session: &mut MachineSessionHandle) -> Result<JobProgress, String> {
        match (self, session) {
            (Self::Grbl(job), MachineSessionHandle::Grbl(session)) => {
                job.cancel(session).map_err(|e| e.to_string())?;
                Ok(job.progress())
            }
            (Self::Marlin(job), MachineSessionHandle::Marlin(session)) => job.cancel(session),
            (Self::Smoothieware(job), MachineSessionHandle::Smoothieware(session)) => {
                job.cancel(session)
            }
            (Self::Ruida(job), MachineSessionHandle::Ruida(session)) => job.cancel(session),
            (Self::Lihuiyu(job), MachineSessionHandle::Lihuiyu(session)) => job.cancel(session),
            (Self::Bsl(job), MachineSessionHandle::Bsl(session)) => job.cancel(session),
            (Self::Jcz(job), MachineSessionHandle::Jcz(session)) => job.cancel(session),
            (Self::XToolD1(job), MachineSessionHandle::XToolD1(session)) => job.cancel(session),
            (Self::XToolM1(job), MachineSessionHandle::XToolM1(session)) => job.cancel(session),
            (Self::XToolV2(job), MachineSessionHandle::XToolV2(session)) => job.cancel(session),
            (Self::AliencellWifi(job), MachineSessionHandle::AliencellWifi(session)) => {
                job.cancel(session)
            }
            (Self::Dsp(job), MachineSessionHandle::Dsp(session)) => {
                session.machine_status.run_state = MachineRunState::Idle;
                Ok(job.cancel())
            }
            (Self::Galvo(job), MachineSessionHandle::Galvo(session)) => {
                session.machine_status.run_state = MachineRunState::Idle;
                Ok(job.cancel())
            }
            _ => Err("Active job does not match connected controller".to_string()),
        }
    }

    pub fn tick(
        &mut self,
        session: Option<&mut MachineSessionHandle>,
    ) -> Result<JobProgress, String> {
        match (self, session) {
            (Self::Grbl(job), Some(MachineSessionHandle::Grbl(session))) => {
                if let Err(err) = job.tick(session) {
                    let progress = job.progress();
                    if matches!(progress.state, beambench_common::machine::JobState::Failed) {
                        return Ok(progress);
                    }
                    return Err(err.to_string());
                }
                Ok(job.progress())
            }
            (Self::Marlin(job), Some(MachineSessionHandle::Marlin(session))) => {
                Ok(job.tick(session))
            }
            (Self::Smoothieware(job), Some(MachineSessionHandle::Smoothieware(session))) => {
                Ok(job.tick(session))
            }
            (Self::Ruida(job), Some(MachineSessionHandle::Ruida(session))) => Ok(job.tick(session)),
            (Self::Lihuiyu(job), Some(MachineSessionHandle::Lihuiyu(session))) => {
                Ok(job.tick(session))
            }
            (Self::Jcz(job), Some(MachineSessionHandle::Jcz(session))) => Ok(job.tick(session)),
            (Self::XToolM1(job), Some(MachineSessionHandle::XToolM1(session))) => {
                Ok(job.tick(session))
            }
            (Self::XToolD1(job), Some(MachineSessionHandle::XToolD1(session))) => {
                Ok(job.tick(session))
            }
            (Self::XToolV2(job), Some(MachineSessionHandle::XToolV2(session))) => {
                Ok(job.tick(session))
            }
            (Self::AliencellWifi(job), Some(MachineSessionHandle::AliencellWifi(session))) => {
                Ok(job.tick(session))
            }
            (Self::Dsp(job), Some(MachineSessionHandle::Dsp(session))) => {
                let progress = job.tick();
                if matches!(
                    progress.state,
                    beambench_common::machine::JobState::Completed
                ) {
                    session.machine_status.run_state = MachineRunState::Idle;
                }
                Ok(progress)
            }
            (Self::Galvo(job), Some(MachineSessionHandle::Galvo(session))) => {
                let progress = job.tick();
                if matches!(
                    progress.state,
                    beambench_common::machine::JobState::Completed
                ) {
                    session.machine_status.run_state = MachineRunState::Idle;
                }
                Ok(progress)
            }
            (Self::Bsl(job), Some(MachineSessionHandle::Bsl(session))) => Ok(job.tick_on(session)),
            (Self::Bsl(job), None) => Ok(job.tick()),
            (Self::Dsp(job), None) => Ok(job.progress()),
            (Self::Galvo(job), None) => Ok(job.progress()),
            (Self::Grbl(job), None) => Ok(job.progress()),
            (Self::Marlin(job), None) => Ok(job.progress()),
            (Self::Smoothieware(job), None) => Ok(job.progress()),
            (Self::Ruida(job), None) => Ok(job.progress()),
            (Self::Lihuiyu(job), None) => Ok(job.progress()),
            (Self::Jcz(job), None) => Ok(job.progress()),
            (Self::XToolD1(job), None) => Ok(job.progress()),
            (Self::XToolM1(job), None) => Ok(job.progress()),
            (Self::XToolV2(job), None) => Ok(job.progress()),
            (Self::AliencellWifi(job), None) => Ok(job.progress()),
            _ => Err("Active job does not match connected controller".to_string()),
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.progress().state,
            beambench_common::machine::JobState::Completed
                | beambench_common::machine::JobState::Failed
                | beambench_common::machine::JobState::Cancelled
        )
    }

    pub fn supports_pause_resume(&self) -> bool {
        if let Self::Bsl(job) = self {
            return job.can_pause();
        }
        matches!(
            self,
            Self::Grbl(_)
                | Self::Marlin(_)
                | Self::Smoothieware(_)
                | Self::Ruida(_)
                | Self::Lihuiyu(_)
                | Self::Jcz(_)
                | Self::XToolD1(_)
                | Self::XToolM1(_)
                | Self::XToolV2(_)
        )
    }

    pub fn console_entries(&self, limit: usize) -> Vec<ConsoleEntry> {
        match self {
            Self::Grbl(job) => job.get_console_entries(limit),
            Self::Marlin(_) => Vec::new(),
            Self::Smoothieware(_) => Vec::new(),
            Self::Ruida(_)
            | Self::Lihuiyu(_)
            | Self::XToolD1(_)
            | Self::XToolM1(_)
            | Self::XToolV2(_)
            | Self::AliencellWifi(_) => Vec::new(),
            Self::Bsl(_) | Self::Jcz(_) | Self::Dsp(_) | Self::Galvo(_) => Vec::new(),
        }
    }

    pub fn pause(&mut self, session: &mut MachineSessionHandle) -> Result<JobProgress, String> {
        match (self, session) {
            (Self::Grbl(job), MachineSessionHandle::Grbl(session)) => {
                job.pause(session).map_err(|e| e.to_string())?;
                Ok(job.progress())
            }
            (Self::Marlin(job), MachineSessionHandle::Marlin(session)) => job.pause(session),
            (Self::Smoothieware(job), MachineSessionHandle::Smoothieware(session)) => {
                job.pause(session)
            }
            (Self::Ruida(job), MachineSessionHandle::Ruida(session)) => job.pause(session),
            (Self::Lihuiyu(job), MachineSessionHandle::Lihuiyu(session)) => job.pause(session),
            (Self::Jcz(job), MachineSessionHandle::Jcz(session)) => job.pause(session),
            (Self::Bsl(job), MachineSessionHandle::Bsl(_)) => job.pause(),
            (Self::XToolD1(job), MachineSessionHandle::XToolD1(session)) => job.pause(session),
            (Self::XToolM1(job), MachineSessionHandle::XToolM1(session)) => job.pause(session),
            (Self::XToolV2(job), MachineSessionHandle::XToolV2(session)) => job.pause(session),
            (Self::AliencellWifi(job), MachineSessionHandle::AliencellWifi(session)) => {
                job.pause(session)
            }
            _ => Err("Pause is not supported by the connected controller".to_string()),
        }
    }

    pub fn resume(&mut self, session: &mut MachineSessionHandle) -> Result<JobProgress, String> {
        match (self, session) {
            (Self::Grbl(job), MachineSessionHandle::Grbl(session)) => {
                job.resume(session).map_err(|e| e.to_string())?;
                Ok(job.progress())
            }
            (Self::Marlin(job), MachineSessionHandle::Marlin(session)) => job.resume(session),
            (Self::Smoothieware(job), MachineSessionHandle::Smoothieware(session)) => {
                job.resume(session)
            }
            (Self::Ruida(job), MachineSessionHandle::Ruida(session)) => job.resume(session),
            (Self::Lihuiyu(job), MachineSessionHandle::Lihuiyu(session)) => job.resume(session),
            (Self::Jcz(job), MachineSessionHandle::Jcz(session)) => job.resume(session),
            (Self::Bsl(job), MachineSessionHandle::Bsl(_)) => job.resume(),
            (Self::XToolD1(job), MachineSessionHandle::XToolD1(session)) => job.resume(session),
            (Self::XToolM1(job), MachineSessionHandle::XToolM1(session)) => job.resume(session),
            (Self::XToolV2(job), MachineSessionHandle::XToolV2(session)) => job.resume(session),
            (Self::AliencellWifi(job), MachineSessionHandle::AliencellWifi(session)) => {
                job.resume(session)
            }
            _ => Err("Resume is not supported by the connected controller".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_common::machine::JobState;
    use beambench_grbl::GcodeConfig;
    use beambench_planner::{ExecutionPlan, PlanSegment};
    use beambench_serial::{SerialError, SerialTransport};
    use chrono::Utc;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    #[test]
    fn runtime_capabilities_preserve_grbl_and_disable_placeholders() {
        assert_eq!(grbl_capabilities(), DeviceCapabilities::legacy_grbl());
        assert_eq!(dsp_capabilities(), DeviceCapabilities::default());
        assert_eq!(galvo_capabilities(), DeviceCapabilities::default());
    }

    struct SharedMockTransport {
        open: bool,
        rx: Arc<Mutex<VecDeque<String>>>,
    }

    impl SharedMockTransport {
        fn new(rx: Arc<Mutex<VecDeque<String>>>) -> Self {
            Self { open: false, rx }
        }
    }

    impl SerialTransport for SharedMockTransport {
        fn open(&mut self) -> Result<(), SerialError> {
            self.open = true;
            Ok(())
        }

        fn close(&mut self) -> Result<(), SerialError> {
            self.open = false;
            Ok(())
        }

        fn is_open(&self) -> bool {
            self.open
        }

        fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
            Ok(data.len())
        }

        fn write_line(&mut self, _line: &str) -> Result<(), SerialError> {
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            Ok(Vec::new())
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            Ok(self.rx.lock().unwrap().pop_front())
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            Ok(())
        }

        fn port_name(&self) -> &str {
            "shared-mock"
        }
    }

    #[test]
    fn experimental_grbl_runtime_preserves_detected_model_and_capability_overlay() {
        use beambench_common::controller_choice::{
            ControllerChoiceSource, ControllerOverrideScope, ExplicitControllerSelection,
            PositiveControllerIdentity,
        };

        let transport = SharedMockTransport::new(Arc::new(Mutex::new(VecDeque::new())));
        let session = GrblSession::new(Box::new(transport));
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            driver: ControllerDriverId::Grbl,
            source: ControllerChoiceSource::UserExperimentalOverride,
            detected_identity: Some(PositiveControllerIdentity {
                family: ControllerFamily::Gcode,
                model: ControllerModel::FluidNc,
                firmware_identity: Some("FluidNC".to_string()),
                firmware_version: Some("4.0.3".to_string()),
                evidence: vec!["Controller information response".to_string()],
            }),
            requires_experimental_mode: true,
            mismatch: true,
            override_scope: Some(ControllerOverrideScope::SessionOnly),
            requires_experimental_compatibility_handshake: true,
        };

        let handle = MachineSessionHandle::Grbl(GrblRuntimeSession::from_choice(session, &choice));
        assert_eq!(handle.controller_model(), ControllerModel::FluidNc);
        assert_eq!(handle.controller_driver(), Some(ControllerDriverId::Grbl));
        assert_eq!(
            handle.controller_selection(),
            Some(ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            })
        );
        assert_eq!(
            handle
                .detected_controller_identity()
                .map(|identity| identity.model),
            Some(ControllerModel::FluidNc)
        );
        assert!(handle.experimental_mode());
        assert_eq!(
            handle.controller_product_tier(),
            Some(ControllerProductTier::Experimental)
        );
        assert_eq!(
            handle.controller_evidence_state(),
            Some(ControllerEvidenceState::Emulated)
        );
        assert!(handle.capabilities().can_home);
        assert!(handle.capabilities().can_run_job);
    }

    #[test]
    fn fluidnc_runtime_uses_named_adapter_metadata_and_shared_capabilities() {
        use beambench_common::controller_choice::{
            ControllerChoiceSource, ExplicitControllerSelection, PositiveControllerIdentity,
        };

        let transport = SharedMockTransport::new(Arc::new(Mutex::new(VecDeque::new())));
        let session = GrblSession::new(Box::new(transport));
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::FluidNc,
            },
            driver: ControllerDriverId::FluidNc,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: Some(PositiveControllerIdentity {
                family: ControllerFamily::Gcode,
                model: ControllerModel::FluidNc,
                firmware_identity: Some("FluidNC".to_string()),
                firmware_version: Some("4.0.3".to_string()),
                evidence: vec!["Controller information response".to_string()],
            }),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };

        let handle = MachineSessionHandle::Grbl(GrblRuntimeSession::from_choice(session, &choice));
        assert_eq!(handle.controller_model(), ControllerModel::FluidNc);
        assert_eq!(
            handle.controller_driver(),
            Some(ControllerDriverId::FluidNc)
        );
        assert!(!handle.experimental_mode());
        assert_eq!(
            handle.controller_product_tier(),
            Some(ControllerProductTier::Beta)
        );
        assert_eq!(
            handle.controller_evidence_state(),
            Some(ControllerEvidenceState::Emulated)
        );
        assert!(handle.capabilities().can_home);
        assert!(handle.capabilities().can_jog);
        assert!(handle.capabilities().can_run_job);
    }

    #[test]
    fn grblhal_runtime_uses_named_adapter_metadata_and_shared_capabilities() {
        use beambench_common::controller_choice::{
            ControllerChoiceSource, ExplicitControllerSelection, PositiveControllerIdentity,
        };

        let transport = SharedMockTransport::new(Arc::new(Mutex::new(VecDeque::new())));
        let session = GrblSession::new(Box::new(transport));
        let choice = ResolvedControllerChoice {
            selection: ExplicitControllerSelection::KnownDriver {
                driver: ControllerDriverId::GrblHal,
            },
            driver: ControllerDriverId::GrblHal,
            source: ControllerChoiceSource::AutoDetected,
            detected_identity: Some(PositiveControllerIdentity {
                family: ControllerFamily::Gcode,
                model: ControllerModel::GrblHal,
                firmware_identity: Some("grblHAL".to_string()),
                firmware_version: Some("1.1f.20260712".to_string()),
                evidence: vec!["Firmware identity response".to_string()],
            }),
            requires_experimental_mode: false,
            mismatch: false,
            override_scope: None,
            requires_experimental_compatibility_handshake: false,
        };

        let handle = MachineSessionHandle::Grbl(GrblRuntimeSession::from_choice(session, &choice));
        assert_eq!(handle.controller_model(), ControllerModel::GrblHal);
        assert_eq!(
            handle.controller_driver(),
            Some(ControllerDriverId::GrblHal)
        );
        assert!(!handle.experimental_mode());
        assert_eq!(
            handle.controller_product_tier(),
            Some(ControllerProductTier::Beta)
        );
        assert_eq!(
            handle.controller_evidence_state(),
            Some(ControllerEvidenceState::Emulated)
        );
        assert!(handle.capabilities().can_home);
        assert!(handle.capabilities().can_jog);
        assert!(handle.capabilities().can_run_job);
    }

    #[test]
    fn grbl_runtime_apply_jog_mode_updates_strategy_and_continuous_capability() {
        let transport = SharedMockTransport::new(Arc::new(Mutex::new(VecDeque::new())));
        let mut runtime = GrblRuntimeSession::legacy(GrblSession::new(Box::new(transport)));
        assert!(runtime.capabilities().can_jog_continuous);
        assert_eq!(runtime.jog_strategy(), GrblJogStrategy::RealtimeJ);

        runtime.apply_jog_mode(beambench_core::GrblJogMode::G91Fallback);
        assert!(!runtime.capabilities().can_jog_continuous);
        assert!(runtime.capabilities().can_jog);
        assert_eq!(runtime.jog_strategy(), GrblJogStrategy::G91Fallback);

        runtime.apply_jog_mode(beambench_core::GrblJogMode::RealtimeJ);
        assert!(runtime.capabilities().can_jog_continuous);
        assert_eq!(runtime.jog_strategy(), GrblJogStrategy::RealtimeJ);
    }

    #[test]
    fn grbl_runtime_auto_jog_mode_detects_pre_1_1f_banner() {
        let queue = Arc::new(Mutex::new(VecDeque::from([
            "Grbl 0.9j ['$' for help]".to_string()
        ])));
        let transport = SharedMockTransport::new(queue);
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();

        let mut runtime = GrblRuntimeSession::legacy(session);
        runtime.apply_jog_mode(beambench_core::GrblJogMode::Auto);
        assert_eq!(runtime.jog_strategy(), GrblJogStrategy::G91Fallback);
        assert!(!runtime.capabilities().can_jog_continuous);
    }

    fn make_plan() -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(20.0, 0.0)),
            total_distance_mm: 20.0,
            estimated_duration_secs: 1.0,
            segments: vec![PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(20.0, 0.0)],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1000.0,
                layer_id: "l1".to_string(),
                cut_entry_id: "entry-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            }],
            layer_order: vec!["l1".to_string()],
            failed_entries: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn grbl_tick_returns_failed_progress_on_controller_error() {
        let rx = Arc::new(Mutex::new(VecDeque::from(["Grbl 1.1h".to_string()])));
        let transport = SharedMockTransport::new(Arc::clone(&rx));
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        rx.lock().unwrap().push_back("error:2".to_string());

        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        let mut active = ActiveJobHandle::Grbl(job);
        let mut handle = MachineSessionHandle::Grbl(session.into());

        let progress = active.tick(Some(&mut handle)).unwrap();

        assert_eq!(progress.state, JobState::Failed);
    }
}
