//! Distills an ExecutionPlan into lightweight PreviewData for canvas rendering.

use std::collections::BTreeMap;
use std::io::Cursor;

use beambench_common::geometry::{Bounds, Point2D};
#[cfg(test)]
use beambench_planner::stats::segment_duration;
use beambench_planner::{DepthPassTag, ExecutionPlan, PlanSegment, ScanAxis, ScanDirection};
use beambench_planner::{PlannerCalibration, stats::segment_duration_with_calibration};
use image::{ImageBuffer, LumaA};

use crate::types::{
    PreviewData, PreviewFrame, PreviewLayer, PreviewStats, RasterPreview, RasterPreviewBitmap,
    RasterRunExtent, TravelMove, VectorPreview,
};

/// Maximum total pixel count for a preview bitmap. Above this, both axes
/// are scaled down uniformly so aspect ratio is preserved (no scanline
/// dropping, unlike the old `MAX_TONE_STRIPS` cap).
const MAX_PREVIEW_BITMAP_PIXELS: u64 = 16_000_000;
/// Detail extents support animation and fallbacks; the bitmap remains the
/// exact static preview. Bounding these arrays prevents large dithered images
/// from being duplicated into multi-million-object JSON payloads.
const MAX_PREVIEW_RUN_EXTENTS: usize = 4_000;
const MAX_PREVIEW_SCANLINE_EXTENTS: usize = 10_000;
/// A sliced depth stack can hold hundreds of passes. The preview draws this
/// many of them, shaded by depth; the rest still count toward distance and
/// time.
const MAX_DEPTH_PREVIEW_PASSES: usize = 24;

/// Whether the preview draws main pass `pass` of a depth stack that runs
/// passes `first..=total`: always the first and the last, and evenly spaced
/// passes between them.
fn depth_pass_is_drawn(pass: u32, first: u32, total: u32) -> bool {
    if pass < first || pass > total {
        return false;
    }
    let span = u64::from(total - first);
    let slots = MAX_DEPTH_PREVIEW_PASSES as u64 - 1;
    if span <= slots {
        return true;
    }
    let offset = u64::from(pass - first);
    (0..=slots).any(|slot| (slot * span + slots / 2) / slots == offset)
}

/// Rapid travel of one image pass: the gaps inside each row, the overscan
/// at both ends and the moves between rows. `row_burn_widths` holds the
/// burned length of each row.
fn raster_travel_mm(
    scanlines: &[beambench_planner::Scanline],
    row_burn_widths: &[f64],
    overscan_mm: f64,
) -> f64 {
    let mut travel_mm = 0.0;
    let mut prev_end: Option<(f64, f64)> = None;
    for (row_index, sl) in scanlines.iter().enumerate() {
        let Some((row_min, row_max)) = sl.runs.x_extent() else {
            continue;
        };
        let row_burn_width = row_burn_widths.get(row_index).copied().unwrap_or(0.0);
        let (start_pos, end_pos, direction) = match sl.direction {
            ScanDirection::LeftToRight => (row_min, row_max, 1.0),
            ScanDirection::RightToLeft => (row_max, row_min, -1.0),
        };
        let os_start = start_pos - direction * overscan_mm;
        let os_end = end_pos + direction * overscan_mm;
        if let Some((px, py)) = prev_end {
            let dx = os_start - px;
            let dy = sl.y_mm - py;
            travel_mm += (dx * dx + dy * dy).sqrt();
        }
        travel_mm += (row_max - row_min - row_burn_width).max(0.0) + 2.0 * overscan_mm;
        prev_end = Some((os_end, sl.y_mm));
    }
    travel_mm
}

/// Keep separate starting passes for main and cleanup coverage. A cleanup can
/// cover a larger area, even when all main passes are blank.
fn depth_first_passes(plan: &ExecutionPlan) -> BTreeMap<(u32, bool), u32> {
    let mut first_passes: BTreeMap<(u32, bool), u32> = BTreeMap::new();
    for segment in &plan.segments {
        if let Some(tag) = segment.depth_pass()
            && !matches!(segment, PlanSegment::Raster { scanlines, .. }
                if scanlines.iter().all(|line| line.runs.is_empty()))
        {
            first_passes
                .entry((tag.stack, tag.cleanup))
                .and_modify(|first| *first = (*first).min(tag.pass))
                .or_insert(tag.pass);
        }
    }
    first_passes
}

/// The first cleanup shows the widest cleanup footprint. Later cleanups
/// repeat that area or follow nested slices, so one bitmap per stack suffices.
fn depth_pass_is_skipped(
    tag: Option<&DepthPassTag>,
    first_passes: &BTreeMap<(u32, bool), u32>,
) -> bool {
    tag.is_some_and(|tag| {
        let first = first_passes
            .get(&(tag.stack, tag.cleanup))
            .copied()
            .unwrap_or(1);
        if tag.cleanup {
            tag.pass != first
        } else {
            !depth_pass_is_drawn(tag.pass, first, tag.total)
        }
    })
}

/// Whether the preview draws an item for `segment`. Frames and Offset Fill
/// placeholders are never drawn, nor is a raster with nothing to burn.
fn segment_is_drawn(segment: &PlanSegment, first_passes: &BTreeMap<(u32, bool), u32>) -> bool {
    if depth_pass_is_skipped(segment.depth_pass(), first_passes) {
        return false;
    }
    match segment {
        PlanSegment::Travel { .. } | PlanSegment::GalvoPath { .. } | PlanSegment::Vector { .. } => {
            true
        }
        PlanSegment::Dot { points, .. } => !points.is_empty(),
        PlanSegment::Raster { scanlines, .. } => {
            scanlines.iter().any(|scanline| !scanline.runs.is_empty())
        }
        PlanSegment::Frame { .. } | PlanSegment::OffsetFill { .. } => false,
    }
}

/// Marks each fill or image segment that is an exact copy of an earlier one,
/// as repeated passes and global passes produce. A copy draws nothing new, so
/// the preview counts its distance and time without building it again. Each
/// copy is given the index of the segment it repeats.
fn repeated_rasters(plan: &ExecutionPlan) -> Vec<Option<usize>> {
    let mut seen: std::collections::HashMap<(&str, usize, u64), Vec<usize>> =
        std::collections::HashMap::new();
    // Where round 1 holds each pass of a sliced depth stack. Later rounds
    // are copies of it by construction, so they are matched by their tag.
    let mut depth_round_one: std::collections::HashMap<(u32, u32, bool), usize> =
        std::collections::HashMap::new();
    plan.segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            if let PlanSegment::Raster {
                depth_pass: Some(tag),
                ..
            } = segment
            {
                let key = (tag.stack, tag.pass, tag.cleanup);
                return match tag.round {
                    Some(round) if round.round > 1 => depth_round_one.get(&key).copied(),
                    _ => {
                        depth_round_one.entry(key).or_insert(index);
                        None
                    }
                };
            }
            let PlanSegment::Raster {
                scanlines,
                cut_entry_id,
                scan_angle_deg,
                depth_pass: None,
                ..
            } = segment
            else {
                return None;
            };
            let earlier = seen
                .entry((
                    cut_entry_id.as_str(),
                    scanlines.len(),
                    scan_angle_deg.to_bits(),
                ))
                .or_default();
            let first = earlier
                .iter()
                .copied()
                .find(|other| plan.segments[*other].marks_the_same_as(segment));
            if first.is_none() {
                earlier.push(index);
            }
            first
        })
        .collect()
}

fn preview_sequences(
    plan: &ExecutionPlan,
    first_passes: &BTreeMap<(u32, bool), u32>,
    repeated: &[Option<usize>],
) -> Vec<Option<usize>> {
    let mut next = 0;
    plan.segments
        .iter()
        .zip(repeated)
        .map(|(segment, repeated)| {
            (repeated.is_none() && segment_is_drawn(segment, first_passes)).then(|| {
                next += 1;
                next - 1
            })
        })
        .collect()
}

/// The `sequence` the preview gives each plan segment's drawn item, one entry
/// per segment, `None` for a segment it does not draw. `distill_preview`
/// numbers its items with this, so the two always agree.
pub fn segment_preview_sequences(plan: &ExecutionPlan) -> Vec<Option<usize>> {
    preview_sequences(plan, &depth_first_passes(plan), &repeated_rasters(plan))
}

/// Distill an ExecutionPlan into lightweight PreviewData.
///
/// Raster scanlines are compressed into bounding boxes with fill density,
/// keeping the IPC payload small (~KB) and canvas rendering fast.
pub fn distill_preview(plan: &ExecutionPlan) -> PreviewData {
    distill_preview_with_calibration(plan, &PlannerCalibration::default())
}

/// Time the individual preview moves with the same limits as the plan.
pub fn distill_preview_with_calibration(
    plan: &ExecutionPlan,
    calibration: &PlannerCalibration,
) -> PreviewData {
    distill_with_offsets(plan, calibration, &Default::default())
}

pub fn distill_with_offsets(
    plan: &ExecutionPlan,
    calibration: &PlannerCalibration,
    offsets: &beambench_planner::builder::KerfOffsets,
) -> PreviewData {
    let kerf_at = |entry: &str, object: Option<&str>, index: Option<usize>| {
        offsets.get(entry)?.get(object?)?.get(&index?).copied()
    };
    // Use BTreeMap for deterministic ordering
    let mut layer_map: BTreeMap<String, (Vec<VectorPreview>, Vec<RasterPreview>)> = BTreeMap::new();
    let mut travel_moves = Vec::new();
    let mut frame: Option<PreviewFrame> = None;

    let mut travel_distance_mm = 0.0;
    let mut burn_distance_mm = 0.0;
    let mut raster_line_count: usize = 0;
    let mut distill_warnings: Vec<String> = Vec::new();

    let depth_first_pass = depth_first_passes(plan);
    let repeated = repeated_rasters(plan);
    let sequences = preview_sequences(plan, &depth_first_pass, &repeated);
    if depth_first_pass.keys().any(|(_, cleanup)| *cleanup) {
        distill_warnings.push("3D Sliced shows the first cleanup pass for each image. The estimate includes all cleanup passes.".into());
    }
    let mut depth_summary_noted = false;
    // Burn and travel distance of each raster that later copies repeat, so a
    // copy adds them without reading its rows again.
    let mut repeat_distances: std::collections::HashMap<usize, (f64, f64)> =
        std::collections::HashMap::new();

    let mut visits = std::collections::HashMap::new();
    for ((segment, drawn_sequence), repeated) in plan.segments.iter().zip(sequences).zip(repeated) {
        let seg_duration_secs = segment_duration_with_calibration(segment, calibration);
        match segment {
            PlanSegment::Travel { start, end } => {
                if let Some(sequence) = drawn_sequence {
                    travel_moves.push(TravelMove {
                        from: *start,
                        to: *end,
                        sequence,
                    });
                }
                travel_distance_mm += start.distance_to(end);
            }
            PlanSegment::GalvoPath {
                path,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                source_object_id,
                source_subpath_index,
                ..
            } => {
                if let Some(sequence) = drawn_sequence {
                    let paths = &mut layer_map.entry(layer_id.clone()).or_default().0;
                    let key = (
                        layer_id,
                        cut_entry_id,
                        path.identity(),
                        power_percent.to_bits(),
                        speed_mm_min.to_bits(),
                    );
                    let index: usize = *visits.entry(key).or_insert(paths.len());
                    if index < paths.len() {
                        paths[index].repeats.push(sequence);
                    } else {
                        paths.push(VectorPreview {
                            kerf: kerf_at(
                                cut_entry_id,
                                source_object_id.as_deref(),
                                *source_subpath_index,
                            ),
                            cut_entry_id: cut_entry_id.clone(),
                            points: path.centre().collect(),
                            closed: false,
                            power_percent: *power_percent,
                            speed_mm_min: *speed_mm_min,
                            sequence,
                            dot_time_ms: None,
                            repeats: Vec::new(),
                            wobble: (path.per_loop() > 0).then(|| crate::types::WobblePreview {
                                radius: path.radius(),
                                per_loop: path.per_loop(),
                                count: path.count(),
                                distance: path.distance(),
                                reflected: path.reflected(),
                            }),
                        });
                    }
                }
                burn_distance_mm += path.distance();
            }
            PlanSegment::Vector {
                polyline,
                closed,
                power_percent,
                speed_mm_min,
                source_object_id,
                source_subpath_index,
                layer_id,
                cut_entry_id,
                ..
            } => {
                if let Some(sequence) = drawn_sequence {
                    let entry = layer_map.entry(layer_id.clone()).or_default();
                    entry.0.push(VectorPreview {
                        kerf: kerf_at(
                            cut_entry_id,
                            source_object_id.as_deref(),
                            *source_subpath_index,
                        ),
                        wobble: None,
                        repeats: Vec::new(),
                        cut_entry_id: cut_entry_id.clone(),
                        points: polyline.clone(),
                        closed: *closed,
                        power_percent: *power_percent,
                        speed_mm_min: *speed_mm_min,
                        sequence,
                        dot_time_ms: None,
                    });
                }
                burn_distance_mm += beambench_planner::plan::vector_path_length(polyline, *closed);
            }
            PlanSegment::Dot {
                points,
                dot_time_ms,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                source_object_id,
                source_subpath_index,
                ..
            } => {
                if let Some(sequence) = drawn_sequence {
                    let entry = layer_map.entry(layer_id.clone()).or_default();
                    entry.0.push(VectorPreview {
                        kerf: kerf_at(
                            cut_entry_id,
                            source_object_id.as_deref(),
                            *source_subpath_index,
                        ),
                        wobble: None,
                        repeats: Vec::new(),
                        cut_entry_id: cut_entry_id.clone(),
                        points: points.clone(),
                        closed: false,
                        power_percent: *power_percent,
                        speed_mm_min: *speed_mm_min,
                        sequence,
                        dot_time_ms: Some(*dot_time_ms),
                    });
                }
                travel_distance_mm += polyline_distance(points);
            }
            PlanSegment::Raster {
                scanlines,
                line_interval_mm,
                direction_mode,
                power_mode,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                scan_angle_deg,
                scan_origin,
                overscan_mm,
                outlines,
                scan_axis,
                power_max_percent,
                power_min_percent,
                dot_width_correction_mm: _,
                ramp_length_mm,
                x_pixel_mm,
                depth_pass,
                wait: _,
            } => {
                if repeated.is_some()
                    || depth_pass_is_skipped(depth_pass.as_ref(), &depth_first_pass)
                {
                    // Not drawn, but it is still marked: count its distance
                    // and lines.
                    let measure = || {
                        let row_burn_widths: Vec<f64> = scanlines
                            .iter()
                            .map(|scanline| {
                                scanline
                                    .runs
                                    .iter()
                                    .map(|run| (run.end_x_mm - run.start_x_mm).abs())
                                    .sum()
                            })
                            .collect();
                        (
                            row_burn_widths.iter().sum::<f64>(),
                            raster_travel_mm(scanlines, &row_burn_widths, *overscan_mm),
                        )
                    };
                    let (burn_mm, travel_mm) = match repeated {
                        Some(first) => *repeat_distances.entry(first).or_insert_with(measure),
                        None => measure(),
                    };
                    burn_distance_mm += burn_mm;
                    travel_distance_mm += travel_mm;
                    raster_line_count += scanlines.len();
                    continue;
                }
                // A drawn depth pass is shaded by how deep it is rather
                // than by its laser power: later passes paint darker over
                // the earlier ones.
                let (power_min_percent, power_max_percent) = match depth_pass {
                    Some(tag) if !tag.cleanup => (
                        0.0,
                        100.0 * f64::from(tag.pass) / f64::from(tag.total.max(1)),
                    ),
                    _ => (*power_min_percent, *power_max_percent),
                };
                let entry = layer_map.entry(layer_id.clone()).or_default();

                // Compute local-space bounding box from scanline runs (same
                // frame the runs live in — pre-rotation, pre-transpose).
                let mut min_x_local = f64::INFINITY;
                let mut max_x_local = f64::NEG_INFINITY;
                let mut min_y_local = f64::INFINITY;
                let mut max_y_local = f64::NEG_INFINITY;
                let mut total_run_width = 0.0;
                let mut power_sum: f64 = 0.0;
                let mut power_count: usize = 0;
                let mut run_extents: Vec<RasterRunExtent> = Vec::new();
                // Burn width per scanline, captured here so the travel-distance
                // pass further down reuses it instead of decoding every row a
                // second time.
                let mut row_burn_widths: Vec<f64> = Vec::with_capacity(scanlines.len());
                let mut scanline_extents: Vec<RasterRunExtent> = Vec::new();
                let mut overscan_run_extents: Vec<RasterRunExtent> = Vec::new();

                let total_run_count: usize =
                    scanlines.iter().map(|scanline| scanline.runs.len()).sum();
                let run_stride = total_run_count.div_ceil(MAX_PREVIEW_RUN_EXTENTS).max(1);
                let scanline_stride = scanlines
                    .len()
                    .div_ceil(MAX_PREVIEW_SCANLINE_EXTENTS)
                    .max(1);
                let mut run_index = 0usize;

                for (scanline_index, scanline) in scanlines.iter().enumerate() {
                    min_y_local = min_y_local.min(scanline.y_mm);
                    max_y_local = max_y_local.max(scanline.y_mm);
                    let mut row_min = f64::INFINITY;
                    let mut row_max = f64::NEG_INFINITY;
                    let mut row_burn_width = 0.0;
                    for run in &scanline.runs {
                        let run_min = run.start_x_mm.min(run.end_x_mm);
                        let run_max = run.start_x_mm.max(run.end_x_mm);
                        row_min = row_min.min(run_min);
                        row_max = row_max.max(run_max);
                        min_x_local = min_x_local.min(run_min);
                        max_x_local = max_x_local.max(run_max);
                        row_burn_width += (run.end_x_mm - run.start_x_mm).abs();
                        total_run_width += (run.end_x_mm - run.start_x_mm).abs();
                        burn_distance_mm += (run.end_x_mm - run.start_x_mm).abs();

                        let retain_run_extent = run_index.is_multiple_of(run_stride)
                            && run_extents.len() < MAX_PREVIEW_RUN_EXTENTS;
                        if retain_run_extent {
                            run_extents.push(RasterRunExtent {
                                y_mm: scanline.y_mm,
                                start_x_mm: run.start_x_mm,
                                end_x_mm: run.end_x_mm,
                                direction: scanline.direction,
                            });
                            if run.power_values.is_empty() {
                                if overscan_run_extents.len() < MAX_PREVIEW_RUN_EXTENTS {
                                    overscan_run_extents.push(RasterRunExtent {
                                        y_mm: scanline.y_mm,
                                        start_x_mm: run.start_x_mm,
                                        end_x_mm: run.end_x_mm,
                                        direction: scanline.direction,
                                    });
                                }
                            } else if overscan_run_extents.len() < MAX_PREVIEW_RUN_EXTENTS {
                                let remaining = MAX_PREVIEW_RUN_EXTENTS
                                    .saturating_sub(overscan_run_extents.len());
                                overscan_run_extents.extend(
                                    grayscale_burn_extents(
                                        scanline.y_mm,
                                        run.start_x_mm,
                                        run.end_x_mm,
                                        &run.power_values,
                                        scanline.direction,
                                    )
                                    .into_iter()
                                    .take(remaining),
                                );
                            }
                        }
                        run_index += 1;

                        // Accumulate avg-power stats (histogram) as before.
                        if run.power_values.is_empty() {
                            // Binary with optional ramp expansion.
                            let segments = beambench_planner::ramp::expand_threshold_run(
                                run.start_x_mm,
                                run.end_x_mm,
                                *ramp_length_mm,
                            );
                            let n = ((run.end_x_mm - run.start_x_mm).abs() / line_interval_mm)
                                .round()
                                .max(1.0) as usize;
                            let mapped_full =
                                map_power_normalized(255, power_min_percent, power_max_percent);
                            let mut avg_power = 0.0;
                            for seg in &segments {
                                let pv = (seg.power_fraction * 255.0).clamp(0.0, 255.0) as u8;
                                let mapped =
                                    map_power_normalized(pv, power_min_percent, power_max_percent);
                                let seg_len = (seg.end_x_mm - seg.start_x_mm).abs();
                                let run_len = (run.end_x_mm - run.start_x_mm).abs();
                                if run_len > 0.0 {
                                    avg_power += mapped * seg_len / run_len;
                                }
                            }
                            if segments.is_empty() {
                                avg_power = mapped_full;
                            }
                            power_sum += n as f64 * avg_power;
                            power_count += n;
                        } else {
                            for &pv in &run.power_values {
                                power_sum +=
                                    map_power_normalized(pv, power_min_percent, power_max_percent);
                                power_count += 1;
                            }
                        }
                    }
                    row_burn_widths.push(row_burn_width);
                    if row_min.is_finite()
                        && scanline_index.is_multiple_of(scanline_stride)
                        && scanline_extents.len() < MAX_PREVIEW_SCANLINE_EXTENTS
                    {
                        scanline_extents.push(RasterRunExtent {
                            y_mm: scanline.y_mm,
                            start_x_mm: row_min,
                            end_x_mm: row_max,
                            direction: scanline.direction,
                        });
                    }
                }

                let summarized = total_run_count > MAX_PREVIEW_RUN_EXTENTS
                    || scanlines.len() > MAX_PREVIEW_SCANLINE_EXTENTS;
                // One note covers every pass of a depth stack.
                let already_noted = depth_pass.is_some() && depth_summary_noted;
                if summarized && depth_pass.is_some() {
                    depth_summary_noted = true;
                }
                if summarized && !already_noted {
                    distill_warnings.push(format!(
                        "Raster preview detail was summarized for performance ({} burn runs across {} scanlines); the preview bitmap and generated output remain exact",
                        total_run_count,
                        scanlines.len()
                    ));
                }

                raster_line_count += scanlines.len();

                // Build the preview bitmap in the same local run-space the
                // scanlines were emitted in. Resolution is chosen per axis
                // from x_pixel_mm (scan axis) and line_interval_mm (scanline
                // axis), so non-square pass-through pixels are preserved.
                let (preview_bitmap, local_origin_mm, local_width_mm, local_height_mm) =
                    build_preview_bitmap(
                        scanlines,
                        min_x_local,
                        max_x_local,
                        min_y_local,
                        max_y_local,
                        *line_interval_mm,
                        *x_pixel_mm,
                        *ramp_length_mm,
                        power_min_percent,
                        power_max_percent,
                    );

                // Work copies of the bounds for world-AABB derivation.
                let mut min_x = min_x_local;
                let mut max_x = max_x_local;
                let mut min_y = min_y_local;
                let mut max_y = max_y_local;

                // Compute fill_density from burn-only bounds BEFORE overscan expansion.
                // Overscan adds acceleration travel, not image content.
                let burn_bbox_width = max_x - min_x;
                let line_count = scanlines.len();
                let total_possible_width = burn_bbox_width * line_count as f64;
                let fill_density = if total_possible_width > 0.0 {
                    (total_run_width / total_possible_width).clamp(0.0, 1.0)
                } else {
                    0.0
                };

                // Extend bounds by overscan in the scan direction (run axis is always X
                // in planner coordinates). ScanRun bounds are now burn-only; the preview
                // bounds must include overscan so the frontend can render overscan strips.
                if *overscan_mm > 0.0 {
                    min_x -= overscan_mm;
                    max_x += overscan_mm;
                }

                // For non-orthogonal angles, rotate the local bounding box
                // corners to world space to get the correct AABB
                let is_orthogonal = scan_angle_deg.abs() < 0.5
                    || (scan_angle_deg.abs() - 90.0).abs() < 0.5
                    || (scan_angle_deg.abs() - 180.0).abs() < 0.5
                    || (scan_angle_deg.abs() - 270.0).abs() < 0.5
                    || (scan_angle_deg.abs() - 360.0).abs() < 0.5;

                if !is_orthogonal && min_x.is_finite() {
                    let rad = scan_angle_deg.to_radians();
                    let (cos_a, sin_a) = (rad.cos(), rad.sin());
                    let corners = [
                        (min_x, min_y),
                        (max_x, min_y),
                        (max_x, max_y),
                        (min_x, max_y),
                    ];
                    let mut new_min_x = f64::INFINITY;
                    let mut new_max_x = f64::NEG_INFINITY;
                    let mut new_min_y = f64::INFINITY;
                    let mut new_max_y = f64::NEG_INFINITY;
                    for (lx, ly) in corners {
                        let wx = scan_origin.x + lx * cos_a - ly * sin_a;
                        let wy = scan_origin.y + lx * sin_a + ly * cos_a;
                        new_min_x = new_min_x.min(wx);
                        new_max_x = new_max_x.max(wx);
                        new_min_y = new_min_y.min(wy);
                        new_max_y = new_max_y.max(wy);
                    }
                    min_x = new_min_x;
                    max_x = new_max_x;
                    min_y = new_min_y;
                    max_y = new_max_y;
                }

                // For vertical scan, the planner swapped X/Y when generating
                // scanlines (transposed raster). Un-transpose the bounds so they
                // are in correct world-space coordinates.
                if *scan_axis == ScanAxis::Vertical {
                    std::mem::swap(&mut min_x, &mut min_y);
                    std::mem::swap(&mut max_x, &mut max_y);
                }

                // Single-scanline raster: expand to at least one line interval
                if *scan_axis == ScanAxis::Vertical {
                    if (max_x - min_x).abs() < f64::EPSILON {
                        max_x += line_interval_mm;
                    }
                } else if (max_y - min_y).abs() < f64::EPSILON {
                    max_y += line_interval_mm;
                }

                // Compute raster travel using the same motion model as the
                // G-code emitter: one continuous feed sweep and one overscan
                // pair per non-empty row, plus inter-scanline rapids.
                travel_distance_mm += raster_travel_mm(scanlines, &row_burn_widths, *overscan_mm);

                let avg_power_normalized = if power_count > 0 {
                    (power_sum / power_count as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };

                // Use the planner's canonical motion endpoint so RTL,
                // overscan, vertical scans, and arbitrary rotation agree with
                // emitted G-code and inserted travel segments.
                let end_point = segment.motion_end();

                if let Some(sequence) = drawn_sequence
                    && min_x.is_finite()
                    && max_x.is_finite()
                    && min_y.is_finite()
                    && max_y.is_finite()
                {
                    entry.1.push(RasterPreview {
                        cut_entry_id: cut_entry_id.clone(),
                        bounds: Bounds::new(Point2D::new(min_x, min_y), Point2D::new(max_x, max_y)),
                        line_count,
                        line_interval_mm: *line_interval_mm,
                        direction_mode: *direction_mode,
                        power_mode: *power_mode,
                        speed_mm_min: *speed_mm_min,
                        fill_density,
                        scan_angle_deg: *scan_angle_deg,
                        scan_origin: *scan_origin,
                        overscan_mm: *overscan_mm,
                        outlines: outlines.clone(),
                        scan_axis: *scan_axis,
                        sequence,
                        duration_secs: seg_duration_secs,
                        avg_power_normalized,
                        end_point,
                        preview_bitmap,
                        local_origin_mm,
                        local_width_mm,
                        local_height_mm,
                        run_extents_complete: run_extents.len() == total_run_count,
                        run_extents,
                        scanline_extents,
                        overscan_run_extents,
                    });
                }
            }
            PlanSegment::Frame {
                path,
                power_percent,
                speed_mm_min,
            } => {
                frame = Some(PreviewFrame {
                    path: path.clone(),
                    power_percent: *power_percent,
                    speed_mm_min: *speed_mm_min,
                });
                burn_distance_mm += polyline_distance(path);
            }
            PlanSegment::OffsetFill {
                layer_id,
                object_id,
                ..
            } => {
                // OffsetFill is a geometry-less placeholder (layer/object ids +
                // spacing only) — the planner expands it into Vector segments
                // before a plan is finalized, so it should never reach the
                // distiller. If one survives, there is no geometry to render;
                // surface it as a warning instead of silently previewing
                // nothing (mirrors the G-code emitter's defensive warn).
                distill_warnings.push(format!(
                    "Offset Fill for object '{}' on layer '{}' was not expanded into tool paths, so it is missing from the preview",
                    object_id, layer_id
                ));
            }
        }
    }

    // Build layers in plan.layer_order, then any remaining
    let mut layers = Vec::new();
    for layer_id in &plan.layer_order {
        if let Some((vectors, rasters)) = layer_map.remove(layer_id) {
            layers.push(PreviewLayer {
                layer_id: layer_id.clone(),
                vector_paths: vectors,
                raster_regions: rasters,
            });
        }
    }
    // Any layers not in layer_order (shouldn't happen, but be safe)
    for (layer_id, (vectors, rasters)) in layer_map {
        layers.push(PreviewLayer {
            layer_id,
            vector_paths: vectors,
            raster_regions: rasters,
        });
    }

    let total_distance_mm = travel_distance_mm + burn_distance_mm;

    PreviewData {
        plan_id: plan.id,
        revision_hash: plan.revision_hash.clone(),
        bounds: plan.bounds,
        artwork_bounds: plan
            .segments
            .iter()
            .any(|segment| !matches!(segment, PlanSegment::Travel { .. }))
            .then(|| beambench_planner::calculate_work_bounds(&plan.segments)),
        layers,
        travel_moves,
        frame,
        stats: PreviewStats {
            total_distance_mm,
            travel_distance_mm,
            burn_distance_mm,
            estimated_duration_secs: plan.estimated_duration_secs,
            segment_count: plan.segments.len(),
            raster_line_count,
        },
        warnings: plan
            .warnings
            .iter()
            .map(|w| w.message.clone())
            .chain(distill_warnings)
            .collect(),
        failed_entries: plan
            .failed_entries
            .iter()
            .map(|failure| match &failure.reason {
                beambench_planner::PlanEntryFailureReason::ImageMaskSkipped {
                    object_id,
                    message,
                } => format!("Image mask issue on object '{}': {}", object_id, message),
                beambench_planner::PlanEntryFailureReason::OffsetFillTimedOut {
                    iterations,
                    elapsed_ms,
                } => format!(
                    "Offset Fill was omitted for layer '{}' entry '{}' after timing out at {} iterations ({:.1}s)",
                    failure.layer_id,
                    failure.cut_entry_id.as_deref().unwrap_or("unknown"),
                    iterations,
                    *elapsed_ms as f64 / 1000.0
                ),
                beambench_planner::PlanEntryFailureReason::OffsetFillEmergencyCeiling {
                    iterations,
                } => format!(
                    "Offset Fill was omitted for layer '{}' entry '{}' after hitting the {}-iteration emergency limit",
                    failure.layer_id,
                    failure.cut_entry_id.as_deref().unwrap_or("unknown"),
                    iterations
                ),
                beambench_planner::PlanEntryFailureReason::DepthMapUnsupported => {
                    beambench_planner::depth::DEPTH_MAP_UNSUPPORTED.to_string()
                }
            })
            .collect(),
    }
}

/// Map a pixel power value (0-255) through the min/max power envelope to 0.0-1.0.
/// Mirrors the G-code emitter's `power_to_s_value` (beambench-grbl/src/gcode.rs):
/// `S = min_s + (pv / 255) * (max_s - min_s)`.
fn map_power_normalized(pixel_power: u8, min_pct: f64, max_pct: f64) -> f64 {
    map_power_fraction(pixel_power as f64 / 255.0, min_pct, max_pct)
}

/// Map a power fraction (0.0-1.0) through the min/max power envelope to 0.0-1.0.
/// Mirrors the G-code emitter's `ramp_fraction_to_s` (beambench-grbl/src/gcode.rs),
/// including its degenerate-envelope behavior: min >= max collapses to max.
fn map_power_fraction(fraction: f64, min_pct: f64, max_pct: f64) -> f64 {
    if min_pct >= max_pct {
        return (max_pct / 100.0).clamp(0.0, 1.0);
    }
    let t = fraction.clamp(0.0, 1.0);
    let mapped = min_pct / 100.0 + t * (max_pct - min_pct) / 100.0;
    mapped.clamp(0.0, 1.0)
}

/// Convert a normalized power (0.0 = laser off, 1.0 = full burn) into an
/// 8-bit grayscale luma value. Darker pixels = higher power, matching
/// the preview convention and physical engraved output.
fn power_to_luma(power: f64) -> u8 {
    let clamped = power.clamp(0.0, 1.0);
    let luma = (255.0 - clamped * 255.0).round();
    luma.clamp(0.0, 255.0) as u8
}

/// Build a PNG-encoded grayscale preview bitmap from scanline runs,
/// sized to preserve the raster's true pixel aspect ratio. Returns the
/// bitmap plus its local-space geometry (origin + width/height in mm)
/// so the frontend can `ctx.drawImage` it at the correct world location
/// under any rotation/transpose.
#[allow(clippy::too_many_arguments)]
fn build_preview_bitmap(
    scanlines: &[beambench_planner::Scanline],
    min_x_local: f64,
    max_x_local: f64,
    min_y_local: f64,
    max_y_local: f64,
    line_interval_mm: f64,
    x_pixel_mm_param: f64,
    ramp_length_mm: f64,
    power_min_percent: f64,
    power_max_percent: f64,
) -> (Option<RasterPreviewBitmap>, Point2D, f64, f64) {
    // Degenerate raster: no runs fit in finite bounds.
    if !min_x_local.is_finite()
        || !max_x_local.is_finite()
        || !min_y_local.is_finite()
        || !max_y_local.is_finite()
        || line_interval_mm <= 0.0
    {
        return (None, Point2D::new(0.0, 0.0), 0.0, 0.0);
    }

    // Local-space extents. Height adds one row worth so the last
    // scanline has a full pixel row of vertical extent.
    let local_width_mm = (max_x_local - min_x_local).max(0.0);
    let local_height_mm = (max_y_local - min_y_local).max(0.0) + line_interval_mm;
    if local_width_mm <= 0.0 || local_height_mm <= 0.0 {
        return (
            None,
            Point2D::new(min_x_local, min_y_local),
            local_width_mm,
            local_height_mm,
        );
    }

    // Pixel pitches per axis. x_pixel_mm may be 0 as a "same as
    // line_interval" sentinel (vector fill raster, pre-migration data).
    let x_pitch_mm = if x_pixel_mm_param > 0.0 {
        x_pixel_mm_param
    } else {
        line_interval_mm
    };
    let y_pitch_mm = line_interval_mm;

    // Raw bitmap dimensions before the 16M-pixel budget clamp.
    let raw_width = ((local_width_mm / x_pitch_mm).ceil() as u64).max(1);
    let raw_height = ((local_height_mm / y_pitch_mm).ceil() as u64).max(1);

    // Clamp to budget by uniform down-scale (preserves aspect ratio).
    let total = raw_width.saturating_mul(raw_height);
    let shrink = if total > MAX_PREVIEW_BITMAP_PIXELS {
        (MAX_PREVIEW_BITMAP_PIXELS as f64 / total as f64).sqrt()
    } else {
        1.0
    };
    let width_px = ((raw_width as f64 * shrink).ceil() as u32).max(1);
    let height_px = ((raw_height as f64 * shrink).ceil() as u32).max(1);

    // Effective mm-per-pixel after clamp.
    let eff_x_pitch = local_width_mm / width_px as f64;
    let eff_y_pitch = local_height_mm / height_px as f64;

    // Start fully transparent (laser off). Burned pixels get opaque
    // luma so when the frontend composites via drawImage, only the
    // engraved area is visible and the image's white/transparent
    // background doesn't obscure the preview canvas.
    let mut buf: ImageBuffer<LumaA<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(width_px, height_px, LumaA([255, 0]));

    for scanline in scanlines {
        if eff_y_pitch <= 0.0 {
            continue;
        }
        let row_f = ((scanline.y_mm - min_y_local) / eff_y_pitch).floor();
        if !row_f.is_finite() || row_f < 0.0 || row_f >= height_px as f64 {
            continue;
        }
        let row = row_f as u32;

        for run in &scanline.runs {
            if run.power_values.is_empty() {
                // Binary run (+optional ramp expansion).
                let segments = beambench_planner::ramp::expand_threshold_run(
                    run.start_x_mm,
                    run.end_x_mm,
                    ramp_length_mm,
                );
                if segments.is_empty() {
                    // Binary burn at full pixel value, mapped through the
                    // layer power envelope — the emitter burns these runs
                    // at max_s (power_max_percent), not at 100%.
                    let power = map_power_normalized(255, power_min_percent, power_max_percent);
                    paint_run_row(
                        &mut buf,
                        row,
                        run.start_x_mm,
                        run.end_x_mm,
                        min_x_local,
                        eff_x_pitch,
                        power,
                    );
                } else {
                    for seg in &segments {
                        // Mirrors the emitter's `ramp_fraction_to_s`:
                        // S interpolates min_s..max_s over the ramp fraction.
                        let power = map_power_fraction(
                            seg.power_fraction,
                            power_min_percent,
                            power_max_percent,
                        );
                        paint_run_row(
                            &mut buf,
                            row,
                            seg.start_x_mm,
                            seg.end_x_mm,
                            min_x_local,
                            eff_x_pitch,
                            power,
                        );
                    }
                }
            } else {
                // Grayscale: paint each source pixel at its own power,
                // mapped through the envelope exactly like the emitter's
                // `power_to_s_value` (S = min_s + pv/255 * (max_s - min_s)).
                let pixel_count = run.power_values.len();
                if pixel_count == 0 {
                    continue;
                }
                let run_length = run.end_x_mm - run.start_x_mm;
                let pixel_width = run_length / pixel_count as f64;
                for (i, &pv) in run.power_values.iter().enumerate() {
                    let x0 = run.start_x_mm + i as f64 * pixel_width;
                    let x1 = run.start_x_mm + (i + 1) as f64 * pixel_width;
                    let power = map_power_normalized(pv, power_min_percent, power_max_percent);
                    paint_run_row(&mut buf, row, x0, x1, min_x_local, eff_x_pitch, power);
                }
            }
        }
    }

    // PNG-encode the buffer. On failure, skip the bitmap; overscan
    // markers still render from run_extents.
    let mut png_bytes: Vec<u8> = Vec::new();
    let encode_ok = {
        let encoder = image::codecs::png::PngEncoder::new(Cursor::new(&mut png_bytes));
        use image::ImageEncoder;
        encoder
            .write_image(
                buf.as_raw(),
                width_px,
                height_px,
                image::ExtendedColorType::La8,
            )
            .is_ok()
    };

    let preview_bitmap = if encode_ok {
        Some(RasterPreviewBitmap {
            width_px,
            height_px,
            png_bytes,
        })
    } else {
        None
    };

    (
        preview_bitmap,
        Point2D::new(min_x_local, min_y_local),
        local_width_mm,
        local_height_mm,
    )
}

/// Paint a single scanline row's horizontal extent at the given
/// envelope-mapped power level, darkening pixels (min over existing
/// luma so overlapping runs don't brighten). Also sets alpha to 255
/// (opaque) so the pixel is visible against the preview background;
/// unburned pixels stay transparent (alpha=0). Zero mapped power means
/// the laser never fires (S0), so those pixels are left transparent
/// rather than painted opaque white.
fn paint_run_row(
    buf: &mut ImageBuffer<LumaA<u8>, Vec<u8>>,
    row: u32,
    x_start_mm: f64,
    x_end_mm: f64,
    min_x_local: f64,
    eff_x_pitch: f64,
    power: f64,
) {
    if eff_x_pitch <= 0.0 || power <= 0.0 {
        return;
    }
    let run_min = x_start_mm.min(x_end_mm);
    let run_max = x_start_mm.max(x_end_mm);
    let c_start_f = ((run_min - min_x_local) / eff_x_pitch).floor();
    let c_end_f = ((run_max - min_x_local) / eff_x_pitch).ceil();
    if !c_start_f.is_finite() || !c_end_f.is_finite() {
        return;
    }
    let width_px = buf.width() as i64;
    let col_start = c_start_f.max(0.0) as i64;
    let col_end = c_end_f.min(width_px as f64) as i64;
    if col_end <= col_start {
        return;
    }
    let luma = power_to_luma(power);
    for col in col_start..col_end {
        let px = buf.get_pixel_mut(col as u32, row);
        // min: darker wins (higher power over lower power on overlaps).
        if luma < px.0[0] {
            px.0[0] = luma;
        }
        // Make the pixel opaque so it's visible in the preview.
        px.0[1] = 255;
    }
}

fn grayscale_burn_extents(
    y_mm: f64,
    start_x_mm: f64,
    end_x_mm: f64,
    power_values: &[u8],
    direction: ScanDirection,
) -> Vec<RasterRunExtent> {
    if power_values.is_empty() {
        return Vec::new();
    }

    let pixel_count = power_values.len();
    let run_length = end_x_mm - start_x_mm;
    let pixel_width = run_length / pixel_count as f64;
    let mut out = Vec::new();
    let mut active_start: Option<usize> = None;

    for (i, &pv) in power_values.iter().enumerate() {
        let laser_on = pv > 0;
        match (active_start, laser_on) {
            (None, true) => active_start = Some(i),
            (Some(start_idx), false) => {
                out.push(RasterRunExtent {
                    y_mm,
                    start_x_mm: start_x_mm + start_idx as f64 * pixel_width,
                    end_x_mm: start_x_mm + i as f64 * pixel_width,
                    direction,
                });
                active_start = None;
            }
            _ => {}
        }
    }

    if let Some(start_idx) = active_start {
        out.push(RasterRunExtent {
            y_mm,
            start_x_mm: start_x_mm + start_idx as f64 * pixel_width,
            end_x_mm,
            direction,
        });
    }

    out
}

fn polyline_distance(points: &[Point2D]) -> f64 {
    points.windows(2).map(|w| w[0].distance_to(&w[1])).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::path::Polyline;
    use beambench_planner::*;
    use chrono::Utc;
    use uuid::Uuid;

    fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test_hash".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 60.0,
            segments,
            layer_order: vec!["layer1".to_string(), "layer2".to_string()],
            warnings: vec![],
            failed_entries: vec![],
        }
    }

    #[test]
    fn artwork_bounds_leave_out_laser_off_moves() {
        let travel = PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(90.0, 95.0),
        };
        let vector = PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(30.0, 40.0), Point2D::new(50.0, 45.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: "cut".into(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        let marked = distill_preview(&make_plan(vec![travel.clone(), vector])).artwork_bounds;
        assert_eq!(
            marked,
            Some(Bounds::new(
                Point2D::new(30.0, 40.0),
                Point2D::new(50.0, 45.0)
            ))
        );
        assert_eq!(
            distill_preview(&make_plan(vec![travel])).artwork_bounds,
            None
        );
    }

    #[test]
    fn segment_preview_sequences_agree_with_distill() {
        let vector = |cut: &str| PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: cut.into(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        let raster = |cut: &str, burns: bool| PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 5.0,
                runs: if burns {
                    vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 50.0,
                        power_values: vec![],
                    }]
                } else {
                    vec![]
                }
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Unidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: cut.into(),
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
        };
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(10.0, 10.0),
            },
            vector("vector-a"),
            raster("image", true),
            raster("empty", false),
            PlanSegment::Frame {
                path: vec![Point2D::new(0.0, 0.0), Point2D::new(100.0, 0.0)],
                power_percent: 5.0,
                speed_mm_min: 3000.0,
            },
            // A cleanup may be the only visible pass in its stack.
            depth_segment(1, 2, true, 3),
            vector("vector-b"),
        ]);

        let sequences = segment_preview_sequences(&plan);
        assert_eq!(
            sequences,
            vec![Some(0), Some(1), Some(2), None, None, Some(3), Some(4)]
        );

        let preview = distill_preview(&plan);
        let segment_of_cut = |cut: &str| match cut {
            "vector-a" => 1,
            "image" => 2,
            "depth" => 5,
            "vector-b" => 6,
            other => panic!("segment {other} should not be drawn"),
        };
        let mut drawn: Vec<(usize, usize)> = preview
            .travel_moves
            .iter()
            .map(|travel| (0, travel.sequence))
            .collect();
        for layer in &preview.layers {
            drawn.extend(
                layer
                    .vector_paths
                    .iter()
                    .map(|path| (segment_of_cut(&path.cut_entry_id), path.sequence)),
            );
            drawn.extend(
                layer
                    .raster_regions
                    .iter()
                    .map(|region| (segment_of_cut(&region.cut_entry_id), region.sequence)),
            );
        }
        assert_eq!(drawn.len(), sequences.iter().flatten().count());
        for (segment, sequence) in drawn {
            assert_eq!(sequences[segment], Some(sequence), "segment {segment}");
        }
    }

    // ---- Sliced depth passes ----

    /// One pass of a sliced depth stack: `rows` hatch lines of 10 mm each.
    fn depth_segment(pass: u32, total: u32, cleanup: bool, rows: usize) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: (0..rows)
                .map(|row| Scanline {
                    y_mm: row as f64 * 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 10.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                })
                .collect(),
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 120_000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: "depth".into(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 60.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: Some(DepthPassTag {
                round: None,
                stack: 0,
                pass,
                total,
                cleanup,
            }),
        }
    }

    /// Main passes `first..=total`, with a cleanup after every second one.
    fn depth_stack(first: u32, total: u32) -> ExecutionPlan {
        let mut segments = Vec::new();
        for pass in first..=total {
            segments.push(depth_segment(pass, total, false, 3));
            if pass % 2 == 0 {
                segments.push(depth_segment(pass, total, true, 3));
            }
        }
        make_plan(segments)
    }

    fn opaque_luma(bitmap: &RasterPreviewBitmap) -> u8 {
        let decoded = image::load_from_memory(&bitmap.png_bytes)
            .expect("the preview bitmap decodes")
            .to_luma_alpha8();
        let pixel = decoded
            .pixels()
            .find(|pixel| pixel.0[1] == 255)
            .expect("a painted pixel");
        pixel.0[0]
    }

    #[test]
    fn at_most_24_main_passes_and_one_cleanup_are_drawn() {
        let preview = distill_preview(&depth_stack(1, 100));
        assert_eq!(preview.layers[0].raster_regions.len(), 25);
    }

    #[test]
    fn a_short_stack_draws_every_main_pass_and_one_cleanup() {
        let preview = distill_preview(&depth_stack(1, 6));
        assert_eq!(preview.layers[0].raster_regions.len(), 7);
    }

    #[test]
    fn preview_includes_cleanup_outside_the_main_image_even_when_resuming() {
        let plan = make_plan(vec![
            depth_segment(4, 8, false, 2),
            depth_segment(4, 8, true, 10),
            depth_segment(6, 8, true, 10),
        ]);
        let preview = distill_preview(&plan);
        let regions = &preview.layers[0].raster_regions;
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[1].line_count, 10);
        assert!(regions[1].local_height_mm > regions[0].local_height_mm);
        assert_eq!(
            opaque_luma(regions[1].preview_bitmap.as_ref().unwrap()),
            power_to_luma(0.6)
        );
        assert!(preview.warnings.iter().any(|w| w.contains("cleanup")));
        assert_eq!(preview.stats.raster_line_count, 22);
    }

    #[test]
    fn preview_samples_vectorized_depth_passes_but_counts_all_motion() {
        let plan = make_plan(
            (1..=100)
                .map(|pass| PlanSegment::Vector {
                    wait: beambench_planner::PlanWait {
                        vector_depth_pass: Some(DepthPassTag {
                            stack: 0,
                            pass,
                            total: 100,
                            cleanup: false,
                            round: None,
                        }),
                        ..Default::default()
                    },
                    polyline: vec![Point2D::zero(), Point2D::new(10., 0.)],
                    closed: false,
                    power_percent: 50.,
                    speed_mm_min: 600.,
                    layer_id: "layer1".into(),
                    cut_entry_id: "entry".into(),
                    perforation_enabled: false,
                    perforation_on_ms: 0.,
                    perforation_off_ms: 0.,
                    source_object_id: None,
                    source_subpath_index: None,
                })
                .collect(),
        );
        let preview = distill_preview(&plan);
        assert_eq!(
            preview.layers[0].vector_paths.len(),
            MAX_DEPTH_PREVIEW_PASSES
        );
        assert_eq!(preview.stats.burn_distance_mm, 1000.);
    }

    #[test]
    fn undrawn_and_cleanup_passes_still_count_toward_distance() {
        let preview = distill_preview(&depth_stack(1, 100));
        // 100 main passes and 50 cleanups, three 10 mm lines each.
        assert!((preview.stats.burn_distance_mm - 150.0 * 30.0).abs() < 1e-6);
        assert_eq!(preview.stats.raster_line_count, 450);
        // Every pass also returns across its three rows.
        let one_pass = distill_preview(&make_plan(vec![depth_segment(1, 1, false, 3)]));
        assert!(one_pass.stats.travel_distance_mm > 0.0);
        assert!(
            (preview.stats.travel_distance_mm - 150.0 * one_pass.stats.travel_distance_mm).abs()
                < 1e-6
        );
    }

    #[test]
    fn repeated_passes_that_differ_only_in_their_waits_are_still_drawn_once() {
        let pass = |before_s: f64, after_s: f64| {
            let mut segment = depth_segment(1, 1, false, 3);
            if let PlanSegment::Raster { depth_pass, .. } = &mut segment {
                *depth_pass = None;
            }
            *segment.wait_mut().unwrap() = beambench_planner::PlanWait {
                before_s,
                after_s,
                ..Default::default()
            };
            segment
        };
        let plain = distill_preview(&make_plan(vec![pass(0.0, 0.0); 3]));
        let waiting = distill_preview(&make_plan(vec![
            pass(5.0, 0.0),
            pass(0.0, 0.0),
            pass(0.0, 7.0),
        ]));
        assert_eq!(plain.layers[0].raster_regions.len(), 1);
        assert_eq!(waiting.layers[0].raster_regions.len(), 1);
        assert_eq!(waiting.stats.burn_distance_mm, plain.stats.burn_distance_mm);
    }

    #[test]
    fn later_rounds_of_a_depth_stack_are_counted_but_not_drawn_again() {
        let once = distill_preview(&depth_stack(1, 6));
        let mut segments = Vec::new();
        for round in 1..=3 {
            for mut segment in depth_stack(1, 6).segments {
                if let PlanSegment::Raster {
                    depth_pass: Some(tag),
                    ..
                } = &mut segment
                {
                    tag.round = Some(beambench_common::DepthRound { round, of: 3 });
                }
                segments.push(segment);
            }
        }
        let preview = distill_preview(&make_plan(segments));
        assert_eq!(
            preview.layers[0].raster_regions.len(),
            once.layers[0].raster_regions.len()
        );
        assert!((preview.stats.burn_distance_mm - 3.0 * once.stats.burn_distance_mm).abs() < 1e-6);
        assert_eq!(
            preview.stats.raster_line_count,
            3 * once.stats.raster_line_count
        );
        assert_eq!(preview.warnings, once.warnings);
    }

    #[test]
    fn deeper_passes_are_drawn_darker() {
        let mut plan = depth_stack(1, 100);
        plan.segments
            .retain(|s| !matches!(s, PlanSegment::Raster {depth_pass:Some(tag),..} if tag.cleanup));
        let preview = distill_preview(&plan);
        let regions = &preview.layers[0].raster_regions;
        let first = regions.first().unwrap();
        let last = regions.last().unwrap();
        assert!((first.avg_power_normalized - 0.01).abs() < 1e-9);
        assert!((last.avg_power_normalized - 1.0).abs() < 1e-9);
        assert_eq!(
            opaque_luma(first.preview_bitmap.as_ref().unwrap()),
            power_to_luma(0.01)
        );
        assert_eq!(opaque_luma(last.preview_bitmap.as_ref().unwrap()), 0);
        let lumas: Vec<u8> = regions
            .iter()
            .map(|region| opaque_luma(region.preview_bitmap.as_ref().unwrap()))
            .collect();
        assert!(lumas.windows(2).all(|pair| pair[1] <= pair[0]), "{lumas:?}");
    }

    #[test]
    fn first_and_last_passes_are_always_drawn() {
        assert!(depth_pass_is_drawn(120, 120, 300) && depth_pass_is_drawn(300, 120, 300));
        let drawn = (120..=300)
            .filter(|pass| depth_pass_is_drawn(*pass, 120, 300))
            .count();
        assert_eq!(drawn, MAX_DEPTH_PREVIEW_PASSES);
        assert!((1..=24).all(|pass| depth_pass_is_drawn(pass, 1, 24)));
        assert!(depth_pass_is_drawn(1, 1, 1));
    }

    #[test]
    fn a_long_stack_adds_one_summary_note_not_one_per_pass() {
        // 4,500 runs per pass is past the run-extent limit.
        let segments = (1..=30)
            .map(|pass| depth_segment(pass, 30, false, 4_500))
            .collect();
        let preview = distill_preview(&make_plan(segments));
        let notes = preview
            .warnings
            .iter()
            .filter(|warning| warning.contains("summarized for performance"))
            .count();
        assert_eq!(notes, 1);
    }

    #[test]
    fn exact_repeats_of_a_fill_are_drawn_once_but_fully_counted() {
        // 4,500 runs a copy is past the run-extent limit.
        let untagged = |rows| {
            let mut segment = depth_segment(1, 100, false, rows);
            if let PlanSegment::Raster { depth_pass, .. } = &mut segment {
                *depth_pass = None;
            }
            segment
        };
        let once = distill_preview(&make_plan(vec![untagged(4_500)]));
        let plan = make_plan(vec![untagged(4_500); 100]);
        let preview = distill_preview(&plan);
        assert_eq!(preview.layers[0].raster_regions.len(), 1);
        let notes = preview
            .warnings
            .iter()
            .filter(|warning| warning.contains("summarized for performance"))
            .count();
        assert_eq!(notes, 1);
        assert_eq!(
            preview.stats.raster_line_count,
            100 * once.stats.raster_line_count
        );
        assert!(
            (preview.stats.burn_distance_mm - 100.0 * once.stats.burn_distance_mm).abs() < 1e-6
        );
        let sequences = segment_preview_sequences(&plan);
        assert_eq!(sequences.iter().flatten().count(), 1);

        // A different fill in between is still drawn.
        let preview = distill_preview(&make_plan(vec![untagged(3), untagged(4), untagged(3)]));
        assert_eq!(preview.layers[0].raster_regions.len(), 2);
    }

    #[test]
    fn an_untagged_image_pass_is_drawn_at_its_own_power() {
        let mut segment = depth_segment(1, 100, false, 3);
        if let PlanSegment::Raster { depth_pass, .. } = &mut segment {
            *depth_pass = None;
        }
        let preview = distill_preview(&make_plan(vec![segment]));
        let region = &preview.layers[0].raster_regions[0];
        assert!((region.avg_power_normalized - 0.6).abs() < 1e-9);
    }

    #[test]
    fn empty_plan_produces_empty_preview() {
        let plan = make_plan(vec![]);
        let preview = distill_preview(&plan);

        assert!(preview.layers.is_empty());
        assert!(preview.travel_moves.is_empty());
        assert!(preview.frame.is_none());
        assert_eq!(preview.stats.total_distance_mm, 0.0);
        assert_eq!(preview.stats.travel_distance_mm, 0.0);
        assert_eq!(preview.stats.burn_distance_mm, 0.0);
        assert_eq!(preview.stats.segment_count, 0);
        assert_eq!(preview.stats.raster_line_count, 0);
    }

    #[test]
    fn single_travel_segment() {
        let plan = make_plan(vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(3.0, 4.0),
        }]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.travel_moves.len(), 1);
        assert!((preview.travel_moves[0].from.x).abs() < 1e-10);
        assert!((preview.travel_moves[0].to.x - 3.0).abs() < 1e-10);
        assert!((preview.stats.travel_distance_mm - 5.0).abs() < 1e-10);
        assert!((preview.stats.burn_distance_mm).abs() < 1e-10);
    }

    #[test]
    fn single_vector_in_correct_layer() {
        let plan = make_plan(vec![PlanSegment::Vector {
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
            cut_entry_id: "outline-pass".into(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let preview = distill_preview(&plan);

        assert_eq!(
            preview.layers[0].vector_paths[0].cut_entry_id,
            "outline-pass"
        );
        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].layer_id, "layer1");
        assert_eq!(preview.layers[0].vector_paths.len(), 1);
        assert_eq!(preview.layers[0].vector_paths[0].points.len(), 3);
        assert!(!preview.layers[0].vector_paths[0].closed);
        assert!((preview.layers[0].vector_paths[0].power_percent - 80.0).abs() < 1e-10);
        // Distance: 10 + 10 = 20
        assert!((preview.stats.burn_distance_mm - 20.0).abs() < 1e-10);
    }

    #[test]
    fn raster_all_black_binary_fill_density_one() {
        let plan = make_plan(vec![PlanSegment::Raster {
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
            cut_entry_id: "fill-pass".into(),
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
        }]);
        let preview = distill_preview(&plan);

        assert_eq!(
            preview.layers[0].raster_regions[0].cut_entry_id,
            "fill-pass"
        );
        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].raster_regions.len(), 1);
        let raster = &preview.layers[0].raster_regions[0];
        assert!((raster.fill_density - 1.0).abs() < 1e-10);
        assert_eq!(raster.line_count, 2);
    }

    #[test]
    fn raster_multi_run_preview_uses_one_scanline_envelope() {
        let outer = Polyline::new(
            vec![
                Point2D::new(0.0, -1.0),
                Point2D::new(10.0, -1.0),
                Point2D::new(10.0, 1.0),
                Point2D::new(0.0, 1.0),
            ],
            true,
        );
        let hole = Polyline::new(
            vec![
                Point2D::new(4.0, -0.5),
                Point2D::new(6.0, -0.5),
                Point2D::new(6.0, 0.5),
                Point2D::new(4.0, 0.5),
            ],
            true,
        );
        let plan = make_plan(vec![PlanSegment::Raster {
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
            outlines: vec![outer, hole],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);

        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        assert_eq!(raster.run_extents.len(), 2);
        assert_eq!(raster.outlines.len(), 2);
        assert!(raster.outlines.iter().all(|outline| outline.closed));
        assert_eq!(raster.scanline_extents.len(), 1);
        assert_eq!(raster.scanline_extents[0].start_x_mm, 0.0);
        assert_eq!(raster.scanline_extents[0].end_x_mm, 10.0);
        assert_eq!(raster.end_point, Some(Point2D::new(15.0, 0.0)));
        assert!((preview.stats.burn_distance_mm - 8.0).abs() < 1e-10);
        assert!((preview.stats.travel_distance_mm - 12.0).abs() < 1e-10);
    }

    #[test]
    fn raster_half_fill_density() {
        // Each line covers 50 out of 100mm bbox width
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 50.0,
                        power_values: vec![128, 128],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 50.0,
                        end_x_mm: 100.0,
                        power_values: vec![200],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);

        let raster = &preview.layers[0].raster_regions[0];
        // bbox width = 100, 2 lines => total possible = 200
        // total run width = 50 + 50 = 100
        // fill_density = 100/200 = 0.5
        assert!((raster.fill_density - 0.5).abs() < 1e-10);
    }

    #[test]
    fn frame_segment_produces_preview_frame() {
        let path = vec![
            Point2D::new(0.0, 0.0),
            Point2D::new(50.0, 0.0),
            Point2D::new(50.0, 50.0),
            Point2D::new(0.0, 50.0),
            Point2D::new(0.0, 0.0),
        ];
        let plan = make_plan(vec![PlanSegment::Frame {
            path: path.clone(),
            power_percent: 5.0,
            speed_mm_min: 3000.0,
        }]);
        let preview = distill_preview(&plan);

        assert!(preview.frame.is_some());
        let frame = preview.frame.as_ref().unwrap();
        assert_eq!(frame.path.len(), 5);
        assert!((frame.power_percent - 5.0).abs() < 1e-10);
        assert!((frame.speed_mm_min - 3000.0).abs() < 1e-10);
        // Perimeter: 50+50+50+50 = 200
        assert!((preview.stats.burn_distance_mm - 200.0).abs() < 1e-10);
    }

    #[test]
    fn multiple_layers_grouped_correctly() {
        let plan = make_plan(vec![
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
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(20.0, 20.0), Point2D::new(30.0, 20.0)],
                closed: true,
                power_percent: 60.0,
                speed_mm_min: 500.0,
                layer_id: "layer2".to_string(),
                cut_entry_id: String::new(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.layers.len(), 2);
        assert_eq!(preview.layers[0].layer_id, "layer1");
        assert_eq!(preview.layers[1].layer_id, "layer2");
        assert_eq!(preview.layers[0].vector_paths.len(), 1);
        assert_eq!(preview.layers[1].vector_paths.len(), 1);
    }

    #[test]
    fn mixed_plan_all_types_present() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(10.0, 10.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(10.0, 10.0), Point2D::new(20.0, 10.0)],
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
            PlanSegment::Raster {
                wait: Default::default(),
                scanlines: vec![Scanline {
                    y_mm: 5.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 50.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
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
            },
            PlanSegment::Frame {
                path: vec![Point2D::new(0.0, 0.0), Point2D::new(100.0, 0.0)],
                power_percent: 5.0,
                speed_mm_min: 3000.0,
            },
        ]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.travel_moves.len(), 1);
        assert_eq!(preview.layers.len(), 1); // both in layer1
        assert_eq!(preview.layers[0].vector_paths.len(), 1);
        assert_eq!(preview.layers[0].raster_regions.len(), 1);
        assert!(preview.frame.is_some());
        assert_eq!(preview.stats.segment_count, 4);
    }

    #[test]
    fn raster_duration_secs_matches_planner_stats() {
        let plan = make_plan(vec![PlanSegment::Raster {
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // duration_secs should match segment_duration from planner stats
        assert!(
            raster.duration_secs > 0.0,
            "duration_secs should be positive"
        );

        // Verify against manual calculation:
        // Feed = 220mm at 2000 mm/min = 6.6s
        // Rapid = 0.1mm at 10000 mm/min = 0.0006s
        let expected = (220.0 / 2000.0) * 60.0 + (0.1 / 10000.0) * 60.0;
        assert!(
            (raster.duration_secs - expected).abs() < 1e-6,
            "duration_secs {:.6} should match expected {:.6}",
            raster.duration_secs,
            expected
        );
    }

    #[test]
    fn raster_duration_secs_backward_compat() {
        // Old JSON without duration_secs should default to 0.0
        let json = r#"{
            "bounds": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 50.0, "y": 25.0}},
            "line_count": 10,
            "line_interval_mm": 0.1,
            "direction_mode": "bidirectional",
            "power_mode": "grayscale",
            "speed_mm_min": 2000.0,
            "fill_density": 0.5,
            "overscan_mm": 0.0
        }"#;
        let restored: RasterPreview = serde_json::from_str(json).unwrap();
        assert_eq!(restored.duration_secs, 0.0);
    }

    #[test]
    fn stats_distances_add_up() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(3.0, 4.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(3.0, 4.0), Point2D::new(13.0, 4.0)],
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
        ]);
        let preview = distill_preview(&plan);

        // travel = 5, burn = 10, total = 15
        assert!((preview.stats.travel_distance_mm - 5.0).abs() < 1e-10);
        assert!((preview.stats.burn_distance_mm - 10.0).abs() < 1e-10);
        let diff = preview.stats.total_distance_mm
            - (preview.stats.travel_distance_mm + preview.stats.burn_distance_mm);
        assert!(diff.abs() < 1e-10);
    }

    #[test]
    fn stats_raster_line_count() {
        let plan = make_plan(vec![PlanSegment::Raster {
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
                    direction: ScanDirection::RightToLeft,
                },
                Scanline {
                    y_mm: 0.2,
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
        }]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.stats.raster_line_count, 3);
    }

    #[test]
    fn serde_roundtrip_preview_data() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(10.0, 10.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)],
                closed: true,
                power_percent: 50.0,
                speed_mm_min: 800.0,
                layer_id: "layer1".to_string(),
                cut_entry_id: String::new(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ]);
        let preview = distill_preview(&plan);

        let json = serde_json::to_string(&preview).unwrap();
        let restored: PreviewData = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.plan_id, preview.plan_id);
        assert_eq!(restored.revision_hash, preview.revision_hash);
        assert_eq!(restored.layers.len(), preview.layers.len());
        assert_eq!(restored.travel_moves.len(), preview.travel_moves.len());
    }

    #[test]
    fn serde_roundtrip_raster_preview() {
        let raster = RasterPreview {
            cut_entry_id: String::new(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(50.0, 25.0)),
            line_count: 100,
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            fill_density: 0.75,
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.5,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            sequence: 0,
            duration_secs: 3.5,
            avg_power_normalized: 0.65,
            end_point: None,
            preview_bitmap: None,
            local_origin_mm: Point2D::new(0.0, 0.0),
            local_width_mm: 50.0,
            local_height_mm: 25.0,
            run_extents: vec![],
            run_extents_complete: true,
            scanline_extents: vec![],
            overscan_run_extents: vec![],
        };

        let json = serde_json::to_string(&raster).unwrap();
        let restored: RasterPreview = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.line_count, 100);
        assert!((restored.fill_density - 0.75).abs() < 1e-10);
        assert!((restored.avg_power_normalized - 0.65).abs() < 1e-10);
    }

    #[test]
    fn plan_with_warnings_copies_to_preview() {
        let mut plan = make_plan(vec![]);
        plan.warnings = vec![
            PlanWarning {
                message: "Scan angle not supported".to_string(),
            },
            PlanWarning {
                message: "Bounds exceeded".to_string(),
            },
        ];

        let preview = distill_preview(&plan);
        assert_eq!(preview.warnings.len(), 2);
        assert_eq!(preview.warnings[0], "Scan angle not supported");
        assert_eq!(preview.warnings[1], "Bounds exceeded");
    }

    #[test]
    fn plan_with_failed_entries_copies_to_preview() {
        let mut plan = make_plan(vec![]);
        plan.failed_entries = vec![PlanEntryFailure {
            layer_id: "layer-1".to_string(),
            cut_entry_id: Some("entry-1".to_string()),
            operation: OperationType::OffsetFill,
            reason: PlanEntryFailureReason::OffsetFillEmergencyCeiling { iterations: 256 },
        }];

        let preview = distill_preview(&plan);
        assert_eq!(preview.failed_entries.len(), 1);
        assert!(
            preview.failed_entries[0].contains("Offset Fill was omitted"),
            "preview should surface failed entry omissions"
        );
    }

    #[test]
    fn layer_ordering_matches_plan() {
        let mut plan = make_plan(vec![
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1000.0,
                layer_id: "layer2".to_string(),
                cut_entry_id: String::new(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
                closed: false,
                power_percent: 60.0,
                speed_mm_min: 500.0,
                layer_id: "layer1".to_string(),
                cut_entry_id: String::new(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ]);
        plan.layer_order = vec!["layer1".to_string(), "layer2".to_string()];

        let preview = distill_preview(&plan);

        // Should be in layer_order, not insertion order
        assert_eq!(preview.layers[0].layer_id, "layer1");
        assert_eq!(preview.layers[1].layer_id, "layer2");
    }

    #[test]
    fn preview_plan_id_and_hash_match() {
        let plan = make_plan(vec![]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.plan_id, plan.id);
        assert_eq!(preview.revision_hash, plan.revision_hash);
    }

    #[test]
    fn single_scanline_raster_has_nonzero_height() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 5.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 50.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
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
        }]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].raster_regions.len(), 1);
        let raster = &preview.layers[0].raster_regions[0];
        // Single scanline should have non-zero height (expanded by line_interval_mm)
        assert!(raster.bounds.max.y > raster.bounds.min.y);
        assert!((raster.bounds.min.y - 5.0).abs() < 1e-10);
        assert!((raster.bounds.max.y - 5.1).abs() < 1e-10);
    }

    #[test]
    fn raster_preview_passes_scan_angle_fields() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -5.0,
                    end_x_mm: 5.0,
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
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(15.0, 15.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);

        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].raster_regions.len(), 1);
        let raster = &preview.layers[0].raster_regions[0];
        assert!((raster.scan_angle_deg - 45.0).abs() < 1e-10);
        assert!((raster.scan_origin.x - 15.0).abs() < 1e-10);
        assert!((raster.scan_origin.y - 15.0).abs() < 1e-10);
    }

    #[test]
    fn raster_preview_rotated_bounds_expanded() {
        // A raster at 45° should have larger AABB than the local bounds
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: -5.0,
                    runs: vec![ScanRun {
                        start_x_mm: -5.0,
                        end_x_mm: 5.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 5.0,
                    runs: vec![ScanRun {
                        start_x_mm: -5.0,
                        end_x_mm: 5.0,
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
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(10.0, 10.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // The rotated AABB should be larger than the local 10x10 box
        let width = raster.bounds.max.x - raster.bounds.min.x;
        let height = raster.bounds.max.y - raster.bounds.min.y;
        // At 45°, a 10x10 square becomes ~14.14 wide
        assert!(
            width > 10.0,
            "Rotated bounds width should be > 10, got {}",
            width
        );
        assert!(
            height > 10.0,
            "Rotated bounds height should be > 10, got {}",
            height
        );
    }

    #[test]
    fn raster_preview_zero_angle_bounds_unchanged() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 5.0,
                runs: vec![ScanRun {
                    start_x_mm: 10.0,
                    end_x_mm: 20.0,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        // At 0°, bounds should match raw scanline coordinates
        assert!((raster.bounds.min.x - 10.0).abs() < 1e-10);
        assert!((raster.bounds.max.x - 20.0).abs() < 1e-10);
        assert!((raster.bounds.min.y - 5.0).abs() < 1e-10);
    }

    #[test]
    fn avg_power_normalized_all_black_grayscale() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
                    power_values: vec![255, 255, 255, 255],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        assert!((raster.avg_power_normalized - 1.0).abs() < 1e-10);
    }

    #[test]
    fn avg_power_normalized_mid_gray() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
                    power_values: vec![128],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        // 128/255 ≈ 0.502
        assert!((raster.avg_power_normalized - 128.0 / 255.0).abs() < 1e-3);
    }

    #[test]
    fn avg_power_normalized_binary_is_one() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        assert!((raster.avg_power_normalized - 1.0).abs() < 1e-10);
    }

    #[test]
    fn avg_power_normalized_serde_roundtrip() {
        let raster = RasterPreview {
            cut_entry_id: String::new(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(50.0, 25.0)),
            line_count: 10,
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            fill_density: 0.5,
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            sequence: 0,
            duration_secs: 0.0,
            avg_power_normalized: 0.42,
            end_point: None,
            preview_bitmap: None,
            local_origin_mm: Point2D::new(0.0, 0.0),
            local_width_mm: 50.0,
            local_height_mm: 25.0,
            run_extents: vec![],
            run_extents_complete: true,
            scanline_extents: vec![],
            overscan_run_extents: vec![],
        };

        let json = serde_json::to_string(&raster).unwrap();
        let restored: RasterPreview = serde_json::from_str(&json).unwrap();
        assert!((restored.avg_power_normalized - 0.42).abs() < 1e-10);
    }

    #[test]
    fn avg_power_normalized_backward_compat() {
        // Old JSON without avg_power_normalized should default to 0.0
        let json = r#"{
            "bounds": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 50.0, "y": 25.0}},
            "line_count": 10,
            "line_interval_mm": 0.1,
            "direction_mode": "bidirectional",
            "power_mode": "grayscale",
            "speed_mm_min": 2000.0,
            "fill_density": 0.5,
            "overscan_mm": 0.0
        }"#;
        let restored: RasterPreview = serde_json::from_str(json).unwrap();
        assert_eq!(restored.avg_power_normalized, 0.0);
    }

    #[test]
    fn tone_strips_backward_compat() {
        // Old JSON without tone_strips should default to empty vec
        let json = r#"{
            "bounds": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 50.0, "y": 25.0}},
            "line_count": 10,
            "line_interval_mm": 0.1,
            "direction_mode": "bidirectional",
            "power_mode": "grayscale",
            "speed_mm_min": 2000.0,
            "fill_density": 0.5,
            "overscan_mm": 0.0
        }"#;
        let restored: RasterPreview = serde_json::from_str(json).unwrap();
        assert!(restored.run_extents.is_empty());
    }

    #[test]
    fn tone_strips_within_row_variation() {
        // Grayscale scanline with varying power should produce multiple strips
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 5.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 50.0,
                    power_values: vec![255, 128, 0, 128, 255],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // One RasterRunExtent per planner run (sub-run variation is
        // now baked into the preview bitmap, not exposed as separate
        // entries).
        assert_eq!(raster.run_extents.len(), 1);
        assert!((raster.run_extents[0].y_mm - 5.0).abs() < 1e-10);
        // Sub-run power variation surfaces via avg_power_normalized.
        assert!(raster.avg_power_normalized > 0.0);
    }

    #[test]
    fn tone_strips_min_max_mapping() {
        // With min=20%, max=80%, pixel 0 maps to 0.2, pixel 255 maps to 0.8
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 20.0,
                    power_values: vec![0, 255],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 80.0,
            power_min_percent: 20.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // One RasterRunExtent per planner run (grayscale variation
        // across the two pixels is baked into the preview bitmap).
        assert_eq!(raster.run_extents.len(), 1);
    }

    #[test]
    fn avg_power_normalized_with_min_max() {
        // With min=10%, max=80%, pixel 128 should map through envelope
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
                    power_values: vec![128],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 80.0,
            power_min_percent: 10.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // Expected: 0.1 + (128/255) * (0.8 - 0.1) = 0.1 + 0.502 * 0.7 ≈ 0.4514
        let expected = 0.1 + (128.0 / 255.0) * 0.7;
        assert!(
            (raster.avg_power_normalized - expected).abs() < 1e-3,
            "avg_power_normalized should be {:.4}, got {:.4}",
            expected,
            raster.avg_power_normalized
        );
    }

    #[test]
    fn preview_bitmap_binary_maps_power_envelope() {
        // Binary runs burn at power_max_percent (the emitter sends max_s),
        // so a 20% layer must preview as a light shade — visible (opaque)
        // but nowhere near full black.
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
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
            power_max_percent: 20.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        let bitmap = raster.preview_bitmap.as_ref().expect("preview bitmap");
        let decoded = image::load_from_memory(&bitmap.png_bytes)
            .expect("decode preview png")
            .to_luma_alpha8();

        // 20% power → luma = 255 - 0.2 * 255 = 204 (light), alpha opaque.
        let px = decoded.get_pixel(0, 0);
        assert_eq!(
            px.0[0], 204,
            "binary run at 20% max power should preview as light shade (luma 204), got {}",
            px.0[0]
        );
        assert_eq!(px.0[1], 255, "burned pixel must be opaque");
    }

    #[test]
    fn preview_bitmap_grayscale_maps_power_envelope_endpoints() {
        // min=20%, max=80%: pixel 0 maps to 20% power (luma 204),
        // pixel 255 maps to 80% power (luma 51) — exactly the emitter's
        // power_to_s_value mapping, normalized.
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
                    power_values: vec![0, 255],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 80.0,
            power_min_percent: 20.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        let bitmap = raster.preview_bitmap.as_ref().expect("preview bitmap");
        let decoded = image::load_from_memory(&bitmap.png_bytes)
            .expect("decode preview png")
            .to_luma_alpha8();

        // Run spans 0..10mm at 0.1mm pitch → 100 columns; the first 50
        // columns are pixel value 0, the last 50 are pixel value 255.
        let low = decoded.get_pixel(0, 0);
        assert_eq!(
            low.0[0], 204,
            "pixel value 0 with 20% min power should preview at luma 204, got {}",
            low.0[0]
        );
        assert_eq!(
            low.0[1], 255,
            "min-power pixel still burns — must be opaque"
        );

        let high = decoded.get_pixel(99, 0);
        assert_eq!(
            high.0[0], 51,
            "pixel value 255 with 80% max power should preview at luma 51, got {}",
            high.0[0]
        );
        assert_eq!(high.0[1], 255, "max-power pixel must be opaque");
    }

    #[test]
    fn preview_bitmap_zero_mapped_power_stays_transparent() {
        // With min=0%, a grayscale pixel value of 0 maps to S0 — the laser
        // never fires there, so the preview pixel must stay transparent
        // instead of painting opaque white.
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
                    power_values: vec![0, 255],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        let bitmap = raster.preview_bitmap.as_ref().expect("preview bitmap");
        let decoded = image::load_from_memory(&bitmap.png_bytes)
            .expect("decode preview png")
            .to_luma_alpha8();

        let skipped = decoded.get_pixel(0, 0);
        assert_eq!(
            skipped.0[1], 0,
            "zero mapped power must stay transparent, got alpha {}",
            skipped.0[1]
        );

        let burned = decoded.get_pixel(99, 0);
        assert_eq!(burned.0[0], 0, "full-power pixel previews as black");
        assert_eq!(burned.0[1], 255, "full-power pixel must be opaque");
    }

    #[test]
    fn offset_fill_placeholder_surfaces_preview_warning() {
        // PlanSegment::OffsetFill is a geometry-less placeholder that the
        // planner expands into Vector segments before plans are finalized.
        // If one ever survives into a distilled plan, the preview must say
        // so instead of silently rendering nothing for the layer.
        let plan = make_plan(vec![PlanSegment::OffsetFill {
            layer_id: "layer1".to_string(),
            object_id: "obj-1".to_string(),
            offset_mm: 0.1,
            angle_deg: 0.0,
        }]);
        let preview = distill_preview(&plan);

        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("Offset Fill") && w.contains("obj-1") && w.contains("layer1")),
            "unexpanded OffsetFill placeholder should surface a preview warning, got {:?}",
            preview.warnings
        );
        // The placeholder carries no geometry, so no layer entries exist.
        assert!(preview.layers.is_empty());
    }

    #[test]
    fn tone_strips_binary_at_mapped_max() {
        // Binary raster strips should be at mapped max power
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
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
            power_max_percent: 60.0,
            power_min_percent: 10.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        assert_eq!(raster.run_extents.len(), 1);
        // Binary = pixel 255, mapped: 0.1 + (255/255) * 0.5 = 0.6
    }

    #[test]
    fn ramp_length_expands_binary_run_into_strips() {
        // 20mm binary run with 2mm ramp per side → expanded into ramp segments.
        // Without ramp, this would be a single tone strip; with ramp it should
        // produce many strips with varying powers.
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 20.0,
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
            ramp_length_mm: 2.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // One RasterRunExtent per planner run — ramp expansion is now
        // baked into the preview bitmap via `paint_run_row` calls on
        // each ramp segment, not into multiple run entries.
        assert_eq!(raster.run_extents.len(), 1);
        // The run's full extent is preserved.
        let ext = &raster.run_extents[0];
        assert!(((ext.end_x_mm - ext.start_x_mm).abs() - 20.0).abs() < 1e-6);
    }

    #[test]
    fn ramp_length_zero_keeps_single_strip_for_binary_run() {
        // Without ramp, a binary run becomes a single tone strip — sanity that
        // ramp expansion is gated on ramp_length_mm > 0.
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 20.0,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];
        assert_eq!(raster.run_extents.len(), 1);
    }

    #[test]
    fn grayscale_overscan_extents_split_row_around_zero_power_gaps() {
        let extents = grayscale_burn_extents(
            5.0,
            0.0,
            10.0,
            &[255, 255, 0, 0, 128, 128, 0, 255, 255, 255],
            ScanDirection::LeftToRight,
        );

        assert_eq!(extents.len(), 3);
        assert!((extents[0].start_x_mm - 0.0).abs() < 1e-10);
        assert!((extents[0].end_x_mm - 2.0).abs() < 1e-10);
        assert!((extents[1].start_x_mm - 4.0).abs() < 1e-10);
        assert!((extents[1].end_x_mm - 6.0).abs() < 1e-10);
        assert!((extents[2].start_x_mm - 7.0).abs() < 1e-10);
        assert!((extents[2].end_x_mm - 10.0).abs() < 1e-10);
    }

    #[test]
    fn tone_strips_downsampling_caps_at_budget() {
        // Create >4000 strips by having many scanlines with varying pixels
        let mut scanlines = Vec::new();
        for i in 0..500 {
            scanlines.push(Scanline {
                y_mm: i as f64 * 0.1,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 100.0,
                    // Alternating pixel values creates many sub-runs
                    power_values: (0..100).map(|j| if j % 2 == 0 { 255 } else { 0 }).collect(),
                }]
                .into(),
                direction: if i % 2 == 0 {
                    ScanDirection::LeftToRight
                } else {
                    ScanDirection::RightToLeft
                },
            });
        }
        // 500 scanlines * ~50 sub-runs each = ~25000 strips before downsampling
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines,
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        assert!(
            raster.run_extents.len() <= 4000,
            "tone strips should be capped at 4000, got {}",
            raster.run_extents.len()
        );
        assert!(
            !raster.run_extents.is_empty(),
            "should still have some strips after downsampling"
        );
    }

    #[test]
    fn fragmented_binary_preview_caps_ipc_extents_but_keeps_bitmap() {
        let scanlines = (0..500)
            .map(|row| Scanline {
                y_mm: row as f64 * 0.1,
                runs: (0..10)
                    .map(|run| ScanRun {
                        start_x_mm: run as f64,
                        end_x_mm: run as f64 + 0.5,
                        power_values: vec![],
                    })
                    .collect(),
                direction: if row % 2 == 0 {
                    ScanDirection::LeftToRight
                } else {
                    ScanDirection::RightToLeft
                },
            })
            .collect();
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines,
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
            x_pixel_mm: 0.1,
            depth_pass: None,
        }]);

        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        assert!(raster.preview_bitmap.is_some());
        assert!(raster.run_extents.len() <= MAX_PREVIEW_RUN_EXTENTS);
        assert!(raster.overscan_run_extents.len() <= MAX_PREVIEW_RUN_EXTENTS);
        assert!(preview.warnings.iter().any(|warning| {
            warning.contains("Raster preview detail was summarized for performance")
        }));
    }

    #[test]
    fn tone_strips_vertical_scan_planner_coords() {
        // Vertical scan — strips should be in planner-native coordinates
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0, // This is world-X for vertical scan
                runs: vec![ScanRun {
                    start_x_mm: 5.0, // This is world-Y start
                    end_x_mm: 25.0,  // This is world-Y end
                    power_values: vec![200],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        assert_eq!(raster.run_extents.len(), 1);
        let strip = &raster.run_extents[0];
        // Strips remain in planner-native coords (y_mm = scanline position)
        assert!((strip.y_mm - 10.0).abs() < 1e-10);
        assert!((strip.start_x_mm - 5.0).abs() < 1e-10);
        assert!((strip.end_x_mm - 25.0).abs() < 1e-10);
    }

    #[test]
    fn map_power_normalized_identity() {
        // min=0%, max=100% should be identity mapping
        assert!((map_power_normalized(0, 0.0, 100.0) - 0.0).abs() < 1e-10);
        assert!((map_power_normalized(255, 0.0, 100.0) - 1.0).abs() < 1e-10);
        assert!((map_power_normalized(128, 0.0, 100.0) - 128.0 / 255.0).abs() < 1e-3);
    }

    #[test]
    fn map_power_normalized_custom_range() {
        // min=20%, max=80%
        assert!((map_power_normalized(0, 20.0, 80.0) - 0.2).abs() < 1e-10);
        assert!((map_power_normalized(255, 20.0, 80.0) - 0.8).abs() < 1e-10);
        // Midpoint: 0.2 + 0.5 * 0.6 = 0.5
        assert!(
            (map_power_normalized(128, 20.0, 80.0) - (0.2 + (128.0 / 255.0) * 0.6)).abs() < 1e-3
        );
    }

    #[test]
    fn end_point_horizontal_ltr_last_line() {
        // Horizontal scan, last scanline LTR: end_point should be at run end + overscan
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 0.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 50.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 50.0,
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
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        let ep = raster.end_point.expect("end_point should be set");
        // Last scanline is RTL: start_pos=50, end_pos=0
        // dir_sign = -1 (since 50 > 0)
        // os_end = 0 + (-1)*5 = -5
        assert!(
            (ep.x - (-5.0)).abs() < 1e-10,
            "end_point.x should be -5.0 (RTL overscan end), got {}",
            ep.x
        );
        assert!(
            (ep.y - 0.1).abs() < 1e-10,
            "end_point.y should be 0.1 (last scanline y_mm), got {}",
            ep.y
        );
    }

    #[test]
    fn end_point_vertical_scan_untransposed() {
        // Vertical scan: end_point should be un-transposed from planner coords
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0, // world-X for vertical
                runs: vec![ScanRun {
                    start_x_mm: 5.0, // world-Y start
                    end_x_mm: 25.0,  // world-Y end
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
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::Vertical,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        let ep = raster.end_point.expect("end_point should be set");
        // Planner coords: LTR, start=5, end=25, os=2
        // os_end = 25 + 1*2 = 27
        // Planner end = (27, 10)
        // Un-transposed (swap): world = (10, 27)
        assert!(
            (ep.x - 10.0).abs() < 1e-10,
            "end_point.x should be 10.0 (un-transposed y_mm), got {}",
            ep.x
        );
        assert!(
            (ep.y - 27.0).abs() < 1e-10,
            "end_point.y should be 27.0 (un-transposed os_end), got {}",
            ep.y
        );
    }

    #[test]
    fn end_point_backward_compat() {
        // Old JSON without end_point should deserialize to None
        let json = r#"{
            "bounds": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 50.0, "y": 25.0}},
            "line_count": 10,
            "line_interval_mm": 0.1,
            "direction_mode": "bidirectional",
            "power_mode": "grayscale",
            "speed_mm_min": 2000.0,
            "fill_density": 0.5,
            "overscan_mm": 0.0
        }"#;
        let restored: RasterPreview = serde_json::from_str(json).unwrap();
        assert!(restored.end_point.is_none());
    }

    /// Verify that a binary dithered raster (like Stucki output)
    /// produces a preview bitmap with actual dark pixels, not an
    /// all-white image.
    #[test]
    fn preview_bitmap_binary_dithered_has_dark_pixels() {
        // Simulate a Stucki-dithered image: alternating on/off runs
        // across 10 scanlines, like a checkerboard dither pattern.
        let mut scanlines = Vec::new();
        for i in 0u32..10 {
            let y = i as f64 * 0.1;
            let offset = if i % 2 == 0 { 0.0 } else { 0.5 };
            scanlines.push(Scanline {
                y_mm: y,
                runs: vec![
                    ScanRun {
                        start_x_mm: offset,
                        end_x_mm: offset + 0.5,
                        power_values: vec![], // binary = full power
                    },
                    ScanRun {
                        start_x_mm: offset + 1.0,
                        end_x_mm: offset + 1.5,
                        power_values: vec![],
                    },
                ]
                .into(),
                direction: if i % 2 == 0 {
                    ScanDirection::LeftToRight
                } else {
                    ScanDirection::RightToLeft
                },
            });
        }

        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines,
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
        }]);

        let preview = distill_preview(&plan);
        let raster = &preview.layers[0].raster_regions[0];

        // preview_bitmap must be Some (PNG generated successfully).
        let bitmap = raster
            .preview_bitmap
            .as_ref()
            .expect("preview_bitmap should be Some for a dithered raster");
        assert!(bitmap.width_px > 0, "bitmap width must be > 0");
        assert!(bitmap.height_px > 0, "bitmap height must be > 0");
        assert!(!bitmap.png_bytes.is_empty(), "PNG bytes must not be empty");

        // Decode the PNG and verify it contains at least some dark
        // pixels (luma < 128). An all-white bitmap would mean the
        // paint_run_row calls never darkened any pixels.
        let decoded =
            image::load_from_memory(&bitmap.png_bytes).expect("PNG should decode successfully");
        let gray = decoded.to_luma8();
        let dark_pixel_count = gray.pixels().filter(|p| p.0[0] < 128).count();
        assert!(
            dark_pixel_count > 0,
            "bitmap should contain dark pixels from binary runs, but found 0 dark pixels out of {} total",
            gray.pixels().count()
        );

        // Local geometry must be non-zero.
        assert!(raster.local_width_mm > 0.0, "local_width_mm should be > 0");
        assert!(
            raster.local_height_mm > 0.0,
            "local_height_mm should be > 0"
        );
    }

    #[test]
    fn dot_mode_distills_positions_and_accounts_dwell_time() {
        let seg = PlanSegment::Dot {
            points: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(1.0, 0.0),
                Point2D::new(2.0, 0.0),
            ],
            dot_time_ms: 100.0,
            power_percent: 75.0,
            speed_mm_min: 1_000.0,
            layer_id: "layer1".to_string(),
            cut_entry_id: "entry1".to_string(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        };
        let duration = segment_duration(&seg);
        // 3 dots * 100 ms = 0.3 s dwell + 2 mm rapid travel.
        assert!(duration >= 0.3, "expected dwell >= 0.3 s, got {duration}");

        let mut plan = make_plan(vec![seg]);
        plan.estimated_duration_secs = duration;
        let preview = distill_preview(&plan);
        assert_eq!(preview.layers.len(), 1);
        assert_eq!(preview.layers[0].vector_paths.len(), 1);
        let dots = &preview.layers[0].vector_paths[0];
        assert_eq!(dots.points.len(), 3);
        assert_eq!(dots.dot_time_ms, Some(100.0));
        assert!(!dots.closed);
        assert!((preview.stats.travel_distance_mm - 2.0).abs() < 1e-6);
        assert!((preview.stats.estimated_duration_secs - duration).abs() < 1e-9);
    }
}
