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
        if !profile.relative_lift_blocked()
            && profile.firmware_type.eq_ignore_ascii_case("bsl")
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
    adjust: impl FnMut(f64) -> Result<(), String>,
) -> Result<HeightResult, String> {
    converge_mode(
        Feedback::Relative,
        tolerance_mm,
        target,
        max_step_mm,
        |_| measure(),
        adjust,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feedback {
    Relative,
    SavedBlue,
    FactoryBlue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Capture {
    Normal,
    FreshPair,
}

// These are optical agreement limits in mm, independent of the lift pitch.
// A second fine adjustment must be small and improve on the first.
const FINE_TOLERANCE_MM: f64 = 0.10;
const MAX_MEDIAN_DRIFT_MM: f64 = 0.05;
const UNSETTLED: &str = "The focus readings did not settle. Check the workpiece and retry.";

// After the first five frames, compare against a separate Measure Height
// burst at the same counters. A slowly shifting spot can look stable within
// one burst. Allow one more fresh burst for that shift to settle.
fn settled_error(
    mut previous: f64,
    tolerance: f64,
    mut sample: impl FnMut(Capture) -> Result<f64, String>,
) -> Result<f64, String> {
    let mut last_range: Option<(f64, f64)> = None;
    for _ in 0..2 {
        let mut errors = [
            sample(Capture::FreshPair)?,
            sample(Capture::Normal)?,
            sample(Capture::Normal)?,
        ];
        if !errors.iter().all(|e| e.is_finite()) {
            return Err("Invalid focus measurement.".into());
        }
        errors.sort_by(f64::total_cmp);
        let current = errors[1];
        let drift = (current - previous).abs();
        if errors[2] - errors[0] > FINE_TOLERANCE_MM || drift > 0.20 {
            return Err(UNSETTLED.into());
        }
        let in_band = current.abs() <= tolerance && previous.abs() <= tolerance;
        let same_side = current.abs() > tolerance
            && previous.abs() > tolerance
            && current.signum() == previous.signum();
        if drift <= MAX_MEDIAN_DRIFT_MM && (in_band || same_side) {
            return Ok(current);
        }
        // Outside the fine retry range, two overlapping bursts can guide a
        // move if all six samples fit within one focus tolerance. Disjoint
        // bursts may be drifting. Trims and success still require stable medians.
        if same_side && let Some((low, high)) = last_range {
            let lo = low.min(errors[0]);
            let hi = high.max(errors[2]);
            if low <= errors[2]
                && errors[0] <= high
                && hi - lo <= FINE_TOLERANCE_MM
                && (lo > 2. * tolerance || hi < -2. * tolerance)
            {
                return Ok(current);
            }
        }
        last_range = Some((errors[0], errors[2]));
        previous = current;
    }
    Err(UNSETTLED.into())
}

pub(crate) fn converge_mode(
    feedback: Feedback,
    tolerance_mm: f64,
    target: f64,
    max_step_mm: f64,
    mut measure: impl FnMut(Capture) -> Result<f64, String>,
    mut adjust: impl FnMut(f64) -> Result<(), String>,
) -> Result<HeightResult, String> {
    if !target.is_finite()
        || !tolerance_mm.is_finite()
        || tolerance_mm <= 0.
        || !max_step_mm.is_finite()
        || max_step_mm <= 0.
    {
        return Err("Invalid focus limits.".into());
    }
    let absolute_blue = feedback != Feedback::Relative;
    let factory = feedback == Feedback::FactoryBlue;
    let fine_band = tolerance_mm + 0.15;
    let goal = if factory {
        tolerance_mm.min(FINE_TOLERANCE_MM)
    } else {
        tolerance_mm
    };
    // The G3 capture closure verifies the same lift counter on every pair.
    // Use signed errors so readings on opposite sides keep their direction.
    // The sampling boundary selects how to measure. Keep track of which
    // estimates have already been verified, even when they cross that boundary.
    let mut read_error = || -> Result<(f64, bool), String> {
        let first = target - measure(Capture::Normal)?;
        if !absolute_blue || first.abs() > fine_band {
            return Ok((first, false));
        }
        let mut group = [first; 5];
        for e in &mut group[1..] {
            *e = target - measure(Capture::Normal)?;
        }
        if !group.iter().all(|e| e.is_finite()) {
            return Err("Invalid focus measurement.".into());
        }
        group.sort_by(f64::total_cmp);
        let mid = group[2];
        if group[3] - group[1] > tolerance_mm.min(0.20)
            || (mid.abs() <= tolerance_mm
                && group.iter().filter(|e| e.abs() <= tolerance_mm).count() < 3)
        {
            return Err("Five stationary focus readings disagree.".into());
        }
        if factory {
            let settled = settled_error(mid, goal, |kind| Ok(target - measure(kind)?))?;
            // A near first frame cannot justify a jump to a distant reflection.
            if settled.abs() > goal && (settled - first).abs() > tolerance_mm {
                return Err(UNSETTLED.into());
            }
            return Ok((settled, true));
        }
        Ok((mid, false))
    };
    let (mut error, mut settled) = read_error()?;
    // Near the factory target, read_error already confirmed two bursts.
    // A single distant reflection must never initiate a lift movement.
    if !settled && error.abs() > tolerance_mm {
        let (check, verified) = read_error()?;
        if !check.is_finite() || (error - check).abs() > tolerance_mm || check.abs() <= goal {
            return Err(
                "The initial focus readings disagree. Check the workpiece and try again.".into(),
            );
        }
        error = check;
        settled = verified;
    }
    let initial = error;
    // Camera height and physical travel can differ by a few percent over
    // a long stroke. Bound the total extra travel, even on a reversal.
    let allowance = if factory {
        (initial.abs() * 0.05).max(1.)
    } else {
        1.
    };
    let mut travel = 0.;
    let mut moves = 0;
    let mut response: f64 = 1.;
    let mut signed_travel = 0.;
    let mut reliable_checks = 0;
    let mut fine_moves = 0;
    loop {
        if !error.is_finite() {
            return Err("Invalid focus measurement.".into());
        }
        if absolute_blue && error.abs() <= goal {
            return Ok(HeightResult {
                moves,
                travel_mm: travel,
                residual_mm: error,
            });
        }
        if settled {
            fine_moves += 1;
        }
        if !absolute_blue && error.abs() <= tolerance_mm {
            let (check, _) = read_error()?;
            if check.abs() <= tolerance_mm {
                return Ok(HeightResult {
                    moves,
                    travel_mm: travel,
                    residual_mm: check,
                });
            }
            return Err("The focus reading changed during final verification.".into());
        }
        // A verified factory target uses the signed camera error directly.
        // A confirmed residual may use the measured response once. Fall
        // back to fine steps after that or if the response is unusual.
        let limit = if factory {
            if (moves > 1 && travel >= initial.abs()) || response > 1.35 {
                max_step_mm.min(0.5)
            } else {
                max_step_mm
            }
        } else if absolute_blue {
            // Keep the first check resolvable at long range. Taper near focus.
            max_step_mm.min(if error.abs() >= 3. {
                1.
            } else if error.abs() >= 1. {
                0.5
            } else {
                0.2
            })
        } else if moves < 2 || response > 1.8 {
            max_step_mm.min(0.2)
        } else {
            max_step_mm
        };
        let step = (error / response).clamp(-limit, limit);
        // Only group verified 1 mm controller steps. Never plan more than
        // half the estimated remaining correction between camera checks.
        let count = if feedback == Feedback::SavedBlue
            && reliable_checks >= 2
            && step.abs() == 1.
            && initial.signum() == step.signum()
        {
            ((error.abs() / response / 2.).floor() as u32).clamp(1, 3)
        } else {
            1
        };
        let delta = step * count as f64;
        if travel + delta.abs() > initial.abs() + allowance || moves + count > 150 {
            return Err("The lift did not converge within the measured focus correction.".into());
        }
        for _ in 0..count {
            // adjust rechecks cancellation, controller identity and both axis counters.
            adjust(step)?;
            travel += step.abs();
            moves += 1;
        }
        let (mut next, mut next_settled) = read_error()?;
        let projected = |residual: f64| (error - residual) * delta.signum();
        let minimum = delta.abs() * 0.2;
        let maximum = delta.abs() * 1.8 + 0.2;
        if absolute_blue {
            signed_travel += delta;
            // Check local direction and whole-run displacement. An outlier
            // may be replaced only by two consistent readings without motion.
            let valid = |v: f64| {
                let total = (initial - v) * signed_travel.signum();
                (minimum..=maximum).contains(&projected(v))
                    && (signed_travel.abs() * 0.5..=signed_travel.abs() * 1.5 + 0.2)
                        .contains(&total)
            };
            if feedback == Feedback::SavedBlue
                && valid(next)
                && step.abs() == 1.
                && (0.65..=1.35).contains(&(projected(next) / delta.abs()))
            {
                reliable_checks += 1;
            } else {
                reliable_checks = 0;
            }
            if !valid(next) {
                let (a, a_settled) = read_error()?;
                let (b, b_settled) = read_error()?;
                if !valid(a) || !valid(b) || (a - b).abs() > tolerance_mm.min(0.15) {
                    return Err(format!(
                        "Unconfirmed lift feedback after {delta:.2} mm (errors {next:.2}, {a:.2}, {b:.2} mm)."
                    ));
                }
                // A pair of out-of-band samples must never count as a final median.
                (next, next_settled) = if a.abs() > b.abs() {
                    (a, a_settled)
                } else {
                    (b, b_settled)
                };
            }
            // Before moving again, require agreement at the new counter.
            // Fine corrections already require agreement across bursts.
            if factory && !next_settled {
                let (check, verified) = read_error()?;
                if !valid(check)
                    || (check - next).abs() > tolerance_mm.min(0.15)
                    || check.abs() <= goal
                    || check.signum() != next.signum()
                {
                    return Err("The focus readings disagree after moving the lift.".into());
                }
                next = check;
                next_settled = verified;
            }
            response = ((initial - next) / signed_travel).clamp(1., 1.8);
            if fine_moves > 0 && next.abs() > goal {
                // A retry needs two settled bursts at the new counter, a
                // smaller residual beyond the drift margin and room in the
                // original travel budget. Never chase another reversal.
                if fine_moves >= 2
                    || next.abs() > (2. * goal).min(fine_band)
                    || error.abs() - next.abs() <= MAX_MEDIAN_DRIFT_MM
                {
                    return Err(
                        "The final focus correction missed the target. Check focus manually."
                            .into(),
                    );
                }
                // Dampen a reversal when the last correction overshot.
                response = response.max((projected(next) / delta.abs()).clamp(1., 1.8));
            }
            error = next;
            settled = next_settled;
            continue;
        }
        // A native frame varied by 0.043 table mm at a fixed G3 counter.
        // For a marginal high reading require two independent in-range
        // confirmations at the same counter. Never repeat the motion.
        let raw = projected(next);
        let band = tolerance_mm.min(0.05);
        if raw > maximum && raw <= maximum + band {
            let (a, _) = read_error()?;
            let (b, _) = read_error()?;
            if [a, b]
                .iter()
                .all(|&v| (minimum..=maximum).contains(&projected(v)) && (v - next).abs() <= band)
            {
                next = if projected(a) >= projected(b) { a } else { b };
            }
        }
        let observed = projected(next);
        // Near focus, a fraction of a camera pixel can mask a small lift step.
        // Verify at rest before deciding. Never issue another move on weak feedback.
        if (0.0..minimum).contains(&observed) && next.abs() <= tolerance_mm {
            let (check, _) = read_error()?;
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
        // Only learn from steps that passed the original raw feedback checks.
        response = response.max((observed / delta.abs()).min(2.8));
        error = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_fast_approach_checks_both_directions_and_stops_on_error() {
        use std::cell::Cell;
        for sign in [-1., 1.] {
            let pos = Cell::new(10. * sign);
            let mut checks = Vec::new();
            let mut moves = 0;
            let result = converge_mode(
                Feedback::SavedBlue,
                0.25,
                0.,
                1.,
                |_| {
                    checks.push(pos.get());
                    Ok(pos.get())
                },
                |d| {
                    assert!(d.abs() <= 1.);
                    moves += 1;
                    if moves == 7 {
                        return Err("stop".into());
                    }
                    pos.set(pos.get() + d);
                    Ok(())
                },
            );
            assert_eq!(result.unwrap_err(), "stop");
            assert_eq!(moves, 7);
            assert_eq!(
                checks,
                [10. * sign, 10. * sign, 9. * sign, 8. * sign, 5. * sign]
            );
        }
    }
    #[test]
    fn focus_fast_no_group_after_suspect_gain() {
        let mut seq = [10., 10., 9., 8.5].into_iter();
        let mut moves = 0;
        let _ = converge_mode(
            Feedback::SavedBlue,
            0.25,
            0.,
            1.,
            |_| seq.next().ok_or("done".into()),
            |_| {
                moves += 1;
                Ok(())
            },
        );
        assert_eq!(moves, 3);
    }
    #[test]
    fn focus_absolute_five_signed_readings() {
        for (samples, expected) in [
            ([0.196, 0.304, 0.18, 0.21, 0.38], Some(-0.21)),
            ([-0.196, -0.304, -0.18, -0.21, -0.38], Some(0.21)),
            ([-0.2, 0.35, -0.35, 0.36, 0.01], None),
            ([0.1, 0.1, 0.1, 0.1, f64::NAN], None),
        ] {
            let mut values = samples.into_iter();
            let r = converge_mode(
                Feedback::SavedBlue,
                0.25,
                0.,
                1.,
                |_| Ok(values.next().unwrap()),
                |_| panic!(),
            );
            assert_eq!(r.ok().map(|r| r.residual_mm), expected);
            assert!(values.next().is_none());
        }
    }
    #[test]
    fn focus_absolute_median_corrects_then_confirms() {
        let mut values = [
            0.37, 0.29, 0.196, 0.304, 0.31, 0.31, 0.29, 0.32, 0.31, 0.31, 0.16, 0.11, 0.09, 0.10,
            0.32,
        ]
        .into_iter();
        let mut moves = vec![];
        let r = converge_mode(
            Feedback::SavedBlue,
            0.25,
            0.,
            1.,
            |_| Ok(values.next().unwrap()),
            |d| {
                moves.push(d);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(moves, [-0.2]);
        assert_eq!(r.residual_mm, -0.11);
    }
    #[test]
    fn focus_absolute_long_probe_and_fine_approach() {
        for start in [-12.760627, 12.760627, -3.95, 0.48] {
            let h = std::cell::Cell::new(start);
            let mut steps = Vec::new();
            let r = converge_mode(
                Feedback::SavedBlue,
                0.25,
                0.,
                1.,
                |_| Ok(h.get()),
                |d| {
                    steps.push(d);
                    h.set(h.get() + d);
                    Ok(())
                },
            )
            .unwrap();
            assert!(r.residual_mm.abs() <= 0.25);
            assert_eq!(steps[0].abs(), if start.abs() >= 3. { 1. } else { 0.2 });
        }
    }
    #[test]
    fn focus_absolute_rechecks_without_moving() {
        for (a, b, count) in [(11.70, 11.71, 2), (12.76, 12.77, 1), (11.70, 12.76, 1)] {
            let mut seq = [12.68, 12.68, 12.76, a, b].into_iter();
            let mut moves = 0;
            let _ = converge_mode(
                Feedback::SavedBlue,
                0.25,
                0.,
                1.,
                |_| seq.next().ok_or("End".into()),
                |_| {
                    moves += 1;
                    Ok(())
                },
            );
            assert_eq!(moves, count);
        }
        let mut moves = 0;
        assert!(
            converge_mode(
                Feedback::SavedBlue,
                0.25,
                0.,
                1.,
                |_| Ok(12.),
                |_| {
                    moves += 1;
                    Ok(())
                }
            )
            .is_err()
        );
        assert_eq!(moves, 1);
    }
    #[test]
    fn focus_replay_borderline_response_needs_two_in_range_stationary_samples() {
        // Last three samples of the failed G3 cycle, plus simulated repeats.
        let prefix = [
            106.159155, 106.138447, 105.916458, 105.756205, 104.733415, 103.749068, 101.741702,
        ];
        for (extra, expected) in [
            ([101.755, 101.764], 6),
            ([101.741, 101.741], 5),
            ([101.755, 101.721], 5),
            ([101.755, 102.700], 5),
            ([f64::NAN, 101.755], 5),
        ] {
            let mut readings = prefix.into_iter().chain(extra);
            let mut steps = Vec::new();
            let err = converge(
                0.25,
                90.77803,
                1.,
                || readings.next().ok_or("End".into()),
                |d| {
                    steps.push(d);
                    Ok(())
                },
            )
            .unwrap_err();
            assert_eq!(steps.len(), expected);
            assert_eq!(&steps[..5], &[-0.2, -0.2, -1., -1., -1.]);
            if expected == 5 {
                assert!(err.contains("Height feedback"));
            }
        }
    }

    #[test]
    fn g3_response_models_converge_without_scaling_the_reference() {
        use std::cell::Cell;
        for gain in [
            1.,
            1.24,
            1.8,
            2.46,
            (104.18481569539858 - 102.9282608829576) / 0.5,
        ] {
            for start in [-13.406785, 12.15023, 0.26, -0.49, 2.44] {
                let height = Cell::new(start);
                let mut steps = Vec::new();
                let result = converge(
                    0.25,
                    0.,
                    1.,
                    || Ok(height.get()),
                    |delta| {
                        steps.push(delta);
                        height.set(height.get() + gain * delta);
                        Ok(())
                    },
                )
                .unwrap();
                assert!(result.residual_mm.abs() <= 0.25);
                assert!(
                    steps
                        .iter()
                        .all(|d| d.abs() <= if gain > 1.81 { 0.2 } else { 1. })
                );
            }
        }
    }

    #[test]
    fn g3_excess_feedback_ends_the_run_before_another_command() {
        for (readings, expected) in [
            (vec![2.44, 2.44, 1.21], vec![-0.2]),
            (vec![14.28, 14.28, 13.78, 11.70], vec![-0.2, -0.2]),
            (vec![-2.44, -2.44, -1.21], vec![0.2]),
        ] {
            let mut samples = readings.into_iter();
            let mut steps = Vec::new();
            let result = converge(
                0.25,
                0.,
                1.,
                || samples.next().ok_or("Unexpected extra reading".into()),
                |delta| {
                    steps.push(delta);
                    Ok(())
                },
            );
            assert!(
                result
                    .unwrap_err()
                    .contains("Height feedback did not confirm")
            );
            assert_eq!(steps, expected);
        }
    }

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
