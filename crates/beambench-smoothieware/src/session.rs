//! Live serial-session core for Smoothieware laser firmware.

use std::time::{Duration, Instant};

use beambench_gcode::{
    AckFlowConfig, AckFlowError, AckFlowProgress, AcknowledgedLineFlow, FiniteMotionError,
    LineProtocolEvent, M114Position, classify_smoothieware_response, format_absolute_move_g0,
    format_relative_jog_g0, parse_m114_position,
};
use beambench_serial::{SerialError, SerialTransport};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    SMOOTHIEWARE_CANCEL_COMMAND, SMOOTHIEWARE_FINISH_MOVES_COMMAND, SmoothiewareIdentity,
    SmoothiewareIdentityDetector, SmoothiewareIdentityProbeOutcome,
    SmoothiewareIdentityProbeResult, SmoothiewareIdentityProbeSequence, SmoothiewareIdentityStatus,
};

const SMOOTHIEWARE_LASER_OFF_COMMAND: &str = "M5";
const SMOOTHIEWARE_FIRE_OFF_COMMAND: &str = "fire off";

/// Upper bound on lines sent per tick so a burst of instant acknowledgements
/// cannot hold the service session lock for a whole job.
const MAX_LINES_PER_TICK: usize = 64;

pub const SMOOTHIEWARE_LASER_ENABLE_QUERY: &str = "M1000 config-get laser_module_enable";
pub const SMOOTHIEWARE_MAXIMUM_S_QUERY: &str = "M1000 config-get laser_module_maximum_s_value";
pub const SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY: &str =
    "M1000 config-get laser_module_proportional_power";

const LASER_CONFIGURATION_QUERIES: [&str; 3] = [
    SMOOTHIEWARE_LASER_ENABLE_QUERY,
    SMOOTHIEWARE_MAXIMUM_S_QUERY,
    SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY,
];

/// Live lifecycle owned by the Smoothieware serial adapter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmoothiewareSessionState {
    #[default]
    Disconnected,
    Validating,
    Ready,
    Running,
    Paused,
    RecoveryRequired,
    Error,
}

/// Terminal result of the most recent Smoothieware job attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmoothiewareJobOutcome {
    Completed,
    CancelCommandSentRecoveryRequired,
    FailedRecoveryRequired,
}

/// Timing and line limits for a conservative Smoothieware serial session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmoothiewareSerialSessionConfig {
    pub acknowledgement_flow: AckFlowConfig,
    pub probe_timeout: Duration,
    pub homing_timeout: Duration,
    pub poll_interval: Duration,
}

impl Default for SmoothiewareSerialSessionConfig {
    fn default() -> Self {
        Self {
            acknowledgement_flow: AckFlowConfig::default(),
            probe_timeout: Duration::from_secs(5),
            homing_timeout: Duration::from_secs(120),
            poll_interval: Duration::from_millis(5),
        }
    }
}

#[derive(Debug, Error)]
pub enum SmoothiewareSessionError {
    #[error(transparent)]
    Serial(#[from] SerialError),
    #[error(transparent)]
    Acknowledgement(#[from] AckFlowError),
    #[error(transparent)]
    Motion(#[from] FiniteMotionError),
    #[error(
        "[emergency_stop_unconfirmed] {job_error}; emergency halt M112 failed: {stop_error}. Use the machine's physical emergency stop or disconnect laser power now."
    )]
    EmergencyStopFailed {
        job_error: Box<SmoothiewareSessionError>,
        stop_error: SerialError,
    },
    #[error("cannot {action} while the Smoothieware session is {state:?}")]
    InvalidState {
        action: &'static str,
        state: SmoothiewareSessionState,
    },
    #[error("cannot {action} while manual laser fire is active")]
    ManualFireActive { action: &'static str },
    #[error("manual fire power percent must be finite and greater than 0 and at most 100")]
    InvalidFirePower,
    #[error("controller rejected `{command}`: {message}")]
    CommandRejected { command: String, message: String },
    #[error("controller timed out waiting for acknowledgement of `{command}`")]
    CommandTimedOut { command: String },
    #[error("controller did not return parseable X/Y coordinates in response to M114")]
    UnparseablePositionResponse,
    #[error("the Smoothieware identity probe has not completed")]
    MissingIdentityProbe,
    #[error("the Smoothieware identity probe ended with {outcome:?}")]
    IdentityProbeFailed {
        outcome: SmoothiewareIdentityProbeOutcome,
    },
    #[error("the controller did not provide an exact Smoothieware identity")]
    UnverifiedSmoothiewareIdentity,
    #[error("Smoothieware rejected the configuration query `{command}`: {message}")]
    ConfigurationProbeRejected {
        command: &'static str,
        message: String,
    },
    #[error("Smoothieware did not acknowledge the configuration query `{command}`")]
    ConfigurationProbeTimedOut { command: &'static str },
    #[error("the effective Smoothieware configuration does not enable the laser module")]
    LaserModuleRequired,
    #[error("the effective Smoothieware laser power configuration could not be verified")]
    UnverifiedLaserPowerConfiguration,
    #[error("unsafe Smoothieware job boundary: {reason}")]
    UnsafeJobBoundary { reason: &'static str },
}

/// Silence after an answer that shows no more fire replies are on the way.
const FIRE_REPLY_QUIET: Duration = Duration::from_millis(75);

#[derive(Debug, Clone)]
struct SmoothiewareModalState {
    relative_mode: bool,
    inches_mode: bool,
    mode_command: String,
    last_feed_word: Option<String>,
}

impl Default for SmoothiewareModalState {
    fn default() -> Self {
        Self {
            relative_mode: false,
            inches_mode: false,
            mode_command: "M221 S100 P0".to_string(),
            last_feed_word: None,
        }
    }
}

impl SmoothiewareModalState {
    fn observe_sent_line(&mut self, raw: &str) {
        let uncommented = raw.split(';').next().unwrap_or_default().trim();
        if uncommented.is_empty() || uncommented.starts_with('(') {
            return;
        }
        let words = beambench_gcode::line_modal_words(uncommented);
        self.relative_mode = words.relative.unwrap_or(self.relative_mode);
        self.inches_mode = words.inches.unwrap_or(self.inches_mode);
        if let Some(feed) = words.feed {
            self.last_feed_word = Some(format!("F{feed}"));
        }
        let tokens: Vec<&str> = uncommented.split_ascii_whitespace().collect();
        let Some(first) = tokens.first() else {
            return;
        };
        if first.eq_ignore_ascii_case("M221") {
            self.mode_command = uncommented.to_string();
        }
    }

    fn resume_commands(&self, next_job_line: Option<&str>) -> Vec<String> {
        let mut commands = vec![
            if self.relative_mode {
                "G91".to_string()
            } else {
                "G90".to_string()
            },
            if self.inches_mode {
                "G20".to_string()
            } else {
                "G21".to_string()
            },
            self.mode_command.clone(),
        ];

        let next = next_job_line
            .map(beambench_gcode::line_modal_words)
            .unwrap_or_default();
        let next_is_cutting = next.cutting;
        let next_has_feed = next.feed.is_some();

        if next_is_cutting
            && !next_has_feed
            && let Some(feed_word) = &self.last_feed_word
        {
            // Explicit S0 ensures the Smoothieware laser module never energizes
            // while restoring the modal feed rate.
            commands.push(format!("G1 {feed_word} S0"));
        }

        commands
    }
}

#[derive(Debug, Clone)]
struct SideSequence {
    commands: Vec<String>,
    next_index: usize,
    in_flight_since: Option<Instant>,
}

impl SideSequence {
    fn new(commands: Vec<String>) -> Self {
        Self {
            commands,
            next_index: 0,
            in_flight_since: None,
        }
    }

    fn is_complete(&self) -> bool {
        self.in_flight_since.is_none() && self.next_index >= self.commands.len()
    }
}

#[derive(Debug, Clone)]
enum PausePhase {
    AwaitingInFlightAck,
    DrainingPause(SideSequence),
    RestoringModal(SideSequence),
}

/// Smoothieware serial execution with exact firmware/config activation,
/// one-command-per-ack flow, terminal `M400` completion, live finite motion /
/// `M114` / `G92` / host-boundary pause / deadman fire, and reconnect-required
/// `M112` cancellation.
pub struct SmoothiewareSerialSession {
    transport: Box<dyn SerialTransport>,
    config: SmoothiewareSerialSessionConfig,
    state: SmoothiewareSessionState,
    identity_detector: SmoothiewareIdentityDetector,
    last_identity_probe: Option<SmoothiewareIdentityProbeResult>,
    last_position: Option<M114Position>,
    job_flow: Option<AcknowledgedLineFlow>,
    job_modal: SmoothiewareModalState,
    pause_phase: Option<PausePhase>,
    manual_fire_active: bool,
    // An unnumbered ok belongs to the oldest outstanding fire command.
    fire_replies_due: usize,
    /// The controller answered an off command, then went quiet with replies
    /// still owed. Those replies were lost and will never arrive.
    fire_reply_lost: bool,
    job_outcome: Option<SmoothiewareJobOutcome>,
}

impl SmoothiewareSerialSession {
    pub fn new(
        transport: Box<dyn SerialTransport>,
        config: SmoothiewareSerialSessionConfig,
    ) -> Self {
        Self {
            transport,
            config,
            state: SmoothiewareSessionState::Disconnected,
            identity_detector: SmoothiewareIdentityDetector::default(),
            last_identity_probe: None,
            last_position: None,
            job_flow: None,
            job_modal: SmoothiewareModalState::default(),
            pause_phase: None,
            manual_fire_active: false,
            fire_replies_due: 0,
            fire_reply_lost: false,
            job_outcome: None,
        }
    }

    pub const fn state(&self) -> SmoothiewareSessionState {
        self.state
    }

    pub fn port_name(&self) -> &str {
        self.transport.port_name()
    }

    pub fn identity(&self) -> SmoothiewareIdentity {
        self.identity_detector.identity()
    }

    pub fn last_identity_probe(&self) -> Option<&SmoothiewareIdentityProbeResult> {
        self.last_identity_probe.as_ref()
    }

    pub const fn last_position(&self) -> Option<M114Position> {
        self.last_position
    }

    pub const fn is_manual_fire_active(&self) -> bool {
        self.manual_fire_active
    }

    pub const fn is_pausing(&self) -> bool {
        matches!(
            self.pause_phase,
            Some(PausePhase::AwaitingInFlightAck | PausePhase::DrainingPause(_))
        )
    }

    pub const fn job_outcome(&self) -> Option<SmoothiewareJobOutcome> {
        self.job_outcome
    }

    pub fn job_progress(&self) -> Option<AckFlowProgress> {
        self.job_flow.as_ref().map(AcknowledgedLineFlow::progress)
    }

    pub fn connect(&mut self) -> Result<(), SmoothiewareSessionError> {
        self.require_state("connect", SmoothiewareSessionState::Disconnected)?;
        if let Err(error) = self.transport.open() {
            self.state = SmoothiewareSessionState::Error;
            return Err(error.into());
        }
        self.identity_detector = SmoothiewareIdentityDetector::default();
        self.last_identity_probe = None;
        self.last_position = None;
        self.job_flow = None;
        self.job_modal = SmoothiewareModalState::default();
        self.pause_phase = None;
        self.manual_fire_active = false;
        self.fire_replies_due = 0;
        self.fire_reply_lost = false;
        self.job_outcome = None;
        self.state = SmoothiewareSessionState::Validating;
        Ok(())
    }

    /// Run the bounded read-only `M115` identity and effective laser-config probes.
    pub fn probe_identity(
        &mut self,
    ) -> Result<SmoothiewareIdentityProbeResult, SmoothiewareSessionError> {
        self.require_state("probe identity", SmoothiewareSessionState::Validating)?;
        self.identity_detector = SmoothiewareIdentityDetector::default();
        self.last_identity_probe = None;

        let result = self.probe_identity_inner();
        if result.is_err() {
            self.state = SmoothiewareSessionState::Error;
        }
        result
    }

    fn probe_identity_inner(
        &mut self,
    ) -> Result<SmoothiewareIdentityProbeResult, SmoothiewareSessionError> {
        let mut sequence = SmoothiewareIdentityProbeSequence::default();
        let command = sequence
            .begin()
            .expect("a new identity sequence must have one initial command");
        self.transport.write_line(command)?;
        let started = Instant::now();

        while !sequence.is_complete() {
            let received_line = self.observe_available_identity_lines(&mut sequence)?;
            if sequence.is_complete() {
                break;
            }
            if started.elapsed() >= self.config.probe_timeout {
                sequence.timeout();
                break;
            }
            self.pause_if_idle(received_line);
        }

        let preliminary = sequence
            .finish(self.identity())
            .expect("identity sequence must be terminal before returning");
        if preliminary.outcome == SmoothiewareIdentityProbeOutcome::Succeeded
            && preliminary.identity.status == SmoothiewareIdentityStatus::Identified
        {
            for command in LASER_CONFIGURATION_QUERIES {
                self.probe_configuration(command)?;
            }
        }

        let result = SmoothiewareIdentityProbeResult {
            identity: self.identity(),
            outcome: preliminary.outcome,
        };
        self.last_identity_probe = Some(result.clone());
        Ok(result)
    }

    fn observe_available_identity_lines(
        &mut self,
        sequence: &mut SmoothiewareIdentityProbeSequence,
    ) -> Result<bool, SmoothiewareSessionError> {
        let mut received_line = false;
        while let Some(line) = self.transport.read_line()? {
            received_line = true;
            self.identity_detector.observe_line(&line);
            sequence.observe(&classify_smoothieware_response(&line));
            if sequence.is_complete() {
                break;
            }
        }
        Ok(received_line)
    }

    fn probe_configuration(
        &mut self,
        command: &'static str,
    ) -> Result<(), SmoothiewareSessionError> {
        self.transport.write_line(command)?;
        let started = Instant::now();
        loop {
            let mut received_line = false;
            while let Some(line) = self.transport.read_line()? {
                received_line = true;
                self.identity_detector.observe_line(&line);
                match classify_smoothieware_response(&line) {
                    LineProtocolEvent::Acknowledged { .. } => return Ok(()),
                    LineProtocolEvent::CommandError { message }
                    | LineProtocolEvent::RetryRequested { message, .. } => {
                        return Err(SmoothiewareSessionError::ConfigurationProbeRejected {
                            command,
                            message,
                        });
                    }
                    LineProtocolEvent::Busy { .. } | LineProtocolEvent::Informational { .. } => {}
                }
            }
            if started.elapsed() >= self.config.probe_timeout {
                return Err(SmoothiewareSessionError::ConfigurationProbeTimedOut { command });
            }
            self.pause_if_idle(received_line);
        }
    }

    fn pause_if_idle(&self, received_line: bool) {
        if !received_line && !self.config.poll_interval.is_zero() {
            std::thread::sleep(self.config.poll_interval);
        }
    }

    pub fn activate(&mut self) -> Result<(), SmoothiewareSessionError> {
        self.require_state("activate", SmoothiewareSessionState::Validating)?;
        let probe = self
            .last_identity_probe
            .as_ref()
            .ok_or(SmoothiewareSessionError::MissingIdentityProbe)?;
        if probe.outcome != SmoothiewareIdentityProbeOutcome::Succeeded {
            return Err(SmoothiewareSessionError::IdentityProbeFailed {
                outcome: probe.outcome,
            });
        }
        if probe.identity.status != SmoothiewareIdentityStatus::Identified
            || probe.identity.firmware_identity.as_deref() != Some("Smoothieware")
        {
            return Err(SmoothiewareSessionError::UnverifiedSmoothiewareIdentity);
        }
        if probe.identity.laser_module_enabled != Some(true) {
            return Err(SmoothiewareSessionError::LaserModuleRequired);
        }
        if probe.identity.laser_maximum_s_value.is_none()
            || probe.identity.laser_proportional_power.is_none()
        {
            return Err(SmoothiewareSessionError::UnverifiedLaserPowerConfiguration);
        }

        self.state = SmoothiewareSessionState::Ready;
        Ok(())
    }

    /// Execute an acknowledged finite relative jog (`G91` -> `G0` -> `G90` ->
    /// `M400`). Always uses `G0` (never `G1`) so Smoothieware's laser module
    /// stays strictly off, and always attempts to restore `G90` even on error.
    pub fn jog(
        &mut self,
        dx: f64,
        dy: f64,
        dz: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("jog")?;
        let move_command = format_relative_jog_g0(dx, dy, dz, feed_mm_min)?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G91", timeout)?;
        let move_result = self.send_acknowledged_command(&move_command, timeout);
        let restore_result = self.send_acknowledged_command("G90", timeout);
        move_result?;
        restore_result?;
        self.send_acknowledged_command(SMOOTHIEWARE_FINISH_MOVES_COMMAND, timeout)?;
        Ok(())
    }

    /// Execute an acknowledged absolute positioning move (`G90` -> `G0` -> `M400`).
    pub fn move_to(
        &mut self,
        x: f64,
        y: f64,
        z: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("move to position")?;
        let move_command = format_absolute_move_g0(x, y, z, feed_mm_min)?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G90", timeout)?;
        self.send_acknowledged_command(&move_command, timeout)?;
        self.send_acknowledged_command(SMOOTHIEWARE_FINISH_MOVES_COMMAND, timeout)?;
        Ok(())
    }

    /// Run a gated homing cycle (`G28` when `home_z` is true, otherwise
    /// `G28 X Y`) followed by `M400`.
    pub fn home(&mut self, home_z: bool) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("home")?;
        let home_command = if home_z { "G28" } else { "G28 X Y" };
        let timeout = self.config.homing_timeout;
        self.send_acknowledged_command(home_command, timeout)?;
        self.send_acknowledged_command(SMOOTHIEWARE_FINISH_MOVES_COMMAND, timeout)?;
        Ok(())
    }

    /// Query idle position via `M114` and parse Smoothieware's `ok C: X:...` or
    /// `X:... Y:... Z:...` reply.
    pub fn query_position(&mut self) -> Result<M114Position, SmoothiewareSessionError> {
        self.query_position_with_timeout(self.config.acknowledgement_flow.acknowledgement_timeout)
    }

    /// Query idle position via `M114` with an explicit bounded timeout.
    pub fn query_position_with_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<M114Position, SmoothiewareSessionError> {
        self.require_idle_without_fire("query position")?;
        let lines = self.send_acknowledged_command("M114", timeout)?;
        let position = lines
            .iter()
            .find_map(|line| parse_m114_position(line))
            .ok_or(SmoothiewareSessionError::UnparseablePositionResponse)?;
        self.last_position = Some(position);
        Ok(position)
    }

    /// Set the current laser position as `(0, 0)` using `G92 X0 Y0`.
    pub fn set_user_origin(&mut self) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("set user origin")?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G92 X0 Y0", timeout)?;
        Ok(())
    }

    /// Clear `G92` work-coordinate offsets using `G92.1`.
    pub fn reset_user_origin(&mut self) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("reset user origin")?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G92.1", timeout)?;
        Ok(())
    }

    /// Start stationary low-power manual test fire via Smoothieware's `fire <percent>`
    /// console command (only allowed after `laser_module_enable` was verified).
    pub fn manual_fire_on(&mut self, power_percent: f64) -> Result<(), SmoothiewareSessionError> {
        self.manual_fire_on_until(power_percent, &|| false)
    }

    pub fn manual_fire_on_until(
        &mut self,
        power_percent: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("start manual fire")?;
        if !power_percent.is_finite() || power_percent <= 0.0 || power_percent > 100.0 {
            return Err(SmoothiewareSessionError::InvalidFirePower);
        }
        let command = format!("fire {}", format_fire_percent(power_percent));
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.manual_fire_active = true;
        if let Err(error) = self.send_until(&command, timeout, cancelled) {
            let _ = self.manual_fire_off();
            return Err(error);
        }
        Ok(())
    }

    /// Stop manual test fire, unconditionally sending `fire off` and `M5`.
    pub fn manual_fire_off(&mut self) -> Result<(), SmoothiewareSessionError> {
        if !self.manual_fire_active && self.state != SmoothiewareSessionState::Ready {
            return Err(SmoothiewareSessionError::InvalidState {
                action: "stop manual fire",
                state: self.state,
            });
        }
        // Defensive off requests must also use a bounded absolute wait.
        self.manual_fire_active = true;
        self.settle_fire_replies();
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        let fire_off_result = self
            .send_acknowledged_command(SMOOTHIEWARE_FIRE_OFF_COMMAND, timeout)
            .map(|_| ());
        let m5_result = self
            .send_acknowledged_command(SMOOTHIEWARE_LASER_OFF_COMMAND, timeout)
            .map(|_| ());
        if fire_off_result.is_ok() && m5_result.is_ok() {
            self.manual_fire_active = false;
            self.fire_replies_due = 0;
            self.fire_reply_lost = false;
        }
        fire_off_result?;
        m5_result?;
        Ok(())
    }

    /// Account for replies that arrived since the last fire command. They came
    /// before the next off command, so they cannot confirm it. Without this, a
    /// single lost reply would make every later off command look unanswered.
    fn settle_fire_replies(&mut self) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(10) {
            // The off command must still go out after a failed read.
            let Ok(Some(line)) = self.transport.read_line() else {
                break;
            };
            if matches!(
                classify_smoothieware_response(&line),
                LineProtocolEvent::Acknowledged { .. }
                    | LineProtocolEvent::CommandError { .. }
                    | LineProtocolEvent::RetryRequested { .. }
            ) {
                self.fire_replies_due = self.fire_replies_due.saturating_sub(1);
            }
        }
        if std::mem::take(&mut self.fire_reply_lost) {
            self.fire_replies_due = 0;
        }
    }

    pub fn start_job(&mut self, commands: Vec<String>) -> Result<(), SmoothiewareSessionError> {
        self.require_idle_without_fire("start a job")?;
        validate_job_completion_contract(&commands)?;
        self.job_flow = Some(AcknowledgedLineFlow::new(
            commands,
            self.config.acknowledgement_flow,
        )?);
        self.job_modal = SmoothiewareModalState::default();
        self.pause_phase = None;
        self.job_outcome = None;
        self.state = SmoothiewareSessionState::Running;
        Ok(())
    }

    /// Request a host-boundary pause: stop feeding further job lines, wait for
    /// any single in-flight line acknowledgement, then send `M5` + `M400`.
    pub fn pause_job(&mut self) -> Result<(), SmoothiewareSessionError> {
        self.require_state("pause a job", SmoothiewareSessionState::Running)?;
        if self.is_pausing() {
            return Ok(());
        }
        let in_flight = self
            .job_flow
            .as_ref()
            .is_some_and(|flow| flow.progress().in_flight_index.is_some());
        self.pause_phase = Some(if in_flight {
            PausePhase::AwaitingInFlightAck
        } else {
            PausePhase::DrainingPause(SideSequence::new(vec![
                SMOOTHIEWARE_LASER_OFF_COMMAND.to_string(),
                SMOOTHIEWARE_FINISH_MOVES_COMMAND.to_string(),
            ]))
        });
        let result = self.tick_inner(Instant::now()).map(|_| ());
        if let Err(job_error) = result {
            return Err(self.fail_job_with_emergency_stop(job_error));
        }
        Ok(())
    }

    /// Resume a paused job: restore modal positioning, `M221` laser mode, and
    /// feed rate (with explicit `S0`) before continuing the remaining lines.
    pub fn resume_job(&mut self) -> Result<(), SmoothiewareSessionError> {
        self.require_state("resume a job", SmoothiewareSessionState::Paused)?;
        let next_line = self
            .job_flow
            .as_ref()
            .and_then(|flow| flow.ready_line().map(|ready| ready.line));
        let restore_commands = self.job_modal.resume_commands(next_line);
        self.pause_phase = (!restore_commands.is_empty())
            .then(|| PausePhase::RestoringModal(SideSequence::new(restore_commands)));
        self.state = SmoothiewareSessionState::Running;
        Ok(())
    }

    /// Advance one live job tick. At most one command is in flight at a time,
    /// and no later command becomes eligible until its predecessor is
    /// acknowledged.
    pub fn tick(
        &mut self,
        now: Instant,
    ) -> Result<Vec<LineProtocolEvent>, SmoothiewareSessionError> {
        if self.state == SmoothiewareSessionState::Paused {
            return Ok(Vec::new());
        }
        self.require_state("advance a job", SmoothiewareSessionState::Running)?;
        let result = self.tick_inner(now);
        if let Err(job_error) = result {
            return Err(self.fail_job_with_emergency_stop(job_error));
        }
        result
    }

    fn fail_job_with_emergency_stop(
        &mut self,
        job_error: SmoothiewareSessionError,
    ) -> SmoothiewareSessionError {
        // A failed job (lost acknowledgements, a controller error, a link
        // fault) does not prove the controller stopped: queued moves may
        // still be running with the laser on. Halt it, best effort.
        if let Some(flow) = self.job_flow.as_mut() {
            flow.cancel();
        }
        self.pause_phase = None;
        self.state = SmoothiewareSessionState::RecoveryRequired;
        self.job_outcome = Some(SmoothiewareJobOutcome::FailedRecoveryRequired);
        match self.transport.write_line(SMOOTHIEWARE_CANCEL_COMMAND) {
            Ok(()) => job_error,
            Err(stop_error) => SmoothiewareSessionError::EmergencyStopFailed {
                job_error: Box::new(job_error),
                stop_error,
            },
        }
    }

    fn tick_inner(
        &mut self,
        now: Instant,
    ) -> Result<Vec<LineProtocolEvent>, SmoothiewareSessionError> {
        let mut events = Vec::new();
        let mut sent = 0;

        loop {
            let mut progressed = false;
            match self.pause_phase.take() {
                Some(PausePhase::AwaitingInFlightAck) => {
                    let flow = self
                        .job_flow
                        .as_mut()
                        .expect("running Smoothieware session must own a job flow");
                    flow.check_timeout(now)?;
                    while let Some(line) = self.transport.read_line()? {
                        let event = classify_smoothieware_response(&line);
                        flow.observe(&event, now)?;
                        events.push(event);
                        progressed = true;
                        if flow.progress().in_flight_index.is_none() {
                            break;
                        }
                    }
                    if flow.progress().in_flight_index.is_none() {
                        if flow.is_complete() {
                            self.state = SmoothiewareSessionState::Ready;
                            self.job_outcome = Some(SmoothiewareJobOutcome::Completed);
                            break;
                        }
                        self.pause_phase =
                            Some(PausePhase::DrainingPause(SideSequence::new(vec![
                                SMOOTHIEWARE_LASER_OFF_COMMAND.to_string(),
                                SMOOTHIEWARE_FINISH_MOVES_COMMAND.to_string(),
                            ])));
                        progressed = true;
                    } else {
                        self.pause_phase = Some(PausePhase::AwaitingInFlightAck);
                    }
                }
                Some(PausePhase::DrainingPause(mut seq)) => {
                    let step_progressed =
                        self.pump_side_sequence(&mut seq, now, &mut sent, &mut events)?;
                    progressed |= step_progressed;
                    if seq.is_complete() {
                        self.state = SmoothiewareSessionState::Paused;
                        break;
                    }
                    self.pause_phase = Some(PausePhase::DrainingPause(seq));
                }
                Some(PausePhase::RestoringModal(mut seq)) => {
                    let step_progressed =
                        self.pump_side_sequence(&mut seq, now, &mut sent, &mut events)?;
                    progressed |= step_progressed;
                    if !seq.is_complete() {
                        self.pause_phase = Some(PausePhase::RestoringModal(seq));
                    } else {
                        progressed = true;
                    }
                }
                None => {
                    let flow = self
                        .job_flow
                        .as_mut()
                        .expect("running Smoothieware session must own a job flow");
                    flow.check_timeout(now)?;
                    if sent < MAX_LINES_PER_TICK
                        && let Some(line) = flow.ready_line().map(|ready| ready.line.to_string())
                    {
                        self.transport.write_line(&line)?;
                        flow.mark_sent(now)?;
                        self.job_modal.observe_sent_line(&line);
                        sent += 1;
                        progressed = true;
                    }
                    while let Some(line) = self.transport.read_line()? {
                        let event = classify_smoothieware_response(&line);
                        flow.observe(&event, now)?;
                        events.push(event);
                        progressed = true;
                    }
                    if flow.is_complete() {
                        self.state = SmoothiewareSessionState::Ready;
                        self.job_outcome = Some(SmoothiewareJobOutcome::Completed);
                        break;
                    }
                }
            }

            if !progressed || sent >= MAX_LINES_PER_TICK {
                break;
            }
        }

        Ok(events)
    }

    fn pump_side_sequence(
        &mut self,
        seq: &mut SideSequence,
        now: Instant,
        sent: &mut usize,
        events: &mut Vec<LineProtocolEvent>,
    ) -> Result<bool, SmoothiewareSessionError> {
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        if let Some(in_flight_since) = seq.in_flight_since
            && now.saturating_duration_since(in_flight_since) >= timeout
        {
            let command = seq
                .commands
                .get(seq.next_index.saturating_sub(1))
                .cloned()
                .unwrap_or_default();
            return Err(SmoothiewareSessionError::CommandTimedOut { command });
        }

        let mut progressed = false;
        if *sent < MAX_LINES_PER_TICK
            && seq.in_flight_since.is_none()
            && let Some(command) = seq.commands.get(seq.next_index).cloned()
        {
            self.transport.write_line(&command)?;
            seq.next_index += 1;
            seq.in_flight_since = Some(now);
            *sent += 1;
            progressed = true;
        }

        while let Some(line) = self.transport.read_line()? {
            let event = classify_smoothieware_response(&line);
            progressed = true;
            match &event {
                LineProtocolEvent::Acknowledged { .. } => {
                    if seq.in_flight_since.take().is_none() {
                        return Err(AckFlowError::UnexpectedAcknowledgement.into());
                    }
                }
                LineProtocolEvent::Busy { .. } => {
                    if let Some(in_flight) = seq.in_flight_since.as_mut() {
                        *in_flight = now;
                    }
                }
                LineProtocolEvent::CommandError { message }
                | LineProtocolEvent::RetryRequested { message, .. } => {
                    let command = seq
                        .commands
                        .get(seq.next_index.saturating_sub(1))
                        .cloned()
                        .unwrap_or_default();
                    return Err(SmoothiewareSessionError::CommandRejected {
                        command,
                        message: message.clone(),
                    });
                }
                LineProtocolEvent::Informational { .. } => {}
            }
            events.push(event);
            if seq.in_flight_since.is_none() {
                break;
            }
        }
        Ok(progressed)
    }

    fn send_acknowledged_command(
        &mut self,
        command: &str,
        timeout: Duration,
    ) -> Result<Vec<String>, SmoothiewareSessionError> {
        self.send_until(command, timeout, &|| false)
    }

    fn send_until(
        &mut self,
        command: &str,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<String>, SmoothiewareSessionError> {
        // Fire has a wall-clock budget from before the write. A continuous
        // stream of busy or informational lines must never extend it.
        let started = Instant::now();
        let timeout = if self.manual_fire_active {
            timeout.min(Duration::from_millis(150))
        } else {
            timeout
        };
        if cancelled() {
            return Err(SmoothiewareSessionError::CommandTimedOut {
                command: command.to_owned(),
            });
        }
        if self.manual_fire_active {
            // A failed flush can still leave a command on the wire.
            self.fire_replies_due = self.fire_replies_due.saturating_add(1);
        }
        self.transport.write_line(command)?;
        let mut last_activity = started;
        let mut last_line = None;
        let mut answered = false;
        let mut lines = Vec::new();
        loop {
            if cancelled() {
                return Err(SmoothiewareSessionError::CommandTimedOut {
                    command: command.to_owned(),
                });
            }
            let mut received_line = false;
            while let Some(line) = self.transport.read_line()? {
                received_line = true;
                last_line = Some(Instant::now());
                let event = classify_smoothieware_response(&line);
                let mut earlier_reply = false;
                if self.manual_fire_active
                    && matches!(
                        event,
                        LineProtocolEvent::Acknowledged { .. }
                            | LineProtocolEvent::CommandError { .. }
                            | LineProtocolEvent::RetryRequested { .. }
                    )
                {
                    self.fire_replies_due = self.fire_replies_due.saturating_sub(1);
                    earlier_reply = self.fire_replies_due != 0;
                    answered = true;
                }
                if self.manual_fire_active {
                    if cancelled() || started.elapsed() >= timeout {
                        return Err(SmoothiewareSessionError::CommandTimedOut {
                            command: command.to_string(),
                        });
                    }
                } else {
                    last_activity = Instant::now();
                }
                if earlier_reply {
                    continue;
                }
                lines.push(line);
                match event {
                    LineProtocolEvent::Acknowledged { .. } => return Ok(lines),
                    LineProtocolEvent::Busy { .. } | LineProtocolEvent::Informational { .. } => {}
                    LineProtocolEvent::CommandError { message }
                    | LineProtocolEvent::RetryRequested { message, .. } => {
                        return Err(SmoothiewareSessionError::CommandRejected {
                            command: command.to_string(),
                            message,
                        });
                    }
                }
            }
            if last_activity.elapsed() >= timeout {
                if self.manual_fire_active
                    && answered
                    && last_line.is_some_and(|at: Instant| at.elapsed() >= FIRE_REPLY_QUIET)
                {
                    self.fire_reply_lost = true;
                }
                return Err(SmoothiewareSessionError::CommandTimedOut {
                    command: command.to_string(),
                });
            }
            if !received_line {
                std::thread::sleep(
                    self.config
                        .poll_interval
                        .min(timeout.saturating_sub(last_activity.elapsed())),
                );
            }
        }
    }

    pub fn cancel_job(&mut self) -> Result<(), SmoothiewareSessionError> {
        if !matches!(
            self.state,
            SmoothiewareSessionState::Running | SmoothiewareSessionState::Paused
        ) {
            return Err(SmoothiewareSessionError::InvalidState {
                action: "cancel a job",
                state: self.state,
            });
        }
        self.emergency_shutdown()
    }

    /// Send Smoothieware's normal-line emergency-stop command and require a
    /// reset/reconnect before any further command. A successful write is not
    /// reported as a controller-confirmed physical stop.
    pub fn emergency_shutdown(&mut self) -> Result<(), SmoothiewareSessionError> {
        // RecoveryRequired is included: after a failed job or a first
        // shutdown attempt, the halt must still be sendable.
        if !matches!(
            self.state,
            SmoothiewareSessionState::Ready
                | SmoothiewareSessionState::Running
                | SmoothiewareSessionState::Paused
                | SmoothiewareSessionState::RecoveryRequired
        ) {
            return Err(SmoothiewareSessionError::InvalidState {
                action: "request emergency shutdown",
                state: self.state,
            });
        }
        if let Some(flow) = self.job_flow.as_mut() {
            flow.cancel();
        }
        self.pause_phase = None;
        self.state = SmoothiewareSessionState::RecoveryRequired;

        match self.transport.write_line(SMOOTHIEWARE_CANCEL_COMMAND) {
            Ok(()) => {
                // A failed halt keeps the hold, so the off command is retried.
                self.manual_fire_active = false;
                self.fire_replies_due = 0;
                self.fire_reply_lost = false;
                self.job_outcome = Some(SmoothiewareJobOutcome::CancelCommandSentRecoveryRequired);
                Ok(())
            }
            Err(error) => {
                self.job_outcome = Some(SmoothiewareJobOutcome::FailedRecoveryRequired);
                Err(error.into())
            }
        }
    }

    pub fn disconnect(&mut self) -> Result<(), SmoothiewareSessionError> {
        if matches!(
            self.state,
            SmoothiewareSessionState::Running | SmoothiewareSessionState::Paused
        ) {
            return Err(SmoothiewareSessionError::InvalidState {
                action: "disconnect before cancelling the active job",
                state: self.state,
            });
        }
        let fire_stop_result = if self.manual_fire_active && self.transport.is_open() {
            self.manual_fire_off()
        } else {
            Ok(())
        };
        let close_result = if self.transport.is_open() {
            self.transport
                .close()
                .map_err(SmoothiewareSessionError::from)
        } else {
            Ok(())
        };
        self.identity_detector = SmoothiewareIdentityDetector::default();
        self.last_identity_probe = None;
        self.last_position = None;
        self.job_flow = None;
        self.pause_phase = None;
        self.manual_fire_active = false;
        self.fire_replies_due = 0;
        self.fire_reply_lost = false;
        self.state = SmoothiewareSessionState::Disconnected;
        fire_stop_result?;
        close_result?;
        Ok(())
    }

    fn require_idle_without_fire(
        &self,
        action: &'static str,
    ) -> Result<(), SmoothiewareSessionError> {
        self.require_state(action, SmoothiewareSessionState::Ready)?;
        if self.manual_fire_active {
            return Err(SmoothiewareSessionError::ManualFireActive { action });
        }
        Ok(())
    }

    fn require_state(
        &self,
        action: &'static str,
        expected: SmoothiewareSessionState,
    ) -> Result<(), SmoothiewareSessionError> {
        if self.state == expected {
            return Ok(());
        }
        Err(SmoothiewareSessionError::InvalidState {
            action,
            state: self.state,
        })
    }
}

fn validate_job_completion_contract(commands: &[String]) -> Result<(), SmoothiewareSessionError> {
    if commands.last().map(|line| line.trim()) != Some(SMOOTHIEWARE_FINISH_MOVES_COMMAND) {
        return Err(SmoothiewareSessionError::UnsafeJobBoundary {
            reason: "M400 must be the final command",
        });
    }

    for line in commands {
        let uncommented = line.split(';').next().unwrap_or_default().trim();
        let mut motion = false;
        let mut power = false;
        for (word, value) in beambench_gcode::numeric_words(line) {
            motion |= word == b'G' && matches!(value, 1. | 2. | 3.);
            power |= word == b'S' && value.is_finite() && value >= 0.;
        }
        if motion && !power {
            return Err(SmoothiewareSessionError::UnsafeJobBoundary {
                reason: "every G1, G2, and G3 move must carry an explicit S value",
            });
        }
        if uncommented
            .split_ascii_whitespace()
            .any(|word| word.eq_ignore_ascii_case("fire"))
        {
            return Err(SmoothiewareSessionError::UnsafeJobBoundary {
                reason: "manual fire commands are not allowed inside streamed jobs",
            });
        }
    }
    Ok(())
}

fn format_fire_percent(power_percent: f64) -> String {
    let mut rendered = format!("{power_percent:.2}");
    while rendered.ends_with('0') {
        rendered.pop();
    }
    if rendered.ends_with('.') {
        rendered.pop();
    }
    rendered
}

#[cfg(test)]
mod tests {
    #[test]
    fn standalone_feed_is_restored_after_perforation_pause() {
        let mut state = SmoothiewareModalState::default();
        state.observe_sent_line("G1 X2 S1 F100");
        state.observe_sent_line("F1200");
        assert!(
            state
                .resume_commands(Some("G1 X3 S2"))
                .contains(&"G1 F1200 S0".to_string())
        );
    }
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Debug, Default)]
    struct ScriptState {
        fail_halt_writes: usize,
        rx: VecDeque<String>,
        tx: Vec<String>,
        auto_ack_jobs: bool,
        laser_enabled: bool,
    }

    struct ScriptedTransport {
        open: bool,
        state: Arc<Mutex<ScriptState>>,
    }

    impl SerialTransport for ScriptedTransport {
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
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            Ok(data.len())
        }

        fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            let mut state = self.state.lock().unwrap();
            state.tx.push(line.to_string());
            if line == SMOOTHIEWARE_CANCEL_COMMAND && state.fail_halt_writes > 0 {
                state.fail_halt_writes -= 1;
                return Err(SerialError::WriteFailed("injected halt failure".into()));
            }
            match line {
                "M115" => state.rx.extend([
                    "FIRMWARE_NAME:Smoothieware, FIRMWARE_VERSION:edge, PROTOCOL_VERSION:1.0, X-GRBL_MODE:0, X-ARCS:1".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_LASER_ENABLE_QUERY => {
                    let enabled = state.laser_enabled;
                    state.rx.extend([
                        format!("cached: laser_module_enable is set to {enabled}"),
                        "ok".to_string(),
                    ]);
                }
                SMOOTHIEWARE_MAXIMUM_S_QUERY => state.rx.extend([
                    "cached: laser_module_maximum_s_value is not in config".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY => state.rx.extend([
                    "cached: laser_module_proportional_power is set to true".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_CANCEL_COMMAND => {}
                _ if state.auto_ack_jobs => state.rx.push_back("ok".to_string()),
                _ => {}
            }
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            let mut state = self.state.lock().unwrap();
            let mut bytes = Vec::new();
            while let Some(line) = state.rx.pop_front() {
                bytes.extend_from_slice(line.as_bytes());
                bytes.push(b'\n');
            }
            Ok(bytes)
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            Ok(self.state.lock().unwrap().rx.pop_front())
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            Ok(())
        }

        fn port_name(&self) -> &str {
            "scripted-smoothieware"
        }
    }

    fn session(
        auto_ack_jobs: bool,
        laser_enabled: bool,
    ) -> (SmoothiewareSerialSession, Arc<Mutex<ScriptState>>) {
        let state = Arc::new(Mutex::new(ScriptState {
            auto_ack_jobs,
            laser_enabled,
            ..ScriptState::default()
        }));
        let transport = ScriptedTransport {
            open: false,
            state: Arc::clone(&state),
        };
        let config = SmoothiewareSerialSessionConfig {
            acknowledgement_flow: AckFlowConfig {
                max_line_bytes: 256,
                acknowledgement_timeout: Duration::from_secs(1),
            },
            probe_timeout: Duration::from_millis(50),
            homing_timeout: Duration::from_millis(200),
            poll_interval: Duration::ZERO,
        };
        (
            SmoothiewareSerialSession::new(Box::new(transport), config),
            state,
        )
    }

    fn connect_and_activate(session: &mut SmoothiewareSerialSession) {
        session.connect().unwrap();
        let identity = session.probe_identity().unwrap().identity;
        assert_eq!(identity.laser_module_enabled, Some(true));
        assert_eq!(identity.laser_maximum_s_value, Some(1.0));
        session.activate().unwrap();
    }

    #[test]
    fn failed_automatic_halt_preserves_job_error_and_physical_stop_guidance() {
        let (mut session, state) = session(false, true);
        connect_and_activate(&mut session);
        session.start_job(vec!["M5".into(), "M400".into()]).unwrap();
        let now = Instant::now();
        session.tick(now).unwrap();
        state.lock().unwrap().fail_halt_writes = 1;
        let error = session.tick(now + Duration::from_secs(2)).unwrap_err();
        let message = error.to_string();
        assert!(matches!(
            error,
            SmoothiewareSessionError::EmergencyStopFailed { .. }
        ));
        assert!(
            message.to_lowercase().contains("acknowledgement"),
            "{message}"
        );
        assert!(message.contains("injected halt failure"), "{message}");
        assert!(message.contains("physical emergency stop"), "{message}");
        assert_eq!(session.state(), SmoothiewareSessionState::RecoveryRequired);
        session.emergency_shutdown().unwrap();
        assert_eq!(
            state
                .lock()
                .unwrap()
                .tx
                .iter()
                .filter(|line| *line == SMOOTHIEWARE_CANCEL_COMMAND)
                .count(),
            2
        );
    }

    #[test]
    fn failed_job_sends_shutdown_and_estop_can_resend_it() {
        let (mut session, state) = session(false, true);
        connect_and_activate(&mut session);
        session.start_job(vec!["M5".into(), "M400".into()]).unwrap();
        let now = Instant::now();
        session.tick(now).unwrap();
        assert!(session.tick(now + Duration::from_secs(2)).is_err());
        assert_eq!(session.state(), SmoothiewareSessionState::RecoveryRequired);
        let tx = |state: &std::sync::Arc<std::sync::Mutex<_>>| -> Vec<String> {
            let guard: std::sync::MutexGuard<'_, ScriptState> = state.lock().unwrap();
            guard.tx.clone()
        };
        assert_eq!(
            tx(&state).last().map(String::as_str),
            Some(SMOOTHIEWARE_CANCEL_COMMAND),
            "a failed job must send the shutdown command"
        );
        let sent = tx(&state).len();
        session.emergency_shutdown().unwrap();
        assert_eq!(tx(&state).len(), sent + 1, "E-stop must resend M112");
        session.disconnect().unwrap();
    }

    #[test]
    fn exact_laser_configuration_runs_one_line_per_ack_to_final_m400() {
        let (mut session, state) = session(true, true);
        connect_and_activate(&mut session);
        session
            .start_job(vec![
                "G90".to_string(),
                "G1 X10 S0.5".to_string(),
                "M400".to_string(),
            ])
            .unwrap();

        // Every write is acknowledged synchronously, so the ack-gated pump
        // streams the whole job in one tick while preserving strict ordering.
        session.tick(Instant::now()).unwrap();
        assert_eq!(session.state(), SmoothiewareSessionState::Ready);
        assert_eq!(
            session.job_outcome(),
            Some(SmoothiewareJobOutcome::Completed)
        );
        assert_eq!(session.job_progress().unwrap().acknowledged_lines, 3);
        assert_eq!(
            state.lock().unwrap().tx,
            [
                "M115",
                SMOOTHIEWARE_LASER_ENABLE_QUERY,
                SMOOTHIEWARE_MAXIMUM_S_QUERY,
                SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY,
                "G90",
                "G1 X10 S0.5",
                "M400"
            ]
        );
    }

    #[test]
    fn disabled_laser_module_cannot_activate() {
        let (mut session, _) = session(true, false);
        session.connect().unwrap();
        session.probe_identity().unwrap();
        assert!(matches!(
            session.activate(),
            Err(SmoothiewareSessionError::LaserModuleRequired)
        ));
    }

    #[test]
    fn cancellation_sends_m112_and_requires_reconnect() {
        let (mut session, state) = session(false, true);
        connect_and_activate(&mut session);
        session
            .start_job(vec!["G1 X10 S0.5".to_string(), "M400".to_string()])
            .unwrap();
        session.tick(Instant::now()).unwrap();
        session.cancel_job().unwrap();

        assert_eq!(session.state(), SmoothiewareSessionState::RecoveryRequired);
        assert_eq!(
            session.job_outcome(),
            Some(SmoothiewareJobOutcome::CancelCommandSentRecoveryRequired)
        );
        assert_eq!(state.lock().unwrap().tx.last().unwrap(), "M112");
    }

    #[test]
    fn packed_motion_must_have_an_executable_power_word() {
        for line in [
            "G01 X5",
            "G90g02X10 (S0)",
            "(comment) G03 X5 ; S0",
            "G1 X2 S",
        ] {
            assert!(validate_job_completion_contract(&[line.into(), "M400".into()]).is_err());
        }
        assert!(validate_job_completion_contract(&["G90G01X5S0".into(), "M400".into()]).is_ok());
    }

    #[test]
    fn unsafe_modal_power_and_missing_completion_are_rejected() {
        let (mut session, _) = session(true, true);
        connect_and_activate(&mut session);
        assert!(matches!(
            session.start_job(vec!["G1 X10".to_string(), "M400".to_string()]),
            Err(SmoothiewareSessionError::UnsafeJobBoundary { .. })
        ));
        assert!(matches!(
            session.start_job(vec!["G1 X10 S0".to_string()]),
            Err(SmoothiewareSessionError::UnsafeJobBoundary { .. })
        ));
        assert!(matches!(
            session.start_job(vec!["fire 10".to_string(), "M400".to_string()]),
            Err(SmoothiewareSessionError::UnsafeJobBoundary { .. })
        ));
        assert!(matches!(
            session.start_job(vec!["M1000 fire 10".to_string(), "M400".to_string()]),
            Err(SmoothiewareSessionError::UnsafeJobBoundary { .. })
        ));
    }

    #[derive(Debug, Default)]
    struct VirtualSmoothieState {
        x: f64,
        y: f64,
        z: f64,
        relative: bool,
        reject_next_g0: bool,
        manual_ack: bool,
        rx: VecDeque<String>,
        tx: Vec<String>,
    }

    struct VirtualSmoothieTransport {
        open: bool,
        state: Arc<Mutex<VirtualSmoothieState>>,
    }

    impl SerialTransport for VirtualSmoothieTransport {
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

        fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            let mut state = self.state.lock().unwrap();
            state.tx.push(line.to_string());
            match line {
                "M115" => state.rx.extend([
                    "FIRMWARE_NAME:Smoothieware, FIRMWARE_VERSION:edge, PROTOCOL_VERSION:1.0, X-GRBL_MODE:0, X-ARCS:1".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_LASER_ENABLE_QUERY => state.rx.extend([
                    "cached: laser_module_enable is set to true".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_MAXIMUM_S_QUERY => state.rx.extend([
                    "cached: laser_module_maximum_s_value is set to 1.0".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY => state.rx.extend([
                    "cached: laser_module_proportional_power is set to true".to_string(),
                    "ok".to_string(),
                ]),
                SMOOTHIEWARE_CANCEL_COMMAND => {}
                _ if state.manual_ack => {}
                "G91" => {
                    state.relative = true;
                    state.rx.push_back("ok".to_string());
                }
                "G90" => {
                    state.relative = false;
                    state.rx.push_back("ok".to_string());
                }
                "G28" => {
                    state.x = 0.0;
                    state.y = 0.0;
                    state.z = 0.0;
                    state.rx.push_back("ok".to_string());
                }
                "G28 X Y" => {
                    state.x = 0.0;
                    state.y = 0.0;
                    state.rx.push_back("ok".to_string());
                }
                "G92 X0 Y0" => {
                    state.x = 0.0;
                    state.y = 0.0;
                    state.rx.push_back("ok".to_string());
                }
                "M114" => {
                    let x = state.x;
                    let y = state.y;
                    let z = state.z;
                    state
                        .rx
                        .push_back(format!("ok C: X:{x:.4} Y:{y:.4} Z:{z:.4} E:0.0000"));
                }
                other if other.starts_with("G0 ") => {
                    if state.reject_next_g0 {
                        state.reject_next_g0 = false;
                        state.rx.push_back("error:Out of range".to_string());
                        return Ok(());
                    }
                    for token in other.split_ascii_whitespace().skip(1) {
                        if let Some(v) = token.strip_prefix('X').and_then(|s| s.parse::<f64>().ok())
                        {
                            if state.relative {
                                state.x += v;
                            } else {
                                state.x = v;
                            }
                        } else if let Some(v) =
                            token.strip_prefix('Y').and_then(|s| s.parse::<f64>().ok())
                        {
                            if state.relative {
                                state.y += v;
                            } else {
                                state.y = v;
                            }
                        } else if let Some(v) =
                            token.strip_prefix('Z').and_then(|s| s.parse::<f64>().ok())
                        {
                            if state.relative {
                                state.z += v;
                            } else {
                                state.z = v;
                            }
                        }
                    }
                    state.rx.push_back("ok".to_string());
                }
                _ => state.rx.push_back("ok".to_string()),
            }
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            Ok(Vec::new())
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            Ok(self.state.lock().unwrap().rx.pop_front())
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            Ok(())
        }

        fn port_name(&self) -> &str {
            "virtual-smoothieware"
        }
    }

    fn virtual_session() -> (SmoothiewareSerialSession, Arc<Mutex<VirtualSmoothieState>>) {
        let state = Arc::new(Mutex::new(VirtualSmoothieState::default()));
        let transport = VirtualSmoothieTransport {
            open: false,
            state: Arc::clone(&state),
        };
        let config = SmoothiewareSerialSessionConfig {
            acknowledgement_flow: AckFlowConfig {
                max_line_bytes: 256,
                acknowledgement_timeout: Duration::from_secs(1),
            },
            probe_timeout: Duration::from_millis(50),
            homing_timeout: Duration::from_millis(200),
            poll_interval: Duration::ZERO,
        };
        let mut session = SmoothiewareSerialSession::new(Box::new(transport), config);
        connect_and_activate(&mut session);
        (session, state)
    }

    #[test]
    fn finite_g0_jog_home_m114_and_origin_work_on_virtual_smoothieware() {
        let (mut session, state) = virtual_session();

        session.jog(15.0, -7.5, Some(2.0), 1800.0).unwrap();
        let pos = session.query_position().unwrap();
        assert_eq!(
            pos,
            M114Position {
                x: 15.0,
                y: -7.5,
                z: 2.0
            }
        );
        // Smoothieware jogging must never use G1 (which could fire the laser).
        let tx = state.lock().unwrap().tx.clone();
        assert!(tx.contains(&"G0 X15.000 Y-7.500 Z2.000 F1800".to_string()));
        assert!(!tx.iter().any(|line| line.starts_with("G1 ")));

        session.set_user_origin().unwrap();
        let zeroed = session.query_position().unwrap();
        assert_eq!(zeroed.x, 0.0);
        assert_eq!(zeroed.y, 0.0);
        assert_eq!(zeroed.z, 2.0);

        session.move_to(40.0, 10.0, None, 2400.0).unwrap();
        assert_eq!(session.query_position().unwrap().x, 40.0);

        session.home(false).unwrap();
        let homed = session.query_position().unwrap();
        assert_eq!(homed.x, 0.0);
        assert_eq!(homed.y, 0.0);
        assert_eq!(homed.z, 2.0);
    }

    #[test]
    fn failed_smoothieware_jog_restores_g90_mode() {
        let (mut session, state) = virtual_session();
        state.lock().unwrap().reject_next_g0 = true;

        assert!(matches!(
            session.jog(10.0, 0.0, None, 1000.0),
            Err(SmoothiewareSessionError::CommandRejected { .. })
        ));
        assert!(!state.lock().unwrap().relative);
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("G90")
        );
    }

    #[test]
    fn host_boundary_pause_drains_in_flight_line_sends_m5_m400_and_restores_m221() {
        let (mut session, state) = virtual_session();
        state.lock().unwrap().manual_ack = true;
        session
            .start_job(vec![
                "G90".to_string(),
                "G21".to_string(),
                "M221 S100 P1".to_string(),
                "G1 X10 Y0 F1500 S0.5".to_string(),
                "G1 X20 Y0 S0.5".to_string(),
                "M400".to_string(),
            ])
            .unwrap();

        let now = Instant::now();
        for _ in 0..3 {
            session.tick(now).unwrap();
            state.lock().unwrap().rx.push_back("ok".to_string());
        }
        session.tick(now).unwrap(); // sends G1 X10 Y0 F1500 S0.5 (in flight)

        session.pause_job().unwrap();
        assert_eq!(session.state(), SmoothiewareSessionState::Running);
        assert!(session.is_pausing());

        // Ack in-flight G1 -> sends M5 -> ack -> sends M400 -> ack -> Paused.
        for expected in ["M5", "M400"] {
            state.lock().unwrap().rx.push_back("ok".to_string());
            session.tick(now).unwrap();
            assert_eq!(
                state.lock().unwrap().tx.last().map(String::as_str),
                Some(expected)
            );
        }
        state.lock().unwrap().rx.push_back("ok".to_string());
        session.tick(now).unwrap();
        assert_eq!(session.state(), SmoothiewareSessionState::Paused);
        assert!(session.query_position().is_err());

        session.resume_job().unwrap();
        state.lock().unwrap().manual_ack = false;
        session.tick(now).unwrap();
        assert_eq!(session.state(), SmoothiewareSessionState::Ready);
        assert_eq!(
            session.job_outcome(),
            Some(SmoothiewareJobOutcome::Completed)
        );

        let tx = state.lock().unwrap().tx.clone();
        let pause_idx = tx
            .windows(2)
            .position(|pair| pair == ["M5", "M400"])
            .expect("M5 + M400 pause sequence");
        assert_eq!(
            &tx[pause_idx + 2..],
            [
                "G90",
                "G21",
                "M221 S100 P1",
                "G1 F1500 S0",
                "G1 X20 Y0 S0.5",
                "M400"
            ]
        );
    }

    #[test]
    fn manual_fire_uses_fire_command_and_always_sends_fire_off_and_m5() {
        let (mut session, state) = virtual_session();

        session.manual_fire_on(2.5).unwrap();
        assert!(session.is_manual_fire_active());
        assert!(matches!(
            session.jog(1.0, 0.0, None, 1000.0),
            Err(SmoothiewareSessionError::ManualFireActive { .. })
        ));
        session.manual_fire_off().unwrap();
        assert!(!session.is_manual_fire_active());
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(&tx[tx.len() - 3..], ["fire 2.5", "fire off", "M5"]);

        // Disconnect while firing must still send fire off + M5 before closing.
        session.manual_fire_on(1.0).unwrap();
        session.disconnect().unwrap();
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(&tx[tx.len() - 3..], ["fire 1", "fire off", "M5"]);
    }
    #[test]
    fn manual_fire_missing_ack_sends_both_off_commands_within_grace() {
        let (mut session, state) = session(false, true);
        connect_and_activate(&mut session);
        let now = Instant::now();
        assert!(session.manual_fire_on(2.0).is_err());
        assert!(now.elapsed() < Duration::from_millis(900));
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(&tx[tx.len() - 2..], ["fire off", "M5"]);
        assert!(session.is_manual_fire_active());
    }
    #[test]
    fn release_during_the_fire_write_interrupts_the_ack_wait() {
        let (mut session, state) = session(false, true);
        connect_and_activate(&mut session);
        // Only fire-on is acknowledged. Its queued ok cannot prove off.
        state.lock().unwrap().rx.push_back("ok".to_string());
        let polls = std::cell::Cell::new(0);
        let release = || {
            polls.set(polls.get() + 1);
            polls.get() >= 2
        };
        assert!(session.manual_fire_on_until(2., &release).is_err());
        assert_eq!(polls.get(), 2);
        assert!(session.is_manual_fire_active());
        assert_eq!(session.fire_replies_due, 2);
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(tx.last().unwrap(), "M5");
    }

    #[test]
    fn one_lost_fire_reply_does_not_block_every_later_off() {
        let (mut session, _state) = session(true, true);
        connect_and_activate(&mut session);
        session.manual_fire_on(2.0).unwrap();
        // One reply never arrived. The next off is answered, but one is owed.
        session.fire_replies_due = 1;
        assert!(session.manual_fire_off().is_err());
        assert!(session.is_manual_fire_active());
        session.manual_fire_off().unwrap();
        assert!(!session.is_manual_fire_active());
    }

    #[test]
    fn failed_halt_leaves_fire_off_retryable() {
        let (mut session, state) = session(true, true);
        connect_and_activate(&mut session);
        session.manual_fire_on(2.0).unwrap();
        state.lock().unwrap().fail_halt_writes = 1;
        assert!(session.emergency_shutdown().is_err());
        assert!(session.is_manual_fire_active());
        session.manual_fire_off().unwrap();
        assert!(!session.is_manual_fire_active());
        let sent = state.lock().unwrap().tx.clone();
        assert_eq!(sent[sent.len() - 3..], ["M112", "fire off", "M5"]);
    }

    #[test]
    fn combined_header_line_keeps_its_feed_across_a_pause() {
        let mut state = SmoothiewareModalState::default();
        state.observe_sent_line("G91 G01 X10 F1200");
        let commands = state.resume_commands(Some("G91 G1 X3"));
        assert_eq!(commands, ["G91", "G21", "M221 S100 P0", "G1 F1200 S0"]);
    }
}
