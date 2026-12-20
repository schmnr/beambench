//! Focus methods are derived from calibrated hardware. Z travel alone never
//! authorizes automatic measurement, centering or a lift step.
use beambench_core::MachineProfile;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FocusMethod {
    Manual,
    SavedCameraHeight {
        axis: u8,
        half_mm_pulses: i32,
        tolerance_mm: f64,
    },
}

impl FocusMethod {
    pub(crate) fn for_profile(profile: &MachineProfile) -> Self {
        if profile.firmware_type.eq_ignore_ascii_case("bsl")
            && !profile.rotary_enabled
            && let Some(galvo) = profile.galvo.as_ref().filter(|g| !g.other_bsl_machine)
            && let Some((axis, half_mm_pulses)) =
                galvo.g3_z_axis_index.zip(galvo.g3_lift_half_mm_pulses)
            && axis <= 1
            && (1..=6400).contains(&half_mm_pulses.unsigned_abs())
        {
            return Self::SavedCameraHeight {
                axis,
                half_mm_pulses,
                tolerance_mm: 0.25,
            };
        }
        Self::Manual
    }
}

#[derive(Debug)]
pub(crate) struct HeightResult {
    pub moves: u32,
    pub travel_mm: f64,
    pub residual_mm: f64,
}

/// Drivers supply the measurement and bounded motion. Each step needs fresh
/// feedback and the final height must agree twice before returning.
pub(crate) fn converge(
    tolerance_mm: f64,
    target: f64,
    max_step_mm: f64,
    mut measure: impl FnMut() -> Result<f64, String>,
    mut adjust: impl FnMut(f64) -> Result<(), String>,
) -> Result<HeightResult, String> {
    if !tolerance_mm.is_finite()
        || tolerance_mm <= 0.
        || !max_step_mm.is_finite()
        || max_step_mm <= 0.
    {
        return Err("Invalid focus limits.".into());
    }
    let mut error = target - measure()?;
    // A single reflection must never initiate a lift movement. When
    // already within tolerance the final check below supplies this repeat.
    if error.abs() > tolerance_mm {
        let check = target - measure()?;
        if !check.is_finite() || (error - check).abs() > tolerance_mm || check.abs() <= tolerance_mm
        {
            return Err(
                "The initial focus readings disagree. Check the workpiece and try again.".into(),
            );
        }
        error = check;
    }
    let initial = error;
    let mut travel = 0.;
    let mut moves = 0;
    loop {
        if !error.is_finite() {
            return Err("Invalid focus measurement.".into());
        }
        if error.abs() <= tolerance_mm {
            let check = target - measure()?;
            if check.abs() <= tolerance_mm {
                return Ok(HeightResult {
                    moves,
                    travel_mm: travel,
                    residual_mm: check,
                });
            }
            return Err("The focus reading changed during final verification.".into());
        }
        let limit = if moves == 0 {
            max_step_mm.min(0.5)
        } else {
            max_step_mm
        };
        let delta = error.clamp(-limit, limit);
        if travel + delta.abs() > initial.abs() + 1.0 || moves >= 150 {
            return Err("The lift did not converge within the measured focus correction.".into());
        }
        adjust(delta)?;
        travel += delta.abs();
        moves += 1;
        let next = target - measure()?;
        let projected = |residual: f64| (error - residual) * delta.signum();
        let minimum = delta.abs() * 0.2;
        let maximum = delta.abs() * 1.8 + 0.2;
        let observed = projected(next);
        // Near focus, a fraction of a camera pixel can mask a small lift step.
        // Verify at rest before deciding. Never issue another move on weak feedback.
        if (0.0..minimum).contains(&observed) && next.abs() <= tolerance_mm {
            let check = target - measure()?;
            if check.abs() <= tolerance_mm && (0.0..=maximum).contains(&projected(check)) {
                return Ok(HeightResult {
                    moves,
                    travel_mm: travel,
                    residual_mm: check,
                });
            }
            return Err("The focus reading changed during final verification.".into());
        }
        if !(minimum..=maximum).contains(&observed) {
            return Err(format!(
                "Height feedback did not confirm a {delta:.2} mm lift step (focus error {error:.2} to {next:.2} mm)."
            ));
        }
        error = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn z_support_or_an_unrelated_board_cannot_enable_camera_focus() {
        let mut profile = MachineProfile {
            supports_z_moves: true,
            ..Default::default()
        };
        assert_eq!(FocusMethod::for_profile(&profile), FocusMethod::Manual);
        profile.firmware_type = "bsl".into();
        let g = profile.galvo.get_or_insert_with(Default::default);
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-3200);
        assert!(matches!(
            FocusMethod::for_profile(&profile),
            FocusMethod::SavedCameraHeight { .. }
        ));
        profile.rotary_enabled = true;
        assert_eq!(FocusMethod::for_profile(&profile), FocusMethod::Manual);
        profile.rotary_enabled = false;
        profile.galvo.as_mut().unwrap().other_bsl_machine = true;
        assert_eq!(FocusMethod::for_profile(&profile), FocusMethod::Manual);
    }

    #[test]
    fn respects_the_drivers_step_limit_even_on_the_first_move() {
        let mut frames = [1., 1., 0.9].into_iter();
        let mut steps = Vec::new();
        let result = converge(
            0.05,
            0.,
            0.1,
            || frames.next().ok_or("Stopped".into()),
            |delta| {
                steps.push(delta);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(steps, [-0.1, -0.1]);
    }
}
