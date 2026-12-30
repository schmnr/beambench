//! Execution plan extensions for advanced features.

use crate::plan::PlanSegment;
use beambench_common::AnchorPoint;
use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::FocusTestZMode;
use beambench_core::workspace::WorkspaceOrigin;

/// Insert tab gaps in vector segments.
///
/// Tabs are small uncut regions that hold parts in place during cutting.
/// Each tab creates a gap of `tab_width_mm` in the cut path where the laser
/// is off, holding the part in place. The original Vector segment is replaced
/// by alternating Vector/Travel segments.
pub fn apply_tabs(segments: &mut Vec<PlanSegment>, tab_count: u32, tab_width_mm: f64) {
    let mut i = 0;
    while i < segments.len() {
        let should_split = if let PlanSegment::Vector {
            polyline, closed, ..
        } = &segments[i]
        {
            *closed && polyline.len() >= 2 && tab_count > 0
        } else {
            false
        };

        if should_split {
            let replacement = generate_tabs(&segments[i], tab_count, tab_width_mm);
            let replacement_len = replacement.len();
            segments.splice(i..=i, replacement);
            i += replacement_len;
        } else {
            i += 1;
        }
    }
}

/// Apply positioned tabs (from per-object TabAnchors) to a set of segments.
///
/// Unlike `apply_tabs` which distributes tabs evenly, this function uses explicit
/// normalized positions (0.0–1.0) along the contour to place tab gaps.
pub fn apply_positioned_tabs(
    segments: &mut Vec<PlanSegment>,
    tab_positions: &[f64],
    tab_width_mm: f64,
) {
    if tab_positions.is_empty() || tab_width_mm <= 0.0 {
        return;
    }
    let mut i = 0;
    while i < segments.len() {
        let should_split = if let PlanSegment::Vector { polyline, .. } = &segments[i] {
            polyline.len() >= 2
        } else {
            false
        };

        if should_split {
            let replacement = generate_positioned_tabs(&segments[i], tab_positions, tab_width_mm);
            let replacement_len = replacement.len();
            segments.splice(i..=i, replacement);
            i += replacement_len;
        } else {
            i += 1;
        }
    }
}

/// Generate tab-split segments from a single Vector segment using explicit positions.
fn generate_positioned_tabs(
    segment: &PlanSegment,
    positions: &[f64],
    tab_width_mm: f64,
) -> Vec<PlanSegment> {
    let (
        polyline,
        is_closed,
        power_percent,
        speed_mm_min,
        layer_id,
        cut_entry_id,
        source_object_id,
        source_subpath_index,
        perf_enabled,
        perf_on,
        perf_off,
    ) = match segment {
        PlanSegment::Vector {
            polyline,
            closed,
            power_percent,
            speed_mm_min,
            layer_id,
            cut_entry_id,
            source_object_id,
            source_subpath_index,
            perforation_enabled,
            perforation_on_ms,
            perforation_off_ms,
            ..
        } => (
            polyline,
            *closed,
            *power_percent,
            *speed_mm_min,
            layer_id.clone(),
            cut_entry_id,
            source_object_id,
            source_subpath_index,
            *perforation_enabled,
            *perforation_on_ms,
            *perforation_off_ms,
        ),
        _ => return vec![segment.clone()],
    };

    let total_length = compute_path_length(polyline, is_closed);
    if total_length < f64::EPSILON {
        return vec![segment.clone()];
    }

    let half_tab = tab_width_mm / 2.0;

    // Compute split ranges from normalized positions.
    // For closed contours, tabs near the seam (position ~0 or ~1) wrap around:
    // the portion that extends past the end wraps to the start, and vice versa.
    let mut splits: Vec<(f64, f64)> = Vec::new();
    for &pos in positions {
        let center = pos.clamp(0.0, 1.0) * total_length;
        let raw_start = center - half_tab;
        let raw_end = center + half_tab;

        if is_closed && raw_start < 0.0 {
            // Tab wraps around the seam backward: split into two ranges
            // [0, raw_end] and [total_length + raw_start, total_length]
            let wrap_start = total_length + raw_start; // positive, near end
            if wrap_start < total_length - f64::EPSILON {
                splits.push((wrap_start, total_length));
            }
            if raw_end > f64::EPSILON {
                splits.push((0.0, raw_end.min(total_length)));
            }
        } else if is_closed && raw_end > total_length {
            // Tab wraps around the seam forward: split into two ranges
            // [raw_start, total_length] and [0, raw_end - total_length]
            if raw_start < total_length - f64::EPSILON {
                splits.push((raw_start.max(0.0), total_length));
            }
            let wrap_end = raw_end - total_length;
            if wrap_end > f64::EPSILON {
                splits.push((0.0, wrap_end));
            }
        } else {
            let start = raw_start.max(0.0);
            let end = raw_end.min(total_length);
            if end > start + f64::EPSILON {
                splits.push((start, end));
            }
        }
    }

    if splits.is_empty() {
        return vec![segment.clone()];
    }

    // Sort and collect critical distances
    splits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());

    let mut critical_dists: Vec<f64> = Vec::new();
    for &(s, e) in &splits {
        critical_dists.push(s);
        critical_dists.push(e);
    }
    critical_dists.sort_by(|a, b| a.partial_cmp(b).unwrap());
    critical_dists.dedup_by(|a, b| (*a - *b).abs() < f64::EPSILON);

    let sub_polylines = split_polyline_at_distances(polyline, &critical_dists, is_closed);

    let mut result: Vec<PlanSegment> = Vec::new();
    let mut interval_start = 0.0_f64;

    for (idx, sub) in sub_polylines.into_iter().enumerate() {
        if sub.len() < 2 {
            if idx < critical_dists.len() {
                interval_start = critical_dists[idx];
            }
            continue;
        }

        // Skip zero-length sub-polylines (e.g. duplicate-point segments at the seam)
        let geo_len = compute_path_length(&sub, false);
        if geo_len < f64::EPSILON {
            if idx < critical_dists.len() {
                interval_start = critical_dists[idx];
            }
            continue;
        }

        let interval_end = if idx < critical_dists.len() {
            critical_dists[idx]
        } else {
            total_length
        };

        let mid = (interval_start + interval_end) / 2.0;

        let is_tab = splits
            .iter()
            .any(|&(s, e)| mid >= s - f64::EPSILON && mid <= e + f64::EPSILON);

        if is_tab {
            let start = *sub.first().unwrap();
            let end = *sub.last().unwrap();
            result.push(PlanSegment::Travel { start, end });
        } else {
            result.push(PlanSegment::Vector {
                wait: Default::default(),
                polyline: sub,
                closed: false,
                power_percent,
                speed_mm_min,
                layer_id: layer_id.clone(),
                cut_entry_id: cut_entry_id.clone(),
                perforation_enabled: perf_enabled,
                perforation_on_ms: perf_on,
                perforation_off_ms: perf_off,
                source_object_id: source_object_id.clone(),
                source_subpath_index: *source_subpath_index,
            });
        }

        interval_start = interval_end;
    }

    if result.is_empty() {
        return vec![segment.clone()];
    }

    result
}

/// Generate tab-split segments from a single Vector segment.
///
/// Walks the polyline and inserts Travel gaps at evenly-spaced intervals.
/// Returns alternating Vector/Travel/Vector segments.
fn generate_tabs(segment: &PlanSegment, tab_count: u32, tab_width_mm: f64) -> Vec<PlanSegment> {
    let (
        polyline,
        is_closed,
        power_percent,
        speed_mm_min,
        layer_id,
        cut_entry_id,
        source_object_id,
        source_subpath_index,
        perf_enabled,
        perf_on,
        perf_off,
    ) = match segment {
        PlanSegment::Vector {
            polyline,
            closed,
            power_percent,
            speed_mm_min,
            layer_id,
            cut_entry_id,
            source_object_id,
            source_subpath_index,
            perforation_enabled,
            perforation_on_ms,
            perforation_off_ms,
            ..
        } => (
            polyline,
            *closed,
            *power_percent,
            *speed_mm_min,
            layer_id.clone(),
            cut_entry_id,
            source_object_id,
            source_subpath_index,
            *perforation_enabled,
            *perforation_on_ms,
            *perforation_off_ms,
        ),
        _ => return vec![segment.clone()],
    };

    let total_length = compute_path_length(polyline, is_closed);
    if total_length < f64::EPSILON {
        return vec![segment.clone()];
    }

    let half_tab = tab_width_mm / 2.0;
    let tab_spacing = total_length / tab_count as f64;

    // Compute distance from start for each tab center
    let mut tab_centers: Vec<f64> = Vec::with_capacity(tab_count as usize);
    for t in 0..tab_count {
        tab_centers.push(tab_spacing * (t as f64 + 0.5));
    }

    // Compute split distances: each tab center generates two split points
    // (center - half_tab, center + half_tab), clamped to [0, total_length].
    let mut splits: Vec<(f64, f64)> = Vec::new();
    for center in &tab_centers {
        let start = (center - half_tab).max(0.0);
        let end = (center + half_tab).min(total_length);
        if end > start + f64::EPSILON {
            splits.push((start, end));
        }
    }

    if splits.is_empty() {
        return vec![segment.clone()];
    }

    // Walk the polyline and split at the computed distances.
    // Collect all critical distances (tab starts and ends) and split
    // the polyline at those points.
    let mut critical_dists: Vec<f64> = Vec::new();
    for &(s, e) in &splits {
        critical_dists.push(s);
        critical_dists.push(e);
    }
    // Deduplicate and sort
    critical_dists.sort_by(|a, b| a.partial_cmp(b).unwrap());
    critical_dists.dedup_by(|a, b| (*a - *b).abs() < f64::EPSILON);

    // Split the polyline at each critical distance, producing sub-polylines
    let sub_polylines = split_polyline_at_distances(polyline, &critical_dists, is_closed);

    // Now assign each sub-polyline as either Vector or Travel.
    // Sub-polylines correspond to intervals:
    //   [0, critical_dists[0]], [critical_dists[0], critical_dists[1]], ...
    // Tab gaps are the intervals [split.0, split.1] for each split.
    let mut result: Vec<PlanSegment> = Vec::new();
    let mut interval_start = 0.0_f64;

    for (idx, sub) in sub_polylines.into_iter().enumerate() {
        if sub.len() < 2 {
            // Skip degenerate segments
            if idx < critical_dists.len() {
                interval_start = critical_dists[idx];
            }
            continue;
        }

        // Skip zero-length sub-polylines (e.g. duplicate-point segments at the seam)
        let geo_len = compute_path_length(&sub, false);
        if geo_len < f64::EPSILON {
            if idx < critical_dists.len() {
                interval_start = critical_dists[idx];
            }
            continue;
        }

        let interval_end = if idx < critical_dists.len() {
            critical_dists[idx]
        } else {
            total_length
        };

        let mid = (interval_start + interval_end) / 2.0;

        // Check if this interval falls inside any tab gap
        let is_tab = splits
            .iter()
            .any(|&(s, e)| mid >= s - f64::EPSILON && mid <= e + f64::EPSILON);

        if is_tab {
            // Travel segment (laser off) over the tab
            let start = *sub.first().unwrap();
            let end = *sub.last().unwrap();
            result.push(PlanSegment::Travel { start, end });
        } else {
            result.push(PlanSegment::Vector {
                wait: Default::default(),
                polyline: sub,
                closed: false, // split segments are no longer closed
                power_percent,
                speed_mm_min,
                layer_id: layer_id.clone(),
                cut_entry_id: cut_entry_id.clone(),
                perforation_enabled: perf_enabled,
                perforation_on_ms: perf_on,
                perforation_off_ms: perf_off,
                source_object_id: source_object_id.clone(),
                source_subpath_index: *source_subpath_index,
            });
        }

        interval_start = interval_end;
    }

    // Filter out empty or single-point segments
    if result.is_empty() {
        return vec![segment.clone()];
    }

    result
}

/// Split a polyline at specified cumulative distances along the path.
///
/// Returns `distances.len() + 1` sub-polylines. Each sub-polyline shares
/// the split point with its neighbor (the end of one is the start of the next).
///
/// When `closed` is true, the closing edge (last → first) is included in the
/// walk so that splits near the seam are handled correctly.
fn split_polyline_at_distances(
    polyline: &[Point2D],
    distances: &[f64],
    closed: bool,
) -> Vec<Vec<Point2D>> {
    let mut result: Vec<Vec<Point2D>> = Vec::new();
    let mut current_sub: Vec<Point2D> = vec![polyline[0]];
    let mut cumulative = 0.0_f64;
    let mut dist_idx = 0;

    // Number of edges: for closed polylines, include the closing edge (last → first)
    let n = polyline.len();
    let edge_count = if closed && n >= 3 { n } else { n - 1 };

    for edge in 0..edge_count {
        let from = polyline[edge];
        let to = polyline[(edge + 1) % n];
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let seg_len = (dx * dx + dy * dy).sqrt();

        if seg_len < f64::EPSILON {
            current_sub.push(to);
            continue;
        }

        let seg_start = cumulative;
        let seg_end = cumulative + seg_len;

        // Check if any split distances fall within this edge
        while dist_idx < distances.len() && distances[dist_idx] <= seg_end + f64::EPSILON {
            let d = distances[dist_idx];
            if d >= seg_start - f64::EPSILON && d <= seg_end + f64::EPSILON {
                // Interpolate the split point on this edge
                let t = if seg_len > f64::EPSILON {
                    ((d - seg_start) / seg_len).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let split_point = Point2D::new(from.x + dx * t, from.y + dy * t);
                current_sub.push(split_point);
                result.push(current_sub);
                current_sub = vec![split_point];
            }
            dist_idx += 1;
        }

        current_sub.push(to);
        cumulative = seg_end;
    }

    // Push the final sub-polyline
    if !current_sub.is_empty() {
        result.push(current_sub);
    }

    result
}

/// Translate every plan segment by `(dx, dy)` in the current coordinate
/// space. Callers use this to anchor non-absolute jobs: after the workspace
/// transform, the delta that moves the job-origin anchor onto the start-from
/// target (live head position or stored user origin) is applied here.
///
/// Mirrors `apply_workspace_origin_transform`'s per-variant structure:
/// vertical-axis raster runs hold Y coordinates (scanline.y_mm holds X), and
/// angled-raster scanlines are relative to `scan_origin`, so only the origin
/// moves.
pub fn translate_segments(segments: &mut [PlanSegment], dx: f64, dy: f64) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }

    for segment in segments.iter_mut() {
        match segment {
            PlanSegment::Travel { start, end } => {
                start.x += dx;
                start.y += dy;
                end.x += dx;
                end.y += dy;
            }
            PlanSegment::GalvoPath { path, .. } => path.translate(dx, dy),
            PlanSegment::Vector { polyline, .. } => {
                for point in polyline.iter_mut() {
                    point.x += dx;
                    point.y += dy;
                }
            }
            PlanSegment::Dot { points, .. } => {
                for point in points.iter_mut() {
                    point.x += dx;
                    point.y += dy;
                }
            }
            PlanSegment::Raster {
                scanlines,
                scan_origin,
                outlines,
                scan_angle_deg,
                scan_axis,
                ..
            } => {
                if scan_angle_deg.abs() <= f64::EPSILON {
                    match scan_axis {
                        crate::plan::ScanAxis::Horizontal => {
                            for scanline in scanlines.iter_mut() {
                                scanline.y_mm += dy;
                                scanline.runs.translate(dx);
                            }
                        }
                        crate::plan::ScanAxis::Vertical => {
                            for scanline in scanlines.iter_mut() {
                                scanline.y_mm += dx;
                                scanline.runs.translate(dy);
                            }
                        }
                    }
                } else {
                    scan_origin.x += dx;
                    scan_origin.y += dy;
                }

                for outline in outlines.iter_mut() {
                    for point in outline.points.iter_mut() {
                        point.x += dx;
                        point.y += dy;
                    }
                }
            }
            PlanSegment::Frame { path, .. } => {
                for point in path.iter_mut() {
                    point.x += dx;
                    point.y += dy;
                }
            }
            // Carries no geometry at this stage; resolved downstream.
            PlanSegment::OffsetFill { .. } => {}
        }
    }
}

fn flip_point_x(point: &mut Point2D, bed_width_mm: f64) {
    point.x = bed_width_mm - point.x;
}

fn flip_point_y(point: &mut Point2D, bed_height_mm: f64) {
    point.y = bed_height_mm - point.y;
}

/// Convert the planner's canvas-space coordinates into machine-space
/// coordinates for the configured workspace origin.
pub fn apply_workspace_origin_transform(
    segments: &mut [PlanSegment],
    origin: WorkspaceOrigin,
    bed_width_mm: f64,
    bed_height_mm: f64,
) {
    let flip_x = origin.flips_x();
    let flip_y = origin.flips_y();
    if !flip_x && !flip_y {
        return;
    }

    for segment in segments.iter_mut() {
        match segment {
            PlanSegment::Travel { start, end } => {
                if flip_x {
                    flip_point_x(start, bed_width_mm);
                    flip_point_x(end, bed_width_mm);
                }
                if flip_y {
                    flip_point_y(start, bed_height_mm);
                    flip_point_y(end, bed_height_mm);
                }
            }
            PlanSegment::GalvoPath { path, .. } => {
                if flip_x {
                    path.reflect_x(bed_width_mm);
                }
                if flip_y {
                    path.reflect(bed_height_mm);
                }
            }
            PlanSegment::Vector { polyline, .. } => {
                for point in polyline.iter_mut() {
                    if flip_x {
                        flip_point_x(point, bed_width_mm);
                    }
                    if flip_y {
                        flip_point_y(point, bed_height_mm);
                    }
                }
            }
            PlanSegment::Dot { points, .. } => {
                for point in points.iter_mut() {
                    if flip_x {
                        flip_point_x(point, bed_width_mm);
                    }
                    if flip_y {
                        flip_point_y(point, bed_height_mm);
                    }
                }
            }
            PlanSegment::Raster {
                scanlines,
                scan_origin,
                outlines,
                scan_angle_deg,
                scan_axis,
                ..
            } => {
                if scan_angle_deg.abs() <= f64::EPSILON {
                    match scan_axis {
                        crate::plan::ScanAxis::Horizontal => {
                            if flip_x {
                                for scanline in scanlines.iter_mut() {
                                    scanline.runs.reflect(bed_width_mm);
                                }
                            }
                            if flip_y {
                                for scanline in scanlines.iter_mut() {
                                    scanline.y_mm = bed_height_mm - scanline.y_mm;
                                }
                                // Source images are generated top row first. After
                                // a bottom-left workspace flip, execute the lowest
                                // physical row first so the raster begins at the
                                // machine's near/bottom side without mirroring the
                                // image itself.
                                scanlines.reverse();
                            }
                        }
                        crate::plan::ScanAxis::Vertical => {
                            if flip_x {
                                for scanline in scanlines.iter_mut() {
                                    scanline.y_mm = bed_width_mm - scanline.y_mm;
                                }
                                // Vertical scanlines step along X. After a top-right
                                // workspace flip, reverse scanline order so execution
                                // starts closest to the right-side machine X=0.
                                scanlines.reverse();
                            }
                            if flip_y {
                                for scanline in scanlines.iter_mut() {
                                    scanline.runs.reflect(bed_height_mm);
                                }
                            }
                        }
                    }
                } else {
                    if flip_x {
                        scan_origin.x = bed_width_mm - scan_origin.x;
                        *scan_angle_deg = 180.0 - *scan_angle_deg;
                        for scanline in scanlines.iter_mut() {
                            scanline.y_mm = -scanline.y_mm;
                        }
                    }
                    if flip_y {
                        scan_origin.y = bed_height_mm - scan_origin.y;
                        *scan_angle_deg = -*scan_angle_deg;
                        for scanline in scanlines.iter_mut() {
                            scanline.y_mm = -scanline.y_mm;
                        }
                    }
                }

                for outline in outlines.iter_mut() {
                    for point in outline.points.iter_mut() {
                        if flip_x {
                            flip_point_x(point, bed_width_mm);
                        }
                        if flip_y {
                            flip_point_y(point, bed_height_mm);
                        }
                    }
                }
            }
            PlanSegment::Frame { path, .. } => {
                for point in path.iter_mut() {
                    if flip_x {
                        flip_point_x(point, bed_width_mm);
                    }
                    if flip_y {
                        flip_point_y(point, bed_height_mm);
                    }
                }
            }
            PlanSegment::OffsetFill { .. } => {}
        }
    }
}

/// Machine-space position of the job-origin anchor on `bounds`.
///
/// Anchor names describe the design as the user sees it on the canvas
/// ("Top Left" is the design's top-left corner on screen). When the
/// workspace transform flipped Y (`WorkspaceOrigin::BottomLeft`), the canvas
/// "top" is the machine-space max-Y side; when it flipped X
/// (`WorkspaceOrigin::TopRight`), the canvas "left" is the machine-space max-X
/// side.
pub fn job_anchor_point_for_origin(
    anchor: AnchorPoint,
    bounds: &Bounds,
    workspace_origin: WorkspaceOrigin,
) -> (f64, f64) {
    let fx = match anchor {
        AnchorPoint::TopLeft | AnchorPoint::CenterLeft | AnchorPoint::BottomLeft => 0.0,
        AnchorPoint::TopCenter | AnchorPoint::Center | AnchorPoint::BottomCenter => 0.5,
        AnchorPoint::TopRight | AnchorPoint::CenterRight | AnchorPoint::BottomRight => 1.0,
    };
    let fy = match anchor {
        AnchorPoint::TopLeft | AnchorPoint::TopCenter | AnchorPoint::TopRight => 0.0,
        AnchorPoint::CenterLeft | AnchorPoint::Center | AnchorPoint::CenterRight => 0.5,
        AnchorPoint::BottomLeft | AnchorPoint::BottomCenter | AnchorPoint::BottomRight => 1.0,
    };
    let x = if workspace_origin.flips_x() {
        bounds.max.x - fx * bounds.width()
    } else {
        bounds.min.x + fx * bounds.width()
    };
    let y = if workspace_origin.flips_y() {
        bounds.max.y - fy * bounds.height()
    } else {
        bounds.min.y + fy * bounds.height()
    };
    (x, y)
}

/// Machine-space position of the job-origin anchor on `bounds` (legacy Y-flip helper).
pub fn job_anchor_point(origin: AnchorPoint, bounds: &Bounds, y_flipped: bool) -> (f64, f64) {
    let workspace_origin = if y_flipped {
        WorkspaceOrigin::BottomLeft
    } else {
        WorkspaceOrigin::TopLeft
    };
    job_anchor_point_for_origin(origin, bounds, workspace_origin)
}

/// Anchor non-absolute jobs: translate `segments` (already in machine space)
/// so the `job_origin` anchor of `content_bounds` lands exactly on `target`
/// (the live head position for Current Position, the stored origin for User
/// Origin).
pub fn anchor_segments_to_target_for_origin(
    segments: &mut [PlanSegment],
    job_origin: AnchorPoint,
    content_bounds: &Bounds,
    workspace_origin: WorkspaceOrigin,
    target: (f64, f64),
) {
    let anchor = job_anchor_point_for_origin(job_origin, content_bounds, workspace_origin);
    translate_segments(segments, target.0 - anchor.0, target.1 - anchor.1);
}

/// Anchor non-absolute jobs (legacy Y-flip helper).
pub fn anchor_segments_to_target(
    segments: &mut [PlanSegment],
    job_origin: AnchorPoint,
    content_bounds: &Bounds,
    y_flipped: bool,
    target: (f64, f64),
) {
    let workspace_origin = if y_flipped {
        WorkspaceOrigin::BottomLeft
    } else {
        WorkspaceOrigin::TopLeft
    };
    anchor_segments_to_target_for_origin(
        segments,
        job_origin,
        content_bounds,
        workspace_origin,
        target,
    );
}

/// Mirror canvas-space bounds through the configured workspace origin transform
/// so they describe the same region in machine space.
pub fn transform_bounds_for_origin(
    bounds: &Bounds,
    origin: WorkspaceOrigin,
    bed_width_mm: f64,
    bed_height_mm: f64,
) -> Bounds {
    let (min_x, max_x) = if origin.flips_x() {
        (bed_width_mm - bounds.max.x, bed_width_mm - bounds.min.x)
    } else {
        (bounds.min.x, bounds.max.x)
    };
    let (min_y, max_y) = if origin.flips_y() {
        (bed_height_mm - bounds.max.y, bed_height_mm - bounds.min.y)
    } else {
        (bounds.min.y, bounds.max.y)
    };
    Bounds::new(Point2D::new(min_x, min_y), Point2D::new(max_x, max_y))
}

/// Mirror canvas-space bounds through the workspace Y flip so they describe
/// the same region in machine space.
pub fn flip_bounds_y(bounds: &Bounds, bed_height_mm: f64) -> Bounds {
    transform_bounds_for_origin(bounds, WorkspaceOrigin::BottomLeft, 0.0, bed_height_mm)
}

/// Generate air assist G-code commands.
///
/// Returns (on_command, off_command).
pub fn air_assist_commands(enabled: bool) -> (String, String) {
    if enabled {
        ("M7".to_string(), "M9".to_string())
    } else {
        (String::new(), String::new())
    }
}

/// Generate Z-offset G-code command.
///
/// `AbsoluteWorkCoord` emits a single absolute move (the historical behavior used by normal jobs).
/// `RelativeTemporary` brackets the move in `G91`/`G90` so a delta can be applied without disturbing
/// the surrounding absolute-mode session — used by Focus Test transient jobs.
pub fn z_offset_command(z_mm: f64, mode: FocusTestZMode, feed_mm_min: f64) -> String {
    match mode {
        FocusTestZMode::AbsoluteWorkCoord => format!("G1 Z{z_mm:.3} F{feed_mm_min:.0}"),
        FocusTestZMode::RelativeTemporary => {
            format!("G91\nG1 Z{z_mm:.3} F{feed_mm_min:.0}\nG90")
        }
    }
}

// Helper functions

fn compute_path_length(points: &[Point2D], closed: bool) -> f64 {
    if points.len() < 2 {
        return 0.0;
    }

    let mut length = 0.0;
    for i in 1..points.len() {
        let dx = points[i].x - points[i - 1].x;
        let dy = points[i].y - points[i - 1].y;
        length += (dx * dx + dy * dy).sqrt();
    }

    // Include the closing edge (last → first) for closed polylines
    if closed && points.len() >= 3 {
        let first = points[0];
        let last = points[points.len() - 1];
        let dx = first.x - last.x;
        let dy = first.y - last.y;
        length += (dx * dx + dy * dy).sqrt();
    }

    length
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{ScanAxis, ScanDirection, ScanRun, Scanline};

    #[test]
    fn translate_segments_shifts_travel() {
        let mut segments = vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(10.0, 10.0),
        }];

        translate_segments(&mut segments, 5.0, 5.0);

        if let PlanSegment::Travel { start, end } = &segments[0] {
            assert_eq!(start.x, 5.0);
            assert_eq!(start.y, 5.0);
            assert_eq!(end.x, 15.0);
            assert_eq!(end.y, 15.0);
        }
    }

    #[test]
    fn job_anchor_point_covers_all_anchors_unflipped() {
        // Canvas-frame workspace (no Y flip): "top" is min-y.
        let bounds = Bounds::new(Point2D::new(100.0, 150.0), Point2D::new(140.0, 170.0));
        let cases = [
            (AnchorPoint::TopLeft, (100.0, 150.0)),
            (AnchorPoint::TopCenter, (120.0, 150.0)),
            (AnchorPoint::TopRight, (140.0, 150.0)),
            (AnchorPoint::CenterLeft, (100.0, 160.0)),
            (AnchorPoint::Center, (120.0, 160.0)),
            (AnchorPoint::CenterRight, (140.0, 160.0)),
            (AnchorPoint::BottomLeft, (100.0, 170.0)),
            (AnchorPoint::BottomCenter, (120.0, 170.0)),
            (AnchorPoint::BottomRight, (140.0, 170.0)),
        ];
        for (anchor, expected) in cases {
            assert_eq!(
                job_anchor_point(anchor, &bounds, false),
                expected,
                "anchor {anchor:?}"
            );
        }
    }

    #[test]
    fn job_anchor_point_flips_vertical_anchors_in_machine_space() {
        // After the BottomLeft-origin Y flip, the design's canvas "top" is
        // the machine-space max-y side.
        let bounds = Bounds::new(Point2D::new(100.0, 230.0), Point2D::new(140.0, 250.0));
        assert_eq!(
            job_anchor_point(AnchorPoint::TopLeft, &bounds, true),
            (100.0, 250.0)
        );
        assert_eq!(
            job_anchor_point(AnchorPoint::Center, &bounds, true),
            (120.0, 240.0)
        );
        assert_eq!(
            job_anchor_point(AnchorPoint::BottomRight, &bounds, true),
            (140.0, 230.0)
        );
    }

    #[test]
    fn anchor_segments_to_target_lands_anchor_on_target() {
        // Machine-space content rect (100,230)-(140,250) after a Y flip;
        // head parked at (50,40); Center anchor: the rect's center must land
        // exactly on the head, i.e. (30,30)-(70,50).
        let mut segments = vec![PlanSegment::Travel {
            start: Point2D::new(100.0, 230.0),
            end: Point2D::new(140.0, 250.0),
        }];
        let bounds = Bounds::new(Point2D::new(100.0, 230.0), Point2D::new(140.0, 250.0));

        anchor_segments_to_target(
            &mut segments,
            AnchorPoint::Center,
            &bounds,
            true,
            (50.0, 40.0),
        );

        if let PlanSegment::Travel { start, end } = &segments[0] {
            assert_eq!((start.x, start.y), (30.0, 30.0));
            assert_eq!((end.x, end.y), (70.0, 50.0));
        }
    }

    #[test]
    fn anchor_top_left_is_not_a_no_op_for_offset_content() {
        // Regression: TopLeft used to be skipped as a "no-op", leaving the
        // artwork at absolute coordinates plus the head offset — the job ran
        // to a strange location instead of starting at the head.
        let mut segments = vec![PlanSegment::Travel {
            start: Point2D::new(100.0, 230.0),
            end: Point2D::new(140.0, 250.0),
        }];
        let bounds = Bounds::new(Point2D::new(100.0, 230.0), Point2D::new(140.0, 250.0));

        // y_flipped: canvas top-left of the design is machine (min.x, max.y).
        anchor_segments_to_target(
            &mut segments,
            AnchorPoint::TopLeft,
            &bounds,
            true,
            (50.0, 40.0),
        );

        if let PlanSegment::Travel { start, end } = &segments[0] {
            // Anchor (100,250) -> target (50,40): shift (-50,-210).
            assert_eq!((start.x, start.y), (50.0, 20.0));
            assert_eq!((end.x, end.y), (90.0, 40.0));
        }
    }

    #[test]
    fn flip_bounds_y_mirrors_through_bed_height() {
        let canvas = Bounds::new(Point2D::new(100.0, 150.0), Point2D::new(140.0, 170.0));
        let machine = flip_bounds_y(&canvas, 400.0);
        assert_eq!((machine.min.x, machine.min.y), (100.0, 230.0));
        assert_eq!((machine.max.x, machine.max.y), (140.0, 250.0));
    }

    #[test]
    fn air_assist_enabled_returns_commands() {
        let (on, off) = air_assist_commands(true);
        assert_eq!(on, "M7");
        assert_eq!(off, "M9");
    }

    #[test]
    fn air_assist_disabled_returns_empty() {
        let (on, off) = air_assist_commands(false);
        assert_eq!(on, "");
        assert_eq!(off, "");
    }

    #[test]
    fn z_offset_absolute_formats_correctly() {
        let cmd = z_offset_command(5.5, FocusTestZMode::AbsoluteWorkCoord, 300.0);
        assert_eq!(cmd, "G1 Z5.500 F300");
    }

    #[test]
    fn z_offset_absolute_negative_value() {
        let cmd = z_offset_command(-2.5, FocusTestZMode::AbsoluteWorkCoord, 250.0);
        assert_eq!(cmd, "G1 Z-2.500 F250");
    }

    #[test]
    fn z_offset_relative_wraps_in_g91_g90() {
        let cmd = z_offset_command(0.5, FocusTestZMode::RelativeTemporary, 300.0);
        assert_eq!(cmd, "G91\nG1 Z0.500 F300\nG90");
    }

    #[test]
    fn apply_tabs_to_closed_path() {
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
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

        apply_tabs(&mut segments, 4, 2.0);

        // Should not crash, polyline should still exist
        if let PlanSegment::Vector { polyline, .. } = &segments[0] {
            assert!(!polyline.is_empty());
        }
    }

    #[test]
    fn raster_segment_offset_applied() {
        let mut segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 15.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: crate::plan::DirectionMode::Bidirectional,
            power_mode: crate::plan::PowerMode::Binary,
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

        translate_segments(&mut segments, 10.0, 20.0);

        if let PlanSegment::Raster { scanlines, .. } = &segments[0] {
            assert_eq!(scanlines[0].y_mm, 30.0);
            assert_eq!(scanlines[0].runs.get(0).unwrap().start_x_mm, 15.0);
            assert_eq!(scanlines[0].runs.get(0).unwrap().end_x_mm, 25.0);
        }
    }

    #[test]
    fn translate_segments_vertical_axis_raster_swaps_components() {
        // Vertical-axis rasters store X in scanline.y_mm and Y in the runs;
        // the translation must follow that layout (the old code shifted the
        // wrong components).
        let mut segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 15.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: crate::plan::DirectionMode::Bidirectional,
            power_mode: crate::plan::PowerMode::Binary,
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

        translate_segments(&mut segments, 10.0, 20.0);

        if let PlanSegment::Raster { scanlines, .. } = &segments[0] {
            assert_eq!(scanlines[0].y_mm, 20.0, "y_mm holds X, shifts by dx");
            assert_eq!(
                scanlines[0].runs.get(0).unwrap().start_x_mm,
                25.0,
                "runs hold Y, shift by dy"
            );
            assert_eq!(scanlines[0].runs.get(0).unwrap().end_x_mm, 35.0);
        }
    }

    #[test]
    fn translate_segments_angled_raster_moves_origin_only() {
        // Angled-raster scanlines are relative to scan_origin; only the
        // origin moves.
        let mut segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 15.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: crate::plan::DirectionMode::Bidirectional,
            power_mode: crate::plan::PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 30.0,
            scan_origin: Point2D::new(100.0, 200.0),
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

        translate_segments(&mut segments, 10.0, 20.0);

        if let PlanSegment::Raster {
            scanlines,
            scan_origin,
            ..
        } = &segments[0]
        {
            assert_eq!((scan_origin.x, scan_origin.y), (110.0, 220.0));
            assert_eq!(scanlines[0].y_mm, 10.0, "relative scanlines unchanged");
            assert_eq!(scanlines[0].runs.get(0).unwrap().start_x_mm, 5.0);
        }
    }

    #[test]
    fn frame_segment_offset_applied() {
        let mut segments = vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            power_percent: 10.0,
            speed_mm_min: 3000.0,
        }];

        translate_segments(&mut segments, 5.0, 5.0);

        if let PlanSegment::Frame { path, .. } = &segments[0] {
            assert_eq!(path[0].x, 5.0);
            assert_eq!(path[0].y, 5.0);
            assert_eq!(path[2].x, 15.0);
            assert_eq!(path[2].y, 15.0);
        }
    }

    #[test]
    fn open_tabs_clip_to_the_ends_and_never_wrap() {
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        // Single tab at 0.5 (midpoint of perimeter = 20mm along path)
        apply_tabs(&mut segments, 3, 2.);
        assert_eq!(segments.len(), 1);
        apply_positioned_tabs(&mut segments, &[0., 0.5], 2.);
        let cut: f64 = segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Vector {
                    polyline, closed, ..
                } => {
                    assert!(!closed);
                    Some(compute_path_length(polyline, false))
                }
                _ => None,
            })
            .sum();
        assert!((cut - 27.).abs() < 1e-6, "cut length {cut}");
    }

    #[test]
    fn positioned_tab_at_midpoint_splits_into_three() {
        // Closed square without duplicate endpoint (matches flatten_vecpath output).
        // 4 vertices, perimeter = 40 (closing edge 0,10 → 0,0 included implicitly).
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        // Single tab at 0.5 (midpoint of perimeter = 20mm along path)
        apply_positioned_tabs(&mut segments, &[0.5], 3.0);

        // Should produce: Vector + Travel + Vector
        assert!(
            segments.len() >= 3,
            "Expected at least 3 segments, got {}",
            segments.len()
        );
        let has_travel = segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Travel { .. }));
        assert!(has_travel, "Should contain a Travel segment");
        let vectors: Vec<_> = segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .collect();
        assert!(
            vectors.len() >= 2,
            "Should contain at least 2 Vector segments"
        );
        // All Vector segments should be open (closed: false)
        for v in &vectors {
            if let PlanSegment::Vector { closed, .. } = v {
                assert!(!closed, "Split Vector segments should be open");
            }
        }
    }

    #[test]
    fn positioned_tabs_multiple_positions() {
        // Closed square without duplicate endpoint.
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        // Two tabs at 0.25 and 0.75
        apply_positioned_tabs(&mut segments, &[0.25, 0.75], 2.0);

        // Should produce 5 segments: V + T + V + T + V
        let travel_count = segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Travel { .. }))
            .count();
        assert_eq!(
            travel_count, 2,
            "Expected 2 Travel segments, got {travel_count}"
        );
    }

    #[test]
    fn positioned_tabs_empty_positions_no_change() {
        // Closed square without duplicate endpoint.
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        apply_positioned_tabs(&mut segments, &[], 2.0);

        assert_eq!(
            segments.len(),
            1,
            "Empty positions should not change segments"
        );
    }

    #[test]
    fn positioned_tab_near_seam_splits_on_closing_edge() {
        // Closed square: 4 vertices, perimeter = 40.
        // Tab at position 0.95 = 38mm, which falls on the closing edge
        // (0,10) → (0,0) spanning 30..40mm.
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        // Tab at 0.95, width 2mm → gap at 36..40mm on the closing edge
        apply_positioned_tabs(&mut segments, &[0.95], 2.0);

        let has_travel = segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Travel { .. }));
        assert!(
            has_travel,
            "Tab near seam should produce a Travel segment on the closing edge"
        );
        let vectors: Vec<_> = segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .collect();
        assert!(
            vectors.len() >= 2,
            "Should split into at least 2 Vector segments"
        );
        assert_no_zero_length_segments(&segments);
    }

    #[test]
    fn positioned_tab_at_seam_wraps_around() {
        // Closed square: 4 vertices, perimeter = 40.
        // Tab at position 1.0 = 40mm with width 4mm → wraps around seam:
        // should produce gap at [38, 40] and [0, 2].
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        apply_positioned_tabs(&mut segments, &[1.0], 4.0);

        // Should wrap and produce travel segments at both ends
        let travel_count = segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Travel { .. }))
            .count();
        assert!(
            travel_count >= 2,
            "Seam-wrapping tab should produce at least 2 Travel segments, got {travel_count}"
        );
        assert_no_zero_length_segments(&segments);
    }

    #[test]
    fn positioned_tab_at_zero_wraps_around() {
        // Tab at position 0.0 with width 4mm → wraps backward:
        // should produce gap at [0, 2] and [38, 40].
        let mut segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 10.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }];

        apply_positioned_tabs(&mut segments, &[0.0], 4.0);

        let travel_count = segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Travel { .. }))
            .count();
        assert!(
            travel_count >= 2,
            "Seam-wrapping tab at 0.0 should produce at least 2 Travel segments, got {travel_count}"
        );
        assert_no_zero_length_segments(&segments);
    }

    /// Assert that no emitted segment has zero geometric length.
    fn assert_no_zero_length_segments(segments: &[PlanSegment]) {
        for (i, seg) in segments.iter().enumerate() {
            match seg {
                PlanSegment::Vector { polyline, .. } => {
                    let len = compute_path_length(polyline, false);
                    assert!(
                        len > f64::EPSILON,
                        "Vector segment {i} has zero geometric length"
                    );
                }
                PlanSegment::Travel { start, end } => {
                    let d = start.distance_to(end);
                    assert!(
                        d > f64::EPSILON,
                        "Travel segment {i} has zero geometric length"
                    );
                }
                _ => {}
            }
        }
    }

    #[test]
    fn top_right_workspace_origin_transforms_vector_frame_and_rasters_without_mirroring() {
        use crate::plan::{
            DirectionMode, PlanWait, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };

        let bed_w = 900.0;
        let bed_h = 600.0;

        // 1. Vector, Travel, Frame, Horizontal Grayscale Raster, Vertical Raster, and 45-deg Angled Raster.
        let mut segments = vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(100.0, 50.0),
            },
            PlanSegment::Vector {
                layer_id: "l1".into(),
                source_object_id: None,
                source_subpath_index: None,
                cut_entry_id: "e1".into(),
                polyline: vec![
                    Point2D::new(100.0, 50.0),
                    Point2D::new(150.0, 50.0),
                    Point2D::new(150.0, 80.0),
                ],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1200.0,
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                wait: PlanWait::default(),
            },
            PlanSegment::Frame {
                path: vec![
                    Point2D::new(100.0, 50.0),
                    Point2D::new(150.0, 50.0),
                    Point2D::new(150.0, 80.0),
                    Point2D::new(100.0, 80.0),
                    Point2D::new(100.0, 50.0),
                ],
                power_percent: 0.0,
                speed_mm_min: 3000.0,
            },
            PlanSegment::Raster {
                layer_id: "l2".into(),
                cut_entry_id: "e2".into(),
                scanlines: vec![Scanline {
                    y_mm: 100.0,
                    runs: vec![ScanRun {
                        start_x_mm: 100.0,
                        end_x_mm: 103.0,
                        power_values: vec![30, 120, 240],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                speed_mm_min: 6000.0,
                power_mode: PowerMode::Grayscale,
                scan_angle_deg: 0.0,
                scan_origin: Point2D::new(0.0, 0.0),
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 80.0,
                power_min_percent: 0.0,
                overscan_mm: 0.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 0.0,
                depth_pass: None,
                outlines: Vec::new(),
                wait: PlanWait::default(),
            },
            PlanSegment::Raster {
                layer_id: "l3".into(),
                cut_entry_id: "e3".into(),
                scanlines: vec![
                    Scanline {
                        y_mm: 100.0,
                        runs: vec![ScanRun {
                            start_x_mm: 20.0,
                            end_x_mm: 60.0,
                            power_values: vec![],
                        }]
                        .into(),
                        direction: ScanDirection::LeftToRight,
                    },
                    Scanline {
                        y_mm: 110.0,
                        runs: vec![ScanRun {
                            start_x_mm: 20.0,
                            end_x_mm: 60.0,
                            power_values: vec![],
                        }]
                        .into(),
                        direction: ScanDirection::RightToLeft,
                    },
                ],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                speed_mm_min: 6000.0,
                power_mode: PowerMode::Binary,
                scan_angle_deg: 0.0,
                scan_origin: Point2D::new(0.0, 0.0),
                scan_axis: ScanAxis::Vertical,
                power_max_percent: 80.0,
                power_min_percent: 0.0,
                overscan_mm: 0.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 0.0,
                depth_pass: None,
                outlines: Vec::new(),
                wait: PlanWait::default(),
            },
            PlanSegment::Raster {
                layer_id: "l4".into(),
                cut_entry_id: "e4".into(),
                scanlines: vec![Scanline {
                    y_mm: 10.0,
                    runs: vec![ScanRun {
                        start_x_mm: 5.0,
                        end_x_mm: 25.0,
                        power_values: vec![50, 200],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                speed_mm_min: 6000.0,
                power_mode: PowerMode::Grayscale,
                scan_angle_deg: 35.0,
                scan_origin: Point2D::new(200.0, 150.0),
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 80.0,
                power_min_percent: 0.0,
                overscan_mm: 0.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 0.0,
                depth_pass: None,
                outlines: Vec::new(),
                wait: PlanWait::default(),
            },
        ];

        // Compute pre-transform world endpoints for the angled raster to prove exact preservation.
        let orig_angle_rad = 35.0_f64.to_radians();
        let orig_pt = |u: f64, v: f64| {
            Point2D::new(
                200.0 + u * orig_angle_rad.cos() - v * orig_angle_rad.sin(),
                150.0 + u * orig_angle_rad.sin() + v * orig_angle_rad.cos(),
            )
        };
        let p_start_canvas = orig_pt(5.0, 10.0);
        let p_end_canvas = orig_pt(25.0, 10.0);

        apply_workspace_origin_transform(&mut segments, WorkspaceOrigin::TopRight, bed_w, bed_h);

        // Travel
        if let PlanSegment::Travel { start, end } = &segments[0] {
            assert_eq!((start.x, start.y), (900.0, 0.0));
            assert_eq!((end.x, end.y), (800.0, 50.0));
        } else {
            panic!("expected Travel");
        }

        // Vector: X flipped (900 - x), Y unchanged.
        if let PlanSegment::Vector { polyline, .. } = &segments[1] {
            assert_eq!(polyline[0], Point2D::new(800.0, 50.0));
            assert_eq!(polyline[1], Point2D::new(750.0, 50.0));
            assert_eq!(polyline[2], Point2D::new(750.0, 80.0));
        } else {
            panic!("expected Vector");
        }

        // Frame
        if let PlanSegment::Frame { path, .. } = &segments[2] {
            assert_eq!(path[0], Point2D::new(800.0, 50.0));
            assert_eq!(path[1], Point2D::new(750.0, 50.0));
            assert_eq!(path[2], Point2D::new(750.0, 80.0));
            assert_eq!(path[3], Point2D::new(800.0, 80.0));
        } else {
            panic!("expected Frame");
        }

        // Horizontal grayscale raster: Y unchanged (100), X reflected to [797, 800], powers reversed.
        if let PlanSegment::Raster { scanlines, .. } = &segments[3] {
            assert_eq!(scanlines[0].y_mm, 100.0);
            let run = scanlines[0].runs.get(0).unwrap();
            assert!((run.start_x_mm - 797.0).abs() < 1e-9);
            assert!((run.end_x_mm - 800.0).abs() < 1e-9);
            assert_eq!(run.power_values, vec![240, 120, 30]);
        } else {
            panic!("expected Horizontal Raster");
        }

        // Vertical raster: X scanlines reflected and reversed (790 then 800), Y runs unchanged [20, 60].
        if let PlanSegment::Raster { scanlines, .. } = &segments[4] {
            assert_eq!(scanlines[0].y_mm, 790.0);
            assert_eq!(scanlines[1].y_mm, 800.0);
            let r0 = scanlines[0].runs.get(0).unwrap();
            assert_eq!((r0.start_x_mm, r0.end_x_mm), (20.0, 60.0));
        } else {
            panic!("expected Vertical Raster");
        }

        // Angled raster: rotated world points land at exact (bed_w - canvas.x, canvas.y)
        // with pixel order untouched because local u still runs start -> end.
        if let PlanSegment::Raster {
            scanlines,
            scan_angle_deg,
            scan_origin,
            ..
        } = &segments[5]
        {
            let rad = scan_angle_deg.to_radians();
            let run = scanlines[0].runs.get(0).unwrap();
            assert_eq!(run.power_values, vec![50, 200]);
            let v = scanlines[0].y_mm;
            let mapped = |u: f64| {
                Point2D::new(
                    scan_origin.x + u * rad.cos() - v * rad.sin(),
                    scan_origin.y + u * rad.sin() + v * rad.cos(),
                )
            };
            let m_start = mapped(run.start_x_mm);
            let m_end = mapped(run.end_x_mm);
            assert!((m_start.x - (bed_w - p_start_canvas.x)).abs() < 1e-9);
            assert!((m_start.y - p_start_canvas.y).abs() < 1e-9);
            assert!((m_end.x - (bed_w - p_end_canvas.x)).abs() < 1e-9);
            assert!((m_end.y - p_end_canvas.y).abs() < 1e-9);
        } else {
            panic!("expected Angled Raster");
        }
    }

    #[test]
    fn top_right_job_anchor_and_bounds_transform_flip_horizontal_anchors_only() {
        let canvas = Bounds::new(Point2D::new(100.0, 50.0), Point2D::new(140.0, 70.0));
        let machine = transform_bounds_for_origin(&canvas, WorkspaceOrigin::TopRight, 900.0, 600.0);
        assert_eq!((machine.min.x, machine.min.y), (760.0, 50.0));
        assert_eq!((machine.max.x, machine.max.y), (800.0, 70.0));

        // Design TopLeft (canvas 100,50) is machine (800, 50) = (max.x, min.y).
        assert_eq!(
            job_anchor_point_for_origin(AnchorPoint::TopLeft, &machine, WorkspaceOrigin::TopRight),
            (800.0, 50.0)
        );
        // Design TopRight (canvas 140,50) is machine (760, 50) = (min.x, min.y).
        assert_eq!(
            job_anchor_point_for_origin(AnchorPoint::TopRight, &machine, WorkspaceOrigin::TopRight),
            (760.0, 50.0)
        );
        // Design BottomLeft (canvas 100,70) is machine (800, 70) = (max.x, max.y).
        assert_eq!(
            job_anchor_point_for_origin(
                AnchorPoint::BottomLeft,
                &machine,
                WorkspaceOrigin::TopRight
            ),
            (800.0, 70.0)
        );
        assert_eq!(
            job_anchor_point_for_origin(AnchorPoint::Center, &machine, WorkspaceOrigin::TopRight),
            (780.0, 60.0)
        );
    }
}
