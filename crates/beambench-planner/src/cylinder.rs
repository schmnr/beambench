//! Cylinder correction for galvo lasers.
//!
//! Flat artwork is marked on a round object that stays still under the lens.
//! The mirrors aim at a flat plane, so without help the mark is stretched
//! toward the sides, where the surface falls away. This module bends the
//! mirror path so that a distance in the artwork equals the same distance
//! measured around the surface.
//!
//! Take the curving axis as `s`, measured from the centre line, and the other
//! axis as `t`. With radius `R` and mirror distance `D`:
//!
//! ```text
//! phi = s / R
//! h   = R * (1 - cos(phi))      how far the surface is from the focal plane
//! k   = D / (D + h)             outside of an object (D - h for the inside)
//! s'  = R * sin(phi) * k
//! t'  = t * k
//! ```
//!
//! Nothing here knows about a driver: it works on the millimetre program both
//! galvo drivers are built from.

use beambench_common::geometry::Point2D;
use beambench_core::galvo::{CylinderAxis, CylinderCorrection};
use thiserror::Error;

use crate::galvo::{GalvoProgram, GalvoStrokeKind};
use crate::plan::{ExecutionPlan, PlanSegment, raster_local_to_world};

/// How far a bent mark may stray from the exact curve, in millimetres.
pub const MARK_TOLERANCE_MM: f64 = 0.02;
/// The same for a traced frame, which is drawn with a wider light.
pub const FRAME_TOLERANCE_MM: f64 = 0.1;
/// A piece is never split below this length.
const SMALLEST_PIECE_MM: f64 = 0.05;
const DEEPEST_SPLIT: u32 = 16;
/// Never further round than this from the centre line, whatever the object.
const WIDEST_ANGLE_DEG: f64 = 80.0;
/// Kept clear of the angle at which the beam only grazes the surface.
const GRAZE_MARGIN_DEG: f64 = 5.0;
/// Slack when comparing a reach with its limit.
const REACH_SLACK_MM: f64 = 1.0e-6;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum CylinderError {
    #[error("{0}")]
    Settings(String),
    #[error(
        "[cylinder_out_of_reach] The artwork reaches {:.1} mm from the centre line, but this object can take {:.1} mm each side. Move it closer to the centre, make it narrower, or turn Cylinder correction off.",
        tenth_up(*.reach_mm),
        tenth_down(*.limit_mm)
    )]
    OutOfReach { reach_mm: f64, limit_mm: f64 },
    #[error("the artwork contains a coordinate that is not a number")]
    InvalidCoordinate,
}

/// A cylinder correction ready to apply: the object, the lens and where the
/// centre line lies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CylinderWarp {
    radius_mm: f64,
    axis: CylinderAxis,
    concave: bool,
    mirror_distance_mm: f64,
    centre: Point2D,
    /// Largest angle from the centre line that may be marked, in radians.
    widest_rad: f64,
    half_cross_field_mm: Option<f64>,
}

impl CylinderWarp {
    /// `centre` is the point the object's centre line passes under, in the
    /// same coordinates as the geometry. `half_field_mm` is how far the
    /// mirrors reach from it along the curving axis.
    pub fn new(
        settings: &CylinderCorrection,
        mirror_distance_mm: f64,
        centre: Point2D,
        half_field_mm: f64,
    ) -> Result<Self, CylinderError> {
        settings.validate().map_err(CylinderError::Settings)?;
        if !(mirror_distance_mm.is_finite() && mirror_distance_mm > 0.0)
            || !(half_field_mm.is_finite() && half_field_mm > 0.0)
            || !(centre.x.is_finite() && centre.y.is_finite())
        {
            return Err(CylinderError::InvalidCoordinate);
        }
        let radius_mm = settings.diameter_mm / 2.0;
        let mut warp = Self {
            radius_mm,
            axis: settings.axis,
            concave: settings.concave,
            mirror_distance_mm,
            centre,
            widest_rad: 0.0,
            half_cross_field_mm: None,
        };
        let mut widest = WIDEST_ANGLE_DEG.to_radians();
        if settings.concave {
            // The surface rises toward the mirrors. Stop at half way there:
            // the mapping has a pole where it would reach them.
            let cos = 1.0 - mirror_distance_mm / (2.0 * radius_mm);
            if cos > -1.0 {
                widest = widest.min(cos.clamp(-1.0, 1.0).acos());
            }
        } else {
            let graze = (radius_mm / (mirror_distance_mm + radius_mm)).acos();
            widest = widest.min(graze - GRAZE_MARGIN_DEG.to_radians());
        }
        // Not past where the mirrors can aim. The flat position grows with
        // the angle over this range, so a bisection finds the edge.
        if warp.flat_offset(widest * radius_mm) > half_field_mm {
            let (mut inside, mut outside) = (0.0, widest);
            for _ in 0..60 {
                let middle = (inside + outside) / 2.0;
                if warp.flat_offset(middle * radius_mm) > half_field_mm {
                    outside = middle;
                } else {
                    inside = middle;
                }
            }
            widest = inside;
        }
        warp.widest_rad = widest.max(0.0);
        Ok(warp)
    }

    pub(crate) fn projection_key(self) -> (bool, bool, [u64; 4]) {
        (
            self.concave,
            matches!(self.axis, CylinderAxis::X),
            [
                self.radius_mm,
                self.mirror_distance_mm,
                self.centre.x,
                self.centre.y,
            ]
            .map(f64::to_bits),
        )
    }

    /// The point the object's centre line passes under.
    pub fn centre(&self) -> Point2D {
        self.centre
    }

    /// How far each side of the centre line artwork may reach, measured on
    /// the surface.
    pub fn reach_limit_mm(&self) -> f64 {
        self.widest_rad * self.radius_mm
    }

    /// How far out of focus the surface is at `reach_mm` from the centre line.
    pub fn focus_drop_mm(&self, reach_mm: f64) -> f64 {
        self.radius_mm * (1.0 - (reach_mm / self.radius_mm).cos())
    }

    fn scale(&self, arc_mm: f64) -> f64 {
        let drop = self.focus_drop_mm(arc_mm);
        let distance = if self.concave {
            self.mirror_distance_mm - drop
        } else {
            self.mirror_distance_mm + drop
        };
        self.mirror_distance_mm / distance
    }

    /// Where the mirrors must aim, along the curving axis, for a point
    /// `arc_mm` round the surface from the centre line.
    fn flat_offset(&self, arc_mm: f64) -> f64 {
        self.radius_mm * (arc_mm / self.radius_mm).sin() * self.scale(arc_mm)
    }

    /// Distance of `point` from the centre line, along the curving axis.
    fn arc_of(&self, point: Point2D) -> f64 {
        match self.axis {
            CylinderAxis::X => point.x - self.centre.x,
            CylinderAxis::Y => point.y - self.centre.y,
        }
    }

    /// Where the mirrors must aim to mark `point` of the flat artwork. Only
    /// meaningful within the reach limit.
    pub fn map(&self, point: Point2D) -> Point2D {
        let arc = self.arc_of(point);
        let scale = self.scale(arc);
        let along = self.flat_offset(arc);
        match self.axis {
            CylinderAxis::X => Point2D::new(
                self.centre.x + along,
                self.centre.y + (point.y - self.centre.y) * scale,
            ),
            CylinderAxis::Y => Point2D::new(
                self.centre.x + (point.x - self.centre.x) * scale,
                self.centre.y + along,
            ),
        }
    }

    /// Refuse a reach beyond what the object can take.
    pub fn check_reach(&self, reach_mm: f64) -> Result<(), CylinderError> {
        if !reach_mm.is_finite() {
            return Err(CylinderError::InvalidCoordinate);
        }
        let limit_mm = self.reach_limit_mm();
        if reach_mm > limit_mm + REACH_SLACK_MM {
            return Err(CylinderError::OutOfReach { reach_mm, limit_mm });
        }
        Ok(())
    }

    /// The furthest any of `points` lies from the centre line.
    pub fn reach_of<'a>(&self, points: impl IntoIterator<Item = &'a Point2D>) -> f64 {
        points
            .into_iter()
            .map(|point| self.arc_of(*point).abs())
            .fold(0.0, wider)
    }

    /// Bend a path: every point is mapped, and a piece is split wherever the
    /// straight line between its mapped ends would stray more than
    /// `tolerance_mm` from the exact curve. Returns the new points and, for
    /// each, whether it was added (true) or is one of the path's own.
    pub fn bend(
        &self,
        points: &[Point2D],
        tolerance_mm: f64,
    ) -> Result<(Vec<Point2D>, Vec<bool>), CylinderError> {
        self.check_reach(self.reach_of(points))?;
        let mut bent = Vec::with_capacity(points.len());
        let mut added = Vec::with_capacity(points.len());
        let Some(first) = points.first() else {
            return Ok((bent, added));
        };
        bent.push(self.map(*first));
        added.push(false);
        for pair in points.windows(2) {
            self.bend_piece(pair[0], pair[1], tolerance_mm, 0, &mut bent, &mut added);
            bent.push(self.map(pair[1]));
            added.push(false);
        }
        Ok((bent, added))
    }

    /// Push the points needed strictly between `from` and `to`.
    fn bend_piece(
        &self,
        from: Point2D,
        to: Point2D,
        tolerance_mm: f64,
        depth: u32,
        bent: &mut Vec<Point2D>,
        added: &mut Vec<bool>,
    ) {
        if depth >= DEEPEST_SPLIT || from.distance_to(&to) <= SMALLEST_PIECE_MM {
            return;
        }
        let (start, end) = (self.map(from), self.map(to));
        // Three places, so a line that crosses the centre evenly cannot hide
        // its bend behind a middle point that happens to lie on the chord.
        let strays = [0.25, 0.5, 0.75].into_iter().any(|along| {
            distance_to_segment(self.map(from.lerp(&to, along)), start, end) > tolerance_mm
        });
        if !strays {
            return;
        }
        let middle = from.lerp(&to, 0.5);
        self.bend_piece(from, middle, tolerance_mm, depth + 1, bent, added);
        bent.push(self.map(middle));
        added.push(true);
        self.bend_piece(middle, to, tolerance_mm, depth + 1, bent, added);
    }

    pub(crate) fn insert_samples(&self, a: Point2D, b: Point2D, out: &mut Vec<Point2D>) {
        self.bend_piece(a, b, MARK_TOLERANCE_MM, 0, out, &mut Vec::new());
    }

    /// Bend every stroke of a program. The number and order of strokes stay
    /// as they are, so pass markers and waits still point at the right ones.
    pub fn apply(&self, program: &mut GalvoProgram) -> Result<(), CylinderError> {
        let mut smooth = Vec::with_capacity(program.strokes.len());
        for (index, stroke) in program.strokes.iter_mut().enumerate() {
            if let Some(m) = &mut stroke.motion {
                let bounds = m.path.bounds();
                self.check_reach(self.reach_of(&[bounds.min, bounds.max]))?;
                m.cylinder = Some(*self);
                smooth.push(Vec::new());
                continue;
            }
            let tolerance = match stroke.kind {
                GalvoStrokeKind::Dots { .. } => {
                    // Curve subdivision would add extra exposures.
                    self.check_reach(self.reach_of(&stroke.points))?;
                    for point in &mut stroke.points {
                        *point = self.map(*point);
                    }
                    smooth.push(Vec::new());
                    continue;
                }
                GalvoStrokeKind::Mark { .. } => MARK_TOLERANCE_MM,
                GalvoStrokeKind::Trace => FRAME_TOLERANCE_MM,
            };
            let (points, mut added) = self.bend(&stroke.points, tolerance)?;
            // The original vertices occur in order between the new bend points.
            if let Some(flags) = program.smooth_points.get(index) {
                for (flag, original) in added.iter_mut().filter(|new| !**new).zip(flags) {
                    *flag = *original;
                }
            }
            stroke.points = points;
            smooth.push(added);
        }
        program.smooth_points = smooth;
        Ok(())
    }

    /// Bound the non-curving axis in a preview of a rectangular lens field.
    pub fn with_cross_field(mut self, half_mm: f64) -> Result<Self, CylinderError> {
        if !half_mm.is_finite() || half_mm <= 0.0 {
            return Err(CylinderError::InvalidCoordinate);
        }
        self.half_cross_field_mm = Some(half_mm);
        Ok(self)
    }

    /// Check a plan's reach without lowering it, for the preview.
    pub fn check_plan(&self, plan: &ExecutionPlan) -> Result<(), CylinderError> {
        let mut reach: f64 = 0.0;
        let mut cross: f64 = 0.0;
        // On an inside surface the correction expands the other axis too.
        // On each straight segment |t| is piecewise linear and D-h is
        // positive and concave within reach, so the endpoints bound |t'|.
        let mut include = |points: &[Point2D]| {
            reach = wider(reach, self.reach_of(points));
            if self.concave && self.half_cross_field_mm.is_some() {
                for point in points {
                    let t = match self.axis {
                        CylinderAxis::X => point.y - self.centre.y,
                        CylinderAxis::Y => point.x - self.centre.x,
                    };
                    cross = wider(cross, t.abs() * self.scale(self.arc_of(*point)));
                }
            }
        };
        let mut seen = std::collections::HashSet::new();
        for segment in &plan.segments {
            match segment {
                PlanSegment::GalvoPath { path, .. } => {
                    if !seen.insert(path.identity()) {
                        continue;
                    }
                    for p in path.points() {
                        include(std::slice::from_ref(&p));
                    }
                }
                PlanSegment::Vector { polyline, .. } => {
                    include(polyline);
                }
                PlanSegment::Frame { path, .. } => include(path),
                PlanSegment::Dot { points, .. } => include(points),
                PlanSegment::Raster {
                    scanlines,
                    scan_axis,
                    scan_angle_deg,
                    scan_origin,
                    ..
                } => {
                    for scanline in scanlines {
                        for run in scanline.runs.iter() {
                            let ends = [run.start_x_mm, run.end_x_mm].map(|x| {
                                raster_local_to_world(
                                    Point2D::new(x, scanline.y_mm),
                                    *scan_axis,
                                    *scan_angle_deg,
                                    *scan_origin,
                                )
                            });
                            include(&ends);
                        }
                    }
                }
                PlanSegment::Travel { .. } | PlanSegment::OffsetFill { .. } => {}
            }
        }
        self.check_reach(reach)?;
        if !cross.is_finite() {
            return Err(CylinderError::InvalidCoordinate);
        }
        if let Some(limit_mm) = self.half_cross_field_mm
            && cross > limit_mm + REACH_SLACK_MM
        {
            return Err(CylinderError::OutOfReach {
                reach_mm: cross,
                limit_mm,
            });
        }
        Ok(())
    }
}

/// The larger of two reaches. A reach that is not a number wins, so a bad
/// coordinate is refused instead of being lost behind a good one.
fn wider(reach: f64, other: f64) -> f64 {
    if reach.is_nan() || other <= reach {
        reach
    } else {
        other
    }
}

/// A reach rounded up and a limit rounded down to 0.1 mm, so a refusal never
/// reads as "reaches 27.0 mm, can take 27.0 mm".
fn tenth_up(mm: f64) -> f64 {
    (mm * 10.0 - 1.0e-6).ceil() / 10.0
}

fn tenth_down(mm: f64) -> f64 {
    (mm * 10.0 + 1.0e-6).floor() / 10.0
}

fn distance_to_segment(point: Point2D, start: Point2D, end: Point2D) -> f64 {
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f64::EPSILON {
        return point.distance_to(&start);
    }
    let along =
        (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0);
    point.distance_to(&Point2D::new(start.x + dx * along, start.y + dy * along))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::galvo::GalvoStroke;

    fn tumbler(axis: CylinderAxis, concave: bool, diameter_mm: f64) -> CylinderCorrection {
        CylinderCorrection {
            enabled: true,
            diameter_mm,
            axis,
            concave,
        }
    }

    fn warp(mirror: f64) -> CylinderWarp {
        CylinderWarp::new(
            &tumbler(CylinderAxis::X, false, 75.0),
            mirror,
            Point2D::new(55.0, 55.0),
            1000.0,
        )
        .unwrap()
    }

    fn near(actual: f64, expected: f64, slack: f64) {
        assert!(
            (actual - expected).abs() <= slack,
            "{actual} is not within {slack} of {expected}"
        );
    }

    /// 75 mm tumbler, 25 mm round from the centre line:
    /// phi = 25 / 37.5 = 0.66667, sin = 0.61837, cos = 0.78589,
    /// flat = 37.5 * 0.61837 = 23.189, drop = 37.5 * 0.21411 = 8.029.
    #[test]
    fn the_mapping_matches_hand_worked_values() {
        // Mirrors so far away that the beam is as good as straight down.
        let straight = warp(1.0e12).map(Point2D::new(80.0, 85.0));
        near(straight.x, 55.0 + 23.189, 0.001);
        near(straight.y, 85.0, 1.0e-6);

        // Mirrors 250 mm up: scale 250 / 258.029 = 0.96888.
        let mapped = warp(250.0).map(Point2D::new(80.0, 85.0));
        near(mapped.x, 55.0 + 22.467, 0.001);
        near(mapped.y, 55.0 + 29.066, 0.001);

        // The other side mirrors it, and the centre line stays put.
        let left = warp(250.0).map(Point2D::new(30.0, 25.0));
        near(left.x, 55.0 - 22.467, 0.001);
        near(left.y, 55.0 - 29.066, 0.001);
        assert_eq!(
            warp(250.0).map(Point2D::new(55.0, 70.0)),
            Point2D::new(55.0, 70.0)
        );
    }

    #[test]
    fn the_other_axis_and_the_inside_of_a_ring() {
        let along_y = CylinderWarp::new(
            &tumbler(CylinderAxis::Y, false, 75.0),
            250.0,
            Point2D::new(55.0, 55.0),
            1000.0,
        )
        .unwrap()
        .map(Point2D::new(85.0, 80.0));
        near(along_y.y, 55.0 + 22.467, 0.001);
        near(along_y.x, 55.0 + 29.066, 0.001);

        // Inside a ring the surface comes toward the mirrors:
        // scale 250 / (250 - 8.029) = 1.03318.
        let inside = CylinderWarp::new(
            &tumbler(CylinderAxis::X, true, 75.0),
            250.0,
            Point2D::new(55.0, 55.0),
            1000.0,
        )
        .unwrap()
        .map(Point2D::new(80.0, 85.0));
        near(inside.x, 55.0 + 23.958, 0.001);
        near(inside.y, 55.0 + 30.995, 0.001);
    }

    #[test]
    fn the_reach_limit_follows_the_object_the_mirrors_and_the_field() {
        // 75 mm tumbler, mirrors at 250: the beam grazes at
        // acos(37.5 / 287.5) = 82.5 degrees, so 77.5 applies.
        near(
            warp(250.0).reach_limit_mm(),
            77.5_f64.to_radians() * 37.5,
            0.02,
        );
        // Far mirrors: the 80 degree cap.
        near(
            CylinderWarp::new(
                &tumbler(CylinderAxis::X, false, 10.0),
                2000.0,
                Point2D::zero(),
                1000.0,
            )
            .unwrap()
            .reach_limit_mm(),
            80.0_f64.to_radians() * 5.0,
            0.02,
        );
        // A 200 mm object under a 110 mm lens: the field ends first, and the
        // furthest point allowed lands on its edge.
        let wide = CylinderWarp::new(
            &tumbler(CylinderAxis::X, false, 200.0),
            250.0,
            Point2D::new(55.0, 55.0),
            55.0,
        )
        .unwrap();
        let limit = wide.reach_limit_mm();
        assert!(limit < 80.0, "{limit}");
        near(wide.map(Point2D::new(55.0 + limit, 55.0)).x, 110.0, 1.0e-6);

        // Inside a 1000 mm bore with mirrors at 250: stop where the surface
        // has come half way up, acos(1 - 250 / 1000) = 41.4 degrees.
        let bore = CylinderWarp::new(
            &tumbler(CylinderAxis::X, true, 1000.0),
            250.0,
            Point2D::zero(),
            1.0e9,
        )
        .unwrap();
        near(bore.reach_limit_mm(), 0.75_f64.acos() * 500.0, 0.01);
        let edge = bore.map(Point2D::new(bore.reach_limit_mm(), 10.0));
        assert!(edge.x.is_finite() && edge.y.is_finite());
        near(edge.y, 20.0, 1.0e-6);
    }

    #[test]
    fn artwork_beyond_the_reach_is_refused_even_when_it_is_narrow() {
        let warp = warp(250.0);
        let limit = warp.reach_limit_mm();
        // A 4 mm line, far off centre.
        let far = [
            Point2D::new(55.0 + limit, 55.0),
            Point2D::new(55.0 + limit + 4.0, 55.0),
        ];
        let error = warp.bend(&far, MARK_TOLERANCE_MM).unwrap_err();
        assert_eq!(
            error,
            CylinderError::OutOfReach {
                reach_mm: limit + 4.0,
                limit_mm: limit
            }
        );
        assert!(error.to_string().starts_with("[cylinder_out_of_reach] "));
        // The same line at the centre is fine.
        assert!(
            warp.bend(
                &[Point2D::new(53.0, 55.0), Point2D::new(57.0, 55.0)],
                MARK_TOLERANCE_MM
            )
            .is_ok()
        );
    }

    /// The furthest the straight pieces of `bent` stray from the exact image
    /// of the line `from` to `to`.
    fn worst_error(warp: &CylinderWarp, from: Point2D, to: Point2D, bent: &[Point2D]) -> f64 {
        (0..=2000)
            .map(|step| {
                let exact = warp.map(from.lerp(&to, f64::from(step) / 2000.0));
                bent.windows(2)
                    .map(|pair| distance_to_segment(exact, pair[0], pair[1]))
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn bent_lines_stay_within_tolerance_of_the_exact_curve() {
        let cases = [
            (CylinderAxis::X, false, 75.0, 250.0),
            (CylinderAxis::Y, false, 20.0, 180.0),
            (CylinderAxis::X, true, 60.0, 250.0),
            (CylinderAxis::Y, true, 400.0, 300.0),
        ];
        // A fixed scatter of lines, so a failure can be repeated.
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1_u64 << 53) as f64
        };
        for (axis, concave, diameter, mirror) in cases {
            let warp = CylinderWarp::new(
                &tumbler(axis, concave, diameter),
                mirror,
                Point2D::new(55.0, 55.0),
                55.0,
            )
            .unwrap();
            let limit = warp.reach_limit_mm();
            for _ in 0..40 {
                let mut point = || {
                    let along = (next() * 2.0 - 1.0) * limit;
                    let across = (next() * 2.0 - 1.0) * 40.0;
                    match axis {
                        CylinderAxis::X => Point2D::new(55.0 + along, 55.0 + across),
                        CylinderAxis::Y => Point2D::new(55.0 + across, 55.0 + along),
                    }
                };
                let (from, to) = (point(), point());
                let (bent, added) = warp.bend(&[from, to], MARK_TOLERANCE_MM).unwrap();
                assert_eq!(bent.len(), added.len());
                assert!(!added[0] && !added[added.len() - 1]);
                assert!(added[1..added.len() - 1].iter().all(|added| *added));
                let error = worst_error(&warp, from, to, &bent);
                assert!(
                    error <= MARK_TOLERANCE_MM * 1.5,
                    "{error} mm off for {from:?} to {to:?} on {axis:?} concave={concave}"
                );
            }
        }
    }

    #[test]
    fn lines_that_stay_straight_get_no_extra_points() {
        let warp = warp(250.0);
        // Along the object: every point is the same distance round.
        let along = [Point2D::new(70.0, 10.0), Point2D::new(70.0, 100.0)];
        assert_eq!(warp.bend(&along, MARK_TOLERANCE_MM).unwrap().0.len(), 2);
        // Round the object through the centre: it only shortens.
        let round = [Point2D::new(30.0, 55.0), Point2D::new(80.0, 55.0)];
        assert_eq!(warp.bend(&round, MARK_TOLERANCE_MM).unwrap().0.len(), 2);
    }

    /// A line round the object 30 mm from the centre bows: its ends are
    /// pulled in to 29.07 mm while its middle stays at 30.
    #[test]
    fn a_line_round_the_object_away_from_the_centre_bows_and_is_split() {
        let warp = warp(250.0);
        let (from, to) = (Point2D::new(30.0, 85.0), Point2D::new(80.0, 85.0));
        let (bent, added) = warp.bend(&[from, to], MARK_TOLERANCE_MM).unwrap();
        near(bent[0].y, 55.0 + 29.066, 0.001);
        let middle = bent[bent.len() / 2];
        near(middle.x, 55.0, 1.0e-9);
        near(middle.y, 85.0, 1.0e-9);
        assert!((5..=17).contains(&bent.len()), "{} points", bent.len());
        assert_eq!(added.iter().filter(|added| !**added).count(), 2);
        assert!(worst_error(&warp, from, to, &bent) <= MARK_TOLERANCE_MM * 1.5);
        // A frame is allowed to be coarser.
        let frame = warp.bend(&[from, to], FRAME_TOLERANCE_MM).unwrap().0;
        assert!(frame.len() < bent.len());
    }

    /// A diagonal through the centre bends one way on each side, so its
    /// middle lies on the straight line between its ends.
    #[test]
    fn an_even_diagonal_through_the_centre_is_still_split() {
        let warp = warp(250.0);
        let (from, to) = (Point2D::new(25.0, 25.0), Point2D::new(85.0, 85.0));
        let (bent, _) = warp.bend(&[from, to], MARK_TOLERANCE_MM).unwrap();
        assert!(bent.len() > 2);
        assert!(worst_error(&warp, from, to, &bent) <= MARK_TOLERANCE_MM * 1.5);
    }

    #[test]
    fn a_program_keeps_its_strokes_and_marks_the_points_it_adds() {
        let warp = warp(250.0);
        let stroke = |kind, points: &[(f64, f64)]| GalvoStroke {
            motion: None,
            kind,
            z_offset_mm: 0.0,
            focus_drop_mm: 0.0,
            points: points.iter().map(|(x, y)| Point2D::new(*x, *y)).collect(),
        };
        let mark = GalvoStrokeKind::Mark { params_index: 0 };
        let mut program = GalvoProgram {
            strokes: vec![
                stroke(mark, &[(30.0, 85.0), (80.0, 85.0), (80.0, 30.0)]),
                stroke(mark, &[(70.0, 10.0), (70.0, 100.0)]),
            ],
            ..GalvoProgram::default()
        };
        let mut curved = program.clone();
        curved.smooth_points = vec![vec![false, true, false]];
        warp.apply(&mut curved).unwrap();
        assert_eq!(
            curved.smooth_points[0]
                .iter()
                .filter(|flag| !**flag)
                .count(),
            2
        );
        warp.apply(&mut program).unwrap();
        assert_eq!(program.strokes.len(), 2);
        assert_eq!(program.smooth_points.len(), 2);
        let first = &program.smooth_points[0];
        assert_eq!(first.len(), program.strokes[0].points.len());
        // The stroke's own three points are still corners.
        assert_eq!(first.iter().filter(|added| !**added).count(), 3);
        assert!(first.iter().any(|added| *added));
        assert_eq!(program.smooth_points[1], [false, false]);
        assert!(program.is_smooth(0, 1));
        assert!(!program.is_smooth(1, 1));
        assert!(!program.is_smooth(7, 0));

        // Out of reach anywhere refuses the whole program.
        let mut far = GalvoProgram {
            strokes: vec![stroke(mark, &[(55.0, 55.0), (110.0, 55.0)])],
            ..GalvoProgram::default()
        };
        assert!(matches!(
            warp.apply(&mut far),
            Err(CylinderError::OutOfReach { .. })
        ));
    }

    #[test]
    fn a_diameter_out_of_range_is_refused() {
        for diameter in [0.0, 2.9, 2000.1, f64::NAN] {
            let error = CylinderWarp::new(
                &tumbler(CylinderAxis::X, false, diameter),
                250.0,
                Point2D::zero(),
                55.0,
            )
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .starts_with("[cylinder_diameter_invalid] ")
            );
        }
    }

    #[test]
    fn a_coordinate_that_is_not_a_number_is_refused_wherever_it_sits() {
        assert!(wider(3.0, f64::NAN).is_nan());
        assert!(wider(f64::NAN, 3.0).is_nan());
        assert_eq!(wider(3.0, 2.0), 3.0);
        assert_eq!(wider(2.0, 3.0), 3.0);
        let warp = warp(250.0);
        let good = Point2D::new(50.0, 50.0);
        for points in [
            vec![Point2D::new(f64::NAN, 50.0), good],
            vec![good, Point2D::new(f64::NAN, 50.0), good],
        ] {
            assert!(warp.reach_of(&points).is_nan());
            assert_eq!(
                warp.bend(&points, MARK_TOLERANCE_MM),
                Err(CylinderError::InvalidCoordinate)
            );
        }
    }

    #[test]
    fn a_refusal_never_names_the_same_number_for_the_reach_and_the_limit() {
        let message = CylinderError::OutOfReach {
            reach_mm: 27.04,
            limit_mm: 27.01,
        }
        .to_string();
        assert!(message.contains("reaches 27.1 mm"), "{message}");
        assert!(message.contains("can take 27.0 mm"), "{message}");
        let exact = CylinderError::OutOfReach {
            reach_mm: 25.0,
            limit_mm: 14.0,
        }
        .to_string();
        assert!(exact.contains("reaches 25.0 mm"), "{exact}");
        assert!(exact.contains("can take 14.0 mm"), "{exact}");
    }
}
