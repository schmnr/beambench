//! A virtual JCZ LMC board.
//!
//! It speaks the wire format: it takes the same twelve-byte commands and
//! 3072-byte list packets a real board takes, answers single commands, runs
//! lists and records what a real head would have done. Faults can be
//! injected so tests can prove what the session does when a write fails, a
//! reply is lost or the board never becomes ready.
//!
//! It models behaviour described by the open reference. It is not evidence
//! of how any physical board behaves.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use crate::command::FieldPoint;

use super::io::JczUsbIo;
use super::protocol::{
    COMMAND_SIZE, JczReply, ListCommand, PACKET_SIZE, PORT_BIT_MARKING, REPLY_SIZE, STATUS_AXIS,
    STATUS_BUSY, STATUS_READY, SingleCommand, decode_words,
};
use super::rotary::{decode_axis_position, encode_axis_position};

/// List commands the board holds before it reports that it is not ready for
/// another packet.
const LIST_CAPACITY: usize = 8 * 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualLmcMark {
    pub point_ticks: Option<u16>,
    pub from: FieldPoint,
    pub to: FieldPoint,
    /// The fiber master oscillator was open, so a fiber source would fire.
    pub mo_open: bool,
    pub port_bits: u16,
    pub current: Option<u16>,
    pub qswitch_period: Option<u16>,
    pub pulse_width: Option<u16>,
    pub mark_frequency: Option<u16>,
    pub co2_fpk: Option<[u16; 2]>,
    pub power_ratio: Option<u16>,
    pub mark_speed: Option<u16>,
}

#[derive(Debug, Clone, Default)]
struct ListState {
    current: Option<u16>,
    qswitch_period: Option<u16>,
    pulse_width: Option<u16>,
    mark_frequency: Option<u16>,
    co2_fpk: Option<[u16; 2]>,
    power_ratio: Option<u16>,
    mark_speed: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct VirtualLmcBoard {
    serial: [u16; 4],
    version: [u16; 3],
    laser_enabled: bool,
    mo_open: bool,
    port_bits: u16,
    input_port_bits: u16,
    input_port_script: VecDeque<u16>,
    correction_enabled: Option<bool>,
    correction_lines: usize,
    list: VecDeque<(u16, [u16; 5])>,
    list_state: ListState,
    executing: bool,
    paused: bool,
    gate_on: bool,
    position: FieldPoint,
    marks: Vec<VirtualLmcMark>,
    jumps: usize,
    list_commands_run: usize,
    delay_units: u64,
    singles: Vec<(SingleCommand, [u16; 5])>,
    packets_received: usize,
    replies: VecDeque<[u8; REPLY_SIZE]>,
    commands_per_poll: usize,
    writes: usize,
    reads: usize,
    fail_write_at: Option<usize>,
    lose_reply_at: Option<usize>,
    stuck_busy: bool,
    busy_polls_left: usize,
    never_ready: bool,
    unplugged: bool,
    axis_position: i64,
    axis_motion_param: Option<(u16, u16)>,
    axis_accel: Option<u16>,
    axis_moves: Vec<i64>,
    axis_polls_left: usize,
    axis_busy_polls_per_move: usize,
}

impl Default for VirtualLmcBoard {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualLmcBoard {
    pub fn new() -> Self {
        Self {
            serial: [0x4A43, 0x5A00, 0x0001, 0x0002],
            version: [0x0002, 0x0004, 0x0001],
            laser_enabled: false,
            mo_open: false,
            port_bits: 0,
            input_port_bits: 0,
            input_port_script: VecDeque::new(),
            correction_enabled: None,
            correction_lines: 0,
            list: VecDeque::new(),
            list_state: ListState::default(),
            executing: false,
            paused: false,
            gate_on: false,
            position: FieldPoint::CENTRE,
            marks: Vec::new(),
            jumps: 0,
            list_commands_run: 0,
            delay_units: 0,
            singles: Vec::new(),
            packets_received: 0,
            replies: VecDeque::new(),
            commands_per_poll: usize::MAX,
            writes: 0,
            reads: 0,
            fail_write_at: None,
            lose_reply_at: None,
            stuck_busy: false,
            busy_polls_left: 0,
            never_ready: false,
            unplugged: false,
            axis_position: 0,
            axis_motion_param: None,
            axis_accel: None,
            axis_moves: Vec::new(),
            axis_polls_left: 0,
            axis_busy_polls_per_move: 1,
        }
    }

    // --- observation ------------------------------------------------------

    /// A board that reports a different serial number.
    pub fn with_serial(serial: [u16; 3]) -> Self {
        let mut board = Self::new();
        board.serial[..3].copy_from_slice(&serial);
        board
    }

    pub fn serial(&self) -> [u16; 4] {
        self.serial
    }

    pub fn marks(&self) -> &[VirtualLmcMark] {
        &self.marks
    }

    pub fn jumps(&self) -> usize {
        self.jumps
    }

    pub fn position(&self) -> FieldPoint {
        self.position
    }

    pub fn port_bits(&self) -> u16 {
        self.port_bits
    }

    pub fn input_port_bits(&self) -> u16 {
        self.input_port_bits
    }

    /// Set the simulated 16-bit digital input port mask returned by `ReadPort` (`0x0025`).
    pub fn set_input_port_bits(&mut self, bits: u16) {
        self.input_port_bits = bits;
    }

    /// Set or clear a single simulated digital input bit (`0..16`).
    pub fn set_input_bit(&mut self, bit: u8, high: bool) {
        if bit < 16 {
            let mask = 1u16 << bit;
            if high {
                self.input_port_bits |= mask;
            } else {
                self.input_port_bits &= !mask;
            }
        }
    }

    /// Queue a sequence of simulated input port masks, popped one per `ReadPort` (`0x0025`) query.
    pub fn queue_input_port_changes(&mut self, masks: impl IntoIterator<Item = u16>) {
        self.input_port_script.extend(masks);
    }

    pub fn mo_open(&self) -> bool {
        self.mo_open
    }

    pub fn laser_enabled(&self) -> bool {
        self.laser_enabled
    }

    pub fn is_executing(&self) -> bool {
        self.executing
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn pending_list_commands(&self) -> usize {
        self.list.len()
    }

    pub fn list_commands_run(&self) -> usize {
        self.list_commands_run
    }

    pub fn packets_received(&self) -> usize {
        self.packets_received
    }

    pub fn delay_units(&self) -> u64 {
        self.delay_units
    }

    pub fn correction_enabled(&self) -> Option<bool> {
        self.correction_enabled
    }

    pub fn correction_lines(&self) -> usize {
        self.correction_lines
    }

    /// Current extra-axis (rotary) position in wire coordinates.
    pub fn axis_position(&self) -> i64 {
        self.axis_position
    }

    /// History of `MoveAxisTo` target positions in wire coordinates.
    pub fn axis_moves(&self) -> &[i64] {
        &self.axis_moves
    }

    /// Last `(start_speed, top_speed)` sent via `SetAxisMotionParam`.
    pub fn axis_motion_param(&self) -> Option<(u16, u16)> {
        self.axis_motion_param
    }

    /// Last acceleration parameter sent via `SetAxisOriginParam`.
    pub fn axis_accel(&self) -> Option<u16> {
        self.axis_accel
    }

    /// Configure how many status polls report `STATUS_AXIS` after each
    /// `MoveAxisTo` command.
    pub fn set_axis_busy_polls(&mut self, polls: usize) {
        self.axis_busy_polls_per_move = polls;
    }

    /// Every single command received, in order.
    pub fn singles(&self) -> &[(SingleCommand, [u16; 5])] {
        &self.singles
    }

    pub fn single_count(&self, command: SingleCommand) -> usize {
        self.singles
            .iter()
            .filter(|(seen, _)| *seen == command)
            .count()
    }

    /// True when nothing can be emitting: no list running, the laser gate
    /// off, the master oscillator closed and every output port bit low.
    pub fn is_dark(&self) -> bool {
        !self.executing && !self.gate_on && !self.mo_open && self.port_bits == 0
    }

    // --- behaviour and faults ---------------------------------------------

    /// How many list commands run when execution starts and then each time
    /// the host asks for status. The default runs a whole list at once; a
    /// small number lets a test catch the board in the middle of a list.
    pub fn set_commands_per_poll(&mut self, commands: usize) {
        self.commands_per_poll = commands;
    }

    /// Fail the write that is `after` writes from now and do not apply it.
    pub fn fail_write_after(&mut self, after: usize) {
        self.fail_write_at = Some(self.writes + after);
    }

    /// Lose the reply that is `after` reads from now. The command it answers
    /// was received and applied; only the answer disappears.
    pub fn lose_reply_after(&mut self, after: usize) {
        self.lose_reply_at = Some(self.reads + after);
    }

    pub fn set_stuck_busy(&mut self, stuck: bool) {
        self.stuck_busy = stuck;
    }

    /// Report busy for the next `polls` status reads, like a board that takes
    /// a while to wind down after a stop.
    pub fn stay_busy_for(&mut self, polls: usize) {
        self.busy_polls_left = polls;
    }

    pub fn set_never_ready(&mut self, never: bool) {
        self.never_ready = never;
    }

    /// Every later write and read fails, as when the cable is pulled.
    pub fn unplug(&mut self) {
        self.unplugged = true;
    }

    fn status(&mut self) -> u16 {
        let mut status = 0;
        if !self.never_ready && self.list.len() < LIST_CAPACITY {
            status |= STATUS_READY;
        }
        let winding_down = self.busy_polls_left > 0;
        self.busy_polls_left = self.busy_polls_left.saturating_sub(1);
        if self.executing || self.stuck_busy || winding_down {
            status |= STATUS_BUSY;
        }
        if self.axis_polls_left > 0 {
            self.axis_polls_left -= 1;
            status |= STATUS_AXIS;
        }
        status
    }

    fn run_list(&mut self, mut budget: usize) {
        // The previous point exposure expires by the next virtual poll.
        if self
            .marks
            .last()
            .is_some_and(|mark| mark.point_ticks.is_some())
        {
            self.gate_on = false;
        }
        while self.executing && !self.paused && budget > 0 {
            let Some((opcode, arguments)) = self.list.pop_front() else {
                // Starved: the board waits for the next packet.
                self.gate_on = false;
                return;
            };
            budget -= 1;
            self.list_commands_run += 1;
            let target = FieldPoint::new(arguments[0], arguments[1]);
            match ListCommand::from_opcode(opcode) {
                Some(ListCommand::EndOfList) => {
                    self.executing = false;
                    self.gate_on = false;
                    self.list.clear();
                }
                Some(ListCommand::JumpTo) => {
                    self.gate_on = false;
                    self.position = target;
                    self.jumps += 1;
                }
                Some(command @ (ListCommand::MarkTo | ListCommand::LaserOnPoint)) => {
                    let point = command == ListCommand::LaserOnPoint;
                    let target = if point { self.position } else { target };
                    self.marks.push(VirtualLmcMark {
                        point_ticks: point.then_some(arguments[0]),
                        from: self.position,
                        to: target,
                        mo_open: self.mo_open,
                        port_bits: self.port_bits,
                        current: self.list_state.current,
                        qswitch_period: self.list_state.qswitch_period,
                        pulse_width: self.list_state.pulse_width,
                        mark_frequency: self.list_state.mark_frequency,
                        co2_fpk: self.list_state.co2_fpk,
                        power_ratio: self.list_state.power_ratio,
                        mark_speed: self.list_state.mark_speed,
                    });
                    self.gate_on = true;
                    self.position = target;
                    if point {
                        self.delay_units += u64::from(arguments[0]);
                        // Expose the active gate only when this poll ends
                        // within a point. Never discard the rest of its budget.
                        self.gate_on = budget == 0;
                    }
                }
                Some(ListCommand::DelayTime) => {
                    self.gate_on = false;
                    self.delay_units += u64::from(arguments[0]);
                }
                Some(ListCommand::WritePort) => {
                    self.gate_on = false;
                    self.port_bits = arguments[0];
                }
                Some(ListCommand::MarkCurrent) => self.list_state.current = Some(arguments[0]),
                Some(ListCommand::QSwitchPeriod) => {
                    self.list_state.qswitch_period = Some(arguments[0]);
                }
                Some(ListCommand::FiberPulseWidth) => {
                    self.list_state.pulse_width = Some(arguments[0]);
                }
                Some(ListCommand::MarkFrequency) => {
                    self.list_state.mark_frequency = Some(arguments[0]);
                }
                Some(ListCommand::SetCo2Fpk) => {
                    self.list_state.co2_fpk = Some([arguments[0], arguments[1]]);
                }
                Some(ListCommand::MarkPowerRatio) => {
                    self.list_state.power_ratio = Some(arguments[0]);
                }
                Some(ListCommand::MarkSpeed) => self.list_state.mark_speed = Some(arguments[0]),
                Some(
                    ListCommand::ReadyMark
                    | ListCommand::JumpSpeed
                    | ListCommand::LaserOnDelay
                    | ListCommand::LaserOffDelay
                    | ListCommand::JumpDelay
                    | ListCommand::PolygonDelay,
                )
                | None => {}
            }
        }
    }

    fn handle_single(&mut self, command: SingleCommand, arguments: [u16; 5]) {
        self.singles.push((command, arguments));
        let mut reply = [0_u16; 3];
        match command {
            SingleCommand::GetSerialNo => {
                self.replies.push_back(JczReply(self.serial).to_bytes());
                return;
            }
            SingleCommand::GetVersion => {
                // Asking for status is when list execution is observed.
                self.run_list(self.commands_per_poll);
                reply = self.version;
            }
            SingleCommand::Reset => {
                self.laser_enabled = false;
                self.mo_open = false;
                self.port_bits = 0;
                self.list_state = ListState::default();
                self.axis_polls_left = 0;
                self.stop_list();
            }
            SingleCommand::EnableLaser => self.laser_enabled = true,
            SingleCommand::ExecuteList => {
                self.executing = true;
                self.paused = false;
                // The board starts on the list at once.
                self.run_list(self.commands_per_poll);
            }
            SingleCommand::StopExecute | SingleCommand::ResetList => {
                self.axis_polls_left = 0;
                self.stop_list();
            }
            SingleCommand::StopList => self.paused = true,
            SingleCommand::RestartList => self.paused = false,
            SingleCommand::WritePort => self.port_bits = arguments[0],
            SingleCommand::ReadPort => {
                if let Some(next) = self.input_port_script.pop_front() {
                    self.input_port_bits = next;
                }
                reply[1] = self.input_port_bits;
            }
            SingleCommand::FiberSetMo => self.mo_open = arguments[0] != 0,
            SingleCommand::WriteCorTable => {
                self.correction_enabled = Some(arguments[0] != 0);
                self.correction_lines = 0;
            }
            SingleCommand::WriteCorLine => self.correction_lines += 1,
            SingleCommand::SetAxisMotionParam => {
                self.axis_motion_param = Some((arguments[0], arguments[1]));
            }
            SingleCommand::SetAxisOriginParam => {
                self.axis_accel = Some(arguments[0]);
            }
            SingleCommand::MoveAxisTo => {
                let target = decode_axis_position(arguments[0], arguments[1]);
                self.axis_position = target;
                self.axis_moves.push(target);
                // +1 so the reply to MoveAxisTo itself reports STATUS_AXIS
                // while still leaving `axis_busy_polls_per_move` busy status polls.
                self.axis_polls_left = self.axis_busy_polls_per_move.saturating_add(1);
            }
            SingleCommand::GetAxisPos => {
                if let Ok([lo, hi]) = encode_axis_position(self.axis_position) {
                    reply[1] = lo;
                    reply[2] = hi;
                }
            }
            SingleCommand::SetPwmPulseWidth
            | SingleCommand::SetControlMode
            | SingleCommand::SetDelayMode
            | SingleCommand::SetEndOfList
            | SingleCommand::SetFirstPulseKiller
            | SingleCommand::SetLaserMode
            | SingleCommand::SetTiming
            | SingleCommand::SetStandby
            | SingleCommand::SetPwmHalfPeriod
            | SingleCommand::WriteAnalogPort1
            | SingleCommand::SetFpkParam2
            | SingleCommand::SetFlyRes
            | SingleCommand::EnableZ
            | SingleCommand::GetMarkTime => {}
        }
        if command.has_reply() {
            let status = self.status();
            self.replies
                .push_back(JczReply([reply[0], reply[1], reply[2], status]).to_bytes());
        }
    }

    fn stop_list(&mut self) {
        self.executing = false;
        self.paused = false;
        self.gate_on = false;
        self.list.clear();
    }

    fn unplugged_error() -> io::Error {
        io::Error::new(io::ErrorKind::NotConnected, "virtual board is unplugged")
    }
}

impl JczUsbIo for VirtualLmcBoard {
    fn write(&mut self, data: &[u8], _timeout: Duration) -> io::Result<()> {
        if self.unplugged {
            return Err(Self::unplugged_error());
        }
        let index = self.writes;
        self.writes += 1;
        if self.fail_write_at == Some(index) {
            self.fail_write_at = None;
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "injected write failure",
            ));
        }
        match data.len() {
            COMMAND_SIZE => {
                let bytes: &[u8; COMMAND_SIZE] = data.try_into().expect("length checked");
                let (opcode, arguments) = decode_words(bytes);
                let command = SingleCommand::from_opcode(opcode).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("virtual board does not know single command {opcode:#06x}"),
                    )
                })?;
                self.handle_single(command, arguments);
                Ok(())
            }
            PACKET_SIZE => {
                self.packets_received += 1;
                for bytes in data.as_chunks::<COMMAND_SIZE>().0 {
                    let (opcode, arguments) = decode_words(bytes);
                    if opcode < 0x8000 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("single command {opcode:#06x} inside a list packet"),
                        ));
                    }
                    self.list.push_back((opcode, arguments));
                }
                Ok(())
            }
            other => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("a write must be 12 or 3072 bytes, not {other}"),
            )),
        }
    }

    fn read_reply(&mut self, _timeout: Duration) -> io::Result<[u8; REPLY_SIZE]> {
        if self.unplugged {
            return Err(Self::unplugged_error());
        }
        let index = self.reads;
        self.reads += 1;
        let reply = self.replies.pop_front();
        if self.lose_reply_at == Some(index) {
            self.lose_reply_at = None;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "injected lost reply",
            ));
        }
        reply.ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "no reply is waiting"))
    }
}

/// The marking output port bit is high.
pub fn marking_bit_set(port_bits: u16) -> bool {
    port_bits & (1 << PORT_BIT_MARKING) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jcz::protocol::{empty_packet, encode_list, encode_single};

    const TIMEOUT: Duration = Duration::from_millis(10);

    fn single(board: &mut VirtualLmcBoard, command: SingleCommand, arguments: &[u16]) -> JczReply {
        board
            .write(&encode_single(command, arguments), TIMEOUT)
            .unwrap();
        JczReply::parse(&board.read_reply(TIMEOUT).unwrap())
    }

    fn packet(commands: &[[u8; COMMAND_SIZE]]) -> Vec<u8> {
        let mut packet = empty_packet();
        for (index, command) in commands.iter().enumerate() {
            packet[index * COMMAND_SIZE..(index + 1) * COMMAND_SIZE].copy_from_slice(command);
        }
        packet
    }

    fn marking_packet() -> Vec<u8> {
        packet(&[
            encode_list(ListCommand::ReadyMark, &[]),
            encode_list(ListCommand::WritePort, &[1]),
            encode_list(ListCommand::QSwitchPeriod, &[667]),
            encode_list(ListCommand::MarkCurrent, &[1638]),
            encode_list(ListCommand::JumpTo, &[100, 100, 0, 10]),
            encode_list(ListCommand::MarkTo, &[200, 100, 0, 100]),
            encode_list(ListCommand::MarkTo, &[200, 200, 0, 100]),
            encode_list(ListCommand::WritePort, &[0]),
            encode_list(ListCommand::EndOfList, &[]),
        ])
    }

    #[test]
    fn identity_and_status_replies() {
        let mut board = VirtualLmcBoard::new();
        let serial = single(&mut board, SingleCommand::GetSerialNo, &[]);
        assert_eq!(serial.0, board.serial());
        let version = single(&mut board, SingleCommand::GetVersion, &[]);
        assert!(version.is_ready());
        assert!(!version.is_busy());
        assert!(board.is_dark());
    }

    #[test]
    fn timed_points_respect_the_poll_budget_and_finish_at_the_last_jump() {
        let mut board = VirtualLmcBoard::new();
        let words = packet(&[
            encode_list(ListCommand::JumpTo, &[100, 200, 0, 100]),
            encode_list(ListCommand::LaserOnPoint, &[60_000]),
            encode_list(ListCommand::LaserOnPoint, &[20]),
            encode_list(ListCommand::EndOfList, &[]),
        ]);
        board.write(&words, TIMEOUT).unwrap();
        assert!(!single(&mut board, SingleCommand::ExecuteList, &[]).is_busy());
        assert_eq!(board.position(), FieldPoint::new(100, 200));
        assert_eq!(board.delay_units(), 60_020);
        assert_eq!(board.marks().len(), 2);
        assert!(board.is_dark());
    }

    #[test]
    fn a_list_runs_on_execute_and_records_marks() {
        let mut board = VirtualLmcBoard::new();
        single(&mut board, SingleCommand::FiberSetMo, &[1]);
        board.write(&marking_packet(), TIMEOUT).unwrap();
        assert!(board.marks().is_empty(), "nothing runs before execute");
        let status = single(&mut board, SingleCommand::ExecuteList, &[]);
        assert!(!status.is_busy());
        assert_eq!(board.marks().len(), 2);
        assert_eq!(board.jumps(), 1);
        let mark = board.marks()[0];
        assert_eq!(mark.from, FieldPoint::new(100, 100));
        assert_eq!(mark.to, FieldPoint::new(200, 100));
        assert!(mark.mo_open);
        assert!(marking_bit_set(mark.port_bits));
        assert_eq!(mark.current, Some(1638));
        assert_eq!(mark.qswitch_period, Some(667));
        // The oscillator is still open until the host closes it.
        assert!(!board.is_dark());
        single(&mut board, SingleCommand::FiberSetMo, &[0]);
        assert!(board.is_dark());
    }

    #[test]
    fn execution_can_be_observed_part_way_and_stopped() {
        let mut board = VirtualLmcBoard::new();
        board.set_commands_per_poll(6);
        board.write(&marking_packet(), TIMEOUT).unwrap();
        let status = single(&mut board, SingleCommand::ExecuteList, &[]);
        assert!(status.is_busy());
        assert_eq!(board.marks().len(), 1);
        single(&mut board, SingleCommand::StopExecute, &[]);
        let status = single(&mut board, SingleCommand::GetVersion, &[]);
        assert!(!status.is_busy());
        assert_eq!(board.marks().len(), 1, "nothing runs after a stop");
        assert_eq!(board.pending_list_commands(), 0);
    }

    #[test]
    fn pause_holds_the_list_and_resume_continues_it() {
        let mut board = VirtualLmcBoard::new();
        board.set_commands_per_poll(6);
        board.write(&marking_packet(), TIMEOUT).unwrap();
        single(&mut board, SingleCommand::ExecuteList, &[]);
        single(&mut board, SingleCommand::StopList, &[]);
        for _ in 0..3 {
            let status = single(&mut board, SingleCommand::GetVersion, &[]);
            assert!(status.is_busy());
        }
        assert_eq!(board.marks().len(), 1);
        single(&mut board, SingleCommand::RestartList, &[]);
        let status = single(&mut board, SingleCommand::GetVersion, &[]);
        assert!(!status.is_busy());
        assert_eq!(board.marks().len(), 2);
    }

    #[test]
    fn the_board_stops_being_ready_when_its_list_is_full() {
        let mut board = VirtualLmcBoard::new();
        for _ in 0..8 {
            assert!(single(&mut board, SingleCommand::GetVersion, &[]).is_ready());
            board
                .write(
                    &packet(&[encode_list(ListCommand::JumpTo, &[1, 1, 0, 1]); 256]),
                    TIMEOUT,
                )
                .unwrap();
        }
        assert!(!single(&mut board, SingleCommand::GetVersion, &[]).is_ready());
        assert_eq!(board.packets_received(), 8);
    }

    #[test]
    fn injected_faults() {
        let mut board = VirtualLmcBoard::new();
        board.fail_write_after(1);
        single(&mut board, SingleCommand::GetVersion, &[]);
        let error = board
            .write(&encode_single(SingleCommand::FiberSetMo, &[1]), TIMEOUT)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert!(!board.mo_open(), "a failed write is not applied");

        board.lose_reply_after(0);
        board
            .write(&encode_single(SingleCommand::FiberSetMo, &[1]), TIMEOUT)
            .unwrap();
        assert_eq!(
            board.read_reply(TIMEOUT).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(
            board.mo_open(),
            "the command behind a lost reply was applied"
        );

        board.set_never_ready(true);
        assert!(!single(&mut board, SingleCommand::GetVersion, &[]).is_ready());
        board.set_stuck_busy(true);
        assert!(single(&mut board, SingleCommand::GetVersion, &[]).is_busy());

        board.unplug();
        assert!(
            board
                .write(&encode_single(SingleCommand::GetVersion, &[]), TIMEOUT)
                .is_err()
        );
        assert!(board.read_reply(TIMEOUT).is_err());
    }

    #[test]
    fn malformed_writes_are_rejected() {
        let mut board = VirtualLmcBoard::new();
        assert!(board.write(&[0; 5], TIMEOUT).is_err());
        assert!(
            board
                .write(&encode_list(ListCommand::MarkTo, &[1, 1]), TIMEOUT)
                .is_err()
        );
        let mut bad_packet = empty_packet();
        bad_packet[..COMMAND_SIZE].copy_from_slice(&encode_single(SingleCommand::FiberSetMo, &[1]));
        assert!(board.write(&bad_packet, TIMEOUT).is_err());
        // A correction line is the one single command with no reply.
        board
            .write(
                &encode_single(SingleCommand::WriteCorLine, &[1, 2, 0]),
                TIMEOUT,
            )
            .unwrap();
        assert!(board.read_reply(TIMEOUT).is_err());
        assert_eq!(board.correction_lines(), 1);
    }

    #[test]
    fn uv_words_are_recorded_and_early_end_of_list_stops_queued_packets() {
        let mut board = VirtualLmcBoard::new();
        let uv_packet = packet(&[
            encode_list(ListCommand::ReadyMark, &[]),
            encode_list(ListCommand::WritePort, &[1]),
            encode_list(ListCommand::MarkFrequency, &[333]),
            encode_list(ListCommand::SetCo2Fpk, &[67, 67]),
            encode_list(ListCommand::MarkPowerRatio, &[0x0190]),
            encode_list(ListCommand::JumpTo, &[100, 100, 0, 10]),
            encode_list(ListCommand::MarkTo, &[200, 100, 0, 100]),
            encode_list(ListCommand::EndOfList, &[]),
        ]);
        // A second packet queued behind a padded EndOfList must not execute,
        // matching physical JCZ board behavior observed on Omni 1 captures.
        let second_packet = packet(&[
            encode_list(ListCommand::JumpTo, &[300, 300, 0, 10]),
            encode_list(ListCommand::MarkTo, &[400, 300, 0, 100]),
            encode_list(ListCommand::EndOfList, &[]),
        ]);
        board.write(&uv_packet, TIMEOUT).unwrap();
        board.write(&second_packet, TIMEOUT).unwrap();
        let status = single(&mut board, SingleCommand::ExecuteList, &[]);
        assert!(!status.is_busy());
        assert_eq!(board.marks().len(), 1);
        let mark = board.marks()[0];
        assert!(!mark.mo_open);
        assert_eq!(mark.current, None);
        assert_eq!(mark.qswitch_period, None);
        assert_eq!(mark.mark_frequency, Some(333));
        assert_eq!(mark.co2_fpk, Some([67, 67]));
        assert_eq!(mark.power_ratio, Some(0x0190));
    }

    #[test]
    fn read_port_returns_static_and_scripted_input_masks() {
        let mut board = VirtualLmcBoard::new();
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            0
        );
        board.set_input_bit(3, true);
        board.set_input_bit(12, true);
        assert_eq!(board.input_port_bits(), (1 << 3) | (1 << 12));
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            (1 << 3) | (1 << 12)
        );
        board.set_input_bit(3, false);
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            1 << 12
        );

        board.queue_input_port_changes([0x0001, 0x0003, 0x0000]);
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            0x0001
        );
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            0x0003
        );
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            0x0000
        );
        // Once the queue is drained, ReadPort keeps returning the last mask.
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            0x0000
        );
        // Reset clears outputs but does not erase external physical input pin states.
        board.set_input_port_bits(0x0040);
        single(&mut board, SingleCommand::Reset, &[]);
        assert_eq!(
            single(&mut board, SingleCommand::ReadPort, &[]).port_mask(),
            0x0040
        );
    }
}
