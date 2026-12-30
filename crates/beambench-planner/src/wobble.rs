//! Wobble for galvo Line entries: small overlapping circles traced along a
//! vector path, so the mark is wider than the beam.
//!
//! Store the ordered centre line once. Bounds, distance and controller output
//! use the same sampled trajectory, independent of preview zoom.

use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::galvo::GalvoWobble;

use crate::plan::{PlanWait, PowerMode, ScanDirection, raster_local_to_world};
use crate::{PlanSegment, PlannerCancellation, PlannerError};

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    f64::consts::{PI, TAU},
    hash::{DefaultHasher, Hasher},
    sync::Arc,
};

/// Work guard, independent of the resident geometry budget. Includes all
/// repetitions. Stop pathological step/path combinations before iterating.
pub const MAX_SCHEDULED_SAMPLES: usize = 1_000_000_000;
const MAX_UNIQUE_SAMPLES: usize = 64_000_000;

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

/// One ordered contour shared by pass and round occurrences. Placement is
/// applied after sampling, including the reflection of the circles themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionPath {
    geometry: Arc<Geometry>,
    #[serde(default)]
    flip_x: Option<f64>,
    flip_y: Option<f64>,
    offset: Point2D,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Geometry {
    centre: Vec<Point2D>,
    length: f64,
    radius: f64,
    per_loop: usize,
    count: usize,
    distance: f64,
    bounds: Bounds,
    ends: [Point2D; 4],
}

impl Geometry {
    fn samples(&self) -> impl ExactSizeIterator<Item = Point2D> + '_ {
        let mut piece = 0;
        let mut piece_start = 0.;
        let mut piece_length = self.centre[0].distance_to(&self.centre[1]);
        (0..self.count).map(move |index| {
            if self.per_loop == 0 {
                return self.centre[index];
            }
            let travelled = self.length * index as f64 / (self.count - 1) as f64;
            while travelled > piece_start + piece_length && piece + 2 < self.centre.len() {
                piece_start += piece_length;
                piece += 1;
                piece_length = self.centre[piece].distance_to(&self.centre[piece + 1]);
            }
            let along = ((travelled - piece_start) / piece_length).clamp(0., 1.);
            let from = self.centre[piece];
            let to = self.centre[piece + 1];
            let angle = TAU * (index % self.per_loop) as f64 / self.per_loop as f64;
            Point2D::new(
                from.x + (to.x - from.x) * along + self.radius * angle.cos(),
                from.y + (to.y - from.y) * along + self.radius * angle.sin(),
            )
        })
    }
}

impl MotionPath {
    pub fn points(&self) -> impl ExactSizeIterator<Item = Point2D> + '_ {
        self.geometry.samples().map(|p| self.place(p))
    }
    pub fn centre(&self) -> impl Iterator<Item = Point2D> + '_ {
        self.geometry.centre.iter().map(|&p| self.place(p))
    }
    pub fn distance(&self) -> f64 {
        self.geometry.distance
    }
    pub fn count(&self) -> usize {
        self.geometry.count
    }
    pub fn radius(&self) -> f64 {
        self.geometry.radius
    }
    pub fn per_loop(&self) -> usize {
        self.geometry.per_loop
    }
    pub fn reflected(&self) -> bool {
        self.flip_x.is_some() || self.flip_y.is_some()
    }
    pub fn ends(&self) -> [Point2D; 4] {
        self.geometry.ends.map(|p| self.place(p))
    }
    pub fn bounds(&self) -> Bounds {
        let a = self.place(self.geometry.bounds.min);
        let b = self.place(self.geometry.bounds.max);
        Bounds::new(
            Point2D::new(a.x.min(b.x), a.y.min(b.y)),
            Point2D::new(a.x.max(b.x), a.y.max(b.y)),
        )
    }
    /// Valid while the owning plan lives. Includes placement for field checks.
    pub fn identity(&self) -> (usize, Option<u64>, Option<u64>, u64, u64) {
        (
            Arc::as_ptr(&self.geometry) as usize,
            self.flip_x.map(f64::to_bits),
            self.flip_y.map(f64::to_bits),
            self.offset.x.to_bits(),
            self.offset.y.to_bits(),
        )
    }
    fn place(&self, p: Point2D) -> Point2D {
        Point2D::new(
            self.flip_x.map_or(p.x, |w| w - p.x) + self.offset.x,
            self.flip_y.map_or(p.y, |h| h - p.y) + self.offset.y,
        )
    }
    pub fn translate(&mut self, dx: f64, dy: f64) {
        self.offset.x += dx;
        self.offset.y += dy;
    }
    pub(crate) fn reflect_x(&mut self, width: f64) {
        if let Some(previous) = self.flip_x.take() {
            self.offset.x = width - previous - self.offset.x;
        } else {
            self.flip_x = Some(width);
            self.offset.x = -self.offset.x;
        }
    }
    pub(crate) fn reflect(&mut self, height: f64) {
        if let Some(previous) = self.flip_y.take() {
            self.offset.y = height - previous - self.offset.y;
        } else {
            self.flip_y = Some(height);
            self.offset.y = -self.offset.y;
        }
    }
    pub(crate) fn transform_similarity(
        &mut self,
        alignment: &beambench_core::PrintAndCutAlignment,
    ) {
        let transformed_centre: Vec<Point2D> = self
            .geometry
            .centre
            .iter()
            .map(|&p| alignment.apply_point(self.place(p)))
            .collect();
        let radius = self.geometry.radius * alignment.scale;
        let length = self.geometry.length * alignment.scale;
        let distance = self.geometry.distance * alignment.scale;
        let per_loop = self.geometry.per_loop;
        let count = self.geometry.count;
        let mut geom = Geometry {
            centre: transformed_centre,
            length,
            radius,
            per_loop,
            count,
            distance,
            bounds: Bounds::new(Point2D::zero(), Point2D::zero()),
            ends: [Point2D::zero(); 4],
        };
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut first = Point2D::zero();
        let mut second = Point2D::zero();
        let mut penult = Point2D::zero();
        let mut last = Point2D::zero();
        for (idx, pt) in geom.samples().enumerate() {
            if idx == 0 {
                first = pt;
            }
            if idx == 1 {
                second = pt;
            }
            if idx + 2 == count {
                penult = pt;
            }
            if idx + 1 == count {
                last = pt;
            }
            min_x = min_x.min(pt.x);
            min_y = min_y.min(pt.y);
            max_x = max_x.max(pt.x);
            max_y = max_y.max(pt.y);
        }
        geom.bounds = Bounds::new(Point2D::new(min_x, min_y), Point2D::new(max_x, max_y));
        geom.ends = [first, second, penult, last];
        self.geometry = Arc::new(geom);
        self.flip_x = None;
        self.flip_y = None;
        self.offset = Point2D::zero();
    }
}

#[derive(Default)]
pub(crate) struct PathCache {
    paths: HashMap<u64, Vec<Arc<Geometry>>>,
    samples: usize,
}

fn too_large() -> PlannerError {
    PlannerError::InvalidSettings(
        "[galvo_wobble_too_long] Wobble exceeds the job preparation budget.".into(),
    )
}

impl PathCache {
    pub(crate) fn intern(
        &mut self,
        mut centre: Vec<Point2D>,
        closed: bool,
        wobble: Option<&GalvoWobble>,
        cancel: &PlannerCancellation,
    ) -> Result<Option<MotionPath>, PlannerError> {
        centre.dedup();
        if centre.len() < 2 {
            return Ok(None);
        }
        if closed && centre.last() != centre.first() {
            centre.push(centre[0]);
        }
        let length = crate::plan::vector_path_length(&centre, false);
        if !length.is_finite() || length <= 0. {
            return Err(PlannerError::InvalidSettings(
                "Invalid galvo path length.".into(),
            ));
        }
        let (radius, per_loop, count) = wobble.map_or((0., 0, centre.len()), |w| {
            (
                w.diameter_mm / 2.,
                points_per_loop(w.diameter_mm),
                wobble_point_count(length, w),
            )
        });
        let mut key = DefaultHasher::new();
        key.write_usize(count);
        for p in &centre {
            key.write_u64(p.x.to_bits());
            key.write_u64(p.y.to_bits());
        }
        let bucket = self.paths.entry(key.finish()).or_default();
        let geometry = if let Some(old) = bucket
            .iter()
            .find(|g| g.count == count && g.radius == radius && g.centre == centre)
        {
            old.clone()
        } else {
            self.samples = self.samples.saturating_add(count);
            if self.samples > MAX_UNIQUE_SAMPLES {
                return Err(too_large());
            }
            let zero = Point2D::zero();
            let mut g = Geometry {
                centre,
                length,
                radius,
                per_loop,
                count,
                distance: 0.,
                bounds: Bounds::new(zero, zero),
                ends: [zero; 4],
            };
            let mut distance = 0.;
            let mut ends = [zero; 4];
            let mut last = zero;
            let mut bounds = Bounds::new(zero, zero);
            for (i, p) in g.samples().enumerate() {
                if i % 8192 == 0 && cancel.should_cancel() {
                    return Err(PlannerError::Cancelled);
                }
                if i == 0 {
                    bounds = Bounds::new(p, p);
                } else {
                    distance += last.distance_to(&p);
                }
                if i < 2 {
                    ends[i] = p;
                }
                if i >= count - 2 {
                    ends[i - (count - 2) + 2] = p;
                }
                bounds.min.x = bounds.min.x.min(p.x);
                bounds.max.x = bounds.max.x.max(p.x);
                bounds.min.y = bounds.min.y.min(p.y);
                bounds.max.y = bounds.max.y.max(p.y);
                last = p;
            }
            g.distance = distance;
            g.ends = ends;
            g.bounds = bounds;
            let g = Arc::new(g);
            bucket.push(g.clone());
            g
        };
        Ok(Some(MotionPath {
            geometry,
            flip_x: None,
            flip_y: None,
            offset: Point2D::zero(),
        }))
    }

    pub fn compact(
        &mut self,
        segments: &mut [PlanSegment],
        wobble: Option<&GalvoWobble>,
        used: &mut usize,
        cancel: &PlannerCancellation,
    ) -> Result<(), PlannerError> {
        if wobble.is_some_and(|w| w.validate().is_err()) {
            return Err(PlannerError::InvalidSettings(
                "[galvo_wobble_invalid] The wobble diameter or step is outside the allowed range."
                    .into(),
            ));
        }
        for segment in segments {
            let PlanSegment::Vector {
                polyline,
                closed,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                source_object_id,
                source_subpath_index,
                perforation_enabled,
                wait,
                ..
            } = segment
            else {
                continue;
            };
            // Keep perforation intact for normal galvo validation to reject.
            if polyline.iter().all(|p| Some(p) == polyline.first()) || *perforation_enabled {
                continue;
            }
            let Some(path) = self.intern(std::mem::take(polyline), *closed, wobble, cancel)? else {
                continue;
            };
            *used = used.saturating_add(path.count());
            if *used > MAX_SCHEDULED_SAMPLES {
                return Err(too_large());
            }
            *segment = PlanSegment::GalvoPath {
                path,
                power_percent: *power_percent,
                speed_mm_min: *speed_mm_min,
                layer_id: std::mem::take(layer_id),
                cut_entry_id: std::mem::take(cut_entry_id),
                source_object_id: source_object_id.take(),
                source_subpath_index: source_subpath_index.take(),
                depth_pass: wait.vector_depth_pass.take(),
                wait: *wait,
            };
        }
        Ok(())
    }

    /// Expand binary Fill or 3D Sliced raster scan runs into wobbled segments.
    ///
    /// On galvo (`galvo_mode = true`), each run becomes a `PlanSegment::GalvoPath`
    /// backed by an interned `MotionPath` so preview, bounds, duration, and galvo
    /// lowering share the exact wobbled geometry. On gantry (`galvo_mode = false`),
    /// each run becomes a wobbled `PlanSegment::Vector` polyline.
    ///
    /// Cleanup passes of a 3D Sliced stack and non-binary rasters are left untouched.
    pub fn compact_raster_segments(
        &mut self,
        segments: Vec<PlanSegment>,
        calibration: &crate::PlannerCalibration,
        wobble: &GalvoWobble,
        galvo_mode: bool,
        used: &mut usize,
        cancel: &PlannerCancellation,
    ) -> Result<Vec<PlanSegment>, PlannerError> {
        if wobble.validate().is_err() {
            return Err(PlannerError::InvalidSettings(
                "[galvo_wobble_invalid] The wobble diameter or step is outside the allowed range."
                    .into(),
            ));
        }

        let mut expanded = Vec::with_capacity(segments.len());
        for mut segment in segments {
            let is_wobble_target = matches!(
                &segment,
                PlanSegment::Raster {
                    power_mode: PowerMode::Binary,
                    depth_pass,
                    ..
                } if !depth_pass.is_some_and(|tag| tag.cleanup)
            );
            if !is_wobble_target {
                expanded.push(segment);
                continue;
            }

            // The final calibration pass only sees surviving rasters. Trim runs
            // here before replacing this raster with paths or vectors.
            crate::builder::apply_dot_width_correction(
                std::slice::from_mut(&mut segment),
                calibration,
            );
            let PlanSegment::Raster {
                scanlines,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                scan_angle_deg,
                scan_origin,
                scan_axis,
                power_max_percent,
                depth_pass,
                wait,
                ..
            } = segment
            else {
                unreachable!()
            };

            let mut world_runs: Vec<(Point2D, Point2D)> = Vec::new();
            for scanline in &scanlines {
                if !scanline.y_mm.is_finite() || !scanline.runs.coordinates_are_finite() {
                    return Err(PlannerError::InvalidSettings(
                        "Non-finite wobble scanline.".into(),
                    ));
                }
                let forwards = matches!(scanline.direction, ScanDirection::LeftToRight);
                let mut runs: Vec<(f64, f64)> = scanline
                    .runs
                    .iter()
                    .filter_map(|run| {
                        let min = run.start_x_mm.min(run.end_x_mm);
                        let max = run.start_x_mm.max(run.end_x_mm);
                        (max - min > f64::EPSILON).then_some((min, max))
                    })
                    .collect();
                runs.sort_by(|a, b| a.0.total_cmp(&b.0));
                if !forwards {
                    runs.reverse();
                }
                for (min, max) in runs {
                    let (from_x, to_x) = if forwards { (min, max) } else { (max, min) };
                    let start = raster_local_to_world(
                        Point2D::new(from_x, scanline.y_mm),
                        scan_axis,
                        scan_angle_deg,
                        scan_origin,
                    );
                    let end = raster_local_to_world(
                        Point2D::new(to_x, scanline.y_mm),
                        scan_axis,
                        scan_angle_deg,
                        scan_origin,
                    );
                    world_runs.push((start, end));
                }
            }

            let first_output = expanded.len();
            for (idx, (start, end)) in world_runs.into_iter().enumerate() {
                if idx % 256 == 0 && cancel.should_cancel() {
                    return Err(PlannerError::Cancelled);
                }
                let run_wait = PlanWait {
                    round: wait.round,
                    pass: wait.pass,
                    vector_depth_pass: if galvo_mode { None } else { depth_pass },
                    ..Default::default()
                };
                if galvo_mode {
                    let Some(path) = self.intern(vec![start, end], false, Some(wobble), cancel)?
                    else {
                        continue;
                    };
                    *used = used.saturating_add(path.count());
                    if *used > MAX_SCHEDULED_SAMPLES {
                        return Err(too_large());
                    }
                    expanded.push(PlanSegment::GalvoPath {
                        path,
                        power_percent: power_max_percent,
                        speed_mm_min,
                        layer_id: layer_id.clone(),
                        cut_entry_id: cut_entry_id.clone(),
                        source_object_id: None,
                        source_subpath_index: None,
                        depth_pass,
                        wait: run_wait,
                    });
                } else {
                    let Some(polyline) = wobble_polyline(&[start, end], false, wobble) else {
                        continue;
                    };
                    *used = used.saturating_add(polyline.len());
                    if *used > MAX_SCHEDULED_SAMPLES {
                        return Err(too_large());
                    }
                    expanded.push(PlanSegment::Vector {
                        polyline,
                        closed: false,
                        power_percent: power_max_percent,
                        speed_mm_min,
                        layer_id: layer_id.clone(),
                        cut_entry_id: cut_entry_id.clone(),
                        perforation_enabled: false,
                        perforation_on_ms: 0.0,
                        perforation_off_ms: 0.0,
                        source_object_id: None,
                        source_subpath_index: None,
                        wait: run_wait,
                    });
                }
            }
            // An empty or collapsed run emits nothing. Anchor waits to real marks.
            if let Some(first) = expanded
                .get_mut(first_output)
                .and_then(PlanSegment::wait_mut)
            {
                first.before_s = wait.before_s;
                if let Some(last) = expanded.last_mut().and_then(PlanSegment::wait_mut) {
                    last.after_s = wait.after_s;
                }
            }
        }
        Ok(expanded)
    }
}

/// Expand a polyline into small overlapping wobble circles along its centre line.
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
    fn sampled_points_and_metrics_match_the_expanded_reference() {
        let mut cache = PathCache::default();
        for closed in [false, true] {
            for setting in [wobble(0.2, 0.005), wobble(0.6, 0.37), wobble(0.03, 0.2)] {
                let original = points(&[(0., 0.), (3., 1.), (3., 1.), (3.005, 1.3), (1., 2.)]);
                let old = wobble_polyline(&original, closed, &setting).unwrap();
                let path = cache
                    .intern(original, closed, Some(&setting), &Default::default())
                    .unwrap()
                    .unwrap();
                assert!(path.points().eq(old.iter().copied()));
                assert_eq!(
                    path.distance(),
                    crate::plan::vector_path_length(&old, false)
                );
                let b = path.bounds();
                assert_eq!(extent(&old), extent(&[b.min, b.max]));
            }
        }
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
        assert!(wobble_point_count(100_000.0, &wobble(0.2, 0.005)) > MAX_UNIQUE_SAMPLES);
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
