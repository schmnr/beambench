//! Validation functions for execution plans.

use crate::{
    error::{BoundsAxis, BoundsBoundary, BoundsViolation, PlannerError},
    plan::{ExecutionPlan, PlanSegment, ScanAxis},
};
use beambench_common::geometry::Point2D;
use beambench_core::{MachineProfile, Project};
use std::collections::HashMap;

/// Fail-closed check that every burn segment in `plan` resolves to a valid
/// `GcodeLaserSource` when `profile` declares multi-source G-code sources.
pub fn validate_gcode_sources(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> Result<(), String> {
    if profile.gcode_sources.is_empty() {
        return Ok(());
    }
    let entry_sources: HashMap<String, Option<&str>> = project
        .layers
        .iter()
        .flat_map(|layer| layer.entries.iter())
        .map(|entry| (entry.id.to_string(), entry.gcode_source_id.as_deref()))
        .collect();
    for segment in &plan.segments {
        let cut_entry_id = match segment {
            PlanSegment::Vector { cut_entry_id, .. }
            | PlanSegment::Dot { cut_entry_id, .. }
            | PlanSegment::Raster { cut_entry_id, .. } => cut_entry_id.as_str(),
            _ => continue,
        };
        if let Some(Some(source_id)) = entry_sources.get(cut_entry_id)
            && profile.find_gcode_source(source_id).is_none()
        {
            return Err(format!(
                "Unknown G-code laser source '{source_id}' on active machine profile '{}'",
                profile.name
            ));
        }
    }
    Ok(())
}

/// Validate a completed job in machine coordinates. Raster overscan can
/// extend the approach to a scan, but never the final parking destination.
pub fn validate_job_bounds(
    segments: &[PlanSegment],
    width: f64,
    height: f64,
) -> Result<(), PlannerError> {
    validate_bounds(segments, width, height)?;
    if let Some(PlanSegment::Travel { end, .. }) = segments.last() {
        let mut violation = None;
        record_point_violations(
            &mut violation,
            end,
            width,
            height,
            0.0,
            segments.len() - 1,
            "finish position",
            None,
        )?;
        if let Some(violation) = violation {
            return Err(PlannerError::BoundsExceeded(violation));
        }
    }
    Ok(())
}

/// Validate that all segments fall within workspace bounds.
///
/// Travel segments are allowed to extend beyond bed bounds by the maximum
/// overscan distance found in any raster segment, since the laser head must
/// accelerate/decelerate outside the burn region.
pub fn validate_bounds(
    segments: &[PlanSegment],
    bed_width_mm: f64,
    bed_height_mm: f64,
) -> Result<(), PlannerError> {
    if !bed_width_mm.is_finite() || !bed_height_mm.is_finite() {
        return Err(PlannerError::InvalidSettings(
            "Bed dimensions must be finite.".into(),
        ));
    }
    // Compute the maximum distance any raster travel endpoint might extend
    // past the bed boundary. This includes:
    // 1. The overscan (acceleration zone) itself
    // 2. The scanline start position may be slightly past the object bounds
    //    due to pixel-to-mm snapping
    // We compute this as the actual minimum/maximum raster travel position
    // to get an exact tolerance.
    let max_travel_overshoot =
        segments
            .iter()
            .fold(0.0_f64, |max_overshoot, segment| match segment {
                PlanSegment::Raster {
                    scanlines,
                    overscan_mm,
                    scan_axis,
                    ..
                } => {
                    // Run positions are X world coordinates for horizontal
                    // scans and Y world coordinates for vertical scans, so
                    // overshoot is measured against the matching bed dimension.
                    let run_limit = match scan_axis {
                        ScanAxis::Horizontal => bed_width_mm,
                        ScanAxis::Vertical => bed_height_mm,
                    };
                    let mut segment_overshoot = 0.0_f64;
                    for line in scanlines {
                        let Some((row_min, row_max)) = line.runs.x_extent() else {
                            continue;
                        };
                        let min_x = row_min - overscan_mm;
                        let max_x = row_max + overscan_mm;
                        segment_overshoot = segment_overshoot.max((-min_x).max(0.0));
                        segment_overshoot = segment_overshoot.max((max_x - run_limit).max(0.0));
                    }
                    max_overshoot.max(segment_overshoot)
                }
                _ => max_overshoot,
            });

    let mut worst_violation = None;
    for (idx, segment) in segments.iter().enumerate() {
        match segment {
            PlanSegment::Travel { start, end } => {
                record_point_violations(
                    &mut worst_violation,
                    start,
                    bed_width_mm,
                    bed_height_mm,
                    max_travel_overshoot,
                    idx,
                    "travel start",
                    None,
                )?;
                record_point_violations(
                    &mut worst_violation,
                    end,
                    bed_width_mm,
                    bed_height_mm,
                    max_travel_overshoot,
                    idx,
                    "travel end",
                    None,
                )?;
            }
            PlanSegment::GalvoPath {
                path,
                source_object_id,
                ..
            } => {
                let bounds = path.bounds();
                for point in [bounds.min, bounds.max] {
                    record_point_violations(
                        &mut worst_violation,
                        &point,
                        bed_width_mm,
                        bed_height_mm,
                        FP_TOLERANCE_MM,
                        idx,
                        "galvo path",
                        source_object_id.as_deref(),
                    )?;
                }
            }
            PlanSegment::Vector {
                polyline,
                source_object_id,
                ..
            } => {
                for (pt_idx, point) in polyline.iter().enumerate() {
                    record_point_violations(
                        &mut worst_violation,
                        point,
                        bed_width_mm,
                        bed_height_mm,
                        FP_TOLERANCE_MM,
                        idx,
                        &format!("vector point {}", pt_idx),
                        source_object_id.as_deref(),
                    )?;
                }
            }
            PlanSegment::Dot {
                points,
                source_object_id,
                ..
            } => {
                for (pt_idx, point) in points.iter().enumerate() {
                    record_point_violations(
                        &mut worst_violation,
                        point,
                        bed_width_mm,
                        bed_height_mm,
                        FP_TOLERANCE_MM,
                        idx,
                        &format!("dot point {}", pt_idx),
                        source_object_id.as_deref(),
                    )?;
                }
            }
            PlanSegment::Frame { path, .. } => {
                for (pt_idx, point) in path.iter().enumerate() {
                    record_point_violations(
                        &mut worst_violation,
                        point,
                        bed_width_mm,
                        bed_height_mm,
                        FP_TOLERANCE_MM,
                        idx,
                        &format!("frame point {}", pt_idx),
                        None,
                    )?;
                }
            }
            PlanSegment::Raster {
                scanlines,
                scan_angle_deg,
                scan_axis,
                scan_origin,
                overscan_mm,
                ..
            } => {
                if !scan_angle_deg.is_finite()
                    || !scan_origin.x.is_finite()
                    || !scan_origin.y.is_finite()
                    || !overscan_mm.is_finite()
                    || scanlines
                        .iter()
                        .any(|row| !row.y_mm.is_finite() || !row.runs.coordinates_are_finite())
                {
                    return Err(PlannerError::InvalidSettings(format!(
                        "Raster segment {idx} has non-finite coordinates."
                    )));
                }
                // Skip bounds checking for rotated raster segments — their
                // scanlines are in local space (centred at scan_origin) and
                // will be transformed to world coordinates by the G-code
                // emitter using scan_angle_deg / scan_origin.
                if scan_angle_deg.abs() > 0.5 {
                    continue;
                }

                // For horizontal scans, scanline.y_mm is the Y world
                // coordinate and run positions are X world coordinates.
                // For vertical scans the axes are swapped: scanline.y_mm
                // holds the X world coordinate (bounded by bed width) and
                // run positions hold Y (bounded by bed height).
                let (scanline_limit, scanline_axis, run_limit, run_axis) = match scan_axis {
                    ScanAxis::Horizontal => {
                        (bed_height_mm, BoundsAxis::Y, bed_width_mm, BoundsAxis::X)
                    }
                    ScanAxis::Vertical => {
                        (bed_width_mm, BoundsAxis::X, bed_height_mm, BoundsAxis::Y)
                    }
                };

                for (line_idx, scanline) in scanlines.iter().enumerate() {
                    // Check cross-axis coordinate
                    if scanline.y_mm < -FP_TOLERANCE_MM {
                        record_violation(
                            &mut worst_violation,
                            BoundsViolation::new(
                                scanline_axis,
                                BoundsBoundary::Min,
                                scanline.y_mm,
                                0.0,
                                idx,
                                format!("raster scanline {}", line_idx),
                                None,
                            ),
                        );
                    }
                    if scanline.y_mm > scanline_limit + FP_TOLERANCE_MM {
                        record_violation(
                            &mut worst_violation,
                            BoundsViolation::new(
                                scanline_axis,
                                BoundsBoundary::Max,
                                scanline.y_mm,
                                scanline_limit,
                                idx,
                                format!("raster scanline {}", line_idx),
                                None,
                            ),
                        );
                    }

                    // Check scan-axis ranges. Violations are reported per run, but
                    // the row extent bounds every run in it, so a row that fits
                    // needs no per-run decode at all.
                    let row_fits = scanline.runs.x_extent().is_none_or(|(lo, hi)| {
                        lo >= -FP_TOLERANCE_MM && hi <= run_limit + FP_TOLERANCE_MM
                    });
                    if row_fits {
                        continue;
                    }
                    for (run_idx, run) in scanline.runs.iter().enumerate() {
                        if run.start_x_mm < -FP_TOLERANCE_MM {
                            record_violation(
                                &mut worst_violation,
                                BoundsViolation::new(
                                    run_axis,
                                    BoundsBoundary::Min,
                                    run.start_x_mm,
                                    0.0,
                                    idx,
                                    format!("raster scanline {} run {} start", line_idx, run_idx),
                                    None,
                                ),
                            );
                        }
                        if run.start_x_mm > run_limit + FP_TOLERANCE_MM {
                            record_violation(
                                &mut worst_violation,
                                BoundsViolation::new(
                                    run_axis,
                                    BoundsBoundary::Max,
                                    run.start_x_mm,
                                    run_limit,
                                    idx,
                                    format!("raster scanline {} run {} start", line_idx, run_idx),
                                    None,
                                ),
                            );
                        }
                        if run.end_x_mm < -FP_TOLERANCE_MM {
                            record_violation(
                                &mut worst_violation,
                                BoundsViolation::new(
                                    run_axis,
                                    BoundsBoundary::Min,
                                    run.end_x_mm,
                                    0.0,
                                    idx,
                                    format!("raster scanline {} run {} end", line_idx, run_idx),
                                    None,
                                ),
                            );
                        }
                        if run.end_x_mm > run_limit + FP_TOLERANCE_MM {
                            record_violation(
                                &mut worst_violation,
                                BoundsViolation::new(
                                    run_axis,
                                    BoundsBoundary::Max,
                                    run.end_x_mm,
                                    run_limit,
                                    idx,
                                    format!("raster scanline {} run {} end", line_idx, run_idx),
                                    None,
                                ),
                            );
                        }
                    }
                }
            }
            PlanSegment::OffsetFill { .. } => {}
        }
    }

    match worst_violation {
        Some(violation) => Err(PlannerError::BoundsExceeded(violation)),
        None => Ok(()),
    }
}

/// Small tolerance for floating-point drift from geometric operations
/// (undo/redo, transform round-trips, boolean ops, etc.).
pub(crate) const FP_TOLERANCE_MM: f64 = 0.5;

#[allow(clippy::too_many_arguments)]
fn record_point_violations(
    worst: &mut Option<BoundsViolation>,
    point: &Point2D,
    bed_width_mm: f64,
    bed_height_mm: f64,
    tolerance: f64,
    segment_idx: usize,
    label: &str,
    source_object_id: Option<&str>,
) -> Result<(), PlannerError> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(PlannerError::InvalidSettings(format!(
            "Segment {segment_idx} has a non-finite {label}."
        )));
    }
    if point.x < -tolerance {
        record_violation(
            worst,
            BoundsViolation::new(
                BoundsAxis::X,
                BoundsBoundary::Min,
                point.x,
                0.0,
                segment_idx,
                label,
                source_object_id,
            ),
        );
    }
    if point.x > bed_width_mm + tolerance {
        record_violation(
            worst,
            BoundsViolation::new(
                BoundsAxis::X,
                BoundsBoundary::Max,
                point.x,
                bed_width_mm,
                segment_idx,
                label,
                source_object_id,
            ),
        );
    }
    if point.y < -tolerance {
        record_violation(
            worst,
            BoundsViolation::new(
                BoundsAxis::Y,
                BoundsBoundary::Min,
                point.y,
                0.0,
                segment_idx,
                label,
                source_object_id,
            ),
        );
    }
    if point.y > bed_height_mm + tolerance {
        record_violation(
            worst,
            BoundsViolation::new(
                BoundsAxis::Y,
                BoundsBoundary::Max,
                point.y,
                bed_height_mm,
                segment_idx,
                label,
                source_object_id,
            ),
        );
    }
    Ok(())
}

fn record_violation(worst: &mut Option<BoundsViolation>, candidate: BoundsViolation) {
    let should_replace = worst.as_ref().is_none_or(|current| {
        candidate.amount_mm > current.amount_mm
            || (candidate.amount_mm == current.amount_mm
                && current.source_object_id.is_none()
                && candidate.source_object_id.is_some())
    });
    if should_replace {
        *worst = Some(candidate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline};

    fn horizontal_raster_segment(y_mm: f64, start_x_mm: f64, end_x_mm: f64) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm,
                runs: vec![ScanRun {
                    start_x_mm,
                    end_x_mm,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
        }
    }

    #[test]
    fn rejects_nonfinite_motion_before_bounds_comparisons() {
        for invalid in [f64::NAN, f64::INFINITY] {
            for seg in [
                PlanSegment::Travel {
                    start: Point2D::new(invalid, 0.),
                    end: Point2D::zero(),
                },
                horizontal_raster_segment(invalid, 1., 2.),
                horizontal_raster_segment(1., 2., invalid),
            ] {
                assert!(validate_bounds(&[seg], 100., 100.).is_err());
            }
        }
    }

    #[test]
    fn validate_empty_segments_ok() {
        let result = validate_bounds(&[], 400.0, 300.0);
        assert!(result.is_ok());
    }

    #[test]
    fn validate_segments_within_bounds_ok() {
        let segments = vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(100.0, 100.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(50.0, 50.0), Point2D::new(150.0, 150.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1000.0,
                layer_id: "layer1".to_string(),
                cut_entry_id: String::new(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Frame {
                path: vec![
                    Point2D::new(0.0, 0.0),
                    Point2D::new(400.0, 0.0),
                    Point2D::new(400.0, 300.0),
                    Point2D::new(0.0, 300.0),
                ],
                power_percent: 10.0,
                speed_mm_min: 3000.0,
            },
        ];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_ok());
    }

    #[test]
    fn validate_vector_segment_exceeds_width() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(50.0, 50.0), Point2D::new(450.0, 100.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: Some("obj-outside".to_string()),
            source_subpath_index: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::X);
                assert_eq!(violation.boundary, BoundsBoundary::Max);
                assert_eq!(violation.coordinate_mm, 450.0);
                assert_eq!(violation.amount_mm, 50.0);
                assert_eq!(violation.source_object_id.as_deref(), Some("obj-outside"));
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_bounds_reports_the_worst_violation_not_the_first_point() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(-1.35, 50.0), Point2D::new(-8.0, 100.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: Some("logo".to_string()),
            source_subpath_index: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);

        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.coordinate_mm, -8.0);
                assert_eq!(violation.amount_mm, 8.0);
                assert_eq!(violation.geometry_label, "vector point 1");
                assert_eq!(violation.source_object_id.as_deref(), Some("logo"));
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_vector_segment_exceeds_height() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(50.0, 50.0), Point2D::new(100.0, 350.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::Y);
                assert_eq!(violation.boundary, BoundsBoundary::Max);
                assert_eq!(violation.coordinate_mm, 350.0);
                assert_eq!(violation.amount_mm, 50.0);
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_vector_segment_below_origin_reports_lower_bound() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(50.0, 50.0), Point2D::new(100.0, -1.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::Y);
                assert_eq!(violation.boundary, BoundsBoundary::Min);
                assert_eq!(violation.coordinate_mm, -1.0);
                assert_eq!(violation.amount_mm, 1.0);
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_travel_segment_exceeds_bounds() {
        let segments = vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(500.0, 100.0),
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::X);
                assert_eq!(violation.boundary, BoundsBoundary::Max);
                assert_eq!(violation.geometry_label, "travel end");
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_frame_segment_exceeds_bounds() {
        let segments = vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(450.0, 0.0),
                Point2D::new(450.0, 300.0),
            ],
            power_percent: 10.0,
            speed_mm_min: 3000.0,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
    }

    #[test]
    fn validate_raster_segment_within_bounds() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 100.0,
                runs: vec![ScanRun {
                    start_x_mm: 50.0,
                    end_x_mm: 350.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_ok());
    }

    #[test]
    fn validate_raster_coordinates_within_geometric_tolerance_ok() {
        let segments = vec![horizontal_raster_segment(
            -0.010_688_649_809_765_138,
            -0.25,
            400.25,
        )];

        let result = validate_bounds(&segments, 400.0, 300.0);

        assert!(result.is_ok());
    }

    #[test]
    fn validate_raster_scanline_materially_below_origin_reports_lower_bound() {
        let segments = vec![horizontal_raster_segment(-0.500_1, 50.0, 100.0)];

        let result = validate_bounds(&segments, 400.0, 300.0);

        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::Y);
                assert_eq!(violation.boundary, BoundsBoundary::Min);
                assert!(violation.geometry_label.contains("raster scanline"));
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_raster_run_endpoints_materially_below_origin_report_lower_bound() {
        let cases = [
            (horizontal_raster_segment(100.0, -0.500_1, 50.0), "start"),
            (horizontal_raster_segment(100.0, 50.0, -0.500_1), "end"),
        ];

        for (segment, expected_label) in cases {
            let result = validate_bounds(&[segment], 400.0, 300.0);

            match result {
                Err(PlannerError::BoundsExceeded(violation)) => {
                    assert_eq!(violation.axis, BoundsAxis::X);
                    assert_eq!(violation.boundary, BoundsBoundary::Min);
                    assert!(violation.geometry_label.contains(expected_label));
                }
                _ => panic!("Expected BoundsExceeded error"),
            }
        }
    }

    #[test]
    fn validate_raster_segment_y_exceeds_bounds() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 350.0,
                runs: vec![ScanRun {
                    start_x_mm: 50.0,
                    end_x_mm: 100.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::Y);
                assert_eq!(violation.boundary, BoundsBoundary::Max);
                assert!(violation.geometry_label.contains("scanline"));
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_raster_segment_x_exceeds_bounds() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 100.0,
                runs: vec![ScanRun {
                    start_x_mm: 50.0,
                    end_x_mm: 450.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::X);
                assert_eq!(violation.boundary, BoundsBoundary::Max);
                assert!(violation.geometry_label.contains("end"));
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_vertical_raster_cross_axis_x_within_bed_width_ok() {
        // Vertical scan axis: scanline.y_mm holds the X world coordinate.
        // On a 400x300 bed, x=350 is valid (within bed width) even though
        // it would exceed bed height — the horizontal-axis check must not
        // apply here.
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 350.0,
                runs: vec![ScanRun {
                    start_x_mm: 50.0,
                    end_x_mm: 250.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Vertical,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_ok());
    }

    #[test]
    fn validate_vertical_raster_run_y_exceeds_bed_height() {
        // Vertical scan axis: run start/end hold Y world coordinates.
        // On a 400x300 bed, a run end of 350 exceeds bed height even
        // though it would fit within bed width.
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 100.0,
                runs: vec![ScanRun {
                    start_x_mm: 50.0,
                    end_x_mm: 350.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Vertical,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded(violation)) => {
                assert_eq!(violation.axis, BoundsAxis::Y);
                assert_eq!(violation.boundary, BoundsBoundary::Max);
                assert!(violation.geometry_label.contains("end"));
            }
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    #[test]
    fn validate_travel_allows_right_edge_raster_overscan() {
        let segments = vec![
            PlanSegment::Raster {
                wait: Default::default(),
                scanlines: vec![Scanline {
                    y_mm: 100.0,
                    runs: vec![ScanRun {
                        start_x_mm: 395.0,
                        end_x_mm: 400.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                power_mode: PowerMode::Binary,
                speed_mm_min: 2000.0,
                layer_id: "layer1".to_string(),
                cut_entry_id: String::new(),
                scan_angle_deg: 0.0,
                scan_origin: Point2D::new(0.0, 0.0),
                overscan_mm: 5.0,
                outlines: vec![],
                scan_axis: ScanAxis::default(),
                power_max_percent: 100.0,
                power_min_percent: 0.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 0.0,
                depth_pass: None,
            },
            PlanSegment::Travel {
                start: Point2D::new(405.0, 100.0),
                end: Point2D::new(405.0, 110.0),
            },
        ];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_ok());
        // This travel would be invalid as the final parking move.
        assert!(validate_job_bounds(&segments, 400.0, 300.0).is_err());
    }

    #[test]
    fn validate_negative_coordinates_fail() {
        let segments = vec![PlanSegment::Travel {
            start: Point2D::new(-10.0, 50.0),
            end: Point2D::new(100.0, 100.0),
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
    }

    #[test]
    fn validate_vector_fp_drift_within_tolerance_ok() {
        // Floating-point drift from geometric operations (undo/redo, transforms)
        // can produce coordinates like -0.134mm. These should be accepted.
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(-0.134, 50.0), Point2D::new(400.25, 50.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_ok());
    }

    #[test]
    fn validate_vector_clearly_outside_bounds_fails() {
        // 1mm beyond bed should still fail (past the tolerance)
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(-1.0, 50.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        let result = validate_bounds(&segments, 400.0, 300.0);
        assert!(result.is_err());
    }
}
