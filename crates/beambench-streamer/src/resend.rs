//! Decides whether lines the laser lost can be sent again without risk.
//!
//! The reported head position must prove that none of the lost lines ran.
//! When in doubt, refuse.

use std::time::Duration;

use beambench_common::machine::MachineStatus;
use beambench_grbl::modal::{LineEnd, is_plain_motion_line};

use crate::engine::SentLine;

/// Line the controller must reject, taking with it any part of a lost line
/// still in its buffer. Its `S0` keeps the laser off on firmware that
/// ignores `#`.
pub(crate) const FLUSH_LINE: &str = "S0#S0#";
pub(crate) const MAX_RESEND_ATTEMPTS: u8 = 3;
pub(crate) const FLUSH_REPLY_TIMEOUT: Duration = Duration::from_secs(2);

const DEFAULT_TOLERANCE_MM: f64 = 0.03;
const MIN_TOLERANCE_MM: f64 = 0.01;
const MAX_TOLERANCE_MM: f64 = 0.05;
const MM_PER_INCH: f64 = 25.4;

/// How far the reported position may differ from an expected one: 1.5 motor
/// steps, using the coarser axis, clamped to 0.01..=0.05 mm.
pub(crate) fn position_tolerance_mm(steps_x: Option<f64>, steps_y: Option<f64>) -> f64 {
    let known = |s: Option<f64>| s.filter(|v| v.is_finite() && *v > 0.0).map(|v| 1.5 / v);
    let tolerance = match (known(steps_x), known(steps_y)) {
        (Some(x), Some(y)) => x.max(y),
        (Some(v), None) | (None, Some(v)) => v,
        (None, None) => DEFAULT_TOLERANCE_MM,
    };
    tolerance.clamp(MIN_TOLERANCE_MM, MAX_TOLERANCE_MM)
}

/// The status work position in millimetres, or why it cannot be trusted.
pub(crate) fn reported_position_mm(
    status: &MachineStatus,
    work_position_valid: bool,
    report_units_setting: Option<f64>,
) -> Result<LineEnd, &'static str> {
    if !work_position_valid {
        return Err("work position not valid");
    }
    let factor = match report_units_setting {
        Some(0.0) => 1.0,
        Some(1.0) => MM_PER_INCH,
        _ => return Err("report units unknown"),
    };
    let end = LineEnd {
        x: status.work_position.x * factor,
        y: status.work_position.y * factor,
    };
    if !status.work_position.x.is_finite()
        || !status.work_position.y.is_finite()
        || !is_finite_end(&end)
    {
        return Err("work position not valid");
    }
    Ok(end)
}

fn is_finite_end(end: &LineEnd) -> bool {
    end.x.is_finite() && end.y.is_finite()
}

/// Why the unacknowledged lines must not be resent, or `None` if they may be.
pub(crate) fn resend_refusal(
    last_acked: Option<LineEnd>,
    unacked: &[&SentLine],
    position: LineEnd,
    tolerance_mm: f64,
) -> Option<String> {
    if let Some(line) = unacked.iter().find(|l| !is_plain_motion_line(&l.text)) {
        return Some(format!("line not plain: {}", line.text));
    }
    let unknown = || Some("end point unknown".to_string());
    let Some(last) = last_acked else {
        return unknown();
    };
    if !is_finite_end(&last) {
        return unknown();
    }
    let mut ends = Vec::with_capacity(unacked.len());
    for line in unacked {
        match line.end {
            Some(end) if is_finite_end(&end) => ends.push(end),
            _ => return unknown(),
        }
    }
    if !is_finite_end(&position) || !tolerance_mm.is_finite() {
        return Some("work position not valid".to_string());
    }
    if !within_tolerance(position, last, tolerance_mm) {
        return Some("head not at the last acknowledged end point".to_string());
    }
    if ends
        .iter()
        .skip_while(|end| **end == last)
        .any(|end| within_tolerance(*end, position, tolerance_mm))
    {
        return Some("a lost line may have run".to_string());
    }
    None
}

/// True when `a` and `b` are within the tolerance on both X and Y. Any
/// non-finite value makes it false.
pub(crate) fn within_tolerance(a: LineEnd, b: LineEnd, tolerance_mm: f64) -> bool {
    (a.x - b.x).abs() <= tolerance_mm && (a.y - b.y).abs() <= tolerance_mm
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::machine::MachinePosition;

    fn p(x: f64, y: f64) -> LineEnd {
        LineEnd { x, y }
    }

    fn line(text: &str, end: Option<LineEnd>) -> SentLine {
        SentLine {
            text: text.to_string(),
            end,
            holds_beam_on: false,
        }
    }

    fn refs(lines: &[SentLine]) -> Vec<&SentLine> {
        lines.iter().collect()
    }

    fn report_108_lines() -> Vec<SentLine> {
        let y = 47.412;
        [
            ("G1 X60.594 S0", 60.594),
            ("G1 X60.694 S500", 60.694),
            ("G1 X60.794 S0", 60.794),
            ("G1 X60.994 S500", 60.994),
            ("G1 X61.094 S0", 61.094),
            ("G1 X61.694 S500", 61.694),
            ("G1 X61.794 S0", 61.794),
            ("G1 X61.894 S500", 61.894),
        ]
        .iter()
        .map(|(t, x)| line(t, Some(p(*x, y))))
        .collect()
    }

    #[test]
    fn tolerance_follows_motor_steps_and_is_clamped() {
        assert_eq!(position_tolerance_mm(Some(100.0), Some(100.0)), 0.015);
        assert_eq!(position_tolerance_mm(Some(80.0), Some(160.0)), 0.01875);
        assert_eq!(position_tolerance_mm(Some(1000.0), Some(1000.0)), 0.01);
        assert_eq!(position_tolerance_mm(Some(10.0), Some(10.0)), 0.05);
        assert_eq!(position_tolerance_mm(None, None), 0.03);
    }

    #[test]
    fn tolerance_uses_the_known_axis_and_ignores_bad_values() {
        assert_eq!(position_tolerance_mm(Some(100.0), None), 0.015);
        assert_eq!(position_tolerance_mm(None, Some(100.0)), 0.015);
        assert_eq!(position_tolerance_mm(Some(0.0), Some(-5.0)), 0.03);
        assert_eq!(position_tolerance_mm(Some(f64::NAN), None), 0.03);
    }

    #[test]
    fn report_108_is_allowed() {
        let lost = report_108_lines();
        assert_eq!(
            resend_refusal(
                Some(p(60.494, 47.412)),
                &refs(&lost),
                p(60.497, 47.412),
                0.03
            ),
            None
        );
    }

    #[test]
    fn oks_lost_instead_is_refused() {
        let lost = report_108_lines();
        assert_eq!(
            resend_refusal(
                Some(p(60.494, 47.412)),
                &refs(&lost),
                p(61.894, 47.412),
                0.03
            )
            .as_deref(),
            Some("head not at the last acknowledged end point")
        );
    }

    #[test]
    fn leading_lines_ending_where_the_head_is_are_harmless() {
        let lost = [
            line("S0", Some(p(60.0, 1.0))),
            line("G1 X61 S500", Some(p(61.0, 1.0))),
        ];
        assert_eq!(
            resend_refusal(Some(p(60.0, 1.0)), &refs(&lost), p(60.0, 1.0), 0.03),
            None
        );
    }

    #[test]
    fn a_later_line_ending_near_the_head_is_refused() {
        let lost = [
            line("G1 X61 S0", Some(p(61.0, 1.0))),
            line("G1 X60.01 S500", Some(p(60.01, 1.0))),
        ];
        assert_eq!(
            resend_refusal(Some(p(60.0, 1.0)), &refs(&lost), p(60.0, 1.0), 0.03).as_deref(),
            Some("a lost line may have run")
        );
    }

    #[test]
    fn a_later_line_returning_exactly_to_the_last_end_is_refused() {
        // Only the leading run of lines ending exactly at the last
        // acknowledged end is harmless. A later one ending there may have
        // run after the line before it, bringing the head back.
        let y = 47.412;
        let lost = [
            line("G1 X61 S500", Some(p(61.0, y))),
            line("G1 X60.000 S0", Some(p(60.0, y))),
        ];
        assert_eq!(
            resend_refusal(Some(p(60.0, y)), &refs(&lost), p(60.0, y), 0.03).as_deref(),
            Some("a lost line may have run")
        );
    }

    #[test]
    fn near_on_one_axis_only_is_not_a_run_line() {
        let lost = [line("G1 X60.01 Y5 S500", Some(p(60.01, 5.0)))];
        assert_eq!(
            resend_refusal(Some(p(60.0, 1.0)), &refs(&lost), p(60.0, 1.0), 0.03),
            None
        );
    }

    #[test]
    fn refuses_when_end_point_unknown() {
        let lost = [line("G1 X61 S500", Some(p(61.0, 1.0)))];
        assert_eq!(
            resend_refusal(None, &refs(&lost), p(60.0, 1.0), 0.03).as_deref(),
            Some("end point unknown")
        );
        let lost = [line("G1 X61 S500", None)];
        assert_eq!(
            resend_refusal(Some(p(60.0, 1.0)), &refs(&lost), p(60.0, 1.0), 0.03).as_deref(),
            Some("end point unknown")
        );
    }

    #[test]
    fn non_finite_values_are_refused() {
        let nan = f64::NAN;
        let good = [line("G1 X61 S500", Some(p(61.0, 1.0)))];
        let r = |last: Option<LineEnd>, lost: &[SentLine], pos: LineEnd, tol: f64| {
            resend_refusal(last, &refs(lost), pos, tol)
        };
        assert_eq!(
            r(Some(p(60.0, 1.0)), &good, p(nan, 1.0), 0.03).as_deref(),
            Some("work position not valid")
        );
        assert_eq!(
            r(Some(p(60.0, 1.0)), &good, p(60.0, f64::INFINITY), 0.03).as_deref(),
            Some("work position not valid")
        );
        assert_eq!(
            r(Some(p(60.0, 1.0)), &good, p(60.0, 1.0), nan).as_deref(),
            Some("work position not valid")
        );
        assert_eq!(
            r(Some(p(nan, 1.0)), &good, p(60.0, 1.0), 0.03).as_deref(),
            Some("end point unknown")
        );
        let bad_end = [line("G1 X61 S500", Some(p(61.0, f64::INFINITY)))];
        assert_eq!(
            r(Some(p(60.0, 1.0)), &bad_end, p(60.0, 1.0), 0.03).as_deref(),
            Some("end point unknown")
        );
    }

    #[test]
    fn non_finite_reports_are_invalid() {
        for (x, y) in [(f64::NAN, 1.0), (1.0, f64::INFINITY), (f64::MAX, 0.0)] {
            let status = MachineStatus {
                work_position: MachinePosition { x, y, z: 0.0 },
                ..Default::default()
            };
            assert_eq!(
                reported_position_mm(&status, true, Some(1.0)),
                Err("work position not valid")
            );
        }
    }

    #[test]
    fn refuses_lines_that_are_not_plain() {
        for text in ["M8", "G4 P1", "G1 Z-1", "$H"] {
            let lost = [line(text, Some(p(60.0, 1.0)))];
            let reason =
                resend_refusal(Some(p(60.0, 1.0)), &refs(&lost), p(60.0, 1.0), 0.03).unwrap();
            assert!(reason.starts_with("line not plain"), "{text}: {reason}");
        }
    }

    #[test]
    fn inch_reports_are_converted_and_unknown_units_refused() {
        let status = MachineStatus {
            work_position: MachinePosition {
                x: 1.0,
                y: 2.0,
                z: 0.0,
            },
            ..Default::default()
        };
        assert_eq!(
            reported_position_mm(&status, true, Some(1.0)),
            Ok(p(25.4, 50.8))
        );
        assert_eq!(
            reported_position_mm(&status, true, Some(0.0)),
            Ok(p(1.0, 2.0))
        );
        assert_eq!(
            reported_position_mm(&status, true, None),
            Err("report units unknown")
        );
        assert_eq!(
            reported_position_mm(&status, false, Some(0.0)),
            Err("work position not valid")
        );
    }
}
