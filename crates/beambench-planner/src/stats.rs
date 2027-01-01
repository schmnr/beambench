//! Statistics calculation for execution plans.

use crate::plan::{PlanSegment, PlannerCalibration, ScanDirection};

const RAPID_SPEED_MM_MIN: f64 = 10000.0;

/// Calculate total travel+work distance in mm.
pub fn calculate_distance(segments: &[PlanSegment]) -> f64 {
    segments.iter().map(segment_distance).sum()
}

/// Calculate estimated duration in seconds.
pub fn calculate_duration(segments: &[PlanSegment]) -> f64 {
    calculate_duration_with_calibration(segments, &PlannerCalibration::default())
}

/// Calculate duration using the active machine's motion limits.
pub fn calculate_duration_with_calibration(
    segments: &[PlanSegment],
    calibration: &PlannerCalibration,
) -> f64 {
    segments
        .iter()
        .map(|segment| segment_duration_with_calibration(segment, calibration))
        .sum()
}

fn segment_distance(segment: &PlanSegment) -> f64 {
    match segment {
        PlanSegment::GalvoPath { path, .. } => path.distance(),
        PlanSegment::Travel { start, end } => start.distance_to(end),
        PlanSegment::Vector {
            polyline, closed, ..
        } => crate::plan::vector_path_length(polyline, *closed),
        PlanSegment::Dot { points, .. } => points.windows(2).map(|w| w[0].distance_to(&w[1])).sum(),
        PlanSegment::Frame { path, .. } => path.windows(2).map(|w| w[0].distance_to(&w[1])).sum(),
        PlanSegment::Raster {
            scanlines,
            overscan_mm,
            ..
        } => {
            let (feed, rapid) = raster_distance_components(scanlines, *overscan_mm);
            feed + rapid
        }
        PlanSegment::OffsetFill { .. } => 0.0,
    }
}

/// Split raster motion into (feed_distance, rapid_distance).
///
/// Feed distance = each non-empty row's full burn envelope plus one lead-in
/// and lead-out. Internal white gaps remain part of the continuous row sweep
/// at engraving speed with the laser at zero power.
/// Rapid distance = travel between completed scanlines.
fn raster_distance_components(scanlines: &[crate::plan::Scanline], os: f64) -> (f64, f64) {
    use crate::plan::ScanDirection;

    let mut feed_dist = 0.0;
    let mut rapid_dist = 0.0;

    // Track the emitter's position after the previous row completes so the
    // inter-scanline rapid matches the G-code emitter.
    let mut prev_end: Option<(f64, f64)> = None; // (x, y) in planner coords

    for scanline in scanlines {
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        for run in &scanline.runs {
            min_x = min_x.min(run.start_x_mm.min(run.end_x_mm));
            max_x = max_x.max(run.start_x_mm.max(run.end_x_mm));
        }
        if !min_x.is_finite() {
            continue;
        }

        let (start_pos, end_pos, direction) = match scanline.direction {
            ScanDirection::LeftToRight => (min_x, max_x, 1.0),
            ScanDirection::RightToLeft => (max_x, min_x, -1.0),
        };
        let os_start = start_pos - direction * os;
        let os_end = end_pos + direction * os;

        feed_dist += max_x - min_x + 2.0 * os;
        if let Some((prev_x, prev_y)) = prev_end {
            let dx = os_start - prev_x;
            let dy = scanline.y_mm - prev_y;
            rapid_dist += (dx * dx + dy * dy).sqrt();
        }
        prev_end = Some((os_end, scanline.y_mm));
    }

    (feed_dist, rapid_dist)
}

/// Compute the estimated duration of a single plan segment in seconds.
pub fn segment_duration(segment: &PlanSegment) -> f64 {
    segment_duration_with_calibration(segment, &PlannerCalibration::default())
}

// For unit direction u, each motor sees a component a * |u|.
// At a corner use the direction of the velocity change.
fn directional_acceleration(
    cal: &PlannerCalibration,
    dx: f64,
    dy: f64,
    distance: f64,
) -> Option<f64> {
    let fallback = Some(positive(cal.acceleration_mm_s2)?);
    let Some([x, y]) = cal.acceleration_xy else {
        return fallback;
    };
    if positive(x).is_none() || positive(y).is_none() || distance <= 0. {
        return fallback;
    }
    positive((x / (dx.abs() / distance)).min(y / (dy.abs() / distance))).or(fallback)
}

pub fn segment_duration_with_calibration(
    segment: &PlanSegment,
    calibration: &PlannerCalibration,
) -> f64 {
    let rapid_speed = effective_speed(RAPID_SPEED_MM_MIN, calibration);
    let acceleration = positive(calibration.acceleration_mm_s2);
    segment.wait().total_secs()
        + match segment {
            PlanSegment::GalvoPath {
                path, speed_mm_min, ..
            } => move_duration_secs(
                path.distance(),
                effective_speed(*speed_mm_min, calibration),
                acceleration,
            ),
            PlanSegment::Travel { start, end } => {
                let dist = start.distance_to(end);
                move_duration_secs(
                    dist,
                    rapid_speed,
                    directional_acceleration(calibration, end.x - start.x, end.y - start.y, dist),
                )
            }
            PlanSegment::Vector {
                polyline,
                closed,
                speed_mm_min,
                ..
            } => path_duration_secs(polyline, *closed, *speed_mm_min, calibration),
            PlanSegment::Dot {
                points,
                dot_time_ms,
                ..
            } => {
                let travel_secs: f64 = points
                    .windows(2)
                    .map(|w| {
                        let d = w[0].distance_to(&w[1]);
                        move_duration_secs(
                            d,
                            rapid_speed,
                            directional_acceleration(
                                calibration,
                                w[1].x - w[0].x,
                                w[1].y - w[0].y,
                                d,
                            ),
                        )
                    })
                    .sum();
                let dwell_secs = (points.len() as f64) * (*dot_time_ms / 1000.0);
                travel_secs + dwell_secs
            }
            PlanSegment::Frame {
                path, speed_mm_min, ..
            } => path_duration_secs(path, false, *speed_mm_min, calibration),
            PlanSegment::Raster {
                scan_axis,
                scan_angle_deg,
                scanlines,
                overscan_mm,
                speed_mm_min,
                ..
            } => raster_duration_secs(
                scanlines,
                *scan_axis,
                *scan_angle_deg,
                *overscan_mm,
                effective_speed(*speed_mm_min, calibration),
                rapid_speed,
                calibration,
            ),
            PlanSegment::OffsetFill { .. } => 0.0,
        }
}

/// Model a continuous GRBL path, starting and ending at rest. Only timing
/// uses this look-ahead. Do not simplify or round the emitted artwork.
fn path_duration_secs(
    points: &[beambench_common::geometry::Point2D],
    closed: bool,
    speed_mm_min: f64,
    calibration: &PlannerCalibration,
) -> f64 {
    let feed = effective_speed(speed_mm_min, calibration);
    if points.len() < 2 || feed <= 0. {
        return 0.;
    }
    let accel = positive(calibration.acceleration_mm_s2);
    let (Some(a), Some(deviation)) = (
        accel,
        calibration
            .junction_deviation_mm
            .filter(|d| d.is_finite() && *d >= 0.),
    ) else {
        return move_duration_secs(crate::plan::vector_path_length(points, closed), feed, accel);
    };
    let limit_sq = (feed / 60.).powi(2);
    if !limit_sq.is_finite() || limit_sq <= 0. {
        return 0.;
    }
    let mut edges: Vec<(f64, f64, f64)> = Vec::with_capacity(points.len());
    let mut previous = None;
    let mut start = &points[0];
    for end in points[1..].iter().chain(closed.then_some(&points[0])) {
        let length = start.distance_to(end);
        if length <= 0. {
            continue;
        }
        if !length.is_finite() {
            return 0.;
        }
        let direction = ((end.x - start.x) / length, (end.y - start.y) / length);
        // Tangent-circle model: the allowed speed depends on the change
        // of direction, not the number of points approximating a line.
        let entry_sq = previous.map_or(0., |(x, y): (f64, f64)| {
            let dot = (x * direction.0 + y * direction.1).clamp(-1., 1.);
            if dot >= 1. - 1e-12 {
                return limit_sq;
            }
            let half = ((1. + dot) * 0.5).sqrt();
            let dx = direction.0 - x;
            let dy = direction.1 - y;
            let corner = if calibration.acceleration_xy.is_some() {
                directional_acceleration(calibration, dx, dy, (dx * dx + dy * dy).sqrt())
                    .unwrap_or(a)
            } else {
                a
            };
            limit_sq.min(corner * deviation * half / (1. - half))
        });
        let along =
            directional_acceleration(calibration, direction.0, direction.1, 1.).unwrap_or(a);
        edges.push((length, entry_sq, along));
        previous = Some(direction);
        start = end;
    }
    // Propagate the distance needed to brake backwards, then the speed
    // reachable from the previous corner forwards, using v² = u² + 2as.
    let mut exit_sq = 0.;
    for (length, entry_sq, a) in edges.iter_mut().rev() {
        *entry_sq = entry_sq.min(exit_sq + 2. * *a * *length);
        exit_sq = *entry_sq;
    }
    let mut total = 0.;
    let mut entry_sq = 0.;
    for (i, &(length, _, a)) in edges.iter().enumerate() {
        let exit_sq = edges
            .get(i + 1)
            .map_or(0., |&(_, next, _)| next.min(entry_sq + 2. * a * length));
        let mean_sq = (entry_sq + exit_sq) * 0.5;
        let peak_sq = limit_sq.min(mean_sq + a * length);
        let peak = peak_sq.sqrt();
        if peak == 0. {
            // Extremely small input values can underflow the squared speed.
            total += 2. * (length / a).sqrt();
            continue;
        }
        let cruise = (length - (peak_sq - mean_sq) / a).max(0.);
        total += (2. * peak - entry_sq.sqrt() - exit_sq.sqrt()) / a + cruise / peak;
        entry_sq = exit_sq;
    }
    total
}

fn positive(value: f64) -> Option<f64> {
    (value.is_finite() && value > 0.0).then_some(value)
}

fn effective_speed(requested_mm_min: f64, calibration: &PlannerCalibration) -> f64 {
    let requested = positive(requested_mm_min).unwrap_or(0.0);
    match positive(calibration.max_speed_mm_min) {
        Some(limit) => requested.min(limit),
        None => requested,
    }
}

/// Rest-to-rest trapezoidal (or triangular) move time. Raster pixel commands
/// within a row are deliberately modeled as one continuous sweep; inline S
/// changes do not create separate acceleration events in laser mode.
fn move_duration_secs(distance_mm: f64, speed_mm_min: f64, acceleration: Option<f64>) -> f64 {
    if !distance_mm.is_finite() || distance_mm <= 0.0 || speed_mm_min <= 0.0 {
        return 0.0;
    }
    let velocity = speed_mm_min / 60.0;
    let Some(acceleration) = acceleration else {
        return distance_mm / velocity;
    };
    let acceleration_distance = velocity * velocity / acceleration;
    if distance_mm >= acceleration_distance {
        2.0 * velocity / acceleration + (distance_mm - acceleration_distance) / velocity
    } else {
        2.0 * (distance_mm / acceleration).sqrt()
    }
}

fn raster_duration_secs(
    scanlines: &[crate::plan::Scanline],
    scan_axis: crate::plan::ScanAxis,
    scan_angle_deg: f64,
    overscan_mm: f64,
    feed_speed_mm_min: f64,
    rapid_speed_mm_min: f64,
    calibration: &PlannerCalibration,
) -> f64 {
    // Use the planner's scan basis for sweeps and inter-row moves.
    use beambench_common::geometry::Point2D;
    let basis = |x, y| {
        crate::plan::raster_local_to_world(
            Point2D::new(x, y),
            scan_axis,
            scan_angle_deg,
            Point2D::zero(),
        )
    };
    let along = basis(1., 0.);
    let across = basis(0., 1.);
    let sweep = directional_acceleration(calibration, along.x, along.y, 1.);
    let mut duration = 0.0;
    let mut previous_end: Option<(f64, f64)> = None;
    for scanline in scanlines {
        let Some((row_min, row_max)) = scanline.runs.x_extent() else {
            continue;
        };
        let (start, end, direction) = match scanline.direction {
            ScanDirection::LeftToRight => (row_min, row_max, 1.0),
            ScanDirection::RightToLeft => (row_max, row_min, -1.0),
        };
        let overscan_start = start - direction * overscan_mm;
        let overscan_end = end + direction * overscan_mm;
        if let Some((previous_x, previous_y)) = previous_end {
            let dx = overscan_start - previous_x;
            let dy = scanline.y_mm - previous_y;
            let transition_distance = (dx * dx + dy * dy).sqrt();
            let transition_speed = if calibration.slow_overscan_approach && overscan_mm > 0.0 {
                feed_speed_mm_min
            } else {
                rapid_speed_mm_min
            };
            duration += move_duration_secs(
                transition_distance,
                transition_speed,
                directional_acceleration(
                    calibration,
                    along.x * dx + across.x * dy,
                    along.y * dx + across.y * dy,
                    transition_distance,
                ),
            );
        }
        duration += move_duration_secs(
            row_max - row_min + 2.0 * overscan_mm,
            feed_speed_mm_min,
            sweep,
        );
        previous_end = Some((overscan_end, scanline.y_mm));
    }
    duration
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline};
    use beambench_common::geometry::Point2D;

    #[test]
    fn calculate_distance_empty_segments() {
        let segments = vec![];
        assert_eq!(calculate_distance(&segments), 0.0);
    }

    #[test]
    fn calculate_duration_empty_segments() {
        let segments = vec![];
        assert_eq!(calculate_duration(&segments), 0.0);
    }

    #[test]
    fn calculate_distance_single_travel() {
        let segments = vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(3.0, 4.0),
        }];

        let distance = calculate_distance(&segments);
        assert!((distance - 5.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_duration_single_travel() {
        let segments = vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(3.0, 4.0),
        }];

        let duration = calculate_duration(&segments);
        // Distance = 5mm, speed = 10000 mm/min
        // Duration = (5 / 10000) * 60 = 0.03 seconds
        assert!((duration - 0.03).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_vector_segment() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
            ],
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

        let distance = calculate_distance(&segments);
        // 0→10 = 10mm, 10→(10,10) = 10mm, total = 20mm
        assert!((distance - 20.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_duration_vector_segment() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
            ],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1200.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        let duration = calculate_duration(&segments);
        // Distance = 20mm, speed = 1200 mm/min
        // Duration = (20 / 1200) * 60 = 1.0 seconds
        assert!((duration - 1.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_frame_segment() {
        let segments = vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(100.0, 0.0),
                Point2D::new(100.0, 50.0),
            ],
            power_percent: 10.0,
            speed_mm_min: 3000.0,
        }];

        let distance = calculate_distance(&segments);
        // 100 + 50 = 150mm
        assert!((distance - 150.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_raster_segment() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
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

        let distance = calculate_distance(&segments);
        // 2 scanlines of 100mm each = 200mm
        // Plus 1 vertical move of 0.1mm = 0.1mm
        // Total = 200.1mm
        assert!((distance - 200.1).abs() < 1e-10);
    }

    #[test]
    fn calculate_duration_raster_segment() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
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

        let duration = calculate_duration(&segments);
        // Feed = 200mm burn at 2000 mm/min = (200/2000)*60 = 6.0s
        // Rapid = 0.1mm inter-scanline at 10000 mm/min = (0.1/10000)*60 = 0.0006s
        // Total ≈ 6.0006s
        let expected = (200.0 / 2000.0) * 60.0 + (0.1 / RAPID_SPEED_MM_MIN) * 60.0;
        assert!((duration - expected).abs() < 1e-10);
    }

    #[test]
    fn raster_timing_follows_the_world_scan_axis() {
        let lines = [Scanline {
            y_mm: 0.,
            runs: vec![ScanRun {
                start_x_mm: 0.,
                end_x_mm: 10.,
                power_values: vec![],
            }]
            .into(),
            direction: ScanDirection::LeftToRight,
        }];
        let cal = PlannerCalibration {
            acceleration_mm_s2: 100.,
            acceleration_xy: Some([400., 100.]),
            ..Default::default()
        };
        let time =
            |axis, degrees| raster_duration_secs(&lines, axis, degrees, 0., 6000., 6000., &cal);
        let horizontal = time(ScanAxis::Horizontal, 0.);
        let vertical = time(ScanAxis::Vertical, 90.);
        let angled = time(ScanAxis::Horizontal, 45.);
        assert!((vertical - 2. * horizontal).abs() < 1e-10);
        assert!(horizontal < angled && angled < vertical);
    }

    #[test]
    fn calculate_distance_mixed_segments() {
        let segments = vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(3.0, 4.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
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
                path: vec![Point2D::new(0.0, 0.0), Point2D::new(20.0, 0.0)],
                power_percent: 10.0,
                speed_mm_min: 3000.0,
            },
        ];

        let distance = calculate_distance(&segments);
        // Travel: 5mm, Vector: 10mm, Frame: 20mm = 35mm
        assert!((distance - 35.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_duration_mixed_segments_different_speeds() {
        let segments = vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(100.0, 0.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(60.0, 0.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1200.0,
                layer_id: "layer1".to_string(),
                cut_entry_id: String::new(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ];

        let duration = calculate_duration(&segments);
        // Travel: 100mm at 10000 mm/min = (100/10000)*60 = 0.6s
        // Vector: 60mm at 1200 mm/min = (60/1200)*60 = 3.0s
        // Total = 3.6s
        assert!((duration - 3.6).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_raster_multiple_runs_per_scanline() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![
                    ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 50.0,
                        power_values: vec![],
                    },
                    ScanRun {
                        start_x_mm: 60.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    },
                ]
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

        let distance = calculate_distance(&segments);
        // One continuous 0..100mm feed sweep; the 50..60 gap runs at S0.
        assert!((distance - 100.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_empty_polyline() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![],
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

        let distance = calculate_distance(&segments);
        assert_eq!(distance, 0.0);
    }

    #[test]
    fn calculate_distance_single_point_polyline() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(10.0, 10.0)],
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

        let distance = calculate_distance(&segments);
        assert_eq!(distance, 0.0);
    }

    #[test]
    fn calculate_distance_raster_with_overscan() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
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
        }];

        let distance = calculate_distance(&segments);
        // LTR line 0: burn=100 + os=10 = 110mm feed. os_end=105.
        // RTL line 1: burn=100 + os=10 = 110mm feed. os_start=105.
        // Rapid: (105,0)→(105,0.1) = 0.1mm
        // Total = 220 feed + 0.1 rapid = 220.1mm
        assert!((distance - 220.1).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_raster_overscan_multi_run() {
        // Two nearby runs share one continuous row sweep and one overscan pair.
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![
                    ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 4.0,
                        power_values: vec![],
                    },
                    ScanRun {
                        start_x_mm: 6.0,
                        end_x_mm: 10.0,
                        power_values: vec![],
                    },
                ]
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
        }];

        let distance = calculate_distance(&segments);
        // Row envelope 0..10 plus 5mm lead-in and lead-out = 20mm.
        // The 4..6 white gap is traversed once at engraving speed with S0.
        assert!((distance - 20.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_duration_raster_with_overscan() {
        // Verify duration splits feed (at engrave speed) and rapid (at rapid speed)
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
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
        }];

        let duration = calculate_duration(&segments);
        // Feed = 220mm at 2000 mm/min = (220/2000)*60 = 6.6s
        // Rapid = 0.1mm at 10000 mm/min = 0.0006s
        let expected = (220.0 / 2000.0) * 60.0 + (0.1 / RAPID_SPEED_MM_MIN) * 60.0;
        assert!((duration - expected).abs() < 1e-10);
    }

    #[test]
    fn calculate_distance_raster_unidirectional_return_travel() {
        // Unidirectional: both scanlines LTR, so emitter must rapid back
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 100.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Unidirectional,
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

        let distance = calculate_distance(&segments);
        // Feed = 200mm burn. Rapid from (100,0)→(0,0.1) = sqrt(100^2 + 0.1^2) ≈ 100.00005
        let rapid = (100.0_f64.powi(2) + 0.1_f64.powi(2)).sqrt();
        let expected = 200.0 + rapid;
        assert!((distance - expected).abs() < 1e-6);
    }

    #[test]
    fn calculate_duration_zero_speed() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(100.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 0.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        let duration = calculate_duration(&segments);
        assert_eq!(duration, 0.0);
    }

    #[test]
    fn calibrated_duration_clamps_requested_speed_to_machine_limit() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(60.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 6000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];
        let calibration = PlannerCalibration {
            max_speed_mm_min: 3000.0,
            ..PlannerCalibration::default()
        };

        assert!((calculate_duration_with_calibration(&segments, &calibration) - 1.2).abs() < 1e-10);
    }

    #[test]
    fn axis_timing_uses_edge_and_corner_directions() {
        let cal = PlannerCalibration {
            acceleration_mm_s2: 100.,
            acceleration_xy: Some([400., 100.]),
            junction_deviation_mm: Some(0.01),
            ..Default::default()
        };
        let time = |p: &[_]| path_duration_secs(p, false, 6000., &cal);
        let a = Point2D::new(0., 0.);
        let b = Point2D::new(10., 0.);
        let c = Point2D::new(10., 10.);
        assert!((time(&[a, b]) - 2. * (10_f64 / 400.).sqrt()).abs() < 1e-10);
        assert!((time(&[b, c]) - 2. * (10_f64 / 100.).sqrt()).abs() < 1e-10);
        assert!((time(&[a, c]) - time(&[b, c])).abs() < 1e-10);
        let corner_sq = 2_f64.sqrt() * (1. + 2_f64.sqrt());
        let edge = |acc: f64| (2. * (10. * acc + corner_sq / 2.).sqrt() - corner_sq.sqrt()) / acc;
        assert!((time(&[a, b, c]) - edge(400.) - edge(100.)).abs() < 1e-10);
        let circle = (0..=128)
            .map(|i| {
                let angle = f64::from(i) * std::f64::consts::TAU / 128.;
                Point2D::new(angle.cos() * 10., angle.sin() * 10.)
            })
            .collect::<Vec<_>>();
        let mut reverse = circle.clone();
        reverse.reverse();
        assert!((time(&circle) - time(&reverse)).abs() < 1e-9);
        let fallback = |axes| {
            path_duration_secs(
                &circle,
                false,
                6000.,
                &PlannerCalibration {
                    acceleration_xy: axes,
                    ..cal.clone()
                },
            )
        };
        assert!(time(&circle) < fallback(None));
        assert_eq!(fallback(Some([400., 0.])), fallback(None));
    }

    #[test]
    fn corner_time_models_straights_turns_reversals_and_short_edges() {
        let point = Point2D::new;
        let time = |points: &[_], closed, deviation| {
            path_duration_secs(
                points,
                closed,
                6000.,
                &PlannerCalibration {
                    acceleration_mm_s2: 100.,
                    junction_deviation_mm: deviation,
                    ..Default::default()
                },
            )
        };
        let a = point(0., 0.);
        let b = point(10., 0.);
        let c = point(10., 10.);
        let straight = time(&[a, point(20., 0.)], false, None);
        let split = time(
            &[a, b, b, point(19.99, 0.), point(20., 0.)],
            false,
            Some(0.01),
        );
        assert!((straight - split).abs() < 1e-9);
        let corner = time(&[a, b, c], false, Some(0.01));
        let reversal = time(&[a, b, a], false, Some(0.01));
        assert!(straight < corner && corner < reversal);
        let corner_sq = 1. + 2_f64.sqrt(); // a × deviation = 1
        let peak = (1000. + corner_sq / 2.).sqrt();
        assert!((corner - (4. * peak - 2. * corner_sq.sqrt()) / 100.).abs() < 1e-9);
        let square = [a, b, c, point(0., 10.)];
        assert_eq!(
            time(&square, true, Some(0.01)),
            time(&[a, b, c, square[3], a], false, Some(0.01))
        );
        let calibration = PlannerCalibration {
            acceleration_mm_s2: 100.,
            junction_deviation_mm: Some(0.01),
            ..Default::default()
        };
        for bad in [f64::NAN, f64::INFINITY, 1e-200] {
            assert_eq!(path_duration_secs(&square, true, bad, &calibration), 0.);
        }
        let frame = PlanSegment::Frame {
            path: vec![a, b, c],
            speed_mm_min: 6000.,
            power_percent: 0.,
        };
        assert_eq!(
            segment_duration_with_calibration(&frame, &calibration),
            corner
        );
        // A long straight approach split just before a corner must brake
        // well before the last short edge. Reversing tests forward reach.
        let near = point(9.99, 0.);
        for points in [[a, near, b, c], [c, b, near, a]] {
            assert!((time(&points, false, Some(0.01)) - corner).abs() < 1e-9);
        }
        assert!((reversal - 4. * (0.1_f64).sqrt()).abs() < 1e-9);
        assert_eq!(reversal, time(&[a, b], true, Some(0.01)));
        assert_eq!(reversal, time(&[a, b, c], false, Some(0.)));
        assert!(time(&[a, b, c], false, Some(0.05)) < corner);
        assert_eq!(time(&[a, b, c], false, None), straight);
        assert_eq!(time(&[a, a], true, Some(0.01)), 0.);
        let short = [a, point(0.001, 0.), point(0.001, 0.001)];
        assert!((time(&short, false, Some(1.)) - time(&short, false, None)).abs() < 1e-9);
    }

    #[test]
    fn calibrated_duration_models_acceleration_for_short_moves() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(100.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 6000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];
        let calibration = PlannerCalibration {
            acceleration_mm_s2: 100.0,
            ..PlannerCalibration::default()
        };

        // 100 mm at 100 mm/s needs the full distance to accelerate and
        // decelerate at 100 mm/s², so the rest-to-rest move takes 2 seconds.
        assert!((calculate_duration_with_calibration(&segments, &calibration) - 2.0).abs() < 1e-10);
    }

    #[test]
    fn raster_duration_uses_feed_speed_for_slow_overscan_row_transitions() {
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 10.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 10.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Unidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 600.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::zero(),
            overscan_mm: 1.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
        }];
        let fast = calculate_duration_with_calibration(
            &segments,
            &PlannerCalibration {
                max_speed_mm_min: 6000.0,
                ..PlannerCalibration::default()
            },
        );
        let slow = calculate_duration_with_calibration(
            &segments,
            &PlannerCalibration {
                max_speed_mm_min: 6000.0,
                slow_overscan_approach: true,
                ..PlannerCalibration::default()
            },
        );

        assert!(slow > fast + 1.0, "slow={slow}, fast={fast}");
    }
}
