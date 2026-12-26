//! Trace a job's outline with the mirrors, over and over, until Stop.
//!
//! A frame is a list of jumps and nothing else: it holds no mark. Every lap
//! opens with the three records that opened each lap of the preview lists
//! recorded from the software that came with one Gweike G3 Ultra, and its
//! jumps are cut into short pieces as they were there, so that each piece
//! ends on a point the lens map places.
//!
//! The outline is sent a batch of laps at a time, each batch the way a job's
//! list is sent: output off, lists allowed, the list, and the mark the
//! controller counts at its end. After Stop the mirrors are sent back to the
//! centre of the field.
use super::{Controller, StatusReply, confirm_idle, list_transfers};
use crate::bsl::{
    cover::FocusGuard,
    lens_map::LensMap,
    mirror::{MirrorCall, MirrorList},
    sdk::{BoardStatus, ListState},
};
use std::sync::Mutex;
use std::time::Duration;

/// The laser-on delay, the source's pulse timing and a record of zeros, as
/// they opened every recorded preview list for both sources.
const OPENING: [&[u8]; 3] = [
    &[0x02, 0x08, 8, 0, 0, 0, 0, 0],
    &[
        0x02, 0x18, 30, 0, 1, 0, 0, 0, 0x06, 0x40, 0, 0, 0, 0, 0, 0, 0x03, 0xc0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0,
    ],
    &[
        0x02, 0x1a, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ],
];
const COMPLETION_MARK: [u8; 4] = [0x02, 0x05, 4, 0];
/// The longest piece of a jump. The recorded previews used a little less.
const PIECE_MM: f64 = 2.0;
/// Microseconds the mirrors settle at a corner, and at the end of a list.
const CORNER_US: u16 = 80;
const END_US: u16 = 100;
/// No transfer is sent while the controller has fewer free buffer blocks.
const LOW_BLOCKS: u8 = 32;
const TRANSFERS_PER_CHECK: usize = 8;

fn jump(
    map: &LensMap,
    x_mm: f64,
    y_mm: f64,
    travel_us: u16,
    settle_us: u16,
) -> Result<Vec<u8>, String> {
    let (x, y) = map
        .at(x_mm, y_mm)
        .ok_or("A frame position is outside the machine's lens map.")?;
    let mut record = vec![0x02, 0x41, 18, 0];
    record.extend(travel_us.to_be_bytes());
    record.extend(settle_us.to_be_bytes());
    record.extend(&x.to_be_bytes()[1..]);
    record.extend(&y.to_be_bytes()[1..]);
    record.extend([0; 4]);
    Ok(record)
}

/// One batch and the time its jumps take.
struct Batch {
    records: Vec<Vec<u8>>,
    travel: Duration,
}

impl Batch {
    /// Every batch follows a Stop, so each one asks for the pointer again.
    fn lit(mut self, pointer_light: bool) -> Self {
        if pointer_light {
            self.records.splice(0..0, super::records::opening(true));
        }
        self
    }
}

/// The records that take the mirrors from `from` through every point.
/// `from` is `None` for the first batch, which starts at the centre.
fn batch(
    map: &LensMap,
    speed_mm_s: f64,
    from: Option<(f64, f64)>,
    points: &[(f64, f64)],
) -> Result<Batch, String> {
    let start = from.or(points.first().copied());
    batch_closing_at(map, speed_mm_s, from, start, from.is_some(), points)
}

/// The same, with the point every lap closes on given. `first_closes` is
/// false when the way to the first point belongs to the first lap: the way
/// in from the centre, or the hop from one outline to the next.
fn batch_closing_at(
    map: &LensMap,
    speed_mm_s: f64,
    from: Option<(f64, f64)>,
    start: Option<(f64, f64)>,
    first_closes: bool,
    points: &[(f64, f64)],
) -> Result<Batch, String> {
    if !speed_mm_s.is_finite() || speed_mm_s <= 0.0 || points.is_empty() {
        return Err("Invalid frame.".into());
    }
    let opening = || OPENING.iter().map(|record| record.to_vec());
    let mut records: Vec<Vec<u8>> = Vec::new();
    let mut micros = 0u64;
    let mut at = from.unwrap_or((0.0, 0.0));
    if from.is_none() {
        // Wherever a job left the mirrors, a frame starts from the centre.
        records.extend(opening());
        records.push(jump(map, 0.0, 0.0, 1, END_US)?);
        micros += u64::from(END_US) + 1;
    }
    // The outline closes on its first point, where every lap starts. The way
    // in from the centre belongs to the first lap.
    let start = start.unwrap_or(points[0]);
    let mut lap_open = false;
    for (index, &(x_mm, y_mm)) in points.iter().enumerate() {
        if !lap_open {
            records.extend(opening());
            lap_open = true;
        }
        let distance = (x_mm - at.0).hypot(y_mm - at.1);
        if !distance.is_finite() {
            return Err("Invalid frame position.".into());
        }
        let pieces = (distance / PIECE_MM).ceil().max(1.0);
        let travel_us = (distance / pieces / speed_mm_s * 1e6).clamp(1.0, 65_535.0) as u16;
        let settle_us = if index + 1 == points.len() {
            END_US
        } else {
            CORNER_US
        };
        for piece in 1..=pieces as u32 {
            let part = f64::from(piece) / pieces;
            let last = part == 1.0;
            records.push(jump(
                map,
                if last {
                    x_mm
                } else {
                    at.0 + (x_mm - at.0) * part
                },
                if last {
                    y_mm
                } else {
                    at.1 + (y_mm - at.1) * part
                },
                travel_us,
                if last { settle_us } else { 0 },
            )?);
            micros += u64::from(travel_us);
        }
        micros += u64::from(settle_us);
        at = (x_mm, y_mm);
        if at == start && (first_closes || index > 0) {
            lap_open = false;
        }
    }
    records.push(COMPLETION_MARK.to_vec());
    Ok(Batch {
        records,
        travel: Duration::from_micros(micros),
    })
}

fn idle(controller: &mut impl Controller) -> Result<StatusReply, String> {
    let reply = controller.status()?;
    if reply.ready && reply.list_state()? == ListState::Idle {
        Ok(reply)
    } else {
        Err("The laser must be ready and idle to move the mirrors.".into())
    }
}

/// Send one batch and wait for its mark. `false` is a batch that Stop ended.
fn run_batch(
    controller: &mut impl Controller,
    batch: &Batch,
    cancelled: &dyn Fn() -> bool,
    centering: bool,
) -> Result<bool, String> {
    controller.stop()?;
    let expected = idle(controller)?.mark_count.wrapping_add(1);
    let started = controller.elapsed();
    let timeout = if centering {
        Duration::from_secs(1)
    } else {
        batch.travel * 2 + Duration::from_secs(2)
    };
    let late = |now: Duration| {
        (now - started >= timeout).then(|| {
            if centering {
                "The laser did not finish centering the mirrors.".to_owned()
            } else {
                "The frame batch did not finish.".to_owned()
            }
        })
    };
    if cancelled() {
        return Ok(false);
    }
    controller.allow_run()?;
    for (sent, transfer) in list_transfers(&batch.records).iter().enumerate() {
        if cancelled() {
            return Ok(false);
        }
        while sent % TRANSFERS_PER_CHECK == 0 && controller.status()?.free_4k_blocks < LOW_BLOCKS {
            if cancelled() {
                return Ok(false);
            }
            if let Some(error) = late(controller.elapsed()) {
                return Err(error);
            }
            controller.pause(Duration::from_millis(5));
        }
        if cancelled() {
            return Ok(false);
        }
        controller.send_list(transfer)?;
    }
    loop {
        if cancelled() {
            return Ok(false);
        }
        let reply = controller.status()?;
        if reply.list_state()? == ListState::Paused {
            return Err(if centering {
                "The laser paused while centering the mirrors."
            } else {
                "The laser paused during framing."
            }
            .into());
        }
        if reply.ready && reply.mark_count == expected {
            return Ok(true);
        }
        if let Some(error) = late(controller.elapsed()) {
            return Err(error);
        }
        controller.pause(Duration::from_millis(3));
    }
}

fn center_batch(map: &LensMap) -> Result<Batch, String> {
    Ok(Batch {
        records: vec![jump(map, 0.0, 0.0, 1, END_US)?, COMPLETION_MARK.to_vec()],
        travel: Duration::ZERO,
    })
}

fn park_mirrors(
    controller: &mut impl Controller,
    park: &Batch,
    cancelled: &dyn Fn() -> bool,
) -> Result<BoardStatus, String> {
    let result = run_batch(controller, park, cancelled, true);
    let off = controller
        .stop()
        .and_then(|()| confirm_idle(controller))
        .map_err(|error| format!("Stop unconfirmed after mirror centering: {error}"))?;
    if !result? || cancelled() {
        return Err("Mirror centering interrupted.".into());
    }
    Ok(off)
}

/// An explicit request from an idle session. Never restart the list executor
/// from the emergency stop handler or replay a partially sent job.
pub(super) fn center(
    controller: &mut impl Controller,
    map: &LensMap,
    guard: &FocusGuard,
    cancelled: &dyn Fn() -> bool,
) -> Result<BoardStatus, String> {
    let park = center_batch(map)?;
    if controller.fingerprint()? != guard.controller_fingerprint() {
        return Err("The controller changed before mirror centering.".into());
    }
    idle(controller)?;
    if cancelled() {
        return Err("Mirror centering interrupted.".into());
    }
    park_mirrors(controller, &park, cancelled)
}

/// The speed and the positions of an outline's list.
fn staged(list: &MirrorList) -> Result<(f64, Vec<(f64, f64)>), String> {
    let mut speed = None;
    let mut points = Vec::new();
    list.stage(|call| {
        match call {
            MirrorCall::SetJumpSpeed { mm_per_second } => speed = Some(mm_per_second),
            MirrorCall::JumpAbsolute { x_mm, y_mm } => points.push((x_mm, y_mm)),
            _ => {}
        }
        Ok(())
    })?;
    let speed = speed.ok_or("The frame has no speed.")?;
    if points.len() < 2 {
        return Err("The frame needs an outline.".into());
    }
    Ok((speed, points))
}

/// The outline a running frame traces, which can be replaced while it runs.
///
/// A replacement is encoded in full before it is offered to the frame, so a
/// position the lens map cannot place is refused here and the frame keeps
/// the outline it has. The frame takes a replacement between two batches.
pub struct LiveOutline(Mutex<Live>);

struct Live {
    speed: f64,
    /// The outline the frame traces, or will once it takes `next`.
    points: Vec<(f64, f64)>,
    /// Where the mirrors stand between two batches.
    at: (f64, f64),
    next: Option<Swap>,
    over: bool,
}

/// The way from one outline onto the next, and the next one's laps.
struct Swap {
    onto: Batch,
    laps: Batch,
    at: (f64, f64),
}

impl LiveOutline {
    /// For a frame that is about to trace `list`.
    pub fn new(list: &MirrorList) -> Result<Self, String> {
        let (speed, points) = staged(list)?;
        let at = points[points.len() - 1];
        Ok(Self(Mutex::new(Live {
            speed,
            points,
            at,
            next: None,
            over: false,
        })))
    }

    fn live(&self) -> std::sync::MutexGuard<'_, Live> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Have the frame trace `list` from its next batch on. `false` when that
    /// is the outline it already traces. An error leaves the frame as it is.
    pub fn replace(&self, list: &MirrorList, map: &LensMap) -> Result<bool, String> {
        let (speed, points) = staged(list)?;
        let mut live = self.live();
        if live.over {
            return Err("Framing has stopped.".into());
        }
        if live.points == points && live.speed == speed {
            return Ok(false);
        }
        let first = points[0];
        let last = points[points.len() - 1];
        let light = list.pointer_light();
        let onto = batch_closing_at(map, speed, Some(live.at), Some(first), false, &points)?;
        let laps = batch(map, speed, Some(last), &points[1..])?;
        live.points = points;
        live.speed = speed;
        live.next = Some(Swap {
            onto: onto.lit(light),
            laps: laps.lit(light),
            at: last,
        });
        Ok(true)
    }

    fn take(&self) -> Option<Swap> {
        let mut live = self.live();
        let swap = live.next.take()?;
        live.at = swap.at;
        Some(swap)
    }

    fn end(&self) {
        let mut live = self.live();
        live.over = true;
        live.next = None;
    }
}

/// Trace `list` until `cancelled`, then stop and send the mirrors back to the
/// centre. Every ending sends Stop, which also switches laser output off.
pub(super) fn preview(
    controller: &mut impl Controller,
    list: &MirrorList,
    map: &LensMap,
    cancelled: &dyn Fn() -> bool,
) -> Result<BoardStatus, String> {
    preview_live(controller, list, map, cancelled, None)
}

/// The same, taking each outline that replaces `live` between two batches.
pub(super) fn preview_live(
    controller: &mut impl Controller,
    list: &MirrorList,
    map: &LensMap,
    cancelled: &dyn Fn() -> bool,
    live: Option<&LiveOutline>,
) -> Result<BoardStatus, String> {
    // However the frame ends, nothing replaces its outline afterwards.
    struct End<'a>(Option<&'a LiveOutline>);
    impl Drop for End<'_> {
        fn drop(&mut self) {
            if let Some(live) = self.0 {
                live.end();
            }
        }
    }
    let _end = End(live);
    let (speed, points) = staged(list)?;
    // Everything is encoded before anything is sent. The first batch comes
    // from the centre, every later one from the corner the last one ended on.
    let light = list.pointer_light();
    let opening = batch(map, speed, None, &points)?.lit(light);
    let mut laps = batch(map, speed, points.last().copied(), &points[1..])?.lit(light);
    let park = center_batch(map)?;
    if cancelled() {
        return idle(controller)?.board();
    }
    idle(controller)?;
    let run = (|| {
        // The batch sent once before the laps: the way in from the centre,
        // then the way onto each outline that replaces the one traced.
        let mut once = Some(opening);
        loop {
            if once.is_none()
                && let Some(swap) = live.and_then(LiveOutline::take)
            {
                once = Some(swap.onto);
                laps = swap.laps;
            }
            let next = once.take();
            if !run_batch(controller, next.as_ref().unwrap_or(&laps), cancelled, false)? {
                return Ok::<_, String>(());
            }
        }
    })();
    let stopped = controller.stop().and_then(|()| confirm_idle(controller));
    match (run, stopped) {
        // The mirrors stand wherever Stop found them along the outline.
        (Ok(()), Ok(_)) => park_mirrors(controller, &park, &|| false)
            .map_err(|cleanup| format!("Frame cleanup failed: {cleanup}")),
        (Ok(()), Err(cleanup)) => Err(format!("Frame cleanup failed: {cleanup}")),
        (Err(error), Ok(_)) => Err(format!(
            "{error} The stop request was accepted and the laser reported idle."
        )),
        (Err(error), Err(cleanup)) => Err(format!("{error} Frame cleanup failed: {cleanup}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::lens_map::tests::made_up;
    use beambench_common::Point2D;
    use std::{cell::Cell, rc::Rc};

    /// A controller that runs the jumps it is sent and counts their marks.
    struct Board {
        now: Duration,
        inputs: u32,
        run_allowed: bool,
        busy_until: Duration,
        marks: Vec<Duration>,
        mark_count: u8,
        log: Vec<String>,
        lists: Vec<Vec<Vec<u8>>>,
        lose_marks: bool,
        /// How many lists were allowed to run.
        runs: Rc<Cell<usize>>,
    }

    impl Board {
        fn new() -> Self {
            Self {
                now: Duration::ZERO,
                inputs: u32::MAX,
                run_allowed: false,
                busy_until: Duration::ZERO,
                marks: Vec::new(),
                mark_count: 250,
                log: Vec::new(),
                lists: Vec::new(),
                lose_marks: false,
                runs: Rc::default(),
            }
        }
    }

    impl Controller for Board {
        fn status(&mut self) -> Result<StatusReply, String> {
            self.now += Duration::from_millis(1);
            let now = self.now;
            let counted = self.marks.iter().filter(|at| **at <= now).count();
            self.marks.retain(|at| *at > now);
            self.mark_count = self.mark_count.wrapping_add(counted as u8);
            let busy = self.busy_until > now;
            Ok(StatusReply {
                ready: !busy,
                activity: match (busy, self.run_allowed) {
                    (true, _) => 4,
                    (false, true) => 3,
                    (false, false) => 1,
                },
                free_4k_blocks: 255,
                inputs: self.inputs,
                outputs: 1,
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
            self.runs.set(self.runs.get() + 1);
            self.lists.push(Vec::new());
            Ok(())
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            assert!(self.run_allowed, "a list was sent before lists may run");
            let mut body = &transfer[6..transfer.len() - 2];
            let mut end = self.busy_until.max(self.now);
            while body.len() >= 4 && body[..2] != [0, 0] {
                let size = usize::from(u16::from_le_bytes([body[2], body[3]]));
                let word = |at: usize| u64::from(u16::from_be_bytes([body[at], body[at + 1]]));
                match body[..2] {
                    [0x02, 0x41] => end += Duration::from_micros(word(4) + word(6)),
                    [0x02, 0x05] if !self.lose_marks => self.marks.push(end),
                    [0x02, 0x45] => panic!("a frame must not hold a mark"),
                    _ => {}
                }
                self.lists.last_mut().unwrap().push(body[..size].to_vec());
                body = &body[size..];
            }
            self.busy_until = end;
            Ok(())
        }
        fn write_outputs(&mut self, _value: u32, _mask: u32) -> Result<(), String> {
            panic!("a frame must not change an output");
        }
        fn fingerprint(&mut self) -> Result<String, String> {
            Ok("a".repeat(64))
        }
        fn elapsed(&self) -> Duration {
            self.now
        }
        fn pause(&mut self, time: Duration) {
            self.now += time;
        }
    }

    fn square() -> MirrorList {
        let corner = |x, y| Point2D::new(x, y);
        MirrorList::preview_outline(
            100.0,
            100.0,
            &[
                corner(-10.0, -10.0),
                corner(10.0, -10.0),
                corner(10.0, 10.0),
                corner(-10.0, 10.0),
                corner(-10.0, -10.0),
            ],
        )
        .unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn focus_guard() -> FocusGuard {
        FocusGuard::standalone(&"a".repeat(64)).unwrap()
    }

    #[test]
    fn centering_sends_only_the_frame_park_and_confirms_idle() {
        let mut board = Board::new();
        board.mark_count = u8::MAX;
        let status = center(&mut board, &made_up(9, 10.), &focus_guard(), &|| false).unwrap();
        assert_eq!(status.list_state, Some(ListState::Idle));
        assert_eq!(board.log, ["stop", "run", "stop"]);
        assert_eq!(board.lists.len(), 1);
        assert_eq!(board.lists[0].len(), 2);
        assert_eq!(
            hex(&board.lists[0][0]),
            "024112000001006400800000800000000000"
        );
        assert_eq!(board.lists[0][1], COMPLETION_MARK);
        assert_eq!(board.mark_count, 0);
    }

    #[test]
    fn centering_with_open_cover_is_the_same_park_without_output_changes() {
        let mut open = Board::new();
        open.inputs &= !(1 << 7);
        let watch = FocusGuard::standalone(&"a".repeat(64)).unwrap();
        let mut closed = Board::new();
        let map = made_up(9, 10.);
        center(&mut closed, &map, &focus_guard(), &|| false).unwrap();
        center(&mut open, &map, &watch, &|| false).unwrap();
        assert_eq!(open.lists, closed.lists);
        assert_eq!(open.log, ["stop", "run", "stop"]);
    }

    #[test]
    fn centering_refuses_a_busy_board_wrong_controller_or_prior_stop() {
        let mut board = Board::new();
        let map = made_up(9, 10.);
        let wrong = FocusGuard::standalone(&"b".repeat(64)).unwrap();
        assert!(center(&mut board, &map, &wrong, &|| false).is_err());
        assert!(center(&mut board, &map, &focus_guard(), &|| true).is_err());
        board.busy_until = Duration::from_secs(1);
        assert!(center(&mut board, &map, &focus_guard(), &|| false).is_err());
        assert!(board.log.is_empty());
    }

    #[test]
    fn another_stop_interrupts_centering_without_retrying() {
        let mut board = Board::new();
        let runs = board.runs.clone();
        let result = center(&mut board, &made_up(9, 10.), &focus_guard(), &|| {
            runs.get() > 0
        });
        assert!(result.unwrap_err().contains("interrupted"));
        assert!(board.lists[0].is_empty());
        assert_eq!(board.log, ["stop", "run", "stop"]);
    }

    #[test]
    fn centering_requires_a_completion_acknowledgement() {
        let mut board = Board::new();
        board.lose_marks = true;
        assert!(center(&mut board, &made_up(9, 10.), &focus_guard(), &|| false).is_err());
        assert_eq!(board.log, ["stop", "run", "stop"]);
    }

    #[test]
    fn a_frame_runs_in_batches_until_stop_and_then_returns_to_the_centre() {
        let map = made_up(9, 10.0);
        let mut board = Board::new();
        // Stop once the third batch has been started.
        let runs = board.runs.clone();
        let result = preview(&mut board, &square(), &map, &|| runs.get() >= 3);
        let idle = result.unwrap();
        assert!(idle.cache_ready);
        // Output off ahead of every batch: two whole ones and a third that
        // Stop ended. Output off, the return to the centre, output off.
        assert_eq!(
            board.log,
            [
                "stop", "run", "stop", "run", "stop", "run", "stop", "stop", "run", "stop"
            ]
        );
        let opening = [
            "0208080000000000",
            "02181e0001000000064000000000000003c0000000000000000000000000",
            "021a140000000000000000000000000000000000",
        ];
        let centre = "024112000001006400800000800000000000";
        let is_opening = |records: &[Vec<u8>]| records.iter().map(|record| hex(record)).eq(opening);
        // As recorded: the opening records, the centre of the field (32768 on
        // both axes of the made-up lens), and the opening records again.
        let first = &board.lists[0];
        assert!(is_opening(&first[..3]));
        assert_eq!(hex(&first[3]), centre);
        assert!(is_opening(&first[4..7]));
        // The way in is 14.1 mm in eight pieces, a lap forty pieces of 2 mm.
        // Every lap but the first, which the way in opened, has its opening.
        assert_eq!(first.len(), 3 + 1 + 3 + 8 + 40 + 37 * (3 + 40) + 1);
        assert_eq!(first.last().unwrap(), &COMPLETION_MARK);
        for record in first.iter().filter(|record| record[..2] == [0x02, 0x41]) {
            // No piece takes longer than 2 mm at 3000 mm/s.
            assert!(u16::from_be_bytes([record[4], record[5]]) <= 667);
        }
        // A later batch starts on the corner the last one ended on. A side
        // is ten pieces of 666 microseconds; the last one settles at the
        // corner, and the last of the batch a little longer.
        let second = &board.lists[1];
        assert_eq!(second.len(), 38 * (3 + 40) + 1);
        assert!(is_opening(&second[..3]));
        assert_eq!(second[3][4..8], [0x02, 0x9a, 0, 0]);
        assert_eq!(second[12][4..8], [0x02, 0x9a, 0, 80]);
        assert!(is_opening(&second[43..46]));
        assert_eq!(second[second.len() - 2][4..8], [0x02, 0x9a, 0, 100]);
        // The return to the centre holds one jump and its mark.
        assert_eq!(board.lists.len(), 4);
        let park = board.lists.last().unwrap();
        assert_eq!(park.len(), 2);
        assert_eq!(hex(&park[0]), centre);
        assert_eq!(park[1], COMPLETION_MARK);
    }

    #[test]
    fn a_batch_whose_mark_is_never_counted_is_an_error_and_ends_with_stop() {
        let map = made_up(9, 10.0);
        let mut board = Board::new();
        board.lose_marks = true;
        let error = preview(&mut board, &square(), &map, &|| false).unwrap_err();
        assert!(
            error.starts_with("The frame batch did not finish."),
            "{error}"
        );
        assert_eq!(board.log.last().unwrap(), "stop");
        // A controller fault during framing stops without trying to park.
        assert_eq!(board.lists.len(), 1);
    }

    #[test]
    fn a_frame_outside_the_lens_map_is_refused_before_anything_is_sent() {
        // A lens map of 20 mm cannot place a corner at 10.5 mm.
        let map = made_up(3, 10.0);
        let corner = |x, y| Point2D::new(x, y);
        let wide = MirrorList::preview_outline(
            100.0,
            100.0,
            &[
                corner(-10.5, -10.0),
                corner(10.5, -10.0),
                corner(10.5, 10.0),
                corner(-10.5, 10.0),
                corner(-10.5, -10.0),
            ],
        )
        .unwrap();
        let mut board = Board::new();
        assert!(preview(&mut board, &wide, &map, &|| false).is_err());
        assert!(board.log.is_empty());
        // Stop before the start sends nothing either.
        assert!(preview(&mut board, &square(), &made_up(9, 10.0), &|| true).is_ok());
        assert!(board.log.is_empty());
    }

    fn square_at(x: f64, y: f64, half: f64) -> MirrorList {
        let corner = |dx: f64, dy: f64| Point2D::new(x + dx * half, y + dy * half);
        MirrorList::preview_outline(
            100.0,
            100.0,
            &[
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
                corner(-1.0, -1.0),
            ],
        )
        .unwrap()
    }

    /// The positions a list's jumps end on, in lens units.
    fn jumps(list: &[Vec<u8>]) -> Vec<[u8; 6]> {
        list.iter()
            .filter(|record| record[..2] == [0x02, 0x41])
            .map(|record| record[8..14].try_into().unwrap())
            .collect()
    }

    #[test]
    fn a_frame_whose_outline_is_never_replaced_sends_what_it_always_sent() {
        let map = made_up(9, 10.0);
        let mut plain = Board::new();
        let runs = plain.runs.clone();
        preview(&mut plain, &square(), &map, &|| runs.get() >= 4).unwrap();
        let mut live = Board::new();
        let runs = live.runs.clone();
        let outline = LiveOutline::new(&square()).unwrap();
        preview_live(
            &mut live,
            &square(),
            &map,
            &|| runs.get() >= 4,
            Some(&outline),
        )
        .unwrap();
        assert_eq!(plain.lists, live.lists);
        assert_eq!(plain.log, live.log);
    }

    #[test]
    fn a_laser_that_is_not_a_gweike_g3_lights_its_pointer_for_every_batch() {
        let map = made_up(9, 10.0);
        let mut plain = Board::new();
        let runs = plain.runs.clone();
        preview(&mut plain, &square(), &map, &|| runs.get() >= 4).unwrap();
        let mut lit = Board::new();
        let runs = lit.runs.clone();
        let list = square().with_pointer_light(true);
        let outline = LiveOutline::new(&list).unwrap();
        let moved = square_at(5.0, 0.0, 10.0).with_pointer_light(true);
        let asked = Cell::new(false);
        preview_live(
            &mut lit,
            &list,
            &map,
            &|| {
                if runs.get() == 3 && !asked.replace(true) {
                    assert!(outline.replace(&moved, &map).unwrap());
                }
                runs.get() >= 6
            },
            Some(&outline),
        )
        .unwrap();
        // The batch that Stop cut short sent nothing, and the last list only
        // takes the mirrors back to the centre.
        lit.lists.retain(|list| !list.is_empty());
        let (_, traced) = lit.lists.split_last().unwrap();
        assert!(traced.len() > 4);
        for list in traced {
            assert_eq!(
                list[..3].iter().map(|r| hex(r)).collect::<Vec<_>>(),
                [
                    "021206000100",
                    "02210c00ffffffff00000000",
                    "021b0c000000000000000000",
                ]
            );
        }
        // Otherwise the frame is the one every galvo laser gets.
        assert_eq!(traced[0][3..], plain.lists[0]);
        assert_eq!(traced[1][3..], plain.lists[1]);
        assert!(plain.lists.iter().flatten().all(|r| r[..2] != [0x02, 0x12]));
    }

    #[test]
    fn a_replaced_outline_is_traced_from_the_next_batch_on() {
        let map = made_up(9, 10.0);
        let mut board = Board::new();
        let runs = board.runs.clone();
        let outline = LiveOutline::new(&square()).unwrap();
        let moved = square_at(5.0, 0.0, 10.0);
        let asked = Cell::new(false);
        let result = preview_live(
            &mut board,
            &square(),
            &map,
            &|| {
                // Moved while the second batch runs.
                if runs.get() == 2 && !asked.replace(true) {
                    assert!(outline.replace(&moved, &map).unwrap());
                }
                runs.get() >= 6
            },
            Some(&outline),
        );
        result.unwrap();
        let old = jumps(&board.lists[1]);
        let onto = jumps(&board.lists[2]);
        let laps = jumps(&board.lists[3]);
        let corner = |x: f64, y: f64| {
            let (x, y) = map.at(x, y).unwrap();
            let mut end = x.to_be_bytes()[1..].to_vec();
            end.extend(&y.to_be_bytes()[1..]);
            <[u8; 6]>::try_from(end).unwrap()
        };
        // The second batch is still the first outline, ending on its corner.
        assert_eq!(*old.last().unwrap(), corner(-10.0, -10.0));
        // The third goes from there onto the moved outline: 5 mm in three
        // pieces, then laps that close on the moved corner.
        assert_eq!(onto[2], corner(-5.0, -10.0));
        assert_eq!(*onto.last().unwrap(), corner(-5.0, -10.0));
        assert!(!onto.contains(&corner(-10.0, 10.0)));
        // The way onto it belongs to the first lap, as the way in from the
        // centre does: one opening for both.
        let third = &board.lists[2];
        assert_eq!(
            third[..3].iter().filter(|r| r[..2] == [0x02, 0x08]).count(),
            1
        );
        assert_eq!(third[3][..2], [0x02, 0x41]);
        assert_eq!(third[3 + 3 + 40][..2], [0x02, 0x08]);
        // From the fourth on, only the moved outline, from its own corner.
        assert_eq!(laps[9], corner(15.0, -10.0));
        assert_eq!(*laps.last().unwrap(), corner(-5.0, -10.0));
        assert_eq!(board.lists[3], board.lists[4]);
    }

    #[test]
    fn an_outline_that_cannot_replace_the_traced_one_leaves_it_alone() {
        let map = made_up(9, 10.0);
        let outline = LiveOutline::new(&square()).unwrap();
        // The one it already traces.
        assert!(!outline.replace(&square(), &map).unwrap());
        // Inside the field, outside the lens map.
        let outside = square_at(40.0, 0.0, 9.0);
        assert!(
            outline
                .replace(&outside, &map)
                .unwrap_err()
                .contains("lens map")
        );
        assert!(outline.take().is_none());
        let mut board = Board::new();
        let runs = board.runs.clone();
        preview_live(
            &mut board,
            &square(),
            &map,
            &|| runs.get() >= 3,
            Some(&outline),
        )
        .unwrap();
        let mut plain = Board::new();
        let runs = plain.runs.clone();
        preview(&mut plain, &square(), &map, &|| runs.get() >= 3).unwrap();
        assert_eq!(board.lists, plain.lists);
        // Once the frame has stopped nothing replaces its outline.
        assert!(outline.replace(&square_at(5.0, 0.0, 10.0), &map).is_err());
    }

    #[test]
    fn the_newest_of_two_replacements_starts_where_the_mirrors_are() {
        let map = made_up(9, 10.0);
        let outline = LiveOutline::new(&square()).unwrap();
        assert!(outline.replace(&square_at(5.0, 0.0, 10.0), &map).unwrap());
        assert!(outline.replace(&square_at(0.0, 5.0, 10.0), &map).unwrap());
        let swap = outline.take().unwrap();
        // From the first outline's corner, not from the one never traced.
        let first = swap
            .onto
            .records
            .iter()
            .find(|r| r[..2] == [0x02, 0x41])
            .unwrap();
        let (x, y) = map.at(-10.0, -10.0 + 5.0 / 3.0).unwrap();
        assert_eq!(first[8..11], x.to_be_bytes()[1..]);
        assert_eq!(first[11..14], y.to_be_bytes()[1..]);
        assert_eq!(swap.at, (-10.0, -5.0));
        assert!(outline.take().is_none());
    }
}
