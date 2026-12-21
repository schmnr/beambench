//! JCZ LMC extra-axis rotary command encoding and position decoding.
//!
//! Adapted from PiLight `crates/core/src/jcz.rs` (commit `1aed62f`),
//! Copyright (c) 2026 PiLight Developers, licensed under the MIT License.
//!
//! Uses JCZ extra-axis opcodes:
//! - `SetAxisMotionParam` (`0x0026`): `[start, top, 0, 0, 0]`
//! - `SetAxisOriginParam` (`0x0027`): `[100, 0, 0, 0, 0]` (acceleration time)
//! - `MoveAxisTo` (`0x0029`): absolute position `pos = -cumulative_steps`
//!   (negated to match the BSL direction convention), encoded as sign-magnitude
//!   with bit 31 as the sign bit (`|pos| <= 0x7fff_ffff`)
//! - `GetAxisPos` (`0x002A`): reads the board's current axis position words
//! - Polls `STATUS_AXIS` (`0x0040`) while moving, interruptible by
//!   `StopExecute` (`0x001F`).

use crate::bsl::rotary::{rotary_start, rotary_top};

use super::protocol::{COMMAND_SIZE, JczReply, SingleCommand, encode_single};

/// Acceleration parameter sent in `SetAxisOriginParam` (`0x0027`).
pub const AXIS_ACCEL_TIME: u16 = 100;

/// Largest magnitude a sign-magnitude 32-bit `MoveAxisTo` word can carry.
pub const MAX_AXIS_POSITION: u64 = 0x7fff_ffff;

/// Encode a sign-magnitude 32-bit axis coordinate into `[low16, high16]` words.
/// Bit 31 (`0x8000` in the high word) indicates a negative coordinate.
pub fn encode_axis_position(pos: i64) -> Result<[u16; 2], String> {
    let magnitude = pos.unsigned_abs();
    if magnitude > MAX_AXIS_POSITION {
        return Err("The rotary would have to turn too far for the JCZ board.".into());
    }
    let word = if pos < 0 {
        (magnitude as u32) | 0x8000_0000
    } else {
        magnitude as u32
    };
    Ok([word as u16, (word >> 16) as u16])
}

/// Decode a sign-magnitude 32-bit axis coordinate from `[low16, high16]` words.
pub fn decode_axis_position(low: u16, high: u16) -> i64 {
    let word = u32::from(low) | (u32::from(high) << 16);
    let magnitude = i64::from(word & 0x7fff_ffff);
    if word & 0x8000_0000 != 0 {
        -magnitude
    } else {
        magnitude
    }
}

/// Parse the board's initial axis position from a `GetAxisPos` (`0x002A`) reply.
/// If the board reports zero in both position words (`reply.0[1]` and
/// `reply.0[2]`), returns `0`; otherwise returns `fallback`.
pub fn initial_axis_position(reply: Option<JczReply>, fallback: i64) -> i64 {
    match reply {
        Some(r) if r.0[1] == 0 && r.0[2] == 0 => 0,
        _ => fallback,
    }
}

/// Build the three 12-byte commands to move the JCZ rotary axis to
/// `cumulative_steps` (in BSL direction convention — negated on the wire for
/// JCZ) at the ~2.5 s/turn speed profile.
pub fn rotary_move_commands(
    cumulative_steps: i64,
    steps_per_rotation: f64,
) -> Result<[(SingleCommand, [u16; 5]); 3], String> {
    if !(steps_per_rotation.is_finite() && steps_per_rotation > 0.0) {
        return Err("Invalid rotary steps-per-rotation setting.".into());
    }
    // JCZ turns opposite to BSL for the same sign, so negate on the wire.
    let wire_pos = cumulative_steps
        .checked_neg()
        .ok_or_else(|| "The rotary would have to turn too far for the JCZ board.".to_string())?;
    let [lo, hi] = encode_axis_position(wire_pos)?;
    let top = rotary_top(steps_per_rotation);
    let start = rotary_start(top);
    Ok([
        (SingleCommand::SetAxisMotionParam, [start, top, 0, 0, 0]),
        (
            SingleCommand::SetAxisOriginParam,
            [AXIS_ACCEL_TIME, 0, 0, 0, 0],
        ),
        (SingleCommand::MoveAxisTo, [lo, hi, 0, 0, 0]),
    ])
}

/// Encode the three JCZ rotary move commands as raw 12-byte wire buffers.
pub fn encode_rotary_move(
    cumulative_steps: i64,
    steps_per_rotation: f64,
) -> Result<[[u8; COMMAND_SIZE]; 3], String> {
    let [(c0, a0), (c1, a1), (c2, a2)] =
        rotary_move_commands(cumulative_steps, steps_per_rotation)?;
    Ok([
        encode_single(c0, &a0),
        encode_single(c1, &a1),
        encode_single(c2, &a2),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jcz::protocol::encode_words;

    #[test]
    fn rotary_move_matches_reference_wire_encoding() {
        let [speed, accel, go] = encode_rotary_move(-3200, 3200.0).unwrap();
        assert_eq!(speed, encode_words(0x0026, &[300, 1422, 0, 0, 0]));
        assert_eq!(accel, encode_words(0x0027, &[100, 0, 0, 0, 0]));
        assert_eq!(go, encode_words(0x0029, &[3200, 0, 0, 0, 0]));

        // Positive cumulative steps -> negated -> negative wire position (bit 31 set).
        assert_eq!(
            encode_rotary_move(5, 3200.0).unwrap()[2],
            encode_words(0x0029, &[5, 0x8000, 0, 0, 0])
        );
        // Multi-word magnitude (> 65535).
        assert_eq!(
            encode_rotary_move(-70_000, 3200.0).unwrap()[2],
            encode_words(0x0029, &[0x1170, 1, 0, 0, 0])
        );
        assert_eq!(
            encode_rotary_move(70_000, 3200.0).unwrap()[2],
            encode_words(0x0029, &[0x1170, 0x8001, 0, 0, 0])
        );
    }

    #[test]
    fn rejects_positions_exceeding_sign_magnitude_31_bit_limit() {
        assert!(encode_axis_position(0x7fff_ffff).is_ok());
        assert!(encode_axis_position(-0x7fff_ffff).is_ok());
        assert!(encode_axis_position(0x8000_0000).is_err());
        assert!(encode_axis_position(-0x8000_0000).is_err());
        assert!(rotary_move_commands(0x8000_0000, 3200.0).is_err());
        assert!(rotary_move_commands(i64::MIN, 3200.0).is_err());
    }

    #[test]
    fn sign_magnitude_round_trips_for_positive_zero_and_negative() {
        for pos in [
            0,
            1,
            -1,
            3200,
            -3200,
            70_000,
            -70_000,
            0x7fff_ffff,
            -0x7fff_ffff,
        ] {
            let [lo, hi] = encode_axis_position(pos).unwrap();
            assert_eq!(decode_axis_position(lo, hi), pos);
        }
    }
}
