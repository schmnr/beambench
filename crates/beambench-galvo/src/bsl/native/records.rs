//! Turn a prepared marking list into the controller's own list records.
//!
//! MOPA pen order and width transitions follow GLASER USB records from
//! a Gweike G3 Ultra. Oscillator shutdown remains a separately confirmed list.
//!
//! A record is a two-byte kind, a two-byte length and its values. Positions
//! are controller coordinates from the machine's lens map. Times are whole
//! microseconds.
use crate::bsl::{
    lens_map::LensMap,
    mark_list::ListCall,
    pulses::{MAX_PULSE_US, MIN_PULSE_US, MopaPowerCurve},
    source::BslSourceOutput,
    staging::BslDelayMode,
};

/// The library sends a mark longer than this as several records, each with
/// its own corrected end point. Seen at 100, 200 and 400 mm/s on 20 mm.
const MARK_PIECE_MM: f64 = 2.0;
/// The time of one move is two bytes of microseconds.
const MAX_MOVE_US: f64 = 65_535.0;
const JUMP: [u8; 2] = [0x02, 0x41];
const MARK: [u8; 2] = [0x02, 0x45];

/// What a marking list needs besides its calls.
pub(super) struct ListSetup<'a> {
    pub map: &'a LensMap,
    /// The saved controller mode of the source: 3 is the MOPA fiber, 0 the diode.
    pub mode: u32,
    pub curve: MopaPowerCurve,
    pub delay: BslDelayMode,
    /// Switch the fiber's oscillator on at the start, this long before the
    /// first record that follows.
    pub oscillator_start_us: Option<u16>,
    /// Set for a laser that is not a Gweike G3: its lists open by switching
    /// the source on, this long before the first record that follows. The
    /// lists recorded from a Gweike G3 start without that opening.
    pub source_start_us: Option<u16>,
    /// The output line that picks the source, where there are two.
    pub output: BslSourceOutput,
}

/// Switches the source off. Sent as a list of its own, with the mark that
/// confirms it ran.
pub(super) fn oscillator_off() -> Vec<Vec<u8>> {
    vec![MO_OFF.to_vec(), completion_mark()]
}

const MO_OFF: [u8; 8] = [0x02, 0x10, 8, 0, 0, 0, 0, 0];

fn oscillator_on(start_us: u16) -> Vec<u8> {
    let [high, low] = start_us.to_be_bytes();
    vec![0x02, 0x10, 8, 0, 1, 0, high, low]
}

/// How the lists of a laser that is not a Gweike G3 open, before the source
/// is switched on: the red pointer on or off, every output line released and
/// a record of zeros.
pub(super) fn opening(pointer: bool) -> [Vec<u8>; 3] {
    let mut clear = vec![0x02, 0x1b, 12, 0];
    clear.resize(12, 0);
    [
        vec![0x02, 0x12, 6, 0, u8::from(pointer), 0],
        vec![0x02, 0x21, 12, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
        clear,
    ]
}

/// The output line that picks the source, set inside a list.
fn pick_source(output: BslSourceOutput) -> Vec<u8> {
    let mut record = vec![0x02, 0x28, 12, 0];
    record.extend(output.mask.to_le_bytes());
    record.extend(output.value.to_le_bytes());
    record
}

fn auxiliary() -> Vec<u8> {
    let mut record = vec![0x02, 0x1a, 20, 0];
    record.resize(20, 0);
    record
}

/// A fiber source is given this long to come on before the first move of a
/// list that opened by switching it on.
pub const WARM_UP_US: u32 = 100_000;

struct FiberPen {
    rate: Vec<u8>,
    width_ns: u16,
    power: Option<Vec<u8>>,
}

/// The controller counts each of these it runs. The count is how the end of
/// a list is confirmed.
pub(super) const COMPLETION_MARK: [u8; 4] = [0x02, 0x05, 4, 0];
fn completion_mark() -> Vec<u8> {
    COMPLETION_MARK.to_vec()
}

/// Mode 3 carries the repetition period separately from the empty PWM record.
fn fiber_repetition_rate(period_us: f64) -> Result<Vec<u8>, String> {
    if !(MIN_PULSE_US..=MAX_PULSE_US).contains(&period_us) {
        return Err("Invalid source pulse timing.".into());
    }
    let ticks = beambench_core::galvo::bsl_fiber_period_ticks(1000.0 / period_us);
    // Both the 16-bit and 24-bit fields fit throughout the supported range.
    let short = u16::try_from(ticks).map_err(|_| "Invalid fiber repetition period.")?;
    let mut record = vec![0x02, 0x13, 12, 0];
    record.extend(short.to_be_bytes());
    record.extend(&ticks.to_be_bytes()[1..]);
    record.extend([0; 3]);
    Ok(record)
}

fn two_bytes(value: i64, what: &str) -> Result<[u8; 2], String> {
    u16::try_from(value)
        .map(u16::to_be_bytes)
        .map_err(|_| format!("The laser cannot take this {what}."))
}

#[derive(Clone, Copy)]
struct Move {
    kind: [u8; 2],
    microseconds: u16,
    x_mm: f64,
    y_mm: f64,
}

struct Encoder<'a, F> {
    setup: &'a ListSetup<'a>,
    emit: F,
    position: (f64, f64),
    positioned: bool,
    jump_speed: Option<f64>,
    mark_speed: Option<f64>,
    laser_off_us: [u8; 2],
    polygon_us: [u8; 2],
    /// The library holds a jump back until it knows what follows it.
    held_jump: Option<Move>,
    /// Only the planned endpoint waits for the next call to determine
    /// whether it gets a polygon delay or the laser-off delay.
    held_mark: Option<(Move, bool)>,
    pending_pen: Option<FiberPen>,
    // Never assume the controller retained a width across independent lists.
    active_width_ns: Option<u16>,
    /// The source was switched on and still needs its time to come on.
    warm_up: bool,
}

impl<F: FnMut(Vec<u8>) -> Result<(), String>> Encoder<'_, F> {
    fn push_move(&mut self, step: Move, delay: [u8; 2]) -> Result<(), String> {
        if std::mem::take(&mut self.warm_up) {
            (self.emit)(super::wait_record(WARM_UP_US).to_vec())?;
        }
        let (x, y) = self
            .setup
            .map
            .at(step.x_mm, step.y_mm)
            .ok_or("A list position is outside the machine's lens map.")?;
        let mut record = vec![step.kind[0], step.kind[1], 18, 0];
        record.extend(step.microseconds.to_be_bytes());
        record.extend(delay);
        record.extend(&x.to_be_bytes()[1..]);
        record.extend(&y.to_be_bytes()[1..]);
        record.extend([0; 4]);
        (self.emit)(record)?;
        Ok(())
    }

    fn release_mark(&mut self, ends_stroke: bool) -> Result<(), String> {
        match self.held_mark.take() {
            Some((mark, _)) if ends_stroke => self.push_move(mark, self.laser_off_us),
            Some((mark, true)) => self.push_move(mark, [0, 0]),
            Some((mark, false)) => self.push_move(mark, self.polygon_us),
            None => Ok(()),
        }
    }

    fn release_jump(&mut self) -> Result<(), String> {
        match self.held_jump.take() {
            // The fixed jump delay of the supported delay mode is zero.
            Some(jump) => self.push_move(jump, [0, 0]),
            None => Ok(()),
        }
    }

    // The planner supplies pulses and power before the laser-on delay. GLASER
    // puts the delay first, followed by the complete pen before any movement.
    fn flush_pen(&mut self) -> Result<(), String> {
        let Some(pen) = self.pending_pen.take() else {
            return Ok(());
        };
        (self.emit)(pen.rate)?;
        if let Some(power) = pen.power {
            (self.emit)(power)?;
        }
        let mut pwm = vec![0x02, 0x18, 30, 0];
        pwm.resize(30, 0);
        (self.emit)(pwm)?;
        (self.emit)(auxiliary())?;
        // Only the MOPA fiber has a pulse width to set.
        if self.setup.mode == 3 && self.active_width_ns != Some(pen.width_ns) {
            let start_us = self
                .setup
                .oscillator_start_us
                .ok_or("Missing MOPA startup timing.")?;
            (self.emit)(MO_OFF.to_vec())?;
            let mut width = vec![0x02, 0x16, 8, 0, 0xa5, 0x01];
            width.extend(pen.width_ns.to_be_bytes());
            (self.emit)(width)?;
            (self.emit)(oscillator_on(start_us))?;
            self.active_width_ns = Some(pen.width_ns);
        }
        Ok(())
    }

    fn call(&mut self, call: &ListCall) -> Result<(), String> {
        if !matches!(
            call,
            ListCall::NSetLaserPower { .. }
                | ListCall::NSetLaserDelays { .. }
                | ListCall::NSetJumpSpeed { .. }
                | ListCall::NSetMarkSpeed { .. }
                | ListCall::NSetScannerDelays { .. }
        ) {
            self.flush_pen()?;
        }
        match *call {
            ListCall::NSetStartList { .. } | ListCall::NSetEndOfList => {
                return Err("Unexpected marking list boundary.".into());
            }
            ListCall::NSetLaserPulses {
                period_us,
                pulse_length_us,
                mopa_width_ns,
            } => {
                // The planner emits the next layer's settings before its jump.
                // Finish the preceding stroke with its own settings and delay.
                self.release_mark(true)?;
                let opened = self.setup.source_start_us.is_some();
                if self.setup.mode == 3 || (opened && self.setup.mode != 0) {
                    self.pending_pen = Some(FiberPen {
                        rate: fiber_repetition_rate(period_us)?,
                        width_ns: mopa_width_ns,
                        power: None,
                    });
                    return Ok(());
                }
                let mut pulses = vec![0x02, 0x18, 30, 0];
                if self.setup.mode != 0 {
                    (self.emit)(fiber_repetition_rate(period_us)?)?;
                    pulses.resize(30, 0);
                } else {
                    use crate::bsl::pulses::{sdk_high_ticks, sdk_period_ticks};
                    let period = sdk_period_ticks(period_us);
                    let high = sdk_high_ticks(pulse_length_us);
                    if high == 0 || high > period || pulse_length_us > period_us {
                        return Err("Invalid source pulse timing.".into());
                    }
                    pulses.extend([1, 0, 0, 0]);
                    pulses.extend(two_bytes(period.into(), "pulse timing")?);
                    pulses.extend([0; 6]);
                    pulses.extend(two_bytes(high.into(), "pulse timing")?);
                    pulses.resize(30, 0);
                }
                (self.emit)(pulses)?;
                if opened {
                    (self.emit)(auxiliary())?;
                }
            }
            ListCall::NSetLaserPower { percent } => {
                self.release_mark(true)?;
                if percent > 100 {
                    return Err("Invalid laser power.".into());
                }
                let mut power = vec![0x02, 0x14, 10, 0];
                if self.setup.mode == 3 {
                    power.extend([self.setup.curve.level(percent), 0]);
                } else {
                    power.extend((u32::from(percent) * 65_535 / 100).to_be_bytes()[2..].iter());
                }
                power.extend([1, 0, 0, 0x14]);
                if let Some(pen) = &mut self.pending_pen
                    && pen.power.is_none()
                {
                    pen.power = Some(power);
                } else {
                    self.flush_pen()?;
                    (self.emit)(power)?;
                }
            }
            ListCall::NSetJumpSpeed { mm_per_second } => {
                self.jump_speed = Some(speed(mm_per_second)?);
            }
            ListCall::NSetMarkSpeed { mm_per_second } => {
                self.mark_speed = Some(speed(mm_per_second)?);
            }
            ListCall::NSetLaserDelays { on_us, off_us } => {
                self.release_mark(true)?;
                let mut delays = vec![0x02, 0x08, 8, 0, 0, 0];
                delays.extend(two_bytes(on_us.into(), "laser-on delay")?);
                (self.emit)(delays)?;
                self.laser_off_us = two_bytes(off_us.into(), "laser-off delay")?;
            }
            ListCall::NSetScannerDelays { polygon_us, .. } => {
                self.polygon_us = two_bytes(polygon_us.into(), "polygon delay")?;
            }
            ListCall::PassStart { .. } => {
                // In the order a list ends: the stroke before, then the mark.
                self.release_mark(true)?;
                self.release_jump()?;
                (self.emit)(completion_mark())?;
            }
            ListCall::NLongDelay { microseconds } => {
                self.release_mark(true)?;
                // A settling or layer wait belongs at the destination. Leaving
                // the last jump buffered here would wait at the departure point.
                self.release_jump()?;
                let ticks = microseconds
                    .checked_mul(2)
                    .ok_or("The laser cannot take this wait.")?;
                let mut wait = vec![0x0a, 0, 8, 0];
                wait.extend(ticks.to_be_bytes());
                (self.emit)(wait)?;
            }
            ListCall::NJumpAbs { x_mm, y_mm } => {
                self.release_mark(true)?;
                self.release_jump()?;
                let speed = self.jump_speed.ok_or("The jump has no jump speed.")?;
                let distance = self.distance_to(x_mm, y_mm)?;
                // A preceding stop or source change can leave the mirrors anywhere.
                if !self.positioned || distance > 0.0 {
                    self.positioned = true;
                    self.held_jump = Some(Move {
                        kind: JUMP,
                        // The library caps a long jump's time. It does not split it.
                        microseconds: jump_duration_us(distance, speed).max(1),
                        x_mm,
                        y_mm,
                    });
                    self.position = (x_mm, y_mm);
                }
            }
            ListCall::Contour(ref path) => {
                let mut initial = true;
                path.visit(|p, smooth| {
                    if std::mem::take(&mut initial) {
                        if self.position != (p.x, p.y) {
                            return Err(
                                "Contour does not begin at the current mirror position.".into()
                            );
                        }
                        return Ok(());
                    }
                    self.call(&ListCall::NMarkAbs {
                        x_mm: p.x,
                        y_mm: p.y,
                        smooth,
                    })
                })?;
            }
            ListCall::NMarkAbs { x_mm, y_mm, smooth } => {
                self.release_jump()?;
                self.release_mark(false)?;
                let speed = self.mark_speed.ok_or("The mark has no marking speed.")?;
                let distance = self.distance_to(x_mm, y_mm)?;
                let (pieces, microseconds) = mark_timing(distance, speed)?;
                self.positioned = true;
                let (from_x, from_y) = self.position;
                // Lens correction and timer limits can split one straight move.
                // A corner delay at these internal points leaves stripes in fills.
                for piece in 1..pieces {
                    let part = f64::from(piece) / f64::from(pieces);
                    let intermediate = Move {
                        kind: MARK,
                        microseconds,
                        x_mm: from_x + (x_mm - from_x) * part,
                        y_mm: from_y + (y_mm - from_y) * part,
                    };
                    self.push_move(intermediate, [0, 0])?;
                }
                self.held_mark = Some((
                    Move {
                        kind: MARK,
                        microseconds,
                        x_mm,
                        y_mm,
                    },
                    smooth,
                ));
                self.position = (x_mm, y_mm);
            }
        }
        Ok(())
    }

    fn distance_to(&self, x_mm: f64, y_mm: f64) -> Result<f64, String> {
        let distance = (x_mm - self.position.0).hypot(y_mm - self.position.1);
        if distance.is_finite() {
            Ok(distance)
        } else {
            Err("Invalid list position.".into())
        }
    }
}

/// Number of controller records for one straight move, with no delay between pieces.
pub fn mark_pieces(distance: f64, speed: f64) -> Result<u32, String> {
    if !distance.is_finite() || !speed.is_finite() || speed <= 0. || distance < 0. {
        return Err("Invalid marking distance or speed.".into());
    }
    let pieces = (distance / MARK_PIECE_MM)
        .max(distance / speed * 1e6 / MAX_MOVE_US)
        .ceil()
        .max(1.0);
    if pieces > 100_000.0 {
        return Err("A mark is too slow for its length.".into());
    }
    Ok(pieces as u32)
}

/// A coincident jump is omitted. Every actual move needs at least one timer tick.
/// Retain the controller library's whole-microsecond truncation above that floor.
pub fn jump_duration_us(distance: f64, speed: f64) -> u16 {
    if distance == 0.0 {
        return 0;
    }
    (distance / speed * 1e6).clamp(1.0, MAX_MOVE_US) as u16
}

/// Record count and duration of each piece, shared by marking and time estimates.
pub fn mark_timing(distance: f64, speed: f64) -> Result<(u32, u16), String> {
    if distance == 0.0 {
        return Err("A marking move must have a nonzero length.".into());
    }
    let pieces = mark_pieces(distance, speed)?;
    let us = (distance / f64::from(pieces) / speed * 1e6).clamp(1.0, MAX_MOVE_US);
    Ok((pieces, us as u16))
}

fn speed(mm_per_second: f64) -> Result<f64, String> {
    if mm_per_second.is_finite() && mm_per_second > 0.0 {
        Ok(mm_per_second)
    } else {
        Err("Invalid speed.".into())
    }
}

/// Maximum automatic progress checkpoints inserted into one marking list.
/// Kept well below the 1-byte `mark_count` rollover limit (256).
const MAX_PROGRESS_MARKS: usize = 100;
/// Minimum estimated marking time between two automatic progress checkpoints.
const MIN_PROGRESS_CHECKPOINT_US: f64 = 100_000.0;

/// Choose safe inter-stroke indices in `calls`'s body (excluding `NSetStartList`
/// and `NSetEndOfList`) where a `completion_mark` should be emitted so a running
/// job can report hardware-confirmed progress paced by estimated execution time.
pub(super) fn plan_progress_checkpoints(calls: &[ListCall]) -> Vec<usize> {
    let [
        ListCall::NSetStartList { .. },
        body @ ..,
        ListCall::NSetEndOfList,
    ] = calls
    else {
        return Vec::new();
    };
    let Some(last_mark) = body
        .iter()
        .rposition(|call| matches!(call, ListCall::Contour(_) | ListCall::NMarkAbs { .. }))
    else {
        return Vec::new();
    };
    let mut at = (0.0_f64, 0.0_f64);
    let (mut jump_speed, mut mark_speed) = (0.0_f64, 0.0_f64);
    let (mut on, mut off, mut polygon) = (0.0_f64, 100.0_f64, 100.0_f64);
    let mut marking = false;
    let mut smooth_end = false;
    let mut elapsed_us = 0.0_f64;
    let mut pass_times = Vec::new();
    let mut candidates = Vec::new();
    for (index, call) in body.iter().enumerate() {
        let ends_stroke = matches!(
            call,
            ListCall::NJumpAbs { .. }
                | ListCall::NLongDelay { .. }
                | ListCall::NSetLaserPulses { .. }
                | ListCall::NSetLaserPower { .. }
                | ListCall::NSetLaserDelays { .. }
                | ListCall::PassStart { .. }
        );
        if marking && ends_stroke {
            elapsed_us += off;
            marking = false;
            if index <= last_mark && !matches!(call, ListCall::PassStart { .. }) {
                candidates.push((index, elapsed_us));
            }
        }
        match *call {
            ListCall::NSetJumpSpeed { mm_per_second } => jump_speed = mm_per_second,
            ListCall::NSetMarkSpeed { mm_per_second } => mark_speed = mm_per_second,
            ListCall::NSetLaserDelays { on_us, off_us } => {
                on = f64::from(on_us.max(0));
                off = f64::from(off_us.max(0));
            }
            ListCall::NSetScannerDelays { polygon_us, .. } => {
                polygon = f64::from(polygon_us.max(0));
            }
            ListCall::PassStart { .. } => pass_times.push(elapsed_us),
            ListCall::NLongDelay { microseconds } => elapsed_us += f64::from(microseconds),
            ListCall::NJumpAbs { x_mm, y_mm } => {
                elapsed_us += f64::from(jump_duration_us(
                    (x_mm - at.0).hypot(y_mm - at.1),
                    jump_speed,
                ));
                at = (x_mm, y_mm);
            }
            ListCall::Contour(ref path) => {
                elapsed_us += if !marking {
                    on
                } else if smooth_end {
                    0.
                } else {
                    polygon
                };
                elapsed_us += path.duration_us(polygon);
                let last = path.anchors()[2];
                at = (last.x, last.y);
                smooth_end = path.smooth_end();
                marking = true;
            }
            ListCall::NMarkAbs { x_mm, y_mm, smooth } => {
                elapsed_us += if !marking {
                    on
                } else if smooth_end {
                    0.0
                } else {
                    polygon
                };
                smooth_end = smooth;
                marking = true;
                if let Ok((pieces, us)) = mark_timing((x_mm - at.0).hypot(y_mm - at.1), mark_speed)
                {
                    elapsed_us += f64::from(pieces) * f64::from(us);
                }
                at = (x_mm, y_mm);
            }
            ListCall::NSetStartList { .. }
            | ListCall::NSetEndOfList
            | ListCall::NSetLaserPulses { .. }
            | ListCall::NSetLaserPower { .. } => {}
        }
    }
    if marking {
        elapsed_us += off;
    }
    let total_us = elapsed_us;
    if candidates.is_empty() || total_us < MIN_PROGRESS_CHECKPOINT_US * 1.5 {
        return Vec::new();
    }
    let step_us = (total_us / (MAX_PROGRESS_MARKS as f64)).max(MIN_PROGRESS_CHECKPOINT_US);
    let mut selected = Vec::new();
    let mut last_mark_us = 0.0_f64;
    let mut pass_idx = 0;
    for (index, at_us) in candidates {
        while let Some(&pass_us) = pass_times.get(pass_idx) {
            if pass_us <= at_us {
                last_mark_us = last_mark_us.max(pass_us);
                pass_idx += 1;
            } else {
                break;
            }
        }
        let next_pass_ok = pass_times
            .get(pass_idx)
            .is_none_or(|&next_us| next_us - at_us >= step_us * 0.5);
        if at_us - last_mark_us >= step_us
            && total_us - at_us >= step_us * 0.5
            && next_pass_ok
            && selected.len() < MAX_PROGRESS_MARKS
        {
            selected.push(index);
            last_mark_us = at_us;
        }
    }
    selected
}

/// The records of one marking list, in the order the controller runs them.
/// The mirrors are taken to start at the centre of the field.
#[cfg(test)]
pub(super) fn encode_into(
    calls: &[ListCall],
    setup: &ListSetup<'_>,
    emit: impl FnMut(Vec<u8>),
) -> Result<(), String> {
    let mut emit = emit;
    encode_into_with_checkpoints(calls, setup, &[], None, |r| {
        emit(r);
        Ok(())
    })
}

/// Only used by preflight. Each contour has already been quantized and
/// measured. Validate all its interpolated coordinates against each lens
/// map and speed once. Keep the held endpoint for the next stroke boundary.
#[derive(Default)]
pub(super) struct CheckedContours {
    endpoints: std::collections::HashMap<(usize, usize, u64), (Move, bool)>,
}

/// Encode a marking list, emitting an extra `completion_mark` right before
/// each body index listed in `progress_checkpoints` (sorted, distinct, and
/// positioned at stroke boundaries where the beam is off).
pub(super) fn encode_into_with_checkpoints(
    calls: &[ListCall],
    setup: &ListSetup<'_>,
    progress_checkpoints: &[usize],
    mut checked: Option<&mut CheckedContours>,
    emit: impl FnMut(Vec<u8>) -> Result<(), String>,
) -> Result<(), String> {
    let [
        ListCall::NSetStartList { .. },
        body @ ..,
        ListCall::NSetEndOfList,
    ] = calls
    else {
        return Err("A marking list requires an opening slot and a final seal.".into());
    };
    let delay = setup.delay;
    if delay.variable_polygon_delay
        || delay.min_jump_delay_us != 0
        || delay.max_jump_delay_us != 0
        || delay.jump_length_limit_mm != 0.0
    {
        return Err("Beam Bench cannot send this delay mode from this computer yet.".into());
    }
    // Only the MOPA fiber has an oscillator to start.
    if setup.oscillator_start_us.is_some() && setup.mode != 3 {
        return Err("Unsupported source mode.".into());
    }
    let mut encoder = Encoder {
        setup,
        emit,
        position: (0.0, 0.0),
        positioned: false,
        jump_speed: None,
        mark_speed: None,
        // The library's own values until the list sets them.
        laser_off_us: [0, 100],
        polygon_us: [0, 100],
        held_jump: None,
        held_mark: None,
        pending_pen: None,
        active_width_ns: None,
        warm_up: setup.source_start_us.is_some() && setup.mode != 0,
    };
    if let Some(start_us) = setup.source_start_us {
        for record in opening(false) {
            (encoder.emit)(record)?;
        }
        if setup.output.is_switched() {
            (encoder.emit)(pick_source(setup.output))?;
        }
        (encoder.emit)(oscillator_on(start_us))?;
        // Every list is timed from the centre of the field.
        let (x, y) = setup
            .map
            .at(0.0, 0.0)
            .ok_or("The field centre is outside the machine's lens map.")?;
        let mut centre = vec![JUMP[0], JUMP[1], 18, 0, 0, 1, 0, 100];
        centre.extend(&x.to_be_bytes()[1..]);
        centre.extend(&y.to_be_bytes()[1..]);
        centre.extend([0; 4]);
        (encoder.emit)(centre)?;
    } else if let Some(start_us) = setup.oscillator_start_us {
        (encoder.emit)(oscillator_on(start_us))?;
    }
    let mut checkpoints = progress_checkpoints.iter().copied().peekable();
    for (index, call) in body.iter().enumerate() {
        if checkpoints.next_if_eq(&index).is_some() {
            encoder.flush_pen()?;
            encoder.release_mark(true)?;
            encoder.release_jump()?;
            (encoder.emit)(completion_mark())?;
        }
        if let (ListCall::Contour(path), Some(cache)) = (call, checked.as_deref_mut()) {
            let speed = encoder.mark_speed.ok_or("The mark has no marking speed.")?;
            let key = (
                std::ptr::from_ref(setup.map) as usize,
                std::sync::Arc::as_ptr(path) as usize,
                speed.to_bits(),
            );
            let start = path.anchors()[0];
            if encoder.position != (start.x, start.y) {
                return Err("Contour does not begin at the current mirror position.".into());
            }
            if let Some(&(last, smooth)) = cache.endpoints.get(&key) {
                encoder.flush_pen()?;
                encoder.release_jump()?;
                encoder.release_mark(false)?;
                encoder.held_mark = Some((last, smooth));
                encoder.position = (last.x_mm, last.y_mm);
                encoder.positioned = true;
            } else {
                encoder.call(call)?;
                cache
                    .endpoints
                    .insert(key, encoder.held_mark.ok_or("Empty marking contour.")?);
            }
        } else {
            encoder.call(call)?;
        }
    }
    encoder.flush_pen()?;
    encoder.release_mark(true)?;
    // Never let the controller count completion before the final transfer.
    encoder.release_jump()?;
    (encoder.emit)(completion_mark())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::lens_map::tests::made_up;

    fn encode(calls: &[ListCall], setup: &ListSetup<'_>) -> Result<Vec<Vec<u8>>, String> {
        let mut records = Vec::new();
        encode_into(calls, setup, |record| records.push(record))?;
        Ok(records)
    }

    fn hex(records: &[Vec<u8>]) -> Vec<String> {
        records
            .iter()
            .map(|record| record.iter().map(|byte| format!("{byte:02x}")).collect())
            .collect()
    }

    fn list(body: &[ListCall]) -> Vec<ListCall> {
        let mut calls = vec![ListCall::NSetStartList { slot: 1 }];
        calls.extend_from_slice(body);
        calls.push(ListCall::NSetEndOfList);
        calls
    }

    fn encode_with(mode: u32, oscillator: Option<u16>, body: &[ListCall]) -> Vec<String> {
        let map = made_up(9, 5.0);
        let setup = ListSetup {
            map: &map,
            mode,
            curve: MopaPowerCurve::HalfSlopeBelow20,
            delay: BslDelayMode::default(),
            oscillator_start_us: oscillator,
            source_start_us: None,
            output: BslSourceOutput::unswitched(),
        };
        hex(&encode(&list(body), &setup).unwrap())
    }

    #[test]
    fn repeated_contours_match_explicit_marks_and_completion_records() {
        use crate::bsl::mark_list::MarkPath;
        use std::sync::Arc;
        let (project, plan, settings) = crate::wobble_fixture(1, 1, 0.2);
        let mut program =
            beambench_planner::galvo::lower_plan_to_bsl(&plan, &project, &settings, 1000).unwrap();
        let motion = *program.strokes.pop().unwrap().motion.unwrap();
        let path = Arc::new(
            MarkPath::new(
                motion,
                Arc::new(settings),
                beambench_common::geometry::Point2D::new(50., 50.),
                200.,
            )
            .unwrap(),
        );
        let mut compact = STROKE[..4].to_vec();
        let mut full = compact.clone();
        let first = path.anchors()[0];
        for pass in 1..=3 {
            let before = [
                ListCall::NJumpAbs {
                    x_mm: first.x,
                    y_mm: first.y,
                },
                ListCall::NLongDelay { microseconds: 700 },
                ListCall::PassStart {
                    pass,
                    total: 3,
                    round: None,
                },
            ];
            compact.extend_from_slice(&before);
            full.extend_from_slice(&before);
            compact.push(ListCall::Contour(path.clone()));
            let mut start = true;
            path.visit(|p, smooth| {
                if !std::mem::take(&mut start) {
                    full.push(ListCall::NMarkAbs {
                        x_mm: p.x,
                        y_mm: p.y,
                        smooth,
                    });
                }
                Ok(())
            })
            .unwrap();
        }
        let map = made_up(9, 5.);
        let setup = ListSetup {
            map: &map,
            mode: 0,
            curve: MopaPowerCurve::HalfSlopeBelow20,
            delay: Default::default(),
            oscillator_start_us: None,
            source_start_us: None,
            output: BslSourceOutput::unswitched(),
        };
        let compact = list(&compact);
        let actual = encode(&compact, &setup).unwrap();
        assert_eq!(actual, encode(&list(&full), &setup).unwrap());
        let mut checked = CheckedContours::default();
        let mut marks = 0;
        encode_into_with_checkpoints(&compact, &setup, &[], Some(&mut checked), |record| {
            marks += usize::from(record == COMPLETION_MARK);
            Ok(())
        })
        .unwrap();
        assert_eq!(marks, 4);
        assert_eq!(checked.endpoints.len(), 1);
    }

    const STROKE: [ListCall; 9] = [
        ListCall::NSetJumpSpeed {
            mm_per_second: 2000.0,
        },
        ListCall::NSetMarkSpeed {
            mm_per_second: 200.0,
        },
        ListCall::NSetLaserDelays {
            on_us: 40,
            off_us: 250,
        },
        ListCall::NSetScannerDelays {
            mark_us: 300,
            polygon_us: 60,
        },
        ListCall::NJumpAbs {
            x_mm: -10.0,
            y_mm: 0.0,
        },
        ListCall::NLongDelay { microseconds: 200 },
        ListCall::NMarkAbs {
            x_mm: -9.0,
            y_mm: 0.0,
            smooth: false,
        },
        ListCall::NMarkAbs {
            x_mm: -9.0,
            y_mm: 1.0,
            smooth: false,
        },
        ListCall::NJumpAbs {
            x_mm: 0.0,
            y_mm: 0.0,
        },
    ];

    /// A jump or mark record as hex.
    fn step(kind: &str, microseconds: u16, delay: u16, x: u32, y: u32) -> String {
        format!("{kind}1200{microseconds:04x}{delay:04x}{x:06x}{y:06x}00000000")
    }

    #[test]
    fn diode_pwm_uses_the_same_rounded_clock_as_staging() {
        let records = encode_with(
            0,
            None,
            &[ListCall::NSetLaserPulses {
                period_us: 1000.0 / 70.0,
                pulse_length_us: 1.8 / 48.,
                mopa_width_ns: 0,
            }],
        );
        assert_eq!(&records[0][16..20], "02ae");
        assert_eq!(&records[0][32..36], "0002");
    }

    #[test]
    fn a_standard_fiber_list_sets_rate_and_power_without_a_mopa_width() {
        let records = encode_with(
            5,
            None,
            &[
                ListCall::NSetLaserPulses {
                    period_us: 10.0,
                    pulse_length_us: 5.0,
                    mopa_width_ns: 0,
                },
                ListCall::NSetLaserPower { percent: 50 },
            ],
        );
        let kind = |prefix: &str| records.iter().any(|record| record.starts_with(prefix));
        assert!(kind("0213"), "{records:?}");
        assert!(
            records.contains(&format!("02181e00{}", "00".repeat(26))),
            "{records:?}"
        );
        assert!(kind("0214"), "{records:?}");
        assert!(!kind("0216"), "{records:?}");
    }

    /// The list of a laser that is not a Gweike G3.
    fn opened(mode: u32, start_us: u16, output: BslSourceOutput, body: &[ListCall]) -> Vec<String> {
        let map = made_up(9, 5.0);
        let setup = ListSetup {
            map: &map,
            mode,
            curve: MopaPowerCurve::HalfSlopeBelow20,
            delay: BslDelayMode::default(),
            oscillator_start_us: (mode == 3).then_some(start_us),
            source_start_us: Some(start_us),
            output,
        };
        hex(&encode(&list(body), &setup).unwrap())
    }

    /// One stroke with its source settings, as the planner orders them.
    fn stroke(fiber: bool) -> Vec<ListCall> {
        let mut body = vec![ListCall::NSetLaserPulses {
            period_us: 20.0,
            pulse_length_us: 10.0,
            mopa_width_ns: 100,
        }];
        if fiber {
            body.push(ListCall::NSetLaserPower { percent: 50 });
        }
        body.extend(STROKE);
        body
    }

    const POINTER_OFF: &str = "021206000000";
    const RELEASE: &str = "02210c00ffffffff00000000";
    const CLEAR: &str = "021b0c000000000000000000";
    const ZEROS: &str = "021a140000000000000000000000000000000000";
    const WARM_UP: &str = "0a00080000030d40";

    #[test]
    fn a_standard_fiber_switches_its_source_on_and_warms_up_before_it_marks() {
        let body = stroke(true);
        let records = opened(1, 8000, BslSourceOutput::unswitched(), &body);
        assert_eq!(
            records[..4],
            [POINTER_OFF, RELEASE, CLEAR, "0210080001001f40"]
        );
        // The mirrors wait at the centre while the source comes on.
        assert!(records[4].starts_with("0241120000010064"), "{}", records[4]);
        let first = |start: &str| records.iter().position(|r| r.starts_with(start)).unwrap();
        // Rate, power and the unused pulse settings, then the wait, then the
        // way to the first mark.
        let warm_up = first(WARM_UP);
        assert_eq!(records[warm_up - 1], ZEROS);
        assert!(first("0213") < warm_up && first("0214") < warm_up);
        assert!(records[warm_up + 1].starts_with("0241"));
        assert!(warm_up < first("0245"));
        assert_eq!(records.iter().filter(|r| *r == WARM_UP).count(), 1);
    }

    #[test]
    fn a_pulse_source_switches_on_without_a_warm_up() {
        let records = opened(0, 0, BslSourceOutput::unswitched(), &stroke(false));
        assert_eq!(
            records[..4],
            [POINTER_OFF, RELEASE, CLEAR, "0210080001000000"]
        );
        let pulses = records.iter().position(|r| r.starts_with("0218")).unwrap();
        assert_eq!(records[pulses + 1], ZEROS);
        assert!(!records.contains(&WARM_UP.to_owned()));
    }

    #[test]
    fn a_laser_that_picks_between_two_sources_picks_again_inside_the_list() {
        let output = BslSourceOutput {
            output_bit: 4,
            value: 0x10,
            mask: 0x10,
        };
        let records = opened(0, 0, output, &stroke(false));
        assert_eq!(
            records[2..5],
            [CLEAR, "02280c001000000010000000", "0210080001000000"]
        );
        let low = BslSourceOutput { value: 0, ..output };
        assert_eq!(
            opened(0, 0, low, &stroke(false))[3],
            "02280c001000000000000000"
        );
    }

    #[test]
    fn another_lasers_mopa_fiber_keeps_its_recorded_pen_after_the_opening() {
        let body = stroke(true);
        let records = opened(3, 8000, BslSourceOutput::unswitched(), &body);
        assert_eq!(
            records[..4],
            [POINTER_OFF, RELEASE, CLEAR, "0210080001001f40"]
        );
        let on = records
            .iter()
            .rposition(|r| r == "0210080001001f40")
            .unwrap();
        assert!(on > 3, "the width is set with the source off");
        assert_eq!(records[on + 1], WARM_UP);
        // Everything between the opening and the wait is what a Gweike G3
        // gets, and so is the rest.
        let gweike = encode_with(3, Some(8000), &body);
        let mut rest = records[5..].to_vec();
        rest.retain(|r| r != WARM_UP);
        assert_eq!(rest, gweike[1..]);
    }

    #[test]
    fn the_mark_delay_is_not_sent() {
        // The controller library sends the same list whatever its mark
        // delay is. There is no record for it.
        let mut other = STROKE;
        other[3] = ListCall::NSetScannerDelays {
            mark_us: 450,
            polygon_us: 60,
        };
        assert_eq!(encode_with(3, None, &other), encode_with(3, None, &STROKE));
    }

    #[test]
    fn the_jump_settles_at_its_destination_before_the_first_mark() {
        assert_eq!(
            encode_with(0, None, &STROKE),
            [
                // Laser-on delay 40.
                "0208080000000028".to_owned(),
                // 10 mm at 2000 mm/s, followed by one 200 µs wait.
                step("0241", 5000, 0, 29768, 32768),
                "0a00080000000190".to_owned(),
                // 1 mm at 200 mm/s. Another mark follows: polygon delay 60.
                step("0245", 5000, 60, 30068, 32768),
                // The last mark of the stroke: laser-off delay 250.
                step("0245", 5000, 250, 30064, 32486),
                step("0241", 4527, 0, 32768, 32768),
                "02050400".to_owned(),
            ]
        );
    }

    #[test]
    fn the_last_jump_precedes_all_wait_chunks_and_the_pass_marker() {
        let records = encode_with(
            0,
            None,
            &[
                STROKE[0].clone(),
                STROKE[1].clone(),
                STROKE[4].clone(),
                ListCall::NJumpAbs {
                    x_mm: -9.,
                    y_mm: 0.,
                },
                STROKE[5].clone(),
                ListCall::NLongDelay { microseconds: 8 },
                ListCall::PassStart {
                    pass: 2,
                    total: 2,
                    round: None,
                },
                STROKE[7].clone(),
            ],
        );
        assert_eq!(
            records,
            [
                step("0241", 5000, 0, 29768, 32768),
                step("0241", 500, 0, 30068, 32768),
                "0a00080000000190".to_owned(),
                "0a00080000000010".to_owned(),
                "02050400".to_owned(),
                step("0245", 5000, 100, 30064, 32486),
                "02050400".to_owned()
            ]
        );
    }

    #[test]
    fn short_moves_keep_one_tick_and_coincident_jumps_stay_omitted() {
        // A minimum timer value must never turn a stationary mark into a dwell.
        assert!(mark_timing(0., 5000.).is_err());
        assert!(mark_timing(f64::NAN, 5000.).is_err());
        let records = encode_with(
            0,
            None,
            &[
                ListCall::NSetJumpSpeed {
                    mm_per_second: 5000.,
                },
                ListCall::NSetMarkSpeed {
                    mm_per_second: 5000.,
                },
                ListCall::NJumpAbs { x_mm: 0., y_mm: 0. },
                ListCall::NJumpAbs { x_mm: 0., y_mm: 0. },
                ListCall::NJumpAbs {
                    x_mm: 0.003,
                    y_mm: 0.,
                },
                ListCall::NLongDelay { microseconds: 8 },
                ListCall::NMarkAbs {
                    x_mm: 0.006,
                    y_mm: 0.,
                    smooth: false,
                },
            ],
        );
        assert_eq!(
            records,
            [
                step("0241", 1, 0, 32768, 32768),
                step("0241", 1, 0, 32769, 32768),
                "0a00080000000010".to_owned(),
                step("0245", 1, 100, 32770, 32768),
                "02050400".to_owned()
            ]
        );
    }

    #[test]
    fn a_pass_start_is_a_counted_mark_between_two_strokes() {
        let body = [
            STROKE[0].clone(),
            STROKE[1].clone(),
            STROKE[2].clone(),
            STROKE[3].clone(),
            ListCall::NJumpAbs {
                x_mm: -10.0,
                y_mm: 0.0,
            },
            ListCall::NMarkAbs {
                x_mm: -9.0,
                y_mm: 0.0,
                smooth: false,
            },
            ListCall::PassStart {
                round: None,
                pass: 2,
                total: 2,
            },
            ListCall::NJumpAbs {
                x_mm: -9.0,
                y_mm: 1.0,
            },
            ListCall::NMarkAbs {
                x_mm: -9.0,
                y_mm: 0.0,
                smooth: false,
            },
        ];
        assert_eq!(
            encode_with(0, None, &body),
            [
                "0208080000000028".to_owned(),
                step("0241", 5000, 0, 29768, 32768),
                // The stroke before the pass ends with its laser-off delay,
                // and the counted mark follows it.
                step("0245", 5000, 250, 30068, 32768),
                "02050400".to_owned(),
                step("0241", 500, 0, 30064, 32486),
                step("0245", 5000, 250, 30068, 32768),
                "02050400".to_owned(),
            ]
        );
    }

    #[test]
    fn source_settings_are_written_for_the_selected_source() {
        let pulses = ListCall::NSetLaserPulses {
            period_us: 100.0 / 3.0,
            pulse_length_us: 19.276_666_666_666_667,
            mopa_width_ns: 100,
        };
        // The diode: period and high time at 48 counts per microsecond.
        assert_eq!(
            encode_with(0, None, &[pulses]),
            [
                "02181e00010000000640000000000000039d000000000000000000000000",
                "02050400"
            ]
        );
        assert_eq!(
            encode_with(5, None, &[ListCall::NSetLaserPower { percent: 7 }])[0],
            "02140a0011eb01000014"
        );
        assert_eq!(hex(&oscillator_off()), ["0210080000000000", "02050400"]);
    }

    // G3 Ultra GLASER captures 01-04. Only pen records are compared. Each
    // sweep includes GLASER's repeated first pen after the centering jump.
    fn check_pens(pens: &[(u16, u8, u16)], expected: &[&str]) {
        let mut calls = Vec::new();
        for &(khz, percent, mopa_width_ns) in pens {
            calls.extend([
                ListCall::NSetLaserPulses {
                    period_us: 1000.0 / f64::from(khz),
                    pulse_length_us: 1.0,
                    mopa_width_ns,
                },
                ListCall::NSetLaserPower { percent },
                ListCall::NSetLaserDelays {
                    on_us: 0,
                    off_us: 250,
                },
            ]);
        }
        let records = encode_with(3, Some(8000), &calls);
        assert_eq!(records.first().unwrap(), "0210080001001f40");
        assert_eq!(&records[1..records.len() - 1], expected);
        assert_eq!(records.last().unwrap(), "02050400");
    }

    #[test]
    #[rustfmt::skip] // One captured pen per row.
    fn glaser_pen_sweeps() {
        const DELAY: &str = "0208080000000000";
        const PWM: &str = "02181e000000000000000000000000000000000000000000000000000000";
        const AUX: &str = "021a140000000000000000000000000000000000";
        const OFF: &str = "0210080000000000";
        const ON: &str = "0210080001001f40";
        const KHZ30: &str = "02130c000640000640000000";
        const KHZ80: &str = "02130c000258000258000000";
        const KHZ200: &str = "02130c0000f00000f0000000";
        check_pens(
            &[(30, 20, 100), (30, 20, 100)],
            &[
                DELAY, KHZ30, "02140a00330001000014", PWM, AUX, OFF, "02160800a5010064", ON,
                DELAY, KHZ30, "02140a00330001000014", PWM, AUX,
            ],
        );
        check_pens(
            &[(30, 25, 50), (30, 25, 50), (80, 25, 50), (200, 25, 50)],
            &[
                DELAY, KHZ30, "02140a003f0001000014", PWM, AUX, OFF, "02160800a5010032", ON,
                DELAY, KHZ30, "02140a003f0001000014", PWM, AUX,
                DELAY, KHZ80, "02140a003f0001000014", PWM, AUX,
                DELAY, KHZ200, "02140a003f0001000014", PWM, AUX,
            ],
        );
        check_pens(
            &[(80, 30, 10), (80, 30, 10), (80, 30, 30), (80, 30, 50), (80, 30, 200)],
            &[
                DELAY, KHZ80, "02140a004c0001000014", PWM, AUX, OFF, "02160800a501000a", ON,
                DELAY, KHZ80, "02140a004c0001000014", PWM, AUX,
                DELAY, KHZ80, "02140a004c0001000014", PWM, AUX, OFF, "02160800a501001e", ON,
                DELAY, KHZ80, "02140a004c0001000014", PWM, AUX, OFF, "02160800a5010032", ON,
                DELAY, KHZ80, "02140a004c0001000014", PWM, AUX, OFF, "02160800a50100c8", ON,
            ],
        );
        check_pens(
            &[(30, 14, 100), (30, 14, 100), (30, 50, 100), (30, 80, 100)],
            &[
                DELAY, KHZ30, "02140a002b0001000014", PWM, AUX, OFF, "02160800a5010064", ON,
                DELAY, KHZ30, "02140a002b0001000014", PWM, AUX,
                DELAY, KHZ30, "02140a007f0001000014", PWM, AUX,
                DELAY, KHZ30, "02140a00cc0001000014", PWM, AUX,
            ],
        );
    }

    #[test]
    fn glaser_outline_pen_precedes_motion() {
        // Capture 06, frame 1029. Coordinates depend on the lens map.
        let records = encode_with(
            3,
            Some(8000),
            &[
                ListCall::NSetLaserPulses {
                    period_us: 1000.0 / 30.0,
                    pulse_length_us: 1.0,
                    mopa_width_ns: 100,
                },
                ListCall::NSetLaserPower { percent: 20 },
                STROKE[0].clone(),
                STROKE[1].clone(),
                ListCall::NSetLaserDelays {
                    on_us: 120,
                    off_us: 250,
                },
                STROKE[3].clone(),
                STROKE[4].clone(),
                STROKE[6].clone(),
            ],
        );
        assert_eq!(
            &records[..9],
            [
                "0210080001001f40",
                "0208080000000078",
                "02130c000640000640000000",
                "02140a00330001000014",
                "02181e000000000000000000000000000000000000000000000000000000",
                "021a140000000000000000000000000000000000",
                "0210080000000000",
                "02160800a5010064",
                "0210080001001f40",
            ]
        );
        assert!(records[9].starts_with("0241"));
        assert!(records[10].starts_with("0245"));
    }

    #[test]
    fn mopa_four_mhz_encodes_twelve_ticks_and_no_pwm() {
        let records = encode_with(
            3,
            Some(8000),
            &[
                ListCall::NSetLaserPulses {
                    period_us: 0.25,
                    pulse_length_us: 1.0,
                    mopa_width_ns: 5,
                },
                ListCall::NSetLaserPower { percent: 25 },
                STROKE[2].clone(),
            ],
        );
        assert!(records.iter().any(|r| r == "02130c00000c00000c000000"));
        assert!(records.iter().any(|r| r == "02160800a5010005"));
        assert!(records.contains(&format!("02181e00{}", "00".repeat(26))));
    }

    #[test]
    fn mopa_power_is_monotone_and_uses_the_high_byte() {
        // Offline GLASER 2.0.65 calcPower results for the nonlinear
        // portion. Zero is deliberately overridden to keep output off.
        let low = [
            0, 26, 28, 29, 30, 31, 33, 34, 35, 36, 38, 39, 40, 42, 43, 44, 45, 47, 48, 49,
        ];
        for percent in 0..=100 {
            let linear = (u16::from(percent) * 255 / 100) as u8;
            assert_eq!(MopaPowerCurve::Linear.level(percent), linear);
            let expected = low.get(usize::from(percent)).copied().unwrap_or(linear);
            let record = encode_with(3, Some(8000), &[ListCall::NSetLaserPower { percent }]);
            assert_eq!(record[1], format!("02140a00{expected:02x}0001000014"));
        }
        // Capture 05, 15% at 30 kHz.
        assert_eq!(
            encode_with(3, Some(8000), &[ListCall::NSetLaserPower { percent: 15 }])[1],
            "02140a002c0001000014"
        );
    }

    #[test]
    fn mopa_color_pen_keeps_five_ns_at_400_khz() {
        let records = encode_with(
            3,
            Some(8000),
            &[ListCall::NSetLaserPulses {
                period_us: 2.5,
                pulse_length_us: 1.0,
                mopa_width_ns: 5,
            }],
        );
        assert!(records.iter().any(|r| r == "02130c000078000078000000"));
        assert!(records.iter().any(|r| r == "02160800a5010005"));
    }

    #[test]
    fn mopa_restarts_with_saved_delay_and_no_cross_list_cache() {
        let pulse = ListCall::NSetLaserPulses {
            period_us: 12.5,
            pulse_length_us: 1.0,
            mopa_width_ns: 50,
        };
        for _ in 0..2 {
            let records = encode_with(3, Some(500), &[pulse.clone(), pulse.clone()]);
            assert_eq!(
                records
                    .iter()
                    .filter(|r| r.starts_with("0210") || r.starts_with("0216"))
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                [
                    "02100800010001f4",
                    "0210080000000000",
                    "02160800a5010032",
                    "02100800010001f4"
                ]
            );
        }
    }

    #[test]
    fn fiber_repetition_rate_uses_the_requested_frequency() {
        for (khz, expected) in [
            (1.0, "02130c00bb8000bb80000000"),
            (51.2, "02130c0003a90003a9000000"),
            (100.0, "02130c0001e00001e0000000"),
            (256.0, "02130c0000bc0000bc000000"),
            (4000.0, "02130c00000c00000c000000"),
        ] {
            let record = fiber_repetition_rate(1000.0 / khz).unwrap();
            assert_eq!(hex(&[record]), [expected], "{khz} kHz");
        }
        for period in [0.0, -1.0, 0.01, 1366.0, f64::NAN, f64::INFINITY] {
            assert!(fiber_repetition_rate(period).is_err());
        }
    }

    #[test]
    fn new_layer_settings_follow_the_last_mark_of_the_previous_stroke() {
        let mut body = vec![];
        for (khz, power, width, off_us, y) in [(30.0, 14, 100, 250, 0.0), (100.0, 7, 50, 100, 1.0)]
        {
            body.extend([
                ListCall::NSetLaserPulses {
                    period_us: 1000.0 / khz,
                    pulse_length_us: 1.0,
                    mopa_width_ns: width,
                },
                ListCall::NSetLaserPower { percent: power },
                ListCall::NSetJumpSpeed {
                    mm_per_second: 2000.0,
                },
                ListCall::NSetMarkSpeed {
                    mm_per_second: 200.0,
                },
                ListCall::NSetLaserDelays { on_us: 40, off_us },
                ListCall::NJumpAbs {
                    x_mm: -10.0,
                    y_mm: y,
                },
                ListCall::NMarkAbs {
                    x_mm: -9.0,
                    y_mm: y,
                    smooth: false,
                },
            ]);
        }
        let records = encode_with(3, Some(8000), &body);
        assert_eq!(records[2], "02130c000640000640000000");
        assert_eq!(records[10], step("0245", 5000, 250, 30068, 32768));
        assert_eq!(records[12], "02130c0001e00001e0000000");
        assert_eq!(records[17], "02160800a5010032");
        assert_eq!(records[13], "02140a00220001000014");
        assert_eq!(records[20], step("0245", 5000, 100, 30064, 32486));
    }

    #[test]
    fn diode_pulses_and_standalone_power_or_delay_changes_finish_the_stroke() {
        let diode = ListCall::NSetLaserPulses {
            period_us: 25.0,
            pulse_length_us: 5.0,
            mopa_width_ns: 0,
        };
        for (mode, change, opcode) in [
            (0, diode, "0218"),
            (3, ListCall::NSetLaserPower { percent: 7 }, "0214"),
            (
                3,
                ListCall::NSetLaserDelays {
                    on_us: 10,
                    off_us: 120,
                },
                "0208",
            ),
        ] {
            // Stop immediately after the first mark, before a jump would flush it.
            let mut body = STROKE[..7].to_vec();
            body.push(change);
            let records = encode_with(mode, None, &body);
            assert_eq!(records[3], step("0245", 5000, 250, 30068, 32768));
            assert!(records[4].starts_with(opcode));
        }
    }

    #[test]
    fn split_marks_keep_only_the_planned_corner_and_laser_off_delays() {
        // Each 2.4 mm leg needs two records. Only the turn between legs
        // should get the configured polygon delay.
        let mut body = STROKE[..4].to_vec();
        body.extend([
            ListCall::NMarkAbs {
                x_mm: 2.4,
                y_mm: 0.0,
                smooth: false,
            },
            ListCall::NMarkAbs {
                x_mm: 2.4,
                y_mm: 2.4,
                smooth: false,
            },
        ]);
        let records = encode_with(3, Some(8000), &body);
        let delays: Vec<_> = records
            .iter()
            .filter(|record| record.starts_with("0245"))
            .map(|record| u16::from_str_radix(&record[12..16], 16).unwrap())
            .collect();
        assert_eq!(delays, [0, 60, 0, 250]);
    }

    #[test]
    fn smooth_points_preserve_the_next_corner_and_stroke_end() {
        let mut body = STROKE[..4].to_vec();
        for (x_mm, y_mm, smooth) in [(1., 0., true), (2., 0., false), (2., 1., true)] {
            body.push(ListCall::NMarkAbs { x_mm, y_mm, smooth });
        }
        let records = encode_with(3, Some(8000), &body);
        let delays: Vec<_> = records
            .iter()
            .filter(|record| record.starts_with("0245"))
            .map(|record| u16::from_str_radix(&record[12..16], 16).unwrap())
            .collect();
        assert_eq!(delays, [0, 60, 250]);
    }

    #[test]
    fn a_long_mark_is_cut_into_pieces_and_a_long_jump_is_not() {
        let records = encode_with(
            0,
            None,
            &[
                ListCall::NSetJumpSpeed {
                    mm_per_second: 200.0,
                },
                ListCall::NSetMarkSpeed {
                    mm_per_second: 200.0,
                },
                ListCall::NSetLaserDelays {
                    on_us: 100,
                    off_us: 150,
                },
                ListCall::NJumpAbs {
                    x_mm: -10.0,
                    y_mm: 0.0,
                },
                ListCall::NMarkAbs {
                    x_mm: 10.0,
                    y_mm: 0.0,
                    smooth: false,
                },
            ],
        );
        // One jump of 50,000 µs, then ten marks of 2 mm and 10,000 µs each.
        let mut expected = vec![
            "0208080000000064".to_owned(),
            step("0241", 50_000, 0, 29768, 32768),
        ];
        expected.extend((1..=10).map(|piece| {
            let delay = if piece == 10 { 150 } else { 0 };
            step("0245", 10_000, delay, 29768 + 600 * piece, 32768)
        }));
        expected.push("02050400".to_owned());
        assert_eq!(records, expected);

        // A jump whose time does not fit is sent with the longest time.
        let slow = encode_with(
            0,
            None,
            &[
                ListCall::NSetJumpSpeed {
                    mm_per_second: 100.0,
                },
                ListCall::NJumpAbs {
                    x_mm: 20.0,
                    y_mm: 0.0,
                },
            ],
        );
        assert_eq!(
            slow,
            [step("0241", 65_535, 0, 38768, 32768), "02050400".to_owned()]
        );
    }

    #[test]
    fn a_slow_mark_is_cut_finer_so_that_its_speed_is_kept() {
        // 1 mm at 10 mm/s takes 100,000 µs: two pieces of 50,000.
        let records = encode_with(
            0,
            None,
            &[
                ListCall::NSetMarkSpeed {
                    mm_per_second: 10.0,
                },
                ListCall::NMarkAbs {
                    x_mm: 1.0,
                    y_mm: 0.0,
                    smooth: false,
                },
            ],
        );
        assert_eq!(
            records,
            [
                step("0245", 50_000, 0, 32918, 32768),
                step("0245", 50_000, 100, 33068, 32768),
                "02050400".to_owned()
            ]
        );
    }

    #[test]
    fn what_cannot_be_sent_is_refused_before_anything_is() {
        let map = made_up(9, 5.0);
        let setup = |mode, delay| ListSetup {
            map: &map,
            mode,
            curve: MopaPowerCurve::Linear,
            delay,
            oscillator_start_us: None,
            source_start_us: None,
            output: BslSourceOutput::unswitched(),
        };
        let plain = setup(0, BslDelayMode::default());
        let error = |body: &[ListCall]| encode(&list(body), &plain).unwrap_err();
        assert_eq!(
            error(&[ListCall::NJumpAbs {
                x_mm: 1.0,
                y_mm: 0.0
            }]),
            "The jump has no jump speed."
        );
        assert_eq!(
            error(&[ListCall::NMarkAbs {
                x_mm: 1.0,
                y_mm: 0.0,
                smooth: false
            }]),
            "The mark has no marking speed."
        );
        assert_eq!(
            error(&[
                ListCall::NSetJumpSpeed {
                    mm_per_second: 2000.0
                },
                ListCall::NJumpAbs {
                    x_mm: 20.5,
                    y_mm: 0.0
                }
            ]),
            "A list position is outside the machine's lens map."
        );
        assert_eq!(
            error(&[ListCall::NSetLaserDelays {
                on_us: -1,
                off_us: 0
            }]),
            "The laser cannot take this laser-on delay."
        );
        assert_eq!(
            error(&[ListCall::NSetStartList { slot: 1 }]),
            "Unexpected marking list boundary."
        );
        assert!(encode(&[], &plain).is_err());
        let variable = BslDelayMode {
            variable_polygon_delay: true,
            ..BslDelayMode::default()
        };
        assert_eq!(
            encode(&list(&[]), &setup(0, variable)).unwrap_err(),
            "Beam Bench cannot send this delay mode from this computer yet."
        );
        // Only a MOPA fiber has an oscillator to start.
        let oscillator = |mode| ListSetup {
            oscillator_start_us: Some(500),
            source_start_us: None,
            output: BslSourceOutput::unswitched(),
            ..setup(mode, BslDelayMode::default())
        };
        assert_eq!(
            encode(&list(&[]), &oscillator(1)).unwrap_err(),
            "Unsupported source mode."
        );
        assert!(encode(&list(&[]), &oscillator(3)).is_ok());
    }

    #[test]
    fn straight_stroke_splits_do_not_advance_progress_checkpoints() {
        // Each stroke takes just under 100 ms. Counting four artificial
        // 300 µs delays would put the first one over the checkpoint threshold.
        let calls = list(&[
            STROKE[0].clone(),
            ListCall::NSetMarkSpeed {
                mm_per_second: 101.0,
            },
            ListCall::NSetScannerDelays {
                mark_us: 300,
                polygon_us: 300,
            },
            ListCall::NMarkAbs {
                x_mm: 10.0,
                y_mm: 0.0,
                smooth: false,
            },
            ListCall::NJumpAbs {
                x_mm: 10.0,
                y_mm: 1.0,
            },
            ListCall::NMarkAbs {
                x_mm: 0.0,
                y_mm: 1.0,
                smooth: false,
            },
        ]);
        assert!(plan_progress_checkpoints(&calls).is_empty());
    }

    #[test]
    fn progress_checkpoints_are_paced_by_time_bounded_and_only_between_strokes() {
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
            ListCall::NSetLaserDelays {
                on_us: 100,
                off_us: 120,
            },
            ListCall::NSetScannerDelays {
                mark_us: 100,
                polygon_us: 50,
            },
        ];
        // 20 strokes, each 20 mm at 100 mm/s (~0.2 s each, ~4 s total).
        for stroke in 0..20 {
            let y = -5.0 + f64::from(stroke) * 0.5;
            calls.extend([
                ListCall::NJumpAbs {
                    x_mm: -10.0,
                    y_mm: y,
                },
                ListCall::NMarkAbs {
                    x_mm: 0.0,
                    y_mm: y,
                    smooth: false,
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

        let planned = plan_progress_checkpoints(&calls);
        assert!(
            planned.len() >= 10 && planned.len() <= MAX_PROGRESS_MARKS,
            "{planned:?}"
        );
        let body = &calls[1..calls.len() - 1];
        for &idx in &planned {
            // Every checkpoint sits immediately before the next stroke's jump, never mid-stroke.
            assert!(
                matches!(body[idx], ListCall::NJumpAbs { .. }),
                "checkpoint at {idx}: {:?}",
                body[idx]
            );
            assert!(
                matches!(body[idx - 1], ListCall::NMarkAbs { .. }),
                "expected mark before checkpoint at {idx}: {:?}",
                body[idx - 1]
            );
        }

        let map = made_up(9, 5.0);
        let setup = ListSetup {
            map: &map,
            mode: 0,
            curve: MopaPowerCurve::Linear,
            delay: BslDelayMode::default(),
            oscillator_start_us: None,
            source_start_us: None,
            output: BslSourceOutput::unswitched(),
        };
        let mut records = Vec::new();
        encode_into_with_checkpoints(&calls, &setup, &planned, None, |record| {
            records.push(record);
            Ok(())
        })
        .unwrap();
        let mark_positions: Vec<usize> = records
            .iter()
            .enumerate()
            .filter_map(|(i, rec)| (rec == &completion_mark()).then_some(i))
            .collect();
        // One mark per planned checkpoint plus the final end-of-list mark.
        assert_eq!(mark_positions.len(), planned.len() + 1);
        assert_eq!(mark_positions.last(), Some(&(records.len() - 1)));
        assert_eq!(&records[records.len() - 2][..2], &JUMP);
        for &pos in &mark_positions[..planned.len()] {
            // Every completion mark follows a completed stroke with laser_off_us (120 = 0x0078).
            let prev = &records[pos - 1];
            assert_eq!(&prev[..2], &MARK);
            assert_eq!(&prev[6..8], &120_u16.to_be_bytes());
        }

        // A dense 500-stroke job caps checkpoints at MAX_PROGRESS_MARKS.
        let mut dense = calls[..6].to_vec();
        for stroke in 0..500 {
            let y = -10.0 + (f64::from(stroke % 40) * 0.5);
            dense.extend([
                ListCall::NJumpAbs {
                    x_mm: -5.0,
                    y_mm: y,
                },
                ListCall::NMarkAbs {
                    x_mm: 5.0,
                    y_mm: y,
                    smooth: false,
                },
            ]);
        }
        dense.extend([
            ListCall::NJumpAbs {
                x_mm: 0.0,
                y_mm: 0.0,
            },
            ListCall::NSetEndOfList,
        ]);
        let dense_planned = plan_progress_checkpoints(&dense);
        assert!(
            dense_planned.len() >= 80 && dense_planned.len() <= MAX_PROGRESS_MARKS,
            "dense checkpoint count: {}",
            dense_planned.len()
        );
    }
}
