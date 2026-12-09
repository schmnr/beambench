//! Read the G3's status over USB with the controller's own frames, with no
//! vendor library. This is what macOS and Linux use.
//!
//! Reads are implemented as one-off reads and as the status poll of a desktop
//! connection. One 20-byte request on the control pipe gets one 40-byte
//! reply. Every field decoded here was compared with what the Windows
//! controller library reported for the same reply on one Gweike G3 Ultra, in
//! the idle, running, paused and stopped states.
//!
//! The only command that changes anything is Stop.
// Windows reaches the controller through its library, so the reader is unused there.
#![cfg_attr(windows, allow(dead_code))]

use super::sdk::{BoardStatus, ListState, PortLevels};
use std::io;

const FRAME: usize = 20;
const STATUS_REQUEST: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xaf,
];
/// Stops the list that is running and switches laser output off. The Windows
/// controller library sends this same frame for its stop call and for its
/// output-off call, on an idle controller and on one that runs a list.
const STOP_REQUEST: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x10, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xba,
];
const STOP_ACK: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xba,
];
/// Status reads after a stop, a short pause apart: about one second.
const IDLE_READS: usize = 50;
const STATUS_REPLY: usize = 40;
const STATUS_REPLY_HEADER: [u8; 8] = [0xfe, 0xff, 0, 40, 0x80, 1, 0xaa, 0x05];
/// A controller that has just been powered answers the first request with one
/// unrelated frame before the status reply.
const REPLY_ATTEMPTS: usize = 3;

/// The control pipe of one opened controller.
trait ControlPipe {
    fn send(&mut self, frame: &[u8; FRAME]) -> io::Result<()>;
    /// One bulk packet from the controller, or `TimedOut` when it sent none.
    fn receive(&mut self) -> io::Result<Vec<u8>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StatusReply {
    /// 1 while the controller can accept a job, 0 while a list runs or is paused.
    ready: bool,
    activity: u8,
    /// Free 4 KiB buffer blocks. Compared with the library's count while lists
    /// were loading, down to 162 free.
    free_4k_blocks: u8,
    inputs: u32,
    outputs: u32,
}

impl StatusReply {
    fn parse(frame: &[u8]) -> Option<Self> {
        if frame.len() != STATUS_REPLY
            || frame[..8] != STATUS_REPLY_HEADER
            || frame[STATUS_REPLY - 1] != STATUS_REQUEST[FRAME - 1]
            || frame[18] > 1
        {
            return None;
        }
        let word = |at: usize| {
            u32::from_be_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]])
        };
        Some(Self {
            ready: frame[18] == 1,
            activity: frame[10],
            // Ten bits, of which the library reports the upper eight.
            free_4k_blocks: u8::try_from(u16::from_be_bytes([frame[20], frame[21]]) >> 2).ok()?,
            inputs: word(22),
            outputs: word(26),
        })
    }

    /// Activity 0 is a controller no software has used since power-on, 1 is
    /// idle, 3 and 4 are a list that was started, 6 is a paused list. A
    /// combination that was never observed is reported, not guessed.
    fn list_state(self) -> Result<ListState, String> {
        match (self.ready, self.activity) {
            (true, 0 | 1 | 3) => Ok(ListState::Idle),
            (false, 3 | 4) => Ok(ListState::Running),
            (false, 6) => Ok(ListState::Paused),
            (ready, activity) => Err(format!(
                "The G3 reported a state Beam Bench does not know yet (ready {}, activity {activity}).",
                u8::from(ready)
            )),
        }
    }

    fn board(self) -> Result<BoardStatus, String> {
        Ok(BoardStatus {
            connected: true,
            cache_ready: self.ready,
            free_4k_blocks: self.free_4k_blocks,
            list_state: Some(self.list_state()?),
        })
    }
}

/// A reply left over from an earlier request that timed out must not be taken
/// for the answer to the next one.
fn discard_old_replies(pipe: &mut impl ControlPipe) -> Result<(), String> {
    loop {
        match pipe.receive() {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::TimedOut => return Ok(()),
            Err(error) => return Err(format!("Reading the G3 over USB failed: {error}")),
        }
    }
}

fn query_status(pipe: &mut impl ControlPipe) -> Result<StatusReply, String> {
    discard_old_replies(pipe)?;
    pipe.send(&STATUS_REQUEST)
        .map_err(|error| format!("Sending the G3 status request failed: {error}"))?;
    for _ in 0..REPLY_ATTEMPTS {
        let frame = pipe
            .receive()
            .map_err(|error| format!("The G3 did not answer the status request: {error}"))?;
        if let Some(reply) = StatusReply::parse(&frame) {
            return Ok(reply);
        }
    }
    Err("The G3 answered, but not with a status reply.".into())
}

/// Send Stop and require the controller's acknowledgement.
fn stop_with(pipe: &mut impl ControlPipe) -> Result<(), String> {
    // A fault while clearing old replies must not keep the stop from going out.
    let _ = discard_old_replies(pipe);
    pipe.send(&STOP_REQUEST)
        .map_err(|error| format!("Sending Stop to the G3 failed: {error}"))?;
    for _ in 0..REPLY_ATTEMPTS {
        let frame = pipe
            .receive()
            .map_err(|error| format!("The G3 did not acknowledge Stop: {error}"))?;
        if frame == STOP_ACK {
            return Ok(());
        }
    }
    Err("The G3 answered, but did not acknowledge Stop.".into())
}

/// After an acknowledged stop the controller must report that it is idle and
/// ready. A read that fails ends the wait: the stop is then unconfirmed.
fn confirm_idle(
    mut read: impl FnMut() -> Result<StatusReply, String>,
    pause: impl Fn(),
) -> Result<BoardStatus, String> {
    for attempt in 0..IDLE_READS {
        if attempt > 0 {
            pause();
        }
        let reply = read()?;
        if reply.ready && reply.list_state() == Ok(ListState::Idle) {
            return reply.board();
        }
    }
    Err("The G3 did not confirm idle after stop.".into())
}

fn status_with(pipe: &mut impl ControlPipe) -> Result<BoardStatus, String> {
    query_status(pipe)?.board()
}

fn ports_with(pipe: &mut impl ControlPipe) -> Result<PortLevels, String> {
    let reply = query_status(pipe)?;
    Ok(PortLevels {
        input_mask: reply.inputs,
        output_mask: reply.outputs,
        board_after_read: reply.board()?,
    })
}

/// A port read for the connected desktop session. The controller must be idle.
fn idle_ports_with(pipe: &mut impl ControlPipe) -> Result<PortLevels, String> {
    let levels = ports_with(pipe)?;
    let board = &levels.board_after_read;
    if !board.cache_ready || board.list_state != Some(ListState::Idle) {
        return Err("The G3 must be idle to compare its inputs.".into());
    }
    Ok(levels)
}

/// True where this build can read the G3 without the Windows controller library.
pub const fn supported() -> bool {
    cfg!(not(windows))
}

pub use usb::{
    begin_session, end_session, poll_session, read_port_levels, read_session_ports, read_status,
    stop_session,
};

#[cfg(windows)]
mod usb {
    use crate::bsl::sdk::{BoardStatus, PortLevels};

    const UNAVAILABLE: &str = "The LCS2 runtime requires 64-bit x86 Windows.";

    pub fn read_status() -> Result<BoardStatus, String> {
        Err(UNAVAILABLE.into())
    }
    pub fn read_port_levels() -> Result<PortLevels, String> {
        Err(UNAVAILABLE.into())
    }
    pub fn begin_session(_port: &str) -> Result<BoardStatus, String> {
        Err(UNAVAILABLE.into())
    }
    pub fn end_session() {}
    pub fn poll_session(_port: &str) -> Result<Option<BoardStatus>, String> {
        Err(UNAVAILABLE.into())
    }
    pub fn read_session_ports(_port: &str) -> Result<PortLevels, String> {
        Err(UNAVAILABLE.into())
    }
    pub fn stop_session(_port: &str) -> Result<BoardStatus, String> {
        Err("Beam Bench cannot stop the G3 from this computer.".into())
    }
}

#[cfg(not(windows))]
mod usb {
    use super::{
        ControlPipe, FRAME, confirm_idle, idle_ports_with, ports_with, query_status, status_with,
        stop_with,
    };
    use crate::bsl::sdk::{BoardStatus, PortLevels};
    use crate::usb_identity::{GalvoUsbBoardHint, native_identity};
    use nusb::{
        Endpoint, MaybeFuture,
        descriptors::TransferType,
        transfer::{Buffer, Bulk, In, Out, TransferError},
    };
    use std::{
        io,
        sync::{Mutex, MutexGuard, TryLockError},
        time::Duration,
    };

    const COMMAND_OUT: u8 = 0x06;
    const STATUS_IN: u8 = 0x88;
    const TIMEOUT: Duration = Duration::from_millis(750);
    /// Long enough for a reply that is already on its way, short enough that a
    /// status read stays quick.
    const DRAIN_TIMEOUT: Duration = Duration::from_millis(30);
    const BUSY: &str = "Another G3 read is in progress.";

    /// The connection the desktop holds, or none between one-off reads.
    struct Session {
        port: String,
        /// Dropped after a USB failure and reopened by the next read, so a
        /// controller that is plugged back into the same port is found again.
        pipe: Option<UsbPipe>,
    }

    /// One exchange at a time. A second claim of the interface would fail.
    static CONTROLLER: Mutex<Option<Session>> = Mutex::new(None);

    fn lock() -> Option<MutexGuard<'static, Option<Session>>> {
        match CONTROLLER.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    struct UsbPipe {
        out: Endpoint<Bulk, Out>,
        input: Endpoint<Bulk, In>,
        /// A request was sent in this exchange, so a reply is due.
        sent: bool,
        /// The last exchange ended with its reply read, so nothing is pending.
        settled: bool,
        /// A transfer failed. The pipe must be reopened.
        broken: bool,
    }

    fn transfer_error(error: TransferError) -> io::Error {
        match error {
            TransferError::Cancelled => io::Error::new(io::ErrorKind::TimedOut, "timed out"),
            TransferError::Disconnected => {
                io::Error::new(io::ErrorKind::NotConnected, "the G3 was unplugged")
            }
            other => io::Error::other(other.to_string()),
        }
    }

    impl ControlPipe for UsbPipe {
        fn send(&mut self, frame: &[u8; FRAME]) -> io::Result<()> {
            let done = self
                .out
                .transfer_blocking(Buffer::from(&frame[..]), TIMEOUT);
            self.sent = true;
            self.broken = true;
            done.status.map_err(transfer_error)?;
            if done.actual_len != FRAME {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "short USB write"));
            }
            self.broken = false;
            Ok(())
        }

        fn receive(&mut self) -> io::Result<Vec<u8>> {
            let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "timed out");
            if !self.sent && self.settled {
                return Err(timed_out());
            }
            let timeout = if self.sent { TIMEOUT } else { DRAIN_TIMEOUT };
            // An IN transfer must ask for a whole number of USB packets.
            let size = self.input.max_packet_size().max(64);
            let done = self.input.transfer_blocking(Buffer::new(size), timeout);
            if let Err(error) = done.status.map_err(transfer_error) {
                // Nothing to drain is the normal case. Anything else is a fault.
                self.broken |= self.sent || error.kind() != io::ErrorKind::TimedOut;
                return Err(error);
            }
            let mut data = done.buffer.into_vec();
            data.truncate(done.actual_len);
            Ok(data)
        }
    }

    /// Open the controller on `port`, or the only connected one.
    fn open(port: Option<&str>) -> Result<UsbPipe, String> {
        let mut boards: Vec<_> = nusb::list_devices()
            .wait()
            .map_err(|error| format!("USB enumeration failed: {error}"))?
            .filter(|info| {
                let board = native_identity(info, GalvoUsbBoardHint::Bsl);
                board.is_sea_laser() && port.is_none_or(|port| board.port_path() == port)
            })
            .collect();
        let info = match (boards.len(), port) {
            (0, None) => return Err("No G3 controller is connected over USB.".into()),
            (0, Some(_)) => return Err("The selected G3 controller is not connected.".into()),
            (1, _) => boards.remove(0),
            (found, _) => {
                return Err(format!(
                    "{found} G3 controllers are connected. Connect only one."
                ));
            }
        };
        let device = info
            .open()
            .wait()
            .map_err(|error| format!("Opening the G3 over USB failed: {error}"))?;
        let config = device
            .active_configuration()
            .map_err(|error| format!("Reading the G3 USB layout failed: {error}"))?;
        let expected = config.interface_alt_settings().any(|i| {
            i.interface_number() == 0
                && i.alternate_setting() == 0
                && i.class() == 0xff
                && [COMMAND_OUT, STATUS_IN].iter().all(|&address| {
                    i.endpoints()
                        .any(|e| e.address() == address && e.transfer_type() == TransferType::Bulk)
                })
        });
        if !expected {
            return Err("This controller's USB layout is not the one Beam Bench knows.".into());
        }
        let interface = device.claim_interface(0).wait().map_err(|error| {
            format!("The G3 is in use by another program, or USB access was refused: {error}")
        })?;
        let endpoint = |error: nusb::Error| format!("Opening the G3 control pipe failed: {error}");
        Ok(UsbPipe {
            out: interface
                .endpoint::<Bulk, Out>(COMMAND_OUT)
                .map_err(endpoint)?,
            input: interface
                .endpoint::<Bulk, In>(STATUS_IN)
                .map_err(endpoint)?,
            sent: false,
            settled: false,
            broken: false,
        })
    }

    fn exchange<T>(
        pipe: &mut UsbPipe,
        read: impl FnOnce(&mut UsbPipe) -> Result<T, String>,
    ) -> Result<T, String> {
        pipe.sent = false;
        let result = read(pipe);
        pipe.settled = result.is_ok();
        result
    }

    impl Session {
        fn exchange<T>(
            &mut self,
            read: impl FnOnce(&mut UsbPipe) -> Result<T, String>,
        ) -> Result<T, String> {
            let pipe = match &mut self.pipe {
                Some(pipe) => pipe,
                closed => closed.insert(open(Some(&self.port))?),
            };
            let result = exchange(pipe, read);
            if pipe.broken {
                self.pipe = None;
            }
            result
        }
    }

    /// One read outside a connection. It goes through the desktop's connection
    /// when there is one, because that connection holds the USB interface.
    fn once<T>(read: impl FnOnce(&mut UsbPipe) -> Result<T, String>) -> Result<T, String> {
        let mut controller = lock().ok_or(BUSY)?;
        match controller.as_mut() {
            Some(session) => session.exchange(read),
            None => exchange(&mut open(None)?, read),
        }
    }

    /// A read on the desktop's connection. `None` while another read holds it.
    fn in_session<T>(
        port: &str,
        read: impl FnOnce(&mut UsbPipe) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let Some(mut controller) = lock() else {
            return Ok(None);
        };
        match controller.as_mut().filter(|session| session.port == port) {
            Some(session) => session.exchange(read).map(Some),
            None => Err("The G3 connection is closed.".into()),
        }
    }

    pub fn read_status() -> Result<BoardStatus, String> {
        once(status_with)
    }

    pub fn read_port_levels() -> Result<PortLevels, String> {
        once(ports_with)
    }

    /// Open the controller on `port` and keep it for the desktop connection.
    pub fn begin_session(port: &str) -> Result<BoardStatus, String> {
        let mut controller = lock().ok_or(BUSY)?;
        if controller.is_some() {
            return Err("Another G3 session owns the controller.".into());
        }
        let mut pipe = open(Some(port))?;
        let board = exchange(&mut pipe, status_with)?;
        *controller = Some(Session {
            port: port.to_owned(),
            pipe: Some(pipe),
        });
        Ok(board)
    }

    pub fn end_session() {
        *CONTROLLER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// `None` while another read holds the connection.
    pub fn poll_session(port: &str) -> Result<Option<BoardStatus>, String> {
        in_session(port, status_with)
    }

    pub fn read_session_ports(port: &str) -> Result<PortLevels, String> {
        in_session(port, idle_ports_with)?.ok_or_else(|| BUSY.into())
    }

    /// Stop the controller of the desktop's connection and wait for it to
    /// report idle. A stop waits for a read in progress, it is never refused
    /// as busy.
    pub fn stop_session(port: &str) -> Result<BoardStatus, String> {
        let mut controller = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
        let session = controller
            .as_mut()
            .filter(|session| session.port == port)
            .ok_or("The G3 connection is closed.")?;
        // A stop that was sent twice is still a stop. The second try reopens
        // the controller when the first one lost it.
        session
            .exchange(stop_with)
            .or_else(|_| session.exchange(stop_with))?;
        confirm_idle(
            || session.exchange(query_status),
            || std::thread::sleep(Duration::from_millis(20)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// The idle reply of one G3, with all inputs high and output 1 set.
    const IDLE: [u8; STATUS_REPLY] = [
        0xfe, 0xff, 0, 40, 0x80, 1, 0xaa, 0x05, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 3, 0xff, 0xff,
        0xff, 0xff, 0xff, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xaf,
    ];
    /// What a controller sends once, before its first status reply after power-on.
    const POWER_ON_FRAME: [u8; FRAME] = [
        0xfe, 0xff, 0, 20, 0xff, 0xf3, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xfe,
    ];

    fn reply(ready: u8, activity: u8) -> Vec<u8> {
        let mut frame = IDLE;
        (frame[18], frame[10]) = (ready, activity);
        frame.to_vec()
    }

    #[derive(Default)]
    struct FakePipe {
        /// Left in the pipe by an earlier request.
        stale: VecDeque<io::Result<Vec<u8>>>,
        answers: VecDeque<io::Result<Vec<u8>>>,
        sent: Vec<[u8; FRAME]>,
        fail_send: bool,
    }

    impl FakePipe {
        fn answering(answers: impl IntoIterator<Item = Vec<u8>>) -> Self {
            Self {
                answers: answers.into_iter().map(Ok).collect(),
                ..Self::default()
            }
        }
    }

    impl ControlPipe for FakePipe {
        fn send(&mut self, frame: &[u8; FRAME]) -> io::Result<()> {
            self.sent.push(*frame);
            if self.fail_send {
                Err(io::Error::new(io::ErrorKind::NotConnected, "unplugged"))
            } else {
                Ok(())
            }
        }
        fn receive(&mut self) -> io::Result<Vec<u8>> {
            let timed_out = || Err(io::Error::new(io::ErrorKind::TimedOut, "timed out"));
            if self.sent.is_empty() {
                return self.stale.pop_front().unwrap_or_else(timed_out);
            }
            self.answers.pop_front().unwrap_or_else(timed_out)
        }
    }

    #[test]
    fn decodes_the_states_that_were_compared_with_the_controller_library() {
        for (ready, activity, cache_ready, list) in [
            (1, 0, true, ListState::Idle),
            (1, 1, true, ListState::Idle),
            (1, 3, true, ListState::Idle),
            (0, 3, false, ListState::Running),
            (0, 4, false, ListState::Running),
            (0, 6, false, ListState::Paused),
        ] {
            let board = status_with(&mut FakePipe::answering([reply(ready, activity)])).unwrap();
            assert!(board.connected);
            assert_eq!(
                (board.cache_ready, board.list_state, board.free_4k_blocks),
                (cache_ready, Some(list), 255),
                "ready {ready}, activity {activity}"
            );
        }
    }

    #[test]
    fn reports_a_state_it_has_not_seen_and_does_not_call_it_idle() {
        for (ready, activity) in [(1, 6), (1, 4), (0, 0), (0, 1), (1, 9), (0, 9)] {
            let error =
                status_with(&mut FakePipe::answering([reply(ready, activity)])).unwrap_err();
            assert!(error.contains(&format!("activity {activity}")), "{error}");
        }
    }

    #[test]
    fn counts_free_buffer_blocks_from_both_bytes() {
        for (high, low, blocks) in [
            (0x03, 0xff, 255),
            (0x03, 0x4d, 211),
            (0x02, 0x89, 162),
            (0, 0, 0),
        ] {
            let mut frame = IDLE;
            (frame[20], frame[21]) = (high, low);
            let board = status_with(&mut FakePipe::answering([frame.to_vec()])).unwrap();
            assert_eq!(board.free_4k_blocks, blocks);
        }
        // More than ten bits is not a count this reply can hold.
        let mut frame = IDLE;
        frame[20] = 0x04;
        assert_eq!(StatusReply::parse(&frame), None);
    }

    #[test]
    fn a_connected_port_read_needs_an_idle_controller() {
        let idle = idle_ports_with(&mut FakePipe::answering([IDLE.to_vec()])).unwrap();
        assert_eq!((idle.input_mask, idle.output_mask), (0xffff_ffff, 1));
        for (ready, activity) in [(0, 3), (0, 6)] {
            let error =
                idle_ports_with(&mut FakePipe::answering([reply(ready, activity)])).unwrap_err();
            assert_eq!(error, "The G3 must be idle to compare its inputs.");
        }
    }

    #[test]
    fn reads_inputs_and_outputs_from_the_same_reply() {
        let mut frame = IDLE;
        frame[25] = 0x7f; // input 8 low
        frame[29] = 0x11; // outputs 1 and 5 set
        let mut pipe = FakePipe::answering([frame.to_vec()]);
        let ports = ports_with(&mut pipe).unwrap();
        assert_eq!((ports.input_mask, ports.output_mask), (0xffff_ff7f, 0x11));
        assert_eq!(ports.board_after_read.list_state, Some(ListState::Idle));
        assert_eq!(pipe.sent, [STATUS_REQUEST]);
    }

    #[test]
    fn skips_the_power_on_frame_and_discards_a_stale_reply() {
        let mut pipe = FakePipe::answering([POWER_ON_FRAME.to_vec(), reply(1, 0)]);
        // An old "running" reply must not be returned for this request.
        pipe.stale.push_back(Ok(reply(0, 3)));
        let board = status_with(&mut pipe).unwrap();
        assert_eq!(board.list_state, Some(ListState::Idle));
        assert_eq!(pipe.sent.len(), 1);
    }

    #[test]
    fn rejects_frames_that_are_not_a_whole_status_reply() {
        let mut wrong_opcode = IDLE;
        wrong_opcode[7] = 0x07;
        let mut wrong_end = IDLE;
        wrong_end[39] = 0;
        let mut wrong_ready = IDLE;
        wrong_ready[18] = 2;
        for frame in [
            wrong_opcode.to_vec(),
            wrong_end.to_vec(),
            wrong_ready.to_vec(),
            IDLE[..39].to_vec(),
            STATUS_REQUEST.to_vec(),
            Vec::new(),
        ] {
            assert_eq!(StatusReply::parse(&frame), None);
        }
        let junk = || POWER_ON_FRAME.to_vec();
        let error = status_with(&mut FakePipe::answering([
            junk(),
            junk(),
            junk(),
            reply(1, 1),
        ]))
        .unwrap_err();
        assert_eq!(error, "The G3 answered, but not with a status reply.");
    }

    #[test]
    fn stop_sends_the_one_stop_frame_and_needs_its_acknowledgement() {
        let mut pipe = FakePipe::answering([POWER_ON_FRAME.to_vec(), STOP_ACK.to_vec()]);
        // An acknowledgement of an earlier stop does not count for this one.
        pipe.stale.push_back(Ok(STOP_ACK.to_vec()));
        stop_with(&mut pipe).unwrap();
        assert_eq!(pipe.sent, [STOP_REQUEST]);
        assert!(pipe.answers.is_empty());

        let mut refused = STOP_ACK;
        refused[9] = 1;
        for answer in [
            refused.to_vec(),
            IDLE.to_vec(),
            STOP_REQUEST.to_vec(),
            STOP_ACK[..19].to_vec(),
        ] {
            let error = stop_with(&mut FakePipe::answering([
                answer.clone(),
                answer.clone(),
                answer,
            ]))
            .unwrap_err();
            assert_eq!(error, "The G3 answered, but did not acknowledge Stop.");
        }
        let error = stop_with(&mut FakePipe::default()).unwrap_err();
        assert!(
            error.starts_with("The G3 did not acknowledge Stop"),
            "{error}"
        );
        let mut unplugged = FakePipe {
            fail_send: true,
            ..FakePipe::default()
        };
        let error = stop_with(&mut unplugged).unwrap_err();
        assert!(
            error.starts_with("Sending Stop to the G3 failed"),
            "{error}"
        );
    }

    #[test]
    fn stop_goes_out_even_when_old_replies_cannot_be_cleared() {
        let mut pipe = FakePipe::answering([STOP_ACK.to_vec()]);
        pipe.stale.push_back(Err(io::Error::other("pipe stalled")));
        stop_with(&mut pipe).unwrap();
        assert_eq!(pipe.sent, [STOP_REQUEST]);
    }

    fn status(ready: u8, activity: u8) -> Result<StatusReply, String> {
        Ok(StatusReply::parse(&reply(ready, activity)).unwrap())
    }

    #[test]
    fn a_stop_is_confirmed_only_by_an_idle_and_ready_controller() {
        use std::cell::Cell;
        // Still running, then a state that is not known, then idle.
        let mut replies = VecDeque::from([status(0, 3), status(0, 1), status(1, 1)]);
        let pauses = Cell::new(0);
        let board = confirm_idle(
            || replies.pop_front().unwrap(),
            || pauses.set(pauses.get() + 1),
        )
        .unwrap();
        assert_eq!(
            (board.cache_ready, board.list_state),
            (true, Some(ListState::Idle))
        );
        assert_eq!(pauses.get(), 2);

        let reads = Cell::new(0);
        let error = confirm_idle(
            || {
                reads.set(reads.get() + 1);
                status(0, 6)
            },
            || {},
        )
        .unwrap_err();
        assert_eq!(error, "The G3 did not confirm idle after stop.");
        assert_eq!(reads.get(), IDLE_READS);

        // A read that fails is not waited out.
        let reads = Cell::new(0);
        let error = confirm_idle(
            || {
                reads.set(reads.get() + 1);
                Err("unplugged".into())
            },
            || {},
        )
        .unwrap_err();
        assert_eq!((error.as_str(), reads.get()), ("unplugged", 1));
    }

    #[test]
    fn a_silent_or_unplugged_controller_is_an_error() {
        let error = status_with(&mut FakePipe::default()).unwrap_err();
        assert!(
            error.starts_with("The G3 did not answer the status request"),
            "{error}"
        );
        let mut unplugged = FakePipe {
            fail_send: true,
            ..FakePipe::default()
        };
        let error = status_with(&mut unplugged).unwrap_err();
        assert!(
            error.starts_with("Sending the G3 status request failed"),
            "{error}"
        );
        // A failure while clearing old replies is reported before anything is sent.
        let mut broken = FakePipe::answering([reply(1, 1)]);
        broken
            .stale
            .push_back(Err(io::Error::other("pipe stalled")));
        let error = status_with(&mut broken).unwrap_err();
        assert!(
            error.starts_with("Reading the G3 over USB failed"),
            "{error}"
        );
        assert!(broken.sent.is_empty());
    }
}
