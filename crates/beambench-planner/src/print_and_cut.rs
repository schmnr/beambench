//! Non-destructive Print & Cut transform application for planner segments.

use crate::error::{BoundsAxis, BoundsBoundary, BoundsViolation, PlannerError};
use crate::plan::{PlanSegment, ScanAxis, Scanline, raster_local_to_world};
use crate::validate::{FP_TOLERANCE_MM, validate_bounds};
use beambench_common::geometry::Point2D;
use beambench_core::{PrintAndCutAlignment, PrintAndCutError};

/// Snap tolerance (in degrees) below which a rotation is treated as an exact
/// cardinal multiple of 90°.
const EXACT_CARDINAL_TOL_DEG: f64 = 1e-4;

/// Orthogonal angle deadband (in degrees) used by downstream raster emitters
/// (`beambench-grbl`, `beambench-ruida`, `beambench-preview`, etc.). Any
/// non-zero local-frame raster angle strictly inside `(1e-4°, 0.5°)` of a
/// multiple of 90° would be misinterpreted as a world-space cardinal raster
/// by those emitters, so we fail closed instead of silently misplacing output.
const EMITTER_CARDINAL_DEADBAND_DEG: f64 = 0.5;

/// Whether the target output format supports rotated (`scan_angle_deg`) rasters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RasterRotationPolicy {
    /// Rotate `scan_angle_deg` and `scan_origin` cleanly where emitters support
    /// arbitrary scan angles, failing closed only inside the cardinal deadband.
    #[default]
    RotateScanAngle,
    /// Fail closed with a clear error if any non-cardinal rotation is applied
    /// to a raster segment (for raster formats that only support cardinal scans).
    CardinalOnly,
}

/// Apply a solved 2-point Print & Cut alignment to canvas-space plan segments
/// (prior to [`crate::apply_workspace_origin_transform`]).
pub fn apply_transform_to_segments(
    segments: &mut [PlanSegment],
    alignment: &PrintAndCutAlignment,
    raster_policy: RasterRotationPolicy,
) -> Result<(), PrintAndCutError> {
    let rot_quadrant = cardinal_quadrant(alignment.rotation_deg, EXACT_CARDINAL_TOL_DEG);
    let scale = alignment.scale;
    let tx = alignment.translation_mm.x;
    let ty = alignment.translation_mm.y;

    for segment in segments.iter_mut() {
        match segment {
            PlanSegment::Travel { start, end } => {
                *start = alignment.apply_point(*start);
                *end = alignment.apply_point(*end);
            }
            PlanSegment::Vector { polyline, .. } => {
                alignment.apply_points(polyline);
            }
            PlanSegment::Dot { points, .. } => {
                alignment.apply_points(points);
            }
            PlanSegment::Frame { path, .. } => {
                alignment.apply_points(path);
            }
            PlanSegment::GalvoPath { path, .. } => {
                path.transform_similarity(alignment);
            }
            PlanSegment::OffsetFill { .. } => {}
            PlanSegment::Raster {
                scanlines,
                line_interval_mm,
                scan_angle_deg,
                scan_origin,
                outlines,
                scan_axis,
                x_pixel_mm,
                ..
            } => {
                for outline in outlines.iter_mut() {
                    alignment.apply_polyline(outline);
                }

                let has_runs = scanlines.iter().any(|line| !line.runs.is_empty());
                if !has_runs {
                    *scan_origin = alignment.apply_point(*scan_origin);
                    *line_interval_mm *= scale;
                    if *x_pixel_mm > 0.0 {
                        *x_pixel_mm *= scale;
                    }
                    continue;
                }

                let raster_is_world_cardinal =
                    cardinal_quadrant(*scan_angle_deg, EMITTER_CARDINAL_DEADBAND_DEG).is_some();

                if raster_is_world_cardinal && let Some(quadrant) = rot_quadrant {
                    apply_cardinal_rotation_to_world_raster(
                        scanlines, scan_axis, quadrant, scale, tx, ty,
                    );
                    *scan_angle_deg = 0.0;
                    *scan_origin = Point2D::zero();
                } else {
                    if raster_policy == RasterRotationPolicy::CardinalOnly && rot_quadrant.is_none()
                    {
                        return Err(PrintAndCutError::UnsupportedRasterTransform {
                            reason: format!(
                                "non-cardinal rotation ({:.2}°) is not supported for this raster output format; use vector cuts or align the material squarely",
                                alignment.rotation_deg
                            ),
                        });
                    }

                    // Express the raster in a local origin-centered frame with
                    // effective angle `base_angle`, then compose with the
                    // alignment's rotation, scale, and translation.
                    let (new_origin, new_angle) = if raster_is_world_cardinal {
                        let center = world_raster_center(scanlines, *scan_axis);
                        match *scan_axis {
                            ScanAxis::Horizontal => {
                                for line in scanlines.iter_mut() {
                                    line.y_mm = (line.y_mm - center.y) * scale;
                                    line.runs.translate(-center.x);
                                    line.runs.scale(scale);
                                }
                                (
                                    alignment.apply_point(center),
                                    normalize_angle_deg(alignment.rotation_deg),
                                )
                            }
                            ScanAxis::Vertical => {
                                // World point is (y_mm, run_x). In a +90° rotated
                                // local frame around `center`:
                                //   world.x = cx - local_y => local_y = -(y_mm - cx)
                                //   world.y = cy + local_x => local_x = run_x - cy
                                for line in scanlines.iter_mut() {
                                    line.y_mm = -(line.y_mm - center.x) * scale;
                                    line.runs.translate(-center.y);
                                    line.runs.scale(scale);
                                }
                                (
                                    alignment.apply_point(center),
                                    normalize_angle_deg(90.0 + alignment.rotation_deg),
                                )
                            }
                        }
                    } else {
                        for line in scanlines.iter_mut() {
                            line.y_mm *= scale;
                            line.runs.scale(scale);
                        }
                        (
                            alignment.apply_point(*scan_origin),
                            normalize_angle_deg(*scan_angle_deg + alignment.rotation_deg),
                        )
                    };

                    if let Some(final_q) = cardinal_quadrant(new_angle, EXACT_CARDINAL_TOL_DEG) {
                        materialize_local_raster_as_cardinal(
                            scanlines, scan_axis, new_origin, final_q,
                        );
                        *scan_angle_deg = 0.0;
                        *scan_origin = Point2D::zero();
                    } else if cardinal_quadrant(new_angle, EMITTER_CARDINAL_DEADBAND_DEG).is_some()
                    {
                        return Err(PrintAndCutError::UnsupportedRasterTransform {
                            reason: format!(
                                "combined raster angle ({new_angle:.2}°) is within ±{EMITTER_CARDINAL_DEADBAND_DEG:.1}° of a cardinal axis and cannot be accurately rotated by raster scanlines; align the sheet closer to square or >= {EMITTER_CARDINAL_DEADBAND_DEG:.1}°, or disable raster layers"
                            ),
                        });
                    } else if raster_policy == RasterRotationPolicy::CardinalOnly {
                        return Err(PrintAndCutError::UnsupportedRasterTransform {
                            reason: format!(
                                "rotated raster scan angle ({new_angle:.2}°) is not supported for this raster output format"
                            ),
                        });
                    } else {
                        *scan_origin = new_origin;
                        *scan_angle_deg = new_angle;
                        *scan_axis = ScanAxis::Horizontal;
                    }
                }

                *line_interval_mm *= scale;
                if *x_pixel_mm > 0.0 {
                    *x_pixel_mm *= scale;
                }
            }
        }
    }

    Ok(())
}

/// Fail-closed bed-bounds check for transformed canvas-space segments,
/// including non-cardinal rotated raster scanlines whose world-space endpoints
/// are skipped by the legacy `validate_bounds` cardinal-only raster loop.
pub fn validate_transformed_canvas_bounds(
    segments: &[PlanSegment],
    bed_width_mm: f64,
    bed_height_mm: f64,
) -> Result<(), PlannerError> {
    validate_bounds(segments, bed_width_mm, bed_height_mm)?;

    for (idx, segment) in segments.iter().enumerate() {
        let PlanSegment::Raster {
            scanlines,
            scan_axis,
            scan_angle_deg,
            scan_origin,
            ..
        } = segment
        else {
            continue;
        };
        if scan_angle_deg.abs() <= EMITTER_CARDINAL_DEADBAND_DEG {
            continue;
        }
        for (line_idx, line) in scanlines.iter().enumerate() {
            let Some((min_x, max_x)) = line.runs.x_extent() else {
                continue;
            };
            for (end_label, lx) in [("start", min_x), ("end", max_x)] {
                let world = raster_local_to_world(
                    Point2D::new(lx, line.y_mm),
                    *scan_axis,
                    *scan_angle_deg,
                    *scan_origin,
                );
                if !world.x.is_finite() || !world.y.is_finite() {
                    return Err(PlannerError::InvalidSettings(
                        "Transformed raster coordinates must be finite.".into(),
                    ));
                }
                if world.x < -FP_TOLERANCE_MM {
                    return Err(PlannerError::BoundsExceeded(BoundsViolation::new(
                        BoundsAxis::X,
                        BoundsBoundary::Min,
                        world.x,
                        0.0,
                        idx,
                        format!("rotated raster scanline {line_idx} {end_label}"),
                        None,
                    )));
                }
                if world.x > bed_width_mm + FP_TOLERANCE_MM {
                    return Err(PlannerError::BoundsExceeded(BoundsViolation::new(
                        BoundsAxis::X,
                        BoundsBoundary::Max,
                        world.x,
                        bed_width_mm,
                        idx,
                        format!("rotated raster scanline {line_idx} {end_label}"),
                        None,
                    )));
                }
                if world.y < -FP_TOLERANCE_MM {
                    return Err(PlannerError::BoundsExceeded(BoundsViolation::new(
                        BoundsAxis::Y,
                        BoundsBoundary::Min,
                        world.y,
                        0.0,
                        idx,
                        format!("rotated raster scanline {line_idx} {end_label}"),
                        None,
                    )));
                }
                if world.y > bed_height_mm + FP_TOLERANCE_MM {
                    return Err(PlannerError::BoundsExceeded(BoundsViolation::new(
                        BoundsAxis::Y,
                        BoundsBoundary::Max,
                        world.y,
                        bed_height_mm,
                        idx,
                        format!("rotated raster scanline {line_idx} {end_label}"),
                        None,
                    )));
                }
            }
        }
    }

    Ok(())
}

/// Apply an exact cardinal rotation (`quadrant` in `0..=3`, multiples of 90°),
/// uniform `scale`, and translation `(tx, ty)` to a world-space cardinal raster.
fn apply_cardinal_rotation_to_world_raster(
    scanlines: &mut [Scanline],
    scan_axis: &mut ScanAxis,
    quadrant: u8,
    scale: f64,
    tx: f64,
    ty: f64,
) {
    match (*scan_axis, quadrant) {
        // 0°: (x, y) -> (s*x + tx, s*y + ty)
        (ScanAxis::Horizontal, 0) => {
            for line in scanlines.iter_mut() {
                line.y_mm = scale * line.y_mm + ty;
                line.runs.scale(scale);
                line.runs.translate(tx);
            }
        }
        (ScanAxis::Vertical, 0) => {
            for line in scanlines.iter_mut() {
                line.y_mm = scale * line.y_mm + tx;
                line.runs.scale(scale);
                line.runs.translate(ty);
            }
        }
        // +90°: (x, y) -> (-s*y + tx, s*x + ty)
        (ScanAxis::Horizontal, 1) => {
            *scan_axis = ScanAxis::Vertical;
            for line in scanlines.iter_mut() {
                line.y_mm = tx - scale * line.y_mm;
                line.runs.scale(scale);
                line.runs.translate(ty);
            }
            scanlines.reverse();
        }
        (ScanAxis::Vertical, 1) => {
            *scan_axis = ScanAxis::Horizontal;
            for line in scanlines.iter_mut() {
                line.y_mm = scale * line.y_mm + ty;
                line.runs.scale(scale);
                line.runs.reflect(tx);
            }
        }
        // 180°: (x, y) -> (-s*x + tx, -s*y + ty)
        (ScanAxis::Horizontal, 2) => {
            for line in scanlines.iter_mut() {
                line.y_mm = ty - scale * line.y_mm;
                line.runs.scale(scale);
                line.runs.reflect(tx);
            }
            scanlines.reverse();
        }
        (ScanAxis::Vertical, 2) => {
            for line in scanlines.iter_mut() {
                line.y_mm = tx - scale * line.y_mm;
                line.runs.scale(scale);
                line.runs.reflect(ty);
            }
            scanlines.reverse();
        }
        // 270° (-90°): (x, y) -> (s*y + tx, -s*x + ty)
        (ScanAxis::Horizontal, 3) => {
            *scan_axis = ScanAxis::Vertical;
            for line in scanlines.iter_mut() {
                line.y_mm = scale * line.y_mm + tx;
                line.runs.scale(scale);
                line.runs.reflect(ty);
            }
        }
        (ScanAxis::Vertical, 3) => {
            *scan_axis = ScanAxis::Horizontal;
            for line in scanlines.iter_mut() {
                line.y_mm = ty - scale * line.y_mm;
                line.runs.scale(scale);
                line.runs.translate(tx);
            }
            scanlines.reverse();
        }
        _ => unreachable!(),
    }
}

/// Convert a local-space raster whose net angle is an exact cardinal multiple
/// of 90° (`quadrant` in `0..=3`) back into a world-space cardinal raster.
fn materialize_local_raster_as_cardinal(
    scanlines: &mut [Scanline],
    scan_axis: &mut ScanAxis,
    origin: Point2D,
    quadrant: u8,
) {
    match quadrant {
        0 => {
            // world = (ox + lx, oy + ly)
            *scan_axis = ScanAxis::Horizontal;
            for line in scanlines.iter_mut() {
                line.y_mm += origin.y;
                line.runs.translate(origin.x);
            }
        }
        1 => {
            // world = (ox - ly, oy + lx)
            *scan_axis = ScanAxis::Vertical;
            for line in scanlines.iter_mut() {
                line.y_mm = origin.x - line.y_mm;
                line.runs.translate(origin.y);
            }
            scanlines.reverse();
        }
        2 => {
            // world = (ox - lx, oy - ly)
            *scan_axis = ScanAxis::Horizontal;
            for line in scanlines.iter_mut() {
                line.y_mm = origin.y - line.y_mm;
                line.runs.reflect(origin.x);
            }
            scanlines.reverse();
        }
        3 => {
            // world = (ox + ly, oy - lx)
            *scan_axis = ScanAxis::Vertical;
            for line in scanlines.iter_mut() {
                line.y_mm += origin.x;
                line.runs.reflect(origin.y);
            }
        }
        _ => unreachable!(),
    }
}

fn world_raster_center(scanlines: &[Scanline], scan_axis: ScanAxis) -> Point2D {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for line in scanlines {
        let Some((lo, hi)) = line.runs.x_extent() else {
            continue;
        };
        match scan_axis {
            ScanAxis::Horizontal => {
                min_x = min_x.min(lo);
                max_x = max_x.max(hi);
                min_y = min_y.min(line.y_mm);
                max_y = max_y.max(line.y_mm);
            }
            ScanAxis::Vertical => {
                min_x = min_x.min(line.y_mm);
                max_x = max_x.max(line.y_mm);
                min_y = min_y.min(lo);
                max_y = max_y.max(hi);
            }
        }
    }
    if !min_x.is_finite() {
        return Point2D::zero();
    }
    Point2D::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)
}

fn cardinal_quadrant(angle_deg: f64, tol_deg: f64) -> Option<u8> {
    let norm = angle_deg.rem_euclid(360.0);
    if norm < tol_deg || (360.0 - norm) < tol_deg {
        Some(0)
    } else if (norm - 90.0).abs() < tol_deg {
        Some(1)
    } else if (norm - 180.0).abs() < tol_deg {
        Some(2)
    } else if (norm - 270.0).abs() < tol_deg {
        Some(3)
    } else {
        None
    }
}

fn normalize_angle_deg(angle_deg: f64) -> f64 {
    let mut norm = (angle_deg + 180.0).rem_euclid(360.0) - 180.0;
    if norm <= -180.0 {
        norm += 360.0;
    }
    if norm.abs() < 1e-12 { 0.0 } else { norm }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DirectionMode, PowerMode, ScanDirection, ScanRun};
    use beambench_core::PrintAndCutMode;

    fn sample_raster(axis: ScanAxis, scan_angle_deg: f64, scan_origin: Point2D) -> PlanSegment {
        PlanSegment::Raster {
            scanlines: vec![
                Scanline {
                    y_mm: 20.0,
                    runs: vec![ScanRun {
                        start_x_mm: 10.0,
                        end_x_mm: 30.0,
                        power_values: vec![10, 20, 30],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 25.0,
                    runs: vec![ScanRun {
                        start_x_mm: 12.0,
                        end_x_mm: 28.0,
                        power_values: vec![40, 50],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 3000.0,
            layer_id: "layer-1".into(),
            cut_entry_id: "entry-1".into(),
            scan_angle_deg,
            scan_origin,
            overscan_mm: 2.0,
            outlines: Vec::new(),
            scan_axis: axis,
            power_max_percent: 80.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
            wait: Default::default(),
        }
    }

    fn raster_world_endpoints(segment: &PlanSegment) -> Vec<(Point2D, Point2D)> {
        let PlanSegment::Raster {
            scanlines,
            scan_axis,
            scan_angle_deg,
            scan_origin,
            ..
        } = segment
        else {
            panic!("expected raster");
        };
        let mut pts = Vec::new();
        for line in scanlines {
            for run in line.runs.iter() {
                let a = raster_local_to_world(
                    Point2D::new(run.start_x_mm, line.y_mm),
                    *scan_axis,
                    *scan_angle_deg,
                    *scan_origin,
                );
                let b = raster_local_to_world(
                    Point2D::new(run.end_x_mm, line.y_mm),
                    *scan_axis,
                    *scan_angle_deg,
                    *scan_origin,
                );
                pts.push((a, b));
            }
        }
        pts
    }

    fn alignment_for(angle_deg: f64, scale: f64, shift: Point2D) -> PrintAndCutAlignment {
        let d1 = Point2D::new(10.0, 10.0);
        let d2 = Point2D::new(110.0, 10.0);
        let rad = angle_deg.to_radians();
        let m1 = Point2D::new(d1.x + shift.x, d1.y + shift.y);
        let m2 = Point2D::new(
            m1.x + 100.0 * scale * rad.cos(),
            m1.y + 100.0 * scale * rad.sin(),
        );
        let mode = if (scale - 1.0).abs() < 1e-9 {
            PrintAndCutMode::AlignNoScale
        } else {
            PrintAndCutMode::AlignWithScale
        };
        PrintAndCutAlignment::solve(d1, d2, m1, m2, mode).unwrap()
    }

    #[test]
    fn transforms_vector_travel_and_frame_segments_accurately() {
        let align = alignment_for(25.0, 1.04, Point2D::new(12.0, -5.0));
        let p1 = Point2D::new(20.0, 20.0);
        let p2 = Point2D::new(60.0, 20.0);
        let p3 = Point2D::new(60.0, 50.0);

        let mut segments = vec![
            PlanSegment::Travel { start: p1, end: p2 },
            PlanSegment::Vector {
                polyline: vec![p1, p2, p3],
                closed: true,
                power_percent: 50.0,
                speed_mm_min: 1000.0,
                layer_id: "l1".into(),
                cut_entry_id: "e1".into(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
                wait: Default::default(),
            },
            PlanSegment::Frame {
                path: vec![p1, p2, p3, p1],
                power_percent: 0.0,
                speed_mm_min: 3000.0,
            },
        ];

        apply_transform_to_segments(&mut segments, &align, RasterRotationPolicy::RotateScanAngle)
            .unwrap();

        let PlanSegment::Travel { start, end } = &segments[0] else {
            panic!("travel");
        };
        assert!(start.distance_to(&align.apply_point(p1)) < 1e-9);
        assert!(end.distance_to(&align.apply_point(p2)) < 1e-9);

        let PlanSegment::Vector { polyline, .. } = &segments[1] else {
            panic!("vector");
        };
        assert!(polyline[0].distance_to(&align.apply_point(p1)) < 1e-9);
        assert!(polyline[1].distance_to(&align.apply_point(p2)) < 1e-9);
        assert!(polyline[2].distance_to(&align.apply_point(p3)) < 1e-9);

        let PlanSegment::Frame { path, .. } = &segments[2] else {
            panic!("frame");
        };
        assert!(path[2].distance_to(&align.apply_point(p3)) < 1e-9);
    }

    #[test]
    fn transforms_horizontal_vertical_and_angled_rasters_preserving_world_endpoints() {
        let cases = [
            (ScanAxis::Horizontal, 0.0, Point2D::zero(), 0.0, 1.05),
            (ScanAxis::Horizontal, 0.0, Point2D::zero(), 90.0, 1.0),
            (ScanAxis::Horizontal, 0.0, Point2D::zero(), 180.0, 1.03),
            (ScanAxis::Horizontal, 0.0, Point2D::zero(), -90.0, 0.96),
            (ScanAxis::Horizontal, 0.0, Point2D::zero(), 12.5, 1.02),
            (ScanAxis::Vertical, 0.0, Point2D::zero(), 0.0, 1.05),
            (ScanAxis::Vertical, 0.0, Point2D::zero(), 90.0, 1.0),
            (ScanAxis::Vertical, 0.0, Point2D::zero(), 180.0, 0.95),
            (ScanAxis::Vertical, 0.0, Point2D::zero(), -90.0, 1.04),
            (ScanAxis::Vertical, 0.0, Point2D::zero(), 15.0, 1.02),
            (
                ScanAxis::Horizontal,
                30.0,
                Point2D::new(40.0, 50.0),
                15.0,
                1.04,
            ),
            (
                ScanAxis::Horizontal,
                45.0,
                Point2D::new(40.0, 50.0),
                -45.0,
                1.0,
            ),
        ];

        for (axis, init_angle, init_origin, rot_deg, scale) in cases {
            let raster = sample_raster(axis, init_angle, init_origin);
            let align = alignment_for(rot_deg, scale, Point2D::new(100.0, 80.0));
            let expected: Vec<(Point2D, Point2D)> = raster_world_endpoints(&raster)
                .into_iter()
                .map(|(a, b)| (align.apply_point(a), align.apply_point(b)))
                .collect();

            let mut segments = vec![raster];
            apply_transform_to_segments(
                &mut segments,
                &align,
                RasterRotationPolicy::RotateScanAngle,
            )
            .unwrap_or_else(|e| panic!("case ({axis:?}, {init_angle}, {rot_deg}, {scale}): {e}"));

            let actual = raster_world_endpoints(&segments[0]);
            assert_eq!(actual.len(), expected.len());
            // Match each expected run (order of scanlines or run endpoints may
            // reverse on 90°/180°/270° reflections, preserving physical coverage).
            for (ea, eb) in &expected {
                let matched = actual.iter().any(|(aa, ab)| {
                    (aa.distance_to(ea) < 1e-6 && ab.distance_to(eb) < 1e-6)
                        || (aa.distance_to(eb) < 1e-6 && ab.distance_to(ea) < 1e-6)
                });
                assert!(
                    matched,
                    "case ({axis:?}, init={init_angle}, rot={rot_deg}, scale={scale}): expected ({ea:?}..{eb:?}) in {actual:?}"
                );
            }
        }
    }

    #[test]
    fn cardinal_only_policy_fails_closed_on_non_cardinal_raster_rotation() {
        let align = alignment_for(7.5, 1.0, Point2D::new(10.0, 10.0));
        let mut segments = vec![sample_raster(ScanAxis::Horizontal, 0.0, Point2D::zero())];
        let err =
            apply_transform_to_segments(&mut segments, &align, RasterRotationPolicy::CardinalOnly)
                .unwrap_err();
        assert!(matches!(
            err,
            PrintAndCutError::UnsupportedRasterTransform { .. }
        ));
    }

    #[test]
    fn deadband_raster_rotation_fails_closed_instead_of_misplacing_scanlines() {
        let align = alignment_for(0.25, 1.0, Point2D::new(10.0, 10.0));
        let mut segments = vec![sample_raster(ScanAxis::Horizontal, 0.0, Point2D::zero())];
        let err = apply_transform_to_segments(
            &mut segments,
            &align,
            RasterRotationPolicy::RotateScanAngle,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            PrintAndCutError::UnsupportedRasterTransform { .. }
        ));
    }

    #[test]
    fn validates_rotated_raster_bounds_fail_closed() {
        let invalid = sample_raster(ScanAxis::Horizontal, 45.0, Point2D::new(f64::NAN, 0.0));
        assert!(validate_transformed_canvas_bounds(&[invalid], 200., 200.).is_err());
        let align = alignment_for(15.0, 1.0, Point2D::new(380.0, 20.0));
        let mut segments = vec![sample_raster(ScanAxis::Horizontal, 0.0, Point2D::zero())];
        apply_transform_to_segments(&mut segments, &align, RasterRotationPolicy::RotateScanAngle)
            .unwrap();
        let err = validate_transformed_canvas_bounds(&segments, 400.0, 400.0).unwrap_err();
        assert!(matches!(err, PlannerError::BoundsExceeded(_)));
    }
}
