//! Recover the calibrated track before starting precision autofocus.
//! No inferred height or relative Z coordinate can serve as a focus target.
use crate::focus::{HeightResult, converge_mode};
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
    mut read: impl FnMut() -> Result<Reading, String>,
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
    let mut reading = read()?;
    let mut moves = 0;
    let mut travel = 0.;
    if factory && let Reading::Outside(first) = &reading {
        let step = max_step.min(1.);
        if !(0.5..=1.).contains(&step)
            || !(1.0..=12.).contains(&first.pixels_per_mm)
            || (first.row - first.edge).abs() > MAX_APPROACH_MM * first.pixels_per_mm
        {
            return Err(TOO_FAR.into());
        }
        // Independent pairs, with both counters held, before any movement.
        let Reading::Outside(second) = read()? else {
            return Err("The focus readings disagree at the edge of the calibrated range.".into());
        };
        confirm(*first, second)?;
        reading = Reading::Outside(second);
        while let Reading::Outside(p) = reading {
            if travel + step > MAX_APPROACH_MM {
                return Err(TOO_FAR.into());
            }
            adjust(p.direction * step)?;
            moves += 1;
            travel += step;
            reading = read()?;
            check_progress(p, &reading, step)?;
        }
    }

    // The first in-range pair counts once. All subsequent samples, including
    // the initial confirmation, must also be calibrated. Never restart a search.
    let mut first = Some(reading.measured()?);
    let mut result = converge_mode(
        true,
        tolerance,
        target,
        max_step,
        || {
            let spot = match first.take() {
                Some(spot) => spot,
                None => read()?.measured()?,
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
                || {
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
                assert_eq!(reads.get(), 5);
            }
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
            || positions.next().map(image).ok_or("Missing spot".into()),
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
            || {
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
