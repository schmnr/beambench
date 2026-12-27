//! Streaming engine with bounded send window.
//! Respects GRBL's 128-byte RX buffer by tracking bytes in flight.

use crate::error::StreamerError;
use crate::progress::ProgressTracker;
use beambench_common::console::{ConsoleDirection, ConsoleEntry};
use beambench_core::TransferMode;
use beambench_grbl::modal::{LineEnd, ModalTracker};
use beambench_grbl::parser::GrblResponse;
use beambench_grbl::{GcodeSpool, GrblSession};
use chrono::Utc;
use std::collections::VecDeque;
use std::time::Duration;
use tracing::{debug, warn};

/// Usable GRBL RX buffer in bytes. The firmware buffer is 128, but its ring
/// implementation keeps one byte unusable — planning against the full 128
/// overflows by one byte when the window is exactly full, silently dropping
/// a character, corrupting a line, and deadlocking the ack accounting
/// (field report: ACMER S1 stalling after the first window of short lines).
/// Every major GRBL sender plans against 127.
const GRBL_RX_BUFFER_SIZE: usize = 127;

/// True for the line an Ortur prints when its built-in motion sensor ends a
/// job ("Detect movement, terminate laser engraving!"). The laser resets
/// itself right after, so the job cannot continue.
fn is_motion_sensor_stop(line: &str) -> bool {
    line.to_ascii_lowercase().contains("detect movement")
}

fn normalized_block(command: &str) -> String {
    let mut block = String::new();
    let mut in_paren = false;
    for ch in command.chars() {
        match ch {
            ';' if !in_paren => break,
            '(' => in_paren = true,
            ')' => in_paren = false,
            ch if !in_paren && !ch.is_whitespace() => block.push(ch.to_ascii_uppercase()),
            _ => {}
        }
    }
    block
}

/// True when the normalized block contains a coolant word (M7, M8 or M9,
/// any zero padding), alone or combined with other words.
fn is_air_assist_command(block: &str) -> bool {
    for (index, letter) in block.char_indices() {
        if !letter.is_ascii_alphabetic() {
            continue;
        }
        let start = index + 1;
        let end = block[start..]
            .find(|ch: char| ch.is_ascii_alphabetic())
            .map_or(block.len(), |offset| start + offset);
        if letter == 'M'
            && matches!(block[start..end].parse::<f64>(), Ok(code) if code == 7.0 || code == 8.0 || code == 9.0)
        {
            return true;
        }
    }
    false
}

/// Drain earlier commands before a Nano job boundary or setup change.
/// Wait for acceptance before allowing subsequent motion or power.
fn requires_separate_ack(command: &str) -> bool {
    let block = normalized_block(command);
    matches!(block.as_str(), "T0M6" | "T1M6" | "M98" | "M99")
        || block.starts_with("$NANO/WORK/MODE=")
        || block.starts_with("$NANO/LASER/TYPE=")
        || is_air_assist_command(&block)
}

const MAX_CONSOLE_ENTRIES: usize = 1_000;

enum Commands {
    Memory(Vec<String>),
    Spool(GcodeSpool),
}
impl Commands {
    fn len(&self) -> usize {
        match self {
            Self::Memory(lines) => lines.len(),
            Self::Spool(spool) => spool.len(),
        }
    }
    fn next(&mut self, index: usize) -> Result<String, StreamerError> {
        match self {
            Self::Memory(lines) => Ok(lines[index].clone()),
            Self::Spool(spool) => spool.next_line()?.ok_or_else(|| {
                StreamerError::JobFailed(
                    "G-code spool ended before the validated command count".into(),
                )
            }),
        }
    }
}

/// A line that has gone out to the controller, with where it leaves the head.
#[derive(Debug, Clone)]
pub(crate) struct SentLine {
    pub(crate) text: String,
    pub(crate) end: Option<LineEnd>,
    /// The laser may be burning with the head at rest after this line.
    pub(crate) holds_beam_on: bool,
}

/// Streaming engine that manages the flow of G-code commands to GRBL.
pub struct StreamingEngine {
    commands: Commands,
    next_index: usize,
    bytes_in_flight: usize,
    sent_commands: VecDeque<SentLine>,
    /// Lines the controller lost, waiting to be sent again before new ones.
    resend_queue: VecDeque<SentLine>,
    modal: ModalTracker,
    last_acknowledged_end: Option<LineEnd>,
    last_acknowledged_holds_beam_on: bool,
    pending_command: Option<String>,
    paused: bool,
    cancelled: bool,
    failed: bool,
    transfer_mode: TransferMode,
    error_message: Option<String>,
    console_log: VecDeque<ConsoleEntry>,
    pause_position: Option<(f64, f64)>,
}

impl StreamingEngine {
    /// Reject unsendable lines before any machine output occurs.
    pub fn validate_commands(commands: &[String]) -> Result<(), StreamerError> {
        for (index, command) in commands.iter().enumerate() {
            if command.len() >= GRBL_RX_BUFFER_SIZE || command.contains(['\r', '\n']) {
                return Err(StreamerError::JobFailed(format!(
                    "G-code line {} cannot fit the GRBL receive buffer. Each line must be at most {} bytes and contain no embedded newline.",
                    index + 1,
                    GRBL_RX_BUFFER_SIZE - 1
                )));
            }
        }
        Ok(())
    }

    pub fn new(commands: Vec<String>) -> Self {
        Self::new_with_transfer_mode(commands, TransferMode::Buffered)
    }

    pub fn new_with_transfer_mode(commands: Vec<String>, transfer_mode: TransferMode) -> Self {
        Self::from_commands(Commands::Memory(commands), transfer_mode)
    }

    pub fn from_spool(spool: GcodeSpool, transfer_mode: TransferMode) -> Self {
        Self::from_commands(Commands::Spool(spool), transfer_mode)
    }

    fn from_commands(commands: Commands, transfer_mode: TransferMode) -> Self {
        Self {
            commands,
            next_index: 0,
            bytes_in_flight: 0,
            sent_commands: VecDeque::new(),
            resend_queue: VecDeque::new(),
            modal: ModalTracker::new(),
            last_acknowledged_end: None,
            last_acknowledged_holds_beam_on: false,
            pending_command: None,
            paused: false,
            cancelled: false,
            failed: false,
            transfer_mode,
            error_message: None,
            console_log: VecDeque::new(),
            pause_position: None,
        }
    }

    pub(crate) fn depth_pass_at(&self, line: usize) -> Option<beambench_common::DepthPassProgress> {
        match &self.commands {
            Commands::Spool(spool) => spool.depth_pass_at(line),
            Commands::Memory(_) => None,
        }
    }

    pub fn total_commands(&self) -> usize {
        self.commands.len()
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn is_failed(&self) -> bool {
        self.failed
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    pub fn fail(&mut self, message: impl Into<String>, progress: &mut ProgressTracker) {
        let message = message.into();
        self.failed = true;
        self.error_message = Some(message.clone());
        progress.set_failed(message);
    }

    pub fn bytes_in_flight(&self) -> usize {
        self.bytes_in_flight
    }

    /// G4 blocks its acknowledgement while the controller may report Idle.
    /// Read the oldest pending block, including compact/custom G-code forms.
    pub(crate) fn pending_dwell_duration(&self) -> Option<Duration> {
        if self.sent_commands.is_empty() {
            return None;
        }
        let command = &self.sent_commands.front()?.text;
        let mut block = String::new();
        let mut comment = false;
        for byte in command.bytes() {
            match byte {
                b'(' => comment = true,
                b')' => comment = false,
                b';' if !comment => break,
                byte if !comment && !byte.is_ascii_whitespace() => {
                    block.push(byte.to_ascii_uppercase() as char);
                }
                _ => {}
            }
        }
        let mut dwell = false;
        let mut seconds = None;
        for (index, letter) in block
            .char_indices()
            .filter(|(_, ch)| ch.is_ascii_alphabetic())
        {
            let value = block[index + 1..]
                .split(|ch: char| ch.is_ascii_alphabetic())
                .next()?;
            match letter {
                'G' if value.parse::<f64>().ok() == Some(4.0) => dwell = true,
                'P' => seconds = value.parse::<f64>().ok(),
                _ => {}
            }
        }
        dwell
            .then_some(seconds)
            .flatten()
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
    }

    /// A homing cycle (`$H`) from custom job G-code is still unacknowledged.
    /// Some firmware answers no status query until homing finishes.
    pub(crate) fn homing_in_flight(&self) -> bool {
        self.sent_commands.iter().any(|line| {
            line.text
                .trim_start()
                .to_ascii_uppercase()
                .starts_with("$H")
        })
    }

    /// Check if all commands have been sent.
    pub fn all_sent(&self) -> bool {
        self.next_index >= self.commands.len() && self.resend_queue.is_empty()
    }

    /// Lines sent but not yet acknowledged, oldest first, then lines queued to
    /// be sent again.
    pub(crate) fn unacknowledged(&self) -> impl Iterator<Item = &SentLine> {
        self.sent_commands.iter().chain(self.resend_queue.iter())
    }

    /// Where the head was left by the line whose `ok` arrived last.
    pub fn last_acknowledged_end(&self) -> Option<LineEnd> {
        self.last_acknowledged_end
    }

    /// True when the line whose `ok` arrived last may have left the laser
    /// burning with the head at rest.
    pub(crate) fn last_acknowledged_holds_beam_on(&self) -> bool {
        self.last_acknowledged_holds_beam_on
    }

    /// 1-based number of the oldest line not yet acknowledged.
    pub fn first_pending_line_number(&self) -> usize {
        self.next_index - self.sent_commands.len() - self.resend_queue.len() + 1
    }

    /// Put every unacknowledged line back in front of the resend queue so the
    /// next `send_tick` sends it again. Returns how many lines were moved.
    pub fn requeue_unacknowledged(&mut self, progress: &mut ProgressTracker) -> usize {
        let count = self.sent_commands.len();
        while let Some(line) = self.sent_commands.pop_back() {
            self.resend_queue.push_front(line);
        }
        self.bytes_in_flight = 0;
        progress.retract_sent(count);
        progress.set_buffer_fill(0);
        count
    }

    /// Check if all commands have been acknowledged.
    pub fn all_acknowledged(&self) -> bool {
        self.all_sent() && self.sent_commands.is_empty()
    }

    /// Send as many commands as fit within the GRBL RX buffer.
    pub fn send_tick(
        &mut self,
        session: &mut GrblSession,
        progress: &mut ProgressTracker,
    ) -> Result<usize, StreamerError> {
        if self.paused || self.cancelled || self.failed {
            return Ok(0);
        }
        // Keep the boundary across ticks, including when replaying a line.
        if self
            .sent_commands
            .back()
            .is_some_and(|line| requires_separate_ack(&line.text))
        {
            return Ok(0);
        }

        let mut sent_count = 0;
        let window = GRBL_RX_BUFFER_SIZE - session.shared_line_reserve();

        loop {
            let from_resend = !self.resend_queue.is_empty();
            if !from_resend && self.next_index >= self.commands.len() {
                break;
            }
            if self.transfer_mode == TransferMode::Synchronous && self.bytes_in_flight > 0 {
                break;
            }
            if !from_resend && self.pending_command.is_none() {
                match self.commands.next(self.next_index) {
                    Ok(command) => self.pending_command = Some(command),
                    Err(error) => {
                        self.fail(error.to_string(), progress);
                        return Err(error);
                    }
                }
            }
            let cmd = match self.resend_queue.front() {
                Some(line) => line.text.as_str(),
                None => self.pending_command.as_deref().unwrap(),
            };
            let cmd_size = cmd.len() + 1; // +1 for \n
            let wait_for_ack = requires_separate_ack(cmd);
            if wait_for_ack && self.bytes_in_flight > 0 {
                break;
            }

            if cmd_size > GRBL_RX_BUFFER_SIZE || cmd.contains(['\r', '\n']) {
                let message = format!(
                    "G-code line {} exceeds the GRBL line limit",
                    self.next_index + 1
                );
                self.fail(message.clone(), progress);
                return Err(StreamerError::JobFailed(message));
            }

            // A line longer than the window still goes out on its own.
            if self.bytes_in_flight > 0 && self.bytes_in_flight + cmd_size > window {
                break;
            }

            session.send_command(cmd)?;
            self.bytes_in_flight += cmd_size;
            let line = match self.resend_queue.pop_front() {
                Some(line) => line,
                None => {
                    let text = self.pending_command.take().unwrap();
                    let end = self.modal.apply(&text);
                    self.next_index += 1;
                    SentLine {
                        text,
                        end,
                        holds_beam_on: self.modal.holds_beam_on(),
                    }
                }
            };
            progress.record_sent();
            sent_count += 1;

            // Log sent command
            self.log(ConsoleEntry {
                timestamp: Utc::now(),
                direction: ConsoleDirection::Sent,
                content: line.text.clone(),
            });
            self.sent_commands.push_back(line);

            debug!(
                cmd_index = self.next_index - 1,
                bytes_in_flight = self.bytes_in_flight,
                "Sent command"
            );
            if wait_for_ack {
                break;
            }
        }

        progress.set_buffer_fill(self.bytes_in_flight);
        Ok(sent_count)
    }

    /// Handle a response from GRBL.
    pub fn handle_response(
        &mut self,
        response: &GrblResponse,
        progress: &mut ProgressTracker,
    ) -> Result<(), StreamerError> {
        // Log received response
        self.log(ConsoleEntry {
            timestamp: Utc::now(),
            direction: ConsoleDirection::Received,
            content: format!("{:?}", response),
        });

        // A later acknowledgement or error must not overwrite the first
        // failure or change the command accounting retained for diagnostics.
        if self.failed {
            return Ok(());
        }

        match response {
            GrblResponse::Ok => {
                if let Some(line) = self.sent_commands.pop_front() {
                    self.bytes_in_flight = self.bytes_in_flight.saturating_sub(line.text.len() + 1);
                    self.last_acknowledged_end = line.end;
                    self.last_acknowledged_holds_beam_on = line.holds_beam_on;
                    progress.record_acknowledged();
                    progress.set_buffer_fill(self.bytes_in_flight);
                } else {
                    warn!("Received ok but no commands in flight");
                }
            }
            GrblResponse::Error(code) => {
                let msg = beambench_grbl::parser::error_message(*code);
                let mut message = format!("GRBL error {code}: {msg}");
                if let Some(line) = self.sent_commands.front() {
                    let command = &line.text;
                    message.push_str(&format!(
                        " at G-code line {}: {command}",
                        self.first_pending_line_number()
                    ));
                    if *code == 20 && is_air_assist_command(&normalized_block(command)) {
                        message.push_str(
                            ". The controller rejected an air-assist command. Check the machine profile's air-assist commands and custom G-code against the controller documentation before running again.",
                        );
                    }
                }
                self.fail(message.clone(), progress);
                return Err(StreamerError::JobFailed(message));
            }
            GrblResponse::Alarm(code) => {
                self.fail(format!("GRBL alarm {code}"), progress);
                return Err(StreamerError::AlarmDuringJob(*code));
            }
            GrblResponse::ErrorText(text) => {
                let mut message = format!("GRBL error: {text}");
                if let Some(line) = self.sent_commands.front() {
                    let command = &line.text;
                    message.push_str(&format!(
                        " at G-code line {}: {command}",
                        self.first_pending_line_number()
                    ));
                }
                self.fail(message.clone(), progress);
                return Err(StreamerError::JobFailed(message));
            }
            GrblResponse::AlarmText(text) => {
                let message = format!("GRBL alarm: {text}");
                self.fail(message.clone(), progress);
                return Err(StreamerError::JobFailed(message));
            }
            GrblResponse::Unknown(text) if is_motion_sensor_stop(text) => {
                let message = "The laser's motion sensor stopped the job because it felt the machine move or shake, and the laser restarted itself. Place the laser on a firm, steady surface and run the job again. If it keeps stopping, lower the motion sensor's sensitivity in the laser's own settings.";
                self.fail(message, progress);
                return Err(StreamerError::JobFailed(message.to_owned()));
            }
            GrblResponse::Banner(_) => {
                let message = "[grbl_restart] The controller restarted. Streaming stopped. Check power and the connection, then verify the machine position before starting again.";
                self.fail(message, progress);
                return Err(StreamerError::JobFailed(message.to_owned()));
            }
            GrblResponse::Status(status)
                if status.run_state == beambench_common::machine::MachineRunState::Alarm =>
            {
                if let Some(code) = status.run_substate {
                    self.fail(format!("GRBL alarm {code}"), progress);
                    return Err(StreamerError::AlarmDuringJob(code));
                }
                let message = "The controller reported Alarm during the job. Streaming stopped.";
                self.fail(message, progress);
                return Err(StreamerError::JobFailed(message.to_owned()));
            }
            _ => {
                // Status reports, messages, etc. — handled elsewhere
            }
        }
        Ok(())
    }

    fn log(&mut self, entry: ConsoleEntry) {
        if self.console_log.len() == MAX_CONSOLE_ENTRIES {
            self.console_log.pop_front();
        }
        self.console_log.push_back(entry);
    }

    /// Pause the engine.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resume the engine.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Cancel the engine.
    pub fn cancel(&mut self) {
        self.cancelled = true;
    }

    /// Get console entries from this streaming session.
    pub fn get_console_entries(&self, limit: usize) -> Vec<ConsoleEntry> {
        self.console_log.iter().rev().take(limit).cloned().collect()
    }

    /// Record the last known position for pause indicator.
    pub fn set_pause_position(&mut self, x: f64, y: f64) {
        self.pause_position = Some((x, y));
    }

    /// Get the pause position (if paused).
    pub fn get_pause_position(&self) -> Option<(f64, f64)> {
        self.pause_position
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_serial::MockSerialTransport;

    fn make_session_and_engine(
        commands: Vec<String>,
    ) -> (GrblSession, StreamingEngine, ProgressTracker) {
        let transport = MockSerialTransport::new("mock");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        let total = commands.len();
        let engine = StreamingEngine::new(commands);
        let progress = ProgressTracker::new(total);
        (session, engine, progress)
    }

    fn make_session_engine_and_handle(
        commands: Vec<String>,
    ) -> (
        GrblSession,
        beambench_serial::MockSerialHandle,
        StreamingEngine,
        ProgressTracker,
    ) {
        let transport = MockSerialTransport::new("mock");
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        let total = commands.len();
        (
            session,
            handle,
            StreamingEngine::new(commands),
            ProgressTracker::new(total),
        )
    }

    fn ack(engine: &mut StreamingEngine, progress: &mut ProgressTracker, count: usize) {
        for _ in 0..count {
            engine.handle_response(&GrblResponse::Ok, progress).unwrap();
        }
    }

    #[test]
    fn acknowledged_lines_report_their_end_point() {
        let commands = ["G90", "G21", "G0 X1 Y2", "G1 X5 S500", "G1 X6 S0"]
            .map(String::from)
            .to_vec();
        let (mut session, _handle, mut engine, mut progress) =
            make_session_engine_and_handle(commands);
        engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(engine.last_acknowledged_end(), None);
        ack(&mut engine, &mut progress, 4);
        assert_eq!(
            engine.last_acknowledged_end(),
            Some(LineEnd { x: 5.0, y: 2.0 })
        );
        let pending: Vec<_> = engine
            .unacknowledged()
            .map(|l| (l.text.clone(), l.end))
            .collect();
        assert_eq!(
            pending,
            vec![("G1 X6 S0".to_string(), Some(LineEnd { x: 6.0, y: 2.0 }))]
        );
        assert_eq!(engine.first_pending_line_number(), 5);
    }

    fn six_lines() -> Vec<String> {
        ["G90", "G21", "G0 X0 Y0", "G1 X1 S0", "G1 X2 S0", "G1 X3 S0"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn requeued_lines_are_sent_again_in_order_without_double_counting() {
        let commands = six_lines();
        let (mut session, handle, mut engine, mut progress) =
            make_session_engine_and_handle(commands.clone());
        engine.send_tick(&mut session, &mut progress).unwrap();
        ack(&mut engine, &mut progress, 2);

        let requeued = engine.requeue_unacknowledged(&mut progress);
        assert_eq!(requeued, 4);
        assert_eq!(engine.bytes_in_flight(), 0);
        assert!(!engine.all_sent());
        assert_eq!(progress.snapshot().sent_lines, 2);
        assert_eq!(progress.snapshot().queued_lines, 4);
        assert_eq!(engine.first_pending_line_number(), 3);

        let before = handle.sent_lines().len();
        engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(handle.sent_lines()[before..], commands[2..]);
        assert_eq!(progress.snapshot().sent_lines, 6);
        assert!(engine.all_sent());
        assert_eq!(engine.first_pending_line_number(), 3);
        // The resent lines keep the end points they had the first time.
        assert_eq!(
            engine.unacknowledged().next().unwrap().end,
            Some(LineEnd { x: 0.0, y: 0.0 })
        );
        ack(&mut engine, &mut progress, 4);
        assert!(engine.all_acknowledged());
        assert!(progress.is_complete());
    }

    #[test]
    fn error_after_requeue_names_the_right_line() {
        let (mut session, _handle, mut engine, mut progress) =
            make_session_engine_and_handle(six_lines());
        engine.send_tick(&mut session, &mut progress).unwrap();
        ack(&mut engine, &mut progress, 2);
        engine.requeue_unacknowledged(&mut progress);
        engine.send_tick(&mut session, &mut progress).unwrap();
        let err = engine
            .handle_response(&GrblResponse::Error(20), &mut progress)
            .unwrap_err();
        assert!(err.to_string().contains("at G-code line 3:"), "{err}");
    }

    #[test]
    fn requeueing_twice_keeps_every_line_once() {
        let commands = six_lines();
        let (mut session, handle, mut engine, mut progress) =
            make_session_engine_and_handle(commands.clone());
        engine.send_tick(&mut session, &mut progress).unwrap();
        ack(&mut engine, &mut progress, 1);
        assert_eq!(engine.requeue_unacknowledged(&mut progress), 5);
        assert_eq!(engine.requeue_unacknowledged(&mut progress), 0);
        engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(engine.requeue_unacknowledged(&mut progress), 5);
        engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(handle.sent_lines()[11..], commands[1..]);
        assert_eq!(progress.snapshot().sent_lines, 6);
        assert_eq!(engine.unacknowledged().count(), 5);
        assert_eq!(engine.first_pending_line_number(), 2);
    }

    #[test]
    fn nano_duo_job_boundaries_wait_for_ack_and_cancel_never_sends_the_footer() {
        let commands = [
            "$nano/work/mode=1",
            "M98",
            "T0M6",
            "M3 S10",
            "G1 X1",
            "M5",
            "G0 X0",
            "M99",
        ]
        .map(String::from)
        .to_vec();
        for (stop_at, cancel) in [
            (Some(1), false),
            (Some(6), true),
            (Some(6), false),
            (Some(7), false),
            (None, false),
        ] {
            let (mut session, handle, mut engine, mut progress) =
                make_session_engine_and_handle(commands.clone());
            for (first, count) in [(0, 1), (1, 1), (2, 1), (3, 4), (7, 1)] {
                let sent = engine.send_tick(&mut session, &mut progress).unwrap();
                assert_eq!(sent, count);
                assert_eq!(handle.sent_lines(), commands[..first + count]);
                ack(&mut engine, &mut progress, count - 1);
                assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
                assert!(!engine.all_acknowledged());
                if stop_at == Some(first + count - 1) {
                    if cancel {
                        engine.cancel();
                        ack(&mut engine, &mut progress, 1);
                    } else {
                        assert!(
                            engine
                                .handle_response(&GrblResponse::Error(20), &mut progress)
                                .is_err()
                        );
                        assert!(engine.is_failed());
                    }
                    assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
                    assert_eq!(handle.sent_lines(), commands[..first + count]);
                    break;
                }
                ack(&mut engine, &mut progress, 1);
            }
            if stop_at.is_none() {
                assert!(engine.all_acknowledged());
            }
        }
    }

    #[test]
    fn nano_setup_must_be_acknowledged_before_buffering_power() {
        for selector in [
            "T0M6",
            "T1M6",
            "t0 M6 ; blue",
            "T1 (IR) M6",
            "$nano/laser/type=red",
            "$nano/laser/type=blue",
        ] {
            for rejected in [Some(1), Some(2), None] {
                let commands = ["M5", "$nano/work/mode=1", selector, "M3 S10", "G1 X1"]
                    .map(String::from)
                    .to_vec();
                let (mut session, handle, mut engine, mut progress) =
                    make_session_engine_and_handle(commands.clone());
                for i in 0..3 {
                    engine.send_tick(&mut session, &mut progress).unwrap();
                    engine.send_tick(&mut session, &mut progress).unwrap();
                    assert_eq!(handle.sent_lines(), commands[..=i]);
                    if rejected == Some(i) {
                        let err = engine
                            .handle_response(&GrblResponse::Error(20), &mut progress)
                            .unwrap_err();
                        assert!(err.to_string().contains(&commands[i]));
                        assert!(!err.to_string().contains("air-assist"));
                        break;
                    }
                    ack(&mut engine, &mut progress, 1);
                }
                engine.send_tick(&mut session, &mut progress).unwrap();
                let expected = rejected.map_or(commands.len(), |i| i + 1);
                assert_eq!(handle.sent_lines(), commands[..expected]);
            }
        }
    }

    #[test]
    fn air_assist_barrier_recognizes_coolant_words_in_any_block() {
        for command in [
            "M7",
            "M08",
            "M9",
            "M7 S0",
            "G4 P0.5 M8",
            "m8;air",
            "M8 (on)",
            "M7M3",
        ] {
            assert!(
                is_air_assist_command(&normalized_block(command)),
                "{command}"
            );
        }
        for command in [
            "M3 S100",
            "G1 X7",
            "M70",
            "M17",
            "(M8 note)",
            "; M8",
            "G0 X1 M3 S8",
        ] {
            assert!(
                !is_air_assist_command(&normalized_block(command)),
                "{command}"
            );
        }
    }

    #[test]
    fn long_job_retains_only_recent_console_entries() {
        let (_, mut engine, mut progress) = make_session_and_engine(vec![]);
        for _ in 0..10_000 {
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
        }
        assert_eq!(
            engine.get_console_entries(20_000).len(),
            MAX_CONSOLE_ENTRIES
        );
    }

    #[test]
    fn send_tick_sends_commands_within_buffer() {
        let commands: Vec<String> = (0..5).map(|i| format!("G0 X{i}")).collect();
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        let sent = engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(sent, 5); // Each "G0 X0" is 5+1=6 bytes, 5*6=30 < 128
    }

    #[test]
    fn send_tick_respects_buffer_limit() {
        // Each command is ~70 chars + 1 = ~71 bytes, so only 1 fits in 128 bytes
        let long_cmd = "G1 X999.999 Y999.999 F9999.999 S999".to_string(); // 35 chars
        let commands = vec![long_cmd.clone(); 10];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        let sent = engine.send_tick(&mut session, &mut progress).unwrap();
        // 35+1=36 bytes each, 128/36=3 commands fit
        assert_eq!(sent, 3);
        assert_eq!(engine.bytes_in_flight(), 36 * 3);
    }

    #[test]
    fn handle_ok_frees_buffer_space() {
        let commands = vec!["G0 X10".to_string(); 5];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();
        let initial_bytes = engine.bytes_in_flight();

        engine
            .handle_response(&GrblResponse::Ok, &mut progress)
            .unwrap();
        assert!(engine.bytes_in_flight() < initial_bytes);
    }

    #[test]
    fn grbl_0_9_text_error_fails_job_with_its_message() {
        let commands = vec!["G0 X10".to_string()];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);
        engine.send_tick(&mut session, &mut progress).unwrap();

        let result = engine.handle_response(
            &GrblResponse::ErrorText("Expected command letter".into()),
            &mut progress,
        );

        match result {
            Err(StreamerError::JobFailed(message)) => {
                assert!(message.contains("Expected command letter"), "{message}");
                assert!(message.contains("G0 X10"), "{message}");
            }
            other => panic!("expected the job to fail, got {other:?}"),
        }
    }

    #[test]
    fn ortur_motion_sensor_stop_explains_why_the_job_ended() {
        // Feedback r-3b3a0c51cd1444558c96ba72c1f64ff9: an Ortur's motion
        // sensor tripped, the laser reset itself, and the job only reported
        // a generic controller restart.
        let commands = vec!["G1 X70.272 S500".to_string(); 3];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);
        engine.send_tick(&mut session, &mut progress).unwrap();

        let replies = [
            GrblResponse::Ok,
            GrblResponse::Unknown("Detect movement, terminate laser engraving!".into()),
            GrblResponse::Unknown("Acceleration fluctuation:293".into()),
            GrblResponse::Unknown("Reset Grbl.".into()),
            GrblResponse::Ok,
            GrblResponse::Unknown("Ortur Laser Ready!".into()),
            GrblResponse::Banner("Grbl 1.1f ['$' for help]".into()),
        ];
        let mut first_error = None;
        for (index, reply) in replies.iter().enumerate() {
            if let Err(error) = engine.handle_response(reply, &mut progress) {
                first_error.get_or_insert((index, error));
            }
        }

        match first_error {
            Some((index, StreamerError::JobFailed(message))) => {
                // Streaming stops at the sensor's own message, before the reset.
                assert_eq!(index, 1, "{message}");
                assert!(message.contains("motion sensor"), "{message}");
                assert!(!message.contains('\u{2014}'), "{message}");
            }
            other => panic!("expected the job to fail, got {other:?}"),
        }
        assert!(engine.is_failed());
    }

    #[test]
    fn handle_error_fails_job() {
        let commands = vec!["G0 X10".to_string()];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();
        let result = engine.handle_response(&GrblResponse::Error(2), &mut progress);
        assert!(result.is_err());
        assert!(engine.is_failed());
    }

    #[test]
    fn reported_m7_rejection_stops_before_any_motion_is_sent() {
        // Feedback r-a0533762f5574d739968947e81195ab3: the first three
        // commands were acknowledged before M7 was echoed and rejected.
        let mut commands = [
            "G90",
            "G21",
            "M5",
            "M7",
            "G0 X58.465 Y117.604",
            "M4 S300",
            "G1 X58.465 Y117.660 F500",
            "G1 X103.573 Y117.660 F500",
            "G1 X103.573 Y117.604 F500",
        ]
        .map(str::to_owned)
        .to_vec();
        // The unsent project was not attached. Use placeholder motion lines
        // to reproduce the report's queue length, not its missing geometry.
        commands.extend(std::iter::repeat_n("G1 X0 Y0 F500".to_owned(), 1522));
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 3);
        assert_eq!(engine.bytes_in_flight(), 11);
        for _ in 0..3 {
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
        }
        assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 1);
        assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
        engine
            .handle_response(
                &GrblResponse::Feedback("echo: M7".to_owned()),
                &mut progress,
            )
            .unwrap();
        assert!(
            engine
                .handle_response(&GrblResponse::Error(20), &mut progress)
                .is_err()
        );

        let failed = progress.snapshot();
        assert_eq!(failed.state, beambench_common::machine::JobState::Failed);
        assert_eq!(failed.sent_lines, 4);
        assert_eq!(failed.acknowledged_lines, 3);
        assert_eq!(failed.queued_lines, 1527);
        assert_eq!(failed.buffer_fill_bytes, 3);
        let message = failed.error_message.as_deref().unwrap();
        assert!(message.contains("G-code line 4: M7"));
        assert!(message.contains("air-assist"));
        // Firmware can send more errors and acknowledgements in the same
        // receive batch. Keep the first rejection and its queue snapshot.
        engine
            .handle_response(&GrblResponse::Ok, &mut progress)
            .unwrap();
        engine
            .handle_response(&GrblResponse::Error(2), &mut progress)
            .unwrap();
        assert_eq!(progress.snapshot(), failed);
        assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
        assert_eq!(progress.snapshot().sent_lines, 4);
        assert!(!engine.get_console_entries(100).iter().any(|entry| {
            entry.direction == ConsoleDirection::Sent
                && (entry.content.starts_with("G0")
                    || entry.content.starts_with("G1")
                    || entry.content.starts_with("M4"))
        }));
    }

    #[test]
    fn acknowledged_air_assist_commands_allow_buffered_motion_to_continue() {
        for command in ["M7", "M8", "M9", "M07", "m8 ; air", "M9 (off)"] {
            let commands = ["G90", command, "G0 X10", "M4 S300", "G1 X20 F500"]
                .map(str::to_owned)
                .to_vec();
            let (mut session, mut engine, mut progress) = make_session_and_engine(commands);
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 1);
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 1);
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
            engine
                .handle_response(
                    &GrblResponse::Feedback("echo: command".to_owned()),
                    &mut progress,
                )
                .unwrap();
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 3);
        }
    }

    #[test]
    fn errors_identify_oldest_pending_command_after_window_refill() {
        let commands = vec!["G1 X123.456 Y789.012 F500".to_owned(); 20];
        for mode in [TransferMode::Buffered, TransferMode::Synchronous] {
            let (mut session, mut engine, mut progress) = make_session_and_engine(commands.clone());
            engine.transfer_mode = mode;
            engine.send_tick(&mut session, &mut progress).unwrap();
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
            engine.send_tick(&mut session, &mut progress).unwrap();
            let error = engine
                .handle_response(&GrblResponse::Error(2), &mut progress)
                .unwrap_err();
            let message = error.to_string();
            assert!(message.contains("G-code line 2: G1 X123.456 Y789.012 F500"));
            assert!(!message.contains("air-assist"));
        }
    }

    #[test]
    fn unsupported_coolant_commands_explain_profile_configuration() {
        for command in ["M7", "M8", "M9", " m7 "] {
            let (mut session, mut engine, mut progress) =
                make_session_and_engine(vec![command.to_owned()]);
            engine.send_tick(&mut session, &mut progress).unwrap();
            engine
                .handle_response(&GrblResponse::Error(20), &mut progress)
                .unwrap_err();
            assert!(
                engine
                    .error_message()
                    .unwrap()
                    .contains("air-assist commands and custom G-code")
            );
        }
    }

    #[test]
    fn errors_without_pending_commands_do_not_invent_a_line() {
        let (_, mut engine, mut progress) = make_session_and_engine(vec!["M7".to_owned()]);
        engine
            .handle_response(&GrblResponse::Error(20), &mut progress)
            .unwrap_err();
        assert_eq!(
            engine.error_message(),
            Some("GRBL error 20: Unsupported command")
        );
    }

    #[test]
    fn pending_dwell_uses_only_the_oldest_unacknowledged_block() {
        for (command, seconds) in [
            ("G4 P10", Some(10.0)),
            ("g04p.5", Some(0.5)),
            ("(pump; start) N10 G90 G04.0 P+2 ; wait", Some(2.0)),
            ("G4 (pump) P1.25", Some(1.25)),
            ("G40 P5", None),
            ("G1 X0 (G4 P10)", None),
            ("G4 P-1", None),
            ("G4 PNaN", None),
            ("G4", None),
        ] {
            let (mut session, mut engine, mut progress) =
                make_session_and_engine(["G90", command, "G1 X10"].map(str::to_owned).to_vec());
            engine.send_tick(&mut session, &mut progress).unwrap();
            assert_eq!(engine.pending_dwell_duration(), None);
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
            assert_eq!(
                engine.pending_dwell_duration().map(|d| d.as_secs_f64()),
                seconds,
                "{command}"
            );
            engine
                .handle_response(&GrblResponse::Ok, &mut progress)
                .unwrap();
            assert_eq!(engine.pending_dwell_duration(), None);
        }
    }

    #[test]
    fn pause_and_resume() {
        let commands = vec!["G0 X10".to_string(); 5];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.pause();
        let sent = engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(sent, 0);

        engine.resume();
        let sent = engine.send_tick(&mut session, &mut progress).unwrap();
        assert!(sent > 0);
    }

    #[test]
    fn cancel_stops_sending() {
        let commands = vec!["G0 X10".to_string(); 5];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.cancel();
        let sent = engine.send_tick(&mut session, &mut progress).unwrap();
        assert_eq!(sent, 0);
        assert!(engine.is_cancelled());
    }

    #[test]
    fn all_acknowledged_after_all_ok() {
        let commands = vec!["G0 X10".to_string(), "G0 X20".to_string()];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();
        assert!(!engine.all_acknowledged());

        engine
            .handle_response(&GrblResponse::Ok, &mut progress)
            .unwrap();
        engine
            .handle_response(&GrblResponse::Ok, &mut progress)
            .unwrap();
        assert!(engine.all_acknowledged());
    }

    #[test]
    fn console_log_captures_sent_commands() {
        let commands = vec!["G0 X10".to_string(), "G0 X20".to_string()];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();

        let log = engine.get_console_entries(10);
        assert!(!log.is_empty());
        assert!(
            log.iter()
                .any(|e| e.direction == ConsoleDirection::Sent && e.content.contains("G0"))
        );
    }

    #[test]
    fn console_log_captures_received_responses() {
        let commands = vec!["G0 X10".to_string()];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();
        engine
            .handle_response(&GrblResponse::Ok, &mut progress)
            .unwrap();

        let log = engine.get_console_entries(10);
        assert!(
            log.iter()
                .any(|e| e.direction == ConsoleDirection::Received)
        );
    }

    #[test]
    fn pause_position_can_be_set_and_retrieved() {
        let commands = vec!["G0 X10".to_string()];
        let (_, mut engine, _) = make_session_and_engine(commands);

        assert!(engine.get_pause_position().is_none());

        engine.set_pause_position(10.5, 20.5);
        assert_eq!(engine.get_pause_position(), Some((10.5, 20.5)));
    }

    #[test]
    fn console_entries_returned_newest_first() {
        let commands = vec!["G0 X10".to_string(), "G0 X20".to_string()];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();

        let log = engine.get_console_entries(2);
        // Newest should be first (X20 before X10)
        assert!(log[0].content.contains("G0 X20"));
    }

    #[test]
    fn console_entries_limit_works() {
        let commands = vec![
            "G0 X10".to_string(),
            "G0 X20".to_string(),
            "G0 X30".to_string(),
        ];
        let (mut session, mut engine, mut progress) = make_session_and_engine(commands);

        engine.send_tick(&mut session, &mut progress).unwrap();

        let log = engine.get_console_entries(2);
        assert_eq!(log.len(), 2);
    }
}
