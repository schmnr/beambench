//! Live serial-session core for standard Marlin laser firmware.

use std::time::{Duration, Instant};

use beambench_gcode::{
    AckFlowConfig, AckFlowError, AckFlowProgress, AcknowledgedLineFlow, FiniteMotionError,
    LineProtocolEvent, M114Position, format_absolute_move_g0, format_relative_jog_g0,
    parse_m114_position,
};
use beambench_serial::{SerialError, SerialTransport};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    MARLIN_FAN_LASER_OFF_COMMAND, MARLIN_FINISH_MOVES_COMMAND, MARLIN_LASER_OFF_COMMAND,
    MarlinDialect, MarlinIdentity, MarlinIdentityDetector, MarlinIdentityProbeOutcome,
    MarlinIdentityProbeResult, MarlinIdentityProbeSequence, MarlinIdentityStatus,
    MarlinLaserCommandError, MarlinLaserCommands, MarlinLaserMode, MarlinPowerScale,
};

/// Marlin's host-side full-shutdown command.
///
/// This is sent as a normal line, never as a GRBL realtime byte. An activated
/// Beam Bench Marlin session requires `EMERGENCY_PARSER` so firmware can act on
/// the command without waiting for queue space.
pub const MARLIN_CANCEL_COMMAND: &str = "M112";

/// Upper bound on lines sent per tick so a burst of instant acknowledgements
/// cannot hold the service session lock for a whole job.
const MAX_LINES_PER_TICK: usize = 64;

/// Live lifecycle owned by the standard-Marlin serial adapter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarlinSessionState {
    #[default]
    Disconnected,
    Validating,
    Ready,
    Running,
    Paused,
    RecoveryRequired,
    Error,
}

/// Terminal result of the most recent Marlin job attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarlinJobOutcome {
    Completed,
    CancelCommandSentRecoveryRequired,
    FailedRecoveryRequired,
}

/// Timing and line limits for a conservative Marlin serial session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarlinSerialSessionConfig {
    pub acknowledgement_flow: AckFlowConfig,
    pub identity_timeout: Duration,
    pub homing_timeout: Duration,
    pub poll_interval: Duration,
}

impl Default for MarlinSerialSessionConfig {
    fn default() -> Self {
        Self {
            acknowledgement_flow: AckFlowConfig::default(),
            identity_timeout: Duration::from_secs(5),
            homing_timeout: Duration::from_secs(120),
            poll_interval: Duration::from_millis(5),
        }
    }
}

#[derive(Debug, Error)]
pub enum MarlinSessionError {
    #[error(transparent)]
    Serial(#[from] SerialError),
    #[error(transparent)]
    Acknowledgement(#[from] AckFlowError),
    #[error(transparent)]
    Motion(#[from] FiniteMotionError),
    #[error(transparent)]
    LaserCommand(#[from] MarlinLaserCommandError),
    #[error(
        "[emergency_stop_unconfirmed] {job_error}; emergency halt M112 failed: {stop_error}. Use the machine's physical emergency stop or disconnect laser power now."
    )]
    EmergencyStopFailed {
        job_error: Box<MarlinSessionError>,
        stop_error: SerialError,
    },
    #[error("cannot {action} while the Marlin session is {state:?}")]
    InvalidState {
        action: &'static str,
        state: MarlinSessionState,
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
    #[error("the Marlin identity probe has not completed")]
    MissingIdentityProbe,
    #[error("the Marlin identity probe ended with {outcome:?}")]
    IdentityProbeFailed { outcome: MarlinIdentityProbeOutcome },
    #[error("the controller did not provide an exact standard Marlin identity")]
    UnverifiedMarlinIdentity,
    #[error(
        "the controller reports the {dialect:?} Marlin-derived dialect, which requires its dedicated adapter"
    )]
    DedicatedDialectRequired { dialect: MarlinDialect },
    #[error("expected the {expected:?} Marlin-derived dialect, but detected {detected:?}")]
    DialectMismatch {
        expected: MarlinDialect,
        detected: MarlinDialect,
    },
    #[error("the Marlin build must report Cap:EMERGENCY_PARSER:1 before live jobs can run")]
    EmergencyParserRequired,
    #[error("unsafe Marlin job boundary: {reason}")]
    UnsafeJobBoundary { reason: &'static str },
}

/// Silence after an answer that shows no more fire replies are on the way.
const FIRE_REPLY_QUIET: Duration = Duration::from_millis(75);

#[derive(Debug, Clone, Default)]
struct MarlinModalState {
    relative_mode: bool,
    inches_mode: bool,
    uses_fan_pwm: bool,
    uses_spindle: bool,
    active_laser_command: Option<String>,
    active_inline_prefix: Option<&'static str>,
    last_feed_word: Option<String>,
}

impl MarlinModalState {
    fn observe_sent_line(&mut self, raw: &str) {
        // Which outputs the job has used, however the command is written. Missing
        // one would leave that laser on through a pause.
        for word in beambench_gcode::numeric_words(raw) {
            match word {
                // The rest of a display or host message is text.
                (b'M', 117.0 | 118.0) => break,
                (b'M', 3.0..=5.0) => self.uses_spindle = true,
                (b'M', 106.0 | 107.0) => self.uses_fan_pwm = true,
                _ => {}
            }
        }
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
        let cmd = first.to_ascii_uppercase();
        match cmd.as_str() {
            "M5" | "M5I" => {
                self.active_laser_command = None;
                self.active_inline_prefix = None;
            }
            "M107" => {
                self.active_laser_command = None;
            }
            "M106" => {
                let zero = tokens
                    .iter()
                    .skip(1)
                    .any(|token| token.eq_ignore_ascii_case("S0"));
                self.active_laser_command = (!zero).then(|| uncommented.to_string());
            }
            "M3" | "M4" | "M3I" | "M4I" => {
                let inline = cmd.ends_with('I')
                    || tokens
                        .iter()
                        .skip(1)
                        .any(|token| token.eq_ignore_ascii_case("I"));
                if inline {
                    self.active_inline_prefix = Some(if cmd.starts_with("M3") {
                        "M3 I"
                    } else {
                        "M4 I"
                    });
                    self.active_laser_command = None;
                } else {
                    let zero = tokens
                        .iter()
                        .skip(1)
                        .any(|token| token.eq_ignore_ascii_case("S0"));
                    self.active_inline_prefix = None;
                    self.active_laser_command = (!zero).then(|| uncommented.to_string());
                }
            }
            _ => {}
        }
    }

    /// Turn off every output the job has used, then let the queued moves end.
    ///
    /// A board whose laser runs from the fan output may have no spindle and
    /// reject `M5`. The fan alone does not show which laser it is, though: a
    /// spindle laser can use it for air assist.
    ///
    /// Moves that are already queued keep their own power, so sending the off
    /// command first does not blank them. Sending it after `M400` would leave
    /// the beam on while the head stands still.
    fn pause_commands(&self) -> Vec<String> {
        let mut commands = Vec::with_capacity(3);
        if self.uses_fan_pwm {
            commands.push(MARLIN_FAN_LASER_OFF_COMMAND.to_string());
        }
        if self.uses_spindle || !self.uses_fan_pwm {
            commands.push(MARLIN_LASER_OFF_COMMAND.to_string());
        }
        commands.push(MARLIN_FINISH_MOVES_COMMAND.to_string());
        commands
    }

    fn resume_commands(&self, next_job_line: Option<&str>) -> Vec<String> {
        let mut commands = Vec::new();
        commands.push(if self.relative_mode {
            "G91".to_string()
        } else {
            "G90".to_string()
        });
        if self.inches_mode {
            commands.push("G20".to_string());
        } else {
            commands.push("G21".to_string());
        }

        let next = next_job_line
            .map(beambench_gcode::line_modal_words)
            .unwrap_or_default();
        let next_is_cutting = next.cutting;
        let next_has_feed = next.feed.is_some();

        if next_is_cutting
            && !next_has_feed
            && let Some(feed_word) = &self.last_feed_word
        {
            commands.push(format!("G0 {feed_word}"));
        }

        if let Some(inline_prefix) = self.active_inline_prefix {
            commands.push(format!("{inline_prefix} S0"));
        } else if next_is_cutting && let Some(laser_cmd) = &self.active_laser_command {
            commands.push(laser_cmd.clone());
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
    /// Pause requested while a job line is still waiting for `ok`.
    AwaitingInFlightAck { pause_commands: Vec<String> },
    /// Streaming pause safety commands: `M5` and/or `M107`, then `M400`.
    DrainingPause(SideSequence),
    /// Streaming modal restoration commands before resuming the job flow.
    RestoringModal(SideSequence),
}

/// A standard-Marlin serial session with exact identity activation,
/// one-command-per-ack flow, controller-confirmed `M400` completion, live
/// finite motion / `M114` / `G92` / host-boundary pause / deadman fire, and a
/// fail-closed `M112` cancellation contract.
pub struct MarlinSerialSession {
    transport: Box<dyn SerialTransport>,
    config: MarlinSerialSessionConfig,
    state: MarlinSessionState,
    replies: crate::probe::Replies,
    identity_detector: MarlinIdentityDetector,
    last_identity_probe: Option<MarlinIdentityProbeResult>,
    last_position: Option<M114Position>,
    job_flow: Option<AcknowledgedLineFlow>,
    job_modal: MarlinModalState,
    pause_phase: Option<PausePhase>,
    manual_fire_active: bool,
    // An unnumbered ok belongs to the oldest outstanding fire command.
    fire_replies_due: usize,
    /// The controller answered an off command, then went quiet with replies
    /// still owed. Those replies were lost and will never arrive.
    fire_reply_lost: bool,
    /// Whether the last test fire asked for the fan output. Kept after it stops,
    /// so a second off command still goes to the right one.
    manual_fire_fan_pwm: bool,
    job_outcome: Option<MarlinJobOutcome>,
}

impl MarlinSerialSession {
    pub fn new(transport: Box<dyn SerialTransport>, config: MarlinSerialSessionConfig) -> Self {
        Self {
            transport,
            config,
            state: MarlinSessionState::Disconnected,
            replies: Default::default(),
            identity_detector: MarlinIdentityDetector::default(),
            last_identity_probe: None,
            last_position: None,
            job_flow: None,
            job_modal: MarlinModalState::default(),
            pause_phase: None,
            manual_fire_active: false,
            fire_replies_due: 0,
            fire_reply_lost: false,
            manual_fire_fan_pwm: false,
            job_outcome: None,
        }
    }

    pub const fn state(&self) -> MarlinSessionState {
        self.state
    }

    pub fn port_name(&self) -> &str {
        self.transport.port_name()
    }

    pub fn identity(&self) -> MarlinIdentity {
        self.identity_detector.identity()
    }

    pub fn last_identity_probe(&self) -> Option<&MarlinIdentityProbeResult> {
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
            Some(PausePhase::AwaitingInFlightAck { .. } | PausePhase::DrainingPause(_))
        )
    }

    pub const fn job_outcome(&self) -> Option<MarlinJobOutcome> {
        self.job_outcome
    }

    pub fn job_progress(&self) -> Option<AckFlowProgress> {
        self.job_flow.as_ref().map(AcknowledgedLineFlow::progress)
    }

    pub fn connect(&mut self) -> Result<(), MarlinSessionError> {
        self.require_state("connect", MarlinSessionState::Disconnected)?;
        if let Err(error) = self.transport.open() {
            self.state = MarlinSessionState::Error;
            return Err(error.into());
        }
        self.replies = Default::default();
        self.identity_detector = MarlinIdentityDetector::default();
        self.last_identity_probe = None;
        self.last_position = None;
        self.job_flow = None;
        self.job_modal = MarlinModalState::default();
        self.pause_phase = None;
        self.manual_fire_active = false;
        self.fire_replies_due = 0;
        self.fire_reply_lost = false;
        self.manual_fire_fan_pwm = false;
        self.job_outcome = None;
        self.state = MarlinSessionState::Validating;
        Ok(())
    }

    /// Run the bounded, read-only `M115` identity sequence.
    pub fn probe_identity(&mut self) -> Result<MarlinIdentityProbeResult, MarlinSessionError> {
        self.require_state("probe identity", MarlinSessionState::Validating)?;
        self.identity_detector = MarlinIdentityDetector::default();
        self.last_identity_probe = None;

        let result = self.probe_identity_inner();
        if result.is_err() {
            self.state = MarlinSessionState::Error;
        }
        result
    }

    fn probe_identity_inner(&mut self) -> Result<MarlinIdentityProbeResult, MarlinSessionError> {
        let mut sequence = MarlinIdentityProbeSequence::default();
        let command = sequence
            .begin()
            .expect("a new identity sequence must have one initial command");
        self.transport.write_line(command)?;
        let started = Instant::now();

        while !sequence.is_complete() {
            let mut received_line = false;
            while let Some(line) = self.transport.read_line()? {
                received_line = true;
                if started.elapsed() >= self.config.identity_timeout {
                    sequence.timeout();
                    break;
                }
                self.identity_detector.observe_line(&line);
                if let Some(event) = self.replies.classify(&line) {
                    sequence.observe(&event);
                }
                if sequence.is_complete() {
                    break;
                }
            }

            if sequence.is_complete() {
                break;
            }
            if started.elapsed() >= self.config.identity_timeout {
                sequence.timeout();
                break;
            }
            if !received_line && !self.config.poll_interval.is_zero() {
                std::thread::sleep(self.config.poll_interval);
            }
        }

        let result = sequence
            .finish(self.identity())
            .expect("identity sequence must be terminal before returning");
        self.last_identity_probe = Some(result.clone());
        Ok(result)
    }

    /// Activate only the exact standard-Marlin contract. Recognized vendor
    /// dialects remain available to their own adapters instead of inheriting
    /// generic Marlin commands.
    pub fn activate(&mut self) -> Result<(), MarlinSessionError> {
        self.activate_dialect(MarlinDialect::Generic, true)
    }

    /// Activate the exact Snapmaker 2.0 dialect through its dedicated command
    /// contract. Snapmaker's documented `M115` response reports its emergency
    /// parser disabled, so cancellation remains best-effort `M112` followed by
    /// mandatory reconnect instead of claiming an immediate physical stop.
    pub fn activate_snapmaker(&mut self) -> Result<(), MarlinSessionError> {
        self.activate_dialect(MarlinDialect::Snapmaker, false)
    }

    fn activate_dialect(
        &mut self,
        expected_dialect: MarlinDialect,
        require_emergency_parser: bool,
    ) -> Result<(), MarlinSessionError> {
        self.require_state("activate", MarlinSessionState::Validating)?;
        let probe = self
            .last_identity_probe
            .as_ref()
            .ok_or(MarlinSessionError::MissingIdentityProbe)?;
        if probe.outcome != MarlinIdentityProbeOutcome::Succeeded {
            return Err(MarlinSessionError::IdentityProbeFailed {
                outcome: probe.outcome,
            });
        }

        let identity = &probe.identity;
        if identity.status != MarlinIdentityStatus::Identified
            || identity.firmware_identity.as_deref() != Some("Marlin")
        {
            return Err(MarlinSessionError::UnverifiedMarlinIdentity);
        }
        if identity.dialect != expected_dialect {
            if expected_dialect == MarlinDialect::Generic
                && identity.dialect == MarlinDialect::Snapmaker
            {
                return Err(MarlinSessionError::DedicatedDialectRequired {
                    dialect: identity.dialect,
                });
            }
            return Err(MarlinSessionError::DialectMismatch {
                expected: expected_dialect,
                detected: identity.dialect,
            });
        }
        if require_emergency_parser && identity.capabilities.get("EMERGENCY_PARSER") != Some(&true)
        {
            return Err(MarlinSessionError::EmergencyParserRequired);
        }

        self.state = MarlinSessionState::Ready;
        Ok(())
    }

    /// Execute an acknowledged finite relative jog (`G91` -> `G0` -> `G90` ->
    /// `M400`). Uses `G0` rapid motion so the laser remains strictly off, and
    /// restores `G90` even if the motion command is rejected.
    pub fn jog(
        &mut self,
        dx: f64,
        dy: f64,
        dz: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), MarlinSessionError> {
        self.require_idle_without_fire("jog")?;
        let move_command = format_relative_jog_g0(dx, dy, dz, feed_mm_min)?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G91", timeout)?;
        let move_result = self.send_acknowledged_command(&move_command, timeout);
        let restore_result = self.send_acknowledged_command("G90", timeout);
        move_result?;
        restore_result?;
        self.send_acknowledged_command(MARLIN_FINISH_MOVES_COMMAND, timeout)?;
        Ok(())
    }

    /// Execute an acknowledged absolute positioning move (`G90` -> `G0` -> `M400`).
    pub fn move_to(
        &mut self,
        x: f64,
        y: f64,
        z: Option<f64>,
        feed_mm_min: f64,
    ) -> Result<(), MarlinSessionError> {
        self.require_idle_without_fire("move to position")?;
        let move_command = format_absolute_move_g0(x, y, z, feed_mm_min)?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G90", timeout)?;
        self.send_acknowledged_command(&move_command, timeout)?;
        self.send_acknowledged_command(MARLIN_FINISH_MOVES_COMMAND, timeout)?;
        Ok(())
    }

    /// Run a gated homing cycle (`G28` when `home_z` is true, otherwise
    /// `G28 X Y`) followed by `M400`.
    pub fn home(&mut self, home_z: bool) -> Result<(), MarlinSessionError> {
        self.home_with_output(home_z, MarlinLaserMode::Standard, &|| false)
    }

    /// A reconnect clears local flags, but the controller may still have
    /// active output. Wait for the configured output to turn off before G28.
    pub fn home_with_output(
        &mut self,
        home_z: bool,
        mode: MarlinLaserMode,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), MarlinSessionError> {
        self.require_idle_without_fire("home")?;
        let off_timeout = self
            .config
            .acknowledgement_flow
            .acknowledgement_timeout
            .min(Duration::from_secs(2));
        let started = Instant::now();
        let home_command = if home_z { "G28" } else { "G28 X Y" };
        let timeout = self.config.homing_timeout;
        let result = self
            .send_until(mode.boundary_off_command(), off_timeout, &|| {
                cancelled() || started.elapsed() >= off_timeout
            })
            .and_then(|_| self.send_until(home_command, timeout, cancelled))
            .and_then(|_| self.send_until(MARLIN_FINISH_MOVES_COMMAND, timeout, cancelled));
        if result.is_err() {
            // An outstanding, unnumbered ok could otherwise authorize a
            // subsequent Home. Stop stays available during recovery.
            self.state = MarlinSessionState::RecoveryRequired;
        }
        result.map(|_| ())
    }

    /// Query idle position via `M114` and parse X/Y/Z coordinates.
    pub fn query_position(&mut self) -> Result<M114Position, MarlinSessionError> {
        self.query_position_with_timeout(self.config.acknowledgement_flow.acknowledgement_timeout)
    }

    /// Query idle position via `M114` with an explicit bounded timeout.
    pub fn query_position_with_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<M114Position, MarlinSessionError> {
        self.require_idle_without_fire("query position")?;
        let lines = self.send_acknowledged_command("M114", timeout)?;
        let position = lines
            .iter()
            .find_map(|line| parse_m114_position(line))
            .ok_or(MarlinSessionError::UnparseablePositionResponse)?;
        self.last_position = Some(position);
        Ok(position)
    }

    /// Set the current laser position as `(0, 0)` using `G92 X0 Y0`.
    pub fn set_user_origin(&mut self) -> Result<(), MarlinSessionError> {
        self.require_idle_without_fire("set user origin")?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G92 X0 Y0", timeout)?;
        Ok(())
    }

    /// Clear `G92` work-coordinate offsets using `G92.1`.
    pub fn reset_user_origin(&mut self) -> Result<(), MarlinSessionError> {
        self.require_idle_without_fire("reset user origin")?;
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.send_acknowledged_command("G92.1", timeout)?;
        Ok(())
    }

    /// Start stationary low-power manual test fire (`M3 S…` or `M106 S…` in
    /// explicit FanPwm mode). Caller must pair with a deadman timer and
    /// [`manual_fire_off`](Self::manual_fire_off).
    pub fn manual_fire_on(
        &mut self,
        mode: MarlinLaserMode,
        power_scale: MarlinPowerScale,
        power_percent: f64,
    ) -> Result<u32, MarlinSessionError> {
        self.manual_fire_on_until(mode, power_scale, power_percent, &|| false)
    }

    pub fn manual_fire_on_until(
        &mut self,
        mode: MarlinLaserMode,
        power_scale: MarlinPowerScale,
        power_percent: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u32, MarlinSessionError> {
        // Even a refused request is followed by an off command. It must go to
        // the output that was asked for, unless another fire is still on.
        if !self.manual_fire_active {
            self.manual_fire_fan_pwm = mode == MarlinLaserMode::FanPwm;
        }
        self.require_idle_without_fire("start manual fire")?;
        if !power_percent.is_finite() || power_percent <= 0.0 || power_percent > 100.0 {
            return Err(MarlinSessionError::InvalidFirePower);
        }
        // Stationary test fire must use a non-motion activation command:
        // FanPwm uses M106; Standard/Inline/Snapmaker use M3.
        let stationary_mode = match mode {
            MarlinLaserMode::FanPwm => MarlinLaserMode::FanPwm,
            MarlinLaserMode::Standard
            | MarlinLaserMode::ContinuousInline
            | MarlinLaserMode::DynamicInline => MarlinLaserMode::Standard,
        };
        let commands = MarlinLaserCommands::new(stationary_mode, power_scale)?;
        let raw_s = commands.power_value(power_percent)?.max(1);
        let fire_command = match stationary_mode {
            MarlinLaserMode::FanPwm => format!("M106 S{raw_s}"),
            _ => format!("M3 S{raw_s}"),
        };
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        self.manual_fire_active = true;
        if let Err(error) = self.send_until(&fire_command, timeout, cancelled) {
            let _ = self.manual_fire_off();
            return Err(error);
        }
        Ok(raw_s)
    }

    /// Stop manual test fire with the off command of the output it used: `M107`
    /// for FanPwm, otherwise `M5`. Always sends it, even when no fire is known.
    pub fn manual_fire_off(&mut self) -> Result<(), MarlinSessionError> {
        if !self.manual_fire_active && self.state != MarlinSessionState::Ready {
            return Err(MarlinSessionError::InvalidState {
                action: "stop manual fire",
                state: self.state,
            });
        }
        // Defensive off requests must also use a bounded absolute wait.
        self.manual_fire_active = true;
        self.settle_fire_replies();
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        let off_command = if self.manual_fire_fan_pwm {
            MARLIN_FAN_LASER_OFF_COMMAND
        } else {
            MARLIN_LASER_OFF_COMMAND
        };
        self.send_acknowledged_command(off_command, timeout)?;
        self.manual_fire_active = false;
        self.fire_replies_due = 0;
        self.fire_reply_lost = false;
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
                self.replies.classify(&line),
                Some(LineProtocolEvent::Acknowledged { .. })
            ) {
                self.fire_replies_due = self.fire_replies_due.saturating_sub(1);
            }
        }
        if std::mem::take(&mut self.fire_reply_lost) {
            self.fire_replies_due = 0;
        }
    }

    pub fn start_job(&mut self, commands: Vec<String>) -> Result<(), MarlinSessionError> {
        self.require_idle_without_fire("start a job")?;
        validate_job_completion_contract(&commands)?;
        self.job_flow = Some(AcknowledgedLineFlow::new(
            commands,
            self.config.acknowledgement_flow,
        )?);
        self.job_modal = MarlinModalState::default();
        self.pause_phase = None;
        self.job_outcome = None;
        self.state = MarlinSessionState::Running;
        Ok(())
    }

    /// Request a host-boundary pause: stop feeding further job lines, wait for
    /// any single in-flight line acknowledgement, then send `M5` + `M400`
    /// (`M107` + `M400` in FanPwm jobs). Once `M400` is acknowledged, the session
    /// enters [`MarlinSessionState::Paused`].
    pub fn pause_job(&mut self) -> Result<(), MarlinSessionError> {
        self.require_state("pause a job", MarlinSessionState::Running)?;
        if self.is_pausing() {
            return Ok(());
        }
        let pause_commands = self.job_modal.pause_commands();
        let in_flight = self
            .job_flow
            .as_ref()
            .is_some_and(|flow| flow.progress().in_flight_index.is_some());
        self.pause_phase = Some(if in_flight {
            PausePhase::AwaitingInFlightAck { pause_commands }
        } else {
            PausePhase::DrainingPause(SideSequence::new(pause_commands))
        });
        let result = self.tick_inner(Instant::now()).map(|_| ());
        if let Err(job_error) = result {
            return Err(self.fail_job_with_emergency_stop(job_error));
        }
        Ok(())
    }

    /// Resume a paused job: restore modal positioning/feed/laser state safely
    /// and continue feeding the remaining lines in order.
    pub fn resume_job(&mut self) -> Result<(), MarlinSessionError> {
        self.require_state("resume a job", MarlinSessionState::Paused)?;
        let next_line = self
            .job_flow
            .as_ref()
            .and_then(|flow| flow.ready_line().map(|ready| ready.line));
        let restore_commands = self.job_modal.resume_commands(next_line);
        self.pause_phase = (!restore_commands.is_empty())
            .then(|| PausePhase::RestoringModal(SideSequence::new(restore_commands)));
        self.state = MarlinSessionState::Running;
        Ok(())
    }

    /// Advance one live job tick. Sends stay acknowledgement-gated (one line
    /// in flight), but the tick pumps as many rounds as buffered
    /// acknowledgements allow so throughput is bounded by the controller's
    /// ack latency, not the service tick cadence. The tick never blocks
    /// waiting for the controller.
    pub fn tick(&mut self, now: Instant) -> Result<Vec<LineProtocolEvent>, MarlinSessionError> {
        if self.state == MarlinSessionState::Paused {
            return Ok(Vec::new());
        }
        self.require_state("advance a job", MarlinSessionState::Running)?;
        let result = self.tick_inner(now);
        if let Err(job_error) = result {
            return Err(self.fail_job_with_emergency_stop(job_error));
        }
        result
    }

    fn fail_job_with_emergency_stop(
        &mut self,
        job_error: MarlinSessionError,
    ) -> MarlinSessionError {
        // A failed job (lost acknowledgements, a controller error, a link
        // fault) does not prove the controller stopped: queued moves may
        // still be running with the laser on. Halt it, best effort.
        if let Some(flow) = self.job_flow.as_mut() {
            flow.cancel();
        }
        self.pause_phase = None;
        self.state = MarlinSessionState::RecoveryRequired;
        self.job_outcome = Some(MarlinJobOutcome::FailedRecoveryRequired);
        match self.transport.write_line(MARLIN_CANCEL_COMMAND) {
            Ok(()) => job_error,
            Err(stop_error) => MarlinSessionError::EmergencyStopFailed {
                job_error: Box::new(job_error),
                stop_error,
            },
        }
    }

    fn tick_inner(&mut self, now: Instant) -> Result<Vec<LineProtocolEvent>, MarlinSessionError> {
        let mut events = Vec::new();
        let mut sent = 0;
        let mut received = 0;

        loop {
            let mut progressed = false;
            match self.pause_phase.take() {
                Some(PausePhase::AwaitingInFlightAck { pause_commands }) => {
                    let flow = self
                        .job_flow
                        .as_mut()
                        .expect("running Marlin session must own a job flow");
                    flow.check_timeout(now)?;
                    while received < 256 {
                        let Some(line) = self.transport.read_line()? else {
                            break;
                        };
                        received += 1;
                        let Some(event) = self.replies.classify(&line) else {
                            continue;
                        };
                        flow.observe(&event, now)?;
                        events.push(event);
                        progressed = true;
                        if flow.progress().in_flight_index.is_none() {
                            break;
                        }
                    }
                    if flow.progress().in_flight_index.is_none() {
                        if flow.is_complete() {
                            self.state = MarlinSessionState::Ready;
                            self.job_outcome = Some(MarlinJobOutcome::Completed);
                            break;
                        }
                        self.pause_phase =
                            Some(PausePhase::DrainingPause(SideSequence::new(pause_commands)));
                        progressed = true;
                    } else {
                        self.pause_phase = Some(PausePhase::AwaitingInFlightAck { pause_commands });
                    }
                }
                Some(PausePhase::DrainingPause(mut seq)) => {
                    let step_progressed =
                        self.pump_side_sequence(&mut seq, now, &mut sent, &mut events)?;
                    progressed |= step_progressed;
                    if seq.is_complete() {
                        self.state = MarlinSessionState::Paused;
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
                        .expect("running Marlin session must own a job flow");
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
                    while received < 256 {
                        let Some(line) = self.transport.read_line()? else {
                            break;
                        };
                        received += 1;
                        let Some(event) = self.replies.classify(&line) else {
                            continue;
                        };
                        flow.observe(&event, now)?;
                        events.push(event);
                        progressed = true;
                    }
                    if flow.is_complete() {
                        self.state = MarlinSessionState::Ready;
                        self.job_outcome = Some(MarlinJobOutcome::Completed);
                        break;
                    }
                }
            }

            if !progressed || sent >= MAX_LINES_PER_TICK || received >= 256 {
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
    ) -> Result<bool, MarlinSessionError> {
        let timeout = self.config.acknowledgement_flow.acknowledgement_timeout;
        if let Some(in_flight_since) = seq.in_flight_since
            && now.saturating_duration_since(in_flight_since) >= timeout
        {
            let command = seq
                .commands
                .get(seq.next_index.saturating_sub(1))
                .cloned()
                .unwrap_or_default();
            return Err(MarlinSessionError::CommandTimedOut { command });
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

        for _ in 0..256 {
            let Some(line) = self.transport.read_line()? else {
                break;
            };
            let Some(event) = self.replies.classify(&line) else {
                continue;
            };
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
                    return Err(MarlinSessionError::CommandRejected {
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
    ) -> Result<Vec<String>, MarlinSessionError> {
        self.send_until(command, timeout, &|| false)
    }

    fn send_until(
        &mut self,
        command: &str,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<String>, MarlinSessionError> {
        // Fire has a wall-clock budget from before the write. A continuous
        // stream of busy or informational lines must never extend it.
        let started = Instant::now();
        let timeout = if self.manual_fire_active {
            timeout.min(Duration::from_millis(150))
        } else {
            timeout
        };
        if cancelled() {
            return Err(MarlinSessionError::CommandTimedOut {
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
                return Err(MarlinSessionError::CommandTimedOut {
                    command: command.to_owned(),
                });
            }
            let mut received_line = false;
            while let Some(line) = self.transport.read_line()? {
                received_line = true;
                let Some(event) = self.replies.classify(&line) else {
                    if cancelled() || last_activity.elapsed() >= timeout {
                        return Err(MarlinSessionError::CommandTimedOut {
                            command: command.to_owned(),
                        });
                    }
                    continue;
                };
                last_line = Some(Instant::now());
                let earlier_reply = self.manual_fire_active && self.fire_replies_due > 1;
                if self.manual_fire_active {
                    // Marlin can follow a rejection or resend request with an
                    // ok for the same command. Only that ok settles its reply.
                    if matches!(event, LineProtocolEvent::Acknowledged { .. }) {
                        self.fire_replies_due = self.fire_replies_due.saturating_sub(1);
                        answered = true;
                    }
                    if cancelled() || started.elapsed() >= timeout {
                        return Err(MarlinSessionError::CommandTimedOut {
                            command: command.to_string(),
                        });
                    }
                } else if cancelled() {
                    return Err(MarlinSessionError::CommandTimedOut {
                        command: command.to_owned(),
                    });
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
                        return Err(MarlinSessionError::CommandRejected {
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
                return Err(MarlinSessionError::CommandTimedOut {
                    command: command.to_string(),
                });
            }
            if !received_line && !self.config.poll_interval.is_zero() {
                std::thread::sleep(
                    self.config
                        .poll_interval
                        .min(timeout.saturating_sub(last_activity.elapsed())),
                );
            }
        }
    }

    /// Request Marlin's immediate full shutdown and require a reconnect before
    /// any further command. Sending the command is not reported as a confirmed
    /// physical emergency stop.
    pub fn cancel_job(&mut self) -> Result<(), MarlinSessionError> {
        if !matches!(
            self.state,
            MarlinSessionState::Running | MarlinSessionState::Paused
        ) {
            return Err(MarlinSessionError::InvalidState {
                action: "cancel a job",
                state: self.state,
            });
        }
        self.emergency_shutdown()
    }

    /// Send Marlin's full-shutdown command from Ready, Running, Paused, or
    /// RecoveryRequired and require reconnect/recovery before any further command.
    pub fn emergency_shutdown(&mut self) -> Result<(), MarlinSessionError> {
        // RecoveryRequired is included: after a failed job or a first
        // shutdown attempt, the halt must still be sendable.
        if !matches!(
            self.state,
            MarlinSessionState::Ready
                | MarlinSessionState::Running
                | MarlinSessionState::Paused
                | MarlinSessionState::RecoveryRequired
        ) {
            return Err(MarlinSessionError::InvalidState {
                action: "request emergency shutdown",
                state: self.state,
            });
        }
        if let Some(flow) = self.job_flow.as_mut() {
            flow.cancel();
        }
        self.pause_phase = None;
        self.state = MarlinSessionState::RecoveryRequired;

        match self.transport.write_line(MARLIN_CANCEL_COMMAND) {
            Ok(()) => {
                // A failed halt keeps the hold, so the off command is retried.
                self.manual_fire_active = false;
                self.fire_replies_due = 0;
                self.fire_reply_lost = false;
                self.manual_fire_fan_pwm = false;
                self.job_outcome = Some(MarlinJobOutcome::CancelCommandSentRecoveryRequired);
                Ok(())
            }
            Err(error) => {
                self.job_outcome = Some(MarlinJobOutcome::FailedRecoveryRequired);
                Err(error.into())
            }
        }
    }

    /// Close a non-running session. A running or paused job must first take the
    /// explicit cancellation path so closing a serial port never masquerades as
    /// a stop. If manual fire is active, sends `M5` (`M107` in FanPwm) before
    /// closing the port.
    pub fn disconnect(&mut self) -> Result<(), MarlinSessionError> {
        if matches!(
            self.state,
            MarlinSessionState::Running | MarlinSessionState::Paused
        ) {
            return Err(MarlinSessionError::InvalidState {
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
            self.transport.close().map_err(MarlinSessionError::from)
        } else {
            Ok(())
        };
        self.identity_detector = MarlinIdentityDetector::default();
        self.last_identity_probe = None;
        self.last_position = None;
        self.job_flow = None;
        self.pause_phase = None;
        self.manual_fire_active = false;
        self.fire_replies_due = 0;
        self.fire_reply_lost = false;
        self.manual_fire_fan_pwm = false;
        self.state = MarlinSessionState::Disconnected;
        fire_stop_result?;
        close_result?;
        Ok(())
    }

    fn require_idle_without_fire(&self, action: &'static str) -> Result<(), MarlinSessionError> {
        self.require_state(action, MarlinSessionState::Ready)?;
        if self.manual_fire_active {
            return Err(MarlinSessionError::ManualFireActive { action });
        }
        Ok(())
    }

    fn require_state(
        &self,
        action: &'static str,
        expected: MarlinSessionState,
    ) -> Result<(), MarlinSessionError> {
        if self.state == expected {
            return Ok(());
        }
        Err(MarlinSessionError::InvalidState {
            action,
            state: self.state,
        })
    }
}

fn validate_job_completion_contract(commands: &[String]) -> Result<(), MarlinSessionError> {
    if commands.last().map(|line| line.trim()) != Some(MARLIN_FINISH_MOVES_COMMAND) {
        return Err(MarlinSessionError::UnsafeJobBoundary {
            reason: "M400 must be the final command",
        });
    }

    let before_barrier = &commands[..commands.len() - 1];
    let Some(final_off_index) = before_barrier
        .iter()
        .rposition(|line| matches!(line.trim(), "M5" | "M5 I" | "M107"))
    else {
        return Err(MarlinSessionError::UnsafeJobBoundary {
            reason: "a final M5, M5 I, or M107 is required before M400",
        });
    };

    if before_barrier[final_off_index + 1..]
        .iter()
        .any(|line| is_laser_activation(line))
    {
        return Err(MarlinSessionError::UnsafeJobBoundary {
            reason: "laser activation appears after the final laser-off command",
        });
    }
    Ok(())
}

fn is_laser_activation(line: &str) -> bool {
    beambench_gcode::numeric_words(line)
        .any(|(word, n)| word == b'M' && matches!(n, 3. | 4. | 106.))
}

#[cfg(test)]
mod tests {
    #[test]
    fn standalone_feed_is_restored_after_perforation_pause() {
        let mut state = MarlinModalState::default();
        state.observe_sent_line("G1 X2 S1 F100");
        state.observe_sent_line("F1200");
        assert!(
            state
                .resume_commands(Some("G1 X3 S2"))
                .contains(&"G0 F1200".to_string())
        );
    }
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use beambench_serial::SerialTransport;

    use super::*;

    #[derive(Debug, Default)]
    struct ScriptState {
        busy_forever: bool,
        fail_halt_writes: usize,
        rx: VecDeque<String>,
        tx: Vec<String>,
        auto_ack_jobs: bool,
    }

    #[derive(Clone)]
    struct ScriptHandle {
        state: Arc<Mutex<ScriptState>>,
    }

    impl ScriptHandle {
        fn sent_lines(&self) -> Vec<String> {
            self.state.lock().unwrap().tx.clone()
        }
    }

    struct ScriptedTransport {
        open: bool,
        state: Arc<Mutex<ScriptState>>,
        identity_lines: Vec<String>,
    }

    impl ScriptedTransport {
        fn new(identity_lines: &[&str], auto_ack_jobs: bool) -> (Self, ScriptHandle) {
            let state = Arc::new(Mutex::new(ScriptState {
                auto_ack_jobs,
                ..ScriptState::default()
            }));
            (
                Self {
                    open: false,
                    state: Arc::clone(&state),
                    identity_lines: identity_lines
                        .iter()
                        .map(|line| (*line).to_string())
                        .collect(),
                },
                ScriptHandle { state },
            )
        }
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
            if line == MARLIN_CANCEL_COMMAND && state.fail_halt_writes > 0 {
                state.fail_halt_writes -= 1;
                return Err(SerialError::WriteFailed("injected halt failure".into()));
            }
            if line == "M115" {
                state.rx.extend(self.identity_lines.iter().cloned());
            } else if line != MARLIN_CANCEL_COMMAND && state.auto_ack_jobs {
                state.rx.push_back("ok".to_string());
            }
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            let mut state = self.state.lock().unwrap();
            let mut data = Vec::new();
            while let Some(line) = state.rx.pop_front() {
                data.extend_from_slice(line.as_bytes());
                data.push(b'\n');
            }
            Ok(data)
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            let mut state = self.state.lock().unwrap();
            if state.busy_forever {
                return Ok(Some("busy: processing".into()));
            }
            Ok(state.rx.pop_front())
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            Ok(())
        }

        fn port_name(&self) -> &str {
            "scripted-marlin"
        }
    }

    fn standard_identity(emergency_parser: bool) -> Vec<String> {
        vec![
            "FIRMWARE_NAME:Marlin 2.1.3 SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Laser Cutter".to_string(),
            format!(
                "Cap:EMERGENCY_PARSER:{}",
                if emergency_parser { 1 } else { 0 }
            ),
            "ok".to_string(),
        ]
    }

    fn snapmaker_identity() -> Vec<String> {
        vec![
            "FIRMWARE_NAME:Marlin SM2-4.7.2 SOURCE_CODE_URL:https://github.com/whimsycwd/SnapmakerMarlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:GD32F305VGT6".to_string(),
            "Cap:EMERGENCY_PARSER:0".to_string(),
            "ok".to_string(),
        ]
    }

    fn session(
        identity_lines: &[String],
        auto_ack_jobs: bool,
    ) -> (MarlinSerialSession, ScriptHandle) {
        let refs: Vec<_> = identity_lines.iter().map(String::as_str).collect();
        let (transport, handle) = ScriptedTransport::new(&refs, auto_ack_jobs);
        let config = MarlinSerialSessionConfig {
            acknowledgement_flow: AckFlowConfig {
                max_line_bytes: 256,
                acknowledgement_timeout: Duration::from_secs(1),
            },
            identity_timeout: Duration::from_millis(50),
            homing_timeout: Duration::from_millis(200),
            poll_interval: Duration::ZERO,
        };
        (
            MarlinSerialSession::new(Box::new(transport), config),
            handle,
        )
    }

    #[test]
    fn unsolicited_status_cannot_complete_identity() {
        for key in ["sys_staus: 0", "echo:SYS_STATUS: 0"] {
            let mut lines = standard_identity(true);
            lines.splice(1..1, [key.into(), "ok".into()]);
            let (mut serial, _) = session(&lines, false);
            connect_and_activate(&mut serial);
            lines.pop();
            let (mut serial, _) = session(&lines, false);
            serial.connect().unwrap();
            assert_eq!(
                serial.probe_identity().unwrap().outcome,
                MarlinIdentityProbeOutcome::TimedOut
            );
            assert!(serial.activate().is_err());
        }
    }

    #[test]
    fn status_acknowledgements_over_multiple_ticks_do_not_feed_the_job() {
        let (mut serial, handle) = session(&standard_identity(true), false);
        connect_and_activate(&mut serial);
        serial.start_job(vec!["M5".into(), "M400".into()]).unwrap();
        for reply in ["sys_staus: 0", "echo:SYS_STATUS: 0", "ok", "ok"] {
            handle.state.lock().unwrap().rx.push_back(reply.into());
            serial.tick(Instant::now()).unwrap();
            assert_eq!(handle.sent_lines(), ["M115", "M5"]);
        }
        handle.state.lock().unwrap().rx.push_back("ok".into());
        serial.tick(Instant::now()).unwrap();
        assert_eq!(handle.sent_lines(), ["M115", "M5", "M400"]);
    }

    #[test]
    fn unsolicited_traffic_does_not_keep_an_unanswered_command_alive() {
        let (mut serial, handle) = session(&standard_identity(true), false);
        connect_and_activate(&mut serial);
        let mut state = handle.state.lock().unwrap();
        state.rx.extend(
            ["sys_status: 0", "ok"]
                .into_iter()
                .cycle()
                .take(10000)
                .map(str::to_owned),
        );
        drop(state);
        assert!(matches!(
            serial.send_acknowledged_command("M400", Duration::from_micros(50)),
            Err(MarlinSessionError::CommandTimedOut { .. })
        ));
        assert!(!handle.state.lock().unwrap().rx.is_empty());
    }

    #[test]
    fn possible_artisan_never_activates_either_live_driver() {
        for version in ["V2.2.32-1117", "SM2-4.7.2"] {
            let (mut serial, handle) = session(
                &[
                    format!(
                        "FIRMWARE_NAME:Marlin {version} PROTOCOL_VERSION:1.0 MACHINE_TYPE:STM32F407VGT6 EXTRUDER_COUNT:2 AXIS_COUNT:5"
                    ),
                    "Cap:EMERGENCY_PARSER:1".into(),
                    "ok".into(),
                ],
                false,
            );
            serial.connect().unwrap();
            assert!(
                serial
                    .probe_identity()
                    .unwrap()
                    .identity
                    .positive_identity()
                    .is_none()
            );
            assert!(serial.activate().is_err());
            assert!(serial.activate_snapmaker().is_err());
            assert_eq!(handle.sent_lines(), ["M115"]);
        }
    }

    fn connect_and_activate(session: &mut MarlinSerialSession) {
        session.connect().unwrap();
        let probe = session.probe_identity().unwrap();
        assert_eq!(probe.outcome, MarlinIdentityProbeOutcome::Succeeded);
        session.activate().unwrap();
    }

    #[test]
    fn failed_job_sends_shutdown_and_estop_can_resend_it() {
        let (mut session, handle) = session(&standard_identity(true), false);
        connect_and_activate(&mut session);
        session.start_job(vec!["M5".into(), "M400".into()]).unwrap();
        let now = Instant::now();
        session.tick(now).unwrap();
        assert!(session.tick(now + Duration::from_secs(2)).is_err());
        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        // Lost acknowledgements do not prove the controller stopped.
        assert_eq!(
            handle.sent_lines().last().map(String::as_str),
            Some(MARLIN_CANCEL_COMMAND),
            "a failed job must send the shutdown command"
        );
        let sent = handle.sent_lines().len();
        session.emergency_shutdown().unwrap();
        assert_eq!(
            handle.sent_lines().len(),
            sent + 1,
            "E-stop must resend M112"
        );
        assert_eq!(
            handle.sent_lines().last().map(String::as_str),
            Some(MARLIN_CANCEL_COMMAND)
        );
        session.disconnect().unwrap();
    }

    #[test]
    fn exact_standard_marlin_runs_one_line_per_ack_to_a_final_m400() {
        let (mut session, handle) = session(&standard_identity(true), true);
        connect_and_activate(&mut session);
        session
            .start_job(vec![
                "M5".to_string(),
                "G0 X10 Y10".to_string(),
                "M400".to_string(),
            ])
            .unwrap();

        // Every write is acknowledged synchronously, so the ack-gated pump
        // streams the whole job in one tick while preserving strict ordering.
        session.tick(Instant::now()).unwrap();

        assert_eq!(session.state(), MarlinSessionState::Ready);
        assert_eq!(session.job_outcome(), Some(MarlinJobOutcome::Completed));
        assert_eq!(session.job_progress().unwrap().acknowledged_lines, 3);
        assert_eq!(handle.sent_lines(), ["M115", "M5", "G0 X10 Y10", "M400"]);
    }

    #[test]
    fn tick_pumps_every_buffered_acknowledgement_instead_of_one_line_per_tick() {
        let (mut session, handle) = session(&standard_identity(true), true);
        connect_and_activate(&mut session);
        let mut commands: Vec<String> = (0..30).map(|i| format!("G1 X{i}")).collect();
        commands.push("M5".to_string());
        commands.push("M400".to_string());
        session.start_job(commands).unwrap();

        // Every write is acknowledged synchronously by the transport, so a
        // single tick must stream the whole job. One-line-per-tick throttling
        // capped real jobs at the service tick cadence (~20 lines/s), starving
        // the motion planner with the laser energized at every dwell.
        session.tick(Instant::now()).unwrap();

        assert_eq!(session.state(), MarlinSessionState::Ready);
        assert_eq!(session.job_outcome(), Some(MarlinJobOutcome::Completed));
        assert_eq!(handle.sent_lines().len(), 33); // M115 + 30 moves + M5 + M400
    }

    #[test]
    fn cancellation_sends_m112_even_with_a_command_in_flight() {
        let (mut session, handle) = session(&standard_identity(true), false);
        connect_and_activate(&mut session);
        session
            .start_job(vec!["M5".to_string(), "M400".to_string()])
            .unwrap();
        session.tick(Instant::now()).unwrap();

        session.cancel_job().unwrap();

        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        assert_eq!(
            session.job_outcome(),
            Some(MarlinJobOutcome::CancelCommandSentRecoveryRequired)
        );
        assert_eq!(handle.sent_lines(), ["M115", "M5", "M112"]);
        assert!(session.start_job(vec![]).is_err());
    }

    #[test]
    fn emergency_shutdown_is_available_before_a_job_starts() {
        let (mut session, handle) = session(&standard_identity(true), true);
        connect_and_activate(&mut session);

        session.emergency_shutdown().unwrap();

        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        assert_eq!(handle.sent_lines(), ["M115", "M112"]);
    }

    #[test]
    fn missing_emergency_parser_cannot_activate_live_jobs() {
        let (mut session, _) = session(&standard_identity(false), true);
        session.connect().unwrap();
        session.probe_identity().unwrap();

        assert!(matches!(
            session.activate(),
            Err(MarlinSessionError::EmergencyParserRequired)
        ));
        assert_eq!(session.state(), MarlinSessionState::Validating);
    }

    #[test]
    fn snapmaker_identity_is_reserved_for_its_dedicated_adapter() {
        let lines = snapmaker_identity();
        let (mut session, _) = session(&lines, true);
        session.connect().unwrap();
        session.probe_identity().unwrap();

        assert!(matches!(
            session.activate(),
            Err(MarlinSessionError::DedicatedDialectRequired {
                dialect: MarlinDialect::Snapmaker
            })
        ));
    }

    #[test]
    fn exact_snapmaker_2_activates_without_claiming_an_emergency_parser() {
        let (mut session, handle) = session(&snapmaker_identity(), false);
        session.connect().unwrap();
        let probe = session.probe_identity().unwrap();
        assert_eq!(probe.identity.dialect, MarlinDialect::Snapmaker);
        session.activate_snapmaker().unwrap();
        session
            .start_job(vec!["M5".to_string(), "M400".to_string()])
            .unwrap();
        session.tick(Instant::now()).unwrap();

        session.cancel_job().unwrap();

        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        assert_eq!(handle.sent_lines(), ["M115", "M5", "M112"]);
    }

    #[test]
    fn final_off_cannot_be_followed_by_packed_or_padded_power_commands() {
        for line in ["M03 S1", "G90 m04S100", "(header) N12 M0106S20"] {
            assert!(
                validate_job_completion_contract(&["M5".into(), line.into(), "M400".into()])
                    .is_err()
            );
        }
        assert!(!is_laser_activation("G0 X1 (M3) ; M04"));
    }
    #[test]
    fn jobs_without_a_terminal_off_and_completion_barrier_are_rejected() {
        let (mut session, _) = session(&standard_identity(true), true);
        connect_and_activate(&mut session);

        assert!(matches!(
            session.start_job(vec!["M5".to_string(), "G0 X0".to_string()]),
            Err(MarlinSessionError::UnsafeJobBoundary { .. })
        ));
        assert!(matches!(
            session.start_job(vec!["M3 S10".to_string(), "M400".to_string()]),
            Err(MarlinSessionError::UnsafeJobBoundary { .. })
        ));
        assert!(matches!(
            session.start_job(vec![
                "M5".to_string(),
                "M3 S10".to_string(),
                "M400".to_string(),
            ]),
            Err(MarlinSessionError::UnsafeJobBoundary { .. })
        ));
    }

    #[test]
    fn acknowledgement_timeout_requires_recovery() {
        let (mut session, _) = session(&standard_identity(true), false);
        connect_and_activate(&mut session);
        session
            .start_job(vec!["M5".to_string(), "M400".to_string()])
            .unwrap();
        let started = Instant::now();
        session.tick(started).unwrap();

        assert!(matches!(
            session.tick(started + Duration::from_secs(1)),
            Err(MarlinSessionError::Acknowledgement(
                AckFlowError::AcknowledgementTimeout { index: 0 }
            ))
        ));
        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        assert_eq!(
            session.job_outcome(),
            Some(MarlinJobOutcome::FailedRecoveryRequired)
        );
    }

    #[derive(Debug, Default)]
    struct VirtualMarlinState {
        x: f64,
        y: f64,
        z: f64,
        relative: bool,
        reject_next_g0: bool,
        rx: VecDeque<String>,
        tx: Vec<String>,
        manual_ack: bool,
        snapmaker: bool,
    }

    struct VirtualMarlinTransport {
        open: bool,
        state: Arc<Mutex<VirtualMarlinState>>,
    }

    impl VirtualMarlinTransport {
        fn new(snapmaker: bool) -> (Self, Arc<Mutex<VirtualMarlinState>>) {
            let state = Arc::new(Mutex::new(VirtualMarlinState {
                snapmaker,
                ..VirtualMarlinState::default()
            }));
            (
                Self {
                    open: false,
                    state: Arc::clone(&state),
                },
                state,
            )
        }
    }

    impl SerialTransport for VirtualMarlinTransport {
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
            if line == "M115" {
                if state.snapmaker {
                    state.rx.extend(snapmaker_identity());
                } else {
                    state.rx.extend(standard_identity(true));
                }
                return Ok(());
            }
            if line == MARLIN_CANCEL_COMMAND {
                return Ok(());
            }
            if state.manual_ack {
                return Ok(());
            }
            match line {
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
                    state.rx.push_back("echo:busy: processing".to_string());
                    state.rx.push_back("ok".to_string());
                }
                "G28 X Y" => {
                    state.x = 0.0;
                    state.y = 0.0;
                    state.rx.push_back("echo:busy: processing".to_string());
                    state.rx.push_back("ok".to_string());
                }
                "G92 X0 Y0" => {
                    state.x = 0.0;
                    state.y = 0.0;
                    state.rx.push_back("ok".to_string());
                }
                "G92.1" => {
                    state.rx.push_back("ok".to_string());
                }
                "M114" => {
                    let x = state.x;
                    let y = state.y;
                    let z = state.z;
                    state.rx.push_back(format!(
                        "X:{x:.2} Y:{y:.2} Z:{z:.2} E:0.00 Count X:{} Y:{} Z:{}",
                        (x * 80.0).round() as i64,
                        (y * 80.0).round() as i64,
                        (z * 400.0).round() as i64
                    ));
                    state.rx.push_back("ok".to_string());
                }
                other if other.starts_with("G0 ") => {
                    if state.reject_next_g0 {
                        state.reject_next_g0 = false;
                        state
                            .rx
                            .push_back("Error:Travel outside limits".to_string());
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
            "virtual-marlin"
        }
    }

    fn virtual_session(snapmaker: bool) -> (MarlinSerialSession, Arc<Mutex<VirtualMarlinState>>) {
        let (transport, state) = VirtualMarlinTransport::new(snapmaker);
        let config = MarlinSerialSessionConfig {
            acknowledgement_flow: AckFlowConfig {
                max_line_bytes: 256,
                acknowledgement_timeout: Duration::from_secs(1),
            },
            identity_timeout: Duration::from_millis(50),
            homing_timeout: Duration::from_millis(200),
            poll_interval: Duration::ZERO,
        };
        let mut session = MarlinSerialSession::new(Box::new(transport), config);
        session.connect().unwrap();
        session.probe_identity().unwrap();
        if snapmaker {
            session.activate_snapmaker().unwrap();
        } else {
            session.activate().unwrap();
        }
        (session, state)
    }

    #[test]
    fn a_late_ack_after_busy_timeout_cannot_authorize_another_home() {
        let (mut session, handle) = session(&standard_identity(true), false);
        connect_and_activate(&mut session);
        session.config.acknowledgement_flow.acknowledgement_timeout = Duration::from_millis(20);
        handle.state.lock().unwrap().busy_forever = true;
        assert!(session.home(false).is_err());
        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        {
            let mut port = handle.state.lock().unwrap();
            port.busy_forever = false;
            port.rx.push_back("ok".into());
        }
        assert!(session.home(false).is_err());
        assert_eq!(handle.sent_lines(), ["M115", "M5"]);
    }

    #[test]
    fn homing_turns_off_the_selected_output_and_honors_interruption() {
        for (mode, off) in [
            (MarlinLaserMode::Standard, "M5"),
            (MarlinLaserMode::FanPwm, "M107"),
        ] {
            let (mut session, state) = virtual_session(false);
            session.home_with_output(false, mode, &|| false).unwrap();
            assert_eq!(state.lock().unwrap().tx, ["M115", off, "G28 X Y", "M400"]);
            let (mut session, state) = virtual_session(false);
            assert!(
                session
                    .home_with_output(false, mode, &|| state.lock().unwrap().tx.len() > 1)
                    .is_err()
            );
            assert_eq!(state.lock().unwrap().tx, ["M115", off]);
            let (mut session, state) = virtual_session(false);
            assert!(
                session
                    .home_with_output(false, mode, &|| state.lock().unwrap().tx.len() > 2)
                    .is_err()
            );
            assert_eq!(state.lock().unwrap().tx, ["M115", off, "G28 X Y"]);
        }
    }

    #[test]
    fn finite_jog_home_m114_and_origin_work_on_virtual_marlin_and_snapmaker() {
        for snapmaker in [false, true] {
            let (mut session, state) = virtual_session(snapmaker);
            session.jog(12.5, -4.0, Some(1.5), 1500.0).unwrap();
            let pos = session.query_position().unwrap();
            assert_eq!(
                pos,
                M114Position {
                    x: 12.5,
                    y: -4.0,
                    z: 1.5
                }
            );
            assert!(!state.lock().unwrap().relative);

            session.set_user_origin().unwrap();
            let zeroed = session.query_position().unwrap();
            assert_eq!(zeroed.x, 0.0);
            assert_eq!(zeroed.y, 0.0);
            assert_eq!(zeroed.z, 1.5);

            session.move_to(25.0, 30.0, None, 2000.0).unwrap();
            let moved = session.query_position().unwrap();
            assert_eq!(moved.x, 25.0);
            assert_eq!(moved.y, 30.0);

            session.home(snapmaker).unwrap();
            let homed = session.query_position().unwrap();
            assert_eq!(homed.x, 0.0);
            assert_eq!(homed.y, 0.0);
            assert_eq!(homed.z, if snapmaker { 0.0 } else { 1.5 });

            let tx = state.lock().unwrap().tx.clone();
            assert!(tx.contains(&"G91".to_string()));
            assert!(tx.contains(&"G0 X12.500 Y-4.000 Z1.500 F1500".to_string()));
            assert!(tx.contains(&"G90".to_string()));
            assert!(tx.contains(&"G92 X0 Y0".to_string()));
            assert!(tx.contains(&if snapmaker {
                "G28".to_string()
            } else {
                "G28 X Y".to_string()
            }));
        }
    }

    #[test]
    fn failed_jog_still_restores_g90_absolute_mode() {
        let (mut session, state) = virtual_session(false);
        state.lock().unwrap().reject_next_g0 = true;

        let error = session.jog(10.0, 0.0, None, 1000.0).unwrap_err();
        assert!(matches!(error, MarlinSessionError::CommandRejected { .. }));
        assert!(
            !state.lock().unwrap().relative,
            "G90 must be restored even if G0 fails"
        );
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("G90")
        );
    }

    #[test]
    fn host_boundary_pause_waits_for_in_flight_ack_sends_m5_m400_and_restores_modal_state() {
        let (mut session, state) = virtual_session(false);
        state.lock().unwrap().manual_ack = true;
        session
            .start_job(vec![
                "G90".to_string(),
                "G21".to_string(),
                "M3 S128".to_string(),
                "G1 X10 Y0 F1200".to_string(),
                "G1 X20 Y0".to_string(),
                "M5".to_string(),
                "M400".to_string(),
            ])
            .unwrap();

        let now = Instant::now();
        // Send and ack G90, G21, M3 S128, then leave G1 X10 Y0 F1200 in flight.
        for _ in 0..3 {
            session.tick(now).unwrap();
            state.lock().unwrap().rx.push_back("ok".to_string());
        }
        session.tick(now).unwrap(); // acks M3 S128 and sends G1 X10 Y0 F1200 (now in flight)
        assert_eq!(session.job_progress().unwrap().sent_lines, 4);
        assert_eq!(session.job_progress().unwrap().acknowledged_lines, 3);

        // Request pause while G1 X10 Y0 F1200 is in flight.
        session.pause_job().unwrap();
        assert_eq!(session.state(), MarlinSessionState::Running);
        assert!(session.is_pausing());
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("G1 X10 Y0 F1200"),
            "must wait for in-flight ack before sending M5"
        );

        // Controller acknowledges G1 X10 Y0 F1200 -> session sends M5.
        state.lock().unwrap().rx.push_back("ok".to_string());
        session.tick(now).unwrap();
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("M5")
        );
        // Ack M5 -> session sends M400.
        state.lock().unwrap().rx.push_back("ok".to_string());
        session.tick(now).unwrap();
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("M400")
        );
        // Ack M400 -> session enters Paused.
        state.lock().unwrap().rx.push_back("ok".to_string());
        session.tick(now).unwrap();
        assert_eq!(session.state(), MarlinSessionState::Paused);
        // Refuses M114 while paused.
        assert!(session.query_position().is_err());

        // Resume restores G90, G21, G0 F1200, M3 S128 before G1 X20 Y0.
        session.resume_job().unwrap();
        assert_eq!(session.state(), MarlinSessionState::Running);
        state.lock().unwrap().manual_ack = false;
        session.tick(now).unwrap();
        assert_eq!(session.state(), MarlinSessionState::Ready);
        assert_eq!(session.job_outcome(), Some(MarlinJobOutcome::Completed));

        let tx = state.lock().unwrap().tx.clone();
        let pause_idx = tx
            .windows(2)
            .position(|pair| pair == ["M5", "M400"])
            .expect("M5 + M400 pause sequence");
        let after_pause = &tx[pause_idx + 2..];
        assert_eq!(
            after_pause,
            [
                "G90",
                "G21",
                "G0 F1200",
                "M3 S128",
                "G1 X20 Y0",
                "M5",
                "M400"
            ]
        );
    }

    /// What a pause sends when it comes two lines before the end of `job`.
    fn pause_sent_during(job: &[&str]) -> Vec<String> {
        let (mut session, state) = virtual_session(false);
        state.lock().unwrap().manual_ack = true;
        session
            .start_job(job.iter().map(|line| line.to_string()).collect())
            .unwrap();
        let now = Instant::now();
        for _ in 0..job.len() - 3 {
            session.tick(now).unwrap();
            state.lock().unwrap().rx.push_back("ok".to_string());
        }
        session.pause_job().unwrap();
        let sent = state.lock().unwrap().tx.len() - 1;
        for _ in 0..5 {
            if session.state() == MarlinSessionState::Paused {
                break;
            }
            state.lock().unwrap().rx.push_back("ok".to_string());
            session.tick(now).unwrap();
        }
        assert_eq!(session.state(), MarlinSessionState::Paused);
        let tx = state.lock().unwrap().tx.clone();
        tx[sent..].to_vec()
    }

    #[test]
    fn a_pause_sends_no_spindle_command_to_a_laser_on_the_fan_output() {
        // Boards like these often have no spindle at all and reject M5, which
        // would turn a pause into an emergency stop.
        assert_eq!(
            pause_sent_during(&[
                "G90",
                "G21",
                "M106 S128",
                "G1 X10 Y0 F1200",
                "G1 X20 Y0",
                "M107",
                "M400",
            ]),
            ["M107", "M400"]
        );
    }

    #[test]
    fn a_pause_still_turns_off_a_spindle_laser_that_uses_the_fan_for_air() {
        assert_eq!(
            pause_sent_during(&[
                "G90",
                "M106 S255",
                "M3 S128",
                "G1 X10 Y0 F1200",
                "G1 X20 Y0",
                "M5",
                "M400",
            ]),
            ["M107", "M5", "M400"]
        );
    }

    #[test]
    fn a_pause_turns_off_every_output_however_its_command_was_written() {
        // Custom scripts pack, pad and combine commands. Missing one here would
        // leave that laser on through the pause.
        for (fan, spindle) in [
            ("M106 S255", "M3S128"),
            ("M106S255", "M03 S128"),
            ("M106 S255 ; air", "G90 M4 S128"),
            ("M106 S255", "M3 I S128"),
            ("(air on) M106 S255", "(cut; slow) M3 S128"),
        ] {
            let mut state = MarlinModalState::default();
            state.observe_sent_line(fan);
            assert_eq!(state.pause_commands(), ["M107", "M400"], "{fan}");
            state.observe_sent_line(spindle);
            assert_eq!(state.pause_commands(), ["M107", "M5", "M400"], "{spindle}");
        }
        // Words in a comment turn nothing on.
        let mut state = MarlinModalState::default();
        state.observe_sent_line("M106 S128 ; not M3");
        assert_eq!(state.pause_commands(), ["M107", "M400"]);
    }

    #[test]
    fn a_refused_test_fire_is_turned_off_at_the_output_it_asked_for() {
        let (mut session, state) = virtual_session(false);
        for (mode, off) in [
            (MarlinLaserMode::FanPwm, "M107"),
            (MarlinLaserMode::Standard, "M5"),
        ] {
            // Zero power is refused before anything is sent.
            assert!(
                session
                    .manual_fire_on(mode, MarlinPowerScale::Pwm255, 0.0)
                    .is_err()
            );
            session.manual_fire_off().unwrap();
            assert_eq!(
                state.lock().unwrap().tx.last().map(String::as_str),
                Some(off)
            );
        }
    }

    #[test]
    fn paused_job_can_be_cancelled_with_m112() {
        let (mut session, state) = virtual_session(false);
        session
            .start_job(vec![
                "G90".to_string(),
                "M5".to_string(),
                "M400".to_string(),
            ])
            .unwrap();
        // Pause before any line is sent -> immediately drains M5 + M400.
        session.pause_job().unwrap();
        assert_eq!(session.state(), MarlinSessionState::Paused);
        assert!(session.disconnect().is_err());

        session.cancel_job().unwrap();
        assert_eq!(session.state(), MarlinSessionState::RecoveryRequired);
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("M112")
        );
    }

    #[test]
    fn manual_fire_blocks_motion_and_always_sends_m5_on_off_and_disconnect() {
        let (mut session, state) = virtual_session(false);
        let s = session
            .manual_fire_on(MarlinLaserMode::Standard, MarlinPowerScale::Pwm255, 2.0)
            .unwrap();
        assert_eq!(s, 5);
        assert!(session.is_manual_fire_active());
        assert!(matches!(
            session.jog(1.0, 0.0, None, 1000.0),
            Err(MarlinSessionError::ManualFireActive { .. })
        ));
        assert!(matches!(
            session.home(false),
            Err(MarlinSessionError::ManualFireActive { .. })
        ));

        session.manual_fire_off().unwrap();
        assert!(!session.is_manual_fire_active());
        assert_eq!(
            state.lock().unwrap().tx.last().map(String::as_str),
            Some("M5")
        );

        // A laser on the fan output is turned off with M107 alone: a board
        // without a spindle rejects M5, and the release would look unconfirmed.
        session
            .manual_fire_on(MarlinLaserMode::FanPwm, MarlinPowerScale::Pwm255, 5.0)
            .unwrap();
        session.disconnect().unwrap();
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(&tx[tx.len() - 2..], ["M106 S13", "M107"]);
    }

    #[test]
    fn turning_fan_fire_off_twice_never_falls_back_to_the_spindle() {
        let (mut session, state) = virtual_session(false);
        session
            .manual_fire_on(MarlinLaserMode::FanPwm, MarlinPowerScale::Pwm255, 5.0)
            .unwrap();
        session.manual_fire_off().unwrap();
        session.manual_fire_off().unwrap();
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(&tx[tx.len() - 3..], ["M106 S13", "M107", "M107"]);
    }

    #[test]
    fn manual_fire_deadline_survives_missing_ack_and_busy_traffic() {
        for mode in [MarlinLaserMode::Standard, MarlinLaserMode::FanPwm] {
            let (mut session, handle) = session(&standard_identity(true), false);
            connect_and_activate(&mut session);
            handle.state.lock().unwrap().busy_forever = mode == MarlinLaserMode::FanPwm;
            let now = Instant::now();
            assert!(
                session
                    .manual_fire_on(mode, MarlinPowerScale::Pwm255, 2.0)
                    .is_err()
            );
            assert!(now.elapsed() < Duration::from_millis(900));
            let tx = handle.sent_lines();
            let off = match mode {
                MarlinLaserMode::FanPwm => "M107",
                _ => "M5",
            };
            assert_eq!(tx.last().unwrap(), off);
            assert!(session.is_manual_fire_active());
        }
    }
    #[test]
    fn rejected_fire_on_trailing_ok_cannot_confirm_fire_off() {
        for rejection in [
            "echo:Unknown command: \"M3 S5\"",
            "Error: rejected",
            "Resend: 1",
        ] {
            for cancel_after_write in [false, true] {
                let (mut session, handle) = session(&standard_identity(true), false);
                connect_and_activate(&mut session);
                handle
                    .state
                    .lock()
                    .unwrap()
                    .rx
                    .extend([rejection.into(), "ok".into()]);
                let release = || cancel_after_write && handle.sent_lines().len() > 1;
                let result = session.manual_fire_on_until(
                    MarlinLaserMode::Standard,
                    MarlinPowerScale::Pwm255,
                    2.0,
                    &release,
                );
                if cancel_after_write {
                    assert!(matches!(
                        result,
                        Err(MarlinSessionError::CommandTimedOut { .. })
                    ));
                } else {
                    assert!(matches!(
                        result,
                        Err(MarlinSessionError::CommandRejected { .. })
                    ));
                }
                assert_eq!(handle.sent_lines(), ["M115", "M3 S5", "M5"]);
                assert!(session.is_manual_fire_active());
                assert_eq!(session.fire_replies_due, 1);

                // A late reply to the first off command cannot confirm a retry.
                handle.state.lock().unwrap().rx.push_back("ok".into());
                assert!(session.manual_fire_off().is_err());
                assert!(session.is_manual_fire_active());

                // The controller now answers, with one reply still missing.
                // The next off finds that out and the one after it settles.
                handle.state.lock().unwrap().auto_ack_jobs = true;
                assert!(session.manual_fire_off().is_err());
                session.manual_fire_off().unwrap();
                assert!(!session.is_manual_fire_active());
            }
        }
    }

    #[test]
    fn release_during_the_fire_write_interrupts_the_ack_wait() {
        let (mut session, state) = session(&standard_identity(true), false);
        connect_and_activate(&mut session);
        // Only fire-on is acknowledged. Its queued ok cannot prove off.
        state.state.lock().unwrap().rx.push_back("ok".to_string());
        let polls = std::cell::Cell::new(0);
        let release = || {
            polls.set(polls.get() + 1);
            polls.get() >= 2
        };
        assert!(
            session
                .manual_fire_on_until(
                    MarlinLaserMode::Standard,
                    MarlinPowerScale::Pwm255,
                    2.,
                    &release
                )
                .is_err()
        );
        assert_eq!(polls.get(), 2);
        assert!(session.is_manual_fire_active());
        assert_eq!(session.fire_replies_due, 1);
        let tx = state.sent_lines();
        assert_eq!(tx.last().unwrap(), "M5");
    }

    #[test]
    fn one_lost_fire_reply_does_not_block_every_later_off() {
        let (mut session, handle) = session(&standard_identity(true), true);
        connect_and_activate(&mut session);
        session
            .manual_fire_on(MarlinLaserMode::Standard, MarlinPowerScale::Pwm255, 2.0)
            .unwrap();
        // One reply never arrived. The next off is answered, but one is owed.
        session.fire_replies_due = 1;
        assert!(session.manual_fire_off().is_err());
        assert!(session.is_manual_fire_active());
        session.manual_fire_off().unwrap();
        assert!(!session.is_manual_fire_active());
        assert_eq!(handle.sent_lines(), ["M115", "M3 S5", "M5", "M5"]);
    }

    #[test]
    fn a_silent_controller_never_confirms_fire_off() {
        let (mut session, _handle) = session(&standard_identity(true), false);
        connect_and_activate(&mut session);
        assert!(
            session
                .manual_fire_on(MarlinLaserMode::Standard, MarlinPowerScale::Pwm255, 2.0)
                .is_err()
        );
        for owed in 3..6 {
            assert!(session.manual_fire_off().is_err());
            assert!(session.is_manual_fire_active());
            assert_eq!(session.fire_replies_due, owed);
        }
    }

    #[test]
    fn failed_halt_leaves_fire_off_retryable() {
        let (mut session, handle) = session(&standard_identity(true), true);
        connect_and_activate(&mut session);
        session
            .manual_fire_on(MarlinLaserMode::FanPwm, MarlinPowerScale::Pwm255, 2.0)
            .unwrap();
        handle.state.lock().unwrap().fail_halt_writes = 1;
        assert!(session.emergency_shutdown().is_err());
        assert!(session.is_manual_fire_active());
        session.manual_fire_off().unwrap();
        assert!(!session.is_manual_fire_active());
        let sent = handle.sent_lines();
        assert_eq!(sent[sent.len() - 2..], ["M112", "M107"]);
    }

    #[test]
    fn combined_header_line_keeps_its_modes_and_feed_across_a_pause() {
        let mut state = MarlinModalState::default();
        state.observe_sent_line("G91 G20 G01 X10 F1200");
        let commands = state.resume_commands(Some("G91 G1 X3"));
        assert_eq!(commands, ["G91", "G20", "G0 F1200"]);
    }
}
