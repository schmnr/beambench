//! Recover the calibrated track before starting precision autofocus.
//! No inferred height or relative Z coordinate can serve as a focus target.
use crate::focus::{Capture, Feedback, HeightResult, converge_mode};
use crate::ops::camera::bsl_height::difference::{Outside, Reading};

const MAX_APPROACH_MM: f64 = 16.;
const NO_PROGRESS: &str = "The focus dot did not move toward the calibrated range as expected. Check the lift and workpiece.";
const TOO_FAR: &str =
    "The lift is too far outside the calibrated focus range. Bring it closer and retry.";

fn confirm(a: Outside, b: Outside) -> Result<(), String> {
    if a.edge != b.edge
        || a.direction != b.direction
        || (a.x - b.x).abs() > 2.
        || (a.row - b.row).abs() > (a.pixels_per_mm * 0.25).clamp(0.5, 1.5)
    {
        return Err(
            "The focus dots shifted between stationary readings. Check the workpiece.".into(),
        );
    }
    Ok(())
}

fn check_progress(before: Outside, after: &Reading, distance: f64) -> Result<(), String> {
    let (x, row) = match after {
        Reading::Outside(p) if p.edge == before.edge && p.direction == before.direction => {
            (p.x, p.row)
        }
        Reading::Measured(p) => (p.image_x_px, p.image_row_px),
        _ => return Err(NO_PROGRESS.into()),
    };
    let change = (row - before.row) * (before.edge - before.row).signum();
    let expected = distance * before.pixels_per_mm;
    if (x - before.x).abs() > 3. || !(expected * 0.35..=expected * 1.8 + 0.5).contains(&change) {
        return Err(NO_PROGRESS.into());
    }
    Ok(())
}

pub(super) fn focus(
    tolerance: f64,
    target: f64,
    max_step: f64,
    factory: bool,
    mut read: impl FnMut(Capture) -> Result<Reading, String>,
    mut adjust: impl FnMut(f64) -> Result<(), String>,
) -> Result<HeightResult, String> {
    if !target.is_finite()
        || !tolerance.is_finite()
        || tolerance <= 0.
        || !max_step.is_finite()
        || max_step <= 0.
    {
        return Err("Invalid focus limits.".into());
    }
    let mut reading = read(Capture::Normal)?;
    let mut moves = 0;
    let mut travel = 0.;
    if factory && let Reading::Outside(first) = &reading {
        let probe = max_step.min(1.);
        if !(0.5..=1.).contains(&probe)
            || !(1.0..=12.).contains(&first.pixels_per_mm)
            || (first.row - first.edge).abs() > MAX_APPROACH_MM * first.pixels_per_mm
        {
            return Err(TOO_FAR.into());
        }
        // Independent pairs, with both counters held, before any movement.
        let Reading::Outside(second) = read(Capture::Normal)? else {
            return Err("The focus readings disagree at the edge of the calibrated range.".into());
        };
        confirm(*first, second)?;
        reading = Reading::Outside(second);
        while let Reading::Outside(p) = reading {
            // No calibrated height yet. Verify the direction with one small
            // step, then approach only part of the estimated gap to the edge.
            let gap = (p.row - p.edge).abs() / p.pixels_per_mm;
            let step = if moves == 0 {
                probe
            } else {
                (gap * 0.5).clamp(probe, max_step.min(5.))
            };
            if travel + step > MAX_APPROACH_MM {
                return Err(TOO_FAR.into());
            }
            adjust(p.direction * step)?;
            moves += 1;
            travel += step;
            reading = read(Capture::Normal)?;
            check_progress(p, &reading, step)?;
        }
    }

    // The first in-range pair counts once. All subsequent samples, including
    // the initial confirmation, must also be calibrated. Never restart a search.
    let mut first = Some(reading.measured()?);
    let mut result = converge_mode(
        if factory {
            Feedback::FactoryBlue
        } else {
            Feedback::SavedBlue
        },
        tolerance,
        target,
        max_step,
        |kind| {
            let spot = match first.take() {
                Some(spot) => spot,
                None => read(kind)?.measured()?,
            };
            Ok(spot.calibration.table_height_mm)
        },
        |delta| {
            if moves >= 150 {
                return Err("The lift reached the autofocus move limit.".into());
            }
            adjust(delta)?;
            moves += 1;
            Ok(())
        },
    )?;
    result.moves = moves;
    result.travel_mm += travel;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::camera::bsl_height::{TableRow, spot::FocusSpot};
    use std::cell::Cell;

    // Simulated camera. The row decreases as height increases, and the
    // camera has no measured height outside the two endpoints.
    fn image(height: f64) -> Reading {
        let row = 1500. - 3. * height;
        if !(0. ..=200.).contains(&height) {
            return Reading::Outside(Outside {
                x: 1300.,
                row,
                edge: row.clamp(900., 1500.),
                direction: if height < 0. { 1. } else { -1. },
                pixels_per_mm: 3.,
            });
        }
        Reading::Measured(FocusSpot {
            image_x_px: 1300.,
            image_row_px: row,
            calibration: TableRow {
                image_row_px: row,
                reference_x_px: 1300.,
                table_height_mm: height,
            },
        })
    }

    #[test]
    fn recovers_both_ends_then_verifies_the_calibrated_target() {
        for start in [-11., 201., 101., 100.] {
            let position = Cell::new(start);
            let reads = Cell::new(0);
            let mut steps = vec![];
            let result = focus(
                0.25,
                100.,
                1.,
                true,
                |_| {
                    reads.set(reads.get() + 1);
                    Ok(image(position.get()))
                },
                |delta| {
                    if steps.is_empty() {
                        assert_eq!(reads.get(), 2);
                    }
                    assert!(delta.abs() <= 1.);
                    steps.push(delta);
                    position.set(position.get() + delta);
                    Ok(())
                },
            )
            .unwrap();
            assert!((position.get() - 100.).abs() <= 0.25);
            assert!((result.travel_mm - (position.get() - start).abs()).abs() < 1e-8);
            assert_eq!(result.moves as usize, steps.len());
            assert_eq!(result.residual_mm, 100. - position.get());
            if start == 100. {
                assert_eq!(reads.get(), 8);
            }
        }
    }

    #[test]
    fn factory_corrects_in_one_record_then_verifies_at_rest() {
        for start in [0., 60., 92., 98.1, 102., 110., 140., 200.] {
            let pos = Cell::new(start);
            let reads = Cell::new(0);
            let mut steps = Vec::new();
            let result = focus(
                0.25,
                100.,
                200.,
                true,
                |_| {
                    reads.set(reads.get() + 1);
                    Ok(image(pos.get()))
                },
                |d| {
                    assert_eq!(reads.get(), 2);
                    steps.push(d);
                    pos.set(pos.get() + d);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(steps, [100. - start]);
            assert_eq!(result.moves, 1);
            assert_eq!(reads.get(), 10);
        }
    }

    #[test]
    fn factory_confirms_a_small_residual_before_correcting_in_either_direction() {
        for start in [10., 190.] {
            for gain in [0.97, 1.03] {
                let pos = Cell::new(start);
                let reads = Cell::new(0);
                let mut steps = vec![];
                let result = focus(
                    0.25,
                    100.,
                    200.,
                    true,
                    |_| {
                        reads.set(reads.get() + 1);
                        Ok(image(pos.get()))
                    },
                    |d| {
                        assert_eq!(reads.replace(0), 2);
                        steps.push(d);
                        pos.set(pos.get() + d * gain);
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(steps[0], 100. - start);
                assert_eq!(steps.len(), 2);
                assert!(steps[1].abs() < 3.);
                assert_eq!(reads.get(), 8);
                assert!(result.residual_mm.abs() <= 0.25);
            }
        }
    }

    #[test]
    fn factory_waits_for_the_late_plateau_and_rechecks_one_fine_move() {
        // G3 black card errors relative to the target, mirrored for both
        // approach directions. Only the post-correction readings are simulated.
        for sign in [-1., 1.] {
            let errors = [
                -10.2224, -10.2650, 0.1890, 0.1446, 0.1944, 0.1480, 0.1149, 0.2682, 0.2685, 0.2707,
                0.2729, 0.2625, 0.2626,
            ];
            let mut readings = errors.into_iter().chain([0.01; 8]);
            let count = Cell::new(0);
            let mut fresh = vec![];
            let mut steps = vec![];
            let result = focus(
                0.25,
                100.,
                200.,
                true,
                |kind| {
                    if kind == Capture::FreshPair {
                        fresh.push(count.get());
                    }
                    count.set(count.get() + 1);
                    Ok(image(100. - sign * readings.next().unwrap()))
                },
                |d| {
                    steps.push((count.get(), d * sign));
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(fresh, [7, 10, 18]);
            assert_eq!(steps.len(), 2);
            assert_eq!((steps[0].0, steps[1].0), (2, 13));
            assert!((steps[0].1 + 10.265).abs() < 1e-6);
            assert!((0.25..0.27).contains(&steps[1].1));
            assert!((result.residual_mm - sign * 0.01).abs() < 1e-6);
            assert!(readings.next().is_none());
        }
    }

    #[test]
    fn factory_corrects_across_the_sampling_boundary_and_verifies_again() {
        // Measured slate errors, mirrored for both approach directions.
        // Only the readings after motion are simulated.
        let slate = [
            0.511174, 0.388896, 0.476747, 0.416485, 0.323724, 0.502783, 0.523596, 0.456647,
            0.461734,
        ];
        for sign in [-1., 1.] {
            for (samples, expected) in [(&slate[..], 0.461734), (&slate[1..], 0.461734)] {
                let mut input = samples.iter().copied().chain([0.01; 8]);
                let reads = Cell::new(0);
                let mut steps = vec![];
                let result = focus(
                    0.25,
                    100.,
                    200.,
                    true,
                    |kind| {
                        let i = reads.get();
                        assert_eq!(
                            kind == Capture::FreshPair,
                            i == samples.len() - 3 || i == samples.len() + 5
                        );
                        reads.set(i + 1);
                        Ok(image(100. - sign * input.next().unwrap()))
                    },
                    |d| {
                        assert_eq!(reads.get(), samples.len());
                        steps.push(d);
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(steps.len(), 1);
                assert!((steps[0] - sign * expected).abs() < 1e-6);
                assert!((result.residual_mm - sign * 0.01).abs() < 1e-6);
                assert!(input.next().is_none());
            }
        }
    }

    #[test]
    fn a_confirmed_boundary_crossing_after_travel_still_requires_fresh_feedback() {
        // A long stroke leaves a residual. Its first frame starts a fine
        // measurement, but the two medians fall just outside that band.
        let samples = [10., 10., 0.38, 0.42, 0.42, 0.42, 0.42, 0.46, 0.46, 0.46];
        let mut input = samples.into_iter();
        let mut steps = vec![];
        let error = focus(
            0.25,
            100.,
            200.,
            true,
            |_| {
                input
                    .next()
                    .map(|e| image(100. - e))
                    .ok_or("Missing verification".into())
            },
            |d| {
                steps.push(d);
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error, "Missing verification");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0], 10.);
        assert!((steps[1] - 0.46).abs() < 1e-6);
    }

    #[test]
    fn a_near_frame_cannot_authorize_a_distant_or_reversed_move() {
        for residual in [9., -0.46, -0.35] {
            let mut samples = vec![100. - residual; 8];
            samples[0] = 99.62;
            let (error, steps) = simulate(true, &samples);
            assert!(error.contains("did not settle"));
            assert!(steps.is_empty());
        }
    }

    #[test]
    fn overlapping_bursts_only_support_a_correction_when_all_six_agree() {
        // Both fresh bursts from a stationary slate run form a single
        // cluster even though the medians differ by 0.054 mm.
        let slate = [
            0.398546, 0.369206, 0.290372, 0.482757, 0.523709, 0.538177, 0.506466, 0.527247,
            0.524373, 0.458430, 0.472848,
        ];
        for sign in [-1., 1.] {
            let samples = slate.map(|e| 100. - sign * e);
            let (error, steps) = simulate(true, &samples);
            assert_eq!(error, "Missing spot");
            assert_eq!(steps.len(), 1);
            assert!((steps[0] - sign * 0.472848).abs() < 1e-6);
        }

        for (first, tail) in [
            // Overlap with excessive total spread.
            (0.36, [0.45, 0.48, 0.51, 0.40, 0.42, 0.46]),
            // A slow, one-way drift.
            (0.36, [0.43, 0.44, 0.45, 0.49, 0.50, 0.51]),
            // A small trim still needs stable medians.
            (0.27, [0.15, 0.19, 0.20, 0.11, 0.13, 0.16]),
            // Overlap alone cannot confirm final focus.
            (0.14, [0.04, 0.08, 0.09, 0.01, 0.02, 0.05]),
        ] {
            let samples = [first; 5]
                .into_iter()
                .chain(tail)
                .map(|e| 100. - e)
                .collect::<Vec<_>>();
            let (error, steps) = simulate(true, &samples);
            assert!(error.contains("did not settle"));
            assert!(steps.is_empty());
        }
    }

    #[test]
    fn factory_does_not_chase_drift_or_retry_without_clear_progress() {
        for tail in [
            vec![0.22, 0.22, 0.22, 0.30, 0.30, 0.30],
            vec![0.05, 0.21, 0.25],
            vec![0.15, f64::NAN, 0.15],
            vec![0.21],
        ] {
            let samples = [0.15; 5]
                .into_iter()
                .chain(tail)
                .map(|v| 100. - v)
                .collect::<Vec<_>>();
            assert!(simulate(true, &samples).1.is_empty());
        }
        for sign in [-1., 1.] {
            let mut samples = vec![100. - sign * 0.27; 8];
            samples.extend([100. + sign * 0.21; 8]);
            let (error, steps) = simulate(true, &samples);
            assert!(error.contains("final focus correction"));
            assert_eq!(steps.len(), 1);
            assert!((steps[0] - sign * 0.27).abs() < 1e-6);
        }
    }

    #[test]
    fn one_small_retry_after_a_settled_miss_is_verified_in_both_directions() {
        for sign in [-1., 1.] {
            for residual in [-0.117, 0.117] {
                let mut input = [0.267; 8].into_iter().chain([residual; 8]).chain([0.02; 8]);
                let count = Cell::new(0);
                let mut steps = vec![];
                let mut fresh = vec![];
                let result = focus(
                    0.25,
                    100.,
                    1.,
                    true,
                    |kind| {
                        if kind == Capture::FreshPair {
                            fresh.push(count.get());
                        }
                        count.set(count.get() + 1);
                        Ok(image(100. - sign * input.next().unwrap()))
                    },
                    |d| {
                        steps.push((count.get(), d * sign));
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(fresh, [5, 13, 21]);
                assert_eq!(result.moves, 2);
                assert_eq!((steps[0].0, steps[1].0), (8, 16));
                assert!((steps[0].1 - 0.267).abs() < 1e-6);
                assert_eq!(steps[1].1.signum(), residual.signum());
                assert!((0.08..=0.118).contains(&steps[1].1.abs()));
                assert!(input.next().is_none());
            }
        }
    }

    #[test]
    fn fine_retry_cannot_repeat_or_use_unsettled_or_missing_frames() {
        let mut samples = vec![99.73; 8];
        samples.extend([100.12; 5]);
        assert_eq!(simulate(true, &samples).1.len(), 1);
        let mut unstable = samples.clone();
        unstable.extend([100.12, 100.18, 100.24]);
        assert_eq!(simulate(true, &unstable).1.len(), 1);
        samples.extend([100.12; 3]);
        assert_eq!(simulate(true, &samples).1.len(), 2);
        samples.extend([99.89; 8]);
        let (error, steps) = simulate(true, &samples);
        assert!(error.contains("final focus correction"));
        assert_eq!(steps.len(), 2);
        let samples = [99.84; 8]
            .into_iter()
            .chain([100.12; 8])
            .collect::<Vec<_>>();
        assert_eq!(simulate(true, &samples).1.len(), 1);
    }

    #[test]
    fn stopped_fresh_pair_cannot_authorize_a_move_or_accept_the_height() {
        for height in [100., 100.2] {
            let result = focus(
                0.25,
                100.,
                200.,
                true,
                |kind| match kind {
                    Capture::Normal => Ok(image(height)),
                    Capture::FreshPair => Err("Stopped".into()),
                },
                |_| panic!("unexpected move"),
            );
            assert_eq!(result.unwrap_err(), "Stopped");
        }
    }

    #[test]
    fn factory_stops_on_stale_reversed_excessive_or_unconfirmed_feedback() {
        for after in [
            [60., 60., 60.],
            [59., 59., 59.],
            [150., 150., 150.],
            [110.; 3],
            [101., 99., 99.],
        ] {
            let mut input = [60., 60.].into_iter().chain(after);
            let mut steps = vec![];
            assert!(
                focus(
                    0.25,
                    100.,
                    200.,
                    true,
                    |_| Ok(image(input.next().unwrap())),
                    |d| {
                        steps.push(d);
                        Ok(())
                    }
                )
                .is_err()
            );
            assert_eq!(steps, [40.]);
        }
    }

    #[test]
    fn long_approach_verifies_direction_before_accelerating_and_confirms_the_edge() {
        for start in [-11., 211.] {
            let pos = Cell::new(start);
            let reads = Cell::new(0);
            let mut steps = vec![];
            let sign = (100_f64 - start).signum();
            let result = focus(
                0.25,
                100.,
                200.,
                true,
                |_| {
                    reads.set(reads.get() + 1);
                    Ok(image(pos.get()))
                },
                |delta| {
                    if !(0. ..=200.).contains(&pos.get()) {
                        assert!(delta.abs() <= 5.);
                    } else if steps.last().is_some_and(|d: &f64| d.abs() <= 1.) {
                        assert!(reads.get() >= 2);
                    }
                    reads.set(0);
                    steps.push(delta);
                    pos.set(pos.get() + delta);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(steps[..2], [sign, 5. * sign]);
            assert!(result.residual_mm.abs() <= 0.25);
            assert_eq!(reads.get(), 8);
        }
    }

    fn simulate(factory: bool, positions: &[f64]) -> (String, Vec<f64>) {
        let mut positions = positions.iter().copied();
        let mut steps = vec![];
        let result = focus(
            0.25,
            100.,
            1.,
            factory,
            |_| positions.next().map(image).ok_or("Missing spot".into()),
            |delta| {
                steps.push(delta);
                Ok(())
            },
        );
        (result.unwrap_err(), steps)
    }

    #[test]
    fn rejects_unconfirmed_or_distant_spots_and_never_searches_from_saved_references() {
        for positions in [
            &[-1., 1.][..],
            &[-2., -1.],
            &[-2., 202.],
            &[-17.],
            &[-2.],
            &[1., -1.],
        ] {
            assert!(simulate(true, positions).1.is_empty());
        }
        assert!(simulate(false, &[-1., -1.]).1.is_empty());
    }

    #[test]
    fn stops_on_missing_stalled_reversed_or_discontinuous_feedback() {
        for next in [-2., -3., 202., 5.] {
            let (error, steps) = simulate(true, &[-2., -2., next]);
            assert_eq!(error, NO_PROGRESS);
            assert_eq!(steps, [1.]);
        }
        assert_eq!(simulate(true, &[-2., -2.]).1, [1.]);
        assert_eq!(simulate(true, &[-1., -1., 0., -1.]).1, [1.]);
    }

    #[test]
    fn bounds_total_approach_and_propagates_stop_before_another_capture() {
        let mut slow = vec![-16.];
        slow.extend((0..=16).map(|i| -16. + f64::from(i) * 0.5));
        let (error, steps) = simulate(true, &slow);
        assert_eq!(error, TOO_FAR);
        assert_eq!(steps.len(), 16);
        let mut reads = 0;
        let result = focus(
            0.25,
            100.,
            1.,
            true,
            |_| {
                reads += 1;
                Ok(image(201.))
            },
            |step| {
                assert_eq!(step, -1.);
                Err("Cancelled".into())
            },
        );
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert_eq!(reads, 2);
    }
}
