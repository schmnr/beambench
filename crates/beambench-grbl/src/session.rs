//! GRBL session manager.
//! Owns transport + state machine + settings + last status.

use crate::commands;
use crate::error::GrblError;
use crate::identity::GrblFamilyIdentityDetector;
use crate::identity_probe::{
    GrblFamilyIdentityProbeConfig, GrblFamilyIdentityProbeResult, GrblFamilyIdentityProbeSequence,
};
use crate::parser::{self, GrblResponse};
use crate::settings::{GrblSettingId, GrblSettings};
use crate::state::SessionStateMachine;
use beambench_common::console::{ConsoleDirection, ConsoleEntry};
use beambench_common::grbl_family::GrblFamilyIdentity;
use beambench_common::machine::{MachinePosition, MachineRunState, MachineStatus, SessionState};
use beambench_serial::SerialTransport;
use chrono::Utc;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

const CONSOLE_LOG_CAPACITY: usize = 1000;

/// Only a held dial gesture can request a successor to this short move.
/// The controller must acknowledge it and then report a new idle position.
struct HeldJogStep {
    sent: Instant,
    acknowledged_at: Option<u64>,
    rejected: Option<u8>,
    start: MachinePosition,
    command: [f64; 3],
    machine_space: bool,
    remaining_xy_mm: [f64; 2],
}

// A zero report alone cannot distinguish a machine that travels from
// -size to zero from one that travels from zero to +size. Remember which
// side each axis approached from across releases and repeated idle reports.
#[derive(Default)]
struct JogSides([Option<bool>; 2]);

impl JogSides {
    fn observe(&mut self, position: MachinePosition, scale: f64) {
        for (side, value) in self.0.iter_mut().zip([position.x, position.y]) {
            if (value * scale).abs() > 0.001 {
                *side = Some(value < 0.0);
            }
        }
    }
}

/// Active jog command strategy for a GRBL session.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GrblJogStrategy {
    /// Use GRBL 1.1+ `$J=` realtime jogging (supports continuous held jogging and 0x85 cancel).
    #[default]
    RealtimeJ,
    /// Use finite `G91 G0` / `G90` moves for older GRBL boards without `$J=`.
    G91Fallback,
}

/// A GRBL session managing communication with a laser controller.
pub struct GrblSession {
    transport: Box<dyn SerialTransport>,
    state_machine: SessionStateMachine,
    settings: GrblSettings,
    controller_info: HashMap<String, String>,
    identity_detector: GrblFamilyIdentityDetector,
    last_identity_probe: Option<GrblFamilyIdentityProbeResult>,
    raster_cluster_limit: u8,
    last_status: MachineStatus,
    // ALARM:n normally arrives once, followed by unnumbered Alarm reports.
    active_alarm_code: Option<u8>,
    console_log: VecDeque<ConsoleEntry>,
    saw_undecodable_data: bool,
    status_report_count: u64,
    position_report_count: u64,
    /// Whether the most recent status report itself carried a position.
    last_status_had_position: bool,
    last_status_had_speed: bool,
    last_status_reported_output_off: bool,
    // After a timed-out stop, Cancel and Close can keep the port open.
    // The normal idle poll must finish the same validation in that case.
    reset_pending: bool,
    last_work_coordinate_offset: Option<MachinePosition>,
    work_offset_since_homing: Option<MachinePosition>,
    machine_position_valid: bool,
    work_position_valid: bool,
    unanswered_status_since: Option<Instant>,
    // The service must still identify the owner after a background poll
    // invalidates the step (alarm, banner, or intervening motion).
    held_owner: Option<uuid::Uuid>,
    held_step: Option<HeldJogStep>,
    machine_sides: JogSides,
    work_sides: JogSides,
    homing_started_at: Option<Instant>,
    homing_acknowledged: bool,
    homing_state_observed: bool,
    homing_completed: bool,
    homed_position: Option<MachinePosition>,
    /// An alarm halted the machine in a way that may have lost its position.
    position_lost: bool,
    placement_generation: u64,
    needs_output_confirmation: bool,
    jog_strategy: GrblJogStrategy,
    /// Help requests this session sent whose text has not come back yet.
    help_requests: usize,
    /// Something else on the laser's serial line asks GRBL for its help text.
    line_is_shared: bool,
    /// The next `ok` ends help this session did not ask for.
    drop_next_ok: bool,
    /// Second half of a combined reply, delivered before the next transport read.
    pending_status: Option<String>,
}

/// Room for the `$` and line ending that another sender puts in GRBL's buffer.
const SHARED_LINE_RESERVE: usize = 4;

/// The two ways to ask for the help text that GRBL answers with `[HLP:...]`.
fn is_help_request(command: &str) -> bool {
    command == "$" || command.eq_ignore_ascii_case("$help")
}

impl GrblSession {
    pub fn new(transport: Box<dyn SerialTransport>) -> Self {
        Self {
            transport,
            state_machine: SessionStateMachine::new(),
            settings: GrblSettings::new(),
            controller_info: HashMap::new(),
            identity_detector: GrblFamilyIdentityDetector::default(),
            last_identity_probe: None,
            raster_cluster_limit: 0,
            last_status: MachineStatus {
                position_unavailable: true,
                work_position_unavailable: true,
                machine_position_unavailable: true,
                ..Default::default()
            },
            active_alarm_code: None,
            console_log: VecDeque::with_capacity(CONSOLE_LOG_CAPACITY),
            saw_undecodable_data: false,
            status_report_count: 0,
            position_report_count: 0,
            last_status_had_position: false,
            last_status_had_speed: false,
            last_status_reported_output_off: false,
            reset_pending: false,
            last_work_coordinate_offset: None,
            work_offset_since_homing: None,
            machine_position_valid: false,
            work_position_valid: false,
            unanswered_status_since: None,
            held_owner: None,
            held_step: None,
            machine_sides: JogSides::default(),
            work_sides: JogSides::default(),
            homing_started_at: None,
            homing_acknowledged: false,
            homing_state_observed: false,
            homing_completed: false,
            homed_position: None,
            position_lost: false,
            placement_generation: 0,
            needs_output_confirmation: false,
            jog_strategy: GrblJogStrategy::RealtimeJ,
            help_requests: 0,
            line_is_shared: false,
            drop_next_ok: false,
            pending_status: None,
        }
    }

    pub fn jog_strategy(&self) -> GrblJogStrategy {
        self.jog_strategy
    }

    pub fn set_jog_strategy(&mut self, strategy: GrblJogStrategy) {
        self.jog_strategy = strategy;
        if strategy == GrblJogStrategy::G91Fallback {
            self.forget_held_jog();
        }
    }

    /// Number of status reports received since connect. Lets callers tell a
    /// FRESH status from a stale `last_status` snapshot (e.g. job completion
    /// must not trust an Idle that predates the job).
    pub fn status_report_count(&self) -> u64 {
        self.status_report_count
    }

    /// Raw transport bytes received since connect, when tracked.
    pub fn received_byte_count(&self) -> Option<u64> {
        self.transport.received_byte_count()
    }

    /// Number of status reports that carried a current `MPos` or `WPos`.
    pub fn position_report_count(&self) -> u64 {
        self.position_report_count
    }

    /// Whether the most recent status report itself carried a readable
    /// `MPos` or `WPos`. When it did not, `last_status()` still holds the
    /// position from an earlier report, so it may be stale.
    pub fn last_status_had_position(&self) -> bool {
        self.last_status_had_position
    }

    /// The speed in the most recent report, excluding cached and default values.
    pub fn reported_spindle_speed(&self) -> Option<f64> {
        self.last_status_had_speed
            .then_some(self.last_status.spindle_speed)
    }

    /// Whether this report itself included zero spindle speed or an explicit
    /// off indication. Never count cached fields or the default speed of zero.
    pub fn last_status_reported_output_off(&self) -> bool {
        self.last_status_reported_output_off
    }

    /// Whether `last_status().work_position` is backed by a reported `WPos`
    /// or by a reported `MPos` combined with a known `WCO`.
    pub fn work_position_valid(&self) -> bool {
        self.work_position_valid
    }

    /// Invalidates previously checked motion, even when a reset restores the same WCO.
    pub fn placement_generation(&self) -> u64 {
        self.placement_generation
    }

    pub fn needs_output_confirmation(&self) -> bool {
        self.needs_output_confirmation
    }

    fn invalidate_placement(&mut self) {
        self.placement_generation = self.placement_generation.wrapping_add(1);
    }

    pub fn machine_position_valid(&self) -> bool {
        self.machine_position_valid
    }

    /// Machine-space endpoint measured when this connection last completed homing.
    /// This is deliberately not inferred from zero, travel settings or direction bits.
    pub fn homed_position(&self) -> Option<MachinePosition> {
        self.homed_position
    }

    /// Work coordinate offset (`WCO`) from the latest status report that
    /// carried one since connect or the controller's last restart.
    pub fn last_work_coordinate_offset(&self) -> Option<MachinePosition> {
        self.last_work_coordinate_offset
    }

    /// Work coordinate offset from a status report received after the latest
    /// homing cycle finished (the report that finished it counts). `None`
    /// until one arrives, even when an older offset is cached.
    pub fn work_offset_since_homing(&self) -> Option<MachinePosition> {
        self.work_offset_since_homing
    }

    pub fn is_homing(&self) -> bool {
        self.homing_started_at.is_some()
    }

    pub fn homing_elapsed(&self) -> Option<Duration> {
        self.homing_started_at.map(|started| started.elapsed())
    }

    /// Returns true once for each homing cycle that was confirmed complete by
    /// a fresh Idle report after the controller acknowledged or entered Home.
    pub fn take_homing_completed(&mut self) -> bool {
        std::mem::take(&mut self.homing_completed)
    }

    /// Returns true once after an alarm that may have lost the machine
    /// position, such as a hard limit or a reset during motion. Starting a
    /// homing cycle forgets it.
    pub fn take_position_lost(&mut self) -> bool {
        std::mem::take(&mut self.position_lost)
    }

    /// Time spent waiting for an answer to real-time status queries.
    ///
    /// The timer begins with the first unanswered `?`, is not reset by
    /// repeated queries, and clears only when a status response arrives. This
    /// avoids false disconnects after the app has been suspended while still
    /// detecting a controller that accepts writes but never answers.
    pub fn status_response_wait_age(&self) -> Option<Duration> {
        self.unanswered_status_since
            .map(|started| started.elapsed())
    }

    /// Whether any received line contained bytes that were not valid UTF-8
    /// (surfaced as U+FFFD by the transport's lossy conversion). During the
    /// connect handshake this is the signature of a baud-rate mismatch.
    pub fn saw_undecodable_data(&self) -> bool {
        self.saw_undecodable_data
    }

    /// Get the current session state.
    pub fn session_state(&self) -> SessionState {
        self.state_machine.state()
    }

    /// Get a reference to the current machine settings.
    pub fn settings(&self) -> &GrblSettings {
        &self.settings
    }

    /// Get the last known controller info fields.
    pub fn controller_info(&self) -> &HashMap<String, String> {
        &self.controller_info
    }

    /// Identity evidence accumulated from raw controller response lines.
    ///
    /// This is descriptive only: it does not select a driver, enable
    /// capabilities, or change the session lifecycle.
    pub fn grbl_family_identity(&self) -> GrblFamilyIdentity {
        self.identity_detector.identity()
    }

    /// Number of power samples accepted per raster move on this connection.
    pub fn raster_cluster_limit(&self) -> u8 {
        self.raster_cluster_limit
    }

    /// Most recent explicit read-only identity probe on this connection.
    pub fn last_identity_probe(&self) -> Option<&GrblFamilyIdentityProbeResult> {
        self.last_identity_probe.as_ref()
    }

    pub fn port_name(&self) -> &str {
        self.transport.port_name()
    }

    /// Get the last known machine status.
    pub fn last_status(&self) -> &MachineStatus {
        &self.last_status
    }

    /// Connect to the machine: open transport, wait for banner, read settings.
    pub fn connect(&mut self) -> Result<(), GrblError> {
        self.state_machine.transition(SessionState::Connecting)?;
        // A reused session must never carry identity evidence across connection
        // attempts.
        self.identity_detector = GrblFamilyIdentityDetector::default();
        self.last_identity_probe = None;
        self.raster_cluster_limit = 0;
        self.last_status = MachineStatus {
            position_unavailable: true,
            work_position_unavailable: true,
            machine_position_unavailable: true,
            ..Default::default()
        };
        self.active_alarm_code = None;
        self.status_report_count = 0;
        self.position_report_count = 0;
        self.last_status_had_position = false;
        self.last_status_had_speed = false;
        self.last_status_reported_output_off = false;
        self.reset_pending = false;
        self.last_work_coordinate_offset = None;
        self.work_offset_since_homing = None;
        self.machine_position_valid = false;
        self.work_position_valid = false;
        self.machine_sides = JogSides::default();
        self.work_sides = JogSides::default();
        self.unanswered_status_since = None;
        self.forget_held_jog();
        self.homing_started_at = None;
        self.homing_acknowledged = false;
        self.homing_state_observed = false;
        self.homing_completed = false;
        self.homed_position = None;
        self.position_lost = false;
        self.line_is_shared = false;
        self.forget_help_requests();

        if let Err(e) = self.transport.open() {
            self.state_machine.force(SessionState::Error);
            return Err(e.into());
        }

        self.state_machine.transition(SessionState::TransportOpen)?;
        self.state_machine
            .transition(SessionState::WaitingForBanner)?;

        debug!("Transport open, waiting for banner");
        Ok(())
    }

    /// Process incoming data. Returns parsed responses.
    pub fn poll(&mut self) -> Result<Vec<GrblResponse>, GrblError> {
        let mut responses = Vec::new();
        while let Some(response) = self.poll_response()? {
            responses.push(response);
        }
        Ok(responses)
    }

    /// Read and apply one response so a job can handle it before a later read
    /// fails or a later status changes the session state again.
    pub fn poll_response(&mut self) -> Result<Option<GrblResponse>, GrblError> {
        if self.reset_pending {
            self.poll_reset_response(true, true)
        } else {
            self.poll_response_if(|_| true)
        }
    }

    /// A queued restart or status can precede Ctrl-X. Filter it *before*
    /// applying it to the session, so it cannot clear an enabled spindle
    /// or move the session into validation without fresh stop evidence.
    pub fn poll_reset_response(
        &mut self,
        input_drained: bool,
        accept_status: bool,
    ) -> Result<Option<GrblResponse>, GrblError> {
        let waiting = self.session_state() == SessionState::WaitingForBanner;
        let reply = self.poll_response_if(|response| match response {
            GrblResponse::Status(_) => accept_status,
            _ => input_drained,
        })?;
        match &reply {
            // An actual post-reset ALARM line is reset evidence, just like
            // a banner. Never carry output values across that boundary.
            Some(GrblResponse::Alarm(_) | GrblResponse::AlarmText(_))
                if input_drained && waiting =>
            {
                self.forget_pre_reset_output();
                self.last_status.run_state = MachineRunState::Alarm;
                self.last_status.run_substate = self.active_alarm_code;
            }
            // A status word alone is different. Do not let an Alarm / Idle
            // sequence bypass reset validation on the normal recovery path.
            Some(GrblResponse::Status(_)) if accept_status => {
                if waiting && !self.last_status_reported_output_off {
                    self.await_stop_evidence();
                } else if self.session_state() == SessionState::Ready {
                    self.state_machine.force(SessionState::Validating);
                }
            }
            _ => {}
        }
        Ok(reply)
    }

    fn forget_pre_reset_output(&mut self) {
        self.last_status_had_speed = false;
        self.last_status.spindle_enabled = None;
        self.last_status.invalid_spindle_speed = false;
        self.last_status.spindle_speed = 0.0;
        self.last_status_reported_output_off = false;
    }

    fn poll_response_if(
        &mut self,
        apply: impl Fn(&GrblResponse) -> bool,
    ) -> Result<Option<GrblResponse>, GrblError> {
        loop {
            let line = if let Some(status) = self.pending_status.take() {
                status
            } else {
                let Some(mut line) = self.transport.read_line()?.filter(|line| !line.is_empty())
                else {
                    return Ok(None);
                };
                if let Some((reply, status)) = parser::appended_status(&line) {
                    self.pending_status = Some(status.to_owned());
                    line = reply.to_owned();
                }
                line
            };
            if line.contains('\u{FFFD}') {
                self.saw_undecodable_data = true;
            }
            let response = parser::parse_response(&line);
            if !apply(&response) {
                self.log_console_entry(ConsoleDirection::Received, &line);
                // Keep a possibly live accessory latched until a later
                // report actually specifies the accessory state.
                if let GrblResponse::Status(status) = &response
                    && status.spindle_enabled == Some(true)
                {
                    self.last_status.spindle_enabled = Some(true);
                    self.last_status_reported_output_off = false;
                }
                return Ok(Some(response));
            }
            if self.answers_another_sender(&response, &line) {
                continue;
            }
            self.identity_detector.observe_line(&line);
            self.handle_response(&response, &line);
            return Ok(Some(response));
        }
    }

    /// True for help text this session did not ask for, and for the `ok` that
    /// ends it. A NEJE Master 2S Max has something on its own board that asks
    /// GRBL for help every few seconds. Taken for a job line's answer, that
    /// `ok` lets more out than GRBL has room for, and lines arrive broken.
    fn answers_another_sender(&mut self, response: &GrblResponse, raw_line: &str) -> bool {
        match response {
            GrblResponse::Feedback(text) if text.starts_with("HLP:") => {
                if self.help_requests > 0 {
                    self.help_requests -= 1;
                    return false;
                }
                if !self.line_is_shared {
                    warn!("The controller answered a help request Beam Bench did not send");
                    self.log_console_entry(ConsoleDirection::Received, raw_line);
                }
                self.line_is_shared = true;
                self.drop_next_ok = true;
                true
            }
            GrblResponse::Ok => std::mem::take(&mut self.drop_next_ok),
            _ => false,
        }
    }

    /// A restart discards whatever was still unanswered.
    fn forget_help_requests(&mut self) {
        self.pending_status = None;
        self.help_requests = 0;
        self.drop_next_ok = false;
    }

    fn handle_response(&mut self, response: &GrblResponse, raw_line: &str) {
        self.log_console_entry(ConsoleDirection::Received, raw_line);

        if let Some(step) = &mut self.held_step {
            match response {
                GrblResponse::Ok => step.acknowledged_at = Some(self.position_report_count),
                GrblResponse::Error(code) => step.rejected = Some(*code),
                GrblResponse::ErrorText(_)
                | GrblResponse::Alarm(_)
                | GrblResponse::AlarmText(_)
                | GrblResponse::Banner(_) => self.held_step = None,
                GrblResponse::Status(status)
                    if !matches!(
                        status.run_state,
                        MachineRunState::Jog | MachineRunState::Idle
                    ) =>
                {
                    self.held_step = None
                }
                _ => {}
            }
        }

        match response {
            GrblResponse::Banner(_) => {
                self.invalidate_placement();
                if self.session_state() != SessionState::WaitingForBanner {
                    self.needs_output_confirmation = true;
                }
                self.raster_cluster_limit = 0;
                self.last_identity_probe = None;
                self.active_alarm_code = None;
                self.forget_pre_reset_output();
                // The restart dropped any status query sent before it.
                self.unanswered_status_since = None;
                self.forget_help_requests();
                // A controller restart loses the physical machine reference.
                if self.session_state() != SessionState::WaitingForBanner {
                    self.position_lost = true;
                    // A pre-restart Idle cannot authorize another move.
                    self.last_status.run_state = MachineRunState::Unknown;
                    self.last_status.run_substate = None;
                }
                self.machine_position_valid = false;
                self.work_position_valid = false;
                self.last_status_had_position = false;
                self.last_status.position_unavailable = true;
                self.last_status.machine_position_unavailable = true;
                self.last_status.work_position_unavailable = true;
                self.clear_pending_homing();
                self.last_work_coordinate_offset = None;
                self.machine_sides = JogSides::default();
                self.work_sides = JogSides::default();
                if let GrblResponse::Banner(banner) = response {
                    self.controller_info
                        .insert("Banner".to_string(), banner.clone());
                }
                if self.state_machine.state() == SessionState::WaitingForBanner {
                    let _ = self.state_machine.transition(SessionState::Validating);
                }
            }
            GrblResponse::Status(status) => {
                self.status_report_count = self.status_report_count.wrapping_add(1);
                self.unanswered_status_since = None;
                let report = raw_line
                    .strip_prefix('<')
                    .and_then(|line| line.strip_suffix('>'))
                    .unwrap_or(raw_line);
                let positions = parser::parse_status_position_fields(report);
                if let Some(offset) = positions.work_coordinate_offset {
                    if self.last_work_coordinate_offset != Some(offset) {
                        self.invalidate_placement();
                        self.work_sides = JogSides::default();
                    }
                    self.last_work_coordinate_offset = Some(offset);
                } else if report.split('|').any(|field| field.starts_with("WCO:")) {
                    self.invalidate_placement();
                    // Omission is normal. A corrupted update could describe a
                    // different offset, so discard any previous conversion.
                    self.last_work_coordinate_offset = None;
                    self.work_offset_since_homing = None;
                    self.work_position_valid = false;
                    self.work_sides = JogSides::default();
                }
                // GRBL only includes `Ov:` (override fields) periodically, not in
                // every status report.  When Ov is absent, the parser returns 0 for
                // the override fields.  Preserve the previous override values in
                // that case so callers always see the real overrides.
                let mut merged = status.clone();
                // A corrupt field must not clear a previously reported
                // enabled accessory, even if the same report includes Ov.
                if status.invalid_spindle_speed && self.last_status.spindle_enabled == Some(true) {
                    merged.spindle_enabled = Some(true);
                } else {
                    merged.spindle_enabled =
                        merged.spindle_enabled.or(self.last_status.spindle_enabled);
                }
                let has_speed = report.split('|').any(|part| part.starts_with("FS:"));
                self.last_status_had_speed = has_speed && !status.invalid_spindle_speed;
                if !has_speed {
                    merged.spindle_speed = self.last_status.spindle_speed;
                    merged.invalid_spindle_speed |= self.last_status.invalid_spindle_speed;
                }
                self.last_status_reported_output_off = !merged.invalid_spindle_speed
                    && merged.spindle_speed == 0.0
                    // FS:0,0 alone does not supersede an explicit A:S/A:C.
                    && merged.spindle_enabled != Some(true)
                    && (has_speed || status.spindle_enabled == Some(false));
                if self.session_state() == SessionState::WaitingForBanner
                    && self.last_status_reported_output_off
                {
                    // A fresh, explicit off indication after reset supersedes
                    // readings from the previous run, even on FS-only boards.
                    merged.spindle_enabled = status.spindle_enabled;
                    merged.spindle_speed = status.spindle_speed;
                    merged.invalid_spindle_speed = false;
                }
                merged.machine_position = self.last_status.machine_position;
                merged.work_position = self.last_status.work_position;
                self.last_status_had_position =
                    positions.machine_position.is_some() || positions.work_position.is_some();
                if self.last_status_had_position {
                    self.position_report_count = self.position_report_count.wrapping_add(1);
                }
                if let Some(machine_position) = positions.machine_position {
                    merged.machine_position = machine_position;
                    self.machine_position_valid = true;
                    if let Some(offset) = self.last_work_coordinate_offset {
                        merged.work_position = parser::subtract_position(machine_position, offset);
                        self.work_position_valid = true;
                    } else {
                        self.work_position_valid = false;
                    }
                }
                if let Some(work_position) = positions.work_position {
                    merged.work_position = work_position;
                    self.work_position_valid = true;
                    if let Some(offset) = self.last_work_coordinate_offset {
                        merged.machine_position = parser::add_position(work_position, offset);
                        self.machine_position_valid = true;
                    } else if positions.machine_position.is_none() {
                        self.machine_position_valid = false;
                    }
                } else if positions.machine_position.is_none()
                    && let Some(offset) = positions.work_coordinate_offset
                {
                    if self.machine_position_valid {
                        merged.work_position =
                            parser::subtract_position(merged.machine_position, offset);
                        self.work_position_valid = true;
                    } else if self.work_position_valid {
                        merged.machine_position =
                            parser::add_position(merged.work_position, offset);
                        self.machine_position_valid = true;
                    }
                }
                if merged.feed_override == 0 {
                    merged.feed_override = self.last_status.feed_override;
                }
                if merged.rapid_override == 0 {
                    merged.rapid_override = self.last_status.rapid_override;
                }
                if merged.spindle_override == 0 {
                    merged.spindle_override = self.last_status.spindle_override;
                }
                if self.is_homing() {
                    match merged.run_state {
                        MachineRunState::Home => self.homing_state_observed = true,
                        MachineRunState::Idle
                            if self.homing_acknowledged || self.homing_state_observed =>
                        {
                            self.homing_started_at = None;
                            self.invalidate_placement();
                            self.homing_completed = true;
                            // Do not save a carried-forward position from before `$H`.
                            // WPos needs a WCO from this same report: homing can
                            // change the offset when firmware forces its origin.
                            let position = positions.machine_position.or_else(|| {
                                positions
                                    .work_position
                                    .zip(positions.work_coordinate_offset)
                                    .map(|(work, offset)| parser::add_position(work, offset))
                            });
                            let report_scale = match self.settings.get(13) {
                                Some(0.0) => Some(1.0),
                                Some(1.0) => Some(25.4),
                                // Never guess whether the measured values are inches or mm.
                                _ => None,
                            };
                            self.homed_position = position
                                .zip(report_scale)
                                .map(|(mut position, scale)| {
                                    position.x *= scale;
                                    position.y *= scale;
                                    position.z *= scale;
                                    position
                                })
                                .filter(|position| {
                                    position.x.is_finite() && position.y.is_finite()
                                });
                        }
                        // A pre-homing status query may reply after `$H` was
                        // sent. Keep motion blocked until homing is confirmed.
                        MachineRunState::Idle => merged.run_state = MachineRunState::Home,
                        MachineRunState::Alarm => self.clear_pending_homing(),
                        _ => {}
                    }
                }
                // `homed_position` is only set once homing finished, so this
                // also takes the offset of the report that finished it.
                if self.homed_position.is_some()
                    && let Some(offset) = positions.work_coordinate_offset
                {
                    self.work_offset_since_homing = Some(offset);
                }
                if self.last_status_reported_output_off {
                    self.needs_output_confirmation = false;
                }
                if merged.run_state == MachineRunState::Alarm {
                    self.invalidate_placement();
                    self.needs_output_confirmation = !self.last_status_reported_output_off;
                    if let Some(code) = merged.run_substate {
                        self.active_alarm_code = Some(code);
                        self.position_lost |= alarm_may_lose_position(code);
                    }
                    // A status-only alarm can be the first evidence of a hard
                    // limit. There is no code proving the position survived.
                    self.position_lost |= self.active_alarm_code.is_none();
                    merged.run_substate = self.active_alarm_code;
                    self.clear_pending_homing();
                    self.state_machine.force(SessionState::Alarm);
                } else if self.state_machine.state() == SessionState::Alarm
                    && merged.run_state == MachineRunState::Idle
                {
                    let _ = self.state_machine.transition(SessionState::Ready);
                }
                if merged.run_state != MachineRunState::Alarm {
                    self.active_alarm_code = None;
                }
                if self.last_status_had_position {
                    let scale = if self.settings.get(13) == Some(1.0) {
                        25.4
                    } else {
                        1.0
                    };
                    if self.machine_position_valid {
                        self.machine_sides.observe(merged.machine_position, scale);
                    }
                    if self.work_position_valid {
                        self.work_sides.observe(merged.work_position, scale);
                    }
                }
                // A status-only reply confirms communication, not the head location.
                // Keep cached samples for the merge logic but never present them as live.
                merged.position_unavailable = !self.last_status_had_position;
                merged.machine_position_unavailable =
                    merged.position_unavailable || !self.machine_position_valid;
                merged.work_position_unavailable =
                    merged.position_unavailable || !self.work_position_valid;
                self.last_status = merged;
            }
            GrblResponse::Setting(num, val) => {
                if matches!(*num, 10 | 13 | 20..=27 | 100..=102 | 130..=132)
                    && self.settings.get(*num) != Some(*val)
                {
                    self.invalidate_placement();
                    self.clear_pending_homing();
                }
                self.settings.set(*num, *val);
            }
            GrblResponse::Message(message) => {
                self.controller_info
                    .insert("Message".to_string(), message.clone());
            }
            GrblResponse::Feedback(feedback) => {
                if let Some((key, value)) = feedback.split_once(':') {
                    self.controller_info
                        .insert(key.trim().to_string(), value.trim().to_string());
                } else {
                    self.controller_info
                        .insert("Feedback".to_string(), feedback.clone());
                }
            }
            GrblResponse::Alarm(code) => {
                self.invalidate_placement();
                self.needs_output_confirmation = true;
                self.active_alarm_code = Some(*code);
                let message = parser::alarm_message(*code);
                warn!(code, description = message, "GRBL alarm received");
                self.position_lost |= alarm_may_lose_position(*code);
                self.clear_pending_homing();
                self.state_machine.force(SessionState::Alarm);
            }
            GrblResponse::AlarmText(text) => {
                self.invalidate_placement();
                self.needs_output_confirmation = true;
                self.active_alarm_code = None;
                warn!(description = text.as_str(), "GRBL alarm received");
                self.position_lost = true;
                self.clear_pending_homing();
                self.state_machine.force(SessionState::Alarm);
            }
            GrblResponse::Ok if self.is_homing() => {
                self.homing_acknowledged = true;
            }
            GrblResponse::Error(_) | GrblResponse::ErrorText(_) if self.is_homing() => {
                // A rejection is not an Idle report. Keep motion blocked until
                // the next actual status, even if this was a delayed error.
                warn!(reply = raw_line, "GRBL rejected homing");
                self.invalidate_placement();
                self.position_lost = true;
                self.last_status.run_state = MachineRunState::Unknown;
                self.clear_pending_homing();
            }
            _ => {}
        }
    }

    fn clear_pending_homing(&mut self) {
        self.homing_started_at = None;
        self.homing_acknowledged = false;
        self.homing_state_observed = false;
        self.homing_completed = false;
        self.homed_position = None;
        self.work_offset_since_homing = None;
    }

    fn log_console_entry(&mut self, direction: ConsoleDirection, content: &str) {
        let entry = ConsoleEntry {
            timestamp: Utc::now(),
            direction,
            content: content.to_string(),
        };

        if self.console_log.len() >= CONSOLE_LOG_CAPACITY {
            self.console_log.pop_front();
        }

        self.console_log.push_back(entry);
    }

    /// Mark the session as ready (after validation is complete).
    pub fn mark_ready(&mut self) -> Result<(), GrblError> {
        self.state_machine.transition(SessionState::Ready)?;
        self.reset_pending = false;
        Ok(())
    }

    /// Move a bannerless transport into validation only after it returned a
    /// fresh status report on this connection. Network GRBL streams commonly
    /// attach after firmware boot and therefore cannot be expected to replay a
    /// startup banner.
    pub fn begin_validation_from_fresh_status(
        &mut self,
        previous_status_report_count: u64,
    ) -> Result<(), GrblError> {
        if self.status_report_count == previous_status_report_count {
            return Err(GrblError::FreshStatusRequired);
        }
        match self.session_state() {
            SessionState::WaitingForBanner => {
                self.state_machine.transition(SessionState::Validating)
            }
            // A banner can arrive before the requested status report. An
            // Alarm status also moves the session directly into Alarm. Both
            // remain valid, read-only identity-probe states once freshness is
            // proven above.
            SessionState::Validating | SessionState::Alarm => Ok(()),
            state => Err(GrblError::InvalidState {
                action: "validate a bannerless transport",
                state: format!("{state:?}"),
            }),
        }
    }

    /// Disconnect from the machine.
    pub fn disconnect(&mut self) -> Result<(), GrblError> {
        self.pending_status = None;
        self.forget_held_jog();
        if self.transport.is_open() {
            let _ = self.transport.close();
        }
        self.identity_detector = GrblFamilyIdentityDetector::default();
        self.last_identity_probe = None;
        self.raster_cluster_limit = 0;
        self.unanswered_status_since = None;
        self.clear_pending_homing();
        self.homing_completed = false;
        self.state_machine.force(SessionState::Disconnected);
        Ok(())
    }

    /// Send a G-code command line.
    pub fn send_command(&mut self, command: &str) -> Result<(), GrblError> {
        // An intervening command breaks the chain, including another jog.
        self.held_step = None;
        let trimmed = command.trim();
        if trimmed.starts_with("$H")
            || trimmed.starts_with("$RST")
            || trimmed == "$SLP"
            || trimmed
                .strip_prefix('$')
                .and_then(|s| s.split_once('='))
                .is_some_and(|(key, _)| key.parse::<u16>().is_ok())
        {
            self.clear_pending_homing();
        }
        if !self.transport.is_open() {
            return Err(GrblError::NotConnected);
        }
        self.transport.write_line(command)?;
        if is_help_request(trimmed) {
            self.help_requests += 1;
        }
        self.log_console_entry(ConsoleDirection::Sent, command);
        Ok(())
    }

    /// Receive-buffer bytes to leave free for lines something else sends.
    pub fn shared_line_reserve(&self) -> usize {
        if self.line_is_shared {
            SHARED_LINE_RESERVE
        } else {
            0
        }
    }

    /// Send a real-time command (single byte, no newline).
    pub fn send_realtime(&mut self, bytes: &[u8]) -> Result<(), GrblError> {
        if bytes != commands::status_query() {
            self.held_step = None;
        }
        if bytes.contains(&0x18) {
            self.pending_status = None;
            self.clear_pending_homing();
        }
        if !self.transport.is_open() {
            return Err(GrblError::NotConnected);
        }
        self.transport.write_bytes(bytes)?;
        Ok(())
    }

    /// Query the machine status (?).
    pub fn poll_status(&mut self) -> Result<(), GrblError> {
        self.send_realtime(commands::status_query())?;
        self.unanswered_status_since
            .get_or_insert_with(Instant::now);
        Ok(())
    }

    /// Unlock the machine ($X).
    pub fn unlock(&mut self) -> Result<(), GrblError> {
        self.send_command(&commands::unlock())
    }

    /// Home all axes ($H).
    pub fn home(&mut self) -> Result<(), GrblError> {
        self.clear_pending_homing();
        self.send_command(&commands::home())?;
        // Homing measures the position again.
        self.position_lost = false;
        self.unanswered_status_since = None;
        self.homing_started_at = Some(Instant::now());
        self.homing_acknowledged = false;
        self.homing_state_observed = false;
        self.homing_completed = false;
        self.last_status.run_state = MachineRunState::Home;
        Ok(())
    }

    /// Return only X/Y to the measured homing endpoint, with the laser off.
    pub fn return_to_homed_xy(&mut self, feed: f64) -> Result<MachinePosition, GrblError> {
        let target = self.homed_position.ok_or_else(|| {
            GrblError::GcodeError(
                "[machine_zero_requires_home] Home the machine again to establish a verified return position".into(),
            )
        })?;
        if !feed.is_finite() || feed < 1.0 {
            return Err(GrblError::GcodeError(
                "Return feed must be at least 1 mm/min".into(),
            ));
        }
        self.send_command(&format!(
            "G90 G21 G94 G53 G1 X{:.3} Y{:.3} F{feed:.0} M5",
            target.x, target.y,
        ))?;
        self.last_status.run_state = MachineRunState::Run;
        Ok(target)
    }

    /// Jog to a relative position.
    pub fn jog(&mut self, x: f64, y: f64, z: Option<f64>, feed: f64) -> Result<(), GrblError> {
        match self.jog_strategy {
            GrblJogStrategy::RealtimeJ => {
                self.send_command(&commands::jog(x, y, z, feed))?;
                // GRBL can take a polling interval to report `Jog`. Mark the command
                // active immediately so a rapid second click cannot enqueue another
                // finite jog against stale Idle state. The next status report remains
                // authoritative and restores Idle when motion completes.
                self.last_status.run_state = MachineRunState::Jog;
            }
            GrblJogStrategy::G91Fallback => {
                let [move_cmd, restore_cmd] = commands::jog_g91_fallback(x, y, z, feed);
                self.send_command(&move_cmd)?;
                self.last_status.run_state = MachineRunState::Run;
                self.send_command(&restore_cmd)?;
            }
        }
        Ok(())
    }

    /// Treat the controller as moving until its next status report, after a
    /// finite move that was sent as plain G-code.
    pub fn mark_motion_dispatched(&mut self) {
        self.last_status.run_state = MachineRunState::Run;
    }

    /// Mark the just-dispatched jog as one bounded step of a held press.
    pub fn track_held_step(&mut self, remaining_xy_mm: [f64; 2], command: [f64; 3]) -> uuid::Uuid {
        let token = uuid::Uuid::new_v4();
        self.held_owner = Some(token);
        self.held_step = Some(HeldJogStep {
            sent: Instant::now(),
            acknowledged_at: None,
            rejected: None,
            start: if self.machine_position_valid {
                self.last_status.machine_position
            } else {
                self.last_status.work_position
            },
            command,
            machine_space: self.machine_position_valid,
            remaining_xy_mm,
        });
        token
    }

    /// Signed linear travel left in this press after the last command.
    pub fn held_jog_remaining(&self) -> Option<[f64; 2]> {
        self.held_step.as_ref().map(|step| step.remaining_xy_mm)
    }

    /// Observed negative-coordinate axes, in work and machine space.
    pub fn jog_negative_axes(&self) -> ([Option<bool>; 2], [Option<bool>; 2]) {
        (self.work_sides.0, self.machine_sides.0)
    }

    pub fn held_jog_owner(&self) -> Option<uuid::Uuid> {
        self.held_owner
    }

    /// End the gesture without claiming that physical motion has stopped.
    pub fn forget_held_jog(&mut self) {
        self.held_owner = None;
        self.held_step = None;
    }

    /// No timer here ever issues motion. The caller must still be holding
    /// the dial and supply the exact step token on this connection.
    pub fn held_step_complete(&mut self, token: uuid::Uuid) -> Result<bool, GrblError> {
        let Some(step) = self
            .held_step
            .as_ref()
            .filter(|_| self.held_owner == Some(token))
        else {
            return Err(GrblError::InvalidState {
                action: "continue jogging",
                state: "previous step cancelled or rejected".into(),
            });
        };
        if let Some(code) = step.rejected {
            self.held_step = None;
            return Err(GrblError::GrblError {
                code,
                message: parser::error_message(code).into(),
            });
        }
        if step.sent.elapsed() > Duration::from_secs(2) {
            self.held_step = None;
            return Err(GrblError::Timeout);
        }
        let current = if step.machine_space && self.machine_position_valid {
            self.last_status.machine_position
        } else if !step.machine_space && self.work_position_valid {
            self.last_status.work_position
        } else {
            return Ok(false);
        };
        // Only credit motion on the commanded motor axes, after rotary
        // mapping. Comparing direction works for inch and metric reports.
        let delta = [
            current.x - step.start.x,
            current.y - step.start.y,
            current.z - step.start.z,
        ];
        let moved = step
            .command
            .iter()
            .zip(delta)
            .all(|(&command, change)| command == 0.0 || command * change > 0.0);
        Ok(self.last_status.run_state == MachineRunState::Idle
            && self.last_status_had_position
            && moved
            && step
                .acknowledged_at
                .is_some_and(|count| count != self.position_report_count))
    }

    /// Cancel current jog.
    pub fn jog_cancel(&mut self) -> Result<(), GrblError> {
        self.forget_held_jog();
        self.send_realtime(commands::jog_cancel())
    }

    /// Request settings dump ($$).
    pub fn request_settings(&mut self) -> Result<(), GrblError> {
        self.send_command(&commands::settings_dump())
    }

    /// Feed hold (pause).
    pub fn feed_hold(&mut self) -> Result<(), GrblError> {
        self.send_realtime(commands::feed_hold())
    }

    /// Cycle start (resume).
    pub fn cycle_start(&mut self) -> Result<(), GrblError> {
        self.send_realtime(commands::cycle_start())
    }

    /// Soft reset.
    pub fn soft_reset(&mut self) -> Result<(), GrblError> {
        let was_homing = self.is_homing();
        self.send_realtime(commands::soft_reset())?;
        self.active_alarm_code = None;
        self.forget_help_requests();
        self.identity_detector = GrblFamilyIdentityDetector::default();
        self.last_identity_probe = None;
        self.raster_cluster_limit = 0;
        // Silence is normal during homing, which this ends. Any other
        // unanswered status query keeps its age: a silent controller must not
        // look freshly asked each time a stop is sent to it.
        if was_homing {
            self.unanswered_status_since = None;
        }
        self.await_stop_evidence();
        Ok(())
    }

    /// A stop could not be sent. Wait for the same proof as after one that was:
    /// a restart banner, an alarm or a report that the machine is at rest.
    pub fn await_stop_evidence(&mut self) {
        self.pending_status = None;
        self.reset_pending = true;
        self.last_status_reported_output_off = false;
        self.state_machine.force(SessionState::WaitingForBanner);
    }

    /// A missing line acknowledgement can arrive during the next command.
    /// Keep the transport available for a real-time reset or disconnect.
    pub fn mark_command_uncertain(&mut self) {
        if self.session_state() == SessionState::Ready {
            self.state_machine.force(SessionState::Error);
        }
    }

    /// Set work coordinate origin at current position (G92).
    pub fn set_origin(&mut self) -> Result<(), GrblError> {
        self.send_command(&commands::set_origin())
    }

    /// Reset work coordinate origin to machine coordinates (G92.1).
    pub fn reset_origin(&mut self) -> Result<(), GrblError> {
        self.send_command(&commands::reset_origin())
    }

    /// Transition session to Running state.
    pub fn start_running(&mut self) -> Result<(), GrblError> {
        self.state_machine.transition(SessionState::Running)
    }

    /// Transition session to Paused state.
    pub fn pause(&mut self) -> Result<(), GrblError> {
        self.state_machine.transition(SessionState::Paused)
    }

    /// Transition session from Paused back to Running.
    pub fn resume(&mut self) -> Result<(), GrblError> {
        self.state_machine.transition(SessionState::Running)
    }

    /// Transition session from Running/Paused back to Ready.
    pub fn stop(&mut self) -> Result<(), GrblError> {
        self.state_machine.transition(SessionState::Ready)
    }

    /// Get console log entries (newest first, up to limit).
    pub fn get_console_log(&self, limit: usize) -> Vec<ConsoleEntry> {
        self.console_log.iter().rev().take(limit).cloned().collect()
    }

    /// Clear all retained sent and received console entries.
    pub fn clear_console_log(&mut self) {
        self.console_log.clear();
    }

    /// Send a GRBL setting command ($N=V).
    pub fn send_setting(&mut self, key: GrblSettingId, value: f64) -> Result<(), GrblError> {
        self.send_command(&commands::set_setting(key, value))
    }

    /// Query all settings ($$).
    pub fn query_settings(&mut self) -> Result<(), GrblError> {
        self.send_command(&commands::query_all_settings())
    }

    /// Get controller firmware info ($I).
    pub fn get_controller_info(&mut self) -> Result<(), GrblError> {
        self.send_command(&commands::controller_info())
    }

    /// Run the bounded read-only GRBL-family identity sequence.
    ///
    /// The caller must own the line-command channel: do not run this while a
    /// job or another request/response transaction is in flight. The method is
    /// state-gated accordingly and never sends motion, reset, homing, or
    /// setting-write commands.
    pub fn probe_grbl_family_identity(
        &mut self,
        config: GrblFamilyIdentityProbeConfig,
    ) -> Result<GrblFamilyIdentityProbeResult, GrblError> {
        let state = self.session_state();
        if !matches!(
            state,
            SessionState::Validating | SessionState::Ready | SessionState::Alarm
        ) {
            return Err(GrblError::InvalidState {
                action: "probe controller identity",
                state: format!("{state:?}"),
            });
        }

        // A failed retry must not leave a prior successful result looking
        // current for this connection.
        self.last_identity_probe = None;
        self.raster_cluster_limit = 0;
        let mut sequence = GrblFamilyIdentityProbeSequence::default();
        let mut cluster = None;
        let mut next_command = sequence.begin();

        while let Some(command) = next_command.take() {
            let wire_command = command.wire_command();
            self.send_command(&wire_command)?;
            let command_started = Instant::now();

            loop {
                let responses = self.poll()?;
                let identity = self.grbl_family_identity();
                // poll() can return a reset banner in the same batch as the
                // acknowledgement. Invalidate the entire probe in that case.
                if responses
                    .iter()
                    .any(|response| matches!(response, GrblResponse::Banner(_)))
                {
                    cluster = Some(0);
                }

                for response in &responses {
                    // Only trust an unambiguous capability in the bounded $I reply.
                    if wire_command == "$I"
                        && let GrblResponse::Feedback(line) = response
                        && let Some(value) = line.strip_prefix("CLUSTER:")
                    {
                        let limit = value
                            .parse::<u8>()
                            .ok()
                            .filter(|n| (2..=16).contains(n) && n.to_string() == value)
                            .unwrap_or(0);
                        cluster = Some(if cluster.is_some() { 0 } else { limit });
                    }
                    if let Some(command) = sequence.observe_response(response, &identity) {
                        next_command = Some(command);
                        break;
                    }
                    if sequence.is_complete() {
                        break;
                    }
                }

                if next_command.is_some() || sequence.is_complete() {
                    break;
                }

                if command_started.elapsed() >= config.command_timeout {
                    sequence.timeout_active_command();
                    break;
                }

                std::thread::sleep(config.poll_interval);
            }
        }

        let result = sequence
            .finish(self.grbl_family_identity())
            .expect("identity probe sequence must finish before returning");
        if result.controller_info == crate::GrblFamilyIdentityProbeOutcome::Succeeded {
            self.raster_cluster_limit = cluster.unwrap_or(0);
        }
        self.last_identity_probe = Some(result.clone());
        Ok(result)
    }
}

/// GRBL's alarm list says the position is kept after a soft limit (2) and a
/// failed probe (4, 5): the move is refused before it starts or has already
/// finished. Any other alarm, including codes this list does not know, may
/// have halted the steppers mid-move.
fn alarm_may_lose_position(code: u8) -> bool {
    !matches!(code, 2 | 4 | 5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GrblFamilyIdentityProbeOutcome;
    use beambench_common::{GrblFamilyDialect, GrblFamilyIdentityStatus};
    use beambench_serial::{MockSerialTransport, SerialError};

    #[test]
    fn bannerless_validation_requires_a_fresh_status_report() {
        let transport = MockSerialTransport::new("network-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        let baseline = session.status_report_count();

        assert!(matches!(
            session.begin_validation_from_fresh_status(baseline),
            Err(GrblError::FreshStatusRequired)
        ));
        handle.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        session.poll().unwrap();
        session
            .begin_validation_from_fresh_status(baseline)
            .unwrap();
        assert_eq!(session.session_state(), SessionState::Validating);
    }

    #[test]
    fn fresh_alarm_status_is_a_valid_bannerless_probe_state() {
        let transport = MockSerialTransport::new("network-alarm-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        let baseline = session.status_report_count();
        handle.enqueue_response("<Alarm|MPos:0.000,0.000,0.000|FS:0,0>");
        session.poll().unwrap();

        session
            .begin_validation_from_fresh_status(baseline)
            .unwrap();
        assert_eq!(session.session_state(), SessionState::Alarm);
    }

    #[test]
    fn intermittent_grbl_position_fields_are_merged_without_zeroing_work_position() {
        let transport = MockSerialTransport::new("position-merge-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();

        handle.enqueue_response("<Idle|MPos:100.000,200.000,0.000|WCO:10.000,20.000,0.000|FS:0,0>");
        session.poll().unwrap();
        assert_eq!(session.last_status().work_position.x, 90.0);
        assert_eq!(session.last_status().work_position.y, 180.0);
        assert!(session.work_position_valid());

        // Standard GRBL omits WCO from most reports. The retained offset must
        // still be applied to the new machine position after a jog.
        handle.enqueue_response("<Jog|MPos:125.000,240.000,0.000|FS:500,0>");
        session.poll().unwrap();
        assert_eq!(session.last_status().machine_position.x, 125.0);
        assert_eq!(session.last_status().machine_position.y, 240.0);
        assert_eq!(session.last_status().work_position.x, 115.0);
        assert_eq!(session.last_status().work_position.y, 220.0);
        assert_eq!(session.position_report_count(), 2);
    }

    #[test]
    fn corrupt_offset_invalidates_the_previous_conversion_until_refreshed() {
        let transport = MockSerialTransport::new("offset-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        handle.enqueue_response("<Idle|MPos:20,40,0|WCO:2,3,0>");
        session.poll().unwrap();
        assert!(session.work_position_valid());
        for report in ["<Idle|MPos:24,45,0|WCO:NaN,2,0>", "<Idle|MPos:30,60,0>"] {
            handle.enqueue_response(report);
            session.poll().unwrap();
            assert!(!session.work_position_valid());
            assert!(session.last_work_coordinate_offset().is_none());
        }
        handle.enqueue_response("<Idle|WCO:4,5,0>");
        session.poll().unwrap();
        assert!(session.work_position_valid());
        assert_eq!(session.last_status().work_position.x, 26.);
    }

    #[test]
    fn zero_speed_and_bad_accessory_cannot_hide_enabled_output() {
        let transport = MockSerialTransport::new("status");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        for line in [
            "<Alarm|FS:0,0|A:S>",
            "<Alarm|Ov:100,100,100|A:X>",
            "<Alarm|FS:0,0>",
        ] {
            handle.enqueue_response(line);
            session.poll().unwrap();
            assert_eq!(session.last_status().spindle_enabled, Some(true));
            assert!(!session.last_status_reported_output_off());
        }
    }

    #[test]
    fn accessory_only_update_cannot_hide_nonzero_or_invalid_speed() {
        let transport = MockSerialTransport::new("status");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        for line in ["<Idle|FS:0,10>", "<Idle|FS:0,bad>"] {
            handle.enqueue_response(line);
            handle.enqueue_response("<Idle|Ov:100,100,100>");
            session.poll().unwrap();
            assert!(!session.last_status_reported_output_off());
            assert_eq!(session.reported_spindle_speed(), None);
            handle.enqueue_response("<Idle|FS:0,0|Ov:100,100,100>");
            session.poll().unwrap();
            assert!(session.last_status_reported_output_off());
            assert_eq!(session.reported_spindle_speed(), Some(0.));
        }
    }

    #[test]
    fn malformed_accessory_is_not_overwritten_by_last_status() {
        let transport = MockSerialTransport::new("status");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        handle.enqueue_response("<Idle|FS:0,0>");
        handle.enqueue_response("<Idle|A:X>");
        session.poll().unwrap();
        assert!(session.last_status().invalid_spindle_speed);
        assert!(!session.last_status_reported_output_off());
    }

    #[test]
    fn status_only_and_single_coordinate_reports_do_not_advertise_placeholder_positions() {
        let transport = MockSerialTransport::new("status-only");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        assert!(session.last_status().position_unavailable);
        for (line, unavailable, machine_missing, work_missing) in [
            ("<Idle|FS:0,0>", true, true, true),
            ("<Idle|MPos:0,0,0>", false, false, true),
            ("<Idle|WPos:3,5,0>", false, true, false),
            ("<Idle|WPos:3,5,0|WCO:1,1,0>", false, false, false),
            ("<Idle|MPos:NaN,2,3>", true, true, true),
            ("<Idle|MPos:4,6,0>", false, false, false),
        ] {
            handle.enqueue_response(line);
            session.poll().unwrap();
            let status = session.last_status();
            assert_eq!(status.position_unavailable, unavailable, "{line}");
            assert_eq!(
                status.machine_position_unavailable, machine_missing,
                "{line}"
            );
            assert_eq!(status.work_position_unavailable, work_missing, "{line}");
        }
        handle.enqueue_response("Grbl 1.1h");
        session.poll().unwrap();
        assert!(session.last_status().position_unavailable);
    }

    #[test]
    fn last_status_had_position_follows_each_report() {
        let transport = MockSerialTransport::new("position-flag-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        assert!(!session.last_status_had_position());

        handle.enqueue_response("<Idle|MPos:10.000,20.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>");
        session.poll().unwrap();
        assert!(session.last_status_had_position());

        // No position, a corrupted position or only an offset: the carried
        // position is not fresh, even though it stays valid.
        for report in [
            "<Idle|FS:0,0>",
            "<Idle|MPos:10.0x0,20.000,0.000|FS:0,0>",
            "<Idle|WCO:1.000,1.000,0.000|FS:0,0>",
        ] {
            handle.enqueue_response(report);
            session.poll().unwrap();
            assert!(!session.last_status_had_position(), "{report}");
            assert!(session.work_position_valid(), "{report}");
        }

        handle.enqueue_response("<Idle|WPos:5.000,6.000,0.000|FS:0,0>");
        session.poll().unwrap();
        assert!(session.last_status_had_position());

        // A reconnect forgets it.
        session.disconnect().unwrap();
        session.connect().unwrap();
        assert!(!session.last_status_had_position());
    }

    #[test]
    fn delayed_work_offset_completes_a_work_position_only_report() {
        let transport = MockSerialTransport::new("delayed-wco-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();

        handle.enqueue_response("<Idle|WPos:40.000,60.000,0.000|FS:0,0>");
        session.poll().unwrap();
        assert_eq!(session.last_status().work_position.x, 40.0);
        assert!(session.work_position_valid());

        handle.enqueue_response("<Idle|WCO:5.000,10.000,0.000|FS:0,0>");
        session.poll().unwrap();
        assert_eq!(session.last_status().work_position.x, 40.0);
        assert_eq!(session.last_status().work_position.y, 60.0);
        assert_eq!(session.last_status().machine_position.x, 45.0);
        assert_eq!(session.last_status().machine_position.y, 70.0);
    }

    #[test]
    fn homing_keeps_busy_state_when_an_earlier_idle_reply_arrives() {
        for initial_state in ["Idle", "Alarm"] {
            let transport = MockSerialTransport::new("delayed-idle-homing");
            let handle = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            handle.enqueue_response("Grbl 1.1h ['$' for help]");
            handle.enqueue_response(&format!("<{initial_state}|MPos:10,20,0|FS:0,0>"));
            session.poll().unwrap();
            if initial_state == "Idle" {
                session.mark_ready().unwrap();
            }
            let initial_session_state = session.session_state();
            session.home().unwrap();

            // A response to `?` sent before `$H` is not homing completion.
            handle.enqueue_response("<Idle|MPos:10,20,0|FS:0,0>");
            session.poll().unwrap();
            assert_eq!(session.last_status().run_state, MachineRunState::Home);
            assert_eq!(session.session_state(), initial_session_state);
            assert!(session.is_homing());
            assert!(!session.take_homing_completed());

            handle.enqueue_response("ok");
            handle.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");
            session.poll().unwrap();
            assert_eq!(session.session_state(), SessionState::Ready);
            assert_eq!(session.last_status().run_state, MachineRunState::Idle);
            assert!(session.take_homing_completed());
        }
    }

    #[test]
    fn homing_completes_only_after_acknowledgement_and_fresh_idle_status() {
        let transport = MockSerialTransport::new("homing-lifecycle-mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        handle.enqueue_response("Grbl 1.1h ['$' for help]");
        handle.enqueue_response("<Idle|MPos:10.000,20.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>");
        session.poll().unwrap();
        session.mark_ready().unwrap();

        session.home().unwrap();
        assert!(session.is_homing());
        assert_eq!(session.last_status().run_state, MachineRunState::Home);
        assert!(!session.take_homing_completed());

        handle.enqueue_response("ok");
        session.poll().unwrap();
        assert!(session.is_homing());
        assert!(!session.take_homing_completed());

        handle.enqueue_response("<Idle|MPos:0.000,0.000,0.000|WCO:0.000,0.000,0.000|FS:0,0>");
        session.poll().unwrap();
        assert!(!session.is_homing());
        assert!(session.take_homing_completed());
        assert!(!session.take_homing_completed());
    }

    #[test]
    fn homed_xy_uses_measured_endpoint_and_survives_jogs_and_work_offsets() {
        for (position, expected) in [
            ("-299,-179,-1", "X-299.000 Y-179.000"),
            ("-1,-1,-1", "X-1.000 Y-1.000"),
            ("1,1,0", "X1.000 Y1.000"),
            ("0,0,0", "X0.000 Y0.000"),
        ] {
            let transport = MockSerialTransport::new("return-home");
            let handle = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.settings.set(13, 0.0);
            session.home().unwrap();
            handle.enqueue_response("ok");
            handle.enqueue_response(&format!("<Idle|MPos:{position}|FS:0,0>"));
            session.poll().unwrap();
            session.jog(10.0, 20.0, Some(-3.0), 1000.0).unwrap();
            session.set_origin().unwrap();
            handle.enqueue_response("<Idle|MPos:-150,-80,-4|WCO:-150,-80,-4|FS:0,0>");
            session.poll().unwrap();
            session.return_to_homed_xy(1500.0).unwrap();
            assert_eq!(
                handle.sent_lines().last().unwrap(),
                &format!("G90 G21 G94 G53 G1 {expected} F1500 M5")
            );
            assert_eq!(session.last_status().run_state, MachineRunState::Run);
        }
    }

    #[test]
    fn homed_xy_never_captures_missing_stale_or_malformed_coordinates() {
        for report in [
            "<Idle|FS:0,0>",
            "<Idle|WCO:0,0,0|FS:0,0>",
            "<Idle|WPos:10,20,0|FS:0,0>",
            "<Idle|MPos:bad,-179,-1|FS:0,0>",
            "<Idle|MPos:-299|FS:0,0>",
            "<Idle|MPos:NaN,-179,-1|FS:0,0>",
            "<Idle|MPos:-299,inf,-1|FS:0,0>",
        ] {
            let transport = MockSerialTransport::new("invalid-home-position");
            let handle = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.settings.set(13, 0.0);
            handle.enqueue_response("<Idle|MPos:10,20,0|WCO:0,0,0>");
            session.poll().unwrap();
            session.home().unwrap();
            handle.enqueue_response("ok");
            handle.enqueue_response(report);
            session.poll().unwrap();
            assert!(session.take_homing_completed(), "{report}");
            assert!(session.homed_position().is_none(), "{report}");
            // A later report could be after a jog; it cannot repair this capture.
            handle.enqueue_response("<Idle|MPos:-50,-50,0>");
            session.poll().unwrap();
            assert!(session.return_to_homed_xy(1500.0).is_err(), "{report}");
            assert_eq!(handle.sent_lines(), vec!["$H"]);
        }
    }

    #[test]
    fn homed_xy_converts_inch_reports_and_fresh_work_offsets() {
        let transport = MockSerialTransport::new("inch-home-position");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        handle.enqueue_response("$13=1");
        session.poll().unwrap();
        session.home().unwrap();
        handle.enqueue_response("ok");
        handle.enqueue_response("<Idle|WPos:-10,-5,0|WCO:-1,-2,0>");
        session.poll().unwrap();
        session.return_to_homed_xy(1000.0).unwrap();
        assert_eq!(
            handle.sent_lines().last().unwrap(),
            "G90 G21 G94 G53 G1 X-279.400 Y-177.800 F1000 M5"
        );
    }

    #[test]
    fn homed_xy_requires_known_report_units_at_capture() {
        for units in [None, Some(2.0), Some(f64::NAN)] {
            let transport = MockSerialTransport::new("unknown-home-units");
            let handle = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            if let Some(units) = units {
                session.settings.set(13, units);
            }
            session.home().unwrap();
            handle.enqueue_response("ok");
            handle.enqueue_response("<Idle|MPos:-299,-179,-1>");
            session.poll().unwrap();
            assert!(session.return_to_homed_xy(1500.0).is_err());
            assert_eq!(handle.sent_lines(), vec!["$H"]);
        }
    }

    #[test]
    fn work_offset_since_homing_ignores_an_offset_cached_before_homing() {
        let transport = MockSerialTransport::new("offset-since-homing");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.settings.set(13, 0.0);
        handle.enqueue_response("<Idle|MPos:-1,-2,0|WCO:-5,-6,0>");
        session.poll().unwrap();
        assert!(session.last_work_coordinate_offset().is_some());
        assert!(session.work_offset_since_homing().is_none());

        // The report that ends homing carries no WCO: the cached one is older.
        session.home().unwrap();
        handle.enqueue_response("ok");
        handle.enqueue_response("<Idle|MPos:-299,-179,-1>");
        session.poll().unwrap();
        assert!(session.homed_position().is_some());
        assert!(session.last_work_coordinate_offset().is_some());
        assert!(session.work_offset_since_homing().is_none());

        handle.enqueue_response("<Idle|MPos:-299,-179,-1|WCO:-7,-8,0>");
        session.poll().unwrap();
        let fresh = session.work_offset_since_homing().expect("a fresh offset");
        assert_eq!((fresh.x, fresh.y), (-7.0, -8.0));

        // Homing again forgets it until a report after that homing carries one.
        session.home().unwrap();
        assert!(session.work_offset_since_homing().is_none());
    }

    #[test]
    fn work_offset_in_the_report_that_ends_homing_counts() {
        let transport = MockSerialTransport::new("offset-in-homing-report");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.settings.set(13, 0.0);
        session.home().unwrap();
        handle.enqueue_response("ok");
        handle.enqueue_response("<Idle|MPos:-299,-179,-1|WCO:-5,-6,0>");
        session.poll().unwrap();
        let fresh = session.work_offset_since_homing().expect("a fresh offset");
        assert_eq!((fresh.x, fresh.y), (-5.0, -6.0));
    }

    #[test]
    fn homed_xy_is_invalidated_when_the_physical_reference_may_be_lost() {
        for invalidation in [
            "reset",
            "disconnect",
            "home",
            "raw_home",
            "setting",
            "restore",
            "sleep",
            "ALARM:2",
            "ALARM: Hard limit",
            "<Alarm|MPos:-299,-179,-1>",
            "Grbl 1.1h ['$' for help]",
            "$23=3",
        ] {
            let transport = MockSerialTransport::new("invalidate-home-position");
            let handle = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.settings.set(13, 0.0);
            session.home().unwrap();
            handle.enqueue_response("ok");
            handle.enqueue_response("<Idle|MPos:-299,-179,-1>");
            session.poll().unwrap();
            assert!(session.homed_position().is_some());
            match invalidation {
                "reset" => session.send_realtime(&[0x18]).unwrap(),
                "disconnect" => {
                    session.disconnect().unwrap();
                    session.connect().unwrap();
                }
                "home" => {
                    session.home().unwrap();
                    handle.enqueue_response("error:5");
                    session.poll().unwrap();
                }
                "raw_home" => session.send_command("$H").unwrap(),
                "setting" => session.send_setting(130, 300.0).unwrap(),
                "restore" => session.send_command("$RST=*").unwrap(),
                "sleep" => session.send_command("$SLP").unwrap(),
                response => {
                    handle.enqueue_response(response);
                    session.poll().unwrap();
                }
            }
            session.unlock().unwrap();
            assert!(session.homed_position().is_none(), "{invalidation}");
            assert!(
                session.return_to_homed_xy(1500.0).is_err(),
                "{invalidation}"
            );
        }
    }

    struct ScriptedIdentityTransport {
        open: bool,
        rx: VecDeque<String>,
        controller_info_responses: VecDeque<String>,
        extended_info_responses: VecDeque<String>,
    }

    impl ScriptedIdentityTransport {
        fn new(initial: &[&str], controller_info: &[&str], extended_info: &[&str]) -> Self {
            Self {
                open: false,
                rx: initial.iter().map(|line| (*line).to_string()).collect(),
                controller_info_responses: controller_info
                    .iter()
                    .map(|line| (*line).to_string())
                    .collect(),
                extended_info_responses: extended_info
                    .iter()
                    .map(|line| (*line).to_string())
                    .collect(),
            }
        }
    }

    impl SerialTransport for ScriptedIdentityTransport {
        fn open(&mut self) -> Result<(), SerialError> {
            if self.open {
                return Err(SerialError::AlreadyOpen);
            }
            self.open = true;
            Ok(())
        }

        fn close(&mut self) -> Result<(), SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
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

            let mut responses = match line {
                "$I" => std::mem::take(&mut self.controller_info_responses),
                "$I+" => std::mem::take(&mut self.extended_info_responses),
                _ => VecDeque::new(),
            };
            self.rx.append(&mut responses);
            Ok(())
        }

        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            let mut data = Vec::new();
            while let Some(line) = self.rx.pop_front() {
                data.extend_from_slice(line.as_bytes());
                data.push(b'\n');
            }
            Ok(data)
        }

        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            Ok(self.rx.pop_front())
        }

        fn flush(&mut self) -> Result<(), SerialError> {
            if !self.open {
                return Err(SerialError::NotOpen);
            }
            Ok(())
        }

        fn port_name(&self) -> &str {
            "scripted-identity"
        }
    }

    fn make_session() -> GrblSession {
        let transport = MockSerialTransport::new("mock");
        GrblSession::new(Box::new(transport))
    }

    #[test]
    fn raster_clustering_requires_an_acknowledged_identity_response() {
        for (lines, expected) in [
            (vec!["[CLUSTER:16]", "ok"], 16),
            (vec!["[CLUSTER:4]", "ok"], 4),
            (vec!["[CLUSTER:16]", "error:2"], 0),
            (vec!["[CLUSTER:16]", "Grbl 1.1h ['$' for help]", "ok"], 0),
            (vec!["[MSG:CLUSTER:16]", "ok"], 0),
            (vec!["[CLUSTER:16]", "[CLUSTER:2]", "ok"], 0),
            (vec!["[CLUSTER:0]", "ok"], 0),
            (vec!["[CLUSTER:17]", "ok"], 0),
        ] {
            let mut session =
                scripted_identity_session("Grbl 1.1h ['$' for help]", &lines, &["ok"]);
            session
                .probe_grbl_family_identity(GrblFamilyIdentityProbeConfig::default())
                .unwrap();
            assert_eq!(session.raster_cluster_limit(), expected, "{lines:?}");
        }
    }

    fn scripted_identity_session(
        banner: &str,
        controller_info: &[&str],
        extended_info: &[&str],
    ) -> GrblSession {
        let transport = ScriptedIdentityTransport::new(&[banner], controller_info, extended_info);
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert!(matches!(
            session.session_state(),
            SessionState::Validating | SessionState::Alarm
        ));
        session
    }

    fn sent_probe_commands(session: &GrblSession) -> Vec<String> {
        session
            .get_console_log(100)
            .into_iter()
            .rev()
            .filter(|entry| entry.direction == ConsoleDirection::Sent)
            .map(|entry| entry.content)
            .collect()
    }

    #[test]
    fn session_starts_disconnected() {
        let session = make_session();
        assert_eq!(session.session_state(), SessionState::Disconnected);
    }

    #[test]
    fn connect_opens_transport() {
        let mut session = make_session();
        session.connect().unwrap();
        assert_eq!(session.session_state(), SessionState::WaitingForBanner);
    }

    #[test]
    fn full_connect_lifecycle() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response("$110=1000.000");
        transport.enqueue_response("$111=2000.000");
        transport.enqueue_response("$255=1.000");
        transport.enqueue_response("$256=2.000");
        transport.enqueue_response("$376=3.000");
        transport.enqueue_response("$65535=4.000");
        transport.enqueue_response("$32=1");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        assert_eq!(session.session_state(), SessionState::WaitingForBanner);

        // Poll should process banner and transition to Validating
        let responses = session.poll().unwrap();
        assert!(
            responses
                .iter()
                .any(|r| matches!(r, GrblResponse::Banner(_)))
        );
        assert_eq!(session.session_state(), SessionState::Validating);

        // Settings should be captured
        assert_eq!(session.settings().get(110), Some(1000.0));
        assert_eq!(session.settings().get(111), Some(2000.0));
        assert_eq!(session.settings().get(255), Some(1.0));
        assert_eq!(session.settings().get(256), Some(2.0));
        assert_eq!(session.settings().get(376), Some(3.0));
        assert_eq!(session.settings().get(u16::MAX), Some(4.0));
        let setting_map = session.settings().as_string_map();
        assert_eq!(setting_map.get("$255"), Some(&"1".to_string()));
        assert_eq!(setting_map.get("$256"), Some(&"2".to_string()));
        assert_eq!(setting_map.get("$376"), Some(&"3".to_string()));
        assert_eq!(setting_map.get("$65535"), Some(&"4".to_string()));
        assert!(session.settings().laser_mode());

        // Mark ready
        session.mark_ready().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);
    }

    #[test]
    fn disconnect_resets_state() {
        let mut session = make_session();
        session.connect().unwrap();
        session.disconnect().unwrap();
        assert_eq!(session.session_state(), SessionState::Disconnected);
    }

    #[test]
    fn send_command_when_disconnected_fails() {
        let mut session = make_session();
        assert!(matches!(
            session.send_command("G0 X10"),
            Err(GrblError::NotConnected)
        ));
    }

    #[test]
    fn held_step_expires_even_if_an_idle_reply_arrives_late() {
        let transport = MockSerialTransport::new("held-timeout");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.jog(0.0, 2.0, None, 1000.0).unwrap();
        let token = session.track_held_step([0.0, 0.0], [0.0, 2.0, 0.0]);
        session.held_step.as_mut().unwrap().sent -= Duration::from_secs(3);
        handle.enqueue_response("ok");
        handle.enqueue_response("<Idle|WPos:0,2,0>");
        session.poll().unwrap();
        assert!(matches!(
            session.held_step_complete(token),
            Err(GrblError::Timeout)
        ));
        assert!(session.held_step_complete(token).is_err());
    }

    #[test]
    fn jog_marks_motion_active_until_controller_reports_idle() {
        let mut transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response("<Idle|MPos:0.000,0.000,0.000|WPos:0.000,0.000,0.000>");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();

        session.jog(1.0, 0.0, None, 1000.0).unwrap();
        assert_eq!(session.last_status().run_state, MachineRunState::Jog);

        handle.enqueue_response("<Idle|MPos:1.000,0.000,0.000|WPos:1.000,0.000,0.000>");
        session.poll().unwrap();
        assert_eq!(session.last_status().run_state, MachineRunState::Idle);
    }

    #[test]
    fn alarm_sets_alarm_state() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response("ALARM:1");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Alarm);
    }

    fn session_after_alarm(code: u8) -> GrblSession {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response(&format!("ALARM:{code}"));
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session
    }

    #[test]
    fn alarm_and_restart_invalidate_placement_and_require_fresh_output_evidence() {
        for event in ["ALARM:2", "Grbl 1.1h ['$' for help]"] {
            let mut transport = MockSerialTransport::new("mock");
            for line in [
                "Grbl 1.1h ['$' for help]",
                "<Idle|MPos:130,0,0|FS:0,0|WCO:0,0,0>",
                event,
                "<Idle|MPos:130,0,0>",
                "<Idle|MPos:130,0,0|FS:0,0>",
            ] {
                transport.enqueue_response(line);
            }
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.poll_response().unwrap();
            session.poll_response().unwrap();
            let generation = session.placement_generation();
            session.poll_response().unwrap();
            assert_ne!(generation, session.placement_generation());
            session.poll_response().unwrap();
            assert!(session.needs_output_confirmation());
            session.poll_response().unwrap();
            assert!(!session.needs_output_confirmation());
        }
    }

    #[test]
    fn alarms_that_cut_motion_short_report_a_lost_position_once() {
        // A hard limit (1) or a reset during motion (3) halts the steppers at once.
        for code in [1, 3] {
            let mut session = session_after_alarm(code);
            assert!(session.take_position_lost(), "ALARM:{code}");
            assert!(!session.take_position_lost(), "ALARM:{code}");
        }
    }

    #[test]
    fn soft_limit_and_probe_alarms_keep_the_position() {
        // GRBL refuses the move before it starts (2, 4) or reports after it
        // finished (5). Its alarm list says the position is kept.
        for code in [2, 4, 5] {
            let mut session = session_after_alarm(code);
            assert!(!session.take_position_lost(), "ALARM:{code}");
        }
    }

    #[test]
    fn homing_replaces_a_position_lost_before_it() {
        let mut session = session_after_alarm(1);
        session.home().unwrap();
        assert!(!session.take_position_lost());
    }

    #[test]
    fn alarm_status_sets_alarm_state() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response("<Alarm|MPos:0.000,0.000,0.000|WPos:0.000,0.000,0.000>");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();

        assert_eq!(session.session_state(), SessionState::Alarm);
        assert_eq!(session.last_status().run_state, MachineRunState::Alarm);
        assert!(session.take_position_lost());
    }

    #[test]
    fn alarm_number_survives_only_the_current_alarm_and_pins_are_live() {
        let transport = MockSerialTransport::new("mock");
        let wire = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        wire.enqueue_response("ALARM:1");
        wire.enqueue_response("<Alarm|Pn:X>");
        session.poll().unwrap();
        assert_eq!(session.last_status().run_substate, Some(1));
        assert_eq!(session.last_status().pin_states, "X");
        wire.enqueue_response("<Alarm|MPos:0,0,0>");
        session.poll().unwrap();
        assert_eq!(session.last_status().run_substate, Some(1));
        assert!(session.last_status().pin_states.is_empty());
        wire.enqueue_response("<Idle|MPos:0,0,0>");
        wire.enqueue_response("<Alarm|Pn:Z>");
        session.poll().unwrap();
        assert_eq!(session.last_status().run_substate, None);
    }

    #[test]
    fn idle_status_recovers_from_alarm_state() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("<Idle|MPos:0.000,0.000,0.000|WPos:0.000,0.000,0.000>");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.state_machine.force(SessionState::Alarm);
        assert_eq!(session.session_state(), SessionState::Alarm);

        session.poll().unwrap();

        assert_eq!(session.session_state(), SessionState::Ready);
        assert_eq!(session.last_status().run_state, MachineRunState::Idle);
    }

    #[test]
    fn mark_ready_is_idempotent_after_alarm_recovers_to_idle() {
        let mut transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        transport.enqueue_response("ALARM:1");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();

        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Alarm);

        handle.enqueue_response("<Idle|MPos:0.000,0.000,0.000|WPos:0.000,0.000,0.000>");
        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);

        session.mark_ready().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);
    }

    #[test]
    fn stop_is_idempotent_after_alarm_recovers_to_idle() {
        let mut transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        transport.enqueue_response("ALARM:1");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();

        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Alarm);

        handle.enqueue_response("<Idle|MPos:0.000,0.000,0.000|WPos:0.000,0.000,0.000>");
        session.poll().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);

        session.stop().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);
    }

    #[test]
    fn garbage_lines_set_undecodable_flag() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert!(
            !session.saw_undecodable_data(),
            "clean banner must not set the flag"
        );

        // A line carrying U+FFFD is what the transport produces for bytes
        // that were not valid UTF-8 (e.g. baud-rate mismatch noise).
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("\u{FFFD}\u{FFFD}x\u{FFFD}");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        assert!(session.saw_undecodable_data());
    }

    #[test]
    fn status_poll_updates_last_status() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response("<Run|MPos:10.000,20.000,0.000|FS:1000,500>");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();

        let status = session.last_status();
        assert_eq!(status.machine_position.x, 10.0);
        assert_eq!(status.machine_position.y, 20.0);
        assert_eq!(status.feed_rate, 1000.0);
    }

    #[test]
    fn console_log_captures_sent_commands() {
        let mut session = make_session();
        session.connect().unwrap();
        session.send_command("G0 X10 Y20").unwrap();

        let log = session.get_console_log(10);
        assert!(!log.is_empty());
        assert!(
            log.iter()
                .any(|e| e.direction == ConsoleDirection::Sent && e.content.contains("G0 X10 Y20"))
        );
    }

    #[test]
    fn console_log_captures_received_responses() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        let mut session = GrblSession::new(Box::new(transport));

        session.connect().unwrap();
        session.poll().unwrap();

        let log = session.get_console_log(10);
        assert!(
            log.iter()
                .any(|e| e.direction == ConsoleDirection::Received && e.content == "Grbl 1.1h")
        );
    }

    #[test]
    fn clear_console_log_removes_sent_and_received_entries() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("ok");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.send_command("T10M6").unwrap();
        session.poll().unwrap();
        assert!(!session.get_console_log(10).is_empty());

        session.clear_console_log();

        assert!(session.get_console_log(10).is_empty());
    }

    const HELP_TEXT: &str =
        "[HLP:$$ $# $G $I $N $x=val $Nx=line $J=line $SLP $C $X $H ~ ! ? ctrl-x]";

    #[test]
    fn combined_replies_keep_wire_order_and_shared_line_filtering() {
        let mut transport = MockSerialTransport::new("mock");
        for line in [
            "ok<Run|MPos:2,0,0|FS:0,0>",
            "ok<Idle|MPos:3,-3,0|FS:0,0|Pn:P>",
            HELP_TEXT,
            "ok<Door:1|WPos:1,2,3|FS:0,0>",
            "error:2",
        ] {
            transport.enqueue_response(line);
        }
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        assert!(matches!(session.poll().unwrap().as_slice(), [
            GrblResponse::Ok, GrblResponse::Status(run),
            GrblResponse::Ok, GrblResponse::Status(idle),
            GrblResponse::Status(door), GrblResponse::Error(2)
        ] if run.run_state == MachineRunState::Run && idle.run_state == MachineRunState::Idle && door.run_state == MachineRunState::Door));
        assert_eq!(session.status_report_count(), 3);
    }

    #[test]
    fn combined_replies_do_not_credit_noise_or_cross_a_reset() {
        for line in [
            "book<Idle|MPos:1,2,3>",
            "okok<Idle|MPos:1,2,3>",
            "ok<Idle>",
            "$134=3<Idle|MPos:1,2,3>",
            "ok<Idle|MPos:1,2,3|Pn:�>",
            "ok<Idle|MPos:NaN,2,3>",
            "ok<Run|MPos:0,0,0|FS:bad>",
            "ok<MSG:ok>",
            "ok<Idle|MPos:1,2,3>junk",
            "ok<Idle|MPos:1,2,3><Alarm>",
            "ok<Door:bad|MPos:1,2,3>",
            "ok<Idle|MPos:1,2,3|ok>",
        ] {
            assert_eq!(parser::appended_status(line), None, "{line}");
        }
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("ok<Idle|MPos:0,0,0|FS:0,0>");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        assert_eq!(session.poll_response().unwrap(), Some(GrblResponse::Ok));
        session.soft_reset().unwrap();
        assert!(session.poll().unwrap().is_empty());
        assert_eq!(session.status_report_count(), 0);
    }

    #[test]
    fn help_nobody_asked_for_is_dropped_along_with_its_ok() {
        // Something on a NEJE Master 2S Max's own board asks GRBL for its
        // help text every few seconds. That `ok` answers no line of ours.
        let mut transport = MockSerialTransport::new("mock");
        for _ in 0..2 {
            transport.enqueue_response(HELP_TEXT);
            transport.enqueue_response("<Run|MPos:0.000,0.000,0.000|FS:0,0>");
            transport.enqueue_response("ok");
        }
        transport.enqueue_response("ok");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();

        let replies = session.poll().unwrap();

        assert!(
            matches!(
                replies.as_slice(),
                [
                    GrblResponse::Status(_),
                    GrblResponse::Status(_),
                    GrblResponse::Ok
                ]
            ),
            "{replies:?}"
        );
        // Shown once, so a bug report still tells us, without filling the log.
        let shown = session
            .get_console_log(20)
            .iter()
            .filter(|entry| entry.content == HELP_TEXT)
            .count();
        assert_eq!(shown, 1);
    }

    #[test]
    fn help_asked_for_keeps_its_reply_and_its_ok() {
        for command in ["$", "$Help"] {
            let mut transport = MockSerialTransport::new("mock");
            transport.enqueue_response(HELP_TEXT);
            transport.enqueue_response("ok");
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.send_command(command).unwrap();

            let replies = session.poll().unwrap();

            assert!(
                matches!(
                    replies.as_slice(),
                    [GrblResponse::Feedback(_), GrblResponse::Ok]
                ),
                "{command}: {replies:?}"
            );
            assert_eq!(session.shared_line_reserve(), 0, "{command}");
        }
    }

    #[test]
    fn a_restart_forgets_help_that_was_never_answered() {
        let mut transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.send_command("$").unwrap();
        handle.enqueue_response("Grbl 1.1h ['$' for help]");
        handle.enqueue_response(HELP_TEXT);
        handle.enqueue_response("ok");

        let replies = session.poll().unwrap();

        assert!(
            matches!(replies.as_slice(), [GrblResponse::Banner(_)]),
            "{replies:?}"
        );
    }

    #[test]
    fn console_log_limited_to_capacity() {
        let mut session = make_session();
        session.connect().unwrap();

        // Send more than capacity
        for i in 0..1500 {
            let _ = session.send_command(&format!("G0 X{i}"));
        }

        let log = session.get_console_log(2000);
        assert!(log.len() <= CONSOLE_LOG_CAPACITY);
    }

    #[test]
    fn get_console_log_returns_newest_first() {
        let mut session = make_session();
        session.connect().unwrap();

        session.send_command("G0 X10").unwrap();
        session.send_command("G0 X20").unwrap();

        let log = session.get_console_log(2);
        assert_eq!(log.len(), 2);
        // Newest should be first
        assert!(log[0].content.contains("G0 X20"));
    }

    #[test]
    fn send_setting_formats_correctly() {
        let mut session = make_session();
        session.connect().unwrap();
        session.send_setting(376, 1.0).unwrap();

        let log = session.get_console_log(1);
        assert_eq!(log[0].content, "$376=1");
    }

    #[test]
    fn query_settings_sends_double_dollar() {
        let mut session = make_session();
        session.connect().unwrap();
        session.query_settings().unwrap();

        let log = session.get_console_log(1);
        assert!(log[0].content.contains("$$"));
    }

    #[test]
    fn get_controller_info_sends_dollar_i() {
        let mut session = make_session();
        session.connect().unwrap();
        session.get_controller_info().unwrap();

        let log = session.get_console_log(1);
        assert!(log[0].content.contains("$I"));
    }

    #[test]
    fn identity_probe_identifies_fluid_nc_without_unnecessary_extended_query() {
        let mut session = scripted_identity_session(
            "Grbl 4.0 [FluidNC v4.0.3 (esp32-wifi) '$' for help]",
            &[
                "[VER:4.0 FluidNC v4.0.3 (esp32-wifi) :]",
                "[OPT:VN,16,128]",
                "ok",
            ],
            &[],
        );

        let result = session
            .probe_grbl_family_identity(GrblFamilyIdentityProbeConfig::default())
            .unwrap();

        assert_eq!(result.identity.dialect, GrblFamilyDialect::FluidNc);
        assert_eq!(result.identity.status, GrblFamilyIdentityStatus::Identified);
        assert_eq!(
            result.controller_info,
            GrblFamilyIdentityProbeOutcome::Succeeded
        );
        assert_eq!(
            result.extended_controller_info,
            GrblFamilyIdentityProbeOutcome::NotNeeded
        );
        assert_eq!(sent_probe_commands(&session), ["$I"]);
        assert_eq!(session.last_identity_probe(), Some(&result));
    }

    #[test]
    fn identity_probe_uses_extended_query_to_identify_compatibility_mode_grbl_hal() {
        let mut session = scripted_identity_session(
            "Grbl 1.1f ['$' for help]",
            &["[VER:1.1f.20260709:]", "[OPT:VN,16,128]", "ok"],
            &[
                "[VER:1.1f.20260709:]",
                "[OPT:VN,16,128,3,0]",
                "[FIRMWARE:grblHAL]",
                "[COMPATIBILITY LEVEL:1]",
                "ok",
            ],
        );

        let result = session
            .probe_grbl_family_identity(GrblFamilyIdentityProbeConfig::default())
            .unwrap();

        assert_eq!(result.identity.dialect, GrblFamilyDialect::GrblHal);
        assert_eq!(result.identity.status, GrblFamilyIdentityStatus::Identified);
        assert_eq!(
            result.identity.firmware_version.as_deref(),
            Some("1.1f.20260709")
        );
        assert_eq!(
            result.extended_controller_info,
            GrblFamilyIdentityProbeOutcome::Succeeded
        );
        assert_eq!(sent_probe_commands(&session), ["$I", "$I+"]);
    }

    #[test]
    fn identity_probe_treats_unsupported_extended_query_as_nonfatal() {
        let mut session = scripted_identity_session(
            "Grbl 1.1h ['$' for help]",
            &["[VER:1.1h.20200101:]", "[OPT:VL,15,128]", "ok"],
            &["error:3"],
        );

        let result = session
            .probe_grbl_family_identity(GrblFamilyIdentityProbeConfig::default())
            .unwrap();

        assert_eq!(result.identity.dialect, GrblFamilyDialect::Grbl);
        assert_eq!(
            result.identity.status,
            GrblFamilyIdentityStatus::ProtocolCompatible
        );
        assert_eq!(
            result.extended_controller_info,
            GrblFamilyIdentityProbeOutcome::Rejected(3)
        );
        assert_eq!(sent_probe_commands(&session), ["$I", "$I+"]);
        assert_eq!(session.session_state(), SessionState::Validating);
    }

    #[test]
    fn identity_probe_timeout_stops_before_extended_query() {
        let mut session = scripted_identity_session(
            "Grbl 1.1h ['$' for help]",
            &[],
            &["[FIRMWARE:grblHAL]", "ok"],
        );

        let result = session
            .probe_grbl_family_identity(GrblFamilyIdentityProbeConfig {
                command_timeout: std::time::Duration::ZERO,
                poll_interval: std::time::Duration::ZERO,
            })
            .unwrap();

        assert_eq!(
            result.controller_info,
            GrblFamilyIdentityProbeOutcome::TimedOut
        );
        assert_eq!(
            result.extended_controller_info,
            GrblFamilyIdentityProbeOutcome::NotAttempted
        );
        assert_eq!(sent_probe_commands(&session), ["$I"]);
    }

    #[test]
    fn identity_probe_rejects_unsafe_session_states_without_writing() {
        let mut session = make_session();

        let error = session
            .probe_grbl_family_identity(GrblFamilyIdentityProbeConfig::default())
            .unwrap_err();

        assert!(matches!(error, GrblError::InvalidState { .. }));
        assert!(sent_probe_commands(&session).is_empty());
        assert!(session.last_identity_probe().is_none());
    }

    #[test]
    fn controller_info_caches_feedback_fields() {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response("[VER:1.1h.20200101:]");
        transport.enqueue_response("[OPT:VL,15,128]");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();

        assert_eq!(
            session.controller_info().get("Banner"),
            Some(&"Grbl 1.1h ['$' for help]".to_string())
        );
        assert_eq!(
            session.controller_info().get("VER"),
            Some(&"1.1h.20200101:".to_string())
        );
        assert_eq!(
            session.controller_info().get("OPT"),
            Some(&"VL,15,128".to_string())
        );
    }

    #[test]
    fn identity_observation_is_descriptive_and_resets_at_session_boundaries() {
        let mut transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        transport.enqueue_response("Grbl 4.0 [FluidNC v4.0.3 (esp32-wifi) '$' for help]");
        transport.enqueue_response("[VER:4.0 FluidNC v4.0.3 (esp32-wifi) :]");

        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();

        let identity = session.grbl_family_identity();
        assert_eq!(
            identity.status,
            beambench_common::GrblFamilyIdentityStatus::Identified
        );
        assert_eq!(
            identity.controller_model(),
            beambench_common::ControllerModel::FluidNc
        );
        assert!(identity.positive_identity().is_some());
        assert_eq!(session.session_state(), SessionState::Validating);

        // A rejected connect call does not erase evidence for the still-active
        // session.
        assert!(session.connect().is_err());
        assert_eq!(session.grbl_family_identity(), identity);

        // A successful reset starts a fresh handshake and must not retain the
        // previous controller's evidence.
        session.soft_reset().unwrap();
        assert_eq!(
            session.grbl_family_identity(),
            beambench_common::GrblFamilyIdentity::default()
        );

        handle.enqueue_response("Grbl 4.0 [FluidNC v4.0.3 (esp32-wifi) '$' for help]");
        handle.enqueue_response("[VER:4.0 FluidNC v4.0.3 (esp32-wifi) :]");
        session.poll().unwrap();
        assert!(session.grbl_family_identity().positive_identity().is_some());

        session.disconnect().unwrap();
        assert_eq!(
            session.grbl_family_identity(),
            beambench_common::GrblFamilyIdentity::default()
        );
    }

    #[test]
    fn a_reset_does_not_hide_how_long_the_controller_has_been_silent() {
        let transport = MockSerialTransport::new("/dev/mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll_status().unwrap();
        std::thread::sleep(Duration::from_millis(20));

        session.soft_reset().unwrap();
        assert!(
            session
                .status_response_wait_age()
                .is_some_and(|age| age >= Duration::from_millis(20))
        );

        // A restart banner proves it is there and dropped the old question.
        handle.enqueue_response("Grbl 1.1h ['$' for help]");
        session.poll().unwrap();
        assert_eq!(session.status_response_wait_age(), None);
    }

    #[test]
    fn a_reset_ends_the_silence_allowed_while_homing() {
        let mut session = GrblSession::new(Box::new(MockSerialTransport::new("/dev/mock")));
        session.connect().unwrap();
        session.home().unwrap();
        session.poll_status().unwrap();

        session.soft_reset().unwrap();

        assert!(!session.is_homing());
        assert_eq!(session.status_response_wait_age(), None);
    }

    #[test]
    fn g91_fallback_jog_sends_finite_g91_g0_and_restores_g90_g21() {
        let transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.set_jog_strategy(GrblJogStrategy::G91Fallback);
        assert_eq!(session.jog_strategy(), GrblJogStrategy::G91Fallback);

        session.jog(12.5, -3.0, None, 1500.0).unwrap();
        assert_eq!(session.last_status().run_state, MachineRunState::Run);
        assert_eq!(
            handle.sent_lines(),
            vec![
                "G21 G91 G0 X12.500 Y-3.000 F1500 M5".to_string(),
                "G90 G21".to_string(),
            ]
        );
    }
}
