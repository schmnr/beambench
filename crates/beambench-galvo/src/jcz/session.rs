//! A session with one JCZ LMC board: identify, initialize, run a job in
//! bounded steps, pause, resume and stop.
//!
//! Rules this module keeps:
//!
//! - Connecting only asks the board who it is. Nothing that could move the
//!   mirrors or enable a source is sent until the caller initializes.
//! - A running job advances one exchange at a time, so a stop is never
//!   stuck behind a long transfer.
//! - A stop is sent in full even if replies stop coming, and always ends
//!   with the source closed and the output port cleared.
//! - A write that failed or a reply that never came is never retried. The
//!   session shuts the outputs off as best it can, reports that the laser
//!   may still be active and refuses further work until reconnected.

use std::io;
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::command::FieldPoint;

use super::correction::{JczCorrectionTable, blank_table_command};
use super::io::JczUsbIo;
use super::list::{JczJob, JczJobKind, JczListConfig, JczListError, JczSourceMode};
use super::protocol::{
    COMMAND_SIZE, JczReply, PORT_BIT_MARKING, SingleCommand, empty_packet, encode_single,
    pwm_frequency, standby_pulse_width,
};
use super::rotary::{initial_axis_position, rotary_move_commands};

/// Values the board is initialized with. The defaults are the ones the
/// reference sends to stock fiber machines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JczInitParams {
    pub control_mode: u16,
    pub laser_mode: u16,
    pub delay_mode: u16,
    pub timing_mode: u16,
    pub standby: [u16; 2],
    pub first_pulse_killer: u16,
    pub pwm_half_period: u16,
    pub pwm_pulse_width: u16,
    pub first_pulse_killer_2: [u16; 4],
    pub fly_resolution: [u16; 4],
    pub analog_port_1: u16,
}

impl Default for JczInitParams {
    fn default() -> Self {
        Self {
            control_mode: 0,
            laser_mode: 1,
            delay_mode: 1,
            timing_mode: 1,
            standby: [2000, 20],
            first_pulse_killer: 200,
            pwm_half_period: 125,
            pwm_pulse_width: 125,
            // The reference sends its third value in the fourth place too.
            first_pulse_killer_2: [0x0FFB, 1, 409, 409],
            fly_resolution: [0, 99, 1000, 25],
            analog_port_1: 0x07FF,
        }
    }
}

impl JczInitParams {
    /// Build init parameters from a galvo profile. Unset optional hardware
    /// parameters keep the exact stock defaults used by the golden transcripts.
    pub fn from_profile(settings: &beambench_core::galvo::GalvoProfileSettings) -> Self {
        let mut init = Self::default();
        if let Some(freq_khz) = settings.standby_frequency_khz {
            init.standby[0] = pwm_frequency(freq_khz);
        }
        if let Some(pulse_us) = settings.standby_pulse_width_us {
            init.standby[1] = standby_pulse_width(pulse_us);
        }
        if let Some(fpk_us) = settings.first_pulse_killer_us {
            init.first_pulse_killer = fpk_us.min(u32::from(u16::MAX)) as u16;
        }
        init
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JczSessionConfig {
    inactive_port: u16,
    pub source: JczSourceMode,
    pub command_timeout: Duration,
    pub packet_timeout: Duration,
    /// How long to wait for the board to accept another packet before giving
    /// up. A length of time, not a number of polls, so the wait does not
    /// change with how often the caller advances the job.
    pub ready_timeout: Duration,
    /// How long a stop waits for the board to accept its closing list and
    /// then report idle.
    pub stop_timeout: Duration,
    pub init: JczInitParams,
    /// When true on a fiber source, also close the master oscillator while paused.
    pub mo_only_when_running: bool,
}

impl JczSessionConfig {
    pub fn new(source: JczSourceMode) -> Self {
        Self {
            inactive_port: 0,
            source,
            command_timeout: Duration::from_millis(500),
            packet_timeout: Duration::from_secs(2),
            ready_timeout: Duration::from_secs(25),
            stop_timeout: Duration::from_secs(2),
            init: JczInitParams::default(),
            mo_only_when_running: false,
        }
    }

    pub fn from_profile(
        settings: &beambench_core::galvo::GalvoProfileSettings,
    ) -> Result<Self, JczListError> {
        let list = JczListConfig::from_profile(settings, FieldPoint::CENTRE)?;
        Ok(Self {
            inactive_port: list.inactive_port,
            init: JczInitParams::from_profile(settings),
            mo_only_when_running: settings.mo_only_when_running,
            ..Self::new(list.source)
        })
    }
}

/// What the board answered when asked who it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JczIdentity {
    pub serial: [u16; 4],
    pub version: [u16; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JczRecoveryReason {
    WriteFailed,
    ReplyLost,
    NotReady,
    StopUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JczPhase {
    /// The board answered identity questions. Nothing else has been sent.
    Identified,
    /// Initialized and idle.
    Ready,
    Running,
    Paused,
    /// Something went wrong in a way that leaves the output state unknown.
    /// The laser may still be active. Reconnect to continue.
    Recovery(JczRecoveryReason),
}

#[derive(Debug, Error)]
pub enum JczError {
    #[error("writing {what} to the board failed: {source}")]
    Write {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("the board did not answer {what}: {source}")]
    Read {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("the board did not become ready for more data")]
    NotReady,
    #[error("cannot {action} while the session is {phase:?}")]
    InvalidPhase {
        action: &'static str,
        phase: JczPhase,
    },
    #[error("the job was built for a {job:?} source but this session drives a {session:?} source")]
    SourceMismatch {
        job: JczSourceMode,
        session: JczSourceMode,
    },
    #[error("the job has no list packets")]
    EmptyJob,
    #[error("{0}")]
    Rotary(String),
}

impl JczError {
    fn recovery_reason(&self) -> JczRecoveryReason {
        match self {
            Self::Read { .. } => JczRecoveryReason::ReplyLost,
            Self::NotReady => JczRecoveryReason::NotReady,
            _ => JczRecoveryReason::WriteFailed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JczProgress {
    pub phase: JczPhase,
    pub steps_done: usize,
    pub steps_total: usize,
    pub packets_sent: usize,
    pub packets_total: usize,
    /// The job that was running has finished and the outputs are off.
    pub completed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JczStopOutcome {
    /// Every stop command was answered and the board reported idle.
    Stopped,
    /// The stop commands were sent, but not all were answered or the board
    /// did not report idle. The laser may still be active: use the machine's
    /// own stop.
    OutputMayBeActive,
    /// Nothing had been started, so nothing was sent.
    NothingToStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Single(SingleCommand, u16),
    WaitReady,
    Packet(usize),
    WaitIdle,
}

#[derive(Debug)]
struct Run {
    kind: JczJobKind,
    packets: Vec<Vec<u8>>,
    stream: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    packet_count: usize,
    /// How long the delay commands in each packet hold the board.
    packet_delays: Vec<Duration>,
    steps: Vec<Step>,
    cursor: usize,
    /// When the current wait for the board began, while one is in progress.
    waiting_since: Option<Instant>,
    packets_sent: usize,
    final_position: FieldPoint,
}

/// Packets the board may still hold when it says it has no room for more.
/// Their waits are time it is rightly busy, so they extend the ready wait.
const QUEUED_PACKETS: usize = 8;

impl Run {
    fn queued_delay(&self) -> Duration {
        self.packet_delays.iter().sum()
    }

    fn extra_steps(&self) -> usize {
        self.packet_count.saturating_sub(3) * 3
    }
    fn step_count(&self) -> usize {
        self.steps.len() + self.extra_steps()
    }
    /// The first three packets precede ExecuteList. Feed every remaining
    /// packet between ExecuteList and WaitIdle without expanding the schedule.
    fn step(&self) -> Option<Step> {
        let tail = self.steps.iter().position(|s| *s == Step::WaitIdle)?;
        if self.cursor < tail {
            return self.steps.get(self.cursor).copied();
        }
        let offset = self.cursor - tail;
        if offset >= self.extra_steps() {
            return self.steps.get(self.cursor - self.extra_steps()).copied();
        }
        Some(match offset % 3 {
            0 => Step::WaitReady,
            1 => Step::Packet(3 + offset / 3),
            _ => Step::Single(SingleCommand::SetEndOfList, 0),
        })
    }
}

#[derive(Debug)]
struct AxisTurn {
    started: Instant,
    timeout: Duration,
    seen_moving: bool,
}

#[derive(Debug)]
pub struct JczSession<Io: JczUsbIo> {
    io: Io,
    config: JczSessionConfig,
    phase: JczPhase,
    identity: JczIdentity,
    position: FieldPoint,
    /// The board has been told to execute its list and has not been stopped.
    executing: bool,
    run: Option<Run>,
    /// Cumulative rotary steps in BSL direction convention.
    axis_position: i64,
    axis_initialized: bool,
    axis_turn: Option<AxisTurn>,
}

impl<Io: JczUsbIo> JczSession<Io> {
    /// Ask the board for its serial number and version. These two questions
    /// are all that is sent.
    pub fn connect(mut io: Io, config: JczSessionConfig) -> Result<Self, JczError> {
        let timeout = config.command_timeout;
        let serial = exchange(&mut io, SingleCommand::GetSerialNo, &[], timeout)?
            .expect("serial number has a reply");
        let version = exchange(&mut io, SingleCommand::GetVersion, &[], timeout)?
            .expect("version has a reply");
        Ok(Self {
            io,
            config,
            phase: JczPhase::Identified,
            identity: JczIdentity {
                serial: serial.0,
                version: version.0,
            },
            position: FieldPoint::CENTRE,
            executing: false,
            run: None,
            axis_position: 0,
            axis_initialized: false,
            axis_turn: None,
        })
    }

    pub fn phase(&self) -> JczPhase {
        self.phase
    }

    pub fn identity(&self) -> JczIdentity {
        self.identity
    }

    /// Where the mirrors were left by the last finished job.
    pub fn position(&self) -> FieldPoint {
        self.position
    }

    /// Cumulative rotary steps commanded in this session (BSL sign convention).
    pub fn axis_position(&self) -> i64 {
        self.axis_position
    }

    /// Whether an extra-axis rotary turn is currently in progress.
    pub fn is_rotary_turning(&self) -> bool {
        self.axis_turn.is_some()
    }

    pub fn inactive_port(&self) -> u16 {
        self.config.inactive_port
    }

    pub fn config(&self) -> &JczSessionConfig {
        &self.config
    }

    pub fn io(&self) -> &Io {
        &self.io
    }

    pub fn io_mut(&mut self) -> &mut Io {
        &mut self.io
    }

    pub fn into_io(self) -> Io {
        self.io
    }

    /// Reset the board, load the lens correction (or none) and set its
    /// operating modes. The source is left closed.
    pub fn initialize(&mut self, correction: Option<&JczCorrectionTable>) -> Result<(), JczError> {
        if !matches!(self.phase, JczPhase::Identified | JczPhase::Ready) {
            return Err(JczError::InvalidPhase {
                action: "initialize",
                phase: self.phase,
            });
        }
        match self.initialize_inner(correction) {
            Ok(()) => {
                self.phase = JczPhase::Ready;
                self.executing = false;
                Ok(())
            }
            Err(error) => {
                self.fail_safe(error.recovery_reason());
                Err(error)
            }
        }
    }

    fn initialize_inner(
        &mut self,
        correction: Option<&JczCorrectionTable>,
    ) -> Result<(), JczError> {
        let init = self.config.init;
        self.single(SingleCommand::Reset, &[])?;
        match correction {
            Some(table) => {
                for command in table.upload_commands() {
                    self.raw_single(&command)?;
                }
            }
            None => {
                self.raw_single(&blank_table_command())?;
            }
        }
        self.single(SingleCommand::EnableLaser, &[])?;
        self.single(SingleCommand::SetControlMode, &[init.control_mode])?;
        self.single(SingleCommand::SetLaserMode, &[init.laser_mode])?;
        self.single(SingleCommand::SetDelayMode, &[init.delay_mode])?;
        self.single(SingleCommand::SetTiming, &[init.timing_mode])?;
        self.single(SingleCommand::SetStandby, &init.standby)?;
        self.single(
            SingleCommand::SetFirstPulseKiller,
            &[init.first_pulse_killer],
        )?;
        self.single(SingleCommand::SetPwmHalfPeriod, &[init.pwm_half_period])?;
        self.single(SingleCommand::SetPwmPulseWidth, &[init.pwm_pulse_width])?;
        if self.config.source != JczSourceMode::Uv {
            self.single(SingleCommand::FiberSetMo, &[0])?;
        }
        self.single(SingleCommand::SetFpkParam2, &init.first_pulse_killer_2)?;
        self.single(SingleCommand::SetFlyRes, &init.fly_resolution)?;
        if self.config.source == JczSourceMode::Uv || self.config.inactive_port != 0 {
            // UV boards never use FiberSetMo (0x0033); ensure the output/pointer
            // port starts dark during initialization.
            self.single(SingleCommand::WritePort, &[self.config.inactive_port])?;
        }
        self.single(SingleCommand::EnableZ, &[])?;
        self.single(SingleCommand::WriteAnalogPort1, &[init.analog_port_1])?;
        self.single(SingleCommand::EnableZ, &[])?;
        Ok(())
    }

    /// Accept a job. Nothing is sent until [`Self::advance`] is called.
    pub fn start(&mut self, job: JczJob) -> Result<(), JczError> {
        if self.phase != JczPhase::Ready {
            return Err(JczError::InvalidPhase {
                action: "start a job",
                phase: self.phase,
            });
        }
        if job.source != self.config.source {
            return Err(JczError::SourceMismatch {
                job: job.source,
                session: self.config.source,
            });
        }
        let packet_count = job.packet_count();
        if packet_count == 0 {
            return Err(JczError::EmptyJob);
        }
        let steps = job_steps(job.kind, job.source, packet_count.min(3));
        let stream = if let Some(stream) = job.stream {
            let (tx, rx) = std::sync::mpsc::sync_channel(QUEUED_PACKETS);
            std::thread::Builder::new()
                .name("jcz-list".into())
                .spawn(move || {
                    // Dropping the receiver on stop also stops the encoder.
                    // Retain the final packet until the regenerated list
                    // agrees with preflight. Any mismatch disconnects the
                    // receiver and takes the normal job failure path.
                    let mut final_packet = None;
                    let mut sent = 0;
                    let result = stream.encode(false, &mut |packet| {
                        sent += 1;
                        if sent == packet_count {
                            final_packet = Some(packet);
                            true
                        } else {
                            sent < packet_count && tx.send(packet).is_ok()
                        }
                    });
                    if let Ok((words, end, _)) = result
                        && words == job.command_count
                        && end == job.final_position
                        && let Some(packet) = final_packet
                    {
                        let _ = tx.send(packet);
                    }
                })
                .map_err(|source| JczError::Write {
                    what: "list encoder",
                    source,
                })?;
            Some(rx)
        } else {
            None
        };
        self.run = Some(Run {
            kind: job.kind,
            stream,
            packet_count,
            packet_delays: Vec::with_capacity(QUEUED_PACKETS),
            packets: job.packets,
            steps,
            cursor: 0,
            waiting_since: None,
            packets_sent: 0,
            final_position: job.final_position,
        });
        self.executing = false;
        self.phase = JczPhase::Running;
        Ok(())
    }

    /// Do the next small piece of the running job: one command, one packet
    /// or one status poll. Returns at once when paused.
    pub fn advance(&mut self) -> Result<JczProgress, JczError> {
        match self.phase {
            JczPhase::Running => {}
            JczPhase::Paused => return Ok(self.progress(false)),
            phase => {
                return Err(JczError::InvalidPhase {
                    action: "advance a job",
                    phase,
                });
            }
        }
        if let Err(error) = self.advance_inner() {
            self.fail_safe(error.recovery_reason());
            return Err(error);
        }
        let finished = self
            .run
            .as_ref()
            .is_some_and(|run| run.cursor >= run.step_count());
        if finished {
            let progress = JczProgress {
                phase: JczPhase::Ready,
                completed: true,
                ..self.progress(false)
            };
            if let Some(run) = self.run.take() {
                self.position = run.final_position;
            }
            self.executing = false;
            self.phase = JczPhase::Ready;
            return Ok(progress);
        }
        Ok(self.progress(false))
    }

    fn advance_inner(&mut self) -> Result<(), JczError> {
        let timeout = self.config.command_timeout;
        let packet_timeout = self.config.packet_timeout;
        let ready_timeout = self.config.ready_timeout;
        let Some(run) = self.run.as_mut() else {
            return Ok(());
        };
        let Some(step) = run.step() else {
            return Ok(());
        };
        match step {
            Step::Single(command, argument) => {
                let argument = if command == SingleCommand::WritePort {
                    argument | self.config.inactive_port
                } else {
                    argument
                };
                exchange(&mut self.io, command, &[argument], timeout)?;
                if command == SingleCommand::ExecuteList {
                    self.executing = true;
                }
                run.cursor += 1;
            }
            Step::WaitReady => {
                let reply = exchange(&mut self.io, SingleCommand::GetVersion, &[], timeout)?
                    .expect("version has a reply");
                if reply.is_ready() {
                    run.waiting_since = None;
                    run.cursor += 1;
                } else if run.waiting_since.get_or_insert_with(Instant::now).elapsed()
                    >= ready_timeout + run.queued_delay()
                {
                    return Err(JczError::NotReady);
                }
            }
            Step::Packet(index) => {
                let streamed;
                let packet = if let Some(rx) = &run.stream {
                    streamed = match rx.recv_timeout(Duration::from_millis(5).min(packet_timeout)) {
                        Ok(packet) => {
                            run.waiting_since = None;
                            packet
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                            if run.waiting_since.get_or_insert_with(Instant::now).elapsed()
                                < packet_timeout =>
                        {
                            return Ok(());
                        }
                        Err(e) => {
                            return Err(JczError::Write {
                                what: "list encoder",
                                source: io::Error::other(e),
                            });
                        }
                    };
                    &streamed
                } else {
                    &run.packets[index]
                };
                if run.packet_delays.len() == QUEUED_PACKETS {
                    run.packet_delays.remove(0);
                }
                run.packet_delays.push(super::list::packet_delay(packet));
                self.io
                    .write(packet, packet_timeout)
                    .map_err(|source| JczError::Write {
                        what: "a list packet",
                        source,
                    })?;
                run.packets_sent += 1;
                run.cursor += 1;
            }
            Step::WaitIdle => {
                let reply = exchange(&mut self.io, SingleCommand::GetVersion, &[], timeout)?
                    .expect("version has a reply");
                if !reply.is_busy() {
                    run.cursor += 1;
                }
            }
        }
        Ok(())
    }

    fn clear_ready_wait(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.waiting_since = None;
        }
    }

    /// Read the board's 16-bit digital input port mask via `ReadPort` (`0x0025`).
    /// Allowed while initialized (`Ready`, `Running`, or `Paused`) so external
    /// interlocks and triggers can be sampled both when idle and during a job.
    pub fn read_ports(&mut self) -> Result<u16, JczError> {
        if !matches!(
            self.phase,
            JczPhase::Ready | JczPhase::Running | JczPhase::Paused
        ) {
            return Err(JczError::InvalidPhase {
                action: "read input ports",
                phase: self.phase,
            });
        }
        match self.single(SingleCommand::ReadPort, &[]) {
            Ok(Some(reply)) => Ok(reply.port_mask()),
            Ok(None) => unreachable!("ReadPort has a reply"),
            Err(error) => {
                self.fail_safe(error.recovery_reason());
                Err(error)
            }
        }
    }

    /// Write the 16-bit digital output port mask via `WritePort` (`0x0021`).
    /// Allowed only while idle (`Ready`) so it never interferes with an active
    /// marking or framing list.
    pub fn write_port(&mut self, mask: u16) -> Result<(), JczError> {
        if self.phase != JczPhase::Ready {
            return Err(JczError::InvalidPhase {
                action: "write output port",
                phase: self.phase,
            });
        }
        match self.single(SingleCommand::WritePort, &[mask]) {
            Ok(_) => Ok(()),
            Err(error) => {
                self.fail_safe(error.recovery_reason());
                Err(error)
            }
        }
    }

    /// Hold the list where it is. The source stays as it was unless
    /// `mo_only_when_running` is configured for a fiber marking job.
    pub fn pause(&mut self) -> Result<(), JczError> {
        if self.phase != JczPhase::Running {
            return Err(JczError::InvalidPhase {
                action: "pause",
                phase: self.phase,
            });
        }
        let close_mo = self.config.mo_only_when_running
            && self.config.source == JczSourceMode::Fiber
            && self
                .run
                .as_ref()
                .is_some_and(|run| run.kind == JczJobKind::Mark);
        let result = self.single(SingleCommand::StopList, &[]).and_then(|_| {
            if close_mo {
                self.single(SingleCommand::FiberSetMo, &[0])?;
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                self.clear_ready_wait();
                self.phase = JczPhase::Paused;
                Ok(())
            }
            Err(error) => {
                self.fail_safe(error.recovery_reason());
                Err(error)
            }
        }
    }

    pub fn resume(&mut self) -> Result<(), JczError> {
        if self.phase != JczPhase::Paused {
            return Err(JczError::InvalidPhase {
                action: "resume",
                phase: self.phase,
            });
        }
        let open_mo = self.config.mo_only_when_running
            && self.config.source == JczSourceMode::Fiber
            && self
                .run
                .as_ref()
                .is_some_and(|run| run.kind == JczJobKind::Mark);
        let result: Result<(), JczError> = (|| {
            if open_mo {
                self.single(SingleCommand::FiberSetMo, &[1])?;
            }
            self.single(SingleCommand::RestartList, &[])?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                // The time spent paused is not time the board kept us waiting.
                self.clear_ready_wait();
                self.phase = JczPhase::Running;
                Ok(())
            }
            Err(error) => {
                self.fail_safe(error.recovery_reason());
                Err(error)
            }
        }
    }

    /// Stop now. Every stop command is sent whether or not earlier ones were
    /// answered, ending with the source closed and the output port cleared.
    pub fn stop(&mut self) -> JczStopOutcome {
        if self.phase == JczPhase::Identified {
            // Nothing but identity questions has been sent to this board.
            return JczStopOutcome::NothingToStop;
        }
        // A session that already asked for a reconnect keeps asking for one.
        // The stop confirms the outputs are off; it does not restore trust in
        // what the board has queued or in the replies still in flight.
        let needs_reconnect = matches!(self.phase, JczPhase::Recovery(_));
        let clean = self.shut_off(true);
        self.run = None;
        self.axis_turn = None;
        self.executing = false;
        if clean {
            if !needs_reconnect {
                self.phase = JczPhase::Ready;
            }
            JczStopOutcome::Stopped
        } else {
            self.phase = JczPhase::Recovery(JczRecoveryReason::StopUnverified);
            JczStopOutcome::OutputMayBeActive
        }
    }

    /// The stop sequence. Returns whether every step was answered and, when
    /// `verify` is set, the board then reported idle.
    fn shut_off(&mut self, verify: bool) -> bool {
        let fiber = self.config.source == JczSourceMode::Fiber;
        let mut clean = self.single(SingleCommand::StopExecute, &[]).is_ok();
        if fiber {
            clean &= self.single(SingleCommand::FiberSetMo, &[0]).is_ok();
        }
        clean &= self.single(SingleCommand::ResetList, &[]).is_ok();
        // One deadline covers every wait in the stop, so a stop never takes
        // longer than `stop_timeout` to give its answer.
        let deadline = Instant::now() + self.config.stop_timeout;
        if clean {
            // Push and execute one empty list so the board finishes cleanly
            // rather than keeping a cut list or an unexecuted closing packet.
            clean = self.flush_empty_list(deadline).is_ok();
        }
        // Whatever happened above, close the source and clear the port.
        if fiber {
            clean &= self.single(SingleCommand::FiberSetMo, &[0]).is_ok();
        }
        clean &= self
            .single(SingleCommand::WritePort, &[self.config.inactive_port])
            .is_ok();
        if clean && verify {
            clean = self.wait_idle_until(deadline);
        }
        clean
    }

    fn flush_empty_list(&mut self, deadline: Instant) -> Result<(), JczError> {
        // Always ask at least once, even with the deadline already passed.
        loop {
            let reply = self
                .single(SingleCommand::GetVersion, &[])?
                .expect("version has a reply");
            if reply.is_ready() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(JczError::NotReady);
            }
        }
        self.io
            .write(&empty_packet(), self.config.packet_timeout)
            .map_err(|source| JczError::Write {
                what: "the closing list packet",
                source,
            })?;
        self.single(SingleCommand::SetEndOfList, &[0])?;
        // StopExecute and ResetList always halt execution above, so ExecuteList
        // is required here to drain the closing EndOfList packet on the board.
        self.single(SingleCommand::ExecuteList, &[])?;
        Ok(())
    }

    /// Ask the board for its status until it reports idle or the deadline
    /// passes. Each question is a full exchange with the board, so the loop
    /// needs no pause of its own.
    fn wait_idle_until(&mut self, deadline: Instant) -> bool {
        loop {
            match self.single(SingleCommand::GetVersion, &[]) {
                Ok(Some(reply)) if !reply.is_busy() => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }

    /// Something failed in a way that leaves the outputs in doubt. Send the
    /// stop sequence without trusting any reply and require a reconnect.
    fn fail_safe(&mut self, reason: JczRecoveryReason) {
        let _ = self.shut_off(false);
        self.run = None;
        self.axis_turn = None;
        self.executing = false;
        self.phase = JczPhase::Recovery(reason);
    }

    /// Start a relative rotary turn on the extra axis. Returns `Ok(false)` when
    /// `relative_steps == 0` (no command sent), or `Ok(true)` once `MoveAxisTo`
    /// has been issued. Poll [`Self::advance_rotary_turn`] until it returns
    /// `Ok(true)`, or call [`Self::stop`] at any time to abort.
    pub fn start_rotary_turn(
        &mut self,
        relative_steps: i64,
        steps_per_rotation: f64,
    ) -> Result<bool, JczError> {
        if self.phase != JczPhase::Ready {
            return Err(JczError::InvalidPhase {
                action: "turn the rotary",
                phase: self.phase,
            });
        }
        if self.axis_turn.is_some() {
            return Err(JczError::Rotary(
                "A rotary turn is already in progress.".into(),
            ));
        }
        if relative_steps == 0 {
            return Ok(false);
        }
        if !self.axis_initialized {
            self.axis_initialized = true;
            let reply = self.single(SingleCommand::GetAxisPos, &[]).ok().flatten();
            self.axis_position = initial_axis_position(reply, self.axis_position);
        }
        let target = self
            .axis_position
            .checked_add(relative_steps)
            .ok_or_else(|| {
                JczError::Rotary("The rotary would have to turn too far for the JCZ board.".into())
            })?;
        let commands =
            rotary_move_commands(target, steps_per_rotation).map_err(JczError::Rotary)?;
        for (command, args) in commands {
            if let Err(error) = self.single(command, &args) {
                self.fail_safe(error.recovery_reason());
                return Err(error);
            }
        }
        self.axis_position = target;
        let top = f64::from(crate::bsl::rotary::rotary_top(steps_per_rotation));
        let turns = relative_steps.unsigned_abs() as f64 / top / 1.5;
        self.axis_turn = Some(AxisTurn {
            started: Instant::now(),
            timeout: Duration::from_secs_f64(5.0 + turns * 3.0),
            seen_moving: false,
        });
        Ok(true)
    }

    /// Start a relative motorized Z-axis move on the JCZ extra axis. Sends
    /// `EnableZ`, `SetAxisMotionParam`, `SetAxisOriginParam`, and `MoveAxisTo`
    /// with sign-magnitude position encoding. Poll [`Self::advance_axis_move`]
    /// (or [`Self::advance_rotary_turn`]) until it returns `Ok(true)`, or call
    /// [`Self::stop`] to abort.
    pub fn start_z_move(
        &mut self,
        relative_steps: i64,
        steps_per_mm: f64,
    ) -> Result<bool, JczError> {
        if self.phase != JczPhase::Ready {
            return Err(JczError::InvalidPhase {
                action: "move the Z axis",
                phase: self.phase,
            });
        }
        if self.axis_turn.is_some() {
            return Err(JczError::Rotary(
                "An extra-axis move is already in progress.".into(),
            ));
        }
        if !(steps_per_mm.is_finite() && steps_per_mm > 0.0) {
            return Err(JczError::Rotary(
                "Invalid Z-axis steps-per-mm setting.".into(),
            ));
        }
        if relative_steps == 0 {
            return Ok(false);
        }
        if !self.axis_initialized {
            self.axis_initialized = true;
            let reply = self.single(SingleCommand::GetAxisPos, &[]).ok().flatten();
            self.axis_position = initial_axis_position(reply, self.axis_position);
        }
        let target = self
            .axis_position
            .checked_add(relative_steps)
            .ok_or_else(|| {
                JczError::Rotary("The Z axis move exceeds the JCZ controller step limit.".into())
            })?;
        let [lo, hi] = super::rotary::encode_axis_position(target).map_err(JczError::Rotary)?;
        let top = (steps_per_mm * 5.0).round().clamp(200.0, 10_000.0) as u16;
        let start = crate::bsl::rotary::rotary_start(top);
        let commands: [(SingleCommand, [u16; 5]); 4] = [
            (SingleCommand::EnableZ, [0; 5]),
            (SingleCommand::SetAxisMotionParam, [start, top, 0, 0, 0]),
            (
                SingleCommand::SetAxisOriginParam,
                [super::rotary::AXIS_ACCEL_TIME, 0, 0, 0, 0],
            ),
            (SingleCommand::MoveAxisTo, [lo, hi, 0, 0, 0]),
        ];
        for (command, args) in commands {
            if let Err(error) = self.single(command, &args) {
                self.fail_safe(error.recovery_reason());
                return Err(error);
            }
        }
        self.axis_position = target;
        let secs = relative_steps.unsigned_abs() as f64 / f64::from(top);
        self.axis_turn = Some(AxisTurn {
            started: Instant::now(),
            timeout: Duration::from_secs_f64(5.0 + secs * 3.0),
            seen_moving: false,
        });
        Ok(true)
    }

    /// Poll `STATUS_AXIS` (`0x0040`) once for an active rotary or Z-axis move.
    /// Returns `Ok(true)` once the move has finished (or none is active), and
    /// `Ok(false)` while the axis is still moving.
    pub fn advance_axis_move(&mut self) -> Result<bool, JczError> {
        self.advance_rotary_turn()
    }

    /// Poll `STATUS_AXIS` (`0x0040`) once for an active rotary turn. Returns
    /// `Ok(true)` once the turn has finished (or none is active), and
    /// `Ok(false)` while the axis is still moving.
    pub fn advance_rotary_turn(&mut self) -> Result<bool, JczError> {
        const AXIS_START_GRACE: Duration = Duration::from_millis(250);
        let Some(turn) = self.axis_turn.as_mut() else {
            return Ok(true);
        };
        let reply = match exchange(
            &mut self.io,
            SingleCommand::GetVersion,
            &[],
            self.config.command_timeout,
        ) {
            Ok(Some(reply)) => reply,
            Ok(None) => unreachable!("version has a reply"),
            Err(error) => {
                self.fail_safe(error.recovery_reason());
                return Err(error);
            }
        };
        if reply.is_axis_moving() {
            turn.seen_moving = true;
        } else if turn.seen_moving || turn.started.elapsed() >= AXIS_START_GRACE {
            self.axis_turn = None;
            return Ok(true);
        }
        if turn.started.elapsed() >= turn.timeout {
            self.axis_turn = None;
            return Err(JczError::Rotary(
                "The JCZ rotary did not finish turning within its time limit.".into(),
            ));
        }
        Ok(false)
    }

    fn progress(&self, completed: bool) -> JczProgress {
        let (steps_done, steps_total, packets_sent, packets_total) = match &self.run {
            Some(run) => (
                run.cursor.min(run.step_count()),
                run.step_count(),
                run.packets_sent,
                run.packet_count,
            ),
            None => (0, 0, 0, 0),
        };
        JczProgress {
            phase: self.phase,
            steps_done,
            steps_total,
            packets_sent,
            packets_total,
            completed,
        }
    }

    fn single(
        &mut self,
        command: SingleCommand,
        arguments: &[u16],
    ) -> Result<Option<JczReply>, JczError> {
        exchange(
            &mut self.io,
            command,
            arguments,
            self.config.command_timeout,
        )
    }

    /// Send an already encoded single command, reading its reply if it has
    /// one.
    fn raw_single(&mut self, bytes: &[u8; COMMAND_SIZE]) -> Result<(), JczError> {
        let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
        let has_reply = SingleCommand::from_opcode(opcode).is_none_or(SingleCommand::has_reply);
        self.io
            .write(bytes, self.config.command_timeout)
            .map_err(|source| JczError::Write {
                what: "a correction command",
                source,
            })?;
        if has_reply {
            self.io
                .read_reply(self.config.command_timeout)
                .map_err(|source| JczError::Read {
                    what: "a correction command",
                    source,
                })?;
        }
        Ok(())
    }
}

fn exchange<Io: JczUsbIo>(
    io: &mut Io,
    command: SingleCommand,
    arguments: &[u16],
    timeout: Duration,
) -> Result<Option<JczReply>, JczError> {
    let what = command_name(command);
    io.write(&encode_single(command, arguments), timeout)
        .map_err(|source| JczError::Write { what, source })?;
    if !command.has_reply() {
        return Ok(None);
    }
    let reply = io
        .read_reply(timeout)
        .map_err(|source| JczError::Read { what, source })?;
    Ok(Some(JczReply::parse(&reply)))
}

fn command_name(command: SingleCommand) -> &'static str {
    match command {
        SingleCommand::GetSerialNo => "the serial number request",
        SingleCommand::GetVersion => "the status request",
        SingleCommand::StopExecute => "the stop command",
        SingleCommand::FiberSetMo => "the source gate command",
        SingleCommand::WritePort => "the output port command",
        SingleCommand::ReadPort => "the input port query",
        SingleCommand::ExecuteList => "the execute command",
        SingleCommand::StopList => "the pause command",
        SingleCommand::RestartList => "the resume command",
        SingleCommand::SetAxisMotionParam => "the rotary motion parameter command",
        SingleCommand::SetAxisOriginParam => "the rotary acceleration command",
        SingleCommand::MoveAxisTo => "the rotary move command",
        SingleCommand::GetAxisPos => "the rotary position query",
        _ => "a setup command",
    }
}

/// The exchanges that make up a job, in order.
fn job_steps(kind: JczJobKind, source: JczSourceMode, packets: usize) -> Vec<Step> {
    let fiber = source == JczSourceMode::Fiber;
    let mut steps = vec![Step::Single(SingleCommand::ResetList, 0)];
    if kind == JczJobKind::Mark {
        steps.push(Step::Single(
            SingleCommand::WritePort,
            1 << PORT_BIT_MARKING,
        ));
        if fiber {
            steps.push(Step::Single(SingleCommand::FiberSetMo, 1));
        }
    }
    let mut executing = false;
    for index in 0..packets {
        steps.push(Step::WaitReady);
        steps.push(Step::Packet(index));
        steps.push(Step::Single(SingleCommand::SetEndOfList, 0));
        // The board starts running once three packets are queued, and the
        // rest are fed to it while it runs.
        if index == 2 {
            steps.push(Step::Single(SingleCommand::ExecuteList, 0));
            executing = true;
        }
    }
    if !executing {
        steps.push(Step::Single(SingleCommand::ExecuteList, 0));
    }
    steps.push(Step::WaitIdle);
    if fiber {
        steps.push(Step::Single(SingleCommand::FiberSetMo, 0));
    }
    steps.push(Step::Single(SingleCommand::WritePort, 0));
    steps.push(Step::Single(SingleCommand::GetMarkTime, 3));
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{GalvoCommand, GalvoCommandList, GalvoListParams};
    use crate::jcz::list::{JczListConfig, build_jcz_job};
    use crate::jcz::protocol::JczUnits;
    use crate::jcz::virtual_board::{VirtualLmcBoard, marking_bit_set};
    use beambench_core::galvo::GalvoTiming;

    fn list_config(source: JczSourceMode) -> JczListConfig {
        JczListConfig {
            inactive_port: 0,
            units: JczUnits {
                units_per_mm: 65_534.0 / 100.0,
            },
            source,
            pointer_port_bit: 8,
            open_mo_delay_us: 8_000,
            frame_timing: GalvoTiming::default(),
            start: FieldPoint::CENTRE,
        }
    }

    fn params() -> GalvoListParams {
        GalvoListParams {
            source_index: 0,
            power_percent: 40.0,
            mark_speed_mm_s: 1000.0,
            frequency_khz: 30.0,
            pulse_width_ns: None,
            timing: GalvoTiming::default(),
        }
    }

    fn mark_job(rows: u16, source: JczSourceMode) -> JczJob {
        let mut commands = vec![GalvoCommand::set_parameters(params())];
        for row in 0..rows {
            let y = 0x4000 + row * 16;
            commands.push(GalvoCommand::Jump(FieldPoint::new(0x4000, y)));
            commands.push(GalvoCommand::Mark(FieldPoint::new(0xC000, y)));
        }
        commands.push(GalvoCommand::End);
        build_jcz_job(&GalvoCommandList { commands }, &list_config(source)).unwrap()
    }

    fn frame_job() -> JczJob {
        build_jcz_job(
            &GalvoCommandList {
                commands: vec![
                    GalvoCommand::Pointer { on: true },
                    GalvoCommand::Jump(FieldPoint::new(0x4000, 0x4000)),
                    GalvoCommand::Jump(FieldPoint::new(0xC000, 0x4000)),
                    GalvoCommand::Jump(FieldPoint::new(0xC000, 0xC000)),
                    GalvoCommand::Pointer { on: false },
                    GalvoCommand::End,
                ],
            },
            &list_config(JczSourceMode::Fiber),
        )
        .unwrap()
    }

    fn ready_session(source: JczSourceMode) -> JczSession<VirtualLmcBoard> {
        let mut session =
            JczSession::connect(VirtualLmcBoard::new(), JczSessionConfig::new(source)).unwrap();
        session.initialize(None).unwrap();
        session
    }

    fn run_to_completion(session: &mut JczSession<VirtualLmcBoard>) -> usize {
        let mut ticks = 0;
        loop {
            ticks += 1;
            assert!(ticks < 100_000, "job did not finish");
            if session.advance().unwrap().completed {
                return ticks;
            }
        }
    }

    #[test]
    fn streamed_contours_match_every_packet_and_pass_boundary() {
        use super::super::list::{build_jcz_job_with_marks, prepare_mark_job};
        use beambench_planner::{GalvoPassMarker, GalvoWait, lower_plan_to_galvo};
        let (project, plan, settings) = crate::wobble_fixture(2, 2, 0.08);
        let mut program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
        assert_eq!(program.strokes.len(), 4);
        program.waits = vec![
            GalvoWait {
                before_stroke: 0,
                seconds: 0.1,
            },
            GalvoWait {
                before_stroke: 2,
                seconds: 1.3,
            },
        ];
        program.pass_markers = (0..4)
            .map(|i| GalvoPassMarker {
                first_stroke: i,
                pass: i as u32 + 1,
                total: 4,
                round: None,
            })
            .collect();
        let config = list_config(JczSourceMode::Fiber);
        let (list, starts) =
            crate::compile_galvo_program_with_pass_starts(&program, &settings, &Default::default())
                .unwrap();
        let (expected, boundaries) = build_jcz_job_with_marks(&list, &config, &starts).unwrap();
        let (job, actual) = prepare_mark_job(program, &settings, config).unwrap();
        assert_eq!(boundaries, actual);
        assert_eq!(job.packet_count(), expected.packets.len());
        assert_eq!(job.final_position, expected.final_position);
        assert_eq!(job.command_count, expected.command_count);
        assert!(job.packets.is_empty());
        let mut packets = Vec::new();
        job.stream
            .as_ref()
            .unwrap()
            .encode(false, &mut |p| {
                packets.push(p);
                true
            })
            .unwrap();
        assert_eq!(packets, expected.packets);
        let mut session = ready_session(job.source);
        session.start(job).unwrap();
        run_to_completion(&mut session);
        assert_eq!(session.io().packets_received(), packets.len());
        assert!(session.io().is_dark());
    }

    #[test]
    fn validates_five_hundred_passes_and_checks_the_final_destination() {
        let (project, plan, settings) = crate::wobble_fixture(10, 50, 0.005);
        let mut program =
            beambench_planner::lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
        let config = list_config(JczSourceMode::Fiber);
        let (job, _) =
            super::super::list::prepare_mark_job(program.clone(), &settings, config.clone())
                .unwrap();
        assert!(job.command_count >= 40_000_000);
        assert!(job.packets.is_empty());
        assert_eq!(
            crate::compiler::mark_counts(&program, &settings).unwrap(),
            [40_000_000]
        );
        let mut session = ready_session(job.source);
        session.start(job).unwrap();
        for _ in 0..50 {
            session.advance().unwrap();
        }
        assert!(session.io().packets_received() > 3);
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert!(session.io().is_dark());
        let last = program.strokes.last_mut().unwrap().motion.as_mut().unwrap();
        last.path.translate(45., 0.);
        assert!(
            super::super::list::prepare_mark_job(program, &settings, config)
                .unwrap_err()
                .contains("outside")
        );
    }

    #[test]
    fn connecting_sends_only_the_two_identity_questions() {
        let session = JczSession::connect(
            VirtualLmcBoard::new(),
            JczSessionConfig::new(JczSourceMode::Fiber),
        )
        .unwrap();
        assert_eq!(session.phase(), JczPhase::Identified);
        assert_eq!(session.identity().serial, session.io().serial());
        let sent = session
            .io()
            .singles()
            .iter()
            .map(|(command, _)| *command)
            .collect::<Vec<_>>();
        assert_eq!(
            sent,
            vec![SingleCommand::GetSerialNo, SingleCommand::GetVersion]
        );
        assert!(session.io().is_dark());
        assert!(!session.io().laser_enabled());
    }

    #[test]
    fn a_board_that_does_not_answer_is_not_connected() {
        let mut silent = VirtualLmcBoard::new();
        silent.lose_reply_after(0);
        assert!(matches!(
            JczSession::connect(silent, JczSessionConfig::new(JczSourceMode::Fiber)),
            Err(JczError::Read { .. })
        ));
        let mut unplugged = VirtualLmcBoard::new();
        unplugged.unplug();
        assert!(matches!(
            JczSession::connect(unplugged, JczSessionConfig::new(JczSourceMode::Fiber)),
            Err(JczError::Write { .. })
        ));
    }

    #[test]
    fn nothing_can_run_before_initialization() {
        let mut session = JczSession::connect(
            VirtualLmcBoard::new(),
            JczSessionConfig::new(JczSourceMode::Fiber),
        )
        .unwrap();
        assert!(matches!(
            session.start(mark_job(1, JczSourceMode::Fiber)),
            Err(JczError::InvalidPhase { .. })
        ));
        assert!(matches!(
            session.advance(),
            Err(JczError::InvalidPhase { .. })
        ));
        assert!(matches!(
            session.pause(),
            Err(JczError::InvalidPhase { .. })
        ));
        // Stop before anything was started sends nothing at all.
        let before = session.io().singles().len();
        assert_eq!(session.stop(), JczStopOutcome::NothingToStop);
        assert_eq!(session.io().singles().len(), before);
        assert_eq!(session.phase(), JczPhase::Identified);
    }

    #[test]
    fn initialization_leaves_the_source_closed() {
        let session = ready_session(JczSourceMode::Fiber);
        assert_eq!(session.phase(), JczPhase::Ready);
        assert!(session.io().laser_enabled());
        assert!(session.io().is_dark());
        assert_eq!(session.io().correction_enabled(), Some(false));
    }

    #[test]
    fn initialization_uploads_a_correction_table_when_given_one() {
        let table = JczCorrectionTable::from_entries(vec![[3, 0x8004]; 4225]).unwrap();
        let mut session = JczSession::connect(
            VirtualLmcBoard::new(),
            JczSessionConfig::new(JczSourceMode::Fiber),
        )
        .unwrap();
        session.initialize(Some(&table)).unwrap();
        assert_eq!(session.io().correction_enabled(), Some(true));
        assert_eq!(session.io().correction_lines(), 4225);
        assert_eq!(session.phase(), JczPhase::Ready);
    }

    #[test]
    fn stop_during_a_point_exposure_discards_the_rest_on_every_source() {
        for source in [JczSourceMode::Fiber, JczSourceMode::Co2, JczSourceMode::Uv] {
            let mut session = ready_session(source);
            session.io_mut().set_commands_per_poll(1);
            let job = build_jcz_job(
                &GalvoCommandList {
                    commands: vec![
                        GalvoCommand::set_parameters(params()),
                        GalvoCommand::Jump(FieldPoint::new(1000, 2000)),
                        GalvoCommand::MarkPoint { ticks: 120_000 },
                        GalvoCommand::End,
                    ],
                },
                &list_config(source),
            )
            .unwrap();
            session.start(job).unwrap();
            for _ in 0..32 {
                session.advance().unwrap();
                if !session.io().marks().is_empty() {
                    break;
                }
            }
            assert!(session.io().is_executing());
            assert_eq!(session.io().marks().len(), 1);
            let pulse = session.io().marks()[0];
            assert_eq!(pulse.point_ticks, Some(60_000));
            assert_eq!(pulse.mo_open, source == JczSourceMode::Fiber);
            assert!(marking_bit_set(pulse.port_bits));
            assert!(session.io().delay_units() >= 60_000);
            match source {
                JczSourceMode::Fiber => {
                    assert_eq!(pulse.current, Some(1638));
                    assert_eq!(pulse.qswitch_period, Some(667));
                }
                JczSourceMode::Co2 => {
                    assert!(pulse.mark_frequency.is_some());
                    assert_eq!(pulse.power_ratio, Some(267));
                }
                JczSourceMode::Uv => {
                    assert_eq!(pulse.mark_frequency, Some(333));
                    assert_eq!(
                        pulse.power_ratio,
                        Some(super::super::protocol::uv_power_ratio(40.0, 30.0))
                    );
                }
            }
            assert_eq!(session.stop(), JczStopOutcome::Stopped);
            assert!(session.io().is_dark());
            assert_eq!(session.io().marks().len(), 1);
        }
    }

    #[test]
    fn a_mark_job_runs_and_ends_with_everything_off() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        assert_eq!(session.phase(), JczPhase::Running);
        run_to_completion(&mut session);
        assert_eq!(session.phase(), JczPhase::Ready);
        let board = session.io();
        assert_eq!(board.marks().len(), 3);
        assert!(
            board
                .marks()
                .iter()
                .all(|mark| mark.mo_open && marking_bit_set(mark.port_bits))
        );
        assert_eq!(board.marks()[0].current, Some(0x0666));
        assert!(board.is_dark(), "source closed and port cleared at the end");
        assert_eq!(session.position(), FieldPoint::new(0xC000, 0x4020));
    }

    #[test]
    fn each_advance_does_one_exchange() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(1, JczSourceMode::Fiber)).unwrap();
        let before = session.io().singles().len() + session.io().packets_received();
        let progress = session.advance().unwrap();
        let after = session.io().singles().len() + session.io().packets_received();
        assert_eq!(after - before, 1);
        assert_eq!(progress.steps_done, 1);
        assert_eq!(progress.packets_total, 1);
        assert!(!progress.completed);
    }

    #[test]
    fn a_long_job_starts_executing_after_three_packets_and_keeps_feeding() {
        let mut session = ready_session(JczSourceMode::Fiber);
        let job = mark_job(400, JczSourceMode::Fiber);
        let packets = job.packets.len();
        assert!(packets >= 4);
        session.start(job).unwrap();
        let mut executed_after = None;
        loop {
            let progress = session.advance().unwrap();
            if executed_after.is_none()
                && session.io().single_count(SingleCommand::ExecuteList) == 1
            {
                executed_after = Some(progress.packets_sent);
            }
            if progress.completed {
                assert_eq!(progress.packets_sent, packets);
                break;
            }
        }
        assert_eq!(executed_after, Some(3));
        assert_eq!(session.io().single_count(SingleCommand::ExecuteList), 1);
        assert_eq!(session.io().marks().len(), 400);
        assert!(session.io().is_dark());
    }

    #[test]
    fn a_frame_job_never_opens_the_source_or_raises_the_marking_bit() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(frame_job()).unwrap();
        loop {
            let progress = session.advance().unwrap();
            assert!(!session.io().mo_open());
            assert!(!marking_bit_set(session.io().port_bits()));
            if progress.completed {
                break;
            }
        }
        let board = session.io();
        assert!(board.marks().is_empty());
        assert_eq!(board.jumps(), 3);
        assert!(board.is_dark());
        assert!(
            board
                .singles()
                .iter()
                .all(|(command, arguments)| *command != SingleCommand::FiberSetMo
                    || arguments[0] == 0)
        );
    }

    #[test]
    fn a_co2_job_never_touches_the_fiber_gate_after_initialization() {
        let mut session = ready_session(JczSourceMode::Co2);
        let gate_commands = session.io().single_count(SingleCommand::FiberSetMo);
        session.start(mark_job(2, JczSourceMode::Co2)).unwrap();
        run_to_completion(&mut session);
        assert_eq!(
            session.io().single_count(SingleCommand::FiberSetMo),
            gate_commands
        );
        assert_eq!(session.io().marks().len(), 2);
        assert_eq!(session.io().marks()[0].power_ratio, Some(267));
        assert!(session.io().is_dark());
    }

    #[test]
    fn a_uv_session_never_sends_fiber_mo_and_marks_with_uv_words() {
        let mut session = ready_session(JczSourceMode::Uv);
        assert_eq!(session.io().single_count(SingleCommand::FiberSetMo), 0);
        session.start(mark_job(2, JczSourceMode::Uv)).unwrap();
        run_to_completion(&mut session);
        assert_eq!(session.io().single_count(SingleCommand::FiberSetMo), 0);
        assert_eq!(session.io().marks().len(), 2);
        for mark in session.io().marks() {
            assert!(!mark.mo_open);
            assert!(marking_bit_set(mark.port_bits));
            assert_eq!(mark.current, None);
            assert_eq!(mark.qswitch_period, None);
            assert_eq!(mark.mark_frequency, Some(333));
            assert_eq!(mark.co2_fpk, Some([67, 67]));
            assert_eq!(
                mark.power_ratio,
                Some(super::super::protocol::uv_power_ratio(40.0, 30.0))
            );
        }
        assert!(session.io().is_dark());

        // Stopping a UV session also never touches FiberSetMo.
        session.io_mut().set_commands_per_poll(20);
        session.start(mark_job(50, JczSourceMode::Uv)).unwrap();
        while session.io().marks().len() == 2 {
            session.advance().unwrap();
        }
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert_eq!(session.io().single_count(SingleCommand::FiberSetMo), 0);
        assert_eq!(session.io().pending_list_commands(), 0);
        assert!(session.io().is_dark());
    }

    #[test]
    fn stopping_mid_frame_clears_red_pointer_and_runs_multi_packet_frames() {
        let mut commands = vec![GalvoCommand::Pointer { on: true }];
        for step in 0..300_u16 {
            let x = 0x4000 + (step % 16) * 0x0400;
            let y = 0x4000 + (step / 16) * 0x0400;
            commands.push(GalvoCommand::Jump(FieldPoint::new(x, y)));
        }
        commands.push(GalvoCommand::Pointer { on: false });
        commands.push(GalvoCommand::End);
        let multi_frame = build_jcz_job(
            &GalvoCommandList { commands },
            &list_config(JczSourceMode::Uv),
        )
        .unwrap();
        assert!(multi_frame.packets.len() >= 2);

        // Full multi-packet frame executes every jump without early EndOfList termination.
        let mut full = ready_session(JczSourceMode::Uv);
        full.start(multi_frame.clone()).unwrap();
        run_to_completion(&mut full);
        assert_eq!(full.io().jumps(), 300);
        assert!(full.io().marks().is_empty());
        assert_eq!(full.io().single_count(SingleCommand::FiberSetMo), 0);
        assert!(full.io().is_dark());

        // Stopping while the red pointer bit (0x0100) is raised clears WritePort to 0.
        let mut stopped = ready_session(JczSourceMode::Uv);
        stopped.io_mut().set_commands_per_poll(10);
        stopped.start(multi_frame).unwrap();
        while stopped.io().port_bits() != 0x0100 {
            stopped.advance().unwrap();
        }
        assert_eq!(stopped.io().port_bits(), 0x0100);
        assert_eq!(stopped.stop(), JczStopOutcome::Stopped);
        assert_eq!(stopped.io().port_bits(), 0);
        assert_eq!(stopped.io().pending_list_commands(), 0);
        assert!(stopped.io().is_dark());
    }

    #[test]
    fn a_job_for_the_wrong_source_is_refused() {
        let mut session = ready_session(JczSourceMode::Fiber);
        assert!(matches!(
            session.start(mark_job(1, JczSourceMode::Co2)),
            Err(JczError::SourceMismatch { .. })
        ));
        assert_eq!(session.phase(), JczPhase::Ready);
    }

    #[test]
    fn stop_is_reachable_between_every_step_and_always_ends_dark() {
        let job = mark_job(400, JczSourceMode::Fiber);
        let total = job_steps(job.kind, job.source, job.packets.len()).len();
        for stop_after in 0..total {
            let mut session = ready_session(JczSourceMode::Fiber);
            session.io_mut().set_commands_per_poll(40);
            session.start(job.clone()).unwrap();
            let mut finished = false;
            for _ in 0..stop_after {
                finished = session.advance().unwrap().completed;
                if finished {
                    break;
                }
            }
            if finished {
                break;
            }
            let marks_before = session.io().marks().len();
            assert_eq!(
                session.stop(),
                JczStopOutcome::Stopped,
                "after {stop_after}"
            );
            assert_eq!(session.phase(), JczPhase::Ready);
            assert!(session.io().is_dark(), "after {stop_after}");
            assert_eq!(
                session.io().marks().len(),
                marks_before,
                "no mark after a stop (after {stop_after} steps)"
            );
            // The closing empty packet was executed and drained.
            assert_eq!(session.io().pending_list_commands(), 0);
        }
    }

    #[test]
    fn stop_while_marking_interrupts_the_list() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_commands_per_poll(30);
        session.start(mark_job(100, JczSourceMode::Fiber)).unwrap();
        // Advance until the board is part way through the list.
        while session.io().marks().is_empty() {
            session.advance().unwrap();
        }
        assert!(session.io().is_executing());
        assert!(session.io().mo_open());
        let marks = session.io().marks().len();
        assert!(marks < 100);
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert_eq!(session.io().marks().len(), marks);
        assert!(session.io().is_dark());
        // The session can run another job afterwards.
        session.start(mark_job(1, JczSourceMode::Fiber)).unwrap();
        session.io_mut().set_commands_per_poll(usize::MAX);
        run_to_completion(&mut session);
        assert_eq!(session.io().marks().len(), marks + 1);
    }

    /// Three packets of marks with a wait of `wait_ms` after the first row.
    fn job_with_wait(wait_ms: u32) -> JczJob {
        let mut commands = vec![GalvoCommand::set_parameters(params())];
        for row in 0..300 {
            let y = 0x4000 + row * 16;
            commands.push(GalvoCommand::Jump(FieldPoint::new(0x4000, y)));
            commands.push(GalvoCommand::Mark(FieldPoint::new(0xC000, y)));
            if row == 0 && wait_ms > 0 {
                commands.push(GalvoCommand::Delay {
                    micros: wait_ms * 1000,
                });
            }
        }
        commands.push(GalvoCommand::End);
        build_jcz_job(
            &GalvoCommandList { commands },
            &list_config(JczSourceMode::Fiber),
        )
        .unwrap()
    }

    /// How long a board that stops accepting data after the first packet is
    /// waited on before the job gives up.
    fn not_ready_wait(job: JczJob) -> Duration {
        let mut config = JczSessionConfig::new(JczSourceMode::Fiber);
        config.ready_timeout = Duration::from_millis(30);
        config.stop_timeout = Duration::from_millis(30);
        let mut session = JczSession::connect(VirtualLmcBoard::new(), config).unwrap();
        session.initialize(None).unwrap();
        session.start(job).unwrap();
        while session.io().pending_list_commands() == 0 {
            session.advance().unwrap();
        }
        session.io_mut().set_never_ready(true);
        let started = Instant::now();
        loop {
            if let Err(error) = session.advance() {
                assert!(matches!(error, JczError::NotReady));
                return started.elapsed();
            }
            assert!(started.elapsed() < Duration::from_secs(5), "never gave up");
        }
    }

    #[test]
    fn a_wait_in_the_list_is_not_mistaken_for_a_board_that_stopped_answering() {
        // The board is rightly busy for the 300 ms it was told to wait.
        assert!(not_ready_wait(job_with_wait(300)) >= Duration::from_millis(330));
        assert!(not_ready_wait(job_with_wait(0)) < Duration::from_millis(300));
    }

    #[test]
    fn a_long_pause_while_the_board_is_full_does_not_fail_the_job_on_resume() {
        let mut config = JczSessionConfig::new(JczSourceMode::Fiber);
        config.ready_timeout = Duration::from_millis(30);
        let mut session = JczSession::connect(VirtualLmcBoard::new(), config).unwrap();
        session.initialize(None).unwrap();
        session.start(job_with_wait(0)).unwrap();
        while session.io().pending_list_commands() == 0 {
            session.advance().unwrap();
        }
        // The board has no room, and the user pauses for longer than the
        // time a silent board is given.
        session.io_mut().set_never_ready(true);
        session.advance().unwrap();
        session.pause().unwrap();
        std::thread::sleep(Duration::from_millis(60));
        session.resume().unwrap();
        session.advance().unwrap();
        assert_eq!(session.phase(), JczPhase::Running);
        session.io_mut().set_never_ready(false);
        run_to_completion(&mut session);
        assert_eq!(session.io().marks().len(), 300);
    }

    #[test]
    fn pause_holds_the_job_and_resume_finishes_it() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_commands_per_poll(30);
        session.start(mark_job(100, JczSourceMode::Fiber)).unwrap();
        while session.io().marks().is_empty() {
            session.advance().unwrap();
        }
        session.pause().unwrap();
        assert_eq!(session.phase(), JczPhase::Paused);
        assert!(session.io().is_paused());
        let marks = session.io().marks().len();
        let exchanges = session.io().singles().len();
        for _ in 0..20 {
            let progress = session.advance().unwrap();
            assert_eq!(progress.phase, JczPhase::Paused);
        }
        assert_eq!(session.io().marks().len(), marks);
        assert_eq!(
            session.io().singles().len(),
            exchanges,
            "nothing is sent while paused"
        );
        assert!(matches!(
            session.pause(),
            Err(JczError::InvalidPhase { .. })
        ));
        session.resume().unwrap();
        run_to_completion(&mut session);
        assert_eq!(session.io().marks().len(), 100);
        assert!(session.io().is_dark());
    }

    #[test]
    fn stop_while_paused_ends_dark() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_commands_per_poll(30);
        session.start(mark_job(100, JczSourceMode::Fiber)).unwrap();
        while session.io().marks().is_empty() {
            session.advance().unwrap();
        }
        session.pause().unwrap();
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert!(session.io().is_dark());
        assert_eq!(session.phase(), JczPhase::Ready);
    }

    #[test]
    fn a_lost_reply_is_not_retried_and_leads_to_recovery() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        // Lose the reply to the source gate command, the third step.
        session.advance().unwrap();
        session.advance().unwrap();
        session.io_mut().lose_reply_after(0);
        let opens_before = session
            .io()
            .singles()
            .iter()
            .filter(|(command, arguments)| {
                *command == SingleCommand::FiberSetMo && arguments[0] == 1
            })
            .count();
        assert!(matches!(session.advance(), Err(JczError::Read { .. })));
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::ReplyLost)
        );
        let opens_after = session
            .io()
            .singles()
            .iter()
            .filter(|(command, arguments)| {
                *command == SingleCommand::FiberSetMo && arguments[0] == 1
            })
            .count();
        assert_eq!(
            opens_after,
            opens_before + 1,
            "the open command is sent once"
        );
        // The fail-safe closed the source that the lost-reply command opened.
        assert!(session.io().is_dark());
        assert!(session.io().marks().is_empty());
        // Recovery refuses everything until a reconnect.
        assert!(matches!(
            session.start(mark_job(1, JczSourceMode::Fiber)),
            Err(JczError::InvalidPhase { .. })
        ));
        assert!(matches!(
            session.advance(),
            Err(JczError::InvalidPhase { .. })
        ));
        assert!(matches!(
            session.initialize(None),
            Err(JczError::InvalidPhase { .. })
        ));
    }

    #[test]
    fn a_failed_packet_write_is_not_retried_and_leads_to_recovery() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        // Reset, port, gate, wait ready: the next write is the packet.
        for _ in 0..4 {
            session.advance().unwrap();
        }
        session.io_mut().fail_write_after(0);
        assert!(matches!(session.advance(), Err(JczError::Write { .. })));
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::WriteFailed)
        );
        // Only the fail-safe's closing packet reached the board; the job's
        // own packet was never sent a second time.
        assert_eq!(session.io().packets_received(), 1);
        assert!(session.io().marks().is_empty());
        assert!(session.io().is_dark());
    }

    #[test]
    fn stop_still_closes_the_source_when_replies_fail() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_commands_per_poll(30);
        session.start(mark_job(100, JczSourceMode::Fiber)).unwrap();
        while session.io().marks().is_empty() {
            session.advance().unwrap();
        }
        // The reply to the stop command itself is lost.
        session.io_mut().lose_reply_after(0);
        assert_eq!(session.stop(), JczStopOutcome::OutputMayBeActive);
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::StopUnverified)
        );
        // Even so, the gate was closed and the port cleared.
        assert!(!session.io().mo_open());
        assert_eq!(session.io().port_bits(), 0);
        assert!(!session.io().is_executing());
    }

    #[test]
    fn stop_with_the_cable_pulled_reports_doubt_without_hanging() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        for _ in 0..3 {
            session.advance().unwrap();
        }
        session.io_mut().unplug();
        assert_eq!(session.stop(), JczStopOutcome::OutputMayBeActive);
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::StopUnverified)
        );
    }

    #[test]
    fn a_session_that_needs_a_reconnect_still_needs_one_after_a_confirmed_stop() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_commands_per_poll(30);
        session.start(mark_job(100, JczSourceMode::Fiber)).unwrap();
        while session.io().marks().is_empty() {
            session.advance().unwrap();
        }
        // One reply is lost mid-job. The session can no longer trust what
        // the board has queued, so it asks for a reconnect.
        session.io_mut().lose_reply_after(0);
        let mut failed = false;
        for _ in 0..10 {
            if session.advance().is_err() {
                failed = true;
                break;
            }
        }
        assert!(failed);
        let needs_reconnect = session.phase();
        assert!(matches!(needs_reconnect, JczPhase::Recovery(_)));

        // The board answers again, so the stop itself is confirmed.
        assert_eq!(session.stop(), JczStopOutcome::Stopped);

        assert!(session.io().is_dark());
        assert_eq!(session.phase(), needs_reconnect);
        assert!(matches!(
            session.start(mark_job(1, JczSourceMode::Fiber)),
            Err(JczError::InvalidPhase { .. })
        ));
    }

    #[test]
    fn a_board_is_given_time_rather_than_a_number_of_polls_to_accept_more_data() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        session.io_mut().set_never_ready(true);
        // However fast the caller polls, the wait is the same length.
        for _ in 0..5_000 {
            session.advance().unwrap();
        }
        assert_eq!(session.phase(), JczPhase::Running);
    }

    #[test]
    fn a_board_that_never_accepts_more_data_is_given_up_on_after_the_wait() {
        let mut config = JczSessionConfig::new(JczSourceMode::Fiber);
        config.ready_timeout = Duration::from_millis(30);
        // Shutting the outputs off afterwards waits on the same board.
        config.stop_timeout = Duration::from_millis(30);
        let mut session = JczSession::connect(VirtualLmcBoard::new(), config).unwrap();
        session.initialize(None).unwrap();
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        session.io_mut().set_never_ready(true);
        let started = std::time::Instant::now();
        let error = loop {
            if let Err(error) = session.advance() {
                break error;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "never gave up");
        };
        assert!(matches!(error, JczError::NotReady));
        assert!(started.elapsed() >= Duration::from_millis(30));
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::NotReady)
        );
        assert!(!session.io().mo_open());
        assert_eq!(session.io().port_bits(), 0);
        assert!(session.io().marks().is_empty());
    }

    #[test]
    fn stop_waits_for_a_board_that_is_slow_to_go_idle() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        for _ in 0..3 {
            session.advance().unwrap();
        }
        // Far more status reads than a fixed poll count allowed.
        session.io_mut().stay_busy_for(2_000);

        assert_eq!(session.stop(), JczStopOutcome::Stopped);

        assert_eq!(session.phase(), JczPhase::Ready);
        assert!(session.io().is_dark());
    }

    #[test]
    fn stop_reports_doubt_when_the_board_stays_busy_past_the_wait() {
        let mut config = JczSessionConfig::new(JczSourceMode::Fiber);
        config.stop_timeout = Duration::from_millis(30);
        let mut session = JczSession::connect(VirtualLmcBoard::new(), config).unwrap();
        session.initialize(None).unwrap();
        session.start(mark_job(3, JczSourceMode::Fiber)).unwrap();
        for _ in 0..3 {
            session.advance().unwrap();
        }
        session.io_mut().set_stuck_busy(true);
        let started = std::time::Instant::now();

        assert_eq!(session.stop(), JczStopOutcome::OutputMayBeActive);

        assert!(started.elapsed() >= Duration::from_millis(30));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::StopUnverified)
        );
        assert!(!session.io().mo_open());
        assert_eq!(session.io().port_bits(), 0);
    }

    #[test]
    fn stop_when_idle_is_harmless() {
        let mut session = ready_session(JczSourceMode::Fiber);
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert_eq!(session.phase(), JczPhase::Ready);
        assert!(session.io().is_dark());
        session.start(mark_job(1, JczSourceMode::Fiber)).unwrap();
        run_to_completion(&mut session);
        assert_eq!(session.io().marks().len(), 1);
    }

    #[test]
    fn a_failed_initialization_leads_to_recovery() {
        let mut session = JczSession::connect(
            VirtualLmcBoard::new(),
            JczSessionConfig::new(JczSourceMode::Fiber),
        )
        .unwrap();
        session.io_mut().lose_reply_after(4);
        assert!(session.initialize(None).is_err());
        assert!(matches!(session.phase(), JczPhase::Recovery(_)));
        assert!(session.io().is_dark());
    }

    #[test]
    fn rotary_turn_sends_axis_commands_negates_wire_position_and_polls_status_axis() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_axis_busy_polls(3);

        assert!(session.start_rotary_turn(-320, 3200.0).unwrap());
        assert!(session.is_rotary_turning());
        assert_eq!(session.axis_position(), -320);
        // Negated on wire to match BSL direction convention.
        assert_eq!(session.io().axis_position(), 320);
        assert_eq!(session.io().axis_motion_param(), Some((300, 1422)));
        assert_eq!(session.io().axis_accel(), Some(100));

        // 3 polls with STATUS_AXIS set, then 4th clears it.
        assert!(!session.advance_rotary_turn().unwrap());
        assert!(!session.advance_rotary_turn().unwrap());
        assert!(!session.advance_rotary_turn().unwrap());
        assert!(session.advance_rotary_turn().unwrap());
        assert!(!session.is_rotary_turning());
    }

    #[test]
    fn multi_strip_rotary_job_returns_to_origin_on_clean_completion() {
        use crate::rotary::{GalvoRotaryConfig, split_galvo_program, total_turn};
        use beambench_common::geometry::Point2D;
        use beambench_core::galvo::GalvoProfileSettings;
        use beambench_planner::{GalvoMarkParams, GalvoProgram, GalvoStroke, GalvoStrokeKind};

        let settings = GalvoProfileSettings {
            field_width_mm: 100.0,
            field_height_mm: 100.0,
            sources: vec![Default::default()],
            ..Default::default()
        };
        let program = GalvoProgram {
            params: vec![GalvoMarkParams {
                source_index: 0,
                power_percent: 40.0,
                speed_mm_min: 60_000.0,
                frequency_khz: 30.0,
                pulse_width_ns: None,
                timing: GalvoTiming::default(),
            }],
            strokes: vec![GalvoStroke {
                kind: GalvoStrokeKind::Mark { params_index: 0 },
                z_offset_mm: 0.0,
                focus_drop_mm: 0.0,
                points: vec![Point2D::new(50.0, 20.0), Point2D::new(50.0, 45.0)],
                motion: None,
            }],
            ..Default::default()
        };
        let rotary_cfg = GalvoRotaryConfig {
            field_width_mm: 100.0,
            field_height_mm: 100.0,
            strip_width_mm: 10.0,
            overlap_mm: 0.0,
            run_whole_shapes: false,
            max_shape_size_mm: 0.0,
            front_to_back: false,
            steps_per_rotation: 3200.0,
            surface_per_rotation_mm: 100.0,
            is_roller: false,
            reverse: false,
        };
        let strips = split_galvo_program(&program, &rotary_cfg);
        assert_eq!(strips.len(), 3);

        let mut session = ready_session(JczSourceMode::Fiber);
        let cfg = list_config(JczSourceMode::Fiber);
        let mut turned = 0_i64;
        for strip in &strips {
            if strip.turn != 0 {
                session.start_rotary_turn(strip.turn, 3200.0).unwrap();
                while !session.advance_rotary_turn().unwrap() {}
                turned += strip.turn;
            }
            let list = crate::compile_galvo_program(&strip.program, &settings, &Default::default())
                .unwrap();
            let job = build_jcz_job(&list, &cfg).unwrap();
            session.start(job).unwrap();
            run_to_completion(&mut session);
        }
        // Clean completion: return rotary to origin (-total_turn).
        assert_eq!(turned, total_turn(&strips));
        session.start_rotary_turn(-turned, 3200.0).unwrap();
        while !session.advance_rotary_turn().unwrap() {}

        assert_eq!(session.axis_position(), 0);
        assert_eq!(session.io().axis_position(), 0);
        assert_eq!(session.io().axis_moves(), &[320, 640, 0]);
        assert_eq!(session.io().marks().len(), 3);
        assert!(session.io().is_dark());
    }

    #[test]
    fn mid_strip_stop_halts_laser_and_skips_remaining_rotary_turns() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_commands_per_poll(2);
        session.start(mark_job(4, JczSourceMode::Fiber)).unwrap();
        // Advance into the middle of strip 0.
        for _ in 0..8 {
            session.advance().unwrap();
        }
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert_eq!(session.phase(), JczPhase::Ready);
        assert!(session.io().is_dark());
        assert_eq!(session.io().single_count(SingleCommand::StopExecute), 1);
        assert!(session.io().axis_moves().is_empty());
    }

    #[test]
    fn mid_turn_stop_aborts_axis_wait_and_sends_stop_execute() {
        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_axis_busy_polls(100);
        assert!(session.start_rotary_turn(-320, 3200.0).unwrap());
        assert!(!session.advance_rotary_turn().unwrap());

        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert!(!session.is_rotary_turning());
        assert_eq!(session.phase(), JczPhase::Ready);
        assert!(session.io().is_dark());
        assert_eq!(session.io().single_count(SingleCommand::StopExecute), 1);
    }

    #[test]
    fn from_profile_preserves_golden_init_defaults_and_applies_standby_fpk_and_mo_policy() {
        use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};

        let default_settings = GalvoProfileSettings {
            sources: vec![GalvoSource::default()],
            ..GalvoProfileSettings::default()
        };
        let default_cfg = JczSessionConfig::from_profile(&default_settings).unwrap();
        assert_eq!(default_cfg, JczSessionConfig::new(JczSourceMode::Fiber));

        let custom_settings = GalvoProfileSettings {
            sources: vec![GalvoSource::default()],
            standby_frequency_khz: Some(10.0),
            standby_pulse_width_us: Some(1.5),
            first_pulse_killer_us: Some(150),
            mo_only_when_running: true,
            ..GalvoProfileSettings::default()
        };
        let custom_cfg = JczSessionConfig::from_profile(&custom_settings).unwrap();
        assert_eq!(custom_cfg.init.standby, [1000, 15]);
        assert_eq!(custom_cfg.init.first_pulse_killer, 150);
        assert!(custom_cfg.mo_only_when_running);

        let mut session = JczSession::connect(VirtualLmcBoard::new(), custom_cfg).unwrap();
        session.initialize(None).unwrap();
        assert!(session.io().singles().iter().any(|(cmd, args)| {
            *cmd == SingleCommand::SetStandby && args[0] == 1000 && args[1] == 15
        }));
        assert!(
            session.io().singles().iter().any(|(cmd, args)| {
                *cmd == SingleCommand::SetFirstPulseKiller && args[0] == 150
            })
        );

        // When mo_only_when_running is enabled on a Fiber marking job, pause closes MO and resume reopens it.
        session.io_mut().set_commands_per_poll(2);
        session.start(mark_job(4, JczSourceMode::Fiber)).unwrap();
        for _ in 0..3 {
            session.advance().unwrap();
        }
        assert!(session.io().mo_open());
        session.pause().unwrap();
        assert!(!session.io().mo_open());
        session.resume().unwrap();
        assert!(session.io().mo_open());
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
        assert!(session.io().is_dark());

        // Framing jobs never open MO on resume even when mo_only_when_running is enabled.
        session.start(frame_job()).unwrap();
        session.advance().unwrap();
        session.pause().unwrap();
        assert!(!session.io().mo_open());
        session.resume().unwrap();
        assert!(!session.io().mo_open());
        assert_eq!(session.stop(), JczStopOutcome::Stopped);
    }

    #[test]
    fn read_ports_and_write_port_enforce_phase_and_reflect_board_io() {
        let mut uninitialized = JczSession::connect(
            VirtualLmcBoard::new(),
            JczSessionConfig::new(JczSourceMode::Fiber),
        )
        .unwrap();
        assert!(matches!(
            uninitialized.read_ports(),
            Err(JczError::InvalidPhase {
                phase: JczPhase::Identified,
                ..
            })
        ));
        assert!(matches!(
            uninitialized.write_port(0x0002),
            Err(JczError::InvalidPhase {
                phase: JczPhase::Identified,
                ..
            })
        ));

        let mut session = ready_session(JczSourceMode::Fiber);
        session.io_mut().set_input_port_bits(0x0014);
        assert_eq!(session.read_ports().unwrap(), 0x0014);
        session.write_port(0x0008).unwrap();
        assert_eq!(session.io().port_bits(), 0x0008);
        session.write_port(0).unwrap();
        assert_eq!(session.io().port_bits(), 0);

        // During a running job, read_ports is allowed (for door/stop monitoring)
        // while write_port is refused so output bits cannot disturb marking.
        session.io_mut().set_commands_per_poll(2);
        session.start(mark_job(4, JczSourceMode::Fiber)).unwrap();
        session.io_mut().set_input_bit(5, true);
        assert_eq!(session.read_ports().unwrap(), 0x0034);
        assert!(matches!(
            session.write_port(0x0002),
            Err(JczError::InvalidPhase {
                phase: JczPhase::Running,
                ..
            })
        ));
        assert_eq!(session.stop(), JczStopOutcome::Stopped);

        // Lost reply during read_ports enters fail-safe Recovery.
        session.io_mut().lose_reply_after(0);
        assert!(session.read_ports().is_err());
        assert_eq!(
            session.phase(),
            JczPhase::Recovery(JczRecoveryReason::ReplyLost)
        );
    }
}
