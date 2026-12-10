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
    lens_map::LensMap,
    mirror::{MirrorCall, MirrorList},
    sdk::{BoardStatus, ListState},
};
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

/// The records that take the mirrors from `from` through every point.
/// `from` is `None` for the first batch, which starts at the centre.
fn batch(
    map: &LensMap,
    speed_mm_s: f64,
    from: Option<(f64, f64)>,
    points: &[(f64, f64)],
) -> Result<Batch, String> {
    if !speed_mm_s.is_finite() || speed_mm_s <= 0.0 || points.is_empty() {
        return Err("Invalid G3 frame.".into());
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
    let start = from.unwrap_or(points[0]);
    let mut lap_open = false;
    for (index, &(x_mm, y_mm)) in points.iter().enumerate() {
        if !lap_open {
            records.extend(opening());
            lap_open = true;
        }
        let distance = (x_mm - at.0).hypot(y_mm - at.1);
        if !distance.is_finite() {
            return Err("Invalid G3 frame position.".into());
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
        if at == start && (from.is_some() || index > 0) {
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
        Err("The G3 must be ready and idle to frame.".into())
    }
}

/// Send one batch and wait for its mark. `false` is a batch that Stop ended.
fn run_batch(
    controller: &mut impl Controller,
    batch: &Batch,
    cancelled: &dyn Fn() -> bool,
) -> Result<bool, String> {
    controller.stop()?;
    let expected = idle(controller)?.mark_count.wrapping_add(1);
    let started = controller.elapsed();
    let timeout = batch.travel * 2 + Duration::from_secs(2);
    let late = |now: Duration| {
        (now - started >= timeout).then(|| "The G3 frame batch did not finish.".to_owned())
    };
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
        controller.send_list(transfer)?;
    }
    loop {
        if cancelled() {
            return Ok(false);
        }
        let reply = controller.status()?;
        if reply.list_state()? == ListState::Paused {
            return Err("The G3 paused during framing.".into());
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

/// Trace `list` until `cancelled`, then stop and send the mirrors back to the
/// centre. Every ending sends Stop, which also switches laser output off.
pub(super) fn preview(
    controller: &mut impl Controller,
    list: &MirrorList,
    map: &LensMap,
    cancelled: &dyn Fn() -> bool,
) -> Result<BoardStatus, String> {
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
    let speed = speed.ok_or("The G3 frame has no speed.")?;
    if points.len() < 2 {
        return Err("The G3 frame needs an outline.".into());
    }
    // Everything is encoded before anything is sent. The first batch comes
    // from the centre, every later one from the corner the last one ended on.
    let opening = batch(map, speed, None, &points)?;
    let laps = batch(map, speed, points.last().copied(), &points[1..])?;
    let park = Batch {
        records: vec![jump(map, 0.0, 0.0, 1, END_US)?, COMPLETION_MARK.to_vec()],
        travel: Duration::ZERO,
    };
    if cancelled() {
        return idle(controller)?.board();
    }
    idle(controller)?;
    let run = (|| {
        let mut next = &opening;
        while run_batch(controller, next, cancelled)? {
            next = &laps;
        }
        Ok::<_, String>(())
    })();
    let stopped = controller
        .stop()
        .and_then(|()| confirm_idle(controller).map(drop));
    // The mirrors stand wherever Stop found them.
    let parked = match &stopped {
        Ok(()) => {
            let parked = run_batch(controller, &park, &|| false).and_then(|done| {
                done.then_some(())
                    .ok_or_else(|| "The G3 did not return its mirrors to the centre.".to_owned())
            });
            let off = controller.stop().and_then(|()| confirm_idle(controller));
            match (parked, off) {
                (Ok(()), board) => board,
                (Err(error), _) => Err(error),
            }
        }
        Err(error) => Err(error.clone()),
    };
    match (run, parked) {
        (Ok(()), Ok(board)) => Ok(board),
        (Ok(()), Err(cleanup)) => Err(format!("G3 frame cleanup failed: {cleanup}")),
        (Err(error), Ok(_)) => Err(format!(
            "{error} The stop request was accepted and the G3 reported idle."
        )),
        (Err(error), Err(cleanup)) => Err(format!("{error} G3 frame cleanup failed: {cleanup}")),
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
                inputs: u32::MAX,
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
            unreachable!()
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
        let park = board.lists.last().unwrap();
        assert_eq!(park.len(), 2);
        assert_eq!(hex(&park[0]), centre);
    }

    #[test]
    fn a_batch_whose_mark_is_never_counted_is_an_error_and_ends_with_stop() {
        let map = made_up(9, 10.0);
        let mut board = Board::new();
        board.lose_marks = true;
        let error = preview(&mut board, &square(), &map, &|| false).unwrap_err();
        assert!(
            error.starts_with("The G3 frame batch did not finish."),
            "{error}"
        );
        assert_eq!(board.log.last().unwrap(), "stop");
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
}
