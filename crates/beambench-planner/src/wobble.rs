//! Wobble for galvo Line entries: small overlapping circles traced along a
//! vector path, so the mark is wider than the beam.
//!
//! The artwork is never changed. The planner replaces the polyline of a
//! vector segment with the looping path built here, so the preview, the time
//! estimate, the bounds checks and every galvo driver see the same geometry.

use std::f64::consts::{PI, TAU};

use beambench_common::geometry::Point2D;
use beambench_core::galvo::GalvoWobble;

/// Most wobble points one job may hold, over all layers and passes. A tiny
/// step on a long path is refused before anything is allocated.
pub const MAX_WOBBLE_POINTS_PER_JOB: usize = 2_000_000;

/// Largest distance between a true circle and the straight pieces that
/// stand in for it.
const CHORD_TOLERANCE_MM: f64 = 0.005;
const MIN_POINTS_PER_LOOP: usize = 8;
const MAX_POINTS_PER_LOOP: usize = 24;

/// Straight pieces used for one full circle of this diameter.
fn points_per_loop(diameter_mm: f64) -> usize {
    let radius = diameter_mm / 2.0;
    if radius <= CHORD_TOLERANCE_MM {
        return MIN_POINTS_PER_LOOP;
    }
    let pieces = (PI / (1.0 - CHORD_TOLERANCE_MM / radius).acos()).ceil();
    (pieces as usize).clamp(MIN_POINTS_PER_LOOP, MAX_POINTS_PER_LOOP)
}

/// Whole circles traced along a path of this length. Always at least one, so
/// a path shorter than one step is still widened.
fn loop_count(length_mm: f64, step_mm: f64) -> f64 {
    (length_mm / step_mm).round().max(1.0)
}

/// Points the wobble of a path of this length would hold. Saturates instead
/// of overflowing, so it is safe to call before deciding whether to build.
pub fn wobble_point_count(length_mm: f64, wobble: &GalvoWobble) -> usize {
    if !(length_mm.is_finite() && length_mm > 0.0) {
        return 0;
    }
    let points =
        loop_count(length_mm, wobble.step_mm) * points_per_loop(wobble.diameter_mm) as f64 + 1.0;
    // A float-to-integer cast saturates.
    points as usize
}

/// Build the wobble of a path. The centre of the circle travels the path at
/// one `step_mm` per turn, so corners and curves need no special handling.
///
/// The result is always an open polyline. For a closed path it ends exactly
/// where it began. Returns `None` when the path has no length; the caller
/// keeps the original points.
///
/// The caller validates `wobble` and checks `wobble_point_count` first.
pub fn wobble_polyline(
    points: &[Point2D],
    closed: bool,
    wobble: &GalvoWobble,
) -> Option<Vec<Point2D>> {
    let mut centre_path: Vec<Point2D> = Vec::with_capacity(points.len() + 1);
    for point in points {
        if centre_path.last() != Some(point) {
            centre_path.push(*point);
        }
    }
    if closed
        && let (Some(first), Some(last)) = (centre_path.first().copied(), centre_path.last())
        && *last != first
    {
        centre_path.push(first);
    }
    let length: f64 = centre_path
        .windows(2)
        .map(|pair| pair[0].distance_to(&pair[1]))
        .sum();
    if !(length.is_finite() && length > 0.0) {
        return None;
    }

    let radius = wobble.diameter_mm / 2.0;
    let per_loop = points_per_loop(wobble.diameter_mm);
    let total = wobble_point_count(length, wobble) - 1;
    let mut result = Vec::with_capacity(total + 1);

    // Walk the centre path once: `piece` is the current straight piece and
    // `piece_start` the distance along the path where it begins.
    let mut piece = 0;
    let mut piece_start = 0.0;
    let mut piece_length = centre_path[0].distance_to(&centre_path[1]);
    for index in 0..=total {
        let travelled = length * index as f64 / total as f64;
        while travelled > piece_start + piece_length && piece + 2 < centre_path.len() {
            piece_start += piece_length;
            piece += 1;
            piece_length = centre_path[piece].distance_to(&centre_path[piece + 1]);
        }
        let along = ((travelled - piece_start) / piece_length).clamp(0.0, 1.0);
        let from = centre_path[piece];
        let to = centre_path[piece + 1];
        // Whole turns are taken from the index, so the angle does not drift
        // on a long path.
        let angle = TAU * (index % per_loop) as f64 / per_loop as f64;
        result.push(Point2D::new(
            from.x + (to.x - from.x) * along + radius * angle.cos(),
            from.y + (to.y - from.y) * along + radius * angle.sin(),
        ));
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wobble(diameter_mm: f64, step_mm: f64) -> GalvoWobble {
        GalvoWobble {
            enabled: true,
            diameter_mm,
            step_mm,
        }
    }

    fn points(raw: &[(f64, f64)]) -> Vec<Point2D> {
        raw.iter().map(|(x, y)| Point2D::new(*x, *y)).collect()
    }

    fn extent(path: &[Point2D]) -> (f64, f64, f64, f64) {
        path.iter().fold(
            (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
            |(min_x, min_y, max_x, max_y), point| {
                (
                    min_x.min(point.x),
                    min_y.min(point.y),
                    max_x.max(point.x),
                    max_y.max(point.y),
                )
            },
        )
    }

    /// Distance from a point to the nearest point of a polyline.
    fn distance_to_path(point: &Point2D, path: &[Point2D]) -> f64 {
        path.windows(2)
            .map(|pair| {
                let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
                let along = (((point.x - pair[0].x) * dx + (point.y - pair[0].y) * dy)
                    / (dx * dx + dy * dy))
                    .clamp(0.0, 1.0);
                point.distance_to(&Point2D::new(
                    pair[0].x + dx * along,
                    pair[0].y + dy * along,
                ))
            })
            .fold(f64::MAX, f64::min)
    }

    #[test]
    fn a_straight_line_widens_by_the_radius_on_every_side() {
        let line = points(&[(10.0, 10.0), (20.0, 10.0)]);
        let path = wobble_polyline(&line, false, &wobble(0.2, 0.05)).unwrap();
        let (min_x, min_y, max_x, max_y) = extent(&path);
        // The first half turn happens while the centre has barely left the start.
        assert!((min_x - 9.9).abs() < 0.03, "{min_x}");
        assert!((max_x - 20.1).abs() < 1e-9, "{max_x}");
        assert!((min_y - 9.9).abs() < 0.005, "{min_y}");
        assert!((max_y - 10.1).abs() < 0.005, "{max_y}");
        // 10 mm at 0.05 mm per turn is 200 turns.
        let per_loop = points_per_loop(0.2);
        assert_eq!(path.len(), 200 * per_loop + 1);
        assert_eq!(path.len(), wobble_point_count(10.0, &wobble(0.2, 0.05)));
    }

    #[test]
    fn every_point_lies_one_radius_from_the_path() {
        let corner = points(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
        let path = wobble_polyline(&corner, false, &wobble(0.4, 0.1)).unwrap();
        for point in &path {
            let distance = distance_to_path(point, &corner);
            assert!(distance <= 0.2 + 1e-9, "{distance}");
        }
        // The loops reach the full radius on the outside of the corner.
        let (.., max_x, _) = extent(&path);
        assert!((max_x - 5.2).abs() < 0.005, "{max_x}");
    }

    #[test]
    fn a_closed_path_ends_exactly_where_it_began_and_covers_every_corner() {
        let square = points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        let path = wobble_polyline(&square, true, &wobble(0.2, 0.05)).unwrap();
        assert_eq!(path.first(), path.last());
        for corner in &square {
            let nearest = path
                .iter()
                .map(|point| point.distance_to(corner))
                .fold(f64::MAX, f64::min);
            assert!(nearest <= 0.1 + 1e-9, "{nearest}");
        }
        // The same square given with its closing point repeated is the same path.
        let mut repeated = square.clone();
        repeated.push(square[0]);
        assert_eq!(
            wobble_polyline(&repeated, true, &wobble(0.2, 0.05)).unwrap(),
            path
        );
        // Left open, the fourth side is not traced.
        let open = wobble_polyline(&square, false, &wobble(0.2, 0.05)).unwrap();
        assert!(open.len() < path.len());
    }

    #[test]
    fn a_path_shorter_than_one_step_still_gets_a_full_circle() {
        let short = points(&[(1.0, 1.0), (1.01, 1.0)]);
        let path = wobble_polyline(&short, false, &wobble(0.5, 0.2)).unwrap();
        assert_eq!(path.len(), points_per_loop(0.5) + 1);
        let (min_x, min_y, max_x, max_y) = extent(&path);
        assert!(max_x - min_x > 0.49 && max_y - min_y > 0.49);
    }

    #[test]
    fn the_centre_moves_one_step_per_turn() {
        let line = points(&[(0.0, 0.0), (1.0, 0.0)]);
        let path = wobble_polyline(&line, false, &wobble(0.2, 0.1)).unwrap();
        let per_loop = points_per_loop(0.2);
        // Points one whole turn apart differ by exactly one step along the path.
        for index in 0..path.len() - per_loop {
            let moved = path[index + per_loop].x - path[index].x;
            assert!((moved - 0.1).abs() < 1e-9, "{moved}");
            assert!((path[index + per_loop].y - path[index].y).abs() < 1e-9);
        }
    }

    #[test]
    fn a_path_with_no_length_is_left_alone() {
        assert_eq!(wobble_polyline(&[], false, &wobble(0.2, 0.05)), None);
        let dot = points(&[(3.0, 3.0), (3.0, 3.0)]);
        assert_eq!(wobble_polyline(&dot, true, &wobble(0.2, 0.05)), None);
        assert_eq!(wobble_point_count(0.0, &wobble(0.2, 0.05)), 0);
        assert_eq!(wobble_point_count(f64::NAN, &wobble(0.2, 0.05)), 0);
    }

    #[test]
    fn small_circles_use_fewer_pieces_and_large_ones_are_capped() {
        assert_eq!(points_per_loop(0.01), MIN_POINTS_PER_LOOP);
        assert_eq!(points_per_loop(5.0), MAX_POINTS_PER_LOOP);
        let small = points_per_loop(0.2);
        let large = points_per_loop(1.0);
        assert!(small < large, "{small} {large}");
    }

    #[test]
    fn the_point_count_saturates_instead_of_overflowing() {
        assert_eq!(
            wobble_point_count(f64::MAX, &wobble(0.01, 0.005)),
            usize::MAX
        );
        // 100 m at the smallest step is far past the job limit.
        assert!(wobble_point_count(100_000.0, &wobble(0.2, 0.005)) > MAX_WOBBLE_POINTS_PER_JOB);
    }

    #[test]
    fn building_is_deterministic() {
        let curve: Vec<Point2D> = (0..=40)
            .map(|index| {
                let angle = f64::from(index) * 0.05;
                Point2D::new(20.0 * angle.cos(), 20.0 * angle.sin())
            })
            .collect();
        let first = wobble_polyline(&curve, false, &wobble(0.3, 0.07)).unwrap();
        let second = wobble_polyline(&curve, false, &wobble(0.3, 0.07)).unwrap();
        assert_eq!(first, second);
        for point in &first {
            assert!(distance_to_path(point, &curve) <= 0.15 + 1e-9);
        }
    }
}
