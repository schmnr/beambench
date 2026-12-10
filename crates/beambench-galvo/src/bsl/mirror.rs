//! LCS2 instructions for a mirror-only frame. Disable-output is an immediate
//! control instruction. Speed and absolute jumps belong inside the list.
use beambench_common::geometry::Point2D;
use serde::Serialize;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod lcs2;

pub const MIRROR_SLOT: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum MirrorCall {
    DisableOutput,
    BeginList,
    SetJumpSpeed { mm_per_second: f64 },
    JumpAbsolute { x_mm: f64, y_mm: f64 },
    EndList,
}

pub struct MirrorList {
    speed_mm_s: f64,
    points: Vec<Point2D>,
}

/// Divide a jump into straight sections of at most 50 ms of nominal travel.
/// The Windows G3 SDK can clip longer moves at its 16-bit microsecond timer.
/// Keep the exact destination, including when two strokes meet at a point.
pub fn timed_jump_points(
    from: Point2D,
    to: Point2D,
    speed_mm_s: f64,
    max_points: usize,
) -> Result<impl ExactSizeIterator<Item = Point2D>, &'static str> {
    let max_distance_mm = speed_mm_s * 0.050;
    let distance = from.distance_to(&to);
    if !max_distance_mm.is_finite() || max_distance_mm <= 0.0 || !distance.is_finite() {
        return Err("G3 travel requires finite coordinates and a positive finite jump speed.");
    }
    let count = (distance / max_distance_mm).ceil().max(1.0);
    if count > max_points as f64 {
        return Err("The timed G3 travel exceeds the galvo command limit.");
    }
    let count = count as usize;
    Ok((0..count).map(move |index| {
        if index + 1 == count {
            to
        } else {
            from.lerp(&to, (index + 1) as f64 / count as f64)
        }
    }))
}

impl MirrorList {
    pub fn destinations(&self) -> &[Point2D] {
        &self.points
    }

    pub(crate) fn fits_work_area(&self, size_mm: f64) -> bool {
        self.points
            .iter()
            .all(|p| p.x.abs().max(p.y.abs()) <= size_mm / 2.0)
    }

    /// The planner supplies absolute, field-centered destinations in millimeters.
    /// Validate the entire path before the first SDK call can be made.
    pub fn new(
        field_width_mm: f64,
        field_height_mm: f64,
        speed_mm_min: f64,
        points: Vec<Point2D>,
    ) -> Result<Self, String> {
        if points.len() < 2 || points.last() != Some(&Point2D::zero()) {
            return Err("The mirror path must end at field center.".into());
        }
        Self::from_points(field_width_mm, field_height_mm, speed_mm_min, points)
    }

    fn from_points(
        field_width_mm: f64,
        field_height_mm: f64,
        speed_mm_min: f64,
        points: Vec<Point2D>,
    ) -> Result<Self, String> {
        if ![field_width_mm, field_height_mm]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
        {
            return Err("The mirror field must have positive finite dimensions.".into());
        }
        let speed_mm_s = speed_mm_min / 60.0;
        if !speed_mm_s.is_finite() || speed_mm_s <= 0.0 {
            return Err("The mirror jump speed must be positive and finite.".into());
        }
        for point in &points {
            if !point.x.is_finite()
                || !point.y.is_finite()
                || point.x.abs() > field_width_mm / 2.0
                || point.y.abs() > field_height_mm / 2.0
            {
                return Err("A mirror destination is outside the project field.".into());
            }
        }
        Ok(Self { speed_mm_s, points })
    }

    /// A bounded batch stays on the perimeter between passes. The executor
    /// parks the scanner after Stop while it still owns the card.
    pub fn preview_outline(width: f64, height: f64, outline: &[Point2D]) -> Result<Self, String> {
        const SPEED_MM_S: f64 = 3000.;
        // The most jumps in one batch: what the smallest rectangle already sends.
        const BATCH_JUMPS: usize = 512;
        if outline.len() < 4 || outline.first() != outline.last() {
            return Err("The G3 preview needs a closed perimeter.".into());
        }
        let length: f64 = outline.windows(2).map(|p| p[0].distance_to(&p[1])).sum();
        if !length.is_finite() || length <= 0. {
            return Err("The G3 preview has an empty or invalid perimeter.".into());
        }
        let laps = ((SPEED_MM_S / length).ceil().clamp(1., 128.) as usize)
            .min(BATCH_JUMPS / (outline.len() - 1))
            .max(1);
        let mut points = vec![outline[0]];
        for _ in 0..laps {
            points.extend_from_slice(&outline[1..]);
        }
        points.dedup();
        Self::from_points(width, height, SPEED_MM_S * 60., points)
    }

    /// The scanner starts each subsequent batch on the prior batch's last corner.
    /// LCS2 does not advance its write cursor for a repeated first destination.
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    pub(crate) fn preview_from_prior_corner(&self) -> Self {
        Self {
            speed_mm_s: self.speed_mm_s,
            points: self.points[1..].to_vec(),
        }
    }

    /// Divide the planned center-to-outline, perimeter and return legs before
    /// handing them to LCS2. On the G3, long SDK jumps finished early at slow
    /// speeds. A 50 ms section was verified to stage as one short move; the
    /// executor independently checks elapsed time because the initial physical
    /// position and actual mirror speed are not observable through list status.
    pub fn with_timed_frame_segments(self) -> Result<Self, String> {
        self.with_timed_travel()
    }

    /// After stroke statistics are recorded, an output-disabled trace can
    /// coalesce adjoining endpoints and split its travel at the planned speed.
    pub fn with_timed_travel(mut self) -> Result<Self, String> {
        self.points.dedup();
        if self.points.len() < 2 {
            return Err("The mirror path needs at least two distinct destinations.".into());
        }
        // Reserve commands for output disable, begin, speed and end of list.
        let max_jumps = crate::GalvoCompileConfig::default().max_commands - 4;
        let mut points = Vec::new();
        let mut from = Point2D::zero();
        for &to in &self.points {
            points.extend(timed_jump_points(
                from,
                to,
                self.speed_mm_s,
                max_jumps - points.len(),
            )?);
            from = to;
        }
        self.points = points;
        Ok(self)
    }

    /// Write and seal a list. Execution is a separate SDK operation.
    pub fn stage(
        &self,
        mut send: impl FnMut(MirrorCall) -> Result<(), String>,
    ) -> Result<(), String> {
        send(MirrorCall::DisableOutput)?;
        send(MirrorCall::BeginList)?;
        let body = (|| {
            send(MirrorCall::SetJumpSpeed {
                mm_per_second: self.speed_mm_s,
            })?;
            for p in &self.points {
                send(MirrorCall::JumpAbsolute {
                    x_mm: p.x,
                    y_mm: p.y,
                })?;
            }
            Ok::<_, String>(())
        })();
        // Even a rejected list instruction leaves an opened list to close.
        // A partial list is never reported as a prepared job.
        let sealed = send(MirrorCall::EndList);
        match (body, sealed) {
            (Err(body), Err(seal)) => Err(format!(
                "{body} Closing the incomplete list also failed: {seal}"
            )),
            (result, Ok(())) | (Ok(()), result) => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program() -> MirrorList {
        MirrorList::new(
            170.,
            170.,
            600.,
            vec![Point2D::new(-10., 5.), Point2D::zero()],
        )
        .unwrap()
    }

    #[test]
    fn faults_do_not_emit_later_jumps_or_reopen_a_list() {
        use MirrorCall::*;
        let expected = [
            DisableOutput,
            BeginList,
            SetJumpSpeed { mm_per_second: 10. },
            JumpAbsolute {
                x_mm: -10.,
                y_mm: 5.,
            },
            JumpAbsolute { x_mm: 0., y_mm: 0. },
            EndList,
        ];
        for fail_at in 0..=expected.len() {
            let mut calls = Vec::new();
            let result = program().stage(|call| {
                let failed = calls.len() == fail_at;
                calls.push(call);
                if failed {
                    Err("injected".into())
                } else {
                    Ok(())
                }
            });
            let mut want = expected[..(fail_at + 1).min(expected.len())].to_vec();
            if (2..expected.len() - 1).contains(&fail_at) {
                want.push(EndList);
            }
            assert_eq!(calls, want);
            assert_eq!(result.is_ok(), fail_at == expected.len());
        }
    }

    #[test]
    fn timed_frame_preserves_vertices_at_both_speeds_and_rejects_oversized_lists() {
        let corners = vec![
            Point2D::new(-10., 5.),
            Point2D::new(10., 5.),
            Point2D::new(10., -5.),
            Point2D::new(-10., -5.),
            Point2D::new(-10., 5.),
            Point2D::zero(),
        ];
        for (speed_mm_min, expected_jumps) in [(600., 166), (300., 330)] {
            let frame = MirrorList::new(170., 170., speed_mm_min, corners.clone())
                .unwrap()
                .with_timed_frame_segments()
                .unwrap();
            assert_eq!(frame.destinations().len(), expected_jumps);
            let mut next = corners.iter().peekable();
            let mut previous = Point2D::zero();
            let mut distance = 0.;
            for point in frame.destinations() {
                let leg = previous.distance_to(point);
                assert!(leg <= speed_mm_min / 60. * 0.050 + 1e-10);
                if next.peek() == Some(&point) {
                    next.next();
                }
                previous = *point;
                distance += leg;
            }
            assert!(next.next().is_none());
            assert_eq!(previous, Point2D::zero());
            assert!((distance - (60. + 2. * 10.0_f64.hypot(5.))).abs() < 1e-9);
        }
        let slow = MirrorList::new(170., 170., 1e-15, corners).unwrap();
        assert!(
            slow.with_timed_frame_segments()
                .err()
                .unwrap()
                .contains("command limit")
        );
    }

    #[test]
    fn repeated_corners_do_not_create_zero_length_sdk_jumps() {
        let center = Point2D::zero();
        let left = Point2D::new(-1., 0.);
        let right = Point2D::new(1., 0.);
        let frame = MirrorList::new(
            170.,
            170.,
            600.,
            vec![center, left, left, right, right, left, center, center],
        )
        .unwrap();
        let frame = frame.with_timed_frame_segments().unwrap();
        assert_eq!(frame.destinations().first(), Some(&center));
        assert_eq!(frame.destinations().last(), Some(&center));
        assert!(
            frame
                .destinations()
                .windows(2)
                .all(|pair| pair[0] != pair[1])
        );
        assert_eq!(
            frame.destinations().iter().filter(|&&p| p == left).count(),
            2
        );
        assert!(
            MirrorList::new(170., 170., 600., vec![center; 6])
                .unwrap()
                .with_timed_frame_segments()
                .is_err()
        );
    }

    #[test]
    fn preview_repeats_the_off_center_perimeter_without_retracing_the_approach() {
        let tl = Point2D::new(-12., 13.);
        let tr = Point2D::new(8., 13.);
        let br = Point2D::new(8., 3.);
        let bl = Point2D::new(-12., 3.);
        let outline = [tl, tr, br, bl, tl];
        let first = MirrorList::preview_outline(170., 170., &outline).unwrap();
        assert_eq!(first.destinations()[0], tl);
        let next = first.preview_from_prior_corner();
        assert_eq!(next.destinations().len(), 4 * 50);
        assert!(
            next.destinations()
                .chunks_exact(4)
                .all(|lap| lap == [tr, br, bl, tl])
        );
        assert!(MirrorList::preview_outline(10., 10., &outline).is_err());
        assert!(MirrorList::preview_outline(170., 170., &[tl; 5]).is_err());
    }

    #[test]
    fn preview_traces_an_outline_with_any_number_of_corners() {
        let triangle = [
            Point2D::new(0., 10.),
            Point2D::new(10., -10.),
            Point2D::new(-10., -10.),
            Point2D::new(0., 10.),
        ];
        let list = MirrorList::preview_outline(170., 170., &triangle).unwrap();
        let next = list.preview_from_prior_corner();
        assert!(
            next.destinations()
                .chunks_exact(3)
                .all(|lap| lap == &triangle[1..])
        );
        // An open path and a path of two points are not outlines.
        assert!(MirrorList::preview_outline(170., 170., &triangle[..3]).is_err());
        assert!(
            MirrorList::preview_outline(170., 170., &[triangle[0], triangle[1], triangle[0]])
                .is_err()
        );

        // Many corners on a short perimeter: fewer laps, never a longer batch
        // than the smallest rectangle sends.
        let mut ring: Vec<_> = (0..48)
            .map(|i| {
                let a = f64::from(i) * std::f64::consts::TAU / 48.;
                Point2D::new(2. * a.cos(), 2. * a.sin())
            })
            .collect();
        ring.push(ring[0]);
        let ring = MirrorList::preview_outline(170., 170., &ring).unwrap();
        assert_eq!(ring.preview_from_prior_corner().destinations().len(), 480);
    }

    #[test]
    fn invalid_units_and_destinations_are_refused_before_staging() {
        for (w, h, speed, p) in [
            (0., 170., 600., Point2D::zero()),
            (170., f64::NAN, 600., Point2D::zero()),
            (170., 170., f64::INFINITY, Point2D::zero()),
            (170., 170., 0., Point2D::zero()),
            (170., 170., 600., Point2D::new(86., 0.)),
            (170., 170., 600., Point2D::new(0., f64::NAN)),
        ] {
            assert!(MirrorList::new(w, h, speed, vec![p, Point2D::zero()]).is_err());
        }
        assert!(
            MirrorList::new(
                170.,
                170.,
                600.,
                vec![Point2D::zero(), Point2D::new(1., 0.)]
            )
            .is_err()
        );
    }
}
