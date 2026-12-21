//! BSL galvo rotary motor records (`03 a0`) and interruptible turn execution.
//!
//! Adapted from PiLight `crates/core/src/bsl.rs` (commit `1aed62f`),
//! Copyright (c) 2026 PiLight Developers, licensed under the MIT License.
//!
//! Verified on physical BSL hardware (ComMarker COX):
//! - Preceded by BSL status commands `0x10 [0, 1]` (stop/ready) and
//!   `0x10 [0, 3]` (allow list run).
//! - 24-byte `03 a0` motor record payload carries direction (`d[0] = 0x01` CW,
//!   `0x00` CCW), unsigned 32-bit big-endian step magnitude (`d[2..6]`, never
//!   bit 31!), start speed (`d[10..12]`), top speed (`d[12..14]`), and motor
//!   ramp/timing parameters (`d[14..24]`).
//! - Followed by wait record `0a 00 08 00 00 00 07 d0` and status polling
//!   until the board reports ready/idle, interruptible by Beam Bench's real
//!   hardware Stop (`0xaa 0x10 0x00 0x01`) plus a 0-step motor stop record.

use std::time::Duration;

/// Tail bytes `d[14..24]` of the `03 a0` rotary motor record payload.
const MOTOR_TAIL: [u8; 10] = [0xff, 0x00, 0x00, 0x19, 0x00, 0xff, 0x12, 0xc0, 0x14, 0x00];

/// Trailing wait record sent after a `03 a0` rotary motor record.
pub const ROTARY_WAIT_RECORD: [u8; 8] = [0x0a, 0x00, 0x08, 0x00, 0x00, 0x00, 0x07, 0xd0];

/// Top rotary motor speed in steps/s (~2.5 s per full rotation).
pub fn rotary_top(steps_per_rotation: f64) -> u16 {
    (steps_per_rotation / 2.25).round().clamp(100.0, 10_000.0) as u16
}

/// Start rotary motor speed in steps/s (gentle ramp-in, capped at 300 steps/s).
pub fn rotary_start(top: u16) -> u16 {
    300.min(top / 4).max(1)
}

/// Encode the 28-byte `03 a0` rotary motor record (4-byte header + 24-byte
/// payload). Positive `steps` turns clockwise (`d[0] = 1`); negative turns
/// counterclockwise (`d[0] = 0`). Step count is always unsigned magnitude.
pub fn rotary_turn_record(steps: i64, steps_per_rotation: f64) -> [u8; 28] {
    let mut rec = [0u8; 28];
    rec[0] = 0x03;
    rec[1] = 0xa0;
    // Record length = header (4) + payload (24) = 28 (0x001c LE).
    rec[2..4].copy_from_slice(&28u16.to_le_bytes());

    let d = &mut rec[4..28];
    d[0] = u8::from(steps > 0);
    let magnitude = steps.unsigned_abs().min(u64::from(u32::MAX)) as u32;
    d[2..6].copy_from_slice(&magnitude.to_be_bytes());
    let top = rotary_top(steps_per_rotation);
    d[10..12].copy_from_slice(&rotary_start(top).to_be_bytes());
    d[12..14].copy_from_slice(&top.to_be_bytes());
    d[14..24].copy_from_slice(&MOTOR_TAIL);
    rec
}

/// The `[03 a0 motor record, 0a 00 wait record]` pair for a rotary turn.
pub fn rotary_turn_records(steps: i64, steps_per_rotation: f64) -> [Vec<u8>; 2] {
    [
        rotary_turn_record(steps, steps_per_rotation).to_vec(),
        ROTARY_WAIT_RECORD.to_vec(),
    ]
}

/// A 0-step motor record used to halt a running BSL rotary stepper on Stop.
pub fn rotary_stop_records(steps_per_rotation: f64) -> [Vec<u8>; 2] {
    rotary_turn_records(0, steps_per_rotation)
}

/// Frame BSL list records into one numbered list packet matching
/// `bsl/native.rs` framing: `fe ff <len BE> <seq> 00 <body...> 00 <check>`.
pub fn frame_list_packet(seq: u8, records: &[&[u8]]) -> Vec<u8> {
    let body_len: usize = records.iter().map(|r| r.len()).sum();
    let size = (6 + body_len + 2).max(20);
    let mut frame = Vec::with_capacity(size);
    frame.extend_from_slice(&[0xfe, 0xff]);
    frame.extend_from_slice(&(size as u16).to_be_bytes());
    frame.push(seq);
    frame.push(0x00);
    for record in records {
        frame.extend_from_slice(record);
    }
    frame.resize(size, 0);
    let end = frame.len() - 2;
    let check = [frame[6], frame[7], frame[end - 2], frame[end - 1]]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    frame[size - 1] = check;
    frame
}

/// Snapshot of BSL board readiness during a rotary turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BslRotaryStatus {
    /// Board `done`/ready flag (true when ready for a new list or finished).
    pub ready: bool,
    /// Board reports idle or ready-between-lists (not running/paused).
    pub idle: bool,
}

/// Result of a BSL rotary turn execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotaryTurnOutcome {
    Completed,
    Cancelled,
}

/// Minimal transport surface needed to execute and interrupt a BSL rotary turn.
pub trait BslRotaryTransport {
    fn status(&mut self) -> Result<BslRotaryStatus, String>;
    fn stop(&mut self) -> Result<(), String>;
    fn allow_run(&mut self) -> Result<(), String>;
    fn send_list(&mut self, transfer: &[u8]) -> Result<(), String>;
    fn elapsed(&self) -> Duration;
    fn pause(&mut self, duration: Duration);
}

/// Grace window to wait for the board to report busy before accepting an
/// immediate idle reading as completion (covers fast turns or boards whose
/// status flips before the first poll).
const START_GRACE: Duration = Duration::from_millis(150);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const IDLE_CONFIRM_POLLS: usize = 50;

/// Execute a BSL rotary turn on `transport`, interruptible by `cancelled`.
///
/// If `cancelled()` triggers while the motor is turning, this immediately sends
/// BSL hardware Stop (`0xaa 0x10 0x00 0x01`), sends a 0-step motor stop record
/// to halt the stepper, issues a final Stop, and confirms the board is idle.
pub fn execute_turn(
    transport: &mut impl BslRotaryTransport,
    steps: i64,
    steps_per_rotation: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<RotaryTurnOutcome, String> {
    if steps == 0 {
        return Ok(RotaryTurnOutcome::Completed);
    }
    if !(steps_per_rotation.is_finite() && steps_per_rotation > 0.0) {
        return Err("Invalid rotary steps-per-rotation setting.".into());
    }
    if cancelled() {
        return Ok(RotaryTurnOutcome::Cancelled);
    }

    let initial = transport.status()?;
    if !initial.ready || !initial.idle {
        return Err("The laser must be ready and idle before turning the rotary.".into());
    }

    let motor = rotary_turn_record(steps, steps_per_rotation);
    let transfer = frame_list_packet(1, &[&motor, &ROTARY_WAIT_RECORD]);

    // Preceded by BSL status commands 0x10 [0, 1] and 0x10 [0, 3].
    transport.stop()?;
    if cancelled() {
        confirm_rotary_idle(transport)?;
        return Ok(RotaryTurnOutcome::Cancelled);
    }
    transport.allow_run()?;
    if cancelled() {
        transport.stop()?;
        confirm_rotary_idle(transport)?;
        return Ok(RotaryTurnOutcome::Cancelled);
    }
    transport.send_list(&transfer)?;

    let top = f64::from(rotary_top(steps_per_rotation));
    let turns = steps.unsigned_abs() as f64 / top / 1.5;
    let timeout = Duration::from_secs_f64(5.0 + turns * 3.0);
    let started = transport.elapsed();
    let mut seen_busy = false;

    loop {
        if cancelled() {
            stop_rotary_motor(transport, steps_per_rotation)?;
            return Ok(RotaryTurnOutcome::Cancelled);
        }
        let status = transport.status()?;
        if !status.ready || !status.idle {
            seen_busy = true;
        } else if seen_busy || transport.elapsed().saturating_sub(started) >= START_GRACE {
            // Confirm clean idle with Stop (also ensures laser outputs stay off).
            transport.stop()?;
            confirm_rotary_idle(transport)?;
            return Ok(RotaryTurnOutcome::Completed);
        }
        if transport.elapsed().saturating_sub(started) >= timeout {
            let _ = stop_rotary_motor(transport, steps_per_rotation);
            return Err("The BSL rotary did not finish turning within its time limit.".into());
        }
        transport.pause(POLL_INTERVAL);
    }
}

/// Immediately halt a BSL rotary turn using hardware Stop + a 0-step motor
/// stop record + final Stop + idle confirmation.
fn stop_rotary_motor(
    transport: &mut impl BslRotaryTransport,
    steps_per_rotation: f64,
) -> Result<(), String> {
    transport.stop()?;
    let zero = rotary_turn_record(0, steps_per_rotation);
    let stop_transfer = frame_list_packet(2, &[&zero, &ROTARY_WAIT_RECORD]);
    let _ = transport.allow_run();
    let _ = transport.send_list(&stop_transfer);
    transport.stop()?;
    confirm_rotary_idle(transport)
}

fn confirm_rotary_idle(transport: &mut impl BslRotaryTransport) -> Result<(), String> {
    for attempt in 0..IDLE_CONFIRM_POLLS {
        if attempt > 0 {
            transport.pause(Duration::from_millis(20));
        }
        let status = transport.status()?;
        if status.ready && status.idle {
            return Ok(());
        }
    }
    Err("The BSL controller did not confirm idle after rotary stop.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn speed_profile_matches_physical_hardware_spec() {
        assert_eq!(rotary_top(3200.0), 1422);
        assert_eq!(rotary_start(1422), 300);
        assert_eq!(rotary_top(400.0), 178);
        assert_eq!(rotary_start(178), 44);
        assert_eq!(rotary_top(100.0), 100);
        assert_eq!(rotary_start(100), 25);
        assert_eq!(rotary_top(100_000.0), 10_000);
        assert_eq!(rotary_start(10_000), 300);
    }

    #[test]
    fn motor_record_and_packet_match_cox_hardware_recording_byte_for_byte() {
        // Verify exact byte match against ComMarker COX hardware test (with start=500
        // patched in as in the reference recording, and also unpatched start=300).
        let cw = rotary_turn_record(3200, 5333.33);
        let ccw = rotary_turn_record(-3200, 5333.33);
        assert_eq!(cw[4], 1); // CW
        assert_eq!(ccw[4], 0); // CCW
        assert_eq!(&cw[6..10], &3200u32.to_be_bytes());
        assert_eq!(&ccw[6..10], &3200u32.to_be_bytes()); // unsigned magnitude, never bit 31!
        assert_eq!(&cw[14..16], &300u16.to_be_bytes());
        assert_eq!(&cw[16..18], &2370u16.to_be_bytes());

        let mut cw_tried = cw;
        cw_tried[14..16].copy_from_slice(&500u16.to_be_bytes());
        assert_eq!(
            frame_list_packet(1, &[&cw_tried, &ROTARY_WAIT_RECORD]),
            hex("fe ff 00 2c 01 00 \
                 03 a0 1c 00 01 00 00 00 0c 80 00 00 00 00 01 f4 09 42 \
                 ff 00 00 19 00 ff 12 c0 14 00 \
                 0a 00 08 00 00 00 07 d0 \
                 00 7a")
        );

        let mut ccw_tried = ccw;
        ccw_tried[14..16].copy_from_slice(&500u16.to_be_bytes());
        assert_eq!(
            frame_list_packet(1, &[&ccw_tried, &ROTARY_WAIT_RECORD]),
            hex("fe ff 00 2c 01 00 \
                 03 a0 1c 00 00 00 00 00 0c 80 00 00 00 00 01 f4 09 42 \
                 ff 00 00 19 00 ff 12 c0 14 00 \
                 0a 00 08 00 00 00 07 d0 \
                 00 7a")
        );
    }

    #[test]
    fn negative_steps_never_set_bit_31_and_large_counts_clamp_cleanly() {
        let rec = rotary_turn_record(-1, 3200.0);
        assert_eq!(rec[4], 0);
        assert_eq!(u32::from_be_bytes(rec[6..10].try_into().unwrap()), 1);

        let huge = rotary_turn_record(-(u64::from(u32::MAX) as i64 + 500), 3200.0);
        assert_eq!(huge[4], 0);
        assert_eq!(
            u32::from_be_bytes(huge[6..10].try_into().unwrap()),
            u32::MAX
        );
    }

    struct FakeBsl {
        events: Vec<String>,
        sent_lists: Vec<Vec<u8>>,
        statuses: VecDeque<BslRotaryStatus>,
        now: Duration,
    }

    impl FakeBsl {
        fn new(statuses: impl IntoIterator<Item = BslRotaryStatus>) -> Self {
            Self {
                events: Vec::new(),
                sent_lists: Vec::new(),
                statuses: statuses.into_iter().collect(),
                now: Duration::ZERO,
            }
        }
    }

    impl BslRotaryTransport for FakeBsl {
        fn status(&mut self) -> Result<BslRotaryStatus, String> {
            self.events.push("status".into());
            Ok(self.statuses.pop_front().unwrap_or(BslRotaryStatus {
                ready: true,
                idle: true,
            }))
        }
        fn stop(&mut self) -> Result<(), String> {
            self.events.push("stop".into());
            Ok(())
        }
        fn allow_run(&mut self) -> Result<(), String> {
            self.events.push("allow_run".into());
            Ok(())
        }
        fn send_list(&mut self, transfer: &[u8]) -> Result<(), String> {
            self.events.push("send_list".into());
            self.sent_lists.push(transfer.to_vec());
            Ok(())
        }
        fn elapsed(&self) -> Duration {
            self.now
        }
        fn pause(&mut self, duration: Duration) {
            self.now += duration;
        }
    }

    #[test]
    fn execute_turn_sends_before_motor_record_and_waits_for_idle() {
        let idle = BslRotaryStatus {
            ready: true,
            idle: true,
        };
        let busy = BslRotaryStatus {
            ready: false,
            idle: false,
        };
        let mut fake = FakeBsl::new([idle, busy, busy, idle, idle]);
        let outcome = execute_turn(&mut fake, 640, 3200.0, &|| false).unwrap();
        assert_eq!(outcome, RotaryTurnOutcome::Completed);
        assert_eq!(fake.sent_lists.len(), 1);
        assert_eq!(
            &fake.events[..5],
            &["status", "stop", "allow_run", "send_list", "status"]
        );
        assert_eq!(fake.events.last().unwrap(), "status");
    }

    #[test]
    fn cancel_mid_turn_sends_hardware_stop_and_zero_step_motor_stop() {
        let idle = BslRotaryStatus {
            ready: true,
            idle: true,
        };
        let busy = BslRotaryStatus {
            ready: false,
            idle: false,
        };
        let mut fake = FakeBsl::new([idle, busy, busy, idle]);
        let checks = Cell::new(0usize);
        let outcome = execute_turn(&mut fake, 3200, 3200.0, &|| {
            let n = checks.get() + 1;
            checks.set(n);
            n >= 4 // cancel after first busy poll
        })
        .unwrap();
        assert_eq!(outcome, RotaryTurnOutcome::Cancelled);
        // First list is the 3200-step turn; second list is the 0-step motor stop!
        assert_eq!(fake.sent_lists.len(), 2);
        let stop_pkt = &fake.sent_lists[1];
        assert_eq!(&stop_pkt[6..8], &[0x03, 0xa0]);
        assert_eq!(&stop_pkt[12..16], &[0, 0, 0, 0]); // 0 steps!
        assert!(fake.events.iter().filter(|e| e.as_str() == "stop").count() >= 3);
    }

    #[test]
    fn zero_step_turn_is_a_noop() {
        let mut fake = FakeBsl::new([]);
        assert_eq!(
            execute_turn(&mut fake, 0, 3200.0, &|| false).unwrap(),
            RotaryTurnOutcome::Completed
        );
        assert!(fake.events.is_empty());
        assert!(fake.sent_lists.is_empty());
    }
}
