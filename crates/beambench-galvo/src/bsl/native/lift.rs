//! Read the focus lift's counters and move it by one step, over USB.
//!
//! The Windows controller library sent the reference transfers for a
//! 0.1 mm move up and back on a G3 Ultra. The G3 axis 1 command stores
//! direction separately from the four-byte pulse count.
use super::{Controller, FRAME, LIST_TRAILER, check_byte, confirm_idle, list_transfers};
use crate::bsl::cover::{DoorInput, FocusGuard};
use crate::bsl::sdk::{AxisCounter, AxisReadback, ListState};
use std::time::Duration;

pub(super) const AXIS_REQUEST: [u8; FRAME] = [
    0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x07, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xb1,
];
const AXIS_REPLY: usize = 52;
const AXIS_REPLY_HEADER: [u8; 8] = [0xfe, 0xff, 0, 52, 0x80, 1, 0xaa, 0x07];
/// Set in the reply's flag byte while the lift moves.
const LIFT_MOVING: u8 = 0x10;
/// The flag bytes of the one state that was compared with the library: both
/// axes at rest and no limit reported for the lift.
const KNOWN_FLAGS: (u8, u8) = (0xc2, 0x02);
/// What the library reported for that state, with its bit for a lift at rest.
const LIBRARY_FLAGS: u32 = 0x20d;
const LIBRARY_LIFT_STOPPED: u32 = 0x100;
/// The one axis whose move record was recorded.
const LIFT_AXIS: u8 = 1;
/// Pulses per second at the start and at full speed, and the time to get
/// from one to the other. The values of the Windows driver.
const START_SPEED: u16 = 800;
pub(super) const RUN_SPEED: u16 = 3200;
const RAMP_MS: u8 = 100;
/// The pulses the ramp takes. The record carries the number, and a step must
/// have room for a ramp at each end.
const RAMP_PULSES: u16 = 200;
pub(super) const LARGEST_STEP: u32 = 6400;
/// Corrections use a signed pulse delta in either direction. The camera
/// calibration bounds the physical distance before conversion to pulses.
pub(super) const MAX_AUTOFOCUS_PULSES: u32 = i32::MAX as u32;

/// One reply to the axis request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AxisReply {
    positions: [u32; 2],
    flags: (u8, u8),
}

impl AxisReply {
    pub(super) fn parse(frame: &[u8]) -> Option<Self> {
        if frame.len() != AXIS_REPLY
            || frame[..8] != AXIS_REPLY_HEADER
            || frame[AXIS_REPLY - 1] != check_byte(frame)
            || frame[AXIS_REPLY - LIST_TRAILER] != 0
        {
            return None;
        }
        let word = |at: usize| {
            u32::from_be_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]])
        };
        Some(Self {
            positions: [word(18), word(22)],
            flags: (frame[46], frame[48]),
        })
    }

    /// A reply as the controller gives it for both counters, for tests of
    /// what moves the lift.
    #[cfg(test)]
    pub(super) fn for_test(positions: [u32; 2], moving: bool) -> Self {
        let first = if moving {
            KNOWN_FLAGS.0 | LIFT_MOVING
        } else {
            KNOWN_FLAGS.0
        };
        Self {
            positions,
            flags: (first, KNOWN_FLAGS.1),
        }
    }

    /// Whether the lift is at rest. A state that was never compared with the
    /// library is reported, not guessed.
    fn lift_stopped(self) -> Result<bool, String> {
        // Observed on a G3 at the bottom of travel. The bit has not been
        // verified as a directional limit, so do not authorize either direction.
        if self.flags == (0x42, 0x02) {
            return Err("The lift may be at its lower limit. Check its position before retrying (0x42, 0x02).".into());
        }
        if (self.flags.0 & !LIFT_MOVING, self.flags.1) != KNOWN_FLAGS {
            return Err(format!(
                "The focus lift reported a state Beam Bench does not know yet ({:#04x}, {:#04x}).",
                self.flags.0, self.flags.1
            ));
        }
        Ok(self.flags.0 & LIFT_MOVING == 0)
    }

    fn readback(
        self,
        configured_z_axis: Option<u8>,
        board_after_read: crate::bsl::sdk::BoardStatus,
    ) -> Result<AxisReadback, String> {
        let stopped = if self.lift_stopped()? {
            LIBRARY_LIFT_STOPPED
        } else {
            0
        };
        let flags = LIBRARY_FLAGS | stopped;
        Ok(AxisReadback {
            status_word: flags,
            configured_z_axis,
            axes: [
                AxisCounter::from_words(self.positions[0], flags),
                AxisCounter::from_words(self.positions[1], flags >> 8),
            ],
            board_after_read,
        })
    }
}

/// A controller that also answers the axis request.
pub(super) trait LiftController: Controller {
    fn axes(&mut self) -> Result<AxisReply, String>;
}

fn idle(controller: &mut impl Controller) -> Result<crate::bsl::sdk::BoardStatus, String> {
    let reply = controller.status()?;
    if !reply.ready || reply.list_state() != Ok(ListState::Idle) {
        return Err(
            "The laser must be connected, ready and idle to read its extension axes.".into(),
        );
    }
    reply.board()
}

/// Both counters, read between two idle status reads.
pub(super) fn read(
    controller: &mut impl LiftController,
    configured_z_axis: Option<u8>,
) -> Result<AxisReadback, String> {
    idle(controller)?;
    let reply = controller.axes()?;
    reply.readback(configured_z_axis, idle(controller)?)
}

/// The record for one step. A positive count raises the counter.
fn move_record(positive: bool, distance: u32) -> Vec<u8> {
    let mut record = vec![0x03, 0xa0, 28, 0];
    record.push(if positive { 2 } else { 0 });
    // Axis 1 distance starts at payload offset 6 (record offset 10).
    record.extend([0; 5]);
    record.extend(distance.to_be_bytes());
    record.extend([0; 5]);
    record.extend(START_SPEED.to_be_bytes());
    record.extend(RUN_SPEED.to_be_bytes());
    record.push(RAMP_MS);
    record.extend([0; 2]);
    record.extend(RAMP_PULSES.to_be_bytes());
    record
}

#[derive(Debug, thiserror::Error)]
pub(super) enum MoveError {
    #[error("Focus lift step interrupted.")]
    Cancelled,
    #[error("{0}")]
    Fault(String),
}

impl From<String> for MoveError {
    fn from(error: String) -> Self {
        Self::Fault(error)
    }
}

impl From<&str> for MoveError {
    fn from(error: &str) -> Self {
        Self::Fault(error.into())
    }
}

fn check_guard(controller: &mut impl Controller, guard: &FocusGuard) -> Result<(), String> {
    if controller.fingerprint()? != guard.controller_fingerprint() {
        return Err("The controller differs from preflight.".into());
    }
    if !guard.matches_input(controller.status()?.inputs) {
        return Err("Cover changed during lift movement.".into());
    }
    Ok(())
}

fn stop_lift(controller: &mut impl LiftController) -> Result<crate::bsl::sdk::BoardStatus, String> {
    controller.stop()?;
    let board = confirm_idle(controller)?;
    for _ in 0..super::IDLE_READS {
        if controller.axes()?.lift_stopped()? {
            return Ok(board);
        }
        controller.pause(Duration::from_millis(10));
    }
    Err("The lift did not confirm it stopped.".into())
}

/// Move the lift by `pulses` and confirm the step on its counter. The list
/// holds the one move and nothing else, and laser output is switched off
/// before and after it.
pub(super) fn step(
    controller: &mut impl LiftController,
    index: u8,
    pulses: i32,
    guard: &FocusGuard,
    cancelled: &dyn Fn() -> bool,
) -> Result<AxisReadback, MoveError> {
    step_from(controller, index, pulses, guard, cancelled, None)
}

/// One manual click. Plan the entire displacement before starting, with no
/// fractional tail. Never chase a changed counter by issuing another move.
pub(super) fn jog(
    controller: &mut impl LiftController,
    index: u8,
    pulses: i32,
    guard: &FocusGuard,
    cancelled: &dyn Fn() -> bool,
) -> Result<AxisReadback, MoveError> {
    let size = pulses.unsigned_abs();
    if index != LIFT_AXIS || !(SMALLEST_STEP..=20 * LARGEST_STEP).contains(&size) {
        return Err("Invalid manual lift distance or axis.".into());
    }
    if cancelled() {
        return Err(MoveError::Cancelled);
    }
    idle(controller)?;
    check_guard(controller, guard)?;
    let start = controller.axes()?;
    if !start.lift_stopped()? {
        return Err("The lift is moving.".into());
    }
    let mut expected = start.positions;
    let axis = usize::from(index);
    expected[axis]
        .checked_add_signed(pulses)
        .ok_or("Focus lift position would overflow its counter.")?;
    let count = size.div_ceil(LARGEST_STEP);
    let mut remaining = pulses;
    for left in (1..=count).rev() {
        if cancelled() {
            return Err(MoveError::Cancelled);
        }
        let part = remaining / left as i32;
        let confirmed = step_from(controller, index, part, guard, cancelled, Some(expected))?;
        if left == 1 {
            return Ok(confirmed);
        }
        expected[axis] = confirmed.axes[axis].position_word;
        remaining -= part;
    }
    unreachable!("A validated manual move has at least one step")
}

pub(super) fn step_from(
    controller: &mut impl LiftController,
    index: u8,
    pulses: i32,
    guard: &FocusGuard,
    cancelled: &dyn Fn() -> bool,
    expected: Option<[u32; 2]>,
) -> Result<AxisReadback, MoveError> {
    execute_step(
        controller,
        index,
        pulses,
        guard,
        cancelled,
        expected,
        LARGEST_STEP,
    )
}

/// Only an autofocus move has a stationary camera sample against which to
/// check both counters before sending a longer record.
pub(super) fn autofocus_from(
    controller: &mut impl LiftController,
    index: u8,
    pulses: i32,
    guard: &FocusGuard,
    cancelled: &dyn Fn() -> bool,
    expected: [u32; 2],
) -> Result<AxisReadback, MoveError> {
    execute_step(
        controller,
        index,
        pulses,
        guard,
        cancelled,
        Some(expected),
        MAX_AUTOFOCUS_PULSES,
    )
}

fn execute_step(
    controller: &mut impl LiftController,
    index: u8,
    pulses: i32,
    guard: &FocusGuard,
    cancelled: &dyn Fn() -> bool,
    expected: Option<[u32; 2]>,
    limit: u32,
) -> Result<AxisReadback, MoveError> {
    let size = pulses.unsigned_abs();
    if index != LIFT_AXIS {
        return Err("From this computer Beam Bench can only move a lift on axis 1.".into());
    }
    if size > limit {
        return Err("Invalid focus lift axis or step size.".into());
    }
    if size < 2 * u32::from(RAMP_PULSES) {
        return Err("A lift step this small cannot be sent from this computer yet.".into());
    }
    idle(controller)?;
    check_guard(controller, guard)?;
    let before = controller.axes()?;
    if !before.lift_stopped()? {
        return Err("The lift is moving.".into());
    }
    if expected.is_some_and(|positions| before.positions != positions) {
        return Err("Axis position changed between lift steps.".into());
    }
    let lift = usize::from(index);
    let target = before.positions[lift]
        .checked_add_signed(pulses)
        .ok_or("Focus lift position would overflow its counter.")?;
    let interrupted = || -> Result<(), MoveError> {
        if cancelled() {
            Err(MoveError::Cancelled)
        } else {
            Ok(())
        }
    };
    interrupted()?;
    let transfers = list_transfers([move_record(pulses > 0, size)]);
    controller.stop()?;
    let started = controller.elapsed();
    // Time for the step at full speed, both ramps and a margin.
    let timeout = Duration::from_millis(u64::from(size) * 1000 / u64::from(RUN_SPEED) + 2000);
    let mut run = || -> Result<AxisReply, MoveError> {
        check_guard(controller, guard)?;
        interrupted()?;
        controller.allow_run()?;
        for transfer in &transfers {
            interrupted()?;
            controller.send_list(transfer)?;
        }
        let mut remaining = size;
        let mut last_progress = controller.elapsed();
        loop {
            check_guard(controller, guard)?;
            interrupted()?;
            let now = controller.axes()?;
            if now.positions[1 - lift] != before.positions[1 - lift] {
                return Err("The other axis changed during the lift step.".into());
            }
            let stopped = now.lift_stopped()?;
            let position = now.positions[lift];
            let left = position.abs_diff(target);
            let past_target = if pulses > 0 {
                position > target
            } else {
                position < target
            };
            if left > remaining || past_target {
                return Err("The lift moved against or past the requested correction.".into());
            }
            if left < remaining {
                remaining = left;
                last_progress = controller.elapsed();
            }
            if stopped && position == target {
                return Ok(now);
            }
            if controller.elapsed() - started >= timeout
                || controller.elapsed() - last_progress >= Duration::from_secs(2)
            {
                return Err("Focus lift counter did not confirm the requested step.".into());
            }
            controller.pause(Duration::from_millis(10));
        }
    };
    let run = run();
    // Every ending sends Stop, which also switches laser output off.
    let stopped = stop_lift(controller);
    match (run, stopped) {
        (Ok(reply), Ok(board)) => {
            if size > LARGEST_STEP {
                interrupted()?;
                check_guard(controller, guard)?;
                let settled = controller.axes()?;
                if !settled.lift_stopped()? || settled.positions != reply.positions {
                    return Err("The lift changed position after stopping.".into());
                }
            }
            reply.readback(Some(index), board).map_err(Into::into)
        }
        (Ok(_), Err(stop)) => Err(format!("Lift stop unconfirmed: {stop}").into()),
        (Err(error), Ok(_)) => Err(error),
        (Err(error), Err(stop)) => Err(format!("{error} Lift stop unconfirmed: {stop}").into()),
    }
}

/// The smallest and largest move one step can make, in pulses.
pub(super) const SMALLEST_STEP: u32 = 2 * RAMP_PULSES as u32;

/// The lift's counter, read on an idle controller with the lift at rest.
pub(super) fn position(controller: &mut impl LiftController) -> Result<u32, String> {
    idle(controller)?;
    let reply = controller.axes()?;
    if !reply.lift_stopped()? {
        return Err("The lift is moving.".into());
    }
    Ok(reply.positions[usize::from(LIFT_AXIS)])
}

/// Bring the lift to `target` on its counter, in as few equal steps as the
/// largest step allows. Returns how many pulses are left to `target`: a
/// distance smaller than the smallest step cannot be sent and is left.
pub(super) fn move_to(
    controller: &mut impl LiftController,
    target: u32,
    cover: &DoorInput,
    cancelled: &dyn Fn() -> bool,
) -> Result<i32, MoveError> {
    let cover = FocusGuard::from(cover);
    loop {
        let now = position(controller)?;
        let left = i32::try_from(i64::from(target) - i64::from(now))
            .map_err(|_| "Focus lift target is out of reach.".to_owned())?;
        let size = left.unsigned_abs();
        if size < SMALLEST_STEP {
            return Ok(left);
        }
        let steps = size.div_ceil(LARGEST_STEP);
        let pulses = (size / steps) as i32 * left.signum();
        step(controller, LIFT_AXIS, pulses, &cover, cancelled)?;
    }
}

/// Move the lift by `pulses` from where it is. See [`move_to`].
pub(super) fn move_by(
    controller: &mut impl LiftController,
    pulses: i32,
    cover: &DoorInput,
    cancelled: &dyn Fn() -> bool,
) -> Result<i32, MoveError> {
    let target = position(controller)?
        .checked_add_signed(pulses)
        .ok_or("Focus lift position would overflow its counter.")?;
    move_to(controller, target, cover, cancelled)
}

#[cfg(test)]
mod tests {
    use super::super::StatusReply;
    use super::*;
    use std::cell::Cell;

    fn cover() -> DoorInput {
        DoorInput::from_alarm(&"a".repeat(64), 0, false).unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// A reply shaped like the controller's, with made-up counters.
    fn reply(positions: [u32; 2], moving: bool) -> Vec<u8> {
        let mut frame = vec![0; AXIS_REPLY];
        frame[..8].copy_from_slice(&AXIS_REPLY_HEADER);
        frame[18..22].copy_from_slice(&positions[0].to_be_bytes());
        frame[22..26].copy_from_slice(&positions[1].to_be_bytes());
        frame[46] = if moving { 0xd2 } else { 0xc2 };
        frame[48] = 2;
        frame[AXIS_REPLY - 1] = check_byte(&frame);
        frame
    }

    /// A lift that moves 160 pulses between two axis reads.
    struct Board {
        log: Vec<String>,
        positions: [u32; 2],
        target: u32,
        allowed: bool,
        clock: Duration,
        stuck: bool,
        wrong_position: Option<u32>,
        initially_low: bool,
        change_at: Option<Duration>,
        coasting: usize,
        flags: Option<(u8, u8)>,
    }

    impl Board {
        fn new() -> Self {
            Self {
                log: Vec::new(),
                positions: [0x4000_0000; 2],
                target: 0x4000_0000,
                allowed: false,
                clock: Duration::ZERO,
                stuck: false,
                wrong_position: None,
                initially_low: false,
                change_at: None,
                coasting: 0,
                flags: None,
            }
        }
    }

    impl Controller for Board {
        fn status(&mut self) -> Result<StatusReply, String> {
            Ok(StatusReply {
                ready: true,
                activity: 1,
                free_4k_blocks: 255,
                inputs: if self.initially_low != self.change_at.is_some_and(|t| self.clock >= t) {
                    0
                } else {
                    u32::MAX
                },
                outputs: 1,
                mark_count: 0,
            })
        }
        fn stop(&mut self) -> Result<(), String> {
            self.log.push("stop".into());
            self.allowed = false;
            self.target = self.positions[1];
            Ok(())
        }
        fn allow_run(&mut self) -> Result<(), String> {
            self.log.push("run".into());
            self.allowed = true;
            Ok(())
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            self.log.push(hex(transfer));
            assert!(self.allowed);
            let pulses = u32::from_be_bytes(transfer[16..20].try_into().unwrap());
            if !self.stuck {
                self.target = if transfer[10] == 2 {
                    self.positions[1] + pulses
                } else {
                    self.positions[1] - pulses
                };
            }
            Ok(())
        }
        fn write_outputs(&mut self, _value: u32, _mask: u32) -> Result<(), String> {
            unreachable!()
        }
        fn fingerprint(&mut self) -> Result<String, String> {
            Ok("a".repeat(64))
        }
        fn elapsed(&self) -> Duration {
            self.clock
        }
        fn pause(&mut self, time: Duration) {
            self.clock += time;
        }
    }

    impl LiftController for Board {
        fn axes(&mut self) -> Result<AxisReply, String> {
            if self.allowed
                && let Some(bad) = self.wrong_position.take()
            {
                self.positions[1] = bad;
            }
            let now = self.positions[1];
            let coasting = !self.allowed && self.clock > Duration::ZERO && self.coasting > 0;
            if coasting {
                self.coasting -= 1;
            }
            let moving = now != self.target || coasting;
            self.positions[1] = if self.target > now {
                now + (self.target - now).min(160)
            } else {
                now - (now - self.target).min(160)
            };
            let mut frame = reply([self.positions[0], now], moving);
            if let Some((first, second)) = self.flags {
                (frame[46], frame[48]) = (first, second);
                frame[AXIS_REPLY - 1] = check_byte(&frame);
            }
            AxisReply::parse(&frame).ok_or_else(|| "not an axis reply".into())
        }
    }

    #[test]
    fn a_step_is_sent_as_the_library_sends_it_and_confirmed_on_the_counter() {
        // The two transfers the library sent for 640 pulses up and back.
        for (pulses, transfer) in [
            (
                -640,
                "feff0024010003a01c0000000000000000000280000000000003200c8064000000c8006b",
            ),
            (
                640,
                "feff0024010003a01c0002000000000000000280000000000003200c8064000000c8006b",
            ),
        ] {
            let mut board = Board::new();
            let after = step(&mut board, 1, pulses, &FocusGuard::from(&cover()), &|| {
                false
            })
            .unwrap();
            assert_eq!(board.log, ["stop", "run", transfer, "stop"]);
            assert_eq!(after.axes[1].pulses_from_sdk_default, i64::from(pulses));
            assert_eq!(after.axes[0].pulses_from_sdk_default, 0);
            assert!(after.axes[1].stopped);
            assert_eq!(after.status_word, 0x30d);
        }
    }

    #[test]
    fn standalone_focus_with_open_cover_sends_only_the_same_axis_move() {
        let mut closed = Board::new();
        let mut open = Board::new();
        open.change_at = Some(Duration::ZERO);
        let watch = FocusGuard::standalone(&"a".repeat(64)).unwrap();
        step(&mut closed, 1, 640, &FocusGuard::from(&cover()), &|| false).unwrap();
        step(&mut open, 1, 640, &watch, &|| false).unwrap();
        assert_eq!(open.log, closed.log);
        assert_eq!(open.positions, closed.positions);
        // A job step must never take a fresh baseline from that open cover.
        open.log.clear();
        assert!(move_by(&mut open, 640, &cover(), &|| false).is_err());
        assert!(open.log.is_empty());
    }

    #[test]
    fn standalone_focus_completes_when_the_input_goes_high() {
        let mut board = Board::new();
        board.initially_low = true;
        board.change_at = Some(Duration::from_millis(20));
        let watch = FocusGuard::standalone(&"a".repeat(64)).unwrap();
        step(&mut board, 1, 6400, &watch, &|| false).unwrap();
        assert_eq!(board.log.last().unwrap(), "stop");
        assert_eq!(board.positions[1], 0x4000_0000 + 6400);
    }

    #[test]
    fn a_step_that_the_counter_does_not_confirm_is_an_error_and_ends_with_stop() {
        let mut board = Board::new();
        board.stuck = true;
        let error = step(&mut board, 1, 3200, &FocusGuard::from(&cover()), &|| false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Focus lift counter did not confirm the requested step."
        );
        assert_eq!(board.log.last().unwrap(), "stop");
    }

    #[test]
    fn a_door_trip_stops_the_lift_and_waits_for_the_axis_to_settle() {
        let mut board = Board::new();
        board.change_at = Some(Duration::from_millis(20));
        board.coasting = 3;
        let result = step(&mut board, 1, 6400, &FocusGuard::from(&cover()), &|| false);
        assert!(matches!(result, Err(MoveError::Fault(e)) if e.contains("Cover changed")));
        assert_eq!(board.coasting, 0);
        assert_eq!(board.log.last().unwrap(), "stop");
        assert!(board.positions[1] < 0x4000_0000 + 6400);
        let before = board.log.len();
        assert!(step(&mut board, 1, 640, &FocusGuard::from(&cover()), &|| false).is_err());
        assert_eq!(board.log.len(), before);
    }

    #[test]
    fn a_stop_during_the_step_ends_it() {
        let mut board = Board::new();
        let reads = Cell::new(0);
        let cancelled = || {
            reads.set(reads.get() + 1);
            reads.get() > 4
        };
        let error = step(&mut board, 1, 6400, &FocusGuard::from(&cover()), &cancelled).unwrap_err();
        assert!(matches!(error, MoveError::Cancelled));
        assert_eq!(board.log.last().unwrap(), "stop");
        // The lift stayed where Stop found it.
        assert_ne!(board.positions[1], 0x4000_0000 + 6400);
    }

    /// The pulses of every step a board was sent, signed.
    fn steps(board: &Board) -> Vec<i32> {
        board
            .log
            .iter()
            .filter(|entry| entry.len() == 72)
            .map(|entry| {
                let pulses = i32::from_str_radix(&entry[32..40], 16).unwrap();
                if &entry[20..22] == "02" {
                    pulses
                } else {
                    -pulses
                }
            })
            .collect()
    }

    #[test]
    fn continuous_focus_uses_one_record_with_the_signed_distance() {
        let watch = FocusGuard::standalone(&"a".repeat(64)).unwrap();
        // 40 mm at 6400 pulses/mm crosses the low word in both directions.
        for positive in [false, true] {
            let record = move_record(positive, 256000);
            assert_eq!(record[4], if positive { 2 } else { 0 });
            assert_eq!(&record[10..14], &[0, 3, 0xe8, 0]);
            assert_eq!(&record[14..], &move_record(positive, 640)[14..]);
        }
        for pulses in [
            -633600, -256000, -65536, -12800, 6401, 65535, 65536, 256000, 633600,
        ] {
            let mut board = Board::new();
            let start = board.positions;
            let reply = autofocus_from(&mut board, 1, pulses, &watch, &|| false, start).unwrap();
            assert_eq!(reply.axes[1].pulses_from_sdk_default, i64::from(pulses));
            assert_eq!(steps(&board), [pulses]);
            assert_eq!(board.log.len(), 4);
            assert_eq!(&board.log[..2], ["stop", "run"]);
            assert_eq!(board.log[3], "stop");
        }
        for pulses in [399, -399, i32::MIN] {
            let mut board = Board::new();
            let start = board.positions;
            assert!(autofocus_from(&mut board, 1, pulses, &watch, &|| false, start).is_err());
            assert!(board.log.is_empty());
        }
        for (position, pulses) in [(u32::MAX - 100000, 256000), (100000, -256000)] {
            let mut board = Board::new();
            board.positions[1] = position;
            board.target = position;
            let start = board.positions;
            let error =
                autofocus_from(&mut board, 1, pulses, &watch, &|| false, start).unwrap_err();
            assert!(error.to_string().contains("overflow"));
            assert!(board.log.is_empty());
        }
        let mut board = Board::new();
        assert!(autofocus_from(&mut board, 1, 256000, &watch, &|| false, [0; 2]).is_err());
        assert!(board.log.is_empty());
    }

    #[test]
    fn continuous_focus_stops_on_cancellation_stall_reversal_or_overshoot() {
        let watch = FocusGuard::standalone(&"a".repeat(64)).unwrap();
        let mut board = Board::new();
        let start = board.positions;
        let calls = Cell::new(0);
        let cancel = || {
            calls.set(calls.get() + 1);
            calls.get() > 600
        };
        assert!(matches!(
            autofocus_from(&mut board, 1, -256000, &watch, &cancel, start),
            Err(MoveError::Cancelled)
        ));
        assert!((start[1] - 256000..start[1] - 65536).contains(&board.positions[1]));
        assert_eq!(board.log.last().unwrap(), "stop");
        for bad in [None, Some(start[1] - 1600), Some(start[1] + 256001)] {
            let mut board = Board::new();
            board.stuck = bad.is_none();
            board.wrong_position = bad;
            assert!(autofocus_from(&mut board, 1, 256000, &watch, &|| false, start).is_err());
            assert!(board.clock <= Duration::from_secs(2));
            assert_eq!(board.log.last().unwrap(), "stop");
            assert_eq!(steps(&board), [256000]);
        }
    }

    #[test]
    fn a_manual_jog_is_exact_in_both_directions_and_never_sends_an_oversized_record() {
        for pulses in [640, -3200, 6401, -64001, 128000] {
            let mut board = Board::new();
            let reply = jog(&mut board, 1, pulses, &FocusGuard::from(&cover()), &|| {
                false
            })
            .unwrap();
            assert_eq!(reply.axes[1].pulses_from_sdk_default, i64::from(pulses));
            let sent = steps(&board);
            assert_eq!(sent.iter().sum::<i32>(), pulses);
            assert_eq!(
                sent.len(),
                pulses.unsigned_abs().div_ceil(LARGEST_STEP) as usize
            );
            assert!(
                sent.iter()
                    .all(|n| (SMALLEST_STEP..=LARGEST_STEP).contains(&n.unsigned_abs()))
            );
        }
    }

    #[test]
    fn a_manual_jog_checks_the_whole_range_and_each_step_before_motion() {
        let watch = FocusGuard::from(&cover());
        let mut board = Board::new();
        board.positions[1] = 8000;
        assert!(jog(&mut board, 1, -12800, &watch, &|| false).is_err());
        assert!(jog(&mut board, 0, 640, &watch, &|| false).is_err());
        assert!(jog(&mut board, 1, i32::MAX, &watch, &|| false).is_err());
        assert!(jog(&mut board, 1, 64000, &watch, &|| true).is_err());
        assert!(step_from(&mut board, 1, 640, &watch, &|| false, Some([0; 2])).is_err());
        assert!(board.log.is_empty());
    }

    #[test]
    fn a_long_manual_jog_ignores_door_changes_but_stops_on_cancel() {
        let watch = FocusGuard::standalone(&"a".repeat(64)).unwrap();
        let mut board = Board::new();
        board.change_at = Some(Duration::from_millis(450));
        jog(&mut board, 1, 64000, &watch, &|| false).unwrap();
        assert_eq!(steps(&board), vec![6400; 10]);
        assert_eq!(board.log.last().unwrap(), "stop");
        let mut board = Board::new();
        let polls = Cell::new(0);
        let result = jog(&mut board, 1, 64000, &watch, &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 55
        });
        assert!(matches!(result, Err(MoveError::Cancelled)));
        assert_eq!(steps(&board).len(), 2);
        assert_eq!(board.log.last().unwrap(), "stop");
    }

    #[test]
    fn a_long_move_is_made_in_equal_steps_that_the_lift_can_take() {
        const START: u32 = 0x4000_0000;
        for (pulses, expected) in [
            (640, vec![640]),
            (-6400, vec![-6400]),
            (6500, vec![3250, 3250]),
            (-12800, vec![-6400, -6400]),
            (12801, vec![4267, 4267, 4267]),
            (64000, vec![6400; 10]),
        ] {
            let mut board = Board::new();
            let left = move_by(&mut board, pulses, &cover(), &|| false).unwrap();
            assert_eq!(steps(&board), expected, "{pulses}");
            assert_eq!(left, 0);
            assert_eq!(
                i64::from(board.positions[1]) - i64::from(START),
                i64::from(pulses)
            );
            assert!(
                steps(&board)
                    .iter()
                    .all(|step| (400..=6400).contains(&step.unsigned_abs()))
            );
        }
    }

    #[test]
    fn a_distance_too_small_to_send_is_left_and_reported() {
        for pulses in [0, 399, -399] {
            let mut board = Board::new();
            assert_eq!(
                move_by(&mut board, pulses, &cover(), &|| false).unwrap(),
                pulses
            );
            assert!(board.log.is_empty());
        }
        // A move that was stopped part way is finished from where it is.
        let mut board = Board::new();
        let reads = Cell::new(0);
        let stopped = || {
            reads.set(reads.get() + 1);
            reads.get() > 4
        };
        assert!(move_by(&mut board, 6400, &cover(), &stopped).is_err());
        let moved = board.positions[1] - 0x4000_0000;
        assert!(moved > 0 && moved < 6400, "{moved}");
        let left = move_to(&mut board, 0x4000_0000, &cover(), &|| false).unwrap();
        assert!(left.unsigned_abs() < SMALLEST_STEP);
        assert_eq!(i64::from(board.positions[1]) + i64::from(left), 0x4000_0000);
    }

    #[test]
    fn what_was_never_recorded_is_refused_before_anything_is_sent() {
        for (index, pulses) in [(0, 3200), (1, 399), (1, -32), (1, 6401), (2, 640)] {
            let mut board = Board::new();
            assert!(
                step(
                    &mut board,
                    index,
                    pulses,
                    &FocusGuard::from(&cover()),
                    &|| false
                )
                .is_err()
            );
            assert!(board.log.is_empty());
        }
        let mut board = Board::new();
        board.flags = Some((0xc6, 0x02));
        let error = step(&mut board, 1, 640, &FocusGuard::from(&cover()), &|| false).unwrap_err();
        assert!(error.to_string().contains("does not know yet"), "{error}");
        assert!(board.log.is_empty());
        assert!(read(&mut board, Some(1)).is_err());
    }

    #[test]
    fn possible_lower_limit_never_authorizes_an_automatic_step() {
        for pulses in [-640, 640] {
            let mut board = Board::new();
            board.flags = Some((0x42, 0x02));
            let start = board.positions;
            let err = step_from(
                &mut board,
                1,
                pulses,
                &FocusGuard::from(&cover()),
                &|| false,
                Some(start),
            )
            .unwrap_err();
            assert!(err.to_string().contains("lower limit"));
            assert!(board.log.is_empty());
        }
    }

    #[test]
    fn a_reading_reports_both_counters_and_whether_the_lift_moves() {
        let mut board = Board::new();
        board.positions = [0x4000_0000, 0x4000_0000 - 3200];
        board.target = board.positions[1];
        let reading = read(&mut board, Some(1)).unwrap();
        assert_eq!(reading.axes[1].pulses_from_sdk_default, -3200);
        assert!(reading.axes[1].stopped);
        assert_eq!(reading.configured_z_axis, Some(1));
        assert!(AxisReply::parse(&reply([1, 2], true)).is_some());
        let mut cut = reply([1, 2], false);
        cut[AXIS_REPLY - 1] ^= 1;
        assert!(AxisReply::parse(&cut).is_none());
        assert!(AxisReply::parse(&AXIS_REQUEST).is_none());
    }
}
