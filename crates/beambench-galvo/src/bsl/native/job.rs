//! Run a prepared marking job on the controller, directly over USB.
//!
//! The order is the one the Windows controller library was recorded using on
//! one Gweike G3 Ultra: output off, the source's output line, lists allowed,
//! the list itself, and output off again once the controller has counted the
//! mark that ends the list. A fiber job is followed by a second short list
//! that switches the oscillator off. So is every job on a galvo laser that is
//! not a Gweike G3, whose lists also open by switching the source on.
//!
//! Nothing here holds the laser off while a list with marks runs. The frame
//! called "output off" stops lists and is sent before and after every one.
//!
//! A pause is the controller's own: it holds the list where it is and
//! continues it from there. It was recorded on a list that only waits, never
//! on one that marks. A pause that the controller does not confirm ends the
//! job with a stop.
use super::{
    Controller, StatusReply, confirm_idle,
    lift::{self, LiftController},
    list_transfers,
    records::{self, ListSetup},
};
use crate::bsl::{
    cover::DoorInput,
    mark_list::ListCall,
    sdk::ListState,
    staging::{CalibratedList, validate_marking_job},
};
use std::{
    cell::Cell,
    sync::{Arc, mpsc},
    time::Duration,
};

/// No transfer is sent while the controller has fewer free buffer blocks.
const LOW_BLOCKS: u8 = 32;
/// Transfers between two status reads while a list is being sent. Eight
/// transfers fill about one buffer block.
const TRANSFERS_PER_CHECK: usize = 8;
/// Allow for scheduling stalls while continuing to check the board and job controls.
const ENCODER_TIMEOUT: Duration = Duration::from_secs(5);
const ENCODER_POLL: Duration = Duration::from_millis(5);
/// A list that has been sent whole and has stopped running must show its
/// completion mark within this time.
const MARK_GRACE: Duration = Duration::from_secs(2);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);
/// The controller must show a pause, and the end of one, within this time.
const HOLD_CONFIRM: Duration = Duration::from_secs(1);
/// Between two status reads while a job is paused.
const HOLD_POLL: Duration = Duration::from_millis(50);

/// Two settings a CO₂ galvo laser gets before a job: one before the job's
/// stop, one once lists are allowed. The first carries pulse times. What the
/// second is for is not known.
const FIRST_PULSE_SETTING: [u8; 30] = [
    0xfe, 0xff, 0, 30, 0x80, 0, 0xaa, 0xca, 0, 0, 0, 0, 0, 0, 0x09, 0x60, 0, 0, 0x01, 0xe0, 0, 0,
    0x01, 0xe0, 0, 0, 0x09, 0x60, 0, 0xdd,
];
const SECOND_PULSE_SETTING: [u8; 20] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x24, 0, 0, 0, 0, 0x03, 0xe8, 0, 0, 0, 0, 0, 0xce,
];

/// How a job ended when nothing went wrong.
#[derive(Debug, PartialEq, Eq)]
pub enum JobRun {
    Completed,
    /// Stopped on request. The controller confirmed that it is idle.
    Stopped(String),
}

pub(super) struct Job<'a> {
    pub encoded: &'a EncodedJob,
    pub cover: &'a DoorInput,
    pub group_timeout: Duration,
    pub cancelled: &'a dyn Fn() -> bool,
    /// Whether the job should be paused now. Asked before every transfer and
    /// on every status read.
    pub pause_wanted: &'a dyn Fn() -> bool,
    /// `true` once a pause is confirmed, `false` once the job runs again.
    pub on_paused: &'a dyn Fn(bool),
    pub on_busy: &'a dyn Fn(),
    /// Cumulative `ListCall` count confirmed completed across this job so far,
    /// updated on each hardware checkpoint and when each group finishes.
    pub on_progress: &'a dyn Fn(usize),
    /// How many sliced depth passes the laser has reached in this job, each
    /// time that number grows.
    pub on_pass: &'a dyn Fn(usize),
    /// Where the focus lift stands, in pulses from where it stood when the
    /// job started, after every move the job made or tried.
    pub on_lift: &'a dyn Fn(i32),
    /// Set before a list that switches its source on and cleared only by a
    /// confirmed shutdown.
    pub needs_shutdown: &'a Cell<bool>,
    /// Set when the job ended because the lift did not do as asked. That
    /// happens between two lists, with laser output off.
    pub lift_fault: &'a Cell<bool>,
}

/// Immutable output of preflight. The runtime uses the same encoder and
/// lens maps with a bounded queue for each controller list.
pub struct EncodedJob {
    groups: Vec<EncodedGroup>,
}

impl EncodedJob {
    /// Whether any list switches its source on, so that it has to be
    /// switched off again.
    pub(super) fn switches_source(&self) -> bool {
        self.groups.iter().any(EncodedGroup::switches_source)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MarkCheckpoint {
    /// Cumulative `ListCall` count in this group completed at this mark.
    instructions: usize,
    /// Cumulative `PassStart` markers reached in this group at this mark.
    passes: usize,
}

struct EncodedGroup {
    /// Where the focus lift stands while the list runs, in pulses from
    /// where it stood when the job started.
    lift_pulses: i32,
    source: crate::bsl::source::SourceSetup,
    passes: usize,
    checkpoints: Vec<MarkCheckpoint>,
    instructions: usize,
    input: Arc<ListInput>,
}

impl EncodedGroup {
    fn switches_source(&self) -> bool {
        self.input.fiber_start_us.is_some() || self.input.source_start_us.is_some()
    }

    /// A pulse source of a laser that is not a Gweike G3.
    fn needs_pulse_settings(&self) -> bool {
        self.input.source_start_us.is_some() && self.source.mode() == 0
    }
}

/// Immutable inputs shared between full offline validation and each
/// fresh encoder. No controller state or USB bytes are cached across runs.
struct ListInput {
    map: Arc<crate::bsl::lens_map::LensMap>,
    source: crate::bsl::source::SourceSetup,
    delay: crate::bsl::staging::BslDelayMode,
    fiber_start_us: Option<u16>,
    source_start_us: Option<u16>,
    calls: Vec<ListCall>,
    progress: Vec<usize>,
}

struct Transfer {
    packet: Vec<u8>,
    marks: usize,
    // Identify the end on the packet itself. A pause after sending it may
    // already observe normal completion, even if the encoder is descheduled.
    last: bool,
}
type Stream = mpsc::Receiver<Result<Transfer, String>>;

impl ListInput {
    fn encode(
        &self,
        checked: Option<&mut records::CheckedContours>,
        mut send: impl FnMut(Transfer) -> Result<(), String>,
    ) -> Result<usize, String> {
        let setup = ListSetup {
            map: &self.map,
            mode: self.source.mode(),
            curve: self.source.mopa_curve(),
            delay: self.delay,
            oscillator_start_us: self.fiber_start_us,
            source_start_us: self.source_start_us,
            output: self.source.output(),
        };
        let validating = checked.is_some();
        let mut pack = super::ListTransfers::default();
        let mut count = 0;
        records::encode_into_with_checkpoints(
            &self.calls,
            &setup,
            &self.progress,
            checked,
            |record| {
                if !validating && let Some(ready) = pack.push(&record) {
                    send(Transfer {
                        packet: ready,
                        marks: count,
                        last: false,
                    })?;
                }
                if record == records::COMPLETION_MARK {
                    count += 1;
                }
                Ok(())
            },
        )?;
        if let Some(last) = pack.finish() {
            send(Transfer {
                packet: last,
                marks: count,
                last: true,
            })?;
        }
        Ok(count)
    }

    fn stream(self: Arc<Self>) -> Result<Stream, String> {
        let (tx, rx) = mpsc::sync_channel(16);
        std::thread::Builder::new()
            .name("bsl-list".into())
            .spawn(move || {
                let result = self.encode(None, |transfer| {
                    tx.send(Ok(transfer))
                        .map_err(|_| "List receiver closed.".to_string())
                });
                if let Err(error) = result {
                    let _ = tx.send(Err(error));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
}

pub(super) fn encode(
    groups: &[CalibratedList<'_>],
    fiber_start_us: Option<u16>,
) -> Result<EncodedJob, String> {
    validate_marking_job(groups, fiber_start_us)?;
    let mut maps = std::collections::HashMap::new();
    let mut checked = records::CheckedContours::default();
    let groups = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let map = group.grid.lens_map().ok_or(
                "This machine's profile has no lens map yet. Beam Bench needs one to run a galvo job from this computer.",
            )?;
            let map = maps.entry(std::ptr::from_ref(map))
                .or_insert_with(|| Arc::new(map.clone())).clone();
            let progress = records::plan_progress_checkpoints(group.calls);
            let (checkpoints, passes) = group_checkpoints(group.calls, &progress);
            let input = Arc::new(ListInput {
                map, source: group.source, delay: group.delay, fiber_start_us,
                source_start_us: group.source_start_us,
                calls: group.calls.to_vec(), progress,
            });
            let count = input.encode(Some(&mut checked), |_| Ok(()))
                .map_err(|error| format!("Group {}: {error}", index + 1))?;
            if count != checkpoints.len() + 1 {
                return Err("The encoded list disagrees with its progress checkpoints.".to_owned());
            }
            Ok(EncodedGroup {
                lift_pulses: group.lift_pulses,
                source: group.source,
                passes,
                checkpoints,
                instructions: group.calls.iter().map(ListCall::instruction_count).sum(),
                input,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(EncodedJob { groups })
}

fn idle(controller: &mut impl Controller) -> Result<StatusReply, String> {
    let reply = controller.status()?;
    if reply.ready && reply.list_state()? == ListState::Idle {
        Ok(reply)
    } else {
        Err("The laser must be ready and idle.".into())
    }
}

pub(super) fn same_board(
    controller: &mut impl Controller,
    cover: &DoorInput,
) -> Result<(), String> {
    if controller.fingerprint()? == cover.controller_fingerprint() {
        Ok(())
    } else {
        Err("The controller differs from preflight.".into())
    }
}

pub(super) fn door(cover: &DoorInput, inputs: u32) -> Result<(), String> {
    if cover.matches_input(inputs) {
        Ok(())
    } else {
        Err(format!(
            "Cover input IN{} is at its blocking level.",
            cover.input_bit + 1
        ))
    }
}

/// Output off, then idle confirmed.
fn stop(controller: &mut impl Controller) -> Result<super::BoardStatus, String> {
    controller.stop()?;
    confirm_idle(controller)
}

/// Run one short list that switches the source off and wait for the mark
/// that confirms it ran.
pub(super) fn oscillator_shutdown(
    controller: &mut impl Controller,
) -> Result<super::BoardStatus, String> {
    controller.stop()?;
    let expected = super::idle_reply(controller, false)?
        .mark_count
        .wrapping_add(1);
    let started = controller.elapsed();
    let run = (|| {
        controller.allow_run()?;
        for transfer in list_transfers(records::oscillator_off()) {
            controller.send_list(&transfer)?;
        }
        loop {
            let reply = controller.status()?;
            if reply.ready && reply.list_state()? == ListState::Idle && reply.mark_count == expected
            {
                return Ok(());
            }
            if controller.elapsed() - started >= SHUTDOWN_TIMEOUT {
                return Err("Missing shutdown acknowledgement.".to_owned());
            }
            controller.pause(Duration::from_millis(5));
        }
    })();
    match (run, stop(controller)) {
        (Ok(()), Ok(board)) => Ok(board),
        (Err(error), _) | (Ok(()), Err(error)) => Err(error),
    }
}

/// How a pause ended.
enum Held {
    Resumed,
    Cancelled,
    /// The list counted its last mark before the pause, or the resume, took
    /// effect.
    Finished,
}

/// Pause for as long as the job wants it. `list_started` says whether any
/// of the list has been sent. A list that was started is held by the
/// controller, which is asked even when it does not read as busy yet: it
/// can take a moment to start on what it was sent. A list that was not
/// started is held back unsent. `observe` is told every status reply and
/// answers `true` once the list has counted its last mark.
fn hold(
    controller: &mut impl Controller,
    job: &Job<'_>,
    held: &Cell<bool>,
    list_started: bool,
    observe: &mut dyn FnMut(StatusReply) -> Result<bool, String>,
) -> Result<Held, String> {
    held.set(true);
    let reply = controller.status()?;
    if observe(reply)? {
        held.set(false);
        return Ok(Held::Finished);
    }
    // Whether the controller shows the list held. Otherwise nothing runs,
    // and the pause is that nothing more is sent.
    let mut by_controller = false;
    if list_started {
        controller.hold(true)?;
        let asked = controller.elapsed();
        loop {
            let reply = controller.status()?;
            if observe(reply)? {
                // Over before the pause took effect. Nothing should stay
                // held, and the stop that follows every list is sent anyway.
                let _ = controller.hold(false);
                held.set(false);
                return Ok(Held::Finished);
            }
            if reply.list_state()? == ListState::Paused {
                by_controller = true;
                break;
            }
            if (job.cancelled)() {
                return Ok(Held::Cancelled);
            }
            if controller.elapsed() - asked >= HOLD_CONFIRM {
                if reply.ready {
                    // All that was sent has run and the controller has been
                    // idle since: there is nothing for it to hold.
                    break;
                }
                return Err("The laser did not confirm the pause.".into());
            }
            controller.pause(Duration::from_millis(5));
        }
    }
    (job.on_paused)(true);
    loop {
        if (job.cancelled)() {
            return Ok(Held::Cancelled);
        }
        if !(job.pause_wanted)() {
            break;
        }
        let reply = controller.status()?;
        // The cover and the source line come first.
        let finished = observe(reply)?;
        if by_controller && reply.list_state()? != ListState::Paused {
            return Err("The laser left the pause on its own.".into());
        }
        if finished || !reply.ready && !by_controller {
            return Err("The laser ran a list during a pause.".into());
        }
        controller.pause(HOLD_POLL);
    }
    let mut ended = Held::Resumed;
    if list_started {
        controller.hold(false)?;
    }
    if by_controller {
        let asked = controller.elapsed();
        loop {
            let reply = controller.status()?;
            if observe(reply)? {
                ended = Held::Finished;
                break;
            }
            if reply.list_state()? != ListState::Paused {
                break;
            }
            if (job.cancelled)() {
                return Ok(Held::Cancelled);
            }
            if controller.elapsed() - asked >= HOLD_CONFIRM {
                return Err("The laser did not confirm the resume.".into());
            }
            controller.pause(Duration::from_millis(5));
        }
    }
    held.set(false);
    (job.on_paused)(false);
    Ok(ended)
}

/// `None` is a group that was stopped on request.
/// Run one list. `instructions_before` and `passes_before` are the totals from
/// earlier lists of the job.
fn run_group(
    controller: &mut impl Controller,
    group: &EncodedGroup,
    job: &Job<'_>,
    instructions_before: usize,
    passes_before: usize,
    start_stream: impl FnOnce(Arc<ListInput>) -> Result<Stream, String>,
) -> Result<Option<()>, String> {
    same_board(controller, job.cover)?;
    door(job.cover, idle(controller)?.inputs)?;
    if group.needs_pulse_settings() {
        controller.send_setting(&FIRST_PULSE_SETTING);
    }
    // The source is selected with output off, as the library does it.
    controller.stop()?;
    let port = group.source.output();
    let outputs = (idle(controller)?.outputs & !port.mask) | port.value;
    // A laser with one source has no output to switch.
    if port.is_switched() {
        controller.write_outputs(port.value, port.mask)?;
    }
    let selected = idle(controller)?;
    if selected.outputs != outputs {
        return Err(format!(
            "Selector readback was {:#010x}, expected {outputs:#010x}.",
            selected.outputs
        ));
    }
    same_board(controller, job.cover)?;
    // The controller counts the mark that ends the list, every sliced depth
    // pass start, and any automatic progress checkpoints. Its counter is one
    // byte, so marks are summed from each reading to the next.
    let marks = group.checkpoints.len();
    let needed = marks + 1;
    let expected = selected.mark_count.wrapping_add(needed as u8);
    let mut last_count = selected.mark_count;
    let counted = Cell::new(0usize);
    let mut reported = 0;
    let mut reported_passes = 0;
    if (job.cancelled)() {
        return Ok(None);
    }
    let started = controller.elapsed();
    let mut first_busy = false;
    // Set while a pause the job asked for is in force.
    let held = Cell::new(false);
    // `false` is a cancelled run.
    let run = || -> Result<bool, String> {
        // One status reply: the door and the source line are checked on every
        // one. `true` once the controller has counted the list's last mark.
        let mut observe = |reply: StatusReply| -> Result<bool, String> {
            door(job.cover, reply.inputs)?;
            if reply.outputs & port.mask != port.value {
                return Err(format!(
                    "Source selector OUT{} changed while the list ran.",
                    port.output_bit + 1
                ));
            }
            match reply.list_state()? {
                ListState::Running if !first_busy => {
                    first_busy = true;
                    (job.on_busy)();
                }
                ListState::Paused if !held.get() => {
                    return Err("The laser paused during the job.".into());
                }
                _ => {}
            }
            counted.set(counted.get() + usize::from(reply.mark_count.wrapping_sub(last_count)));
            last_count = reply.mark_count;
            let reached = counted.get().min(marks);
            if reached > reported {
                reported = reached;
                let checkpoint = group.checkpoints[reached - 1];
                (job.on_progress)(instructions_before + checkpoint.instructions);
                if checkpoint.passes > reported_passes {
                    reported_passes = checkpoint.passes;
                    (job.on_pass)(passes_before + checkpoint.passes);
                }
            }
            Ok(reply.ready && counted.get() == needed)
        };
        // Time spent paused does not count towards the list's time limit.
        let mut paused = Duration::ZERO;
        let timed_out = |now: Duration, paused: Duration| {
            (now.saturating_sub(started + paused) >= job.group_timeout)
                .then(|| "List completion was unconfirmed within its time limit.".to_owned())
        };
        // Pause here if the job wants it. `$finished` is what a list that
        // counted its last mark meanwhile means at this point.
        macro_rules! pause_point {
            ($started:expr, $finished:expr) => {
                if (job.pause_wanted)() {
                    let from = controller.elapsed();
                    let ended = hold(&mut *controller, job, &held, $started, &mut observe)?;
                    paused += controller.elapsed() - from;
                    match ended {
                        Held::Resumed => {}
                        Held::Cancelled => return Ok(false),
                        Held::Finished => return $finished,
                    }
                }
            };
        }
        let early =
            || Err("The laser reported the list finished before all of it was sent.".into());
        // A pause asked for before the list starts holds it back unsent.
        pause_point!(false, early());
        let stream = start_stream(group.input.clone())?;
        job.needs_shutdown.set(group.switches_source());
        controller.allow_run()?;
        if group.needs_pulse_settings() {
            controller.send_setting(&SECOND_PULSE_SETTING);
        }
        for sent in 0usize.. {
            let waiting_from = controller.elapsed() - paused;
            let transfer = loop {
                match stream.recv_timeout(ENCODER_POLL) {
                    Ok(result) => break result?,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err("List encoder stopped before the last transfer.".into());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if (job.cancelled)() {
                            return Ok(false);
                        }
                        pause_point!(sent > 0, early());
                        if observe(controller.status()?)? {
                            return early();
                        }
                        let now = controller.elapsed();
                        if let Some(error) = timed_out(now, paused) {
                            return Err(error);
                        }
                        if now - paused - waiting_from >= ENCODER_TIMEOUT {
                            return Err("Timed out waiting for the next list transfer.".into());
                        }
                    }
                }
            };
            pause_point!(sent > 0, early());
            // Even a pause or a burst of tiny passes cannot wrap the byte
            // counter between observations. One transfer holds at most 124 marks.
            let room = || transfer.marks <= counted.get() + usize::from(u8::MAX);
            if sent % TRANSFERS_PER_CHECK == 0 || !room() {
                loop {
                    if (job.cancelled)() {
                        return Ok(false);
                    }
                    pause_point!(sent > 0, early());
                    let reply = controller.status()?;
                    if observe(reply)? {
                        return early();
                    }
                    if room() && reply.free_4k_blocks >= LOW_BLOCKS {
                        break;
                    }
                    if let Some(error) = timed_out(controller.elapsed(), paused) {
                        return Err(error);
                    }
                    controller.pause(Duration::from_millis(5));
                }
            } else if (job.cancelled)() {
                return Ok(false);
            }
            controller.send_list(&transfer.packet)?;
            if transfer.last {
                break;
            }
        }
        let mut idle_since = None;
        loop {
            if (job.cancelled)() {
                return Ok(false);
            }
            if (job.pause_wanted)() {
                // A pause is not a list that ran dry.
                idle_since = None;
            }
            pause_point!(true, Ok(true));
            let reply = controller.status()?;
            if observe(reply)? {
                return Ok(true);
            }
            let now = controller.elapsed();
            if reply.ready {
                // Ran dry without counting its last mark.
                if now - *idle_since.get_or_insert(now) >= MARK_GRACE {
                    return Err(format!(
                        "End-of-list acknowledgement missing (mark count {}, expected {expected}).",
                        reply.mark_count
                    ));
                }
            } else {
                idle_since = None;
            }
            if let Some(error) = timed_out(now, paused) {
                return Err(error);
            }
            controller.pause(Duration::from_millis(3));
        }
    };
    let run = run();
    // Every ending switches output off and waits for idle. After a list that
    // switched its source on,
    // oscillator_shutdown runs a final Stop that enforces strict idle
    // (activity != 3), so the intermediate Stop accepts ready-between-lists.
    let stopped = if group.switches_source() {
        controller
            .stop()
            .and_then(|()| super::idle_reply(controller, false).map(drop))
    } else {
        stop(controller).map(drop)
    };
    let fiber_off = if group.switches_source() {
        same_board(controller, job.cover)
            .and_then(|()| oscillator_shutdown(controller).map(drop))
            .map_err(|error| format!("Oscillator shutdown unconfirmed: {error}"))
    } else {
        Ok(())
    };
    if fiber_off.is_ok() {
        job.needs_shutdown.set(false);
    }
    let finished = match (run, stopped, fiber_off) {
        (Ok(finished), Ok(()), Ok(())) => finished,
        (Ok(_), Err(stop), Ok(())) => return Err(format!("Stop unconfirmed: {stop}")),
        (Ok(_), Ok(()), Err(off)) => return Err(off),
        (Ok(_), Err(stop), Err(off)) => return Err(format!("Stop unconfirmed: {stop} {off}")),
        (Err(error), stop, off) => {
            let stop = match (stop, &off) {
                (Ok(()), Ok(())) => {
                    Some("The stop request was accepted and the laser reported idle.".to_owned())
                }
                (Ok(()), Err(_)) => None,
                (Err(stop), _) => Some(format!("Stop unconfirmed: {stop}")),
            };
            let mut message = error;
            if let Some(stop) = stop {
                message.push(' ');
                message.push_str(&stop);
            }
            if let Err(off) = off {
                message.push(' ');
                message.push_str(&off);
            }
            return Err(message);
        }
    };
    if !finished {
        return Ok(None);
    }
    if !first_busy {
        // Over before a status read caught it running.
        (job.on_busy)();
    }
    let after = idle(controller)?;
    same_board(controller, job.cover)?;
    door(job.cover, after.inputs)?;
    // The opening of another laser's list releases every output line and
    // then picks the source again. Only that line is known afterwards.
    let watched = match group.input.source_start_us {
        Some(_) => port.mask,
        None => u32::MAX,
    };
    if (after.outputs ^ outputs) & watched != 0 {
        return Err(format!(
            "Outputs changed during list execution: expected {outputs:#010x}, read {:#010x}.",
            after.outputs
        ));
    }
    Ok(Some(()))
}

fn group_checkpoints(
    calls: &[ListCall],
    progress_indices: &[usize],
) -> (Vec<MarkCheckpoint>, usize) {
    let [
        ListCall::NSetStartList { .. },
        body @ ..,
        ListCall::NSetEndOfList,
    ] = calls
    else {
        return (Vec::new(), 0);
    };
    let mut checkpoints = Vec::with_capacity(progress_indices.len());
    let mut progress = progress_indices.iter().copied().peekable();
    let mut passes = 0;
    let mut instructions = 1;
    for (body_index, call) in body.iter().enumerate() {
        if progress.next_if_eq(&body_index).is_some() {
            checkpoints.push(MarkCheckpoint {
                instructions,
                passes,
            });
        }
        instructions += call.instruction_count();
        if matches!(call, ListCall::PassStart { .. }) {
            passes += 1;
            checkpoints.push(MarkCheckpoint {
                instructions,
                passes,
            });
        }
    }
    (checkpoints, passes)
}

/// Said first when a job ends because its focus lift did not do as asked.
pub const LIFT_FAILED: &str = "[focus_lift_failed] The focus lift did not finish its move, so the job was stopped. The laser is off.";

/// Bring the focus lift to `offset` pulses from `start`, between two lists.
/// `false` is a move that was stopped on request, with the controller idle.
fn lift_to(
    controller: &mut impl LiftController,
    job: &Job<'_>,
    start: u32,
    offset: i32,
) -> Result<bool, String> {
    // The list before this ended with the laser off, so nothing is owed to
    // the laser source. A wrong board or an open cover is not the lift's
    // doing and keeps its own words.
    let ready =
        same_board(controller, job.cover).and_then(|()| door(job.cover, idle(controller)?.inputs));
    if let Err(error) = ready {
        job.lift_fault.set(true);
        return Err(error);
    }
    let moved = (|| {
        let target = start
            .checked_add_signed(offset)
            .ok_or("Focus lift position would overflow its counter.")?;
        lift::move_to(controller, target, job.cover, job.cancelled)
    })();
    // Where the lift is now, whatever became of the move.
    let at = lift::position(controller);
    if let Ok(at) = at {
        (job.on_lift)((i64::from(at) - i64::from(start)) as i32);
    }
    let error = match (moved, at) {
        (Ok(0), Ok(actual)) if start.checked_add_signed(offset) == Some(actual) => return Ok(true),
        (Err(lift::MoveError::Cancelled), Ok(_)) => return Ok(false),
        (Err(lift::MoveError::Fault(error)), _) | (_, Err(error)) => error,
        _ => "The lift did not reach the requested focus height.".to_owned(),
    };
    job.lift_fault.set(true);
    Err(format!("{LIFT_FAILED} {error}"))
}

pub(super) fn run_job(
    controller: &mut impl LiftController,
    job: &Job<'_>,
) -> Result<JobRun, String> {
    if job.group_timeout.is_zero() {
        return Err("A galvo job requires a positive time limit.".into());
    }
    if (job.cancelled)() {
        return Ok(JobRun::Stopped(
            "Galvo job cancelled before anything was sent.".into(),
        ));
    }
    // A job that never moves the lift never asks about it.
    let lift_start = if job.encoded.groups.iter().any(|g| g.lift_pulses != 0) {
        Some(lift::position(controller).map_err(|error| {
            job.lift_fault.set(true);
            format!("{LIFT_FAILED} {error}")
        })?)
    } else {
        None
    };
    let mut lift_at = 0;
    let total = job.encoded.groups.len();
    let mut completed = 0;
    let mut instructions_before = 0;
    let mut passes_before = 0;
    let mut stopped = None;
    let result: Result<(), String> =
        job.encoded
            .groups
            .iter()
            .enumerate()
            .try_for_each(|(index, group)| {
                if stopped.is_some() {
                    return Ok(());
                }
                if let Some(start) = lift_start
                    && group.lift_pulses != lift_at
                {
                    if !lift_to(controller, job, start, group.lift_pulses)
                        .map_err(|error| format!("Group {}: {error}", index + 1))?
                    {
                        stopped = Some(
                            "Execution stopped during a focus lift move. The controller confirmed idle.",
                        );
                        return Ok(());
                    }
                    lift_at = group.lift_pulses;
                }
                match run_group(
                    controller,
                    group,
                    job,
                    instructions_before,
                    passes_before,
                    ListInput::stream,
                )
                .map_err(|error| format!("Group {}: {error}", index + 1))?
                {
                    Some(()) => {
                        instructions_before += group.instructions;
                        (job.on_progress)(instructions_before);
                        passes_before += group.passes;
                        completed += 1;
                        if (job.cancelled)() && completed < total {
                            stopped = Some("Galvo job cancelled after list completion.");
                        }
                    }
                    None => stopped = Some("Execution stopped. The controller confirmed idle."),
                }
                Ok(())
            });
    let confirmed = format!("Completion confirmed for {completed} of {total} groups.");
    match (result, stopped) {
        (Ok(()), None) => Ok(JobRun::Completed),
        (Ok(()), Some(reason)) => Ok(JobRun::Stopped(format!("{reason} {confirmed}"))),
        (Err(error), _) => Err(format!("{error} {confirmed}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::{
        calibration::GridCorrection,
        lens_map::tests::made_up,
        mark_list::ListCall,
        source::{BslSourceOutput, SourceSetup},
        staging::BslDelayMode,
    };
    use beambench_core::galvo::GalvoSourceKind;
    use std::cell::{Cell, RefCell};

    const DIODE_LINE: u32 = 0x10;

    /// A controller that runs the lists it is sent on a clock of its own.
    struct Board {
        now: Duration,
        status_delay: Duration,
        run_allowed: bool,
        busy_until: Duration,
        /// When each completion mark that was sent is counted.
        marks: Vec<Duration>,
        mark_count: u8,
        inputs: u32,
        outputs: u32,
        free_blocks: u8,
        stall_after: Option<usize>,
        numbers: Vec<u8>,
        name: char,
        log: Vec<String>,
        /// The first record of every transfer, as its two kind bytes.
        kinds: Vec<[u8; 2]>,
        oscillator_states: Vec<u8>,
        lose_marks: bool,
        stuck_outputs: bool,
        /// The door input drops this long into the run.
        door_opens_at: Option<Duration>,
        /// Since when the running list is held.
        paused_at: Option<Duration>,
        /// Pause is acknowledged and does nothing.
        ignore_pause: bool,
        /// The board lets go of a pause by itself after this long.
        pause_lasts: Option<Duration>,
        /// How long the board takes to start on a list it was sent while idle.
        start_lag: Duration,
        /// Until when it still reads as idle with a list waiting.
        starts_at: Duration,
        /// The focus lift's counter and where it is moving to.
        lift: u32,
        lift_target: u32,
        /// The lift accepts a move and stays where it is.
        lift_stuck: bool,
        /// Every reading of the lift counter fails.
        lift_silent: bool,
        /// Stay at ready-between-lists (activity 3) after Stop until the
        /// oscillator shutdown list runs.
        stay_between_lists_until_shutdown: bool,
        /// Stay at ready-between-lists (activity 3) even after final Stop.
        stay_between_lists_after_final_stop: bool,
    }

    impl Board {
        fn new() -> Self {
            Self {
                now: Duration::ZERO,
                status_delay: Duration::from_millis(1),
                run_allowed: false,
                busy_until: Duration::ZERO,
                marks: Vec::new(),
                mark_count: 7,
                inputs: u32::MAX,
                outputs: 1,
                free_blocks: 255,
                stall_after: None,
                numbers: Vec::new(),
                name: 'a',
                log: Vec::new(),
                kinds: Vec::new(),
                oscillator_states: Vec::new(),
                lose_marks: false,
                stuck_outputs: false,
                door_opens_at: None,
                paused_at: None,
                ignore_pause: false,
                pause_lasts: None,
                start_lag: Duration::ZERO,
                starts_at: Duration::ZERO,
                lift: LIFT_START,
                lift_target: LIFT_START,
                lift_stuck: false,
                lift_silent: false,
                stay_between_lists_until_shutdown: false,
                stay_between_lists_after_final_stop: false,
            }
        }

        /// Let the held list continue: everything it still had to do moves
        /// back by the time it was held.
        fn release(&mut self) {
            if let Some(at) = self.paused_at.take() {
                let held = self.now - at;
                self.busy_until += held;
                self.marks.iter_mut().for_each(|mark| *mark += held);
            }
        }

        fn log(&self) -> Vec<&str> {
            self.log.iter().map(String::as_str).collect()
        }
    }

    impl Controller for Board {
        fn status(&mut self) -> Result<StatusReply, String> {
            self.now += self.status_delay;
            let now = self.now;
            if self.door_opens_at.is_some_and(|at| at <= now) {
                self.inputs &= !(1 << 7);
            }
            if let (Some(at), Some(lasts)) = (self.paused_at, self.pause_lasts)
                && now - at >= lasts
            {
                self.release();
            }
            if self.paused_at.is_some() {
                return Ok(StatusReply {
                    ready: false,
                    activity: 6,
                    free_4k_blocks: self.free_blocks,
                    inputs: self.inputs,
                    outputs: self.outputs,
                    mark_count: self.mark_count,
                });
            }
            let counted = self.marks.iter().filter(|at| **at <= now).count();
            self.marks.retain(|at| *at > now);
            self.mark_count = self.mark_count.wrapping_add(counted as u8);
            let busy = self.busy_until > now && now >= self.starts_at;
            let between_lists = self.run_allowed
                || self.stay_between_lists_after_final_stop
                || (self.stay_between_lists_until_shutdown
                    && self.oscillator_states.last() == Some(&1));
            Ok(StatusReply {
                ready: !busy,
                activity: match (busy, between_lists) {
                    (true, _) => 4,
                    (false, true) => 3,
                    (false, false) => 1,
                },
                free_4k_blocks: self.free_blocks,
                inputs: self.inputs,
                outputs: self.outputs,
                mark_count: self.mark_count,
            })
        }
        fn stop(&mut self) -> Result<(), String> {
            self.log.push("stop".into());
            self.paused_at = None;
            self.run_allowed = false;
            self.busy_until = self.now;
            self.marks.clear();
            self.lift_target = self.lift;
            Ok(())
        }
        fn allow_run(&mut self) -> Result<(), String> {
            self.log.push("run".into());
            self.run_allowed = true;
            Ok(())
        }
        fn hold(&mut self, on: bool) -> Result<(), String> {
            self.log.push(if on { "pause" } else { "resume" }.into());
            if !on {
                self.release();
            } else if self.busy_until > self.now && !self.ignore_pause {
                self.paused_at.get_or_insert(self.now);
            }
            Ok(())
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            assert!(self.run_allowed, "a list was sent before lists may run");
            assert!(self.paused_at.is_none(), "a list was sent during a pause");
            let mut body = &transfer[6..transfer.len() - 2];
            if body[..2] == [0x03, 0xa0] {
                // One move of the focus lift, sent with nothing running.
                assert!(self.busy_until <= self.now, "the lift moved during a list");
                let pulses = i32::from_be_bytes(body[10..14].try_into().unwrap());
                let pulses = if body[4] == 2 { pulses } else { -pulses };
                self.log.push(format!("lift {pulses}"));
                if !self.lift_stuck {
                    self.lift_target = self.lift.checked_add_signed(pulses).unwrap();
                }
                return Ok(());
            }
            assert!(self.free_blocks >= LOW_BLOCKS);
            self.numbers.push(transfer[4]);
            if self.stall_after == Some(self.numbers.len()) {
                self.free_blocks = LOW_BLOCKS - 1;
            }
            self.kinds.push([body[0], body[1]]);
            self.log.push("list".into());
            if self.busy_until <= self.now {
                self.starts_at = self.now + self.start_lag;
            }
            let mut end = self.busy_until.max(self.now + self.start_lag);
            while body.len() >= 4 && body[..2] != [0, 0] {
                let size = usize::from(u16::from_le_bytes([body[2], body[3]]));
                let word = |at: usize| u64::from(u16::from_be_bytes([body[at], body[at + 1]]));
                match body[..2] {
                    [0x02, 0x10] => self.oscillator_states.push(body[4]),
                    [0x02, 0x21] => self.outputs = 0,
                    [0x02, 0x28] => {
                        let word =
                            |at: usize| u32::from_le_bytes(body[at..at + 4].try_into().unwrap());
                        self.outputs = (self.outputs & !word(4)) | word(8);
                    }
                    [0x02, 0x41 | 0x45] => end += Duration::from_micros(word(4) + word(6)),
                    [0x02, 0x05] if !self.lose_marks => self.marks.push(end),
                    _ => {}
                }
                body = &body[size..];
            }
            self.busy_until = end;
            Ok(())
        }
        fn write_outputs(&mut self, value: u32, mask: u32) -> Result<(), String> {
            self.log.push(format!("outputs {value:#x}/{mask:#x}"));
            if !self.stuck_outputs {
                self.outputs = (self.outputs & !mask) | value;
            }
            Ok(())
        }
        fn send_setting(&mut self, request: &[u8]) {
            self.log.push(format!("setting {:02x}", request[7]));
        }
        fn fingerprint(&mut self) -> Result<String, String> {
            Ok(self.name.to_string().repeat(64))
        }
        fn elapsed(&self) -> Duration {
            self.now
        }
        fn pause(&mut self, time: Duration) {
            self.now += time;
            if self.stall_after == Some(self.numbers.len()) {
                self.stall_after = None;
                self.free_blocks = LOW_BLOCKS;
            }
        }
    }

    const LIFT_START: u32 = 0x4000_0000;

    impl LiftController for Board {
        fn axes(&mut self) -> Result<lift::AxisReply, String> {
            if self.lift_silent {
                return Err("No reply to the axis request.".into());
            }
            self.now += Duration::from_millis(1);
            let now = self.lift;
            let moving = now != self.lift_target;
            // 800 pulses between two readings.
            self.lift = if self.lift_target > now {
                now + (self.lift_target - now).min(800)
            } else {
                now - (now - self.lift_target).min(800)
            };
            Ok(lift::AxisReply::for_test([LIFT_START, now], moving))
        }
    }

    fn source(kind: GalvoSourceKind) -> SourceSetup {
        let (mode, value) = match kind {
            GalvoSourceKind::Fiber => (3, 0),
            _ => (0, DIODE_LINE),
        };
        let output = BslSourceOutput {
            output_bit: 4,
            value,
            mask: DIODE_LINE,
        };
        SourceSetup::new(kind, Some(mode), Some(output)).unwrap()
    }

    /// A 10 mm square at 100 mm/s: 0.4 s of marking.
    fn square(fiber: bool) -> Vec<ListCall> {
        let mut calls = vec![
            ListCall::NSetStartList { slot: 1 },
            ListCall::NSetLaserPulses {
                period_us: 50.0,
                pulse_length_us: 25.0,
                mopa_width_ns: 100,
            },
        ];
        if fiber {
            calls.push(ListCall::NSetLaserPower { percent: 14 });
        }
        calls.extend([
            ListCall::NSetJumpSpeed {
                mm_per_second: 2000.0,
            },
            ListCall::NSetMarkSpeed {
                mm_per_second: 100.0,
            },
            ListCall::NJumpAbs {
                x_mm: -5.0,
                y_mm: -5.0,
            },
        ]);
        for (x_mm, y_mm) in [(5.0, -5.0), (5.0, 5.0), (-5.0, 5.0), (-5.0, -5.0)] {
            calls.push(ListCall::NMarkAbs {
                x_mm,
                y_mm,
                smooth: false,
            });
        }
        calls.extend([
            ListCall::NJumpAbs {
                x_mm: 0.0,
                y_mm: 0.0,
            },
            ListCall::NSetEndOfList,
        ]);
        calls
    }

    struct Run {
        result: Result<JobRun, String>,
        busy: u32,
        instructions: Vec<usize>,
        /// Every pass count the job reported, in order.
        passes: Vec<usize>,
        /// Every lift position the job reported, in order.
        lifts: Vec<i32>,
        lift_fault: bool,
        needs_shutdown: bool,
    }

    /// A diode list of `passes` sliced depth passes, each a mark of
    /// `length_mm` at 100 mm/s.
    fn depth_list(passes: u32, length_mm: f64) -> Vec<ListCall> {
        let mut calls = vec![
            ListCall::NSetStartList { slot: 1 },
            ListCall::NSetLaserPulses {
                period_us: 50.0,
                pulse_length_us: 25.0,
                mopa_width_ns: 100,
            },
            ListCall::NSetJumpSpeed {
                mm_per_second: 2000.0,
            },
            ListCall::NSetMarkSpeed {
                mm_per_second: 100.0,
            },
        ];
        for pass in 1..=passes {
            calls.extend([
                ListCall::PassStart {
                    round: None,
                    pass,
                    total: passes,
                },
                ListCall::NJumpAbs {
                    x_mm: -1.0,
                    y_mm: 0.0,
                },
                ListCall::NMarkAbs {
                    x_mm: length_mm - 1.0,
                    y_mm: 0.0,
                    smooth: false,
                },
            ]);
        }
        calls.push(ListCall::NSetEndOfList);
        calls
    }

    fn run(
        board: &mut Board,
        fiber: bool,
        groups: usize,
        cover: &DoorInput,
        cancelled: &dyn Fn() -> bool,
    ) -> Run {
        let kind = if fiber {
            GalvoSourceKind::Fiber
        } else {
            GalvoSourceKind::Diode
        };
        run_with(board, source(kind), groups, cover, cancelled)
    }

    fn run_with(
        board: &mut Board,
        source: SourceSetup,
        groups: usize,
        cover: &DoorInput,
        cancelled: &dyn Fn() -> bool,
    ) -> Run {
        let calls = square(source.mode() == 3);
        run_calls(board, source, &calls, groups, cover, cancelled)
    }

    fn run_calls(
        board: &mut Board,
        source: SourceSetup,
        calls: &[ListCall],
        groups: usize,
        cover: &DoorInput,
        cancelled: &dyn Fn() -> bool,
    ) -> Run {
        run_hooks(
            board,
            source,
            calls,
            groups,
            Duration::from_secs(5),
            cancelled,
            &|| false,
            &|_| {},
            cover,
        )
    }

    #[allow(clippy::too_many_arguments, reason = "A job and its hooks.")]
    fn run_hooks(
        board: &mut Board,
        source: SourceSetup,
        calls: &[ListCall],
        groups: usize,
        group_timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        pause_wanted: &dyn Fn() -> bool,
        on_paused: &dyn Fn(bool),
        cover: &DoorInput,
    ) -> Run {
        run_lifts(
            board,
            source,
            calls,
            &vec![0; groups],
            group_timeout,
            cancelled,
            pause_wanted,
            on_paused,
            cover,
        )
    }

    /// A job of one list for every entry of `lifts`, each run with the focus
    /// lift that many pulses from where it started.
    #[allow(clippy::too_many_arguments, reason = "A job and its hooks.")]
    fn run_lifts(
        board: &mut Board,
        source: SourceSetup,
        calls: &[ListCall],
        lifts: &[i32],
        group_timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        pause_wanted: &dyn Fn() -> bool,
        on_paused: &dyn Fn(bool),
        cover: &DoorInput,
    ) -> Run {
        run_opened(
            board,
            source,
            calls,
            lifts,
            None,
            group_timeout,
            cancelled,
            pause_wanted,
            on_paused,
            cover,
        )
    }

    /// The same, for a laser that is not a Gweike G3 where `start_us` is set.
    #[allow(clippy::too_many_arguments, reason = "A job and its hooks.")]
    fn run_opened(
        board: &mut Board,
        source: SourceSetup,
        calls: &[ListCall],
        lifts: &[i32],
        start_us: Option<u16>,
        group_timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        pause_wanted: &dyn Fn() -> bool,
        on_paused: &dyn Fn(bool),
        cover: &DoorInput,
    ) -> Run {
        let grid = GridCorrection::for_test(Some(made_up(9, 5.0)), 40.0);
        let fiber = source.mode() == 3;
        let groups: Vec<_> = lifts
            .iter()
            .map(|lift_pulses| CalibratedList {
                source,
                grid: &grid,
                delay: BslDelayMode::default(),
                calls,
                lift_pulses: *lift_pulses,
                source_start_us: start_us,
            })
            .collect();
        let lifted = RefCell::new(Vec::new());
        let lift_fault = Cell::new(false);
        let needs_shutdown = Cell::new(false);
        let busy = Cell::new(0);
        let instructions = RefCell::new(Vec::new());
        let passes = RefCell::new(Vec::new());
        let result = encode(&groups, fiber.then_some(8000)).and_then(|encoded| {
            run_job(
                board,
                &Job {
                    encoded: &encoded,
                    cover,
                    group_timeout,
                    cancelled,
                    pause_wanted,
                    on_paused,
                    on_busy: &|| busy.set(busy.get() + 1),
                    on_progress: &|count| instructions.borrow_mut().push(count),
                    on_pass: &|count| passes.borrow_mut().push(count),
                    on_lift: &|at| lifted.borrow_mut().push(at),
                    needs_shutdown: &needs_shutdown,
                    lift_fault: &lift_fault,
                },
            )
        });
        Run {
            result,
            busy: busy.get(),
            instructions: instructions.into_inner(),
            passes: passes.into_inner(),
            lifts: lifted.into_inner(),
            lift_fault: lift_fault.get(),
            needs_shutdown: needs_shutdown.get(),
        }
    }

    #[test]
    fn a_stalled_encoder_still_checks_pause_stop_and_the_list_deadline() {
        let grid = GridCorrection::for_test(Some(made_up(9, 5.0)), 40.0);
        let encoded = encode(
            &[CalibratedList {
                source: source(GalvoSourceKind::Diode),
                grid: &grid,
                delay: BslDelayMode::default(),
                calls: &depth_list(20, 10.0),
                lift_pulses: 0,
                source_start_us: None,
            }],
            None,
        )
        .unwrap();
        let group = &encoded.groups[0];
        // Send one real packet, then leave the channel open and empty.
        // Only a status read during the stall can trigger on_busy.
        let stalled = || {
            let (tx, rx) = mpsc::channel();
            let first = group
                .input
                .clone()
                .stream()
                .unwrap()
                .recv()
                .unwrap()
                .unwrap();
            assert!(!first.last);
            tx.send(Ok(first)).unwrap();
            (tx, rx)
        };
        let busy = Cell::new(false);
        let pauses = Cell::new(0);
        let resumed = Cell::new(false);
        let mut job = Job {
            encoded: &encoded,
            cover: &door_on_input_8(),
            group_timeout: Duration::from_millis(10),
            cancelled: &|| resumed.get(),
            pause_wanted: &|| {
                if !busy.get() {
                    return false;
                }
                pauses.set(pauses.get() + 1);
                pauses.get() <= 120
            },
            on_paused: &|on| resumed.set(!on),
            on_busy: &|| busy.set(true),
            on_progress: &|_| {},
            on_pass: &|_| {},
            on_lift: &|_| {},
            needs_shutdown: &Cell::new(false),
            lift_fault: &Cell::new(false),
        };
        let mut board = Board::new();
        let (_tx, rx) = stalled();
        assert_eq!(
            run_group(&mut board, group, &job, 0, 0, |_| Ok(rx)),
            Ok(None)
        );
        assert!(board.now > ENCODER_TIMEOUT);
        assert!(
            board
                .log()
                .windows(2)
                .any(|pair| pair == ["pause", "resume"])
        );
        assert_eq!(board.numbers.len(), 1);
        assert!(!board.run_allowed);

        job.cancelled = &|| false;
        job.pause_wanted = &|| false;
        let (_tx, rx) = stalled();
        let error = run_group(&mut board, group, &job, 0, 0, |_| Ok(rx)).unwrap_err();
        assert!(error.contains("time limit"), "{error}");
        assert!(!board.run_allowed);

        // The encoder has its own deadline even on a long list. Advance
        // the board clock by a second per check to exercise it quickly.
        job.group_timeout = Duration::from_secs(60);
        board.status_delay = Duration::from_secs(1);
        let (_tx, rx) = stalled();
        let before = board.now;
        let error = run_group(&mut board, group, &job, 0, 0, |_| Ok(rx)).unwrap_err();
        assert!(error.contains("next list transfer"), "{error}");
        assert!(board.now - before >= ENCODER_TIMEOUT);
        assert!(!board.run_allowed);

        let (tx, rx) = stalled();
        drop(tx);
        let error = run_group(&mut board, group, &job, 0, 0, |_| Ok(rx)).unwrap_err();
        assert!(error.contains("before the last transfer"), "{error}");
        assert!(!board.run_allowed);
    }

    /// A diode job of two squares that is paused from the `from`th time it
    /// asks, for `asks` times. Also answers every pause it was told about.
    fn paused_run(board: &mut Board, from: u32, asks: u32) -> (Run, Vec<bool>) {
        let asked = Cell::new(0u32);
        let told = RefCell::new(Vec::new());
        let done = run_hooks(
            board,
            source(GalvoSourceKind::Diode),
            &square(false),
            2,
            Duration::from_secs(5),
            &|| false,
            &|| {
                asked.set(asked.get() + 1);
                (from..from + asks).contains(&asked.get())
            },
            &|on| told.borrow_mut().push(on),
            &door_on_input_8(),
        );
        (done, told.into_inner())
    }

    #[test]
    fn a_paused_list_is_held_by_the_controller_and_continues_where_it_was() {
        let mut board = Board::new();
        // Asked about 60 times in: the first square is being marked.
        let (done, told) = paused_run(&mut board, 60, 100);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(told, [true, false]);
        let log = board.log();
        let pause = log.iter().position(|entry| *entry == "pause").unwrap();
        assert_eq!(log[pause + 1], "resume", "nothing is sent during a pause");
        assert_eq!(log.iter().filter(|entry| **entry == "pause").count(), 1);
        // Two squares of 0.4 s, and about 100 status reads 50 ms apart.
        assert!(board.now > Duration::from_secs(5), "{:?}", board.now);
        assert_eq!(done.instructions.len(), 2);
    }

    #[test]
    fn a_pause_at_any_moment_of_a_job_ends_in_a_completed_job() {
        // Before the first list, while it is sent, while it runs, as it
        // ends, between the lists and through the second one.
        for from in 1..=460 {
            let mut board = Board::new();
            let (done, told) = paused_run(&mut board, from, 12);
            assert_eq!(done.result, Ok(JobRun::Completed), "paused from ask {from}");
            assert!(
                told.chunks(2).all(|pair| pair == [true, false]),
                "paused from ask {from}: {told:?}"
            );
            assert_eq!(done.instructions.len(), 2, "paused from ask {from}");
            assert_eq!(board.mark_count, 9, "paused from ask {from}");
        }
    }

    #[test]
    fn a_list_the_controller_has_not_started_on_yet_is_still_held() {
        // The board reads as idle for 30 ms after it was sent the list. The
        // fourth ask is the first one after the list was sent.
        for from in 4..=12 {
            let mut board = Board::new();
            board.start_lag = Duration::from_millis(30);
            let (done, told) = paused_run(&mut board, from, 100);
            assert_eq!(done.result, Ok(JobRun::Completed), "paused from ask {from}");
            assert_eq!(told, [true, false], "paused from ask {from}");
            let log = board.log();
            let pause = log.iter().position(|entry| *entry == "pause").unwrap();
            assert_eq!(log[pause + 1], "resume", "paused from ask {from}: {log:?}");
            // Nothing was marked during the pause: the job ends that much later.
            assert!(board.now > Duration::from_secs(5), "paused from ask {from}");
        }
    }

    #[test]
    fn a_list_that_runs_and_ends_during_a_pause_is_not_a_completed_job() {
        let mut board = Board::new();
        // The board lets go between two status reads, 50 ms apart, and the
        // rest of the square is over before the next one.
        board.pause_lasts = Some(Duration::from_millis(120));
        let (done, _) = paused_run(&mut board, 195, 100);
        let error = done.result.unwrap_err();
        assert!(error.contains("left the pause on its own"), "{error}");
        assert_eq!(board.log().last(), Some(&"stop"));
    }

    #[test]
    fn a_pause_before_a_list_starts_holds_it_back_unsent() {
        let mut board = Board::new();
        let (done, told) = paused_run(&mut board, 1, 30);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(told, [true, false]);
        assert!(!board.log().contains(&"pause"), "{:?}", board.log());
        // Held for 29 status reads before the first list was allowed to run.
        assert!(
            board.now > Duration::from_millis(1400 + 800),
            "{:?}",
            board.now
        );
    }

    #[test]
    fn stop_during_a_pause_stops_the_list_without_resuming_it() {
        let mut board = Board::new();
        let asked = Cell::new(0u32);
        let paused = Cell::new(false);
        let done = run_hooks(
            &mut board,
            source(GalvoSourceKind::Fiber),
            &square(true),
            1,
            Duration::from_secs(5),
            // Stop a little after the pause was confirmed.
            &|| paused.get() && asked.get() > 80,
            &|| {
                asked.set(asked.get() + 1);
                asked.get() >= 60
            },
            &|on| paused.set(on),
            &door_on_input_8(),
        );
        assert!(
            matches!(done.result, Ok(JobRun::Stopped(_))),
            "{:?}",
            done.result
        );
        let log = board.log();
        assert!(!log.contains(&"resume"), "{log:?}");
        let pause = log.iter().position(|entry| *entry == "pause").unwrap();
        assert_eq!(log[pause + 1], "stop");
        // The fiber's oscillator is still switched off.
        assert_eq!(log[log.len() - 3..], ["run", "list", "stop"]);
    }

    #[test]
    fn a_long_list_that_ignores_pause_fails_unconfirmed() {
        let mut board = Board::new();
        board.ignore_pause = true;
        let asked = Cell::new(0u32);
        let done = run_hooks(
            &mut board,
            source(GalvoSourceKind::Diode),
            // 3 s of marking: still running a second after the pause.
            &depth_list(30, 10.0),
            1,
            Duration::from_secs(10),
            &|| false,
            &|| {
                asked.set(asked.get() + 1);
                asked.get() >= 60
            },
            &|_| panic!("a pause that was never shown must not be reported"),
            &door_on_input_8(),
        );
        let error = done.result.unwrap_err();
        assert!(
            error.contains("The laser did not confirm the pause."),
            "{error}"
        );
        assert!(error.contains("reported idle"), "{error}");
    }

    #[test]
    fn a_controller_that_leaves_the_pause_on_its_own_ends_the_job() {
        let mut board = Board::new();
        board.pause_lasts = Some(Duration::from_millis(500));
        let (done, _) = paused_run(&mut board, 60, 100);
        let error = done.result.unwrap_err();
        assert!(error.contains("left the pause on its own"), "{error}");
        assert_eq!(board.log().last(), Some(&"stop"));
    }

    #[test]
    fn a_cover_opened_during_a_pause_ends_the_job() {
        let mut board = Board::new();
        board.door_opens_at = Some(Duration::from_secs(2));
        let (done, told) = paused_run(&mut board, 60, 100);
        let error = done.result.unwrap_err();
        assert!(error.contains("Cover input IN8"), "{error}");
        assert_eq!(told, [true]);
        assert!(!board.log().contains(&"resume"));
    }

    #[test]
    fn time_spent_paused_does_not_count_towards_the_time_limit() {
        let mut board = Board::new();
        let asked = Cell::new(0u32);
        let done = run_hooks(
            &mut board,
            source(GalvoSourceKind::Diode),
            &square(false),
            1,
            // The square takes 0.4 s and is paused for about 5 s.
            Duration::from_secs(1),
            &|| false,
            &|| {
                asked.set(asked.get() + 1);
                (60..160).contains(&asked.get())
            },
            &|_| {},
            &door_on_input_8(),
        );
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert!(board.now > Duration::from_secs(5), "{:?}", board.now);
    }

    #[test]
    fn each_pass_is_reported_when_the_laser_reaches_it() {
        let mut board = Board::new();
        let calls = depth_list(3, 10.0);
        let done = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &calls,
            2,
            &door_on_input_8(),
            &|| false,
        );
        assert_eq!(done.result, Ok(JobRun::Completed));
        // Counted across the job, not restarted for the second list.
        assert_eq!(done.passes, [1, 2, 3, 4, 5, 6]);
        // Three pass marks and the end of each list.
        assert_eq!(board.mark_count, 7u8.wrapping_add(8));
    }

    #[test]
    fn a_burst_of_pass_markers_cannot_wrap_between_status_reads() {
        let mut calls = depth_list(1, 0.1);
        let i = calls
            .iter()
            .position(|c| matches!(c, ListCall::PassStart { .. }))
            .unwrap();
        calls.splice(
            i..=i,
            (1..=700).map(|pass| ListCall::PassStart {
                pass,
                total: 700,
                round: None,
            }),
        );
        let mut board = Board::new();
        let result = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &calls,
            1,
            &door_on_input_8(),
            &|| false,
        );
        assert_eq!(result.result, Ok(JobRun::Completed));
        assert_eq!(result.passes.last(), Some(&700));
    }

    #[test]
    fn a_job_with_more_passes_than_the_mark_counter_holds_completes() {
        let mut board = Board::new();
        // A 1 ms mark per pass. The counter wraps past 255 on the way.
        let calls = depth_list(300, 0.1);
        let done = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &calls,
            1,
            &door_on_input_8(),
            &|| false,
        );
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(done.passes.last(), Some(&300));
        assert!(done.passes.is_sorted(), "{:?}", done.passes);
    }

    #[test]
    fn a_stopped_job_keeps_the_last_pass_it_reached() {
        let mut board = Board::new();
        let calls = depth_list(5, 10.0);
        let time = Cell::new(0u32);
        // Each check while the list runs is about 4 ms apart, and a pass
        // takes about 100 ms, so the 41st check falls inside pass 2.
        let cancelled = || {
            time.set(time.get() + 1);
            time.get() > 40
        };
        let done = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &calls,
            1,
            &door_on_input_8(),
            &cancelled,
        );
        assert!(
            matches!(done.result, Ok(JobRun::Stopped(_))),
            "{:?}",
            done.result
        );
        assert_eq!(done.passes.last(), Some(&2), "{:?}", done.passes);
    }

    fn door_on_input_8() -> DoorInput {
        DoorInput::from_alarm(&"a".repeat(64), 7, false).unwrap()
    }

    #[test]
    fn a_streamed_contour_crosses_transfer_boundaries_and_stops_mid_pass() {
        use crate::bsl::mark_list::MarkPath;
        use beambench_common::geometry::Point2D;
        let (project, plan, settings) = crate::wobble_fixture(1, 1, 0.2);
        let mut program =
            beambench_planner::galvo::lower_plan_to_bsl(&plan, &project, &settings, 1000).unwrap();
        let motion = *program.strokes.pop().unwrap().motion.unwrap();
        let path = Arc::new(
            MarkPath::new(motion, Arc::new(settings), Point2D::new(50., 50.), 100.).unwrap(),
        );
        let first = path.anchors()[0];
        let mut calls = square(false);
        calls.truncate(4);
        for pass in 1..=2 {
            calls.extend([
                ListCall::NJumpAbs {
                    x_mm: first.x,
                    y_mm: first.y,
                },
                ListCall::NLongDelay { microseconds: 500 },
                ListCall::PassStart {
                    pass,
                    total: 2,
                    round: None,
                },
                ListCall::Contour(path.clone()),
            ]);
        }
        calls.extend([
            ListCall::NJumpAbs { x_mm: 0., y_mm: 0. },
            ListCall::NSetEndOfList,
        ]);
        let run = |board: &mut Board, stop: &dyn Fn() -> bool| {
            run_calls(
                board,
                source(GalvoSourceKind::Diode),
                &calls,
                1,
                &door_on_input_8(),
                stop,
            )
        };
        let mut board = Board::new();
        let done = run(&mut board, &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(done.passes.last(), Some(&2));
        assert_eq!(
            done.instructions.last(),
            Some(&calls.iter().map(ListCall::instruction_count).sum::<usize>())
        );
        assert!(board.numbers.len() > 100);
        assert!(!board.run_allowed);
        let mut cancelled = Board::new();
        let polls = Cell::new(0);
        let stopped = run(&mut cancelled, &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 30
        });
        assert!(matches!(stopped.result, Ok(JobRun::Stopped(_))));
        assert!(!cancelled.numbers.is_empty() && cancelled.numbers.len() < board.numbers.len());
        assert!(!cancelled.run_allowed);
    }

    #[test]
    fn a_diode_job_selects_its_source_runs_and_ends_with_output_off() {
        let mut board = Board::new();
        let done = run(&mut board, false, 2, &door_on_input_8(), &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(done.busy, 2);
        assert_eq!(done.instructions, [11, 22]);
        let group = ["stop", "outputs 0x10/0x10", "run", "list", "stop"];
        assert_eq!(board.log(), [group, group].concat());
        // Each list was confirmed by its own mark, and ran its 0.4 s.
        assert_eq!(board.mark_count, 9);
        assert!(board.now >= Duration::from_millis(800), "{:?}", board.now);
        assert_eq!(board.outputs, 0x11);
        assert!(!board.run_allowed);
    }

    #[test]
    fn a_laser_with_one_source_runs_without_an_output_being_written() {
        for (kind, mode) in [(GalvoSourceKind::Fiber, 3), (GalvoSourceKind::Diode, 0)] {
            let mut board = Board::new();
            board.outputs = 9;
            let single =
                SourceSetup::new(kind, Some(mode), Some(BslSourceOutput::unswitched())).unwrap();
            let unchecked = DoorInput::controller_only(&"a".repeat(64)).unwrap();
            let done = run_with(&mut board, single, 1, &unchecked, &|| false);
            assert_eq!(done.result, Ok(JobRun::Completed));
            assert!(
                !board.log().iter().any(|line| line.starts_with("outputs")),
                "{:?}",
                board.log()
            );
            assert_eq!(board.outputs, 9);
        }
    }

    /// A square on a laser that is not a Gweike G3.
    fn other(
        board: &mut Board,
        source: SourceSetup,
        start_us: u16,
        groups: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Run {
        run_opened(
            board,
            source,
            &square(source.mode() != 0),
            &vec![0; groups],
            Some(start_us),
            Duration::from_secs(5),
            cancelled,
            &|| false,
            &|_| {},
            &DoorInput::controller_only(&"a".repeat(64)).unwrap(),
        )
    }

    fn only_source(kind: GalvoSourceKind, mode: u32) -> SourceSetup {
        SourceSetup::new(kind, Some(mode), Some(BslSourceOutput::unswitched())).unwrap()
    }

    #[test]
    fn the_pulse_settings_are_whole_frames() {
        for frame in [&FIRST_PULSE_SETTING[..], &SECOND_PULSE_SETTING] {
            assert_eq!(usize::from(frame[3]), frame.len());
            assert_eq!(frame[frame.len() - 1], super::super::check_byte(frame));
        }
    }

    #[test]
    fn a_standard_fiber_is_switched_on_for_a_job_and_off_after_it() {
        let mut board = Board::new();
        let fiber = only_source(GalvoSourceKind::Fiber, 1);
        let done = other(&mut board, fiber, 8000, 1, &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert!(!done.needs_shutdown);
        assert_eq!(board.oscillator_states, [1, 0]);
        assert_eq!(
            board.log(),
            [
                "stop", "run", "list", "list", "stop", "stop", "run", "list", "stop"
            ]
        );
    }

    #[test]
    fn a_pulse_source_gets_its_settings_and_is_switched_off_after_every_list() {
        let mut board = Board::new();
        let diode = only_source(GalvoSourceKind::Diode, 0);
        let done = other(&mut board, diode, 0, 2, &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(board.oscillator_states, [1, 0, 1, 0]);
        let list = [
            "setting ca",
            "stop",
            "run",
            "setting 24",
            "list",
            "list",
            "stop",
            "stop",
            "run",
            "list",
            "stop",
        ];
        assert_eq!(board.log(), [list, list].concat());
    }

    #[test]
    fn stopping_another_lasers_job_switches_its_source_off() {
        let mut board = Board::new();
        let polls = Cell::new(0);
        let fiber = only_source(GalvoSourceKind::Fiber, 1);
        let stopped = other(&mut board, fiber, 8000, 1, &|| {
            polls.set(polls.get() + 1);
            polls.get() > 30
        });
        assert!(matches!(stopped.result, Ok(JobRun::Stopped(_))));
        assert_eq!(board.oscillator_states, [1, 0]);

        // Without the laser's word that it is off, a new job must wait.
        let mut lost = Board::new();
        lost.lose_marks = true;
        let failed = other(&mut lost, fiber, 8000, 1, &|| false);
        assert!(failed.result.unwrap_err().contains("shutdown unconfirmed"));
        assert!(failed.needs_shutdown);
    }

    #[test]
    fn another_lasers_opening_may_release_its_other_output_lines() {
        // The opening releases every line, then picks the source again.
        let mut board = Board::new();
        board.outputs = 9;
        let done = other(&mut board, source(GalvoSourceKind::Diode), 0, 1, &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(board.outputs, DIODE_LINE);
    }

    #[test]
    fn a_job_leaves_the_work_light_line_as_it_was() {
        // Output 4 is high once the camera work light has been switched.
        for (fiber, after) in [(false, 0x19), (true, 9)] {
            let mut board = Board::new();
            board.outputs = 9;
            let done = run(&mut board, fiber, 1, &door_on_input_8(), &|| false);
            assert_eq!(done.result, Ok(JobRun::Completed));
            assert_eq!(board.outputs, after);
        }
    }

    #[test]
    fn a_fiber_job_starts_its_oscillator_and_switches_it_off_in_a_list_of_its_own() {
        let mut board = Board::new();
        board.outputs = 0x11;
        let done = run(&mut board, true, 1, &door_on_input_8(), &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(
            board.log(),
            [
                "stop",
                "outputs 0x0/0x10",
                "run",
                "list",
                "list",
                "stop",
                "stop",
                "run",
                "list",
                "stop"
            ]
        );
        // Two marking transfers and a separate shutdown. Check the state
        // bytes across transfers, including the width change inside the first.
        assert_eq!(board.oscillator_states, [1, 0, 1, 0]);
        assert_eq!(board.mark_count, 9);
        assert_eq!(board.outputs, 1);
    }

    /// A job of squares with the lift at `lifts`, nothing asked of it.
    fn lifted(board: &mut Board, fiber: bool, lifts: &[i32], cancelled: &dyn Fn() -> bool) -> Run {
        let kind = if fiber {
            GalvoSourceKind::Fiber
        } else {
            GalvoSourceKind::Diode
        };
        run_lifts(
            board,
            source(kind),
            &square(fiber),
            lifts,
            Duration::from_secs(5),
            cancelled,
            &|| false,
            &|_| {},
            &door_on_input_8(),
        )
    }

    #[test]
    fn a_job_without_a_focus_step_sends_what_it_always_sent_and_never_asks_the_lift() {
        let mut plain = Board::new();
        let done = run(&mut plain, false, 2, &door_on_input_8(), &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        // A board whose lift cannot even be read runs the same job.
        let mut silent = Board::new();
        silent.lift_silent = true;
        let same = lifted(&mut silent, false, &[0, 0], &|| false);
        assert_eq!(same.result, Ok(JobRun::Completed));
        assert_eq!(silent.log, plain.log);
        assert_eq!(silent.kinds, plain.kinds);
        assert_eq!(silent.numbers, plain.numbers);
        assert!(same.lifts.is_empty());
        assert!(!same.lift_fault);
    }

    #[test]
    fn the_lift_moves_between_lists_with_output_off_and_stays_down_at_the_end() {
        let mut board = Board::new();
        board.outputs = 0x11;
        let done = lifted(&mut board, false, &[0, 640, 640, 8000], &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        let list = ["stop", "outputs 0x10/0x10", "run", "list", "stop"];
        let step = |pulses: i32| {
            [
                "stop".to_owned(),
                "run".into(),
                format!("lift {pulses}"),
                "stop".into(),
            ]
        };
        let mut expected: Vec<String> = Vec::new();
        expected.extend(list.map(String::from));
        expected.extend(step(640));
        expected.extend(list.map(String::from));
        expected.extend(list.map(String::from));
        // 7360 pulses more, in two equal steps.
        expected.extend(step(3680));
        expected.extend(step(3680));
        expected.extend(list.map(String::from));
        assert_eq!(board.log, expected);
        assert_eq!(done.lifts, [640, 8000]);
        assert_eq!(board.lift, LIFT_START + 8000);
        assert_eq!(done.instructions.len(), 4);
        assert!(!done.lift_fault);
    }

    #[test]
    fn a_fiber_job_may_hold_several_lists_only_where_the_lift_moves_between_them() {
        let mut board = Board::new();
        board.outputs = 0x11;
        let done = lifted(&mut board, true, &[0, 640, 1280], &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        // Every list starts its oscillator and is followed by the list that
        // switches it off, before the lift moves.
        let lists: Vec<_> = board
            .log
            .iter()
            .filter(|entry| entry.starts_with('l'))
            .map(String::as_str)
            .collect();
        assert_eq!(
            lists,
            [
                "list", "list", "list", "lift 640", "list", "list", "list", "lift 640", "list",
                "list", "list"
            ]
        );
        assert_eq!(board.oscillator_states, [1, 0, 1, 0].repeat(3));
        // Two fiber lists at the same height are refused as before.
        let mut board = Board::new();
        let refused = lifted(&mut board, true, &[0, 0], &|| false);
        assert_eq!(
            refused.result.unwrap_err(),
            "Fiber marking requires one calibrated fiber group."
        );
        assert!(board.log.is_empty());
    }

    #[test]
    fn an_unreachable_substep_never_starts_the_next_marking_list() {
        let mut board = Board::new();
        let failed = lifted(&mut board, false, &[0, 120], &|| false);
        assert!(
            failed
                .result
                .unwrap_err()
                .contains("requested focus height")
        );
        assert!(failed.lift_fault);
        assert_eq!(failed.instructions.len(), 1);
    }

    #[test]
    fn a_lift_that_does_not_move_ends_the_job_with_the_laser_off() {
        for fiber in [false, true] {
            let mut board = Board::new();
            board.outputs = if fiber { 0x11 } else { 1 };
            board.lift_stuck = true;
            let failed = lifted(&mut board, fiber, &[0, 640, 1280], &|| false);
            let error = failed.result.unwrap_err();
            assert!(error.starts_with("Group 2: [focus_lift_failed]"), "{error}");
            assert!(
                error.contains("did not confirm the requested step"),
                "{error}"
            );
            assert!(
                error.ends_with("Completion confirmed for 1 of 3 groups."),
                "{error}"
            );
            assert!(failed.lift_fault);
            assert_eq!(failed.lifts, [0]);
            // One marking list ran. Nothing was sent after the failed move
            // but its own stop.
            assert_eq!(failed.instructions.len(), 1);
            assert_eq!(board.log.last().unwrap(), "stop");
            let at = board.log.iter().position(|e| e == "lift 640").unwrap();
            assert_eq!(board.log[at + 1..], ["stop"]);
        }
        // A lift that cannot be read is found before anything is sent.
        let mut board = Board::new();
        board.lift_silent = true;
        let failed = lifted(&mut board, false, &[0, 640], &|| false);
        assert!(failed.result.unwrap_err().starts_with(LIFT_FAILED));
        assert!(failed.lift_fault);
        assert!(board.log.is_empty());
    }

    #[test]
    fn stop_during_a_lift_move_ends_the_job_and_reports_where_the_lift_is() {
        let mut board = Board::new();
        let moving = Cell::new(false);
        let polls = Cell::new(0);
        let lift = Cell::new(LIFT_START);
        // Stop a few readings into the 6400 pulse move.
        let cancelled = || {
            if moving.get() {
                polls.set(polls.get() + 1);
            }
            polls.get() > 5
        };
        let grid = GridCorrection::for_test(Some(made_up(9, 5.0)), 40.0);
        let calls = square(false);
        let groups: Vec<_> = [0, 6400]
            .into_iter()
            .map(|lift_pulses| CalibratedList {
                source: source(GalvoSourceKind::Diode),
                grid: &grid,
                delay: BslDelayMode::default(),
                calls: &calls,
                lift_pulses,
                source_start_us: None,
            })
            .collect();
        let encoded = encode(&groups, None).unwrap();
        let fault = Cell::new(false);
        let result = run_job(
            &mut board,
            &Job {
                encoded: &encoded,
                cover: &door_on_input_8(),
                group_timeout: Duration::from_secs(5),
                cancelled: &cancelled,
                pause_wanted: &|| false,
                on_paused: &|_| {},
                on_busy: &|| {},
                on_progress: &|_| moving.set(true),
                on_pass: &|_| {},
                on_lift: &|at| lift.set(LIFT_START.checked_add_signed(at).unwrap()),
                needs_shutdown: &Cell::new(false),
                lift_fault: &fault,
            },
        );
        assert_eq!(
            result,
            Ok(JobRun::Stopped(
                "Execution stopped during a focus lift move. The controller confirmed idle. Completion confirmed for 1 of 2 groups."
                    .into()
            ))
        );
        assert!(!fault.get());
        // Part way down, and reported exactly.
        assert!(board.lift > LIFT_START && board.lift < LIFT_START + 6400);
        assert_eq!(lift.get(), board.lift);
        assert_eq!(board.log.last().unwrap(), "stop");
    }

    #[test]
    fn a_door_that_is_open_before_a_lift_move_ends_the_job_without_moving() {
        // How long the first list takes on this board.
        let mut timed = Board::new();
        lifted(&mut timed, false, &[0], &|| false).result.unwrap();
        let mut board = Board::new();
        // The job with a lift move first reads the lift: one status and one
        // axis reading, a millisecond each on this board.
        board.door_opens_at = Some(timed.now + Duration::from_micros(2001));
        let failed = lifted(&mut board, false, &[0, 640], &|| false);
        let error = failed.result.unwrap_err();
        // The cover is named, not the lift, and nothing is owed to the
        // laser source.
        assert!(error.contains("Cover input IN8"), "{error}");
        assert!(!error.contains("[focus_lift_failed]"), "{error}");
        assert!(failed.lift_fault);
        assert_eq!(board.lift, LIFT_START);
        assert!(board.log.iter().all(|entry| !entry.starts_with("lift")));
        assert!(failed.lifts.is_empty());
    }

    #[test]
    fn a_stopped_job_ends_with_output_off_and_the_oscillator_shut_down() {
        let mut board = Board::new();
        let polls = Cell::new(0);
        let cancelled = || {
            polls.set(polls.get() + 1);
            polls.get() > 30
        };
        let stopped = run(&mut board, true, 1, &door_on_input_8(), &cancelled);
        assert_eq!(
            stopped.result,
            Ok(JobRun::Stopped(
                "Execution stopped. The controller confirmed idle. Completion confirmed for 0 of 1 groups."
                    .into()
            ))
        );
        assert!(stopped.instructions.is_empty());
        assert!(board.now < Duration::from_millis(300), "{:?}", board.now);
        assert_eq!(
            board.log()[3..],
            ["list", "list", "stop", "stop", "run", "list", "stop"]
        );
        assert_eq!(board.oscillator_states, [1, 0, 1, 0]);
        // Only the shutdown list's mark was counted.
        assert_eq!(board.mark_count, 8);

        // Cancelled before the start: nothing is sent.
        let mut untouched = Board::new();
        let early = run(&mut untouched, false, 1, &door_on_input_8(), &|| true);
        assert_eq!(
            early.result,
            Ok(JobRun::Stopped(
                "Galvo job cancelled before anything was sent.".into()
            ))
        );
        assert!(untouched.log.is_empty());
    }

    #[test]
    fn interrupted_fiber_then_an_explicit_fresh_job_on_the_same_controller() {
        let mut board = Board::new();
        let polls = Cell::new(0);
        let interrupted = run(&mut board, true, 1, &door_on_input_8(), &|| {
            polls.set(polls.get() + 1);
            polls.get() > 30
        });
        assert!(matches!(interrupted.result, Ok(JobRun::Stopped(_))));
        assert!(!interrupted.needs_shutdown);
        assert!(interrupted.instructions.is_empty());
        assert_eq!(board.oscillator_states.last(), Some(&0));
        let previous = board.mark_count;
        let boundary = board.log().len();
        let states = board.oscillator_states.len();
        // The prior shutdown marker is not completion of the next job.
        let again = run(&mut board, true, 1, &door_on_input_8(), &|| false);
        assert_eq!(again.result, Ok(JobRun::Completed));
        assert!(!again.needs_shutdown);
        assert_eq!(board.log()[boundary], "stop");
        assert_eq!(&board.oscillator_states[states..], &[1, 0, 1, 0]);
        assert_eq!(board.mark_count, previous + 2);
    }

    #[test]
    fn fiber_job_tolerates_ready_between_lists_before_shutdown_but_not_after_final_stop() {
        // Normal completion: activity 3 after marking Stop, activity 1 after final Stop.
        let mut board = Board::new();
        board.stay_between_lists_until_shutdown = true;
        let completed = run(&mut board, true, 1, &door_on_input_8(), &|| false);
        assert_eq!(completed.result, Ok(JobRun::Completed));
        assert!(!completed.needs_shutdown);
        assert_eq!(board.oscillator_states.last(), Some(&0));

        // Cancelled mid-run with the same between-lists state before shutdown.
        let mut board = Board::new();
        board.stay_between_lists_until_shutdown = true;
        let polls = Cell::new(0);
        let cancelled = run(&mut board, true, 1, &door_on_input_8(), &|| {
            polls.set(polls.get() + 1);
            polls.get() > 30
        });
        assert!(matches!(cancelled.result, Ok(JobRun::Stopped(_))));
        assert!(!cancelled.needs_shutdown);
        assert_eq!(board.oscillator_states.last(), Some(&0));

        // Stuck at activity 3 even after the final Stop of oscillator shutdown must fail.
        let mut stuck = Board::new();
        stuck.stay_between_lists_after_final_stop = true;
        let failed = run(&mut stuck, true, 1, &door_on_input_8(), &|| false);
        assert!(
            failed
                .result
                .unwrap_err()
                .contains("Oscillator shutdown unconfirmed")
        );
        assert!(failed.needs_shutdown);

        // When the job itself errors AND final shutdown fails, do not report
        // that the laser confirmed idle alongside the shutdown failure.
        let mut error_and_stuck = Board::new();
        error_and_stuck.door_opens_at = Some(Duration::from_millis(100));
        error_and_stuck.stay_between_lists_after_final_stop = true;
        let failed = run(&mut error_and_stuck, true, 1, &door_on_input_8(), &|| false);
        let message = failed.result.unwrap_err();
        assert!(message.contains("Cover input IN8"), "{message}");
        assert!(
            message.contains("Oscillator shutdown unconfirmed"),
            "{message}"
        );
        assert!(
            !message.contains("reported idle"),
            "contradictory idle message: {message}"
        );
        assert!(failed.needs_shutdown);
    }

    #[test]
    fn fiber_shutdown_is_tracked_independently_of_the_job_result() {
        let mut board = Board::new();
        board.door_opens_at = Some(Duration::from_millis(100));
        let tripped = run(&mut board, true, 1, &door_on_input_8(), &|| false);
        assert!(tripped.result.unwrap_err().contains("Cover input"));
        assert!(!tripped.needs_shutdown);
        assert_eq!(board.oscillator_states.last(), Some(&0));

        let mut board = Board::new();
        board.lose_marks = true;
        let lost = run(&mut board, true, 1, &door_on_input_8(), &|| false);
        assert!(lost.result.unwrap_err().contains("shutdown unconfirmed"));
        assert!(lost.needs_shutdown);
    }

    #[test]
    fn a_door_that_opens_stops_the_job() {
        let mut board = Board::new();
        board.door_opens_at = Some(Duration::from_millis(100));
        let error = run(&mut board, false, 1, &door_on_input_8(), &|| false)
            .result
            .unwrap_err();
        assert_eq!(
            error,
            "Group 1: Cover input IN8 is at its blocking level. The stop request was accepted and the laser reported idle. Completion confirmed for 0 of 1 groups."
        );
        assert_eq!(board.log().last(), Some(&"stop"));
        assert!(board.now < Duration::from_millis(200), "{:?}", board.now);

        // Open before the start: the source line is not touched.
        let mut open = Board::new();
        open.inputs = !(1 << 7);
        let error = run(&mut open, false, 1, &door_on_input_8(), &|| false)
            .result
            .unwrap_err();
        assert!(error.contains("IN8 is at its blocking level"), "{error}");
        assert!(open.log.is_empty());

        // With the door check off the same reading is accepted.
        let unchecked = DoorInput::controller_only(&"a".repeat(64)).unwrap();
        let mut open = Board::new();
        open.inputs = 0;
        assert_eq!(
            run(&mut open, false, 1, &unchecked, &|| false).result,
            Ok(JobRun::Completed)
        );
    }

    #[test]
    fn a_job_is_refused_on_another_controller_or_without_a_lens_map() {
        let mut other = Board::new();
        other.name = 'b';
        let error = run(&mut other, false, 1, &door_on_input_8(), &|| false)
            .result
            .unwrap_err();
        assert!(
            error.starts_with("Group 1: The controller differs from preflight."),
            "{error}"
        );
        assert!(other.log.is_empty());

        let grid = GridCorrection::for_test(None, 40.0);
        let calls = square(false);
        let group = CalibratedList {
            source: source(GalvoSourceKind::Diode),
            grid: &grid,
            delay: BslDelayMode::default(),
            calls: &calls,
            lift_pulses: 0,
            source_start_us: None,
        };
        let error = encode(&[group], None).err().unwrap();
        assert!(error.contains("has no lens map yet"), "{error}");
    }

    #[test]
    fn a_list_that_ends_without_its_mark_is_an_error() {
        let mut board = Board::new();
        board.lose_marks = true;
        let error = run(&mut board, false, 1, &door_on_input_8(), &|| false)
            .result
            .unwrap_err();
        assert!(
            error.starts_with(
                "Group 1: End-of-list acknowledgement missing (mark count 7, expected 8)."
            ),
            "{error}"
        );
        assert_eq!(board.log().last(), Some(&"stop"));
        // The 0.4 s of the list and the two seconds of grace, not the time limit.
        assert!(board.now < Duration::from_secs(3), "{:?}", board.now);
    }

    #[test]
    fn a_source_line_that_does_not_follow_ends_the_job_before_the_list() {
        let mut board = Board::new();
        board.stuck_outputs = true;
        let error = run(&mut board, false, 1, &door_on_input_8(), &|| false)
            .result
            .unwrap_err();
        assert!(
            error.starts_with("Group 1: Selector readback was 0x00000001, expected 0x00000011."),
            "{error}"
        );
        assert_eq!(board.log(), ["stop", "outputs 0x10/0x10"]);
    }

    #[test]
    fn a_depth_job_resumes_after_a_full_buffer_and_wraps_transfer_numbers() {
        let mut board = Board::new();
        board.stall_after = Some(TRANSFERS_PER_CHECK);
        let done = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &depth_list(300, 0.1),
            1,
            &door_on_input_8(),
            &|| false,
        );
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(board.stall_after, None);
        assert!(board.numbers.len() > 15);
        for (i, number) in board.numbers.iter().enumerate() {
            assert_eq!(usize::from(*number), i % 15 + 1);
        }
        assert_eq!(done.passes.last(), Some(&300));
    }

    #[test]
    fn a_full_buffer_holds_the_next_transfer_back() {
        let mut board = Board::new();
        board.free_blocks = LOW_BLOCKS - 1;
        let error = run(&mut board, false, 1, &door_on_input_8(), &|| false)
            .result
            .unwrap_err();
        assert!(
            error.starts_with("Group 1: List completion was unconfirmed within its time limit."),
            "{error}"
        );
        // Lists were allowed, and none was sent.
        assert_eq!(board.log(), ["stop", "outputs 0x10/0x10", "run", "stop"]);
    }

    #[test]
    fn a_multi_stroke_job_reports_confirmed_progress_before_completion() {
        let mut calls = vec![
            ListCall::NSetStartList { slot: 1 },
            ListCall::NSetLaserPulses {
                period_us: 50.0,
                pulse_length_us: 25.0,
                mopa_width_ns: 100,
            },
            ListCall::NSetJumpSpeed {
                mm_per_second: 2000.0,
            },
            ListCall::NSetMarkSpeed {
                mm_per_second: 100.0,
            },
        ];
        // 10 strokes of 20 mm at 100 mm/s (~0.2 s each, ~2 s total).
        for stroke in 0..10 {
            let y = -5.0 + f64::from(stroke);
            calls.extend([
                ListCall::NJumpAbs {
                    x_mm: -10.0,
                    y_mm: y,
                },
                ListCall::NMarkAbs {
                    x_mm: 10.0,
                    y_mm: y,
                    smooth: false,
                },
            ]);
        }
        calls.extend([
            ListCall::NJumpAbs {
                x_mm: 0.0,
                y_mm: 0.0,
            },
            ListCall::NSetEndOfList,
        ]);

        let total = calls.len();
        let mut board = Board::new();
        let done = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &calls,
            1,
            &door_on_input_8(),
            &|| false,
        );
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert!(
            done.passes.is_empty(),
            "ordinary jobs must not report depth passes"
        );
        assert!(
            done.instructions.len() >= 3,
            "expected intermediate progress reports before completion: {:?}",
            done.instructions
        );
        assert!(done.instructions.windows(2).all(|w| w[0] < w[1]));
        assert!(done.instructions[0] > 0 && done.instructions[0] < total);
        assert_eq!(done.instructions.last(), Some(&total));
    }

    #[test]
    fn intra_pass_progress_checkpoints_do_not_advance_the_depth_pass_count() {
        let mut calls = vec![
            ListCall::NSetStartList { slot: 1 },
            ListCall::NSetLaserPulses {
                period_us: 50.0,
                pulse_length_us: 25.0,
                mopa_width_ns: 100,
            },
            ListCall::NSetJumpSpeed {
                mm_per_second: 2000.0,
            },
            ListCall::NSetMarkSpeed {
                mm_per_second: 100.0,
            },
        ];
        for pass in 1..=2 {
            calls.push(ListCall::PassStart {
                round: None,
                pass,
                total: 2,
            });
            for stroke in 0..6 {
                let y = -3.0 + f64::from(stroke);
                calls.extend([
                    ListCall::NJumpAbs {
                        x_mm: -10.0,
                        y_mm: y,
                    },
                    ListCall::NMarkAbs {
                        x_mm: 10.0,
                        y_mm: y,
                        smooth: false,
                    },
                ]);
            }
        }
        calls.extend([
            ListCall::NJumpAbs {
                x_mm: 0.0,
                y_mm: 0.0,
            },
            ListCall::NSetEndOfList,
        ]);

        let mut board = Board::new();
        let done = run_calls(
            &mut board,
            source(GalvoSourceKind::Diode),
            &calls,
            1,
            &door_on_input_8(),
            &|| false,
        );
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(done.passes, [1, 2]);
        assert!(
            done.instructions.len() > 3,
            "expected intra-pass progress checkpoints as well as pass marks: {:?}",
            done.instructions
        );
        assert_eq!(done.instructions.last(), Some(&calls.len()));
    }
}
