//! Talk to the laser over USB with the controller's own frames, with no vendor
//! library. Every system uses this.
//!
//! Reads are implemented as one-off reads and as the status poll of a desktop
//! connection. One 20-byte request on the control pipe gets one 40-byte
//! reply. Every field decoded here was compared with what the Windows
//! controller library reported for the same reply on one Gweike G3 Ultra, in
//! the idle, running, paused and stopped states.
//!
//! Six things here change the controller's state: Stop, a list that holds
//! nothing but waits, which is how Stop is tested, one step of the focus lift,
//! a frame that traces a job's outline, a marking job, and the camera work
//! light. Lists travel on a second pipe. The controller runs a list as it arrives, once it has been
//! told that lists may run.

pub mod diagnostics;
pub mod e3;
use super::sdk::{BoardStatus, ListState, PortLevels, list_delay_chunks};
use super::work_light::{self, BslWorkLight};
use std::{io, time::Duration};

mod frame;
pub use frame::LiveOutline;
mod job;
mod lift;
mod records;

pub use job::{EncodedJob, JobRun, LIFT_FAILED};

/// What became of a move of the focus lift.
#[derive(Debug)]
pub struct LiftMove {
    /// The pulses left to where the lift was sent, fewer than its smallest
    /// step, or why the move ended early.
    pub left: Result<i32, String>,
    /// How far the lift moved, when its counter could still be read.
    pub moved: Option<i32>,
}

/// The fewest pulses the focus lift can be moved by.
pub const SMALLEST_LIFT_MOVE: u32 = lift::SMALLEST_STEP;
/// Pulse limit for one manual or job lift step.
pub const LARGEST_LIFT_STEP: u32 = lift::LARGEST_STEP;
/// Largest pulse magnitude representable in both directions for autofocus.
pub const MAX_AUTOFOCUS_PULSES: u32 = lift::MAX_AUTOFOCUS_PULSES;
pub const LIFT_PULSES_PER_SECOND: u32 = lift::RUN_SPEED as u32;
pub use records::{WARM_UP_US, jump_duration_us, mark_pieces, mark_timing};

/// Whether a prepared job can be sent from here: every group needs the lens
/// map of its source, and settings this encoder knows.
pub fn prepare_job(
    groups: &[super::staging::CalibratedList<'_>],
    fiber_start_us: Option<u16>,
) -> Result<EncodedJob, String> {
    job::encode(groups, fiber_start_us)
}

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
/// Lets the list that is sent next run. Without it a list is accepted and
/// stays queued. The Windows controller library sends it before every list.
const RUN_REQUEST: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x10, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xba,
];
/// The controller's answer to both.
const COMMAND_ACK: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xba,
];
/// Holds the running list where it is. The Windows controller library was
/// recorded sending it for its pause call, on a list that only waits: the
/// status then read activity 6 for as long as the hold lasted.
const PAUSE_REQUEST: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x2c, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xd6,
];
/// Lets a held list continue.
const RESUME_REQUEST: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x2c, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xd6,
];
/// The controller's answer to both.
const HOLD_ACK: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0x2c, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xd6,
];
/// Sets the outputs named by a mask to a value and leaves the others alone.
/// The mask and the value follow as two little-endian words.
const OUTPUT_REQUEST: [u8; 10] = [0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x22, 0, 0];
const OUTPUT_ACK: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0x22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xcc,
];
/// The largest list transfer the Windows controller library was seen to send.
const LIST_TRANSFER: usize = 504;
/// The library numbers its transfers from 1 to 15 and starts over.
const LIST_NUMBERS: usize = 15;
/// Two bytes of prefix, two of length, the transfer's number and a zero.
const LIST_HEADER: usize = 6;
const LIST_TRAILER: usize = 2;
/// Status reads after a stop, a short pause apart: about one second.
const IDLE_READS: usize = 50;
const STATUS_REPLY: usize = 40;
/// A controller that has just been powered answers the first request with one
/// unrelated frame before the status reply.
const REPLY_ATTEMPTS: usize = 3;
/// Boards of an earlier generation share the USB ID and take 12-byte commands.
const OLDER_FRAME: usize = 12;
/// Their status and version questions. Both only read. Nothing else may be
/// sent to such a board: the rest unlocks it, switches outputs or marks.
const OLDER_QUESTIONS: [(&str, [u8; OLDER_FRAME]); 2] = [
    ("0101", [0x01, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("0110", [0x01, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
];

/// The control pipe of one opened controller.
trait ControlPipe {
    fn send(&mut self, frame: &[u8; FRAME]) -> io::Result<()>;
    /// One control frame of any length. File requests are longer than the
    /// other commands.
    fn send_frame(&mut self, frame: &[u8]) -> io::Result<()>;
    /// A question for an older board. The pipe is opened afresh afterwards,
    /// because the board can still have replies to give.
    fn send_older(&mut self, question: &[u8; OLDER_FRAME]) -> io::Result<()>;
    /// One bulk packet from the controller, or `TimedOut` when it sent none.
    fn receive(&mut self) -> io::Result<Vec<u8>>;
    /// One transfer on the list pipe.
    fn send_list(&mut self, transfer: &[u8]) -> io::Result<()>;
    /// One bulk packet from the list pipe, or `TimedOut` when there is none.
    fn receive_list(&mut self) -> io::Result<Vec<u8>>;
}

/// The last byte of every frame: the sum of bytes 6 and 7 and of the two
/// bytes in front of the two-byte trailer. It held for every frame recorded
/// on one Gweike G3, on both pipes and in both directions.
pub(super) fn check_byte(frame: &[u8]) -> u8 {
    let end = frame.len() - LIST_TRAILER;
    [frame[6], frame[7], frame[end - 2], frame[end - 1]]
        .iter()
        .fold(0, |sum: u8, byte| sum.wrapping_add(*byte))
}

/// One wait. The controller counts half microseconds.
fn wait_record(microseconds: u32) -> [u8; 8] {
    let ticks = (microseconds * 2).to_be_bytes();
    [0x0a, 0, 8, 0, ticks[0], ticks[1], ticks[2], ticks[3]]
}

/// Pack whole records into numbered transfers, in order. A record is never
/// cut in two, and a transfer is never shorter than a command frame.
fn list_transfers<R: AsRef<[u8]>>(records: impl IntoIterator<Item = R>) -> Vec<Vec<u8>> {
    let mut pack = ListTransfers::default();
    let mut out = Vec::new();
    for record in records {
        if let Some(frame) = pack.push(record.as_ref()) {
            out.push(frame);
        }
    }
    out.extend(pack.finish());
    out
}

/// Hold at most one incomplete transfer. Numbering belongs to the list,
/// including across all passes and progress checkpoints.
#[derive(Default)]
struct ListTransfers {
    frame: Vec<u8>,
    number: usize,
}
impl ListTransfers {
    fn push(&mut self, record: &[u8]) -> Option<Vec<u8>> {
        debug_assert!(record.len() <= LIST_TRANSFER - LIST_HEADER - LIST_TRAILER);
        let ready = if self.frame.len() + record.len() + LIST_TRAILER > LIST_TRANSFER {
            self.finish()
        } else {
            None
        };
        if self.frame.is_empty() {
            self.number = self.number % LIST_NUMBERS + 1;
            self.frame.reserve(LIST_TRANSFER);
            self.frame.extend([0xfe, 0xff, 0, 0, self.number as u8, 0]);
        }
        self.frame.extend(record);
        ready
    }
    fn finish(&mut self) -> Option<Vec<u8>> {
        if self.frame.is_empty() {
            return None;
        }
        let mut frame = std::mem::take(&mut self.frame);
        let size = (frame.len() + LIST_TRAILER).max(FRAME);
        frame[2..4].copy_from_slice(&(size as u16).to_be_bytes());
        frame.resize(size, 0);
        frame[size - 1] = check_byte(&frame);
        Some(frame)
    }
}

/// What the controller answers on the list pipe to transfer `number`.
fn list_ack(number: u8) -> [u8; FRAME] {
    let mut ack = [0; FRAME];
    ack[..8].copy_from_slice(&[0xfe, 0xff, 0, 20, number, 1, 0xfa, 1]);
    ack[FRAME - 1] = 0xfb;
    ack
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
    /// Goes up by one for every completion mark a list runs. It was 0 after
    /// power-on and one higher after each of three recorded jobs.
    mark_count: u8,
}

/// Offline recognition for owner-supplied recordings. No transport is opened.
pub fn recorded_status(request: &[u8], reply: &[u8]) -> Option<&'static str> {
    if request != STATUS_REQUEST {
        return None;
    }
    let parsed = StatusReply::parse(reply);
    if parsed.as_ref().is_some_and(|s| s.ready && s.activity == 3) {
        return Some("ready_between_lists");
    }
    Some(match parsed.map(|s| s.list_state()) {
        None => "unrecognized",
        Some(Ok(ListState::Idle)) => "idle",
        Some(Ok(ListState::Running)) => "running",
        Some(Ok(ListState::Paused)) => "paused",
        Some(_) => "unknown",
    })
}

pub use super::classic::short_status_shape;

/// Offline classification of observed BSL control-pipe traffic shapes in
/// passive recordings. This only labels observed packet shapes and never
/// establishes device identity or hardware compatibility.
pub fn observed_control_shape(request: Option<&[u8]>, reply: &[u8]) -> Option<&'static str> {
    if let Some(req) = request {
        if super::classic::refusal(req, reply) {
            return Some("classic_12b_framed_refusal");
        }
        if let Some(status) = recorded_status(req, reply) {
            return Some(status);
        }
        if req.len() == 12 && reply.len() == 12 {
            return match (req[0], req[1], reply[0], reply[1]) {
                (0x01, 0x01, 0x01, 0x01) if req == OLDER_QUESTIONS[0].1 => {
                    Some("classic_12b_status_0101")
                }
                (0x01, 0x10, 0x01, 0x10) => Some("classic_12b_version_0110"),
                (0x01, 0x02, 0x01, 0x02) => Some("classic_12b_encrypt_0102"),
                (0x01, 0x40, 0x01, 0x40) => Some("classic_12b_mode_0140"),
                _ => None,
            };
        }
        if req.len() == 20
            && req[..4] == [0xfe, 0xff, 0, 20]
            && (0x81..=0x8f).contains(&req[4])
            && req[5] == 0
        {
            if req[6..8] == [0xaa, 0x05]
                && reply.len() >= 8
                && reply[..2] == [0xfe, 0xff]
                && reply[5..8] == [1, 0xaa, 0x05]
            {
                return Some("numbered_framed_status");
            }
            if req[6..8] == [0xff, 0xf1]
                && reply.len() >= 8
                && reply[..2] == [0xfe, 0xff]
                && reply[5] == 1
            {
                return Some("numbered_framed_mode_fff1");
            }
        }
    }
    None
}

impl StatusReply {
    fn parse(frame: &[u8]) -> Option<Self> {
        Self::parse_checked(frame).ok()
    }

    fn validate_envelope(frame: &[u8]) -> Result<(), &'static str> {
        if frame.len() != STATUS_REPLY {
            return Err("wrong_length");
        }
        if frame[..2] != [0xfe, 0xff] {
            return Err("wrong_magic");
        }
        if frame[2..4] != [0, STATUS_REPLY as u8] {
            return Err("wrong_declared_length");
        }
        if frame[4] != 0x80 {
            return Err("unexpected_sequence_byte");
        }
        if frame[5..8] != [1, 0xaa, 0x05] {
            return Err("wrong_direction_or_opcode");
        }
        if frame[STATUS_REPLY - 1] != check_byte(frame) {
            return Err("bad_check_byte");
        }
        if frame[18] > 1 {
            return Err("invalid_ready_flag");
        }
        Ok(())
    }

    fn parse_checked(frame: &[u8]) -> Result<Self, &'static str> {
        Self::validate_envelope(frame)?;
        let word = |at: usize| {
            u32::from_be_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]])
        };
        let free_4k_blocks = u8::try_from(u16::from_be_bytes([frame[20], frame[21]]) >> 2)
            .map_err(|_| "invalid_free_blocks")?;
        Ok(Self {
            ready: frame[18] == 1,
            activity: frame[10],
            // Ten bits, of which the library reports the upper eight.
            free_4k_blocks,
            inputs: word(22),
            outputs: word(26),
            mark_count: frame[35],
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
                "[bsl_state_unknown] The laser reported a state Beam Bench does not know yet (ready {}, activity {activity}).",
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

/// Bounded summary of pre-request frames drained from the control IN pipe,
/// kept separate from replies that arrive after a request is sent.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct DrainSummary {
    count: usize,
    frames: Vec<String>,
}

impl DrainSummary {
    fn note(&self) -> String {
        if self.count == 0 {
            return String::new();
        }
        format!(
            " [drained {} pre-request frame(s): {}]",
            self.count,
            self.frames.join("; ")
        )
    }
}

/// A reply left over from an earlier request that timed out must not be taken
/// for the answer to the next one.
fn discard_old_replies(pipe: &mut impl ControlPipe) -> Result<DrainSummary, String> {
    drain(|| pipe.receive())
}

fn drain(mut receive: impl FnMut() -> io::Result<Vec<u8>>) -> Result<DrainSummary, String> {
    let mut summary = DrainSummary::default();
    for _ in 0..8 {
        match receive() {
            Ok(frame) => {
                summary.count += 1;
                if summary.frames.len() < 4 {
                    summary.frames.push(bytes_shown(&frame));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::TimedOut => return Ok(summary),
            Err(error) => return Err(format!("Reading the laser over USB failed: {error}")),
        }
    }
    Err(format!(
        "The laser keeps sending old USB replies.{}",
        summary.note()
    ))
}

fn format_rejected(rejected: &[(String, &'static str)]) -> String {
    rejected
        .iter()
        .map(|(shown, reason)| format!("{shown} [reason: {reason}]"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn file_reply_rejection(reply: &[u8]) -> Option<&'static str> {
    if reply.len() < 8 {
        return Some("wrong_length");
    }
    if reply[..2] != [0xfe, 0xff] {
        return Some("wrong_magic");
    }
    if reply[4] != 0x80 {
        return Some("unexpected_sequence_byte");
    }
    if reply[5..8] != [1, 0xaa, 0xc1] {
        return Some("wrong_direction_or_opcode");
    }
    None
}

fn exchange_file_frame(
    send_result: io::Result<()>,
    mut receive: impl FnMut() -> io::Result<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    send_result.map_err(|error| {
        if error.kind() == io::ErrorKind::TimedOut {
            format!(
                "[bsl_setup_send_timeout] Sending the settings request to the laser failed: {error}"
            )
        } else {
            format!("Sending the settings request to the laser failed: {error}")
        }
    })?;
    let mut rejected = Vec::new();
    for _ in 0..REPLY_ATTEMPTS {
        let reply = match receive() {
            Ok(reply) => reply,
            Err(error) if !rejected.is_empty() => {
                return Err(format!(
                    "[bsl_unexpected_reply] The laser answered the settings request with an unexpected reply (received {}; then {error}).",
                    format_rejected(&rejected)
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                return Err(format!(
                    "[bsl_setup_receive_timeout] Reading the settings reply from the laser failed: {error}"
                ));
            }
            Err(error) => {
                return Err(format!(
                    "Reading the settings reply from the laser failed: {error}"
                ));
            }
        };
        match file_reply_rejection(&reply) {
            None => return Ok(reply),
            Some(reason) => rejected.push((bytes_shown(&reply), reason)),
        }
    }
    Err(format!(
        "[bsl_unexpected_reply] The laser answered, but not to the file request (received {}).",
        format_rejected(&rejected)
    ))
}

/// One settings request and its reply.
fn exchange_file(pipe: &mut impl ControlPipe, request: &[u8]) -> Result<Vec<u8>, String> {
    let sent = pipe.send_frame(request);
    let mut older = false;
    let result = exchange_file_frame(sent, || {
        pipe.receive()
            .inspect(|reply| older |= refused_by_older_board(reply, request))
    });
    result.map_err(|error| {
        if older {
            format!("{error}{}", older_board_note(pipe))
        } else {
            error
        }
    })
}

/// The one reply that tells an older board: it does not know the command and
/// repeats two words of it.
fn refused_by_older_board(reply: &[u8], request: &[u8]) -> bool {
    super::classic::refusal(request, reply)
}

/// Ask an older board what it is, for the report. It cannot run jobs yet.
fn older_board_note(pipe: &mut impl ControlPipe) -> String {
    let [status, version] = &OLDER_QUESTIONS;
    let mut pattern = None;
    let mut family = None;
    let mut conflicting = false;
    let mut firmware = None;
    let mut answers = Vec::new();
    // This board can hold each reply until the next request, so a version
    // that did not come is asked for once more.
    for (name, question) in [status, version, version] {
        let mut received = Vec::new();
        let mut answered = false;
        let mut failed = pipe.send_older(question).err();
        while failed.is_none() && !answered && received.len() < REPLY_ATTEMPTS {
            match pipe.receive() {
                Ok(reply) => {
                    answered = reply.len() == OLDER_FRAME && reply.starts_with(&question[..2]);
                    if reply.starts_with(&[1, 0x10]) {
                        let observed = super::classic::version(&reply);
                        conflicting |= question != &version.1
                            || firmware.is_some_and(|prior| prior != observed);
                        firmware = Some(observed);
                    }
                    if let Some(status) = super::classic::Status::decode(&reply) {
                        let hint = status.family();
                        conflicting |= pattern.is_some() && family != hint;
                        pattern = Some(status.shape());
                        family = hint;
                    } else if reply.starts_with(&[1, 1]) {
                        conflicting = true;
                    }
                    received.push(first_bytes_shown(&reply, OLDER_FRAME));
                }
                Err(error) => failed = Some(error),
            }
        }
        answers.push(match &failed {
            Some(error) if received.is_empty() => format!("{name}: no answer ({error})"),
            _ => format!("{name}: {}", received.join(", ")),
        });
        let unplugged = failed.is_some_and(|error| error.kind() != io::ErrorKind::TimedOut);
        let silent = received.is_empty();
        if unplugged || (question == &version.1 && (answered || silent)) {
            break;
        }
    }
    let detail = match pattern.filter(|_| !conflicting) {
        Some(shape) => {
            let hint = match (family, firmware) {
                (Some(status), Some(Some(v))) if v == status => match v {
                    super::classic::Family::Ga60 => " Version and status resemble a Monport GA60.",
                    super::classic::Family::M4 => " Version and status resemble an AtomStack M4.",
                },
                (Some(status), None) => status.note(),
                (_, Some(_)) => " Controller variant unknown.",
                _ => "",
            };
            format!(" [bsl_{shape}]{hint} This 12-byte controller supports diagnostics only. Framing and jobs are disabled.")
        }
        None => " [bsl_short_12b_refusal] The board rejected the framed request with a 12-byte reply. Controller variant unknown. Framing and jobs are disabled.".into(),
    };
    format!(" [older board {}]{detail}", answers.join("; "))
}

fn query_status(pipe: &mut impl ControlPipe) -> Result<StatusReply, String> {
    let drained = discard_old_replies(pipe)?;
    pipe.send(&STATUS_REQUEST).map_err(|error| {
        format!(
            "Sending the status request failed: {error}{}",
            drained.note()
        )
    })?;
    let mut rejected = Vec::new();
    let mut older = false;
    let note = |pipe: &mut _, older| {
        let answers = if older {
            older_board_note(pipe)
        } else {
            String::new()
        };
        format!("{answers}{}", drained.note())
    };
    for _ in 0..REPLY_ATTEMPTS {
        let frame = match pipe.receive() {
            Ok(frame) => frame,
            Err(error) if !rejected.is_empty() => {
                return Err(format!(
                    "[bsl_unexpected_reply] The laser answered, but not with a status reply (it sent {}; then {error}).{}",
                    format_rejected(&rejected),
                    note(pipe, older)
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                return Err(format!(
                    "[bsl_status_timeout] The laser did not answer the status request: {error}{}",
                    drained.note()
                ));
            }
            Err(error) => {
                return Err(format!(
                    "The laser did not answer the status request: {error}{}",
                    drained.note()
                ));
            }
        };
        match StatusReply::parse_checked(&frame) {
            Ok(reply) => return Ok(reply),
            Err(reason) => rejected.push((bytes_shown(&frame), reason)),
        }
        older |= refused_by_older_board(&frame, &STATUS_REQUEST);
    }
    // What came back instead tells a board that speaks differently from one
    // that is faulty, and nobody has to be asked.
    Err(format!(
        "[bsl_unexpected_reply] The laser answered, but not with a status reply (it sent {}).{}",
        format_rejected(&rejected),
        note(pipe, older)
    ))
}

/// The length of a reply and its bounded protocol header prefix (at most 8 bytes,
/// covering magic, declared length, sequence byte, direction, and opcode without
/// exposing trailing settings or calibration payload bytes).
fn bytes_shown(frame: &[u8]) -> String {
    first_bytes_shown(frame, 8)
}

fn first_bytes_shown(frame: &[u8], shown: usize) -> String {
    let bytes: Vec<String> = frame
        .iter()
        .take(shown)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "{} bytes: {}{}",
        frame.len(),
        bytes.join(" "),
        if frame.len() > shown { " ..." } else { "" }
    )
}

/// Send a setting and take whatever answers it out of the way.
fn send_setting_with(pipe: &mut impl ControlPipe, request: &[u8]) -> Result<(), String> {
    discard_old_replies(pipe)?;
    pipe.send_frame(request)
        .and_then(|()| pipe.receive())
        .map(drop)
        .map_err(|error| format!("The laser did not answer a setting: {error}"))
}

/// Send one command and require the controller's acknowledgement.
fn command_with(
    pipe: &mut impl ControlPipe,
    request: &[u8; FRAME],
    name: &str,
) -> Result<(), String> {
    acknowledged_with(pipe, request, &COMMAND_ACK, name)
}

fn acknowledged_with(
    pipe: &mut impl ControlPipe,
    request: &[u8; FRAME],
    ack: &[u8; FRAME],
    name: &str,
) -> Result<(), String> {
    // A fault while clearing old replies must not keep a stop from going out.
    let drained = discard_old_replies(pipe);
    if request != &STOP_REQUEST
        && let Err(error) = &drained
    {
        return Err(error.clone());
    }
    pipe.send(request)
        .map_err(|error| format!("Sending {name} to the laser failed: {error}"))?;
    // A matching reply may belong to an old command if draining failed.
    // This leaves the pipe unsettled for a fresh check on the next exchange.
    drained
        .map_err(|error| format!("Stop was sent but its acknowledgement is uncertain. {error}"))?;
    for _ in 0..REPLY_ATTEMPTS {
        let frame = pipe
            .receive()
            .map_err(|error| format!("The laser did not acknowledge {name}: {error}"))?;
        if frame == ack {
            return Ok(());
        }
    }
    Err(format!(
        "The laser answered, but did not acknowledge {name}."
    ))
}

fn output_request(value: u32, mask: u32) -> [u8; FRAME] {
    let mut frame = [0; FRAME];
    frame[..10].copy_from_slice(&OUTPUT_REQUEST);
    frame[10..14].copy_from_slice(&mask.to_le_bytes());
    frame[14..18].copy_from_slice(&value.to_le_bytes());
    frame[FRAME - 1] = check_byte(&frame);
    frame
}

/// Set the outputs named by `mask` to `value`.
fn write_outputs_with(pipe: &mut impl ControlPipe, value: u32, mask: u32) -> Result<(), String> {
    acknowledged_with(
        pipe,
        &output_request(value, mask),
        &OUTPUT_ACK,
        "the output change",
    )
}

fn stop_with(pipe: &mut impl ControlPipe) -> Result<(), String> {
    command_with(pipe, &STOP_REQUEST, "Stop")
}

fn allow_run_with(pipe: &mut impl ControlPipe) -> Result<(), String> {
    command_with(pipe, &RUN_REQUEST, "the run command")
}

/// Hold the running list (`true`) or let a held list continue.
fn hold_with(pipe: &mut impl ControlPipe, on: bool) -> Result<(), String> {
    let (request, name) = if on {
        (&PAUSE_REQUEST, "Pause")
    } else {
        (&RESUME_REQUEST, "Resume")
    };
    acknowledged_with(pipe, request, &HOLD_ACK, name)
}

/// Send one list transfer and require the acknowledgement that carries its number.
fn send_list_with(pipe: &mut impl ControlPipe, transfer: &[u8]) -> Result<(), String> {
    let ack = list_ack(transfer[4]);
    pipe.send_list(transfer)
        .map_err(|error| format!("Sending the list to the laser failed: {error}"))?;
    for _ in 0..REPLY_ATTEMPTS {
        let frame = pipe
            .receive_list()
            .map_err(|error| format!("The laser did not acknowledge the list: {error}"))?;
        if frame == ack {
            return Ok(());
        }
    }
    Err("The laser answered, but did not acknowledge the list.".into())
}

/// One controller, one request at a time, and the clock that times it.
trait Controller {
    fn status(&mut self) -> Result<StatusReply, String>;
    fn stop(&mut self) -> Result<(), String>;
    fn allow_run(&mut self) -> Result<(), String>;
    /// Hold the running list where it is (`true`) or let a held list continue.
    fn hold(&mut self, on: bool) -> Result<(), String> {
        let _ = on;
        Err("This controller cannot pause a list.".into())
    }
    fn send_list(&mut self, transfer: &[u8]) -> Result<(), String>;
    fn write_outputs(&mut self, value: u32, mask: u32) -> Result<(), String>;
    /// Send a setting that some boards do not know. Nothing depends on the
    /// answer, so none is reported.
    fn send_setting(&mut self, request: &[u8]) {
        let _ = request;
    }
    /// Which controller this is, as a SHA-256 in hex.
    fn fingerprint(&mut self) -> Result<String, String>;
    fn elapsed(&self) -> Duration;
    fn pause(&mut self, time: Duration);
}

/// After an acknowledged stop the controller must report that it is idle and
/// ready. A read that fails ends the wait: the stop is then unconfirmed.
fn confirm_idle(controller: &mut impl Controller) -> Result<BoardStatus, String> {
    idle_reply(controller, true)?.board()
}

/// After an acknowledged stop, either run any pending source shutdown (which accepts ready-between-lists before the shutdown list and
/// requires a final idle afterward) or directly confirm final idle.
fn finish_stop(
    controller: &mut impl Controller,
    shutdown_pending: bool,
) -> Result<BoardStatus, String> {
    if shutdown_pending {
        job::oscillator_shutdown(controller)
            .map_err(|error| format!("Oscillator shutdown unconfirmed: {error}"))
    } else {
        confirm_idle(controller)
    }
}

// The ready bit with activity 3 also occurs between Run and the first
// transfer. It suffices to read a counter before a shutdown list, but it
// does not acknowledge the final Stop.
fn idle_reply(controller: &mut impl Controller, final_stop: bool) -> Result<StatusReply, String> {
    let mut last = None;
    for attempt in 0..IDLE_READS {
        if attempt > 0 {
            controller.pause(Duration::from_millis(20));
        }
        let reply = controller.status()?;
        if reply.ready
            && reply.list_state() == Ok(ListState::Idle)
            && (!final_stop || reply.activity != 3)
        {
            return Ok(reply);
        }
        last = Some((reply.ready, reply.activity, reply.mark_count));
    }
    let (ready, activity, marks) = last.unwrap_or_default();
    Err(format!(
        "The laser did not confirm idle after stop. Last status ready={ready}, activity={activity}, marks={marks}"
    ))
}

/// How a wait-only list ended.
#[derive(Debug, PartialEq, Eq)]
pub enum WaitRun {
    Finished {
        first_busy_ms: u128,
        finished_ms: u128,
        /// Wait records the list held.
        records: u32,
    },
    Stopped {
        first_busy_ms: Option<u128>,
        elapsed_ms: u128,
        stop_to_idle_ms: u128,
    },
}

/// What the pause check measured on lists that only wait, in milliseconds.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct PauseCheck {
    /// From Pause to the controller showing the list held.
    pub pause_confirmed_ms: u128,
    /// From Stop, sent while the first list was held, to idle.
    pub stop_while_paused_ms: u128,
    /// From Resume to the controller showing the second list running.
    pub resume_confirmed_ms: u128,
    /// How long the second list waits by itself.
    pub wait_ms: u128,
    /// How long the second list was held.
    pub held_ms: u128,
    /// How long the second list took from its first busy reading to its end.
    pub finished_ms: u128,
}

const CHECK_WAIT_MS: u32 = 3000;
const CHECK_CONFIRM: Duration = Duration::from_secs(1);

/// Run one list that only waits, pause it 300 ms in and keep it paused for
/// `held`. Then stop it, or resume it and wait for its end. Answers how long
/// the pause took to show, how long the resume took, and how long the list
/// ran. Stop is sent whatever happens.
fn held_wait(
    controller: &mut impl Controller,
    held: Duration,
    resume: bool,
) -> Result<(u128, u128, u128, u128), String> {
    let idle = controller.status()?;
    if !idle.ready || idle.list_state() != Ok(ListState::Idle) {
        return Err("A list is running or paused. Wait for the controller to be idle.".into());
    }
    let transfers = list_transfers(list_delay_chunks(CHECK_WAIT_MS * 1000).map(wait_record));
    controller.stop()?;
    let mut run = || -> Result<(u128, u128, u128), String> {
        // Read the status until `done` accepts it, for at most `limit`.
        fn until(
            controller: &mut impl Controller,
            limit: Duration,
            what: &str,
            done: impl Fn(StatusReply, ListState) -> bool,
        ) -> Result<u128, String> {
            let from = controller.elapsed();
            loop {
                let reply = controller.status()?;
                let waited = controller.elapsed() - from;
                if done(reply, reply.list_state()?) {
                    return Ok(waited.as_millis());
                }
                if waited >= limit {
                    return Err(format!(
                        "The laser did not {what} within {} ms.",
                        limit.as_millis()
                    ));
                }
                controller.pause(Duration::from_millis(5));
            }
        }
        controller.allow_run()?;
        for transfer in &transfers {
            controller.send_list(transfer)?;
        }
        until(controller, CHECK_CONFIRM, "start the list", |_, state| {
            state == ListState::Running
        })?;
        let began = controller.elapsed();
        controller.pause(Duration::from_millis(300));
        controller.hold(true)?;
        let pause_ms = until(controller, CHECK_CONFIRM, "show the pause", |_, state| {
            state == ListState::Paused
        })?;
        let paused = controller.elapsed();
        while controller.elapsed() - paused < held {
            controller.pause(Duration::from_millis(50));
            if controller.status()?.list_state()? != ListState::Paused {
                return Err("The laser left the pause on its own.".into());
            }
        }
        if !resume {
            return Ok((pause_ms, 0, 0));
        }
        controller.hold(false)?;
        let resume_ms = until(controller, CHECK_CONFIRM, "resume the list", |_, state| {
            state != ListState::Paused
        })?;
        let limit = Duration::from_millis(u64::from(CHECK_WAIT_MS) + 3000);
        until(controller, limit, "finish the list", |reply, state| {
            reply.ready && state == ListState::Idle
        })?;
        let total = controller.elapsed() - began;
        // A list that was really held ends that much later.
        let least =
            Duration::from_millis(u64::from(CHECK_WAIT_MS)) + held - Duration::from_millis(150);
        if total < least {
            return Err(format!(
                "The list ended after {} ms. A list that was held would have taken {} ms or more.",
                total.as_millis(),
                least.as_millis()
            ));
        }
        Ok((pause_ms, resume_ms, total.as_millis()))
    };
    let run = run();
    let requested = controller.elapsed();
    let stopped = controller
        .stop()
        .and_then(|()| confirm_idle(controller).map(drop));
    let stop_ms = (controller.elapsed() - requested).as_millis();
    match (run, stopped) {
        (Ok((pause_ms, resume_ms, total_ms)), Ok(())) => {
            Ok((pause_ms, stop_ms, resume_ms, total_ms))
        }
        (Ok(_), Err(stop)) => Err(format!("Stop unconfirmed: {stop}")),
        (Err(error), Ok(())) => Err(format!("{error} Stop was confirmed.")),
        (Err(error), Err(stop)) => Err(format!("{error} Stop unconfirmed: {stop}")),
    }
}

/// Check Pause, Stop during a pause, and Resume on two lists that only wait.
/// They hold no mirror and no laser record, and laser output is switched off
/// before and after each.
fn check_pause(controller: &mut impl Controller) -> Result<PauseCheck, String> {
    let (pause_confirmed_ms, stop_while_paused_ms, ..) =
        held_wait(controller, Duration::from_secs(1), false)
            .map_err(|error| format!("Stop during a pause: {error}"))?;
    let held = Duration::from_secs(2);
    let (_, _, resume_confirmed_ms, finished_ms) =
        held_wait(controller, held, true).map_err(|error| format!("Pause and resume: {error}"))?;
    Ok(PauseCheck {
        pause_confirmed_ms,
        stop_while_paused_ms,
        resume_confirmed_ms,
        wait_ms: u128::from(CHECK_WAIT_MS),
        held_ms: held.as_millis(),
        finished_ms,
    })
}

/// Run a list that only waits, and stop it when asked. It holds no mirror and
/// no laser record, and laser output is switched off before and after it.
fn run_wait(
    controller: &mut impl Controller,
    wait_ms: u32,
    cancelled: &dyn Fn() -> bool,
    on_busy: &dyn Fn(),
) -> Result<WaitRun, String> {
    let idle = controller.status()?;
    if !idle.ready || idle.list_state() != Ok(ListState::Idle) {
        return Err("A list is running or paused. Wait for the controller to be idle.".into());
    }
    if !(1..=60_000).contains(&wait_ms) {
        return Err("Invalid wait time.".into());
    }
    let waits = list_delay_chunks(wait_ms * 1000);
    let records = waits.len() as u32;
    let transfers = list_transfers(waits.map(wait_record));
    if cancelled() {
        return Err("Wait cancelled before staging.".into());
    }
    controller.stop()?;
    let started = controller.elapsed();
    let mut first_busy = None;
    // `None` is a cancelled run.
    let mut run = || -> Result<Option<u128>, String> {
        controller.allow_run()?;
        for transfer in &transfers {
            if cancelled() {
                return Ok(None);
            }
            controller.send_list(transfer)?;
        }
        let minimum = Duration::from_millis(u64::from(wait_ms.saturating_sub(30)));
        let timeout = Duration::from_millis(u64::from(wait_ms) + 3000);
        loop {
            if cancelled() {
                return Ok(None);
            }
            let reply = controller.status()?;
            let at = controller.elapsed() - started;
            match (reply.ready, reply.list_state()?) {
                (false, ListState::Running) => {
                    if first_busy.is_none() {
                        first_busy = Some(at.as_millis());
                        on_busy();
                    }
                }
                (true, ListState::Idle) => {
                    if first_busy.is_some() {
                        if at < minimum {
                            return Err(format!(
                                "Unconfirmed execution: the list finished in {} ms, below the {} ms minimum.",
                                at.as_millis(),
                                minimum.as_millis()
                            ));
                        }
                        return Ok(Some(at.as_millis()));
                    }
                }
                _ => return Err("The laser paused during the wait.".into()),
            }
            if at >= timeout {
                return Err(format!(
                    "Busy-to-idle completion was unconfirmed (first busy in ms: {first_busy:?})."
                ));
            }
            controller.pause(Duration::from_millis(if first_busy.is_none() {
                3
            } else {
                10
            }));
        }
    };
    let run = run();
    // Every ending sends Stop, which also switches laser output off.
    let requested = controller.elapsed();
    let stopped = controller
        .stop()
        .and_then(|()| confirm_idle(controller).map(drop));
    let stop_to_idle_ms = (controller.elapsed() - requested).as_millis();
    match (run, stopped) {
        (Ok(Some(finished_ms)), Ok(())) => Ok(WaitRun::Finished {
            first_busy_ms: first_busy.unwrap_or(finished_ms),
            finished_ms,
            records,
        }),
        (Ok(None), Ok(())) => Ok(WaitRun::Stopped {
            first_busy_ms: first_busy,
            elapsed_ms: (controller.elapsed() - started).as_millis(),
            stop_to_idle_ms,
        }),
        (Ok(_), Err(stop)) => Err(format!("Stop unconfirmed: {stop}")),
        (Err(error), Ok(())) => Err(format!(
            "{error} The stop request was accepted and the laser reported idle."
        )),
        (Err(error), Err(stop)) => Err(format!("{error} Stop unconfirmed: {stop}")),
    }
}

fn axes_with(pipe: &mut impl ControlPipe) -> Result<lift::AxisReply, String> {
    discard_old_replies(pipe)?;
    pipe.send(&lift::AXIS_REQUEST)
        .map_err(|error| format!("Sending the axis request failed: {error}"))?;
    for _ in 0..REPLY_ATTEMPTS {
        let frame = pipe
            .receive()
            .map_err(|error| format!("The laser did not answer the axis request: {error}"))?;
        if let Some(reply) = lift::AxisReply::parse(&frame) {
            return Ok(reply);
        }
    }
    Err("The laser answered, but not with its axis counters.".into())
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
        return Err("The laser must be idle to compare its inputs.".into());
    }
    Ok(levels)
}

/// Switch the camera work light of an idle controller with the two commands
/// the factory software sends. Each needs its own acknowledgement. `exchange`
/// runs one request: the pipe expects one reply for each exchange, so the
/// status read and the two commands each get their own.
fn switch_work_light<P: ControlPipe>(
    level: BslWorkLight,
    mut exchange: impl FnMut(&mut dyn FnMut(&mut P) -> Result<(), String>) -> Result<(), String>,
) -> Result<(), String> {
    exchange(&mut |pipe| {
        let reply = query_status(pipe)?;
        if !reply.ready || reply.list_state() != Ok(ListState::Idle) {
            return Err("The laser must be idle before changing the camera work light.".into());
        }
        Ok(())
    })?;
    for (request, ack) in work_light::protocol::steps(level) {
        exchange(&mut |pipe| acknowledged_with(pipe, &request, &ack, "the work light command"))
            .map_err(|error| format!("Work-light state is unconfirmed: {error}"))?;
    }
    Ok(())
}

/// True where this build can reach the laser: everywhere, through WinUSB or the
/// maker's Cypress driver on Windows.
pub const fn supported() -> bool {
    true
}

/// Which Windows driver a board has, and what to say when Beam Bench cannot
/// use the one it has.
#[cfg_attr(not(windows), allow(dead_code))]
mod windows_driver {
    use std::io;

    /// The system's own driver, reached through the same code as macOS and Linux.
    pub(super) fn is_winusb(driver: Option<&str>) -> bool {
        driver.is_some_and(|name| name.eq_ignore_ascii_case("winusb"))
    }

    /// Why the board could not be opened through the maker's driver.
    pub(super) fn missing(driver: Option<&str>, error: &io::Error) -> String {
        const ACCESS_DENIED: i32 = 5;
        const SHARING_VIOLATION: i32 = 32;
        if matches!(
            error.raw_os_error(),
            Some(ACCESS_DENIED | SHARING_VIOLATION)
        ) {
            return format!(
                "The laser is in use by another program, or USB access was refused: {error}"
            );
        }
        let driver = driver.filter(|name| !name.is_empty());
        if error.kind() != io::ErrorKind::NotFound {
            return match driver {
                Some(name) => {
                    format!("Opening the laser through the {name} driver failed: {error}")
                }
                None => format!("Opening the laser over USB failed: {error}"),
            };
        }
        let found = match driver {
            Some(name) => format!("Windows uses the {name} driver for it"),
            None => "Windows has no driver for it".to_owned(),
        };
        format!(
            "Beam Bench cannot reach the laser over USB: {found}. Install the USB driver that \
             came with the laser, or set up WinUSB as the Beam Bench docs describe under \
             Gweike G3, then connect again."
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_winusb_goes_through_the_system_driver() {
            assert!(is_winusb(Some("WinUSB")));
            assert!(is_winusb(Some("winusb")));
            for other in [Some("CYUSB3"), Some("libusbK"), Some(""), None] {
                assert!(!is_winusb(other), "{other:?}");
            }
        }

        #[test]
        fn a_board_without_a_usable_driver_names_what_windows_has() {
            let none = io::Error::new(io::ErrorKind::NotFound, "no Cypress interface");
            let message = missing(Some("libusbK"), &none);
            assert!(message.contains("libusbK driver"), "{message}");
            assert!(message.contains("WinUSB"), "{message}");
            assert!(missing(None, &none).contains("no driver"));
        }

        #[test]
        fn a_board_held_by_another_program_says_so() {
            for code in [5, 32] {
                let message = missing(Some("CYUSB3"), &io::Error::from_raw_os_error(code));
                assert!(message.contains("in use by another program"), "{message}");
            }
        }

        #[test]
        fn another_failure_names_the_driver_it_went_through() {
            let message = missing(Some("CYUSB3"), &io::Error::other("Ambiguous paths"));
            assert!(message.contains("CYUSB3 driver failed"), "{message}");
        }
    }
}

pub use usb::{
    E3Target, answers_file_requests, begin_identified_session, begin_session,
    center_mirrors_session, end_session, fiber_shutdown_pending, identify_e3, jog_lift_session,
    move_lift_session, poll_session, preview_live_outline_session, preview_outline_session,
    read_axes, read_board_files, read_e3_status, read_focus_files, read_port_levels,
    read_session_cover, read_session_ports, read_status, run_job_session, run_pause_check_once,
    run_wait_once, run_wait_session, set_focus_pilot, set_work_light, step_generic_z_session,
    step_lift_session, stop_session, turn_rotary_session, write_session_output_bit,
};

mod usb {
    use super::{
        ControlPipe, Controller, FRAME, JobRun, PauseCheck, StatusReply, WaitRun, allow_run_with,
        axes_with, check_pause, finish_stop, frame, hold_with, idle_ports_with,
        job::{self, Job},
        lift::{self, LiftController},
        ports_with, query_status, run_wait, send_list_with, send_setting_with, status_with,
        stop_with, switch_work_light, write_outputs_with,
    };
    use crate::bsl::work_light::BslWorkLight;
    use crate::bsl::{
        cover::DoorInput,
        sdk::{AxisReadback, BoardStatus, CoverReading, PortLevels},
    };
    use crate::usb_identity::{GalvoUsbBoardHint, native_identity};
    use nusb::{
        Endpoint, MaybeFuture,
        descriptors::TransferType,
        transfer::{Buffer, Bulk, In, Out, TransferError},
    };
    use sha2::{Digest, Sha256};
    use std::collections::HashSet;
    use std::{
        io,
        sync::{Mutex, MutexGuard, TryLockError},
        time::{Duration, Instant},
    };

    const COMMAND_OUT: u8 = 0x06;
    const STATUS_IN: u8 = 0x88;
    const LIST_OUT: u8 = 0x02;
    const LIST_IN: u8 = 0x84;
    const TIMEOUT: Duration = Duration::from_millis(750);
    /// A control reply or list acknowledgement fits one high-speed packet.
    #[cfg(windows)]
    const REPLY_BYTES: usize = 512;
    /// Long enough for a reply that is already on its way, short enough that a
    /// status read stays quick.
    const DRAIN_TIMEOUT: Duration = Duration::from_millis(30);
    const BUSY: &str = "Another read is in progress.";

    /// A desktop connection or one CLI operation, including its cleanup.
    struct Session {
        port: String,
        fingerprint: String,
        /// Dropped after a USB failure and reopened by the next read, so a
        /// controller that is plugged back into the same port is found again.
        pipe: Option<UsbPipe>,
    }

    /// One exchange at a time. A second claim of the interface would fail.
    static CONTROLLER: Mutex<Option<Session>> = Mutex::new(None);
    // Serialize file reads with connecting a new controller. Keep its port
    // separately so reading another interface never takes the job/Stop lock.
    static SETUP: Mutex<()> = Mutex::new(());
    static SESSION_PORT: Mutex<Option<String>> = Mutex::new(None);

    /// Controllers whose fiber oscillator may still be on after a job that
    /// could not confirm switching it off. Stop tries again.
    static FIBER_OFF_PENDING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

    fn pending() -> MutexGuard<'static, Option<HashSet<String>>> {
        FIBER_OFF_PENDING.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn fiber_shutdown_pending(controller: &str) -> bool {
        pending()
            .as_ref()
            .is_some_and(|set| set.contains(controller))
    }

    fn lock() -> Option<MutexGuard<'static, Option<Session>>> {
        match CONTROLLER.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// The connection for a command the user asked for. A status read holds it
    /// for a moment at a time, so wait that moment out instead of refusing.
    fn wait_lock() -> Result<MutexGuard<'static, Option<Session>>, String> {
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            if let Some(guard) = lock() {
                return Ok(guard);
            }
            if Instant::now() >= deadline {
                return Err(BUSY.into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The list pipe: transfers out, acknowledgements in.
    type ListPipe = (Endpoint<Bulk, Out>, Endpoint<Bulk, In>);

    /// How the bytes reach the board.
    enum Transport {
        /// The system's own USB access: macOS, Linux, and Windows with WinUSB.
        Usb {
            out: Endpoint<Bulk, Out>,
            input: Endpoint<Bulk, In>,
            interface: nusb::Interface,
            /// Opened when the first list is sent.
            list: Option<ListPipe>,
        },
        /// The maker's Cypress driver on Windows.
        #[cfg(windows)]
        Cypress(std::fs::File),
    }

    /// The command pipe or the list pipe.
    #[derive(Clone, Copy)]
    enum Pipe {
        Control,
        List,
    }

    impl Transport {
        /// Send `data` whole, or fail.
        fn write(&mut self, pipe: Pipe, data: &[u8]) -> io::Result<()> {
            let sent = match self {
                Transport::Usb {
                    out,
                    interface,
                    list,
                    ..
                } => {
                    let out = match pipe {
                        Pipe::Control => out,
                        Pipe::List => &mut list_pipe(interface, list)?.0,
                    };
                    let done = out.transfer_blocking(Buffer::from(data), TIMEOUT);
                    done.status.map_err(transfer_error)?;
                    done.actual_len
                }
                #[cfg(windows)]
                Transport::Cypress(file) => {
                    let endpoint = match pipe {
                        Pipe::Control => COMMAND_OUT,
                        Pipe::List => LIST_OUT,
                    };
                    crate::bsl::cypress::write(file, endpoint, data, TIMEOUT)?
                }
            };
            if sent != data.len() {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "short USB write"));
            }
            Ok(())
        }

        /// One reply, waiting at most `timeout` for it.
        fn read(&mut self, pipe: Pipe, timeout: Duration) -> io::Result<Vec<u8>> {
            match self {
                Transport::Usb {
                    input,
                    interface,
                    list,
                    ..
                } => {
                    let input = match pipe {
                        Pipe::Control => input,
                        Pipe::List => &mut list_pipe(interface, list)?.1,
                    };
                    // An IN transfer must ask for a whole number of USB packets.
                    let size = input.max_packet_size().max(64);
                    let done = input.transfer_blocking(Buffer::new(size), timeout);
                    done.status.map_err(transfer_error)?;
                    let mut data = done.buffer.into_vec();
                    data.truncate(done.actual_len);
                    Ok(data)
                }
                #[cfg(windows)]
                Transport::Cypress(file) => {
                    let endpoint = match pipe {
                        Pipe::Control => STATUS_IN,
                        Pipe::List => LIST_IN,
                    };
                    crate::bsl::cypress::read(file, endpoint, REPLY_BYTES, timeout)
                }
            }
        }
    }

    /// The list pipe, opened the first time it is used.
    fn list_pipe<'a>(
        interface: &nusb::Interface,
        list: &'a mut Option<ListPipe>,
    ) -> io::Result<&'a mut ListPipe> {
        if list.is_none() {
            let open = |error: nusb::Error| io::Error::other(error.to_string());
            *list = Some((
                interface.endpoint::<Bulk, Out>(LIST_OUT).map_err(open)?,
                interface.endpoint::<Bulk, In>(LIST_IN).map_err(open)?,
            ));
        }
        Ok(list.as_mut().expect("opened above"))
    }

    struct UsbPipe {
        link: Transport,
        /// Which controller this is: a hash of its USB serial number, or of
        /// the USB port it is plugged into when it reports none.
        fingerprint: String,
        /// Non-identifying endpoint layout of interface 0 alt 0, for failure diagnostics.
        endpoints: String,
        /// A request was sent in this exchange, so a reply is due.
        sent: bool,
        /// The last exchange ended with its reply read, so nothing is pending.
        settled: bool,
        list_settled: bool,
        /// A transfer failed. The pipe must be reopened.
        broken: bool,
    }

    fn transfer_error(error: TransferError) -> io::Error {
        match error {
            TransferError::Cancelled => io::Error::new(io::ErrorKind::TimedOut, "timed out"),
            TransferError::Disconnected => {
                io::Error::new(io::ErrorKind::NotConnected, "the laser was unplugged")
            }
            other => io::Error::other(other.to_string()),
        }
    }

    impl ControlPipe for UsbPipe {
        fn send(&mut self, frame: &[u8; FRAME]) -> io::Result<()> {
            self.send_frame(frame)
        }

        fn send_frame(&mut self, frame: &[u8]) -> io::Result<()> {
            self.sent = true;
            self.broken = true;
            self.link.write(Pipe::Control, frame)?;
            super::diagnostics::observe(true, false, frame);
            self.broken = false;
            Ok(())
        }

        fn send_older(&mut self, question: &[u8; super::OLDER_FRAME]) -> io::Result<()> {
            let sent = self.send_frame(question);
            self.broken = true;
            sent
        }

        fn receive(&mut self) -> io::Result<Vec<u8>> {
            let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "timed out");
            if !self.sent && self.settled {
                return Err(timed_out());
            }
            let timeout = if self.sent { TIMEOUT } else { DRAIN_TIMEOUT };
            self.link
                .read(Pipe::Control, timeout)
                .inspect(|data| super::diagnostics::observe(false, false, data))
                .inspect_err(|error| {
                    // Nothing to drain is the normal case. Anything else is a fault.
                    self.broken |= self.sent || error.kind() != io::ErrorKind::TimedOut;
                })
        }

        fn send_list(&mut self, transfer: &[u8]) -> io::Result<()> {
            self.broken = true;
            if !self.list_settled {
                let _ = super::drain(|| self.link.read(Pipe::List, DRAIN_TIMEOUT))
                    .map_err(io::Error::other)?;
            }
            self.list_settled = false;
            self.link.write(Pipe::List, transfer)?;
            super::diagnostics::observe(true, true, transfer);
            self.broken = false;
            Ok(())
        }

        fn receive_list(&mut self) -> io::Result<Vec<u8>> {
            self.broken = true;
            let data = self.link.read(Pipe::List, TIMEOUT)?;
            super::diagnostics::observe(false, true, &data);
            self.broken = false;
            Ok(data)
        }
    }

    /// The code a message starts with when Linux refused the USB device.
    fn refused(error: &nusb::Error) -> &'static str {
        if crate::usb_identity::usb_access_refused(error) {
            "[usb_access_refused] "
        } else {
            ""
        }
    }

    /// Open the controller on `port`, or the only connected one.
    fn open(port: Option<&str>) -> Result<UsbPipe, String> {
        open_identified(port, None).map(|(_, pipe)| pipe)
    }

    fn controller_fingerprint(
        port: &str,
        serial: Option<&str>,
        expected: Option<&str>,
    ) -> Result<String, String> {
        let identity = match serial.filter(|s| !s.is_empty()) {
            Some(serial) => format!("usb serial {serial}"),
            None => format!("usb port {port}"),
        };
        let fingerprint = format!("{:x}", Sha256::digest(identity.as_bytes()));
        if expected.is_some_and(|expected| expected != fingerprint) {
            return Err("The galvo controller changed. Reconnect the original laser.".into());
        }
        Ok(fingerprint)
    }

    /// Save the exact port selected during enumeration, even for one-off
    /// commands. A retry must never select a new default controller.
    fn describe_interface0_endpoints(
        config: &nusb::descriptors::ConfigurationDescriptor<'_>,
    ) -> String {
        config
            .interface_alt_settings()
            .find(|i| i.interface_number() == 0 && i.alternate_setting() == 0)
            .map(|i| {
                i.endpoints()
                    .take(16)
                    .map(|e| {
                        let dir = if e.address() & 0x80 == 0 { "out" } else { "in" };
                        format!("{:02x} {dir} {:?}", e.address(), e.transfer_type())
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn endpoints_from_device(device: &nusb::Device) -> String {
        device
            .active_configuration()
            .ok()
            .map(|config| describe_interface0_endpoints(&config))
            .unwrap_or_default()
    }

    fn open_identified(
        port: Option<&str>,
        expected: Option<&str>,
    ) -> Result<(String, UsbPipe), String> {
        let mut boards: Vec<_> = nusb::list_devices()
            .wait()
            .map_err(|error| format!("USB enumeration failed: {error}"))?
            .filter(|info| {
                let board = native_identity(info, GalvoUsbBoardHint::Bsl);
                board.is_bsl_board() && port.is_none_or(|port| board.port_path() == port)
            })
            .collect();
        let info = match (boards.len(), port) {
            (0, None) => return Err("No galvo laser is connected over USB.".into()),
            (0, Some(_)) => return Err("The selected galvo laser is not connected.".into()),
            (1, _) => boards.remove(0),
            (found, _) => {
                return Err(format!(
                    "{found} galvo lasers are connected. Connect only one."
                ));
            }
        };
        let selected = native_identity(&info, GalvoUsbBoardHint::Bsl).port_path();
        let fingerprint = controller_fingerprint(&selected, info.serial_number(), expected)?;
        Ok((selected, open_pipe(&info, fingerprint)?))
    }

    /// Ephemeral identity only. Neither the USB serial nor the fingerprint is
    /// part of a discovery message, saved machine profile, or diagnostic report.
    #[derive(Clone)]
    pub struct E3Target {
        id: nusb::DeviceId,
        address: u8,
        version: u16,
        fingerprint: String,
    }

    fn e3_device(port: &str) -> Result<nusb::DeviceInfo, String> {
        let mut found = nusb::list_devices()
            .wait()
            .map_err(|error| format!("USB enumeration failed: {error}"))?
            .filter(|info| {
                (info.vendor_id(), info.product_id()) == (0x7580, 0x0101)
                    && super::e3::matches(
                        &native_identity(info, GalvoUsbBoardHint::BslIdentificationOnly),
                        port,
                    )
            });
        let info = found
            .next()
            .ok_or("No matching E3 board at the selected USB port. Scan again.")?;
        if found.next().is_some() {
            return Err("More than one E3 board matches this port.".into());
        }
        Ok(info)
    }

    pub fn identify_e3(port: &str) -> Result<E3Target, String> {
        let info = e3_device(port)?;
        Ok(E3Target {
            id: info.id(),
            address: info.device_address(),
            version: info.device_version(),
            fingerprint: controller_fingerprint(port, info.serial_number(), None)?,
        })
    }

    /// One explicit diagnostic on the selected board. Never register it as a
    /// session, negotiate another protocol or open the list endpoints.
    pub fn read_e3_status(port: &str, target: &E3Target) -> super::e3::StatusResult {
        use super::e3::Failure;
        let _setup = SETUP.try_lock().map_err(|_| (Failure::Busy, BUSY.into()))?;
        let controller = lock().ok_or_else(|| (Failure::Busy, BUSY.into()))?;
        if controller.is_some() {
            return Err((
                Failure::Busy,
                "Disconnect the galvo controller before reading E3 status.".into(),
            ));
        }
        let info = e3_device(port).map_err(|e| (Failure::Rescan, e))?;
        if target.id != info.id()
            || target.address != info.device_address()
            || target.version != info.device_version()
        {
            return Err((
                Failure::Rescan,
                "The E3 USB device changed. Scan again.".into(),
            ));
        }
        let fingerprint =
            controller_fingerprint(port, info.serial_number(), Some(&target.fingerprint))
                .map_err(|e| (Failure::Rescan, e))?;
        let mut pipe = open_pipe(&info, fingerprint).map_err(|e| (Failure::Open, e))?;
        super::e3::read_once(&mut pipe).map_err(|(kind, e)| (kind, pipe.with_endpoints(e)))
    }

    fn open_pipe(info: &nusb::DeviceInfo, fingerprint: String) -> Result<UsbPipe, String> {
        // On Windows the board answers through whichever driver Windows bound
        // to it. WinUSB is the system's own; anything else may be the maker's.
        #[cfg(windows)]
        if !super::windows_driver::is_winusb(info.driver()) {
            return open_cypress(info, fingerprint);
        }
        let device = info.open().wait().map_err(|error| {
            format!(
                "{}Opening the laser over USB failed: {error}",
                refused(&error)
            )
        })?;
        let config = device
            .active_configuration()
            .map_err(|error| format!("Reading the USB layout failed: {error}"))?;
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
            // The layout it has instead goes into the message, so a bug
            // report shows what kind of board this is.
            let found: Vec<String> = config
                .interface_alt_settings()
                .take(8)
                .map(|i| {
                    let endpoints: Vec<String> = i
                        .endpoints()
                        .take(8)
                        .map(|e| format!("{:02x} {:?}", e.address(), e.transfer_type()))
                        .collect();
                    format!(
                        "interface {} alt {} class {:02x} with {}",
                        i.interface_number(),
                        i.alternate_setting(),
                        i.class(),
                        if endpoints.is_empty() {
                            "no endpoints".to_owned()
                        } else {
                            endpoints.join(", ")
                        }
                    )
                })
                .collect();
            return Err(format!(
                "This controller's USB layout is not the one Beam Bench knows (it has {}).",
                if found.is_empty() {
                    "no interfaces".to_owned()
                } else {
                    found.join("; ")
                }
            ));
        }
        let interface = device.claim_interface(0).wait().map_err(|error| {
            format!(
                "{}The laser is in use by another program, or USB access was refused: {error}",
                refused(&error)
            )
        })?;
        let endpoint = |error: nusb::Error| format!("Opening the control pipe failed: {error}");
        let endpoints = describe_interface0_endpoints(&config);
        Ok(UsbPipe::new(
            Transport::Usb {
                out: interface
                    .endpoint::<Bulk, Out>(COMMAND_OUT)
                    .map_err(endpoint)?,
                input: interface
                    .endpoint::<Bulk, In>(STATUS_IN)
                    .map_err(endpoint)?,
                interface,
                list: None,
            },
            fingerprint,
            endpoints,
        ))
    }

    impl UsbPipe {
        fn new(link: Transport, fingerprint: String, endpoints: String) -> Self {
            Self {
                link,
                fingerprint,
                endpoints,
                sent: false,
                settled: false,
                list_settled: false,
                broken: false,
            }
        }

        fn with_endpoints(&self, error: String) -> String {
            if self.endpoints.is_empty() || error.contains("[endpoints:") {
                error
            } else {
                format!("{error} [endpoints: {}]", self.endpoints)
            }
        }
    }

    /// The board through the maker's Cypress driver, or a plain message
    /// when Windows has no driver for it that Beam Bench can use.
    #[cfg(windows)]
    fn open_cypress(info: &nusb::DeviceInfo, fingerprint: String) -> Result<UsbPipe, String> {
        let file = crate::bsl::cypress::open(info)
            .map_err(|error| super::windows_driver::missing(info.driver(), &error))?;
        let endpoints = info
            .open()
            .wait()
            .map(|device| endpoints_from_device(&device))
            .unwrap_or_default();
        Ok(UsbPipe::new(
            Transport::Cypress(file),
            fingerprint,
            endpoints,
        ))
    }

    fn exchange<T>(
        pipe: &mut UsbPipe,
        read: impl FnOnce(&mut UsbPipe) -> Result<T, String>,
    ) -> Result<T, String> {
        pipe.sent = false;
        let result = read(pipe).map_err(|error| pipe.with_endpoints(error));
        // An exchange on the list pipe leaves the control pipe as it was.
        pipe.settled = result.is_ok() && (pipe.sent || pipe.settled);
        result
    }

    impl Session {
        fn open(port: Option<&str>) -> Result<Self, String> {
            let (port, pipe) = open_identified(port, None)?;
            Ok(Self {
                port,
                fingerprint: pipe.fingerprint.clone(),
                pipe: Some(pipe),
            })
        }

        fn exchange<T>(
            &mut self,
            read: impl FnOnce(&mut UsbPipe) -> Result<T, String>,
        ) -> Result<T, String> {
            let pipe = match &mut self.pipe {
                Some(pipe) => pipe,
                closed => {
                    let (_, pipe) = open_identified(Some(&self.port), Some(&self.fingerprint))?;
                    closed.insert(pipe)
                }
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
            None => Err("The connection is closed.".into()),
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
        begin_identified_session(port).map(|(board, _)| board)
    }

    /// Capture the identity from the same USB handle as the status reply.
    pub fn begin_identified_session(port: &str) -> Result<(BoardStatus, String), String> {
        let _setup = SETUP.try_lock().map_err(|_| BUSY)?;
        let mut controller = lock().ok_or(BUSY)?;
        if controller.is_some() {
            return Err("Another session owns the controller.".into());
        }
        let mut session = Session::open(Some(port))?;
        let board = session.exchange(status_with)?;
        *SESSION_PORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.port.clone());
        let identity = session.fingerprint.clone();
        *controller = Some(session);
        Ok((board, identity))
    }

    pub fn end_session() {
        let mut controller = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
        *controller = None;
        *SESSION_PORT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// `None` while another read holds the connection.
    pub fn poll_session(port: &str) -> Result<Option<BoardStatus>, String> {
        in_session(port, status_with)
    }

    // Two independently observed G3 height measurements: AA22 bit zero
    // only. Never select a source, fire, upload a list or change the lamp.
    pub fn set_focus_pilot(
        port: &str,
        guard: &crate::bsl::cover::FocusGuard,
        enabled: bool,
    ) -> Result<u32, String> {
        let mut controller = wait_lock()?;
        let mut link = held(&mut controller, port)?;
        if link.fingerprint()? != guard.controller_fingerprint() {
            return Err("G3 identity changed.".into());
        }
        let before = link.session.exchange(idle_ports_with)?;
        if !enabled && before.output_mask & 1 == 0 {
            return Err("The focus pilot was already off.".into());
        }
        let wanted = (before.output_mask & !1) | u32::from(enabled);
        if before.output_mask != wanted {
            link.session
                .exchange(|pipe| write_outputs_with(pipe, u32::from(enabled), 1))?;
        }
        let after = link.session.exchange(idle_ports_with)?;
        if after.output_mask != wanted {
            return Err(format!(
                "Pilot feedback mismatch: expected {wanted}, read {}.",
                after.output_mask
            ));
        }
        Ok(after.output_mask)
    }

    pub fn read_session_ports(port: &str) -> Result<PortLevels, String> {
        in_session(port, idle_ports_with)?.ok_or_else(|| BUSY.into())
    }

    /// Set or clear a single general-purpose output bit (`0..32`) while the
    /// controller is idle. Never touches any other output bit.
    pub fn write_session_output_bit(port: &str, bit: u8, high: bool) -> Result<(), String> {
        if bit >= 32 {
            return Err("Output bit index must be between 0 and 31.".into());
        }
        let mask = 1u32 << bit;
        let value = if high { mask } else { 0 };
        in_session(port, |pipe| {
            let _ = idle_ports_with(pipe)?;
            write_outputs_with(pipe, value, mask)
        })?
        .ok_or_else(|| BUSY.into())
    }

    /// The connection as one controller that takes one request at a time.
    struct Link<'a> {
        session: &'a mut Session,
        opened: Instant,
    }

    impl<'a> Link<'a> {
        fn new(session: &'a mut Session) -> Self {
            Self {
                session,
                opened: Instant::now(),
            }
        }
    }

    impl Controller for Link<'_> {
        fn status(&mut self) -> Result<StatusReply, String> {
            self.session.exchange(query_status)
        }
        /// A stop that was sent twice is still a stop. The second try reopens
        /// the controller when the first one lost it.
        fn stop(&mut self) -> Result<(), String> {
            self.session
                .exchange(stop_with)
                .or_else(|_| self.session.exchange(stop_with))
        }
        fn allow_run(&mut self) -> Result<(), String> {
            self.session.exchange(allow_run_with)
        }
        fn hold(&mut self, on: bool) -> Result<(), String> {
            self.session.exchange(|pipe| hold_with(pipe, on))
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            self.session.exchange(|pipe| {
                send_list_with(pipe, transfer)?;
                pipe.list_settled = true;
                Ok(())
            })
        }
        fn write_outputs(&mut self, value: u32, mask: u32) -> Result<(), String> {
            self.session
                .exchange(|pipe| write_outputs_with(pipe, value, mask))
        }
        fn send_setting(&mut self, request: &[u8]) {
            let _ = self
                .session
                .exchange(|pipe| send_setting_with(pipe, request));
        }
        fn fingerprint(&mut self) -> Result<String, String> {
            self.session.exchange(|pipe| Ok(pipe.fingerprint.clone()))
        }
        fn elapsed(&self) -> Duration {
            self.opened.elapsed()
        }
        fn pause(&mut self, time: Duration) {
            std::thread::sleep(time);
        }
    }

    impl LiftController for Link<'_> {
        fn axes(&mut self) -> Result<lift::AxisReply, String> {
            self.session.exchange(axes_with)
        }
    }

    impl crate::bsl::rotary::BslRotaryTransport for Link<'_> {
        fn status(&mut self) -> Result<crate::bsl::rotary::BslRotaryStatus, String> {
            let reply = Controller::status(self)?;
            let idle = reply.list_state() == Ok(crate::bsl::sdk::ListState::Idle)
                || (reply.ready && reply.activity == 3);
            Ok(crate::bsl::rotary::BslRotaryStatus {
                ready: reply.ready,
                idle,
            })
        }
        fn stop(&mut self) -> Result<(), String> {
            Controller::stop(self)
        }
        fn allow_run(&mut self) -> Result<(), String> {
            Controller::allow_run(self)
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            Controller::send_list(self, transfer)
        }
        fn elapsed(&self) -> Duration {
            Controller::elapsed(self)
        }
        fn pause(&mut self, duration: Duration) {
            Controller::pause(self, duration)
        }
    }

    /// The desktop's connection, waited for. A stop is never refused as busy.
    fn held<'a>(
        controller: &'a mut MutexGuard<'static, Option<Session>>,
        port: &str,
    ) -> Result<Link<'a>, String> {
        controller
            .as_mut()
            .filter(|session| session.port == port)
            .map(Link::new)
            .ok_or_else(|| "The connection is closed.".into())
    }

    /// Stop the controller of the desktop's connection and wait for it to
    /// report idle.
    pub fn stop_session(port: &str) -> Result<BoardStatus, String> {
        let mut controller = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
        let mut link = held(&mut controller, port)?;
        link.stop()?;
        let id = link.fingerprint()?;
        let shutdown = fiber_shutdown_pending(&id);
        let board = finish_stop(&mut link, shutdown)?;
        if shutdown {
            pending().get_or_insert_default().remove(&id);
        }
        Ok(board)
    }

    /// Both axis counters of the idle controller: on the desktop's connection
    /// when `port` names it, otherwise on the only connected controller.
    pub fn read_axes(port: Option<&str>, z_axis: Option<u8>) -> Result<AxisReadback, String> {
        let mut controller = wait_lock()?;
        match (controller.as_mut(), port) {
            (Some(session), Some(port)) if session.port != port => {
                Err("The connection is closed.".into())
            }
            (Some(session), _) => lift::read(&mut Link::new(session), z_axis),
            (None, Some(_)) => Err("The connection is closed.".into()),
            (None, None) => {
                let mut session = Session::open(None)?;
                lift::read(&mut Link::new(&mut session), z_axis)
            }
        }
    }

    /// The control pipe as the board-file reader uses it.
    struct FileLink<'a>(&'a mut UsbPipe);

    impl crate::bsl::board_files::ControlLink for FileLink<'_> {
        fn exchange(&mut self, request: &[u8]) -> Result<Vec<u8>, String> {
            super::exchange_file(self.0, request)
        }
        fn pause(&mut self, time: Duration) {
            std::thread::sleep(time);
        }
    }

    /// A quick look at whether the connected board answers file requests yet.
    /// Never opens a different device if the session has ended.
    pub fn answers_file_requests(port: &str) -> Result<bool, String> {
        let _setup = SETUP.try_lock().map_err(|_| BUSY)?;
        let mut controller = wait_lock()?;
        let link = held(&mut controller, port)?;
        link.session.exchange(|pipe| {
            super::discard_old_replies(pipe)?;
            crate::bsl::board_files::answers_file_requests(&mut FileLink(pipe))
        })
    }

    /// Verify imported focus parameters using only the reserved controller.
    /// Never open a different device if the session has ended.
    pub fn read_focus_files(
        port: &str,
        guard: &crate::bsl::cover::FocusGuard,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<crate::bsl::board_files::BoardFile>, String> {
        let _setup = SETUP.try_lock().map_err(|_| BUSY)?;
        let mut controller = wait_lock()?;
        let mut link = held(&mut controller, port)?;
        if link.fingerprint()? != guard.controller_fingerprint() {
            return Err("G3 identity changed.".into());
        }
        link.session.exchange(|pipe| {
            let drained = super::discard_old_replies(pipe)?;
            crate::bsl::board_files::read_focus_files(&mut FileLink(pipe), cancelled)
                .map_err(|error| format!("{error}{}", drained.note()))
        })
    }

    /// Every file the board keeps for its laser: on the desktop's connection
    /// when `port` names it, otherwise on the only connected controller.
    pub fn read_board_files(
        port: Option<&str>,
    ) -> Result<Vec<crate::bsl::board_files::BoardFile>, String> {
        let read = |pipe: &mut UsbPipe| {
            // An answer left from an earlier, interrupted read must not be
            // taken for the first answer of this one.
            let drained = super::discard_old_replies(pipe)?;
            crate::bsl::board_files::read_all(&mut FileLink(pipe))
                .map_err(|error| format!("{error}{}", drained.note()))
        };
        let _setup = SETUP.try_lock().map_err(|_| BUSY)?;
        let connected = SESSION_PORT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let (Some(wanted), Some(active)) = (port, connected.as_deref())
            && wanted != active
        {
            return exchange(&mut open(Some(wanted))?, read);
        }
        let mut controller = wait_lock()?;
        match (controller.as_mut(), port) {
            (Some(session), requested) if requested.is_none_or(|p| p == session.port) => {
                session.exchange(read)
            }
            // A different board was explicitly selected in Discovery. Do not
            // switch or reuse the desktop's connection for this one-shot read.
            (_, requested) => exchange(&mut open(requested)?, read),
        }
    }

    /// Switch the camera work light: on the desktop's connection when `port`
    /// names it, otherwise on the only connected controller.
    pub fn set_work_light(port: Option<&str>, level: BslWorkLight) -> Result<(), String> {
        let on = |session: &mut Session, level| {
            switch_work_light(level, |request| session.exchange(|pipe| request(pipe)))
        };
        let mut controller = wait_lock()?;
        match (controller.as_mut(), port) {
            (Some(session), Some(port)) if session.port != port => {
                Err("The connection is closed.".into())
            }
            (Some(session), _) => on(session, level),
            (None, Some(_)) => Err("The connection is closed.".into()),
            (None, None) => {
                let mut session = Session::open(None)?;
                on(&mut session, level)
            }
        }
    }

    // Hold CONTROLLER through the check and the operation. Stop and the
    // dedicated oscillator-off list must remain available while latched.
    fn checked(mut link: Link<'_>) -> Result<Link<'_>, String> {
        crate::bsl::sdk::check_fiber_shutdown(&link.fingerprint()?)?;
        Ok(link)
    }

    /// Keep the controller reserved for the entire manual jog.
    pub fn jog_lift_session(
        port: &str,
        index: u8,
        pulses: i32,
        guard: &crate::bsl::cover::FocusGuard,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AxisReadback, String> {
        let mut controller = wait_lock()?;
        lift::jog(
            &mut checked(held(&mut controller, port)?)?,
            index,
            pulses,
            guard,
            cancelled,
        )
        .map_err(|e| e.to_string())
    }

    /// Move the focus lift by one step on the desktop's connection, which it
    /// keeps until the lift is at rest and the controller is idle again.
    pub fn step_lift_session(
        port: &str,
        index: u8,
        pulses: i32,
        expected: [u32; 2],
        guard: &crate::bsl::cover::FocusGuard,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AxisReadback, String> {
        let mut controller = wait_lock()?;
        lift::autofocus_from(
            &mut checked(held(&mut controller, port)?)?,
            index,
            pulses,
            guard,
            cancelled,
            expected,
        )
        .map_err(|e| e.to_string())
    }

    /// Move the focus lift by `pulses` on the desktop's connection, in as
    /// many steps as that takes. Returns the pulses that are left: a distance
    /// smaller than the smallest step cannot be sent.
    pub fn move_lift_session(
        port: &str,
        pulses: i32,
        cover: &DoorInput,
        cancelled: &dyn Fn() -> bool,
    ) -> super::LiftMove {
        let run = || {
            let mut controller = wait_lock()?;
            let mut link = checked(held(&mut controller, port)?)?;
            let before = lift::position(&mut link)?;
            let left =
                lift::move_by(&mut link, pulses, cover, cancelled).map_err(|e| e.to_string());
            // Where the lift is now, whatever became of the move.
            let moved = lift::position(&mut link)
                .ok()
                .map(|after| (i64::from(after) - i64::from(before)) as i32);
            Ok((left, moved))
        };
        match run() {
            Ok((left, moved)) => super::LiftMove { left, moved },
            Err(error) => super::LiftMove {
                left: Err(error),
                moved: Some(0),
            },
        }
    }

    pub fn center_mirrors_session(
        port: &str,
        grid: &crate::bsl::calibration::GridCorrection,
        guard: &crate::bsl::cover::FocusGuard,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BoardStatus, String> {
        let map = grid
            .lens_map()
            .ok_or("The laser needs its lens map to center the mirrors.")?;
        let mut controller = wait_lock()?;
        crate::bsl::sdk::check_fiber_shutdown(guard.controller_fingerprint())?;
        frame::center(&mut held(&mut controller, port)?, map, guard, cancelled)
    }

    /// Trace a job's outline on the desktop's connection until `cancelled`.
    /// It takes the lens map of the machine's profile.
    pub fn preview_outline_session(
        port: &str,
        list: &crate::bsl::mirror::MirrorList,
        grid: &crate::bsl::calibration::GridCorrection,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BoardStatus, String> {
        let map = grid.lens_map().ok_or(
            "This machine's profile has no lens map yet. Beam Bench needs one to frame from this computer.",
        )?;
        let mut controller = wait_lock()?;
        frame::preview(
            &mut checked(held(&mut controller, port)?)?,
            list,
            map,
            cancelled,
        )
    }

    /// The same, for a frame whose outline can be replaced while it runs.
    pub fn preview_live_outline_session(
        port: &str,
        list: &crate::bsl::mirror::MirrorList,
        grid: &crate::bsl::calibration::GridCorrection,
        cancelled: &dyn Fn() -> bool,
        live: &super::LiveOutline,
    ) -> Result<BoardStatus, String> {
        let map = grid.lens_map().ok_or(
            "This machine's profile has no lens map yet. Beam Bench needs one to frame from this computer.",
        )?;
        let mut controller = wait_lock()?;
        frame::preview_live(
            &mut checked(held(&mut controller, port)?)?,
            list,
            map,
            cancelled,
            Some(live),
        )
    }

    /// Two equal input readings of the idle controller, with its identity.
    pub fn read_session_cover(port: &str) -> Result<CoverReading, String> {
        let mut controller = lock().ok_or(BUSY)?;
        let mut link = held(&mut controller, port)?;
        let controller_sha256 = link.fingerprint()?;
        let first = link.session.exchange(idle_ports_with)?;
        link.pause(Duration::from_millis(100));
        let second = link.session.exchange(idle_ports_with)?;
        if link.fingerprint()? != controller_sha256 || first.input_mask != second.input_mask {
            return Err(
                "The controller or its input levels changed during the cover reading.".into(),
            );
        }
        Ok(CoverReading {
            input_mask: second.input_mask,
            controller_sha256,
            board: second.board_after_read,
        })
    }

    /// Run a marking job on the desktop's connection, which it keeps until
    /// the job has ended and the controller is idle again.
    #[expect(
        clippy::too_many_arguments,
        reason = "A job, its safety inputs and its progress callbacks."
    )]
    pub fn run_job_session(
        port: &str,
        encoded: super::EncodedJob,
        cover: &DoorInput,
        group_timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        pause_wanted: &dyn Fn() -> bool,
        on_paused: &dyn Fn(bool),
        on_busy: &dyn Fn(),
        on_progress: &dyn Fn(usize),
        on_pass: &dyn Fn(usize),
        on_lift: &dyn Fn(i32),
    ) -> Result<JobRun, String> {
        let id = cover.controller_fingerprint();
        let mut controller = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
        let mut link = checked(held(&mut controller, port)?)?;
        crate::bsl::sdk::check_fiber_shutdown(id)?;
        let needs_shutdown = std::cell::Cell::new(false);
        if encoded.switches_source() {
            pending().get_or_insert_default().insert(id.to_owned());
        }
        let lift_fault = std::cell::Cell::new(false);
        let result = job::run_job(
            &mut link,
            &Job {
                encoded: &encoded,
                cover,
                group_timeout,
                cancelled,
                pause_wanted,
                on_paused,
                on_busy,
                on_progress,
                on_pass,
                on_lift,
                needs_shutdown: &needs_shutdown,
                lift_fault: &lift_fault,
            },
        );
        if encoded.switches_source() && !needs_shutdown.get() {
            pending().get_or_insert_default().remove(id);
        }
        result
    }

    /// Turn the BSL rotary axis by `steps` motor steps on the desktop's
    /// connection, interruptible by `cancelled`.
    pub fn turn_rotary_session(
        port: &str,
        steps: i64,
        steps_per_rotation: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::bsl::rotary::RotaryTurnOutcome, String> {
        let mut controller = wait_lock()?;
        let mut link = checked(held(&mut controller, port)?)?;
        crate::bsl::rotary::execute_turn(&mut link, steps, steps_per_rotation, cancelled)
    }

    /// Lower a non-G3 BSL galvo head by `down_mm` millimetres using the
    /// downward-only `03 a0` Z-axis primitive, interruptible by `cancelled`.
    pub fn step_generic_z_session(
        port: &str,
        down_mm: f64,
        config: &beambench_core::galvo::GalvoZAxisConfig,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::bsl::rotary::RotaryTurnOutcome, String> {
        let mut controller = wait_lock()?;
        let mut link = checked(held(&mut controller, port)?)?;
        crate::bsl::z_axis::execute_z_down(&mut link, down_mm, config, cancelled)
    }

    /// Run a wait-only list on the desktop's connection, which it keeps until
    /// the list has ended and the controller is idle again.
    pub fn run_wait_session(
        port: &str,
        wait_ms: u32,
        cancelled: &dyn Fn() -> bool,
        on_busy: &dyn Fn(),
    ) -> Result<WaitRun, String> {
        let mut controller = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
        run_wait(
            &mut checked(held(&mut controller, port)?)?,
            wait_ms,
            cancelled,
            on_busy,
        )
    }

    #[test]
    fn reopening_checks_the_serial_or_falls_back_to_the_selected_port() {
        let fingerprint = controller_fingerprint("a", Some("original"), None).unwrap();
        let expected = Some(fingerprint.as_str());
        assert!(controller_fingerprint("a", Some("original"), expected).is_ok());
        assert!(controller_fingerprint("a", Some("other"), expected).is_err());
        assert!(controller_fingerprint("a", None, expected).is_err());

        let fallback = controller_fingerprint("a", None, None).unwrap();
        assert!(controller_fingerprint("a", Some(""), Some(&fallback)).is_ok());
        assert!(controller_fingerprint("b", None, Some(&fallback)).is_err());
    }

    /// The pause check, on the only connected controller.
    pub fn run_pause_check_once() -> Result<PauseCheck, String> {
        let held = lock().ok_or(BUSY)?;
        if held.is_some() {
            return Err("Another session owns the controller.".into());
        }
        let mut session = Session::open(None)?;
        check_pause(&mut checked(Link::new(&mut session))?)
    }

    /// The same outside a connection, on the only connected controller.
    pub fn run_wait_once(wait_ms: u32) -> Result<WaitRun, String> {
        let held = lock().ok_or(BUSY)?;
        if held.is_some() {
            return Err("Another session owns the controller.".into());
        }
        let mut session = Session::open(None)?;
        run_wait(
            &mut checked(Link::new(&mut session))?,
            wait_ms,
            &|| false,
            &|| {},
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// The idle reply of one Gweike G3, with all inputs high and output 1 set.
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
        /// Control frames of any other length.
        frames: Vec<Vec<u8>>,
        reopen: bool,
        fail_send: bool,
        lists: Vec<Vec<u8>>,
        list_answers: VecDeque<Vec<u8>>,
    }

    impl FakePipe {
        fn answering(answers: impl IntoIterator<Item = Vec<u8>>) -> Self {
            Self {
                answers: answers.into_iter().map(Ok).collect(),
                ..Self::default()
            }
        }
    }

    #[test]
    fn e3_status_accepts_a_wide_raw_buffer_without_relaxing_job_flow_control() {
        let mut raw = reply(0, 3);
        raw[20..22].copy_from_slice(&0x7ff1_u16.to_be_bytes());
        let mut pipe = FakePipe::answering([raw.clone()]);
        pipe.stale.push_back(Ok(IDLE.to_vec()));
        let status = e3::read_once(&mut pipe).unwrap();
        assert_eq!(
            (status.activity, status.flag, status.buffer_word),
            (3, 0, 0x7ff1)
        );
        assert_eq!(pipe.sent, [STATUS_REQUEST]);
        assert!(pipe.frames.is_empty() && pipe.lists.is_empty() && !pipe.reopen);
        assert_eq!(
            StatusReply::parse_checked(&raw).unwrap_err(),
            "invalid_free_blocks"
        );
        for index in [0, 3, 4, 5, 6, 7, 18, 39] {
            let mut bad = raw.clone();
            bad[index] ^= 2;
            let mut pipe = FakePipe::answering([bad, raw.clone()]);
            assert!(e3::read_once(&mut pipe).is_err());
            assert_eq!(pipe.sent, [STATUS_REQUEST]);
            assert!(pipe.frames.is_empty() && pipe.lists.is_empty() && !pipe.reopen);
        }
        let mut pipe = FakePipe::answering([raw[..22].to_vec()]);
        assert!(e3::read_once(&mut pipe).is_err());
        let mut pipe = FakePipe::default();
        assert!(e3::read_once(&mut pipe).is_err());
        assert_eq!(pipe.sent, [STATUS_REQUEST]);
        assert!(pipe.frames.is_empty() && pipe.lists.is_empty() && !pipe.reopen);
    }

    #[test]
    fn endless_stale_replies_fail_closed_but_stop_is_still_sent() {
        let noisy = || FakePipe {
            stale: (0..20).map(|_| Ok(COMMAND_ACK.to_vec())).collect(),
            ..FakePipe::answering([COMMAND_ACK.to_vec()])
        };
        let mut pipe = noisy();
        assert!(allow_run_with(&mut pipe).is_err());
        assert!(pipe.sent.is_empty());
        let mut pipe = noisy();
        assert!(stop_with(&mut pipe).is_err());
        assert_eq!(pipe.sent, [STOP_REQUEST]);
        assert!(!pipe.stale.is_empty());
    }

    impl ControlPipe for FakePipe {
        fn send_frame(&mut self, frame: &[u8]) -> io::Result<()> {
            self.frames.push(frame.to_vec());
            Ok(())
        }
        fn send_older(&mut self, question: &[u8; OLDER_FRAME]) -> io::Result<()> {
            self.reopen = true;
            self.send_frame(question)
        }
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
            if self.sent.is_empty() && self.frames.is_empty() {
                return self.stale.pop_front().unwrap_or_else(timed_out);
            }
            self.answers.pop_front().unwrap_or_else(timed_out)
        }
        fn send_list(&mut self, transfer: &[u8]) -> io::Result<()> {
            self.lists.push(transfer.to_vec());
            Ok(())
        }
        fn receive_list(&mut self) -> io::Result<Vec<u8>> {
            self.list_answers
                .pop_front()
                .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "timed out"))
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
            assert!(error.contains("[bsl_state_unknown]"), "{error}");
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
            assert_eq!(error, "The laser must be idle to compare its inputs.");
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
    fn recorded_status_uses_real_parser_without_a_device() {
        assert_eq!(recorded_status(&STATUS_REQUEST, &IDLE), Some("idle"));
        assert_eq!(
            recorded_status(&STATUS_REQUEST, &IDLE[..38]),
            Some("unrecognized")
        );
        assert_eq!(recorded_status(&[1, 2], &IDLE), None);
        let mut unusual = IDLE;
        unusual[10] = 9;
        assert_eq!(recorded_status(&STATUS_REQUEST, &unusual), Some("unknown"));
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
        // The error shows the reply length and bounded 8-byte header with rejection reason.
        let shown: Vec<String> = junk()
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let expected_piece = format!(
            "{} bytes: {} ... [reason: wrong_length]",
            junk().len(),
            shown.join(" ")
        );
        assert!(
            error.starts_with(
                "[bsl_unexpected_reply] The laser answered, but not with a status reply"
            ),
            "{error}"
        );
        assert!(error.contains(&expected_piece), "{error}");
        assert_eq!(bytes_shown(&[]), "0 bytes: ");
        assert_eq!(
            bytes_shown(&[0xab; 41]),
            format!("41 bytes: {} ...", ["ab"; 8].join(" "))
        );
        // Bytes past the 8-byte protocol header must never leak into diagnostic errors.
        let mut with_payload = [0xfe, 0xff, 0x00, 0x28, 0x81, 0x01, 0xaa, 0xc1].to_vec();
        with_payload.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0xca, 0xfe, 0xba, 0xbe]);
        let preview = bytes_shown(&with_payload);
        assert_eq!(preview, "16 bytes: fe ff 00 28 81 01 aa c1 ...");
        assert!(!preview.contains("de ad"), "{preview}");
        assert!(!preview.contains("ca fe"), "{preview}");
    }

    /// What an older board sends back for a command it does not know.
    const OLDER_REFUSED_STATUS: [u8; 12] = [0, 0, 0xff, 0xff, 0x80, 0, 0xaa, 0x05, 0, 0, 0, 0];

    fn older_answers(answers: &[Option<&[u8]>]) -> FakePipe {
        FakePipe {
            answers: answers
                .iter()
                .map(|answer| {
                    answer
                        .map(<[u8]>::to_vec)
                        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "timed out"))
                })
                .collect(),
            ..FakePipe::default()
        }
    }

    #[test]
    fn short_controller_patterns_are_diagnostic_only() {
        for (flags, expected) in [
            (0x4e, "short_12b_m4_pattern_4e"),
            (0x66, "short_12b_m4_pattern_66"),
            (0x6e, "short_12b_m4_pattern_6e"),
            (0x26, "short_12b_idle_pattern"),
            (0x2e, "short_12b_idle_pattern"),
            (0x0e, "short_12b_running_pattern"),
        ] {
            let reply = [1, 1, flags, 0, 0, 2, 0, 0, 0, 0, 0, 0];
            let req = &OLDER_QUESTIONS[0].1;
            assert_eq!(short_status_shape(&reply), Some(expected));
            assert_eq!(
                observed_control_shape(Some(req), &reply),
                Some("classic_12b_status_0101")
            );
            assert_eq!(short_status_shape(&reply[..11]), None);
            let mut malformed = reply;
            malformed[3] = 1;
            assert_eq!(short_status_shape(&malformed), None);
            assert_eq!(recorded_status(req, &reply), None);
            assert_eq!(
                observed_control_shape(Some(&OLDER_QUESTIONS[1].1), &reply),
                None
            );
            let mut pipe = older_answers(&[Some(&OLDER_REFUSED_STATUS), None, Some(&reply), None]);
            let error = status_with(&mut pipe).unwrap_err();
            assert!(
                error.contains(expected) && error.contains("diagnostics only"),
                "{error}"
            );
        }
        assert_eq!(
            short_status_shape(&[1, 1, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            None
        );
    }

    #[test]
    fn a_board_with_the_older_commands_is_asked_what_it_is() {
        const STATUS: [u8; 12] = [0x01, 0x01, 0x20, 0, 0x12, 0x34, 0x5a, 0, 0, 0, 0, 7];
        const VERSION: [u8; 12] = [0x01, 0x10, 5, 18, 8, 13, 0, 0, 0, 0, 0, 9];
        let mut ask_status = vec![0; 12];
        ask_status[..2].copy_from_slice(&[0x01, 0x01]);
        let mut ask_version = vec![0; 12];
        ask_version[..2].copy_from_slice(&[0x01, 0x10]);
        let refused: Option<&[u8]> = Some(&OLDER_REFUSED_STATUS);
        for (mut pipe, asked) in [
            (
                older_answers(&[refused, None, Some(&STATUS), Some(&VERSION)]),
                vec![ask_status.clone(), ask_version.clone()],
            ),
            // Late replies that arrive together.
            (
                older_answers(&[refused, None, refused, Some(&STATUS), Some(&VERSION)]),
                vec![ask_status.clone(), ask_version.clone()],
            ),
            // Each request brings out the reply to the one before it.
            (
                older_answers(&[
                    refused,
                    None,
                    refused,
                    None,
                    Some(&STATUS),
                    None,
                    Some(&VERSION),
                ]),
                vec![ask_status, ask_version.clone(), ask_version],
            ),
        ] {
            let error = status_with(&mut pipe).unwrap_err();
            assert!(error.starts_with("[bsl_unexpected_reply]"), "{error}");
            for answer in [
                "12 bytes: 01 01 20 00 12 34 5a 00 00 00 00 07",
                "12 bytes: 01 10 05 12 08 0d 00 00 00 00 00 09",
            ] {
                assert!(error.contains(answer), "{error}");
            }
            // Two questions, and nothing that could unlock, switch or mark.
            assert_eq!(pipe.sent, [STATUS_REQUEST]);
            assert_eq!(pipe.frames, asked);
            assert!(pipe.lists.is_empty());
            // Whatever it still sends must not answer a later request.
            assert!(pipe.reopen);
        }
    }

    #[test]
    fn an_older_board_is_also_asked_when_setup_reads_its_settings() {
        let request = [0xfe, 0xff, 0, 0x1e, 0x80, 0, 0xaa, 0xc1, 0x16, 0x0e];
        let mut refused = OLDER_REFUSED_STATUS;
        refused[7] = 0xc1;
        let mut pipe = FakePipe::answering([refused.to_vec()]);
        let error = exchange_file(&mut pipe, &request).unwrap_err();
        assert!(error.starts_with("[bsl_unexpected_reply]"), "{error}");
        assert!(error.contains("[bsl_short_12b_refusal]"), "{error}");
        assert!(error.contains("0101: no answer (timed out)"), "{error}");
        assert!(error.contains("0110: no answer (timed out)"), "{error}");
        assert_eq!(pipe.frames.len(), 3);
        assert_eq!(pipe.frames[0], request);
    }

    #[test]
    fn refusal_alone_or_mixed_replies_never_identify_a_controller() {
        let mut silent = older_answers(&[Some(&OLDER_REFUSED_STATUS), None, None, None]);
        let error = status_with(&mut silent).unwrap_err();
        assert!(error.contains("[bsl_short_12b_refusal]") && error.contains("variant unknown"));
        assert_eq!(
            observed_control_shape(Some(&STATUS_REQUEST), &OLDER_REFUSED_STATUS),
            Some("classic_12b_framed_refusal")
        );
        let ga = [1, 1, 0x26, 0, 0, 2, 0, 0, 12, 0, 0, 0];
        let m4 = [1, 1, 0x66, 0, 0, 2, 0, 0, 3, 0, 0, 0];
        let unknown = [1, 1, 0x66, 0, 0, 2, 0, 0, 12, 0, 0, 0];
        let undecoded = [1, 1, 0x20, 0, 0, 2, 0, 0, 3, 0, 0, 0];
        for (first, second, name) in [
            (ga, ga, Some("GA60")),
            (m4, m4, Some("M4")),
            (ga, m4, None),
            (unknown, m4, None),
            (m4, unknown, None),
            (m4, undecoded, None),
            (undecoded, ga, None),
        ] {
            let mut pipe = older_answers(&[
                Some(&OLDER_REFUSED_STATUS),
                None,
                Some(&first),
                Some(&second),
                None,
            ]);
            let error = status_with(&mut pipe).unwrap_err();
            assert_eq!(error.contains("resembles"), name.is_some(), "{error}");
            if let Some(model) = name {
                assert!(error.contains(model), "{error}");
            } else {
                assert!(error.contains("[bsl_short_12b_refusal]"), "{error}");
            }
            assert!(
                pipe.frames
                    .iter()
                    .all(|f| OLDER_QUESTIONS.iter().any(|(_, q)| q == f.as_slice()))
            );
        }
    }

    #[test]
    fn ga60_firmware_is_only_a_hint_with_consistent_status() {
        let status = [1, 1, 0x26, 0, 0, 15, 189, 0, 12, 0, 0, 0];
        let ga = [1, 16, 5, 18, 8, 13, 0, 0, 0, 0, 0, 0];
        let m4 = [1, 16, 5, 5, 124, 13, 0, 0, 0, 0, 0, 0];
        for (reply, matched) in [(ga, true), (m4, false)] {
            let mut pipe = older_answers(&[
                Some(&OLDER_REFUSED_STATUS),
                None,
                Some(&status),
                Some(&reply),
            ]);
            let message = status_with(&mut pipe).unwrap_err();
            assert_eq!(message.contains("Monport GA60"), matched);
            assert!(message.contains("disabled"));
            assert_eq!(pipe.frames.len(), 2);
        }
        let mut pipe = older_answers(&[
            Some(&OLDER_REFUSED_STATUS),
            None,
            Some(&m4),
            Some(&status),
            Some(&ga),
        ]);
        let message = status_with(&mut pipe).unwrap_err();
        assert!(message.contains("variant unknown") && !message.contains("GA60"));
    }

    #[test]
    fn no_other_board_is_asked_the_older_questions() {
        let mut other_command = OLDER_REFUSED_STATUS;
        other_command[7] = 0x10;
        let mut longer = OLDER_REFUSED_STATUS.to_vec();
        longer.push(0);
        let mut numbered = IDLE;
        numbered[4] = 0x81;
        for answer in [
            other_command.to_vec(),
            longer,
            numbered.to_vec(),
            POWER_ON_FRAME.to_vec(),
            vec![0x01, 0x01, 0x20, 0, 0x12, 0x34, 0x5a, 0, 0, 0, 0, 0],
            vec![],
        ] {
            let mut pipe = FakePipe::answering([answer]);
            status_with(&mut pipe).unwrap_err();
            assert!(pipe.frames.is_empty(), "{:?}", pipe.frames);
            assert!(!pipe.reopen);
        }
        let mut silent = FakePipe::default();
        status_with(&mut silent).unwrap_err();
        assert!(silent.frames.is_empty());
        // A refusal followed by the right reply is no failure at all.
        let mut late = FakePipe::answering([OLDER_REFUSED_STATUS.to_vec(), IDLE.to_vec()]);
        status_with(&mut late).unwrap();
        assert!(late.frames.is_empty());
    }

    #[test]
    fn rejected_status_replies_are_preserved_when_a_later_read_times_out() {
        // Single 12-byte classic BSL reply followed by silence: must NOT be masked as a plain timeout.
        let classic = vec![0x01, 0x01, 0x20, 0x00, 0x12, 0x34, 0x5a, 0, 0, 0, 0, 0];
        let error = status_with(&mut FakePipe::answering([classic])).unwrap_err();
        assert!(error.starts_with("[bsl_unexpected_reply]"), "{error}");
        assert!(error.contains("12 bytes: 01 01 20 00 12 34 5a"), "{error}");
        assert!(error.contains("wrong_length"), "{error}");
        assert!(error.contains("timed out"), "{error}");

        // Single 40-byte numbered framed reply (offset 4 = 0x81 instead of 0x80) followed by silence.
        let mut numbered = IDLE;
        numbered[4] = 0x81;
        let error = status_with(&mut FakePipe::answering([numbered.to_vec()])).unwrap_err();
        assert!(error.starts_with("[bsl_unexpected_reply]"), "{error}");
        assert!(
            error.contains("40 bytes: fe ff 00 28 81 01 aa 05"),
            "{error}"
        );
        assert!(error.contains("unexpected_sequence_byte"), "{error}");
        assert!(error.contains("timed out"), "{error}");

        // Startup-only 20-byte frame followed by silence.
        let error = status_with(&mut FakePipe::answering([POWER_ON_FRAME.to_vec()])).unwrap_err();
        assert!(error.starts_with("[bsl_unexpected_reply]"), "{error}");
        assert!(error.contains("20 bytes:"), "{error}");
        assert!(error.contains("wrong_length"), "{error}");

        // Drained pre-request frames stay distinct from post-request replies.
        let mut pipe = FakePipe::default();
        pipe.stale.push_back(Ok(vec![0xde, 0xad, 0xbe, 0xef]));
        let error = status_with(&mut pipe).unwrap_err();
        assert!(error.starts_with("[bsl_status_timeout]"), "{error}");
        assert!(
            error.contains("drained 1 pre-request frame(s): 4 bytes: de ad be ef"),
            "{error}"
        );
    }

    #[test]
    fn file_exchange_separates_send_receive_and_preserves_rejected_replies() {
        let send_err = exchange_file_frame(
            Err(io::Error::new(io::ErrorKind::TimedOut, "timed out")),
            || unreachable!(),
        )
        .unwrap_err();
        assert!(
            send_err.starts_with("[bsl_setup_send_timeout]"),
            "{send_err}"
        );
        assert!(
            send_err.contains("Sending the settings request"),
            "{send_err}"
        );

        let recv_err = exchange_file_frame(Ok(()), || {
            Err(io::Error::new(io::ErrorKind::TimedOut, "timed out"))
        })
        .unwrap_err();
        assert!(
            recv_err.starts_with("[bsl_setup_receive_timeout]"),
            "{recv_err}"
        );
        assert!(
            recv_err.contains("Reading the settings reply"),
            "{recv_err}"
        );

        let mut replies = VecDeque::from([
            Ok(vec![0xfe, 0xff, 0, 20, 0x81, 1, 0xaa, 0xc1]),
            Err(io::Error::new(io::ErrorKind::TimedOut, "timed out")),
        ]);
        let rejected_err =
            exchange_file_frame(Ok(()), || replies.pop_front().unwrap()).unwrap_err();
        assert!(
            rejected_err.starts_with("[bsl_unexpected_reply]"),
            "{rejected_err}"
        );
        assert!(
            rejected_err.contains("unexpected_sequence_byte"),
            "{rejected_err}"
        );
        assert!(rejected_err.contains("timed out"), "{rejected_err}");
    }

    #[test]
    fn observed_control_shape_classifies_g3_classic_and_numbered_frames() {
        assert_eq!(
            observed_control_shape(Some(&STATUS_REQUEST), &IDLE),
            Some("idle")
        );
        let c_req = [0x01, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let c_rep = [0x01, 0x01, 0x20, 0, 0x12, 0x34, 0x5a, 0, 0, 0, 0, 0];
        assert_eq!(
            observed_control_shape(Some(&c_req), &c_rep),
            Some("classic_12b_status_0101")
        );
        let v_req = [0x01, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let v_rep = [0x01, 0x10, 5, 18, 8, 13, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            observed_control_shape(Some(&v_req), &v_rep),
            Some("classic_12b_version_0110")
        );
        let mut n_req = STATUS_REQUEST;
        n_req[4] = 0x81;
        n_req[9] = 0x1c;
        let mut n_rep = IDLE;
        n_rep[4] = 0x81;
        assert_eq!(
            observed_control_shape(Some(&n_req), &n_rep),
            Some("numbered_framed_status")
        );
        let m_req = [
            0xfe, 0xff, 0, 20, 0x81, 0, 0xff, 0xf1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xf0,
        ];
        let m_rep = [
            0xfe, 0xff, 0, 20, 0x81, 1, 0xff, 0xf1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xf0,
        ];
        assert_eq!(
            observed_control_shape(Some(&m_req), &m_rep),
            Some("numbered_framed_mode_fff1")
        );
    }

    #[test]
    fn stop_sends_the_one_stop_frame_and_needs_its_acknowledgement() {
        let mut pipe = FakePipe::answering([POWER_ON_FRAME.to_vec(), COMMAND_ACK.to_vec()]);
        // An acknowledgement of an earlier stop does not count for this one.
        pipe.stale.push_back(Ok(COMMAND_ACK.to_vec()));
        stop_with(&mut pipe).unwrap();
        assert_eq!(pipe.sent, [STOP_REQUEST]);
        assert!(pipe.answers.is_empty());

        let mut refused = COMMAND_ACK;
        refused[9] = 1;
        for answer in [
            refused.to_vec(),
            IDLE.to_vec(),
            STOP_REQUEST.to_vec(),
            COMMAND_ACK[..19].to_vec(),
        ] {
            let error = stop_with(&mut FakePipe::answering([
                answer.clone(),
                answer.clone(),
                answer,
            ]))
            .unwrap_err();
            assert_eq!(error, "The laser answered, but did not acknowledge Stop.");
        }
        let error = stop_with(&mut FakePipe::default()).unwrap_err();
        assert!(
            error.starts_with("The laser did not acknowledge Stop"),
            "{error}"
        );
        let mut unplugged = FakePipe {
            fail_send: true,
            ..FakePipe::default()
        };
        let error = stop_with(&mut unplugged).unwrap_err();
        assert!(
            error.starts_with("Sending Stop to the laser failed"),
            "{error}"
        );
    }

    #[test]
    fn stop_goes_out_even_when_old_replies_cannot_be_cleared() {
        let mut pipe = FakePipe::answering([COMMAND_ACK.to_vec()]);
        pipe.stale.push_back(Err(io::Error::other("pipe stalled")));
        assert!(stop_with(&mut pipe).is_err());
        assert_eq!(pipe.sent, [STOP_REQUEST]);
    }

    fn status(ready: u8, activity: u8) -> Result<StatusReply, String> {
        Ok(StatusReply::parse(&reply(ready, activity)).unwrap())
    }

    /// A controller that runs wait lists on a clock of its own.
    #[derive(Default)]
    struct Board {
        now: Duration,
        run_allowed: bool,
        busy_until: Option<Duration>,
        log: Vec<&'static str>,
        /// Returned before the board's own state.
        scripted: VecDeque<Result<StatusReply, String>>,
        refuse_lists: bool,
        ignore_waits: bool,
        paused_at: Option<Duration>,
        /// Pause is acknowledged and does nothing.
        ignore_pause: bool,
    }

    impl Board {
        fn unused<T>() -> Result<T, String> {
            Err("A wait-only list does not use this.".into())
        }
    }

    impl Controller for Board {
        fn status(&mut self) -> Result<StatusReply, String> {
            self.now += Duration::from_millis(1);
            if let Some(scripted) = self.scripted.pop_front() {
                return scripted;
            }
            if self.paused_at.is_some() {
                return status(0, 6);
            }
            match (
                self.busy_until.is_some_and(|end| end > self.now),
                self.run_allowed,
            ) {
                (true, _) => status(0, 3),
                (false, true) => status(1, 3),
                (false, false) => status(1, 1),
            }
        }
        fn stop(&mut self) -> Result<(), String> {
            self.log.push("stop");
            (self.run_allowed, self.busy_until, self.paused_at) = (false, None, None);
            Ok(())
        }
        fn hold(&mut self, on: bool) -> Result<(), String> {
            self.log.push(if on { "pause" } else { "resume" });
            if on && !self.ignore_pause {
                self.paused_at.get_or_insert(self.now);
            } else if let Some(at) = self.paused_at.take() {
                self.busy_until = self.busy_until.map(|end| end + (self.now - at));
            }
            Ok(())
        }
        fn allow_run(&mut self) -> Result<(), String> {
            self.log.push("run");
            self.run_allowed = true;
            Ok(())
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            self.log.push("list");
            if self.refuse_lists {
                return Err("The laser did not acknowledge the list: timed out".into());
            }
            assert_eq!(transfer[transfer.len() - 1], check_byte(transfer));
            let waits = &transfer[LIST_HEADER..transfer.len() - LIST_TRAILER];
            let ticks: u64 = waits
                .chunks(8)
                .filter(|wait| wait.iter().any(|byte| *byte != 0))
                .map(|wait| {
                    assert_eq!(wait[..4], [0x0a, 0, 8, 0]);
                    u64::from(u32::from_be_bytes([wait[4], wait[5], wait[6], wait[7]]))
                })
                .sum();
            if self.run_allowed && !self.ignore_waits {
                let from = self.busy_until.unwrap_or(self.now).max(self.now);
                self.busy_until = Some(from + Duration::from_micros(ticks / 2));
            } else if self.run_allowed {
                self.busy_until = Some(self.now + Duration::from_millis(2));
            }
            Ok(())
        }
        fn write_outputs(&mut self, _value: u32, _mask: u32) -> Result<(), String> {
            Self::unused()
        }
        fn fingerprint(&mut self) -> Result<String, String> {
            Self::unused()
        }
        fn elapsed(&self) -> Duration {
            self.now
        }
        fn pause(&mut self, time: Duration) {
            self.now += time;
        }
    }

    #[test]
    fn between_lists_does_not_confirm_the_final_stop() {
        let mut board = Board {
            scripted: [status(1, 3), status(1, 1)].into(),
            ..Board::default()
        };
        confirm_idle(&mut board).unwrap();
        assert!(board.scripted.is_empty());
        let mut stuck = Board {
            scripted: (0..IDLE_READS).map(|_| status(1, 3)).collect(),
            ..Board::default()
        };
        assert!(confirm_idle(&mut stuck).is_err());
    }

    #[test]
    fn pending_fiber_shutdown_runs_even_if_board_is_ready_between_lists() {
        struct ShutdownBoard {
            replies: VecDeque<Result<StatusReply, String>>,
            log: Vec<&'static str>,
            now: Duration,
        }
        impl Controller for ShutdownBoard {
            fn status(&mut self) -> Result<StatusReply, String> {
                self.replies.pop_front().unwrap()
            }
            fn stop(&mut self) -> Result<(), String> {
                self.log.push("stop");
                Ok(())
            }
            fn allow_run(&mut self) -> Result<(), String> {
                self.log.push("run");
                Ok(())
            }
            fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
                assert_eq!(transfer[transfer.len() - 1], check_byte(transfer));
                self.log.push("list");
                Ok(())
            }
            fn write_outputs(&mut self, _value: u32, _mask: u32) -> Result<(), String> {
                unreachable!()
            }
            fn fingerprint(&mut self) -> Result<String, String> {
                unreachable!()
            }
            fn elapsed(&self) -> Duration {
                self.now
            }
            fn pause(&mut self, time: Duration) {
                self.now += time;
            }
        }
        let mut marked = status(1, 1).unwrap();
        marked.mark_count = 1;
        let mut board = ShutdownBoard {
            replies: [status(1, 3), Ok(marked), status(1, 3), status(1, 1)].into(),
            log: Vec::new(),
            now: Duration::ZERO,
        };
        let confirmed = finish_stop(&mut board, true).unwrap();
        assert_eq!(confirmed.list_state, Some(ListState::Idle));
        assert!(board.replies.is_empty());
        assert_eq!(board.log, ["stop", "run", "list", "stop"]);
    }

    #[test]
    fn a_stop_is_confirmed_only_by_an_idle_and_ready_controller() {
        // Still running, then a state that is not known, then idle.
        let mut board = Board {
            scripted: [status(0, 3), status(0, 1), status(1, 1)].into(),
            ..Board::default()
        };
        let confirmed = confirm_idle(&mut board).unwrap();
        assert_eq!(
            (confirmed.cache_ready, confirmed.list_state),
            (true, Some(ListState::Idle))
        );
        // Two pauses of 20 ms and three reads.
        assert_eq!(board.now, Duration::from_millis(43));

        let mut paused = Board {
            scripted: (0..IDLE_READS + 5).map(|_| status(0, 6)).collect(),
            ..Board::default()
        };
        let error = confirm_idle(&mut paused).unwrap_err();
        assert_eq!(
            error,
            "The laser did not confirm idle after stop. Last status ready=false, activity=6, marks=0"
        );
        assert_eq!(paused.scripted.len(), 5);

        // A read that fails is not waited out.
        let mut unplugged = Board {
            scripted: [Err("unplugged".to_owned()), status(1, 1)].into(),
            ..Board::default()
        };
        assert_eq!(confirm_idle(&mut unplugged).unwrap_err(), "unplugged");
        assert_eq!(unplugged.scripted.len(), 1);
    }

    #[test]
    fn every_frame_ends_in_its_check_byte() {
        for frame in [
            &STATUS_REQUEST[..],
            &STOP_REQUEST,
            &RUN_REQUEST,
            &COMMAND_ACK,
            &OUTPUT_ACK,
            &list_ack(7),
            &IDLE,
        ] {
            assert_eq!(frame[frame.len() - 1], check_byte(frame));
        }
        // Sums past one byte wrap.
        let mut lamp = STOP_REQUEST;
        (lamp[7], lamp[16], lamp[17]) = (0xc8, 0xa9, 0x80);
        assert_eq!(check_byte(&lamp), 0x9b);
    }

    #[test]
    fn a_wait_list_is_packed_as_the_controller_library_packs_it() {
        // 650 ms: 65 waits of 10 ms, 62 to a transfer.
        let transfers = list_transfers(list_delay_chunks(650_000).map(wait_record));
        let wait = [0x0a, 0, 8, 0, 0, 0, 0x4e, 0x20];
        let expected = |number: u8, waits: usize| {
            let size = 6 + waits * 8 + 2;
            let mut frame = vec![0xfe, 0xff, (size >> 8) as u8, size as u8, number, 0];
            frame.extend(wait.repeat(waits));
            frame.extend([0, 0x78]);
            frame
        };
        assert_eq!(transfers, [expected(1, 62), expected(2, 3)]);
        assert_eq!(transfers[0].len(), LIST_TRANSFER);
        // A shorter last wait keeps its own length.
        assert_eq!(wait_record(2_500), [0x0a, 0, 8, 0, 0, 0, 0x13, 0x88]);
        // After transfer 15 the numbers start over.
        let numbers: Vec<u8> = list_transfers((0..62 * 17).map(|_| wait))
            .iter()
            .map(|transfer| transfer[4])
            .collect();
        assert_eq!(numbers[13..], [14, 15, 1, 2]);
    }

    #[test]
    fn records_of_any_length_stay_whole_and_a_short_transfer_is_filled_up() {
        // One power record of ten bytes: filled up to a frame of twenty.
        let power = [0x02, 0x14, 10, 0, 0x23, 0xd6, 1, 0, 0, 0x14];
        assert_eq!(
            list_transfers([power]),
            [[
                0xfe, 0xff, 0, 20, 1, 0, 0x02, 0x14, 10, 0, 0x23, 0xd6, 1, 0, 0, 0x14, 0, 0, 0,
                0x16
            ]]
        );
        // 27 moves of 18 bytes leave 10 bytes of room: the 30-byte record
        // that follows starts the next transfer.
        let step = [
            0x02u8, 0x45, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let pulses = [0x02u8, 0x18, 30, 0];
        let mut records: Vec<Vec<u8>> = vec![step.to_vec(); 27];
        records.push([&pulses[..], &[0; 26]].concat());
        records.push(step.to_vec());
        let transfers = list_transfers(&records);
        assert_eq!(
            transfers.iter().map(Vec::len).collect::<Vec<_>>(),
            [6 + 27 * 18 + 2, 6 + 30 + 18 + 2]
        );
        assert_eq!(transfers[1][6..10], pulses);
        for transfer in &transfers {
            assert_eq!(transfer[transfer.len() - 1], check_byte(transfer));
            assert_eq!(
                usize::from(u16::from_be_bytes([transfer[2], transfer[3]])),
                transfer.len()
            );
        }
    }

    #[test]
    fn an_output_change_names_its_mask_and_value_and_needs_its_own_acknowledgement() {
        // Output 5 low, then high: the two frames recorded for the two sources.
        assert_eq!(
            output_request(0, 0x10),
            [
                0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x22, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0xcc
            ]
        );
        assert_eq!(
            output_request(0x10, 0x10),
            [
                0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x22, 0, 0, 0x10, 0, 0, 0, 0x10, 0, 0, 0, 0, 0xcc
            ]
        );
        let mut pipe = FakePipe::answering([OUTPUT_ACK.to_vec()]);
        write_outputs_with(&mut pipe, 0x10, 0x10).unwrap();
        assert_eq!(pipe.sent, [output_request(0x10, 0x10)]);
        // The acknowledgement of a stop is not the one for an output change.
        let error = write_outputs_with(&mut FakePipe::answering([COMMAND_ACK.to_vec()]), 0, 0x10)
            .unwrap_err();
        assert!(
            error.starts_with("The laser did not acknowledge the output change"),
            "{error}"
        );
    }

    /// A controller that answers each request with the next reply, or not at
    /// all. Like the USB pipe, it takes one request in an exchange.
    #[derive(Default)]
    struct Answering {
        replies: VecDeque<Option<Vec<u8>>>,
        due: Option<Vec<u8>>,
        sent: Vec<[u8; FRAME]>,
        sent_in_exchange: bool,
    }

    impl ControlPipe for Answering {
        fn send_frame(&mut self, _: &[u8]) -> io::Result<()> {
            unreachable!("the work light uses 20-byte frames only")
        }
        fn send_older(&mut self, _: &[u8; OLDER_FRAME]) -> io::Result<()> {
            unreachable!("the work light uses 20-byte frames only")
        }
        fn send(&mut self, frame: &[u8; FRAME]) -> io::Result<()> {
            assert!(!self.sent_in_exchange, "a second request in one exchange");
            self.sent_in_exchange = true;
            self.sent.push(*frame);
            self.due = self.replies.pop_front().flatten();
            Ok(())
        }
        fn receive(&mut self) -> io::Result<Vec<u8>> {
            self.due
                .take()
                .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "timed out"))
        }
        fn send_list(&mut self, _: &[u8]) -> io::Result<()> {
            unreachable!("the work light uses the control pipe only")
        }
        fn receive_list(&mut self) -> io::Result<Vec<u8>> {
            unreachable!("the work light uses the control pipe only")
        }
    }

    #[test]
    fn focus_pilot_matches_height_only_usb_capture() {
        assert_eq!(
            output_request(0, 1),
            [
                254, 255, 0, 20, 128, 0, 170, 34, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 204
            ]
        );
        assert_eq!(
            output_request(1, 1),
            [
                254, 255, 0, 20, 128, 0, 170, 34, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 204
            ]
        );
    }

    #[test]
    fn the_work_light_is_two_acknowledged_commands_to_an_idle_controller() {
        let [(select, select_ack), (on, level_ack)] = work_light::protocol::steps(BslWorkLight::On);
        let [(_, _), (off, _)] = work_light::protocol::steps(BslWorkLight::Off);
        // The first command is an ordinary output change: output 4 high.
        assert_eq!(select, output_request(8, 8));
        assert_eq!(select_ack, OUTPUT_ACK);
        for frame in [select, on, off, select_ack, level_ack] {
            assert_eq!(frame[FRAME - 1], check_byte(&frame));
        }
        let run = |level, replies: Vec<Option<Vec<u8>>>| {
            let mut pipe = Answering {
                replies: replies.into(),
                ..Answering::default()
            };
            let result = switch_work_light(level, |request| {
                pipe.sent_in_exchange = false;
                request(&mut pipe)
            });
            (result, pipe.sent)
        };
        let idle = || Some(IDLE.to_vec());
        for (level, command) in [(BslWorkLight::On, on), (BslWorkLight::Off, off)] {
            let (result, sent) = run(
                level,
                vec![idle(), Some(select_ack.to_vec()), Some(level_ack.to_vec())],
            );
            assert_eq!(result, Ok(()));
            assert_eq!(sent, [STATUS_REQUEST, select, command]);
        }
        // A controller that runs a list, or is paused, is only asked for its status.
        for busy in [reply(0, 4), reply(0, 6)] {
            let (result, sent) = run(BslWorkLight::On, vec![Some(busy)]);
            assert_eq!(
                result.unwrap_err(),
                "The laser must be idle before changing the camera work light."
            );
            assert_eq!(sent, [STATUS_REQUEST]);
        }
        // Without the first acknowledgement the level is never sent.
        let (result, sent) = run(BslWorkLight::On, vec![idle(), Some(level_ack.to_vec())]);
        assert!(
            result
                .unwrap_err()
                .starts_with("Work-light state is unconfirmed"),
        );
        assert_eq!(sent, [STATUS_REQUEST, select]);
        // The level needs its own acknowledgement, not the one of the output change.
        for last in [Some(select_ack.to_vec()), None] {
            let (result, sent) = run(
                BslWorkLight::Off,
                vec![idle(), Some(select_ack.to_vec()), last],
            );
            assert!(
                result
                    .unwrap_err()
                    .starts_with("Work-light state is unconfirmed"),
            );
            assert_eq!(sent, [STATUS_REQUEST, select, off]);
        }
    }

    #[test]
    fn the_mark_count_is_read_from_the_status_reply() {
        let mut frame = IDLE;
        frame[35] = 3;
        assert_eq!(StatusReply::parse(&frame).unwrap().mark_count, 3);
        assert_eq!(StatusReply::parse(&IDLE).unwrap().mark_count, 0);
    }

    #[test]
    fn a_list_transfer_needs_the_acknowledgement_with_its_own_number() {
        let transfer = &list_transfers([wait_record(10_000)])[0];
        let mut pipe = FakePipe {
            list_answers: [list_ack(9).to_vec(), list_ack(1).to_vec()].into(),
            ..FakePipe::default()
        };
        send_list_with(&mut pipe, transfer).unwrap();
        assert_eq!(pipe.lists, std::slice::from_ref(transfer));
        assert!(pipe.sent.is_empty());

        let mut wrong = FakePipe {
            list_answers: (0..4).map(|_| list_ack(2).to_vec()).collect(),
            ..FakePipe::default()
        };
        let error = send_list_with(&mut wrong, transfer).unwrap_err();
        assert_eq!(
            error,
            "The laser answered, but did not acknowledge the list."
        );
        let error = send_list_with(&mut FakePipe::default(), transfer).unwrap_err();
        assert!(
            error.starts_with("The laser did not acknowledge the list"),
            "{error}"
        );
    }

    #[test]
    fn the_run_command_is_one_frame_with_the_same_acknowledgement_as_stop() {
        let mut pipe = FakePipe::answering([COMMAND_ACK.to_vec()]);
        allow_run_with(&mut pipe).unwrap();
        assert_eq!(pipe.sent, [RUN_REQUEST]);
        let error = allow_run_with(&mut FakePipe::default()).unwrap_err();
        assert!(
            error.starts_with("The laser did not acknowledge the run command"),
            "{error}"
        );
    }

    #[test]
    fn pause_and_resume_are_the_recorded_frames_and_need_their_acknowledgement() {
        for (on, request) in [(true, PAUSE_REQUEST), (false, RESUME_REQUEST)] {
            assert_eq!(request[FRAME - 1], check_byte(&request));
            let mut pipe = FakePipe::answering([HOLD_ACK.to_vec()]);
            hold_with(&mut pipe, on).unwrap();
            assert_eq!(pipe.sent, [request]);
            // The acknowledgement of Stop is not the acknowledgement of a pause.
            let mut pipe = FakePipe::answering([COMMAND_ACK.to_vec()]);
            assert!(hold_with(&mut pipe, on).is_err());
        }
        assert_eq!(PAUSE_REQUEST[8], 5);
        assert_eq!(RESUME_REQUEST[8], 0);
    }

    #[test]
    fn the_pause_check_stops_one_held_list_and_resumes_another_to_its_end() {
        let mut board = Board::default();
        let check = check_pause(&mut board).unwrap();
        let mut log = board.log.clone();
        log.dedup();
        assert_eq!(
            log,
            [
                "stop", "run", "list", "pause", "stop", "run", "list", "pause", "resume", "stop"
            ]
        );
        assert_eq!((check.wait_ms, check.held_ms), (3000, 2000));
        assert!((4850..5200).contains(&check.finished_ms), "{check:?}");
    }

    #[test]
    fn the_pause_check_fails_on_a_controller_that_does_not_hold_the_list() {
        let mut board = Board {
            ignore_pause: true,
            ..Board::default()
        };
        let error = check_pause(&mut board).unwrap_err();
        assert!(error.contains("did not show the pause"), "{error}");
        assert_eq!(board.log.last(), Some(&"stop"));
    }

    #[test]
    fn a_wait_runs_to_its_end_between_two_stops() {
        use std::cell::Cell;
        let mut board = Board::default();
        let busy = Cell::new(0);
        let run = run_wait(&mut board, 650, &|| false, &|| busy.set(busy.get() + 1)).unwrap();
        let WaitRun::Finished {
            first_busy_ms,
            finished_ms,
            records,
        } = run
        else {
            panic!("{run:?}");
        };
        assert_eq!(records, 65);
        assert!(first_busy_ms < 10, "{first_busy_ms}");
        assert!((650..700).contains(&finished_ms), "{finished_ms}");
        assert_eq!(busy.get(), 1);
        // Output is off before the list is allowed to run, and again after it.
        assert_eq!(board.log, ["stop", "run", "list", "list", "stop"]);
        assert!(!board.run_allowed);
    }

    #[test]
    fn a_cancelled_wait_is_stopped_and_reports_how_long_idle_took() {
        use std::cell::Cell;
        let mut board = Board::default();
        let polls = Cell::new(0);
        // Cancelled a little into the run, as Stop does: after the 20
        // transfers of a 12 second wait have gone out.
        let cancelled = || {
            polls.set(polls.get() + 1);
            polls.get() > 40
        };
        let run = run_wait(&mut board, 12_000, &cancelled, &|| {}).unwrap();
        let WaitRun::Stopped {
            first_busy_ms: Some(_),
            elapsed_ms,
            stop_to_idle_ms,
        } = run
        else {
            panic!("{run:?}");
        };
        assert!(elapsed_ms < 1000, "{elapsed_ms}");
        assert!(stop_to_idle_ms < 50, "{stop_to_idle_ms}");
        assert_eq!(board.log.last(), Some(&"stop"));
        assert!(board.busy_until.is_none());

        // Cancelled before anything was queued: nothing is sent at all.
        let mut untouched = Board::default();
        let error = run_wait(&mut untouched, 650, &|| true, &|| {}).unwrap_err();
        assert_eq!(error, "Wait cancelled before staging.");
        assert!(untouched.log.is_empty());
    }

    #[test]
    fn a_wait_is_refused_unless_the_controller_is_idle() {
        for busy in [status(0, 3), status(0, 6)] {
            let mut board = Board {
                scripted: [busy].into(),
                ..Board::default()
            };
            let error = run_wait(&mut board, 650, &|| false, &|| {}).unwrap_err();
            assert_eq!(
                error,
                "A list is running or paused. Wait for the controller to be idle."
            );
            assert!(board.log.is_empty());
        }
        let error = run_wait(&mut Board::default(), 0, &|| false, &|| {}).unwrap_err();
        assert_eq!(error, "Invalid wait time.");
    }

    #[test]
    fn a_failed_wait_still_ends_with_stop() {
        let mut refusing = Board {
            refuse_lists: true,
            ..Board::default()
        };
        let error = run_wait(&mut refusing, 650, &|| false, &|| {}).unwrap_err();
        assert_eq!(
            error,
            "The laser did not acknowledge the list: timed out The stop request was accepted and the laser reported idle."
        );
        assert_eq!(refusing.log, ["stop", "run", "list", "stop"]);

        // A list that is over at once did not run its waits.
        let mut skipping = Board {
            ignore_waits: true,
            ..Board::default()
        };
        let error = run_wait(&mut skipping, 650, &|| false, &|| {}).unwrap_err();
        assert!(
            error.starts_with("Unconfirmed execution: the list finished in"),
            "{error}"
        );
        assert_eq!(skipping.log.last(), Some(&"stop"));

        // A state that is not known is an error, never a finished wait.
        let mut odd = Board {
            scripted: [status(1, 1), status(0, 1)].into(),
            ..Board::default()
        };
        let error = run_wait(&mut odd, 650, &|| false, &|| {}).unwrap_err();
        assert!(error.contains("ready 0, activity 1"), "{error}");
        assert_eq!(odd.log.last(), Some(&"stop"));
    }

    #[test]
    fn a_silent_or_unplugged_controller_is_an_error() {
        let error = status_with(&mut FakePipe::default()).unwrap_err();
        assert!(
            error.starts_with("[bsl_status_timeout] The laser did not answer the status request"),
            "{error}"
        );
        let mut unplugged = FakePipe {
            fail_send: true,
            ..FakePipe::default()
        };
        let error = status_with(&mut unplugged).unwrap_err();
        assert!(
            error.starts_with("Sending the status request failed"),
            "{error}"
        );
        // A failure while clearing old replies is reported before anything is sent.
        let mut broken = FakePipe::answering([reply(1, 1)]);
        broken
            .stale
            .push_back(Err(io::Error::other("pipe stalled")));
        let error = status_with(&mut broken).unwrap_err();
        assert!(
            error.starts_with("Reading the laser over USB failed"),
            "{error}"
        );
        assert!(broken.sent.is_empty());
    }
}
