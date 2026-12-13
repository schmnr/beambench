//! Run a prepared marking job on the controller, directly over USB.
//!
//! The order is the one the Windows controller library was recorded using on
//! one Gweike G3 Ultra: output off, the source's output line, lists allowed,
//! the list itself, and output off again once the controller has counted the
//! mark that ends the list. A fiber job is followed by a second short list
//! that switches the oscillator off.
//!
//! Nothing here holds the laser off while a list with marks runs. The frame
//! called "output off" stops lists and is sent before and after every one.
use super::{
    Controller, StatusReply, confirm_idle, list_transfers,
    records::{self, ListSetup},
};
use crate::bsl::{
    cover::DoorInput,
    mark_list::ListCall,
    sdk::ListState,
    staging::{CalibratedList, validate_marking_job},
};
use std::time::Duration;

/// No transfer is sent while the controller has fewer free buffer blocks.
const LOW_BLOCKS: u8 = 32;
/// Transfers between two status reads while a list is being sent. Eight
/// transfers fill about one buffer block.
const TRANSFERS_PER_CHECK: usize = 8;
/// A list that has been sent whole and has stopped running must show its
/// completion mark within this time.
const MARK_GRACE: Duration = Duration::from_secs(2);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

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
    pub on_busy: &'a dyn Fn(),
    pub on_group: &'a dyn Fn(usize),
    /// How many sliced depth passes the laser has reached in this job, each
    /// time that number grows.
    pub on_pass: &'a dyn Fn(usize),
}

/// Immutable output of validation and encoding. Keep the selector, startup
/// mode and progress counts together with the exact transfers they describe.
pub struct EncodedJob {
    groups: Vec<EncodedGroup>,
    fiber: bool,
}

impl EncodedJob {
    pub(super) fn is_fiber(&self) -> bool {
        self.fiber
    }
}

struct EncodedGroup {
    source: crate::bsl::source::SourceSetup,
    passes: usize,
    instructions: usize,
    transfers: Vec<Vec<u8>>,
}

pub(super) fn encode(
    groups: &[CalibratedList<'_>],
    fiber_start_us: Option<u16>,
) -> Result<EncodedJob, String> {
    validate_marking_job(groups, fiber_start_us)?;
    let groups = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let map = group.grid.lens_map().ok_or(
                "This machine's profile has no lens map yet. Beam Bench needs one to run a G3 job from this computer.",
            )?;
            let setup = ListSetup {
                map,
                mode: group.source.mode(),
                delay: group.delay,
                oscillator_start_us: fiber_start_us,
            };
            let mut transfers = super::ListTransfers::default();
            records::encode_into(group.calls, &setup, |record| transfers.push(&record))
                .map_err(|error| format!("G3 group {}: {error}", index + 1))?;
            Ok(EncodedGroup {
                source: group.source,
                passes: pass_starts(group),
                instructions: group.calls.len(),
                transfers: transfers.finish(),
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(EncodedJob {
        groups,
        fiber: fiber_start_us.is_some(),
    })
}

fn idle(controller: &mut impl Controller) -> Result<StatusReply, String> {
    let reply = controller.status()?;
    if reply.ready && reply.list_state()? == ListState::Idle {
        Ok(reply)
    } else {
        Err("The G3 must be ready and idle.".into())
    }
}

fn same_board(controller: &mut impl Controller, cover: &DoorInput) -> Result<(), String> {
    if controller.fingerprint()? == cover.controller_fingerprint() {
        Ok(())
    } else {
        Err("The G3 controller differs from preflight.".into())
    }
}

fn door(cover: &DoorInput, inputs: u32) -> Result<(), String> {
    if cover.matches_input(inputs) {
        Ok(())
    } else {
        Err(format!(
            "G3 cover input IN{} is at its blocking level.",
            cover.input_bit + 1
        ))
    }
}

/// Output off, then idle confirmed.
fn stop(controller: &mut impl Controller) -> Result<(), String> {
    controller.stop()?;
    confirm_idle(controller).map(drop)
}

/// Run one short list that switches the fiber's oscillator off and wait for
/// the mark that confirms it ran.
pub(super) fn oscillator_shutdown(controller: &mut impl Controller) -> Result<(), String> {
    controller.stop()?;
    let expected = idle(controller)?.mark_count.wrapping_add(1);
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
                return Err("Missing fiber shutdown acknowledgement.".to_owned());
            }
            controller.pause(Duration::from_millis(5));
        }
    })();
    match (run, stop(controller)) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), _) | (Ok(()), Err(error)) => Err(error),
    }
}

/// `None` is a group that was stopped on request.
/// Run one list. `passes_before` is how many sliced depth passes earlier
/// lists of the job held.
fn run_group(
    controller: &mut impl Controller,
    group: &EncodedGroup,
    job: &Job<'_>,
    passes_before: usize,
) -> Result<Option<()>, String> {
    same_board(controller, job.cover)?;
    door(job.cover, idle(controller)?.inputs)?;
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
            "G3 selector readback was {:#010x}, expected {outputs:#010x}.",
            selected.outputs
        ));
    }
    same_board(controller, job.cover)?;
    // The controller counts the mark that ends the list and the one at the
    // start of every depth pass. Its counter is one byte, so the marks are
    // summed from each reading to the next.
    let passes = group.passes;
    let needed = passes + 1;
    let expected = selected.mark_count.wrapping_add(needed as u8);
    let mut last_count = selected.mark_count;
    let mut counted = 0;
    let mut reported = 0;
    if (job.cancelled)() {
        return Ok(None);
    }
    let started = controller.elapsed();
    let mut first_busy = false;
    // `false` is a cancelled run.
    let mut run = || -> Result<bool, String> {
        // One status reply: the door and the source line are checked on every
        // one. `true` once the controller has counted the list's last mark.
        let mut observe = |reply: StatusReply| -> Result<bool, String> {
            door(job.cover, reply.inputs)?;
            if reply.outputs & port.mask != port.value {
                return Err(format!(
                    "G3 source selector OUT{} changed while the list ran.",
                    port.output_bit + 1
                ));
            }
            match reply.list_state()? {
                ListState::Running if !first_busy => {
                    first_busy = true;
                    (job.on_busy)();
                }
                ListState::Paused => return Err("The G3 paused during the job.".into()),
                _ => {}
            }
            counted += usize::from(reply.mark_count.wrapping_sub(last_count));
            last_count = reply.mark_count;
            let reached = counted.min(passes);
            if reached > reported {
                reported = reached;
                (job.on_pass)(passes_before + reached);
            }
            Ok(reply.ready && counted == needed)
        };
        let timed_out = |now: Duration| {
            (now - started >= job.group_timeout)
                .then(|| "G3 list completion was unconfirmed within its time limit.".to_owned())
        };
        controller.allow_run()?;
        for (sent, transfer) in group.transfers.iter().enumerate() {
            if sent % TRANSFERS_PER_CHECK == 0 {
                loop {
                    if (job.cancelled)() {
                        return Ok(false);
                    }
                    let reply = controller.status()?;
                    if observe(reply)? {
                        return Err(
                            "The G3 reported the list finished before all of it was sent.".into(),
                        );
                    }
                    if reply.free_4k_blocks >= LOW_BLOCKS {
                        break;
                    }
                    if let Some(error) = timed_out(controller.elapsed()) {
                        return Err(error);
                    }
                    controller.pause(Duration::from_millis(5));
                }
            } else if (job.cancelled)() {
                return Ok(false);
            }
            controller.send_list(transfer)?;
        }
        let mut idle_since = None;
        loop {
            if (job.cancelled)() {
                return Ok(false);
            }
            let reply = controller.status()?;
            if observe(reply)? {
                return Ok(true);
            }
            let now = controller.elapsed();
            if reply.ready {
                // Ran dry without counting its last mark.
                if now - *idle_since.get_or_insert(now) >= MARK_GRACE {
                    return Err(format!(
                        "G3 end-of-list acknowledgement missing (mark count {}, expected {expected}).",
                        reply.mark_count
                    ));
                }
            } else {
                idle_since = None;
            }
            if let Some(error) = timed_out(now) {
                return Err(error);
            }
            controller.pause(Duration::from_millis(3));
        }
    };
    let run = run();
    // Every ending switches output off and waits for idle.
    let stopped = stop(controller);
    let fiber_off = if job.encoded.fiber {
        same_board(controller, job.cover)
            .and_then(|()| oscillator_shutdown(controller))
            .map_err(|error| format!("Fiber oscillator shutdown unconfirmed: {error}"))
    } else {
        Ok(())
    };
    let finished = match (run, stopped, fiber_off) {
        (Ok(finished), Ok(()), Ok(())) => finished,
        (Ok(_), Err(stop), Ok(())) => return Err(format!("G3 stop unconfirmed: {stop}")),
        (Ok(_), Ok(()), Err(off)) => return Err(off),
        (Ok(_), Err(stop), Err(off)) => return Err(format!("G3 stop unconfirmed: {stop} {off}")),
        (Err(error), stop, off) => {
            let stop = match stop {
                Ok(()) => "The stop request was accepted and the G3 reported idle.".to_owned(),
                Err(stop) => format!("Stop unconfirmed: {stop}"),
            };
            let off = off.err().map(|off| format!(" {off}")).unwrap_or_default();
            return Err(format!("{error} {stop}{off}"));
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
    if after.outputs != outputs {
        return Err(format!(
            "Outputs changed during G3 list execution: expected {outputs:#010x}, read {:#010x}.",
            after.outputs
        ));
    }
    Ok(Some(()))
}

fn pass_starts(group: &CalibratedList<'_>) -> usize {
    group
        .calls
        .iter()
        .filter(|call| matches!(call, ListCall::PassStart { .. }))
        .count()
}

pub(super) fn run_job(controller: &mut impl Controller, job: &Job<'_>) -> Result<JobRun, String> {
    if job.group_timeout.is_zero() {
        return Err("A G3 job requires a positive time limit.".into());
    }
    if (job.cancelled)() {
        return Ok(JobRun::Stopped(
            "G3 job cancelled before anything was sent.".into(),
        ));
    }
    let total = job.encoded.groups.len();
    let mut completed = 0;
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
                match run_group(controller, group, job, passes_before)
                    .map_err(|error| format!("G3 group {}: {error}", index + 1))?
                {
                    Some(()) => {
                        (job.on_group)(group.instructions);
                        passes_before += group.passes;
                        completed += 1;
                        if (job.cancelled)() && completed < total {
                            stopped = Some("G3 job cancelled after list completion.");
                        }
                    }
                    None => stopped = Some("Execution stopped. The controller confirmed idle."),
                }
                Ok(())
            });
    let confirmed = format!("Completion confirmed for {completed} of {total} G3 groups.");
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
        lose_marks: bool,
        stuck_outputs: bool,
        /// The door input drops this long into the run.
        door_opens_at: Option<Duration>,
    }

    impl Board {
        fn new() -> Self {
            Self {
                now: Duration::ZERO,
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
                lose_marks: false,
                stuck_outputs: false,
                door_opens_at: None,
            }
        }

        fn log(&self) -> Vec<&str> {
            self.log.iter().map(String::as_str).collect()
        }
    }

    impl Controller for Board {
        fn status(&mut self) -> Result<StatusReply, String> {
            self.now += Duration::from_millis(1);
            let now = self.now;
            let counted = self.marks.iter().filter(|at| **at <= now).count();
            self.marks.retain(|at| *at > now);
            self.mark_count = self.mark_count.wrapping_add(counted as u8);
            if self.door_opens_at.is_some_and(|at| at <= now) {
                self.inputs &= !(1 << 7);
            }
            let busy = self.busy_until > now;
            Ok(StatusReply {
                ready: !busy,
                activity: match (busy, self.run_allowed) {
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
            self.run_allowed = false;
            self.busy_until = self.now;
            self.marks.clear();
            Ok(())
        }
        fn allow_run(&mut self) -> Result<(), String> {
            self.log.push("run".into());
            self.run_allowed = true;
            Ok(())
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            assert!(self.run_allowed, "a list was sent before lists may run");
            let mut body = &transfer[6..transfer.len() - 2];
            assert!(self.free_blocks >= LOW_BLOCKS);
            self.numbers.push(transfer[4]);
            if self.stall_after == Some(self.numbers.len()) {
                self.free_blocks = LOW_BLOCKS - 1;
            }
            self.kinds.push([body[0], body[1]]);
            self.log.push("list".into());
            let mut end = self.busy_until.max(self.now);
            while body.len() >= 4 && body[..2] != [0, 0] {
                let size = usize::from(u16::from_le_bytes([body[2], body[3]]));
                let word = |at: usize| u64::from(u16::from_be_bytes([body[at], body[at + 1]]));
                match body[..2] {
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
            calls.push(ListCall::NMarkAbs { x_mm, y_mm });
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
        let grid = GridCorrection::for_test(Some(made_up(9, 5.0)), 40.0);
        let fiber = source.mode() == 3;
        let groups: Vec<_> = (0..groups)
            .map(|_| CalibratedList {
                source,
                grid: &grid,
                delay: BslDelayMode::default(),
                calls,
            })
            .collect();
        let busy = Cell::new(0);
        let instructions = RefCell::new(Vec::new());
        let passes = RefCell::new(Vec::new());
        let result = encode(&groups, fiber.then_some(8000)).and_then(|encoded| {
            run_job(
                board,
                &Job {
                    encoded: &encoded,
                    cover,
                    group_timeout: Duration::from_secs(5),
                    cancelled,
                    on_busy: &|| busy.set(busy.get() + 1),
                    on_group: &|count| instructions.borrow_mut().push(count),
                    on_pass: &|count| passes.borrow_mut().push(count),
                },
            )
        });
        Run {
            result,
            busy: busy.get(),
            instructions: instructions.into_inner(),
            passes: passes.into_inner(),
        }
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
    fn a_diode_job_selects_its_source_runs_and_ends_with_output_off() {
        let mut board = Board::new();
        let done = run(&mut board, false, 2, &door_on_input_8(), &|| false);
        assert_eq!(done.result, Ok(JobRun::Completed));
        assert_eq!(done.busy, 2);
        assert_eq!(done.instructions, [11, 11]);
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
                "stop",
                "stop",
                "run",
                "list",
                "stop"
            ]
        );
        // The oscillator record leads both lists: on, then off.
        assert_eq!(board.kinds, [[0x02, 0x10], [0x02, 0x10]]);
        assert_eq!(board.mark_count, 9);
        assert_eq!(board.outputs, 1);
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
                "Execution stopped. The controller confirmed idle. Completion confirmed for 0 of 1 G3 groups."
                    .into()
            ))
        );
        assert!(stopped.instructions.is_empty());
        assert!(board.now < Duration::from_millis(300), "{:?}", board.now);
        assert_eq!(
            board.log()[3..],
            ["list", "stop", "stop", "run", "list", "stop"]
        );
        // Only the shutdown list's mark was counted.
        assert_eq!(board.mark_count, 8);

        // Cancelled before the start: nothing is sent.
        let mut untouched = Board::new();
        let early = run(&mut untouched, false, 1, &door_on_input_8(), &|| true);
        assert_eq!(
            early.result,
            Ok(JobRun::Stopped(
                "G3 job cancelled before anything was sent.".into()
            ))
        );
        assert!(untouched.log.is_empty());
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
            "G3 group 1: G3 cover input IN8 is at its blocking level. The stop request was accepted and the G3 reported idle. Completion confirmed for 0 of 1 G3 groups."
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
            error.starts_with("G3 group 1: The G3 controller differs from preflight."),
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
                "G3 group 1: G3 end-of-list acknowledgement missing (mark count 7, expected 8)."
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
            error.starts_with(
                "G3 group 1: G3 selector readback was 0x00000001, expected 0x00000011."
            ),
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
            error.starts_with(
                "G3 group 1: G3 list completion was unconfirmed within its time limit."
            ),
            "{error}"
        );
        // Lists were allowed, and none was sent.
        assert_eq!(board.log(), ["stop", "outputs 0x10/0x10", "run", "stop"]);
    }
}
