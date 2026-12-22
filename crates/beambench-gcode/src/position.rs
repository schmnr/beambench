//! Shared `M114` position parsing and finite rapid-motion formatting for
//! acknowledged G-code controllers (Marlin, Snapmaker 2.0, Smoothieware).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum single finite jog step distance accepted by acknowledged G-code
/// controllers (in millimetres). Prevents runaway continuous-style travel
/// requests from being queued as uncancelable finite moves.
pub const MAX_FINITE_JOG_STEP_MM: f64 = 2_000.0;

/// Maximum feed rate accepted for finite jog and positioning moves (mm/min).
pub const MAX_FINITE_JOG_FEED_MM_MIN: f64 = 60_000.0;

/// 3-axis coordinate parsed from an `M114` controller reply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct M114Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum FiniteMotionError {
    #[error("{axis} coordinate must be a finite number")]
    NonFiniteCoordinate { axis: &'static str },
    #[error("jog distance must be non-zero")]
    ZeroJogDistance,
    #[error("jog step exceeds the {max_mm:.0} mm single-move safety limit")]
    StepExceedsLimit { max_mm: f64 },
    #[error("feed rate must be finite and between 1 and {max_feed:.0} mm/min")]
    InvalidFeedRate { max_feed: f64 },
}

/// Parse an `M114` position line from Marlin, Snapmaker 2.0, or Smoothieware.
///
/// Recognized formats include:
/// - Marlin / Snapmaker: `X:10.00 Y:20.50 Z:0.00 E:0.00 Count X:800 Y:1640 Z:0`
/// - Smoothieware: `ok C: X:10.0000 Y:20.5000 Z:0.0000 E:0.0000`
/// - 2-axis builds omitting `Z:`: `X:10.00 Y:20.50`
///
/// Anything from `Count` onward is ignored so raw stepper counts are never
/// mistaken for millimetre coordinates. Returns `None` unless both `X` and `Y`
/// are present and finite.
pub fn parse_m114_position(line: &str) -> Option<M114Position> {
    let mut x = None;
    let mut y = None;
    let mut z = None;

    for token in line.split_ascii_whitespace() {
        let lower = token.to_ascii_lowercase();
        if lower == "count" || lower.starts_with("count:") {
            break;
        }
        let Some((axis, raw_value)) = token.split_once(':') else {
            continue;
        };
        if raw_value.is_empty() {
            continue;
        }
        if axis.eq_ignore_ascii_case("x") && x.is_none() {
            let value = raw_value.parse::<f64>().ok()?;
            if !value.is_finite() {
                return None;
            }
            x = Some(value);
        } else if axis.eq_ignore_ascii_case("y") && y.is_none() {
            let value = raw_value.parse::<f64>().ok()?;
            if !value.is_finite() {
                return None;
            }
            y = Some(value);
        } else if axis.eq_ignore_ascii_case("z") && z.is_none() {
            let value = raw_value.parse::<f64>().ok()?;
            if !value.is_finite() {
                return None;
            }
            z = Some(value);
        }
    }

    Some(M114Position {
        x: x?,
        y: y?,
        z: z.unwrap_or(0.0),
    })
}

/// Validate and format a finite relative jog move using `G0` (laser strictly off).
pub fn format_relative_jog_g0(
    dx: f64,
    dy: f64,
    dz: Option<f64>,
    feed_mm_min: f64,
) -> Result<String, FiniteMotionError> {
    validate_finite_axis("x", dx)?;
    validate_finite_axis("y", dy)?;
    let dz = match dz {
        Some(value) => {
            validate_finite_axis("z", value)?;
            Some(value)
        }
        None => None,
    };
    validate_feed_rate(feed_mm_min)?;

    let has_x = dx.abs() > 1e-6;
    let has_y = dy.abs() > 1e-6;
    let has_z = dz.is_some_and(|value| value.abs() > 1e-6);
    if !has_x && !has_y && !has_z {
        return Err(FiniteMotionError::ZeroJogDistance);
    }

    let z_mag = dz.unwrap_or(0.0).abs();
    if dx.abs() > MAX_FINITE_JOG_STEP_MM
        || dy.abs() > MAX_FINITE_JOG_STEP_MM
        || z_mag > MAX_FINITE_JOG_STEP_MM
    {
        return Err(FiniteMotionError::StepExceedsLimit {
            max_mm: MAX_FINITE_JOG_STEP_MM,
        });
    }

    let mut command = String::from("G0");
    if has_x {
        command.push_str(&format!(" X{}", format_coord(dx)));
    }
    if has_y {
        command.push_str(&format!(" Y{}", format_coord(dy)));
    }
    if let Some(value) = dz.filter(|_| has_z) {
        command.push_str(&format!(" Z{}", format_coord(value)));
    }
    command.push_str(&format!(" F{}", feed_mm_min.round() as u32));
    Ok(command)
}

/// Validate and format an absolute rapid move using `G0` (laser strictly off).
pub fn format_absolute_move_g0(
    x: f64,
    y: f64,
    z: Option<f64>,
    feed_mm_min: f64,
) -> Result<String, FiniteMotionError> {
    validate_finite_axis("x", x)?;
    validate_finite_axis("y", y)?;
    if let Some(value) = z {
        validate_finite_axis("z", value)?;
    }
    validate_feed_rate(feed_mm_min)?;

    let mut command = format!("G0 X{} Y{}", format_coord(x), format_coord(y));
    if let Some(value) = z {
        command.push_str(&format!(" Z{}", format_coord(value)));
    }
    command.push_str(&format!(" F{}", feed_mm_min.round() as u32));
    Ok(command)
}

fn validate_finite_axis(axis: &'static str, value: f64) -> Result<(), FiniteMotionError> {
    if !value.is_finite() {
        return Err(FiniteMotionError::NonFiniteCoordinate { axis });
    }
    Ok(())
}

fn validate_feed_rate(feed_mm_min: f64) -> Result<(), FiniteMotionError> {
    if !feed_mm_min.is_finite() || feed_mm_min < 1.0 || feed_mm_min > MAX_FINITE_JOG_FEED_MM_MIN {
        return Err(FiniteMotionError::InvalidFeedRate {
            max_feed: MAX_FINITE_JOG_FEED_MM_MIN,
        });
    }
    Ok(())
}

fn format_coord(value: f64) -> String {
    let normalized = if value.abs() < 0.0005 { 0.0 } else { value };
    format!("{normalized:.3}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_marlin_snapmaker_and_smoothieware_m114_lines() {
        assert_eq!(
            parse_m114_position("X:12.34 Y:-5.67 Z:1.25 E:0.00 Count X:987 Y:-453 Z:500"),
            Some(M114Position {
                x: 12.34,
                y: -5.67,
                z: 1.25,
            })
        );
        assert_eq!(
            parse_m114_position("ok C: X:10.5000 Y:20.2500 Z:3.0000 E:0.0000"),
            Some(M114Position {
                x: 10.5,
                y: 20.25,
                z: 3.0,
            })
        );
        assert_eq!(
            parse_m114_position("X:120.00 Y:150.00"),
            Some(M114Position {
                x: 120.0,
                y: 150.0,
                z: 0.0,
            })
        );
    }

    #[test]
    fn rejects_non_position_and_malformed_m114_lines() {
        assert_eq!(parse_m114_position("ok"), None);
        assert_eq!(parse_m114_position("echo:busy: processing"), None);
        assert_eq!(parse_m114_position("Count X:800 Y:1600 Z:0"), None);
        assert_eq!(parse_m114_position("X:NaN Y:10.0 Z:0.0"), None);
        assert_eq!(parse_m114_position("X:10.0"), None);
    }

    #[test]
    fn formats_bounded_g0_jog_and_rejects_unsafe_inputs() {
        assert_eq!(
            format_relative_jog_g0(10.0, -5.5, None, 1500.0).unwrap(),
            "G0 X10.000 Y-5.500 F1500"
        );
        assert_eq!(
            format_relative_jog_g0(0.0, 0.0, Some(2.5), 300.0).unwrap(),
            "G0 Z2.500 F300"
        );
        assert_eq!(
            format_relative_jog_g0(0.0, 0.0, None, 1000.0),
            Err(FiniteMotionError::ZeroJogDistance)
        );
        assert_eq!(
            format_relative_jog_g0(5_000.0, 0.0, None, 1000.0),
            Err(FiniteMotionError::StepExceedsLimit {
                max_mm: MAX_FINITE_JOG_STEP_MM
            })
        );
        assert_eq!(
            format_relative_jog_g0(10.0, 0.0, None, 0.0),
            Err(FiniteMotionError::InvalidFeedRate {
                max_feed: MAX_FINITE_JOG_FEED_MM_MIN
            })
        );
    }
}
