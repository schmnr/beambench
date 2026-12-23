//! Generic BSL galvo downward Z-axis stepping (`03 a0`) and depth-stretch
//! planning for non-G3 BSL boards.
//!
//! Adapted from PiLight `crates/core/src/galvo_z.rs` and `crates/core/src/bsl.rs`
//! (commit `1aed62f`), Copyright (c) 2026 PiLight Developers, licensed under
//! the MIT License.
//!
//! The BSL `03 a0` Z-axis motor record was hardware-recorded for downward
//! motion only (lowering the scan head toward the material). Upward moves are
//! never sent through this primitive, and total downward travel is strictly
//! capped at [`MAX_DOWN_MM`] (`20.0` mm) regardless of profile configuration.

use std::time::Duration;

use beambench_core::galvo::GalvoZAxisConfig;

use super::rotary::{BslRotaryTransport, ROTARY_WAIT_RECORD, RotaryTurnOutcome, frame_list_packet};

/// Strict maximum downward Z travel per job or manual step in millimetres.
pub const MAX_DOWN_MM: f64 = 20.0;
/// Estimated time per Z step between stretches, in seconds.
pub const STEP_ESTIMATE_SECS: f64 = 0.6;
/// Speed and ramp tail bytes `d[10..24]` of the hardware-recorded `03 a0` Z move.
const Z_MOTOR_PARAMS: [u8; 14] = [
    0x07, 0xd0, 0x27, 0x10, 0xff, 0x00, 0x00, 0x19, 0x00, 0xff, 0x12, 0xc0, 0x14, 0x00,
];
const START_GRACE: Duration = Duration::from_millis(150);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const IDLE_CONFIRM_POLLS: usize = 50;

/// Encode the 28-byte `03 a0` downward Z-axis motor record (4-byte header +
/// 24-byte payload) with big-endian `u16` `steps` in payload bytes `8..10`.
pub fn z_down_record(steps: u16) -> [u8; 28] {
    let mut rec = [0u8; 28];
    rec[0] = 0x03;
    rec[1] = 0xa0;
    rec[2..4].copy_from_slice(&28u16.to_le_bytes());

    let d = &mut rec[4..28];
    d[8..10].copy_from_slice(&steps.to_be_bytes());
    d[10..24].copy_from_slice(&Z_MOTOR_PARAMS);
    rec
}

/// Frame a single downward Z-axis move packet (`03 a0` + `0a 00` wait) matching
/// the recorded BSL wire format.
pub fn z_down_packet(seq: u8, steps: u16) -> Vec<u8> {
    let motor = z_down_record(steps);
    frame_list_packet(seq, &[&motor, &ROTARY_WAIT_RECORD])
}

/// Effective downward travel limit in millimetres: never exceeds [`MAX_DOWN_MM`].
pub fn effective_max_down_mm(configured_max_travel_mm: f64) -> f64 {
    if configured_max_travel_mm.is_finite() && configured_max_travel_mm > 0.0 {
        configured_max_travel_mm.min(MAX_DOWN_MM)
    } else {
        MAX_DOWN_MM
    }
}

/// Validate one downward Z-axis transition from `current_down_mm` to
/// `target_down_mm`. Refuses upward motion and enforces the strict
/// `min(max_travel_mm, MAX_DOWN_MM)` safety cap. Returns the positive downward
/// delta in millimetres.
pub fn validate_downward_z_step(
    current_down_mm: f64,
    target_down_mm: f64,
    max_travel_mm: f64,
) -> Result<f64, String> {
    if !current_down_mm.is_finite() || !target_down_mm.is_finite() || current_down_mm < -1e-9 {
        return Err("Invalid Z-axis depth value.".into());
    }
    if target_down_mm < -1e-9 || target_down_mm < current_down_mm - 1e-9 {
        return Err(format!(
            "Generic BSL Z-stepping supports downward moves only (requested {:.2} mm from {:.2} mm). Raise the head manually on the column.",
            target_down_mm, current_down_mm
        ));
    }
    let limit = effective_max_down_mm(max_travel_mm);
    if target_down_mm > limit + 1e-9 {
        return Err(format!(
            "Requested Z drop of {:.2} mm exceeds the safe downward travel limit of {:.1} mm.",
            target_down_mm, limit
        ));
    }
    Ok((target_down_mm - current_down_mm).max(0.0))
}

/// A contiguous index range `[start, end)` of strokes/sections sharing one
/// focus depth `depth_mm` below the job's starting focus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZDepthStretch {
    pub start: usize,
    pub end: usize,
    pub depth_mm: f64,
    /// Downward step in millimetres to execute before this stretch (`0.0` for
    /// a stretch at the starting height).
    pub delta_down_mm: f64,
}

/// Group an ordered sequence of stroke depths (`focus_drop_mm`) into contiguous
/// downward-only stretches. Refuses any upward transition or depth exceeding
/// `min(max_travel_mm, MAX_DOWN_MM)`.
pub fn plan_downward_z_stretches(
    depths_mm: &[f64],
    max_travel_mm: f64,
) -> Result<Vec<ZDepthStretch>, String> {
    let mut out: Vec<ZDepthStretch> = Vec::new();
    let mut current_down = 0.0_f64;

    for (idx, &depth) in depths_mm.iter().enumerate() {
        let delta = validate_downward_z_step(current_down, depth, max_travel_mm)?;
        if let Some(last) = out.last_mut()
            && (depth - last.depth_mm).abs() <= 1e-9
        {
            last.end = idx + 1;
            continue;
        }
        out.push(ZDepthStretch {
            start: idx,
            end: idx + 1,
            depth_mm: depth,
            delta_down_mm: delta,
        });
        current_down = depth;
    }

    Ok(out)
}

/// Split a total motor step count into `<= u16::MAX` chunks so every `03 a0`
/// record stays inside its 16-bit wire field without truncation.
pub fn chunk_z_steps(total_steps: u64) -> Vec<u16> {
    let mut remaining = total_steps;
    let mut chunks = Vec::new();
    while remaining > 0 {
        let take = remaining.min(u64::from(u16::MAX)) as u16;
        chunks.push(take);
        remaining -= u64::from(take);
    }
    chunks
}

/// Execute a downward-only BSL `03 a0` Z-axis step of `down_mm` millimetres on
/// `transport`, interruptible by `cancelled`.
pub fn execute_z_down(
    transport: &mut impl BslRotaryTransport,
    down_mm: f64,
    config: &GalvoZAxisConfig,
    cancelled: &dyn Fn() -> bool,
) -> Result<RotaryTurnOutcome, String> {
    if !config.enabled {
        return Err("Galvo motorized Z-axis is not enabled on this profile.".into());
    }
    config.validate().map_err(|e| e.to_string())?;
    let validated_mm = validate_downward_z_step(0.0, down_mm, config.max_travel_mm)?;
    if validated_mm <= 1e-9 {
        return Ok(RotaryTurnOutcome::Completed);
    }
    let total_steps = (validated_mm * config.steps_per_mm).round() as u64;
    if total_steps == 0 {
        return Ok(RotaryTurnOutcome::Completed);
    }
    if cancelled() {
        return Ok(RotaryTurnOutcome::Cancelled);
    }

    let initial = transport.status()?;
    if !initial.ready || !initial.idle {
        return Err("The laser must be ready and idle before moving the Z axis.".into());
    }

    let chunks = chunk_z_steps(total_steps);
    let mut seq: u8 = 1;
    for steps in chunks {
        if cancelled() {
            return Ok(RotaryTurnOutcome::Cancelled);
        }
        let transfer = z_down_packet(seq, steps);
        seq = if seq >= 0x7f { 1 } else { seq + 1 };

        transport.stop()?;
        if cancelled() {
            confirm_z_idle(transport)?;
            return Ok(RotaryTurnOutcome::Cancelled);
        }
        transport.allow_run()?;
        if cancelled() {
            transport.stop()?;
            confirm_z_idle(transport)?;
            return Ok(RotaryTurnOutcome::Cancelled);
        }
        transport.send_list(&transfer)?;

        let timeout = Duration::from_secs_f64(5.0 + f64::from(steps) / 2000.0 * 2.0);
        let started = transport.elapsed();
        let mut seen_busy = false;

        loop {
            if cancelled() {
                stop_z_motor(transport)?;
                return Ok(RotaryTurnOutcome::Cancelled);
            }
            let status = transport.status()?;
            if !status.ready || !status.idle {
                seen_busy = true;
            } else if seen_busy || transport.elapsed().saturating_sub(started) >= START_GRACE {
                transport.stop()?;
                confirm_z_idle(transport)?;
                break;
            }
            if transport.elapsed().saturating_sub(started) >= timeout {
                let _ = stop_z_motor(transport);
                return Err("The BSL Z axis did not finish moving within its time limit.".into());
            }
            transport.pause(POLL_INTERVAL);
        }
    }

    Ok(RotaryTurnOutcome::Completed)
}

fn stop_z_motor(transport: &mut impl BslRotaryTransport) -> Result<(), String> {
    transport.stop()?;
    let stop_transfer = z_down_packet(2, 0);
    let _ = transport.allow_run();
    let _ = transport.send_list(&stop_transfer);
    transport.stop()?;
    confirm_z_idle(transport)
}

fn confirm_z_idle(transport: &mut impl BslRotaryTransport) -> Result<(), String> {
    for attempt in 0..IDLE_CONFIRM_POLLS {
        if attempt > 0 {
            transport.pause(Duration::from_millis(20));
        }
        let status = transport.status()?;
        if status.ready && status.idle {
            return Ok(());
        }
    }
    Err("The BSL controller did not confirm idle after Z-axis stop.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::rotary::BslRotaryStatus;
    use std::cell::Cell;
    use std::collections::VecDeque;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn z_down_packet_matches_cox_hardware_recording_byte_for_byte() {
        // Recorded move: 15.6 mm closer at 800 steps/mm = 12,480 steps (0x30c0), seq 0x0a.
        assert_eq!(
            z_down_packet(0x0a, 12_480),
            hex("fe ff 00 2c 0a 00 \
                 03 a0 1c 00 00 00 00 00 00 00 00 00 30 c0 \
                 07 d0 27 10 ff 00 00 19 00 ff 12 c0 14 00 \
                 0a 00 08 00 00 00 07 d0 \
                 00 7a")
        );
    }

    #[test]
    fn stretches_group_same_depth_and_enforce_downward_only_and_20mm_cap() {
        let stretches = plan_downward_z_stretches(&[0.0, 0.0, 0.05, 0.05, 0.1], 20.0).unwrap();
        assert_eq!(stretches.len(), 3);
        assert_eq!((stretches[0].start, stretches[0].end), (0, 2));
        assert!((stretches[0].delta_down_mm - 0.0).abs() < 1e-9);
        assert_eq!((stretches[1].start, stretches[1].end), (2, 4));
        assert!((stretches[1].delta_down_mm - 0.05).abs() < 1e-9);
        assert_eq!((stretches[2].start, stretches[2].end), (4, 5));
        assert!((stretches[2].delta_down_mm - 0.05).abs() < 1e-9);

        // Upward moves refused.
        assert!(plan_downward_z_stretches(&[0.0, 0.5, 0.0], 20.0).is_err());
        assert!(plan_downward_z_stretches(&[-0.5], 20.0).is_err());

        // Strict MAX_DOWN_MM = 20.0 cap even if profile max_travel_mm is larger.
        assert!(plan_downward_z_stretches(&[0.0, 20.0], 50.0).is_ok());
        assert!(plan_downward_z_stretches(&[0.0, 20.5], 50.0).is_err());
        // Lower profile max_travel_mm is also honored.
        assert!(plan_downward_z_stretches(&[0.0, 5.5], 5.0).is_err());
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
    fn execute_z_down_sends_record_and_handles_cancel_and_limits() {
        let idle = BslRotaryStatus {
            ready: true,
            idle: true,
        };
        let busy = BslRotaryStatus {
            ready: false,
            idle: false,
        };
        let cfg = GalvoZAxisConfig {
            enabled: true,
            steps_per_mm: 800.0,
            reverse: false,
            max_travel_mm: 20.0,
        };

        // Normal 1 mm downward move -> 800 steps (0x0320).
        let mut fake = FakeBsl::new([idle, busy, idle, idle]);
        let outcome = execute_z_down(&mut fake, 1.0, &cfg, &|| false).unwrap();
        assert_eq!(outcome, RotaryTurnOutcome::Completed);
        assert_eq!(fake.sent_lists.len(), 1);
        assert_eq!(&fake.sent_lists[0][6..8], &[0x03, 0xa0]);
        assert_eq!(&fake.sent_lists[0][18..20], &800u16.to_be_bytes());

        // Refuses upward or > 20 mm.
        assert!(execute_z_down(&mut fake, -1.0, &cfg, &|| false).is_err());
        assert!(execute_z_down(&mut fake, 21.0, &cfg, &|| false).is_err());

        // Cancel mid-move issues 0-step halt record.
        let mut fake_cancel = FakeBsl::new([idle, busy, busy, idle]);
        let checks = Cell::new(0usize);
        let outcome = execute_z_down(&mut fake_cancel, 5.0, &cfg, &|| {
            let n = checks.get() + 1;
            checks.set(n);
            n >= 5 // cancel during busy poll after send_list
        })
        .unwrap();
        assert_eq!(outcome, RotaryTurnOutcome::Cancelled);
        assert_eq!(fake_cancel.sent_lists.len(), 2);
        assert_eq!(&fake_cancel.sent_lists[1][18..20], &[0, 0]);
    }
}
