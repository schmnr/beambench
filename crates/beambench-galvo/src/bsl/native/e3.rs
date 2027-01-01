//! Separate from session state and the job encoder. The units of the 16-bit
//! buffer field and the meaning of the activity flags are not verified.
use super::{ControlPipe, STATUS_REQUEST, StatusReply, discard_old_replies};
use crate::usb_identity::{GalvoUsbBoardHint, GalvoUsbIdentity};
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
pub struct Status {
    pub activity: u8,
    pub flag: u8,
    pub buffer_word: u16,
}

pub(crate) fn matches(board: &GalvoUsbIdentity, port: &str) -> bool {
    board.hint == GalvoUsbBoardHint::BslIdentificationOnly
        && (board.vendor_id, board.product_id) == (0x7580, 0x0101)
        && board.product.as_deref() == Some("BSL-LASER")
        && !board.bus_id.is_empty()
        && !board.port_numbers.is_empty()
        && board.port_path() == port
}

/// The category is safe to share. The USB driver's detail stays local.
#[derive(Debug, Clone, Copy)]
pub enum Failure {
    Busy,
    Rescan,
    Open,
    Drain,
    Write,
    Read,
    Reply,
}

pub type StatusResult = Result<Status, (Failure, String)>;

/// Do not send setup, fallback or recovery commands, even on a timeout.
pub(super) fn read_once(pipe: &mut impl ControlPipe) -> StatusResult {
    discard_old_replies(pipe).map_err(|e| (Failure::Drain, e))?;
    pipe.send(&STATUS_REQUEST)
        .map_err(|e| (Failure::Write, format!("E3 status request failed: {e}")))?;
    let frame = pipe
        .receive()
        .map_err(|e| (Failure::Read, format!("E3 status read failed: {e}")))?;
    decode(&frame).map_err(|reason| {
        (
            Failure::Reply,
            format!("Unexpected E3 status reply: {reason}"),
        )
    })
}

pub fn decode(frame: &[u8]) -> Result<Status, &'static str> {
    StatusReply::validate_envelope(frame)?;
    Ok(Status {
        activity: frame[10],
        flag: frame[18],
        buffer_word: u16::from_be_bytes([frame[20], frame[21]]),
    })
}

/// Timing preview only. No percent-power conversion or marking instructions.
#[derive(Debug, PartialEq, Serialize)]
pub struct Timing {
    pub period_ticks: u32,
    pub high_ticks: u32,
}

pub fn timing(khz: f64, width_us: f64) -> Result<Timing, &'static str> {
    use crate::bsl::pulses::{sdk_high_ticks, sdk_period_ticks};
    if !(40.0..=200.0).contains(&khz) || !(1.0..=20.0).contains(&width_us) {
        return Err("outside_range");
    }
    let period_ticks = sdk_period_ticks(1000.0 / khz);
    let high_ticks = sdk_high_ticks(width_us);
    // Reject rather than silently shorten a requested Q-switch pulse.
    if width_us * khz > 900.0 || high_ticks * 10 > period_ticks * 9 {
        return Err("pulse_too_long");
    }
    Ok(Timing {
        period_ticks,
        high_ticks,
    })
}

/// Offline comparison with a 10W lift trace. The sign is the motor count
/// direction, not a command. Neither limits nor focus height are known.
pub fn lift_counts(delta_mm: f64) -> Result<i32, &'static str> {
    if !(-5.0..=5.0).contains(&delta_mm) {
        return Err("outside_range");
    }
    Ok((-1600.0 * delta_mm).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn q_switch_timing_is_in_microseconds_and_never_clamped() {
        assert_eq!(
            timing(40., 5.).unwrap(),
            Timing {
                period_ticks: 1200,
                high_ticks: 240
            }
        );
        assert_eq!(
            timing(200., 4.5).unwrap(),
            Timing {
                period_ticks: 240,
                high_ticks: 216
            }
        );
        assert!(timing(40., 20.).is_ok());
        for (f, q) in [
            (39., 1.),
            (201., 1.),
            (40., 0.),
            (40., 21.),
            (200., 4.501),
            (50., 19.),
            (f64::NAN, 1.),
            (40., f64::INFINITY),
        ] {
            assert!(timing(f, q).is_err());
        }
        // 432.9 ticks of on time round to 433, above 90% of 481 ticks.
        assert!(timing(99.79, 9.017).is_err());
    }

    #[test]
    fn signed_lift_comparison_is_bounded_by_the_observed_travel() {
        assert_eq!(lift_counts(5.), Ok(-8000));
        assert_eq!(lift_counts(-5.), Ok(8000));
        assert_eq!(lift_counts(0.5), Ok(-800));
        assert!(lift_counts(5.1).is_err());
        assert!(lift_counts(f64::NAN).is_err());
    }
}
