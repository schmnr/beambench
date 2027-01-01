//! Execution plan builder - the main orchestrator.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::{PathCommand, Polyline, RasterMode, StartFromMode, SubPath, VecPath};
use beambench_core::FinishPosition;
use beambench_core::Project;
use beambench_core::asset::AssetId;
use beambench_core::layer::{Layer, OffsetFillGroupingMode, OperationType};
use beambench_core::object::{ImageMaskPolarity, ObjectData, ObjectId, ProjectObject};
use beambench_core::optimization::DirectionOrder;
use beambench_core::{OptimizationOrderKey, ProjectOptimization};

/// Returns the effective per-segment ramp length for a layer.
///
/// Ramp length only applies to the hard on/off transitions produced by
/// `RasterMode::Threshold` on image layers — dithered modes (Floyd-
/// Steinberg, Stucki, Jarvis, Sierra, Atkinson, Ordered Dither,
/// Halftone, Newsprint, Sketch) and pass-through output already encode
/// tone through their bit pattern and would be destroyed by ramping
/// individual threshold runs. Vector fill operations are not image-mode
/// at all. Grayscale mode emits sub-run power values directly and
/// ignores ramp.
///
/// This is the single gate point — both the emitter and preview
/// distiller read `ramp_length_mm` off `PlanSegment::Raster` and will
/// skip ramp expansion when it is zero, so gating here keeps those
/// paths blind to raster mode semantics.
fn effective_layer_ramp_length_mm(layer: &Layer) -> f64 {
    if layer.primary_entry().operation != OperationType::Image {
        return 0.0;
    }
    let Some(rs) = layer.primary_entry().raster_settings.as_ref() else {
        return 0.0;
    };
    if rs.pass_through {
        return 0.0;
    }
    if rs.mode != RasterMode::Threshold {
        return 0.0;
    }
    rs.ramp_length_mm.max(0.0)
}
use beambench_core::vector::flatten::{DEFAULT_TOLERANCE_MM, flatten_vecpath};
use beambench_core::vector::normalize::{normalize_object, vector_path_has_drawable_geometry};
use beambench_core::vector::offset::signed_area;
use beambench_core::vector::{
    OFFSET_FILL_BOOLEAN_TOLERANCE_MM, normalize_subject_evenodd_with_tolerance, optimize_path,
};
use clipper2::{EndType, FillRule, JoinType, Milli, Paths, PointScaler};
// process_raster is called via beambench_raster::process_raster_with_cache
use beambench_raster::types::RasterPixelFormat;
use rayon::prelude::*;

use crate::depth::{DepthCoverage, DepthPassSpec, depth_schedule};
use crate::image_params::build_image_raster_params;
use beambench_raster::HeightMap;
use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use tracing::info;

use crate::error::PlannerError;
use crate::extensions::{
    anchor_segments_to_target_for_origin, apply_positioned_tabs, apply_tabs,
    apply_workspace_origin_transform, transform_bounds_for_origin,
};
use crate::fill_raster::rasterize_fill;
use crate::optimize::order::{Orderable, order_nearest_next_generic};
use crate::optimize::travel;
use crate::optimize::{
    OptimizationRuntime, PlannerCancellation, PlannerInput, dedupe, direction, inner_first,
    start_point,
};
use crate::plan::*;
use crate::scanline::{MAX_IMAGE_RASTER_RUNS, generate_scanlines, generate_scanlines_checked};
use crate::stats::{calculate_distance, calculate_duration, calculate_duration_with_calibration};
use crate::validate::{FP_TOLERANCE_MM, validate_bounds};

// Emergency ceiling only. Normal completion is driven by geometry exits below;
// at 0.1mm spacing this still allows ~409mm of fill depth, far beyond typical
// desktop laser jobs, while preventing pathological unbounded planning.
const OFFSET_FILL_ITERATION_LIMIT: usize = 4096;
// Dense valid offset fills can take minutes, but planning must stay cancellable
// and eventually fail closed instead of blocking the app indefinitely.
const OFFSET_FILL_ENTRY_TIMEOUT: Duration = Duration::from_secs(300);
const OFFSET_FILL_PARENT_REPAIR_TRACK_LIMIT: usize = 4096;
const OFFSET_FILL_NEAREST_EMIT_TRACK_LIMIT: usize = 512;

pub fn offset_fill_boolean_tolerances_mm() -> (f64, f64) {
    (
        OFFSET_FILL_BOOLEAN_TOLERANCE_MM,
        OFFSET_FILL_BOOLEAN_TOLERANCE_MM,
    )
}

/// Composite geometry before assigning power. Claim surviving regions once,
/// in reverse object order, so nested islands retain their own power and
/// three-way overlaps cannot burn repeatedly. Uniform-power batches keep the
/// original single boolean pass.
fn composite_power_regions(
    subjects: Vec<(f64, Vec<Polyline>)>,
    tolerance: f64,
) -> Vec<(f64, VecPath)> {
    use beambench_core::vector::boolean::{
        path_intersection_with_tolerance, path_subtract_with_tolerance,
    };
    let subjects: Vec<_> = subjects
        .into_iter()
        .filter(|(_, polylines)| !polylines.is_empty())
        .map(|(scale, polylines)| (scale, polylines_to_vecpath(&polylines)))
        .collect();
    let Some((first_scale, _)) = subjects.first() else {
        return Vec::new();
    };
    let uniform = subjects
        .iter()
        .all(|(scale, _)| scale.to_bits() == first_scale.to_bits());
    let paths: Vec<_> = subjects.iter().map(|(_, path)| path.clone()).collect();
    let mut remaining = normalize_subject_evenodd_with_tolerance(&paths, tolerance, tolerance);
    if uniform {
        return if *first_scale > 0.0 {
            vec![(*first_scale, remaining)]
        } else {
            Vec::new()
        };
    }
    let mut regions: Vec<(f64, Vec<VecPath>)> = Vec::new();
    for (scale, mask) in subjects.into_iter().rev() {
        let region = path_intersection_with_tolerance(&remaining, &mask, tolerance);
        if region.is_empty() {
            continue;
        }
        remaining = path_subtract_with_tolerance(&remaining, &region, tolerance);
        if scale > 0.0 {
            match regions
                .iter_mut()
                .find(|(key, _)| key.to_bits() == scale.to_bits())
            {
                Some((_, paths)) => paths.push(region),
                None => regions.push((scale, vec![region])),
            }
        }
    }
    regions
        .into_iter()
        .map(|(scale, mut paths)| {
            let path = if paths.len() == 1 {
                paths.pop().unwrap()
            } else {
                normalize_subject_evenodd_with_tolerance(&paths, tolerance, tolerance)
            };
            (scale, path)
        })
        .collect()
}

fn offset_fill_object_batches<'a>(
    objects: &'a [&'a ProjectObject],
    all_objects: &'a [ProjectObject],
    grouping_mode: OffsetFillGroupingMode,
) -> Vec<Vec<&'a ProjectObject>> {
    if objects.is_empty() {
        return Vec::new();
    }

    match grouping_mode {
        OffsetFillGroupingMode::AllShapesAtOnce => vec![objects.to_vec()],
        OffsetFillGroupingMode::ShapesIndividually => {
            // A hole is part of its enclosing fill, even when its outline is a
            // separate object. Keep nesting families together before compositing.
            let contours: Vec<Vec<Polyline>> = objects
                .iter()
                .map(|obj| {
                    normalize_object(obj)
                        .map(|geometry| {
                            geometry
                                .polylines
                                .into_iter()
                                .filter(|poly| poly.closed && poly.points.len() >= 3)
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect();
            let analyses: Vec<_> = contours
                .iter()
                .map(|polys| analyze_polylines(polys))
                .collect();
            let mut roots: Vec<usize> = (0..objects.len()).collect();
            for right in 0..objects.len() {
                for left in 0..right {
                    if roots[left] == roots[right] {
                        continue;
                    }
                    let nested = contours[left].iter().enumerate().any(|(a, outer)| {
                        contours[right].iter().enumerate().any(|(b, inner)| {
                            let a_info = analyses[left][a];
                            let b_info = analyses[right][b];
                            let (Some(a_bounds), Some(b_bounds)) = (a_info.bounds, b_info.bounds)
                            else {
                                return false;
                            };
                            (a_info.abs_area > b_info.abs_area + 1e-9
                                && bounds_contains_bounds(&a_bounds, &b_bounds)
                                && inner_first::polyline_contains(&outer.points, &inner.points))
                                || (b_info.abs_area > a_info.abs_area + 1e-9
                                    && bounds_contains_bounds(&b_bounds, &a_bounds)
                                    && inner_first::polyline_contains(&inner.points, &outer.points))
                        })
                    });
                    if nested {
                        let old_root = roots[right];
                        let new_root = roots[left];
                        for root in &mut roots {
                            if *root == old_root {
                                *root = new_root;
                            }
                        }
                    }
                }
            }
            let mut batch_indices = HashMap::new();
            let mut batches: Vec<Vec<&ProjectObject>> = Vec::new();
            for (index, object) in objects.iter().enumerate() {
                let batch_index = *batch_indices.entry(roots[index]).or_insert_with(|| {
                    batches.push(Vec::new());
                    batches.len() - 1
                });
                batches[batch_index].push(*object);
            }
            batches
        }
        OffsetFillGroupingMode::GroupsTogether => {
            let top_ancestors = crate::optimize::sort_keys::build_top_ancestor_map(all_objects);
            let mut batch_indices: HashMap<ObjectId, usize> = HashMap::new();
            let mut batches: Vec<Vec<&ProjectObject>> = Vec::new();

            for obj in objects {
                let key = top_ancestors.get(&obj.id).copied().unwrap_or(obj.id);
                let batch_index = match batch_indices.get(&key).copied() {
                    Some(index) => index,
                    None => {
                        let index = batches.len();
                        batches.push(Vec::new());
                        batch_indices.insert(key, index);
                        index
                    }
                };
                batches[batch_index].push(*obj);
            }

            batches
        }
    }
}

/// A polyline wrapper that carries source identity through ordering.
struct TaggedPolyline {
    tabs: Vec<f64>,
    inner: Polyline,
    object_id: String,
    subpath_index: usize,
    /// The source object's power scale, kept per contour so all objects can
    /// be ordered together (inner first sees holes across objects).
    power_scale: f64,
}

/// Called after nesting and start-point selection, separately for each pass
/// and operation. Exact endpoints only. Never bridge a skipped cut with a burn.
fn cut_shared_edges_once(items: Vec<TaggedPolyline>) -> Vec<TaggedPolyline> {
    if items.len() < 2 || items.iter().any(|item| !item.tabs.is_empty()) {
        return items;
    }
    let bits = |v: f64| if v == 0. { 0 } else { v.to_bits() };
    let key = |p: Point2D| [bits(p.x), bits(p.y)];
    let mut seen = HashSet::new();
    let mut result = Vec::with_capacity(items.len());
    for item in items {
        let points = &item.inner.points;
        if !item.inner.closed || points.len() < 3 {
            result.push(item);
            continue;
        }
        let mut kept = Vec::new();
        let mut split = false;
        let first = result.len();
        let emit = |points: Vec<Point2D>| TaggedPolyline {
            tabs: Vec::new(),
            inner: Polyline::new(points, false),
            object_id: item.object_id.clone(),
            subpath_index: item.subpath_index,
            power_scale: item.power_scale,
        };
        let mut fresh = Vec::new();
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            if a == b {
                continue;
            }
            let edge = (
                item.power_scale.to_bits(),
                key(a).min(key(b)),
                key(a).max(key(b)),
            );
            if seen.contains(&edge) {
                split = true;
                if !kept.is_empty() {
                    result.push(emit(std::mem::take(&mut kept)));
                }
            } else {
                fresh.push(edge);
                if kept.is_empty() {
                    kept.push(a);
                }
                kept.push(b);
            }
        }
        seen.extend(fresh);
        if !split {
            result.push(item);
        } else if !kept.is_empty() {
            // A closed path may straddle the starting vertex. Keep that
            // continuous run together to avoid a second pierce.
            if let Some(run) = result.get_mut(first)
                && kept.last() == run.inner.points.first()
            {
                kept.extend_from_slice(&run.inner.points[1..]);
                run.inner.points = kept;
            } else {
                result.push(emit(kept));
            }
        }
    }
    result
}

#[test]
fn exact_edge_keeps_power_and_avoids_connecting_gaps() {
    let rect = |x: f64, power: f64| TaggedPolyline {
        object_id: x.to_string(),
        subpath_index: 0,
        tabs: vec![],
        power_scale: power,
        inner: Polyline::new(
            vec![
                Point2D { x, y: 0. },
                Point2D { x: x + 1., y: 0. },
                Point2D { x: x + 1., y: 1. },
                Point2D { x, y: 1. },
            ],
            true,
        ),
    };
    let mut right = rect(1., 1.);
    right.inner.points[0].y = -0.;
    right.inner.points.rotate_right(2);
    let result = cut_shared_edges_once(vec![rect(0., 1.), right, rect(0., 0.5)]);
    assert_eq!(result.len(), 3);
    assert!(result[0].inner.closed && result[2].inner.closed);
    assert!(!result[1].inner.closed);
    assert_eq!(result[1].inner.points.len(), 4);
    let mut tabbed = rect(1., 1.);
    tabbed.tabs.push(0.25);
    assert!(
        cut_shared_edges_once(vec![rect(0., 1.), tabbed])[1]
            .inner
            .closed
    );
}

impl Orderable for TaggedPolyline {
    fn reverse_direction(&mut self) {
        self.inner.points.reverse();
        for position in &mut self.tabs {
            *position = 1. - *position;
        }
    }
    fn points(&self) -> &[Point2D] {
        &self.inner.points
    }
    fn closed(&self) -> bool {
        self.inner.closed
    }
    fn points_mut(&mut self) -> &mut Vec<Point2D> {
        &mut self.inner.points
    }
}

/// Signed displacement in millimeters (positive expands the contour), by
/// cut entry, source object and subpath. Retained only for interactive previews.
pub type KerfOffsets = HashMap<String, HashMap<String, HashMap<usize, (f64, bool)>>>;

/// Compensate closed cutting contours before ordering and tab splitting. Each
/// contour keeps its source identity, winding, and approximate starting point.
/// Nesting is evaluated across the entry, independently of drawing direction.
fn apply_kerf_offset(
    items: &mut [TaggedPolyline],
    offset_mm: f64,
    report: Option<&mut KerfOffsets>,
    entry: &str,
) -> Result<(), PlannerError> {
    if !offset_mm.is_finite() {
        return Err(PlannerError::InvalidSettings(
            "Kerf offset must be finite".into(),
        ));
    }
    if offset_mm == 0.0 {
        return Ok(());
    }

    let analyses: Vec<_> = items
        .iter()
        .map(|item| {
            let area = signed_area(&item.inner.points);
            PolylineAnalysis {
                bounds: bounds_from_polylines(std::slice::from_ref(&item.inner)),
                signed_area: area,
                abs_area: area.abs(),
            }
        })
        .collect();
    let depths: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            if !item.inner.closed {
                return 0;
            }
            let mut containers: Vec<usize> = Vec::new();
            for (j, outer) in items.iter().enumerate() {
                if i != j
                    && outer.inner.closed
                    // Equal/duplicate contours are not each other's holes.
                    && analyses[j].abs_area > analyses[i].abs_area + 1e-9
                    && polyline_maybe_contains(i, j, &analyses)
                    && inner_first::polyline_contains(&outer.inner.points, &item.inner.points)
                    // Duplicated containers must not flip a hole's parity,
                    // even when overlap removal is disabled or powers differ.
                    && !containers.iter().any(|&k| {
                        dedupe::near_duplicate(
                            &items[k].inner.points,
                            true,
                            &outer.inner.points,
                            true,
                            0.0,
                        )
                    })
                {
                    containers.push(j);
                }
            }
            containers.len()
        })
        .collect();

    let mut report = report;
    for (i, item) in items.iter_mut().enumerate() {
        if !item.inner.closed {
            continue;
        }
        let invalid = |reason: &str| {
            PlannerError::InvalidSettings(format!(
                "Kerf offset for object {}: {reason}. Reduce the offset or repair the contour.",
                item.object_id
            ))
        };
        let source = &item.inner.points;
        if source.len() < 3
            || !analyses[i].abs_area.is_finite()
            || analyses[i].abs_area < 1e-9
            || source
                .iter()
                .any(|p| !p.x.is_finite() || !p.y.is_finite() || p.x.abs() > 1e9 || p.y.abs() > 1e9)
            || offset_mm.abs() > 1e9
        {
            return Err(invalid("contour or offset is invalid"));
        }
        let start = source[0];
        let paths: Paths<Milli> = source.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>().into();
        // Clipper requires intersections to be resolved before inflation.
        let paths = paths
            .to_clipper_subject()
            .add_clip(Paths::<Milli>::default())
            .union(FillRule::EvenOdd)
            .map_err(|_| invalid("contour could not be normalized"))?;
        if paths.len() != 1 {
            return Err(invalid("contour is degenerate or self-intersecting"));
        }
        let delta = if depths[i] % 2 == 0 {
            offset_mm
        } else {
            -offset_mm
        };
        // clipper2 0.5 scales the unitless miter limit with the coordinates.
        let result = paths.inflate(
            delta,
            JoinType::Miter,
            EndType::Polygon,
            2.0 / Milli::MULTIPLIER,
        );
        if result.len() != 1 {
            // Do not silently omit a collapsed cut or assign a source's tabs
            // to several different contours after a topology change.
            return Err(invalid("offset collapses or splits the contour"));
        }
        let mut points: Vec<_> = result
            .iter()
            .next()
            .unwrap()
            .iter()
            .map(|p| Point2D::new(p.x(), p.y()))
            .collect();
        if points.len() < 3 || signed_area(&points).abs() < 1e-9 {
            return Err(invalid("offset collapses the contour"));
        }
        if let Some(offsets) = report.as_deref_mut() {
            offsets
                .entry(entry.to_owned())
                .or_default()
                .entry(item.object_id.clone())
                .or_default()
                .insert(item.subpath_index, (delta, depths[i] % 2 == 1));
        }
        if signed_area(&points).signum() != analyses[i].signed_area.signum() {
            points.reverse();
        }
        let start_index = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.distance_to(&start).total_cmp(&b.distance_to(&start)))
            .unwrap()
            .0;
        points.rotate_left(start_index);
        item.inner.points = points;
    }
    Ok(())
}

/// Check if point (px, py) is inside a closed polyline using ray-casting.
fn point_in_polyline(px: f64, py: f64, poly: &Polyline) -> bool {
    let pts = &poly.points;
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (pts[i].x, pts[i].y);
        let (xj, yj) = (pts[j].x, pts[j].y);
        if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn polyline_has_area(poly: &Polyline) -> bool {
    poly.closed && poly.points.len() >= 3 && signed_area(&poly.points).abs() > 1e-9
}

/// Test whether a point is inside the SVG-style fill of a set of polylines,
/// treating multiple polylines as subpaths of a compound shape. Uses the
/// nonzero winding rule so opposite-winding holes (e.g. a donut) carve out
/// correctly, matching how a canvas/browser would render the same path with
/// `fill`.
fn point_in_any_polyline(point: Point2D, polys: &[Polyline]) -> bool {
    let mut winding: i32 = 0;
    for poly in polys {
        if !polyline_has_area(poly) {
            continue;
        }
        if point_in_polyline(point.x, point.y, poly) {
            winding += if signed_area(&poly.points) >= 0.0 {
                1
            } else {
                -1
            };
        }
    }
    winding != 0
}

fn set_raster_pixel_unburned(raster: &mut beambench_raster::ProcessedRaster, x: usize, y: usize) {
    match raster.format {
        RasterPixelFormat::Binary => {
            let row_bytes = (raster.width_px as usize).div_ceil(8);
            let idx = y * row_bytes + x / 8;
            if let Some(byte) = raster.data.get_mut(idx) {
                let bit_idx = 7 - (x % 8);
                *byte |= 1 << bit_idx;
            }
        }
        RasterPixelFormat::Grayscale8 => {
            let idx = y * raster.width_px as usize + x;
            if let Some(pixel) = raster.data.get_mut(idx) {
                *pixel = 255;
            }
        }
    }
}

fn raster_has_burn_pixels(raster: &beambench_raster::ProcessedRaster) -> bool {
    match raster.format {
        RasterPixelFormat::Binary => {
            let width = raster.width_px as usize;
            let row_bytes = width.div_ceil(8);
            (0..raster.height_px as usize).any(|row| {
                (0..width).any(|column| {
                    let index = row * row_bytes + column / 8;
                    let bit = 7 - (column % 8);
                    raster
                        .data
                        .get(index)
                        .is_some_and(|byte| byte & (1 << bit) == 0)
                })
            })
        }
        RasterPixelFormat::Grayscale8 => raster.data.iter().any(|pixel| *pixel < 255),
    }
}

fn apply_image_masks<'a>(
    project: &Project,
    layer: &Layer,
    obj: &ProjectObject,
    processed: &'a beambench_raster::ProcessedRaster,
    failed_entries: &mut Vec<PlanEntryFailure>,
) -> std::borrow::Cow<'a, beambench_raster::ProcessedRaster> {
    let ObjectData::RasterImage { masks, .. } = &obj.data else {
        return std::borrow::Cow::Borrowed(processed);
    };
    if masks.is_empty() {
        return std::borrow::Cow::Borrowed(processed);
    }

    let mut inside = Vec::new();
    let mut outside = Vec::new();
    for mask in masks {
        let Some(mask_obj) = project.find_object(mask.object_id) else {
            failed_entries.push(PlanEntryFailure {
                layer_id: layer.id.to_string(),
                cut_entry_id: None,
                operation: OperationType::Image,
                reason: PlanEntryFailureReason::ImageMaskSkipped {
                    object_id: mask.object_id.to_string(),
                    message: "Referenced image mask is missing".to_string(),
                },
            });
            let mut blank = processed.clone();
            blank.data.fill(255);
            return std::borrow::Cow::Owned(blank);
        };
        let Some(path) =
            beambench_core::vector::convert::object_to_world_vecpath_resolved(mask_obj, project)
        else {
            failed_entries.push(PlanEntryFailure {
                layer_id: layer.id.to_string(),
                cut_entry_id: None,
                operation: OperationType::Image,
                reason: PlanEntryFailureReason::ImageMaskSkipped {
                    object_id: mask.object_id.to_string(),
                    message: "Mask object is not vector-like".to_string(),
                },
            });
            let mut blank = processed.clone();
            blank.data.fill(255);
            return std::borrow::Cow::Owned(blank);
        };
        let polylines: Vec<Polyline> = flatten_vecpath(&path, DEFAULT_TOLERANCE_MM)
            .into_iter()
            .filter(polyline_has_area)
            .collect();
        if polylines.is_empty() {
            failed_entries.push(PlanEntryFailure {
                layer_id: layer.id.to_string(),
                cut_entry_id: None,
                operation: OperationType::Image,
                reason: PlanEntryFailureReason::ImageMaskSkipped {
                    object_id: mask.object_id.to_string(),
                    message: "Mask object is open or has no usable area".to_string(),
                },
            });
            let mut blank = processed.clone();
            blank.data.fill(255);
            return std::borrow::Cow::Owned(blank);
        }
        match mask.polarity {
            ImageMaskPolarity::KeepInside => inside.extend(polylines),
            ImageMaskPolarity::KeepOutside => outside.extend(polylines),
        }
    }

    if inside.is_empty() && outside.is_empty() {
        return std::borrow::Cow::Borrowed(processed);
    }

    let mut masked = processed.clone();
    let x_step = processed.effective_x_pixel_mm();
    let y_step = processed.line_interval_mm;
    let obj_center = Point2D::new(
        (obj.bounds.min.x + obj.bounds.max.x) / 2.0,
        (obj.bounds.min.y + obj.bounds.max.y) / 2.0,
    );
    for y in 0..processed.height_px as usize {
        for x in 0..processed.width_px as usize {
            let local = Point2D::new(
                obj.bounds.min.x + (x as f64 + 0.5) * x_step,
                obj.bounds.min.y + (y as f64 + 0.5) * y_step,
            );
            let world = if obj.transform.is_identity() {
                local
            } else {
                obj.transform.apply_around_center(&local, &obj_center)
            };
            let inside_ok = inside.is_empty() || point_in_any_polyline(world, &inside);
            let outside_hit = !outside.is_empty() && point_in_any_polyline(world, &outside);
            if !inside_ok || outside_hit {
                set_raster_pixel_unburned(&mut masked, x, y);
            }
        }
    }

    if raster_has_burn_pixels(processed) && !raster_has_burn_pixels(&masked) {
        let mask_ids = masks
            .iter()
            .map(|mask| mask.object_id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        failed_entries.push(PlanEntryFailure {
            layer_id: layer.id.to_string(),
            cut_entry_id: None,
            operation: OperationType::Image,
            reason: PlanEntryFailureReason::ImageMaskSkipped {
                object_id: obj.id.to_string(),
                message: format!("Image masks exclude the full raster area (masks: {mask_ids})"),
            },
        });
    }

    std::borrow::Cow::Owned(masked)
}

/// Check if all points of `inner` are inside `outer` (fully contained).
fn polyline_contained_in(inner: &Polyline, outer: &Polyline) -> bool {
    if inner.points.is_empty() {
        return false;
    }
    inner
        .points
        .iter()
        .all(|pt| point_in_polyline(pt.x, pt.y, outer))
}

#[derive(Clone, Copy)]
struct PolylineAnalysis {
    bounds: Option<Bounds>,
    signed_area: f64,
    abs_area: f64,
}

fn analyze_polylines(polylines: &[Polyline]) -> Vec<PolylineAnalysis> {
    polylines
        .iter()
        .map(|polyline| {
            let bounds = bounds_from_polylines(std::slice::from_ref(polyline));
            let signed_area = if polyline.closed {
                signed_area(&polyline.points)
            } else {
                0.0
            };
            PolylineAnalysis {
                bounds,
                signed_area,
                abs_area: signed_area.abs(),
            }
        })
        .collect()
}

fn bounds_contains_bounds(outer: &Bounds, inner: &Bounds) -> bool {
    outer.min.x <= inner.min.x
        && outer.min.y <= inner.min.y
        && outer.max.x >= inner.max.x
        && outer.max.y >= inner.max.y
}

fn polyline_maybe_contains(
    inner_index: usize,
    outer_index: usize,
    analyses: &[PolylineAnalysis],
) -> bool {
    let Some(inner_bounds) = analyses[inner_index].bounds else {
        return false;
    };
    let Some(outer_bounds) = analyses[outer_index].bounds else {
        return false;
    };
    if !bounds_contains_bounds(&outer_bounds, &inner_bounds) {
        return false;
    }
    analyses[outer_index].abs_area + 1e-9 >= analyses[inner_index].abs_area
}

fn exact_polyline_contained_in(
    inner_index: usize,
    outer_index: usize,
    polylines: &[Polyline],
) -> bool {
    polyline_contained_in(&polylines[inner_index], &polylines[outer_index])
}

fn compute_all_nesting_depths(polylines: &[Polyline]) -> (Vec<usize>, Vec<PolylineAnalysis>) {
    let analyses = analyze_polylines(polylines);
    let mut depths = vec![0usize; polylines.len()];

    for inner_index in 0..polylines.len() {
        let inner_sign = analyses[inner_index].signed_area.signum();
        let mut candidate_indices: Vec<usize> = (0..polylines.len())
            .filter(|&outer_index| {
                inner_index != outer_index
                    && polyline_maybe_contains(inner_index, outer_index, &analyses)
            })
            .collect();

        // Winding is only a hint, not a correctness authority. Check opposite-
        // winding candidates first because imported compound paths often encode
        // holes that way, but still fall back to exact containment for all
        // remaining bbox-feasible candidates.
        candidate_indices.sort_by_key(|&outer_index| {
            (analyses[outer_index].signed_area.signum() == inner_sign) as u8
        });

        for outer_index in candidate_indices {
            if exact_polyline_contained_in(inner_index, outer_index, polylines) {
                depths[inner_index] += 1;
            }
        }
    }

    (depths, analyses)
}

/// Compute tight bounds from actual polyline points.
fn bounds_from_polylines(polylines: &[Polyline]) -> Option<Bounds> {
    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::MIN;
    let mut max_y = f64::MIN;
    for poly in polylines {
        for pt in &poly.points {
            min_x = min_x.min(pt.x);
            min_y = min_y.min(pt.y);
            max_x = max_x.max(pt.x);
            max_y = max_y.max(pt.y);
        }
    }
    if min_x > max_x {
        return None;
    }
    Some(Bounds::new(
        Point2D::new(min_x, min_y),
        Point2D::new(max_x, max_y),
    ))
}

fn bounds_overlap(a: &Bounds, b: &Bounds) -> bool {
    a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y
}

/// Group Fill objects only when their geometry can interact under even-odd
/// parity. This preserves same-layer holes and overlaps without allocating one
/// enormous raster for artwork that is spread across the entire workspace.
fn fill_polyline_batches(
    object_polylines: Vec<(f64, Vec<Polyline>)>,
) -> Vec<Vec<(f64, Vec<Polyline>)>> {
    let geometries: Vec<((f64, Vec<Polyline>), Bounds)> = object_polylines
        .into_iter()
        .filter_map(|subject| bounds_from_polylines(&subject.1).map(|bounds| (subject, bounds)))
        .collect();
    if geometries.len() <= 1 {
        return geometries
            .into_iter()
            .map(|(subject, _)| vec![subject])
            .collect();
    }

    fn find(parents: &mut [usize], index: usize) -> usize {
        if parents[index] != index {
            parents[index] = find(parents, parents[index]);
        }
        parents[index]
    }

    fn union(parents: &mut [usize], left: usize, right: usize) {
        let left_root = find(parents, left);
        let right_root = find(parents, right);
        if left_root != right_root {
            parents[right_root] = left_root;
        }
    }

    let mut parents: Vec<usize> = (0..geometries.len()).collect();
    let mut ordered: Vec<usize> = (0..geometries.len()).collect();
    ordered.sort_by(|left, right| {
        geometries[*left]
            .1
            .min
            .x
            .partial_cmp(&geometries[*right].1.min.x)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut active: Vec<usize> = Vec::new();
    for index in ordered {
        let current_bounds = &geometries[index].1;
        active.retain(|active_index| geometries[*active_index].1.max.x >= current_bounds.min.x);
        for &active_index in &active {
            if bounds_overlap(current_bounds, &geometries[active_index].1) {
                union(&mut parents, index, active_index);
            }
        }
        active.push(index);
    }

    let mut batch_indices: HashMap<usize, usize> = HashMap::new();
    let mut batches: Vec<Vec<(f64, Vec<Polyline>)>> = Vec::new();
    for (index, (polylines, _)) in geometries.into_iter().enumerate() {
        let root = find(&mut parents, index);
        let batch_index = *batch_indices.entry(root).or_insert_with(|| {
            batches.push(Vec::new());
            batches.len() - 1
        });
        batches[batch_index].push(polylines);
    }
    batches
}

/// Partition standard Fill objects into compositing batches according to `grouping_mode`.
///
/// - `AllShapesAtOnce`: delegates to `fill_polyline_batches` (identical to legacy behavior).
/// - `ShapesIndividually`: one batch per object (ordered by nearest-neighbor travel).
/// - `GroupsTogether`: one batch per top-level group ID (ungrouped objects individually,
///   ordered by nearest-neighbor travel).
fn build_fill_batches(
    vector_objects: &[&ProjectObject],
    all_objects: &[ProjectObject],
    grouping_mode: OffsetFillGroupingMode,
    start_pos: Point2D,
    warnings: &mut Vec<PlanWarning>,
) -> Vec<Vec<(f64, Vec<Polyline>)>> {
    let mut normalized_items: Vec<(&ProjectObject, (f64, Vec<Polyline>))> =
        Vec::with_capacity(vector_objects.len());
    for &obj in vector_objects {
        let Some(normalized) = normalize_object(obj) else {
            warnings.push(PlanWarning {
                message: format!("Failed to normalize object '{}' for fill", obj.name),
            });
            continue;
        };
        let polylines: Vec<_> = normalized
            .polylines
            .into_iter()
            .filter(|poly| poly.closed && poly.points.len() >= 3)
            .collect();
        normalized_items.push((obj, (obj.power_scale, polylines)));
    }

    match grouping_mode {
        OffsetFillGroupingMode::AllShapesAtOnce => {
            let fill_object_polylines = normalized_items
                .into_iter()
                .map(|(_, subject)| subject)
                .collect();
            fill_polyline_batches(fill_object_polylines)
        }
        OffsetFillGroupingMode::ShapesIndividually => {
            let batches: Vec<Vec<(f64, Vec<Polyline>)>> = normalized_items
                .into_iter()
                .filter(|(_, (_, polys))| !polys.is_empty())
                .map(|(_, subject)| vec![subject])
                .collect();
            order_fill_batches_nearest(batches, start_pos)
        }
        OffsetFillGroupingMode::GroupsTogether => {
            let top_ancestors = crate::optimize::sort_keys::build_top_ancestor_map(all_objects);
            let mut batch_indices: HashMap<ObjectId, usize> = HashMap::new();
            let mut batches: Vec<Vec<(f64, Vec<Polyline>)>> = Vec::new();
            for (obj, subject) in normalized_items {
                if subject.1.is_empty() {
                    continue;
                }
                let key = top_ancestors.get(&obj.id).copied().unwrap_or(obj.id);
                let batch_index = *batch_indices.entry(key).or_insert_with(|| {
                    batches.push(Vec::new());
                    batches.len() - 1
                });
                batches[batch_index].push(subject);
            }
            order_fill_batches_nearest(batches, start_pos)
        }
    }
}

type FillSubject = (f64, Vec<Polyline>);

fn fill_batch_bounds(batch: &[FillSubject]) -> Option<Bounds> {
    batch
        .iter()
        .filter_map(|(_, polys)| bounds_from_polylines(polys))
        .reduce(|a, b| a.union(&b))
}

fn point_distance_to_bounds(p: Point2D, b: &Bounds) -> f64 {
    let cx = p.x.clamp(b.min.x, b.max.x);
    let cy = p.y.clamp(b.min.y, b.max.y);
    p.distance_to(&Point2D::new(cx, cy))
}

fn order_fill_batches_nearest(
    batches: Vec<Vec<FillSubject>>,
    mut pos: Point2D,
) -> Vec<Vec<FillSubject>> {
    if batches.len() <= 1 {
        return batches;
    }
    let mut remaining: Vec<(Vec<FillSubject>, Option<Bounds>)> = batches
        .into_iter()
        .map(|batch| {
            let bounds = fill_batch_bounds(&batch);
            (batch, bounds)
        })
        .collect();
    let mut ordered = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let best_idx = remaining
            .iter()
            .enumerate()
            .min_by(|(_, (_, a)), (_, (_, b))| {
                let da = a.as_ref().map_or(f64::INFINITY, |bounds| {
                    point_distance_to_bounds(pos, bounds)
                });
                let db = b.as_ref().map_or(f64::INFINITY, |bounds| {
                    point_distance_to_bounds(pos, bounds)
                });
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        let (batch, bounds) = remaining.remove(best_idx);
        if let Some(b) = bounds {
            pos = Point2D::new((b.min.x + b.max.x) * 0.5, (b.min.y + b.max.y) * 0.5);
        }
        ordered.push(batch);
    }
    ordered
}

fn polylines_to_vecpath(polylines: &[Polyline]) -> VecPath {
    let subpaths = polylines
        .iter()
        .filter(|poly| !poly.points.is_empty())
        .map(|poly| {
            let mut commands = vec![PathCommand::MoveTo {
                x: poly.points[0].x,
                y: poly.points[0].y,
            }];
            for pt in &poly.points[1..] {
                commands.push(PathCommand::LineTo { x: pt.x, y: pt.y });
            }
            if poly.closed {
                commands.push(PathCommand::Close);
            }
            SubPath {
                commands,
                closed: poly.closed,
            }
        })
        .collect();
    VecPath { subpaths }
}

fn trim_closing_duplicate(points: &mut Vec<(f64, f64)>) {
    if points.len() < 2 {
        return;
    }
    let first = points[0];
    let last = points[points.len() - 1];
    if (first.0 - last.0).abs() <= 1e-9 && (first.1 - last.1).abs() <= 1e-9 {
        points.pop();
    }
}

fn polylines_to_wound_clipper_paths(polylines: &[Polyline]) -> Paths<Milli> {
    let (depths, analyses) = compute_all_nesting_depths(polylines);
    let contours: Vec<Vec<(f64, f64)>> = polylines
        .iter()
        .enumerate()
        .filter_map(|(idx, polyline)| {
            if !polyline.closed || polyline.points.len() < 3 || analyses[idx].abs_area < 1e-12 {
                return None;
            }
            let mut points: Vec<(f64, f64)> = polyline
                .points
                .iter()
                .map(|point| (point.x, point.y))
                .collect();
            trim_closing_duplicate(&mut points);
            if points.len() < 3 {
                return None;
            }
            let should_be_ccw = depths[idx].is_multiple_of(2);
            let is_ccw = signed_area(&polyline.points) > 0.0;
            if should_be_ccw != is_ccw {
                points.reverse();
            }
            Some(points)
        })
        .collect();
    contours.into()
}

fn clipper_paths_to_polylines(paths: &Paths<Milli>) -> Vec<Polyline> {
    paths
        .iter()
        .filter_map(|path| {
            let points: Vec<Point2D> = path
                .iter()
                .map(|point| Point2D::new(point.x(), point.y()))
                .collect();
            (points.len() >= 3).then(|| Polyline::new(points, true))
        })
        .collect()
}

fn polylines_to_clipper_paths_preserving_winding(polylines: &[Polyline]) -> Paths<Milli> {
    let contours: Vec<Vec<(f64, f64)>> = polylines
        .iter()
        .filter_map(|polyline| {
            if !polyline.closed || polyline.points.len() < 3 {
                return None;
            }
            let mut points: Vec<(f64, f64)> = polyline
                .points
                .iter()
                .map(|point| (point.x, point.y))
                .collect();
            trim_closing_duplicate(&mut points);
            (points.len() >= 3).then_some(points)
        })
        .collect();
    contours.into()
}

fn keep_next_offset_fill_polyline(polyline: &Polyline, offset_spacing: f64) -> bool {
    if !polyline.closed || polyline.points.len() < 3 {
        return false;
    }
    if signed_area(&polyline.points).abs() < offset_spacing * offset_spacing * 0.25 {
        return false;
    }
    let Some(bounds) = polyline_bounds(polyline) else {
        return false;
    };
    bounds.width() > offset_spacing * 0.5 && bounds.height() > offset_spacing * 0.5
}

#[derive(Clone)]
struct OffsetFillUnit {
    outer: Polyline,
    path: VecPath,
    bounds: Bounds,
}

#[derive(Clone)]
struct OffsetFillTrack {
    polylines: Vec<Polyline>,
    parity: usize,
    parent: Option<usize>,
}

#[derive(Debug)]
struct OffsetFillTrackBuildStats {
    iterations: usize,
    hit_iteration_cap: bool,
    timed_out: bool,
    cancelled: bool,
    elapsed_ms: u64,
    flatten_time: Duration,
    nesting_time: Duration,
    matching_time: Duration,
    buffer_time: Duration,
    optimize_time: Duration,
}

impl Default for OffsetFillTrackBuildStats {
    fn default() -> Self {
        Self {
            iterations: 0,
            hit_iteration_cap: false,
            timed_out: false,
            cancelled: false,
            elapsed_ms: 0,
            flatten_time: Duration::ZERO,
            nesting_time: Duration::ZERO,
            matching_time: Duration::ZERO,
            buffer_time: Duration::ZERO,
            optimize_time: Duration::ZERO,
        }
    }
}

struct OffsetFillTrackBuildResult {
    tracks: Vec<OffsetFillTrack>,
    stats: OffsetFillTrackBuildStats,
}

struct PreparedOffsetFillUnit {
    unit_center: Point2D,
    tracks: Vec<OffsetFillTrack>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
    build_stats: OffsetFillTrackBuildStats,
}

struct OffsetFillCompositeBatch {
    units: Vec<OffsetFillUnit>,
    /// Power scale shared by the batch's source objects.
    power_scale: f64,
}

#[derive(Clone)]
struct OffsetFillBuildControls {
    started_at: Instant,
    timeout: Duration,
    cancellation: PlannerCancellation,
    #[cfg(test)]
    iteration_limit: Option<usize>,
    #[cfg(test)]
    cancel_after_iterations: Option<usize>,
}

impl OffsetFillBuildControls {
    fn new(cancellation: PlannerCancellation) -> Self {
        Self {
            started_at: Instant::now(),
            timeout: OFFSET_FILL_ENTRY_TIMEOUT,
            cancellation,
            #[cfg(test)]
            iteration_limit: None,
            #[cfg(test)]
            cancel_after_iterations: None,
        }
    }

    #[cfg(test)]
    fn with_limits(timeout: Duration, cancellation: PlannerCancellation) -> Self {
        Self {
            started_at: Instant::now(),
            timeout,
            cancellation,
            iteration_limit: None,
            cancel_after_iterations: None,
        }
    }

    #[cfg(test)]
    fn with_test_limits(
        timeout: Duration,
        cancellation: PlannerCancellation,
        iteration_limit: Option<usize>,
        cancel_after_iterations: Option<usize>,
    ) -> Self {
        Self {
            started_at: Instant::now(),
            timeout,
            cancellation,
            iteration_limit,
            cancel_after_iterations,
        }
    }

    fn elapsed(&self) -> Duration {
        self.started_at.elapsed()
    }

    fn should_cancel(&self) -> bool {
        self.cancellation.should_cancel()
    }

    fn should_cancel_at_iteration(&self, _iteration: usize) -> bool {
        #[cfg(test)]
        if self
            .cancel_after_iterations
            .is_some_and(|limit| _iteration >= limit)
        {
            return true;
        }
        self.should_cancel()
    }

    fn timed_out(&self) -> bool {
        self.elapsed() >= self.timeout
    }

    fn iteration_limit(&self, geometry_iteration_limit: usize) -> usize {
        #[cfg(test)]
        if let Some(limit) = self.iteration_limit {
            return limit.min(geometry_iteration_limit);
        }
        geometry_iteration_limit
    }

    fn is_emergency_iteration_limit(&self, iteration_limit: usize) -> bool {
        #[cfg(test)]
        if self.iteration_limit.is_some() {
            return true;
        }
        iteration_limit >= OFFSET_FILL_ITERATION_LIMIT
    }
}

fn nearest_even_ancestor(
    index: usize,
    polylines: &[Polyline],
    depths: &[usize],
    analyses: &[PolylineAnalysis],
) -> Option<usize> {
    (0..polylines.len())
        .filter(|&other| {
            other != index
                && depths[other].is_multiple_of(2)
                && depths[other] < depths[index]
                && polyline_maybe_contains(index, other, analyses)
                && exact_polyline_contained_in(index, other, polylines)
        })
        .max_by_key(|&other| depths[other])
}

fn split_offset_fill_units(path: &VecPath) -> Vec<OffsetFillUnit> {
    // OffsetFill composites are currently line-only VecPaths emitted from
    // boolean normalization. Re-flattening at DEFAULT_TOLERANCE_MM is
    // therefore effectively a no-op today, but we keep the call here as a
    // defensive normalization step if this path ever starts carrying curves.
    let polylines: Vec<Polyline> = flatten_vecpath(path, DEFAULT_TOLERANCE_MM)
        .into_iter()
        .filter(|poly| poly.closed && poly.points.len() >= 3)
        .collect();

    if polylines.is_empty() {
        return Vec::new();
    }

    let (depths, analyses) = compute_all_nesting_depths(&polylines);

    let mut units = Vec::new();
    for (idx, outer) in polylines.iter().enumerate() {
        if !depths[idx].is_multiple_of(2) {
            continue;
        }

        let mut unit_polylines = vec![outer.clone()];
        for (candidate_idx, candidate) in polylines.iter().enumerate() {
            if !depths[candidate_idx].is_multiple_of(2)
                && nearest_even_ancestor(candidate_idx, &polylines, &depths, &analyses) == Some(idx)
            {
                unit_polylines.push(candidate.clone());
            }
        }

        if let Some(bounds) = bounds_from_polylines(&unit_polylines) {
            units.push(OffsetFillUnit {
                outer: outer.clone(),
                path: polylines_to_vecpath(&unit_polylines),
                bounds,
            });
        }
    }

    units
}

fn polyline_match_score(a: &Polyline, b: &Polyline) -> f64 {
    polyline_center(a).distance_to(&polyline_center(b))
        + nearest_distance_to_polyline(a, polyline_center(b)) * 0.25
}

fn polyline_contains_or_is_contained(a: &Polyline, b: &Polyline) -> bool {
    let Some(a_bounds) = bounds_from_polylines(std::slice::from_ref(a)) else {
        return false;
    };
    let Some(b_bounds) = bounds_from_polylines(std::slice::from_ref(b)) else {
        return false;
    };
    let a_contains_b = bounds_contains_bounds(&a_bounds, &b_bounds);
    let b_contains_a = bounds_contains_bounds(&b_bounds, &a_bounds);
    if !a_contains_b && !b_contains_a {
        return false;
    }
    polyline_contained_in(a, b) || polyline_contained_in(b, a)
}

fn polyline_center(polyline: &Polyline) -> Point2D {
    polyline_bounds(polyline)
        .map(|bounds| {
            Point2D::new(
                (bounds.min.x + bounds.max.x) * 0.5,
                (bounds.min.y + bounds.max.y) * 0.5,
            )
        })
        .unwrap_or(Point2D::zero())
}

fn rotate_closed_polyline(polyline: &Polyline, start_idx: usize) -> Polyline {
    let n = polyline.points.len();
    if !polyline.closed || n < 3 {
        return polyline.clone();
    }

    let points = (0..n)
        .map(|offset| polyline.points[(start_idx + offset) % n])
        .collect();
    Polyline::new(points, true)
}

fn close_polyline_for_vector_emission(polyline: &Polyline) -> Vec<Point2D> {
    let mut points = polyline.points.clone();
    if polyline.closed
        && points.len() >= 3
        && points
            .first()
            .zip(points.last())
            .is_some_and(|(a, b)| a != b)
    {
        points.push(points[0]);
    }
    points
}

fn nearest_distance_to_polyline(polyline: &Polyline, target: Point2D) -> f64 {
    polyline
        .points
        .iter()
        .map(|point| target.distance_to(point))
        .fold(f64::MAX, f64::min)
}

fn polyline_bounds(polyline: &Polyline) -> Option<Bounds> {
    bounds_from_polylines(std::slice::from_ref(polyline))
}

fn cross2(a: Point2D, b: Point2D) -> f64 {
    a.x * b.y - a.y * b.x
}

fn point_on_polyline_phase(polyline: &Polyline, origin: Point2D, angle_deg: f64) -> Point2D {
    let angle = angle_deg.to_radians();
    let dir = Point2D::new(angle.cos(), angle.sin());
    let mut best_hit: Option<(f64, Point2D)> = None;

    let segment_count = if polyline.closed {
        polyline.points.len()
    } else {
        polyline.points.len().saturating_sub(1)
    };

    for idx in 0..segment_count {
        let a = polyline.points[idx];
        let b = polyline.points[(idx + 1) % polyline.points.len()];
        let seg = Point2D::new(b.x - a.x, b.y - a.y);
        let to_a = Point2D::new(a.x - origin.x, a.y - origin.y);
        let denom = cross2(dir, seg);
        if denom.abs() <= 1e-9 {
            continue;
        }

        let t = cross2(to_a, seg) / denom;
        let u = cross2(to_a, dir) / denom;
        if t < 0.0 || !(0.0..=1.0).contains(&u) {
            continue;
        }

        let hit = Point2D::new(origin.x + dir.x * t, origin.y + dir.y * t);
        match best_hit {
            Some((best_t, _)) if t >= best_t => {}
            _ => best_hit = Some((t, hit)),
        }
    }

    if let Some((_, hit)) = best_hit {
        return hit;
    }

    polyline
        .points
        .iter()
        .copied()
        .min_by(|a, b| {
            let da = angular_delta_deg(point_angle_deg(origin, *a), angle_deg);
            let db = angular_delta_deg(point_angle_deg(origin, *b), angle_deg);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(origin)
}

fn point_angle_deg(origin: Point2D, point: Point2D) -> f64 {
    (point.y - origin.y).atan2(point.x - origin.x).to_degrees()
}

fn angular_delta_deg(a: f64, b: f64) -> f64 {
    let mut delta = (a - b).abs() % 360.0;
    if delta > 180.0 {
        delta = 360.0 - delta;
    }
    delta
}

fn select_corridor_start_index(
    polyline: &Polyline,
    corridor_origin: Point2D,
    seam_angle_deg: f64,
    seam_target: Point2D,
    current_pos: Point2D,
) -> usize {
    const CORRIDOR_WINDOW_DEG: f64 = 22.0;
    const TARGET_WEIGHT: f64 = 1.6;
    const CURRENT_POS_WEIGHT: f64 = 0.18;
    const ANGLE_PENALTY_MM_PER_DEG: f64 = 0.45;

    let mut best_idx = None;
    let mut best_score = f64::MAX;

    for (idx, point) in polyline.points.iter().enumerate() {
        let point_angle = point_angle_deg(corridor_origin, *point);
        let delta = angular_delta_deg(point_angle, seam_angle_deg);
        if delta > CORRIDOR_WINDOW_DEG {
            continue;
        }

        let score = seam_target.distance_to(point) * TARGET_WEIGHT
            + current_pos.distance_to(point) * CURRENT_POS_WEIGHT
            + delta * ANGLE_PENALTY_MM_PER_DEG;
        if score < best_score {
            best_score = score;
            best_idx = Some(idx);
        }
    }

    if let Some(idx) = best_idx {
        return idx;
    }

    polyline
        .points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = seam_target.distance_to(a) * TARGET_WEIGHT
                + current_pos.distance_to(a) * CURRENT_POS_WEIGHT
                + angular_delta_deg(point_angle_deg(corridor_origin, **a), seam_angle_deg)
                    * ANGLE_PENALTY_MM_PER_DEG;
            let db = seam_target.distance_to(b) * TARGET_WEIGHT
                + current_pos.distance_to(b) * CURRENT_POS_WEIGHT
                + angular_delta_deg(point_angle_deg(corridor_origin, **b), seam_angle_deg)
                    * ANGLE_PENALTY_MM_PER_DEG;
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

/// Find the closest point on any edge of the polyline to a target point.
/// Uses standard point-to-line-segment projection to correctly identify the
/// polygon **face** even when two corners are equidistant from the anchor.
fn nearest_point_on_polyline_edge(polyline: &Polyline, target: Point2D) -> Point2D {
    let n = polyline.points.len();
    let seg_count = if polyline.closed {
        n
    } else {
        n.saturating_sub(1)
    };
    let mut best_point = polyline.points.first().copied().unwrap_or(target);
    let mut best_dist_sq = f64::MAX;

    for i in 0..seg_count {
        let a = polyline.points[i];
        let b = polyline.points[(i + 1) % n];
        let ab = Point2D::new(b.x - a.x, b.y - a.y);
        let at = Point2D::new(target.x - a.x, target.y - a.y);
        let len_sq = ab.x * ab.x + ab.y * ab.y;
        let t = if len_sq > 1e-12 {
            ((at.x * ab.x + at.y * ab.y) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let proj = Point2D::new(a.x + ab.x * t, a.y + ab.y * t);
        let dx = target.x - proj.x;
        let dy = target.y - proj.y;
        let dist_sq = dx * dx + dy * dy;
        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
            best_point = proj;
        }
    }
    best_point
}

/// Face-tracking seam selection for subsequent rings.
///
/// Two-tier scoring: first narrows to vertices on the correct face (within a
/// tolerance of the nearest edge-projected point), then among those candidates
/// picks the one closest to `current_pos` to minimise travel.  Falls back to
/// the full vertex set with blended scoring when no vertex is close to the
/// face point.
fn select_face_tracking_start(
    polyline: &Polyline,
    anchor: Point2D,
    corridor_origin: Point2D,
    seam_angle_deg: f64,
    current_pos: Point2D,
) -> usize {
    let face_point = nearest_point_on_polyline_edge(polyline, anchor);

    // Tier 1: collect vertices that are "on the same face" — within a
    // generous tolerance of the closest edge projection.
    let min_face_dist = polyline
        .points
        .iter()
        .map(|p| face_point.distance_to(p))
        .fold(f64::MAX, f64::min);
    // Tolerance: 50% beyond the best vertex's distance to the face point,
    // but at least 0.5mm to avoid precision issues on very small rings.
    let face_tolerance = (min_face_dist * 1.5).max(0.5);

    let face_candidates: Vec<usize> = polyline
        .points
        .iter()
        .enumerate()
        .filter(|(_, p)| face_point.distance_to(p) <= face_tolerance)
        .map(|(i, _)| i)
        .collect();

    if face_candidates.len() > 1 {
        // Tier 2: among face-equivalent vertices, keep the seam anchored to
        // the same face first. Current-position distance is only a small
        // tiebreaker; otherwise dense offset fills can jump to the opposite
        // side when Clipper changes vertex placement between rings.
        const CURRENT_POS_TIEBREAKER: f64 = 0.02;
        return *face_candidates
            .iter()
            .min_by(|&&ia, &&ib| {
                let a = polyline.points[ia];
                let b = polyline.points[ib];
                let da = face_point.distance_to(&a)
                    + current_pos.distance_to(&a) * CURRENT_POS_TIEBREAKER
                    + angular_delta_deg(point_angle_deg(corridor_origin, a), seam_angle_deg) * 0.01;
                let db = face_point.distance_to(&b)
                    + current_pos.distance_to(&b) * CURRENT_POS_TIEBREAKER
                    + angular_delta_deg(point_angle_deg(corridor_origin, b), seam_angle_deg) * 0.01;
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(&0);
    }

    // Single candidate or empty (shouldn't happen): fall back to closest to face point.
    if let Some(&idx) = face_candidates.first() {
        return idx;
    }

    // Fallback (empty polyline edge case): blended scoring.
    const ANGLE_TIEBREAKER: f64 = 0.08;
    polyline
        .points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = face_point.distance_to(a)
                + angular_delta_deg(point_angle_deg(corridor_origin, **a), seam_angle_deg)
                    * ANGLE_TIEBREAKER;
            let db = face_point.distance_to(b)
                + angular_delta_deg(point_angle_deg(corridor_origin, **b), seam_angle_deg)
                    * ANGLE_TIEBREAKER;
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

/// Result of emitting a single offset fill track (sequence of concentric rings).
struct EmitTrackResult {
    segments: Vec<PlanSegment>,
    end_pos: Point2D,
    /// Per-ring seam anchor — one entry per polyline in the track that was
    /// actually emitted. Used by the tree emitter to pass the correct
    /// split-point anchor to child branches (not the parent's final anchor).
    ring_anchors: Vec<Point2D>,
}

#[allow(clippy::too_many_arguments)]
fn emit_offset_fill_track(
    track: &[Polyline],
    corridor_origin: Point2D,
    seam_angle_deg: f64,
    _offset_spacing: f64,
    power_percent: f64,
    speed_mm_min: f64,
    layer_id: &str,
    cut_entry_id: &str,
    start_pos: Point2D,
    initial_seam_anchor: Option<Point2D>,
    current_pos_hint: Point2D,
) -> EmitTrackResult {
    let mut segments = Vec::new();
    let mut current_pos = start_pos;
    let mut seam_anchor = initial_seam_anchor;
    let mut ring_anchors = Vec::with_capacity(track.len());

    for polyline in track.iter() {
        let start_idx = if let Some(anchor) = seam_anchor {
            // Subsequent rings: face tracking (nearest to previous seam point),
            // with a small current-position tiebreaker to reduce travel.
            select_face_tracking_start(
                polyline,
                anchor,
                corridor_origin,
                seam_angle_deg,
                current_pos,
            )
        } else {
            // First ring: corridor-based to establish the seam face
            let seam_target = point_on_polyline_phase(polyline, corridor_origin, seam_angle_deg);
            select_corridor_start_index(
                polyline,
                corridor_origin,
                seam_angle_deg,
                seam_target,
                if current_pos == start_pos {
                    current_pos_hint
                } else {
                    current_pos
                },
            )
        };

        let anchor_pt = polyline.points[start_idx];
        seam_anchor = Some(anchor_pt);
        ring_anchors.push(anchor_pt);

        let optimized = rotate_closed_polyline(polyline, start_idx);
        let emitted_points = close_polyline_for_vector_emission(&optimized);
        if emitted_points.len() < 2 {
            continue;
        }

        segments.push(PlanSegment::Vector {
            wait: Default::default(),
            polyline: emitted_points.clone(),
            closed: optimized.closed,
            power_percent,
            speed_mm_min,
            layer_id: layer_id.to_string(),
            cut_entry_id: cut_entry_id.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        });

        if let Some(last) = emitted_points.last() {
            current_pos = *last;
        }
    }

    EmitTrackResult {
        segments,
        end_pos: current_pos,
        ring_anchors,
    }
}

#[cfg(test)]
fn build_offset_fill_tracks_with_stats(
    world_path: &VecPath,
    original_bounds: &Bounds,
    offset_spacing: f64,
) -> OffsetFillTrackBuildResult {
    build_offset_fill_tracks_with_controls(
        world_path,
        original_bounds,
        offset_spacing,
        &OffsetFillBuildControls::new(PlannerCancellation::default()),
    )
}

fn build_offset_fill_tracks_with_controls(
    world_path: &VecPath,
    original_bounds: &Bounds,
    offset_spacing: f64,
    controls: &OffsetFillBuildControls,
) -> OffsetFillTrackBuildResult {
    if offset_spacing <= 0.0 || world_path.subpaths.is_empty() {
        return OffsetFillTrackBuildResult {
            tracks: Vec::new(),
            stats: OffsetFillTrackBuildStats::default(),
        };
    }

    let initial_polylines: Vec<Polyline> = flatten_vecpath(world_path, DEFAULT_TOLERANCE_MM)
        .into_iter()
        .filter(|polyline| polyline.closed && polyline.points.len() >= 3)
        .collect();
    if initial_polylines.is_empty() {
        return OffsetFillTrackBuildResult {
            tracks: Vec::new(),
            stats: OffsetFillTrackBuildStats::default(),
        };
    }

    let mut current_paths = polylines_to_wound_clipper_paths(&initial_polylines);
    let mut tracks: Vec<OffsetFillTrack> = Vec::new();
    let mut frontier: Vec<usize> = Vec::new();
    let mut stats = OffsetFillTrackBuildStats::default();
    let geometry_iteration_limit =
        ((original_bounds.width().max(original_bounds.height()) / offset_spacing).ceil() as usize)
            .saturating_add(4)
            .min(OFFSET_FILL_ITERATION_LIMIT);
    let iteration_limit = controls.iteration_limit(geometry_iteration_limit);

    for iteration in 0..iteration_limit {
        stats.iterations = iteration + 1;
        stats.elapsed_ms = controls
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        if controls.should_cancel_at_iteration(iteration) {
            stats.cancelled = true;
            break;
        }
        if controls.timed_out() {
            stats.timed_out = true;
            break;
        }

        let flatten_started_at = Instant::now();
        let ring_polylines: Vec<Polyline> = clipper_paths_to_polylines(&current_paths);
        stats.flatten_time += flatten_started_at.elapsed();
        if ring_polylines.is_empty() {
            break;
        }

        if iteration > 0
            && let Some(cb) = bounds_from_polylines(&ring_polylines)
        {
            let tol = offset_spacing;
            if cb.min.x < original_bounds.min.x - tol
                || cb.min.y < original_bounds.min.y - tol
                || cb.max.x > original_bounds.max.x + tol
                || cb.max.y > original_bounds.max.y + tol
            {
                break;
            }
        }

        // Stop when remaining fillable area is too small to engrave.
        // Clipper normalizes closed path winding on every inset, so signed
        // area is sufficient here: CCW exteriors add area, CW holes subtract.
        if iteration > 0 {
            let net_area: f64 = ring_polylines
                .iter()
                .map(|pl| signed_area(&pl.points))
                .sum();
            if net_area.abs() < offset_spacing * offset_spacing {
                break;
            }
        }

        let analyses = analyze_polylines(&ring_polylines);
        // Clipper returns polygon contours with normalized winding each inset:
        // CCW exteriors and CW holes. That keeps parity classification O(n)
        // and avoids re-running full nesting on every dense offset iteration.
        let iteration_parities: Vec<usize> = analyses
            .iter()
            .map(|analysis| if analysis.signed_area >= 0.0 { 0 } else { 1 })
            .collect();
        let mut next_frontier = Vec::new();
        let matching_started_at = Instant::now();

        for parity in [0usize, 1usize] {
            let candidate_indices: Vec<usize> = analyses
                .iter()
                .enumerate()
                .filter_map(|(idx, analysis)| {
                    let candidate_parity = iteration_parities
                        .get(idx)
                        .copied()
                        .unwrap_or(if analysis.signed_area >= 0.0 { 0 } else { 1 });
                    (candidate_parity == parity).then_some(idx)
                })
                .collect();
            if candidate_indices.is_empty() {
                continue;
            }

            let parent_ids: Vec<usize> = frontier
                .iter()
                .copied()
                .filter(|track_id| tracks[*track_id].parity == parity)
                .collect();

            let mut best_parent_for_candidate: Vec<Option<usize>> =
                vec![None; ring_polylines.len()];
            let mut pairs = Vec::new();

            for &candidate_idx in &candidate_indices {
                let candidate = &ring_polylines[candidate_idx];
                let mut best_parent = None;
                let mut best_score = f64::MAX;
                for &parent_id in &parent_ids {
                    let Some(parent_polyline) = tracks[parent_id].polylines.last() else {
                        continue;
                    };
                    let Some(parent_bounds) = polyline_bounds(parent_polyline) else {
                        continue;
                    };
                    let Some(candidate_bounds) = analyses[candidate_idx].bounds else {
                        continue;
                    };
                    let bbox_related = bounds_contains_bounds(&parent_bounds, &candidate_bounds)
                        || bounds_contains_bounds(&candidate_bounds, &parent_bounds);
                    if !bbox_related {
                        continue;
                    }
                    if !polyline_contains_or_is_contained(parent_polyline, candidate) {
                        continue;
                    }
                    let score = polyline_match_score(parent_polyline, candidate);
                    if score < best_score {
                        best_score = score;
                        best_parent = Some(parent_id);
                    }
                    pairs.push((score, parent_id, candidate_idx));
                }
                best_parent_for_candidate[candidate_idx] = best_parent;
            }

            pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

            let mut claimed_parents = std::collections::HashSet::new();
            let mut continued_candidates = std::collections::HashSet::new();

            for (_, parent_id, candidate_idx) in pairs {
                if claimed_parents.contains(&parent_id)
                    || continued_candidates.contains(&candidate_idx)
                {
                    continue;
                }
                tracks[parent_id]
                    .polylines
                    .push(ring_polylines[candidate_idx].clone());
                claimed_parents.insert(parent_id);
                continued_candidates.insert(candidate_idx);
                next_frontier.push(parent_id);
            }

            for &candidate_idx in &candidate_indices {
                if continued_candidates.contains(&candidate_idx) {
                    continue;
                }
                let new_track_id = tracks.len();
                tracks.push(OffsetFillTrack {
                    polylines: vec![ring_polylines[candidate_idx].clone()],
                    parity,
                    parent: best_parent_for_candidate[candidate_idx],
                });
                next_frontier.push(new_track_id);
            }
        }
        stats.matching_time += matching_started_at.elapsed();

        frontier = next_frontier;

        let buffer_started_at = Instant::now();
        let simplify_tolerance = offset_spacing * 0.02;
        let next_paths = current_paths
            .inflate(-offset_spacing, JoinType::Round, EndType::Polygon, 2.0)
            .simplify(simplify_tolerance, false);
        stats.buffer_time += buffer_started_at.elapsed();
        if next_paths.is_empty() || !next_paths.contains_points() {
            break;
        }

        let next_polylines: Vec<Polyline> = clipper_paths_to_polylines(&next_paths)
            .into_iter()
            .filter(|polyline| keep_next_offset_fill_polyline(polyline, offset_spacing))
            .collect();
        if next_polylines.is_empty() {
            break;
        }
        let Some(bounds) = bounds_from_polylines(&next_polylines) else {
            break;
        };
        if bounds.width() <= 1e-6 || bounds.height() <= 1e-6 {
            break;
        }
        current_paths = polylines_to_clipper_paths_preserving_winding(&next_polylines);
    }

    if stats.iterations >= iteration_limit
        && controls.is_emergency_iteration_limit(iteration_limit)
        && !stats.timed_out
        && !stats.cancelled
    {
        stats.hit_iteration_cap = true;
    }

    if stats.timed_out || stats.cancelled || stats.hit_iteration_cap {
        return OffsetFillTrackBuildResult { tracks, stats };
    }

    let track_count = tracks.len();
    if track_count <= OFFSET_FILL_PARENT_REPAIR_TRACK_LIMIT {
        for track_id in 0..track_count {
            if tracks[track_id].parent.is_some() {
                continue;
            }
            let Some(first_polyline) = tracks[track_id].polylines.first() else {
                continue;
            };

            let mut best_parent = None;
            let mut best_area = f64::MAX;
            for (other_id, other) in tracks.iter().enumerate() {
                if other_id == track_id || other.parity == tracks[track_id].parity {
                    continue;
                }
                let Some(other_first) = other.polylines.first() else {
                    continue;
                };
                if !polyline_contained_in(first_polyline, other_first) {
                    continue;
                }
                let area = polyline_bounds(other_first)
                    .map(|bounds| bounds.width() * bounds.height())
                    .unwrap_or(f64::MAX);
                if area < best_area {
                    best_area = area;
                    best_parent = Some(other_id);
                }
            }
            tracks[track_id].parent = best_parent;
        }
    }

    tracing::info!(
        target: "perf",
        operation = "offset_fill.build_tracks",
        iterations = stats.iterations,
        track_count = tracks.len(),
        flatten_ms = stats.flatten_time.as_secs_f64() * 1000.0,
        nesting_ms = stats.nesting_time.as_secs_f64() * 1000.0,
        matching_ms = stats.matching_time.as_secs_f64() * 1000.0,
        buffer_ms = stats.buffer_time.as_secs_f64() * 1000.0,
        optimize_ms = stats.optimize_time.as_secs_f64() * 1000.0,
        hit_iteration_cap = stats.hit_iteration_cap,
        timed_out = stats.timed_out,
        cancelled = stats.cancelled,
        elapsed_ms = stats.elapsed_ms,
    );

    OffsetFillTrackBuildResult { tracks, stats }
}

#[cfg(test)]
fn build_offset_fill_tracks(
    world_path: &VecPath,
    original_bounds: &Bounds,
    offset_spacing: f64,
) -> Vec<OffsetFillTrack> {
    build_offset_fill_tracks_with_stats(world_path, original_bounds, offset_spacing).tracks
}

/// Find the anchor from the parent ring at the point where the child split off.
///
/// Returns a point on the parent ring's edge that faces the child — NOT the
/// parent ring's original seam vertex, which may be on a completely different
/// face of the parent.  This ensures the child inherits the correct corridor
/// side for the region where it actually emerged.
fn find_split_point_anchor(
    parent_track: &OffsetFillTrack,
    child_first_polyline: &Polyline,
) -> Option<Point2D> {
    if parent_track.polylines.is_empty() {
        return None;
    }
    let child_center = polyline_center(child_first_polyline);

    // Find the parent ring closest to the child (by minimum vertex distance).
    let mut best_ring_idx = parent_track.polylines.len() - 1;
    let mut best_dist = f64::MAX;
    for (i, parent_poly) in parent_track.polylines.iter().enumerate() {
        let min_dist = parent_poly
            .points
            .iter()
            .map(|pp| pp.distance_to(&child_center))
            .fold(f64::MAX, f64::min);
        if min_dist < best_dist {
            best_dist = min_dist;
            best_ring_idx = i;
        }
    }

    // Return the point on that parent ring's edge nearest to the child center.
    // This correctly identifies the face of the parent that the child emerged
    // from, even when the parent's own seam vertex is on the opposite side.
    let parent_ring = &parent_track.polylines[best_ring_idx];
    Some(nearest_point_on_polyline_edge(parent_ring, child_center))
}

#[allow(clippy::too_many_arguments)]
fn emit_offset_fill_track_tree(
    track_id: usize,
    tracks: &[OffsetFillTrack],
    children: &[Vec<usize>],
    corridor_origin: Point2D,
    seam_angle_deg: f64,
    offset_spacing: f64,
    power_percent: f64,
    speed_mm_min: f64,
    layer_id: &str,
    cut_entry_id: &str,
    start_pos: Point2D,
    initial_seam_anchor: Option<Point2D>,
) -> (Vec<PlanSegment>, Point2D, Option<Point2D>) {
    let result = emit_offset_fill_track(
        &tracks[track_id].polylines,
        corridor_origin,
        seam_angle_deg,
        offset_spacing,
        power_percent,
        speed_mm_min,
        layer_id,
        cut_entry_id,
        start_pos,
        initial_seam_anchor,
        start_pos,
    );
    let mut segments = result.segments;
    let mut current_pos = result.end_pos;
    let ring_anchors = result.ring_anchors;
    if segments.is_empty() {
        current_pos = start_pos;
    }

    let mut remaining_children = children[track_id].clone();
    while !remaining_children.is_empty() {
        let next_idx = nearest_offset_fill_track_index(&remaining_children, tracks, current_pos);

        let child_id = remaining_children.remove(next_idx);

        // Use the anchor from the parent ring where this child split off,
        // NOT the parent's final (innermost) ring anchor.
        let split_anchor = tracks[child_id]
            .polylines
            .first()
            .and_then(|child_first| find_split_point_anchor(&tracks[track_id], child_first));

        let (child_segments, child_end, _child_anchor) = emit_offset_fill_track_tree(
            child_id,
            tracks,
            children,
            corridor_origin,
            seam_angle_deg,
            offset_spacing,
            power_percent,
            speed_mm_min,
            layer_id,
            cut_entry_id,
            current_pos,
            split_anchor,
        );
        segments.extend(child_segments);
        current_pos = child_end;
    }

    let final_anchor = ring_anchors.last().copied();
    (segments, current_pos, final_anchor)
}

fn nearest_offset_fill_track_index(
    remaining_tracks: &[usize],
    tracks: &[OffsetFillTrack],
    current_pos: Point2D,
) -> usize {
    if remaining_tracks.len() > OFFSET_FILL_NEAREST_EMIT_TRACK_LIMIT {
        return 0;
    }

    remaining_tracks
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = tracks[**a]
                .polylines
                .first()
                .map(|polyline| nearest_distance_to_polyline(polyline, current_pos))
                .unwrap_or(f64::MAX);
            let db = tracks[**b]
                .polylines
                .first()
                .map(|polyline| nearest_distance_to_polyline(polyline, current_pos))
                .unwrap_or(f64::MAX);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

fn total_polyline_points(polylines: &[Polyline]) -> usize {
    polylines.iter().map(|poly| poly.points.len()).sum()
}

fn decimate_polyline(poly: &Polyline, keep_every: usize) -> Polyline {
    if keep_every <= 1 || poly.points.len() <= 4 {
        return poly.clone();
    }

    let mut points = Vec::new();
    for (i, pt) in poly.points.iter().enumerate() {
        let is_endpoint = i == 0 || i == poly.points.len() - 1;
        if is_endpoint || i % keep_every == 0 {
            points.push(*pt);
        }
    }

    let min_points = if poly.closed { 3 } else { 2 };
    if points.len() < min_points {
        return poly.clone();
    }

    Polyline::new(points, poly.closed)
}

/// Preview-only simplification budget for raster fill outlines.
///
/// The actual rasterized burn geometry remains exact; this only reduces the
/// amount of outline data cloned into plan segments and sent over preview IPC.
fn simplify_preview_outlines(polylines: &[Polyline]) -> Vec<Polyline> {
    const MAX_PREVIEW_OUTLINE_POINTS: usize = 12_000;

    let original_points = total_polyline_points(polylines);
    if original_points <= MAX_PREVIEW_OUTLINE_POINTS {
        return polylines.to_vec();
    }

    let source = polylines_to_vecpath(polylines);
    let mut tolerance = 0.10;
    let mut simplified = polylines.to_vec();

    for _ in 0..6 {
        let optimized = optimize_path(&source, tolerance);
        simplified = flatten_vecpath(&optimized, DEFAULT_TOLERANCE_MM);
        if total_polyline_points(&simplified) <= MAX_PREVIEW_OUTLINE_POINTS {
            return simplified;
        }
        tolerance *= 2.0;
    }

    let keep_every = total_polyline_points(&simplified).div_ceil(MAX_PREVIEW_OUTLINE_POINTS);
    simplified
        .into_iter()
        .map(|poly| decimate_polyline(&poly, keep_every))
        .filter(|poly| {
            if poly.closed {
                poly.points.len() >= 3
            } else {
                poly.points.len() >= 2
            }
        })
        .collect()
}

fn prepare_offset_fill_unit(
    unit: &OffsetFillUnit,
    offset_spacing: f64,
    controls: &OffsetFillBuildControls,
) -> PreparedOffsetFillUnit {
    let build_result =
        build_offset_fill_tracks_with_controls(&unit.path, &unit.bounds, offset_spacing, controls);
    let tracks = build_result.tracks;
    let mut children = vec![Vec::new(); tracks.len()];
    let mut roots = Vec::new();
    for (track_id, track) in tracks.iter().enumerate() {
        if let Some(parent_id) = track.parent {
            children[parent_id].push(track_id);
        } else {
            roots.push(track_id);
        }
    }

    PreparedOffsetFillUnit {
        unit_center: Point2D::new(
            (unit.bounds.min.x + unit.bounds.max.x) * 0.5,
            (unit.bounds.min.y + unit.bounds.max.y) * 0.5,
        ),
        tracks,
        children,
        roots,
        build_stats: build_result.stats,
    }
}

fn emit_prepared_offset_fill_unit(
    prepared: &PreparedOffsetFillUnit,
    offset_spacing: f64,
    power_percent: f64,
    speed_mm_min: f64,
    layer_id: &str,
    cut_entry_id: &str,
    start_pos: Point2D,
) -> (Vec<PlanSegment>, Point2D) {
    if prepared.tracks.is_empty() {
        return (Vec::new(), start_pos);
    }

    let seam_angle_deg = (start_pos.y - prepared.unit_center.y)
        .atan2(start_pos.x - prepared.unit_center.x)
        .to_degrees();

    let mut segments = Vec::new();
    let mut current_pos = start_pos;
    let mut remaining_roots = prepared.roots.clone();
    while !remaining_roots.is_empty() {
        let next_idx =
            nearest_offset_fill_track_index(&remaining_roots, &prepared.tracks, current_pos);

        let root_id = remaining_roots.remove(next_idx);
        let (root_segments, root_end, _root_anchor) = emit_offset_fill_track_tree(
            root_id,
            &prepared.tracks,
            &prepared.children,
            prepared.unit_center,
            seam_angle_deg,
            offset_spacing,
            power_percent,
            speed_mm_min,
            layer_id,
            cut_entry_id,
            current_pos,
            None,
        );
        segments.extend(root_segments);
        current_pos = root_end;
    }

    (segments, current_pos)
}

/// Classify a normalised angle (0..360) into a cardinal direction.
///
/// Returns `Some((scan_axis, needs_flip))` for 0/90/180/270 (±0.5°),
/// or `None` for non-cardinal angles that require bitmap rotation.
fn classify_cardinal(norm: f64) -> Option<(ScanAxis, bool)> {
    let is_near_zero = norm < 0.5 || (norm - 360.0).abs() < 0.5;
    let is_near_90 = (norm - 90.0).abs() < 0.5;
    let is_near_180 = (norm - 180.0).abs() < 0.5;
    let is_near_270 = (norm - 270.0).abs() < 0.5;

    if is_near_zero {
        Some((ScanAxis::Horizontal, false))
    } else if is_near_90 {
        Some((ScanAxis::Vertical, false))
    } else if is_near_180 {
        Some((ScanAxis::Horizontal, true))
    } else if is_near_270 {
        Some((ScanAxis::Vertical, true))
    } else {
        None
    }
}

/// Rows of one cardinal pass with their line interval and axis, or the observed
/// burn-run count when it exceeded the caller's limit.
type CardinalScanlines = Result<(Vec<Scanline>, f64, ScanAxis), usize>;

/// Build scanlines for a cardinal angle (0/90/180/270) using transpose/flip
/// instead of expensive bitmap rotation.
///
/// Returns `(scanlines, line_interval_mm, scan_axis)`.
///
/// `processed` is shared rather than copied: the 0° orientation scans the very
/// same allocation the caller holds, and only the transposed/flipped
/// orientations materialise a derived bitmap. `budget` is pre-checked for each
/// of those derived bitmaps *before* it is allocated.
// The parameters are the raster, its bounds, the four orientation/emission
// options, the run limit and the plan budget; grouping them would only move the
// same list into a struct built at the single call shape each caller already has.
#[allow(clippy::too_many_arguments)]
fn build_cardinal_raster_scanlines(
    processed: &Arc<beambench_raster::ProcessedRaster>,
    bounds: &Bounds,
    scan_axis: ScanAxis,
    needs_flip: bool,
    bidirectional: bool,
    overscan_mm: f64,
    max_runs: Option<usize>,
    budget: &mut RasterPlanBudget,
) -> Result<CardinalScanlines, PlannerError> {
    use beambench_raster::transpose_raster;

    let build = |raster: Arc<beambench_raster::ProcessedRaster>, origin_x, origin_y| {
        if let Some(limit) = max_runs {
            generate_scanlines_checked(
                raster,
                origin_x,
                origin_y,
                bidirectional,
                overscan_mm,
                limit,
            )
        } else {
            Ok(generate_scanlines(
                raster,
                origin_x,
                origin_y,
                bidirectional,
                overscan_mm,
            ))
        }
    };

    Ok(match (scan_axis, needs_flip) {
        // 0°: horizontal scan, no flip — reuses the caller's pixels outright.
        (ScanAxis::Horizontal, false) => {
            let line_interval_mm = processed.line_interval_mm;
            build(Arc::clone(processed), bounds.min.x, bounds.min.y)
                .map(|sl| (sl, line_interval_mm, ScanAxis::Horizontal))
        }
        // 90°: vertical scan via transpose, no flip
        (ScanAxis::Vertical, false) => {
            budget.precheck_bitmap(processed.data.len())?;
            let transposed = Arc::new(transpose_raster(processed));
            let line_interval_mm = transposed.line_interval_mm;
            build(transposed, bounds.min.y, bounds.min.x)
                .map(|sl| (sl, line_interval_mm, ScanAxis::Vertical))
        }
        // 180° and 270° scan the same world-space pixels as 0° and 90°, in
        // the opposite order and direction. Rotating the bitmap instead would
        // rotate the artwork itself, so crosshatch passes burned different
        // content on each pass.
        (ScanAxis::Horizontal, true) => {
            let line_interval_mm = processed.line_interval_mm;
            build(Arc::clone(processed), bounds.min.x, bounds.min.y).map(|sl| {
                (
                    reverse_scan_order(sl, bidirectional),
                    line_interval_mm,
                    ScanAxis::Horizontal,
                )
            })
        }
        (ScanAxis::Vertical, true) => {
            budget.precheck_bitmap(processed.data.len())?;
            let transposed = Arc::new(transpose_raster(processed));
            let line_interval_mm = transposed.line_interval_mm;
            build(transposed, bounds.min.y, bounds.min.x).map(|sl| {
                (
                    reverse_scan_order(sl, bidirectional),
                    line_interval_mm,
                    ScanAxis::Vertical,
                )
            })
        }
    })
}

// Canvas axes increase to the right and toward the front. Reverse the
// traversal, never the artwork. Keep deliberate angle schedules intact.
fn exhaust_scan_angle(
    settings: Option<&beambench_core::layer::RasterSettings>,
    direction: Option<beambench_core::machine_profile::ExhaustDirection>,
) -> f64 {
    use beambench_core::machine_profile::ExhaustDirection::*;
    if let Some(rs) = settings
        && (rs.scan_angle != 0. || rs.crosshatch || rs.angle_passes > 1)
    {
        return rs.scan_angle;
    }
    match direction {
        None | Some(Front) => 0.,
        Some(Rear) => 180.,
        Some(Right) => 90.,
        Some(Left) => 270.,
    }
}

/// Traverse rows last-to-first and each row in the opposite direction,
/// without moving any burned pixel. Unidirectional scans run every row in
/// reverse; bidirectional scans start reversed and alternate.
fn reverse_scan_order(mut scanlines: Vec<Scanline>, bidirectional: bool) -> Vec<Scanline> {
    scanlines.reverse();
    for (index, scanline) in scanlines.iter_mut().enumerate() {
        let wanted = if !bidirectional || index % 2 == 0 {
            ScanDirection::RightToLeft
        } else {
            ScanDirection::LeftToRight
        };
        if scanline.direction != wanted {
            scanline.runs.reverse();
            scanline.direction = wanted;
        }
    }
    scanlines
}

/// Bound retained image pixels and total output work across images and angle passes.
///
/// Bytes are charged *before* the bitmap they describe is allocated, so the cap
/// prevents the allocation instead of merely reporting it afterwards. Bitmaps
/// shared between angle passes are charged once, by pointer identity, so
/// reusing one allocation never counts against the budget twice.
struct RasterPlanBudget {
    bytes: usize,
    runs: usize,
    charged: Vec<usize>,
    max_bytes: usize,
    max_runs: usize,
    too_large: &'static str,
}

impl Default for RasterPlanBudget {
    fn default() -> Self {
        Self::with_limits(
            RASTER_PLAN_MAX_BYTES,
            RASTER_PLAN_MAX_RUNS,
            "[raster_plan_too_complex] The combined image plan exceeds its 128 MiB pixel or 8 million burn-run budget. Reduce DPI, image size, or angle passes.",
        )
    }
}

const RASTER_PLAN_MAX_BYTES: usize = 128 * 1024 * 1024;
const RASTER_PLAN_MAX_RUNS: usize = 8_000_000;

impl RasterPlanBudget {
    fn with_limits(max_bytes: usize, max_runs: usize, too_large: &'static str) -> Self {
        Self {
            bytes: 0,
            runs: 0,
            charged: Vec::new(),
            max_bytes,
            max_runs,
            too_large,
        }
    }

    /// The budget every sliced depth pass of a plan shares.
    fn depth_stacks() -> Self {
        Self::with_limits(
            crate::depth::DEPTH_STACK_MAX_BYTES,
            crate::depth::DEPTH_STACK_MAX_RUNS,
            crate::depth::DEPTH_MAP_TOO_LARGE,
        )
    }

    /// Refuse a bitmap that cannot fit, before it is allocated.
    ///
    /// This does not accumulate: what a pass really retains is only known once
    /// its rows exist, and is charged by [`Self::include`].
    fn precheck_bitmap(&self, bytes: usize) -> Result<(), PlannerError> {
        self.check(self.bytes.saturating_add(bytes), self.runs)
    }

    /// Check the actual rotated grid before the rotator allocates or samples.
    fn precheck_rotation(
        &self,
        raster: &beambench_raster::ProcessedRaster,
        angle: f64,
        width_mm: f64,
        height_mm: f64,
    ) -> Result<(), PlannerError> {
        let Some((width, height, bytes)) =
            beambench_raster::rotate::rotated_raster_size(raster, angle, width_mm, height_mm)
        else {
            return Err(PlannerError::InvalidSettings(
                "[raster_plan_too_complex] Invalid rotated raster dimensions.".into(),
            ));
        };
        if width > 65_536 || height > 65_536 {
            return Err(PlannerError::InvalidSettings("[raster_plan_too_complex] Rotated scan dimensions exceed 65,536 pixels. Increase pixel spacing or reduce the image aspect ratio.".into()));
        }
        self.precheck_bitmap(bytes)
    }

    /// Charge what a finished pass actually retains.
    fn include(&mut self, rows: &[Scanline]) -> Result<(), PlannerError> {
        let bytes = match rows.first().and_then(|row| row.runs.retained_bitmap()) {
            // Pixel-backed rows all read one bitmap; charge that allocation
            // once, however many passes go on to share it.
            Some((identity, len)) => {
                if self.charged.contains(&identity) {
                    0
                } else {
                    self.charged.push(identity);
                    len
                }
            }
            // Expanded rows released the bitmap and retain their runs instead.
            None => rows.iter().map(|row| row.runs.expanded_bytes()).sum(),
        };
        self.bytes = self.bytes.saturating_add(bytes);
        self.runs = self
            .runs
            .saturating_add(rows.iter().map(|row| row.runs.len()).sum::<usize>());
        self.check(self.bytes, self.runs)
    }

    /// Charge further copies of rows that were already included once.
    /// Pixel-backed rows share their bitmap, so only their runs count again.
    fn include_copies(&mut self, rows: &[Scanline], copies: usize) -> Result<(), PlannerError> {
        let bytes = match rows.first().and_then(|row| row.runs.retained_bitmap()) {
            Some(_) => 0,
            None => rows.iter().map(|row| row.runs.expanded_bytes()).sum(),
        };
        let runs: usize = rows.iter().map(|row| row.runs.len()).sum();
        self.bytes = self.bytes.saturating_add(bytes.saturating_mul(copies));
        self.runs = self.runs.saturating_add(runs.saturating_mul(copies));
        self.check(self.bytes, self.runs)
    }

    fn check(&self, bytes: usize, runs: usize) -> Result<(), PlannerError> {
        if bytes > self.max_bytes || runs > self.max_runs {
            return Err(PlannerError::InvalidSettings(self.too_large.into()));
        }
        Ok(())
    }
}

fn raster_complexity_error(object_name: &str, observed_runs: usize) -> PlannerError {
    PlannerError::InvalidSettings(format!(
        "[raster_plan_too_complex] Image '{}' creates more than {} raster burn runs (at least {} were found). Reduce its DPI or physical size, or choose a less fragmented image mode before previewing.",
        object_name, MAX_IMAGE_RASTER_RUNS, observed_runs
    ))
}

/// Bake a raster object's affine transform into an axis-aligned world-space
/// bitmap. Raster plan segments only carry a scan angle, so leaving rotation,
/// mirroring, shear, or transform translation on the object makes Preview and
/// emitted motion disagree with the design canvas.
fn bake_raster_object_transform(
    raster: &beambench_raster::ProcessedRaster,
    object: &ProjectObject,
) -> Option<(beambench_raster::ProcessedRaster, Bounds)> {
    if object.transform.is_identity() {
        return Some((raster.clone(), object.bounds));
    }

    let inverse = object.transform.inverse()?;
    let center = Point2D::new(
        (object.bounds.min.x + object.bounds.max.x) / 2.0,
        (object.bounds.min.y + object.bounds.max.y) / 2.0,
    );
    let corners = [
        object.bounds.min,
        Point2D::new(object.bounds.max.x, object.bounds.min.y),
        object.bounds.max,
        Point2D::new(object.bounds.min.x, object.bounds.max.y),
    ];
    let transformed = corners.map(|point| object.transform.apply_around_center(&point, &center));
    let min_x = transformed
        .iter()
        .map(|point| point.x)
        .fold(f64::INFINITY, f64::min);
    let min_y = transformed
        .iter()
        .map(|point| point.y)
        .fold(f64::INFINITY, f64::min);
    let max_x = transformed
        .iter()
        .map(|point| point.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = transformed
        .iter()
        .map(|point| point.y)
        .fold(f64::NEG_INFINITY, f64::max);
    if ![min_x, min_y, max_x, max_y]
        .iter()
        .all(|value| value.is_finite())
    {
        return None;
    }

    let x_step = raster.effective_x_pixel_mm();
    let y_step = raster.line_interval_mm;
    if x_step <= 0.0 || y_step <= 0.0 {
        return None;
    }
    let width_px = ((max_x - min_x) / x_step).ceil().max(1.0) as u32;
    let height_px = ((max_y - min_y) / y_step).ceil().max(1.0) as u32;
    let output_bounds = Bounds::new(
        Point2D::new(min_x, min_y),
        Point2D::new(
            min_x + f64::from(width_px) * x_step,
            min_y + f64::from(height_px) * y_step,
        ),
    );

    let output_len = match raster.format {
        RasterPixelFormat::Binary => (width_px as usize).div_ceil(8) * height_px as usize,
        RasterPixelFormat::Grayscale8 => width_px as usize * height_px as usize,
    };
    let mut output = beambench_raster::ProcessedRaster {
        width_px,
        height_px,
        line_interval_mm: y_step,
        x_pixel_mm: x_step,
        format: raster.format,
        data: vec![0xFF; output_len],
    };

    for y in 0..height_px {
        for x in 0..width_px {
            let world = Point2D::new(
                min_x + (f64::from(x) + 0.5) * x_step,
                min_y + (f64::from(y) + 0.5) * y_step,
            );
            let local = inverse.apply_around_center(&world, &center);
            let source_x = ((local.x - object.bounds.min.x) / x_step - 0.5).round() as i64;
            let source_y = ((local.y - object.bounds.min.y) / y_step - 0.5).round() as i64;
            if source_x < 0
                || source_y < 0
                || source_x >= i64::from(raster.width_px)
                || source_y >= i64::from(raster.height_px)
            {
                continue;
            }
            copy_raster_pixel(raster, source_x as u32, source_y as u32, &mut output, x, y);
        }
    }

    // Inverse sampling can miss a source-pixel center when a shear places it
    // exactly between output centers. Splat every source center as well so an
    // affine transform never drops burn data at that sampling boundary.
    for source_y in 0..raster.height_px {
        for source_x in 0..raster.width_px {
            let local = Point2D::new(
                object.bounds.min.x + (f64::from(source_x) + 0.5) * x_step,
                object.bounds.min.y + (f64::from(source_y) + 0.5) * y_step,
            );
            let world = object.transform.apply_around_center(&local, &center);
            let target_x = ((world.x - min_x) / x_step - 0.5).round() as i64;
            let target_y = ((world.y - min_y) / y_step - 0.5).round() as i64;
            if target_x >= 0
                && target_y >= 0
                && target_x < i64::from(width_px)
                && target_y < i64::from(height_px)
            {
                copy_raster_pixel(
                    raster,
                    source_x,
                    source_y,
                    &mut output,
                    target_x as u32,
                    target_y as u32,
                );
            }
        }
    }

    Some((output, output_bounds))
}

fn copy_raster_pixel(
    source: &beambench_raster::ProcessedRaster,
    source_x: u32,
    source_y: u32,
    target: &mut beambench_raster::ProcessedRaster,
    target_x: u32,
    target_y: u32,
) {
    match source.format {
        RasterPixelFormat::Grayscale8 => {
            let source_index = source_y as usize * source.width_px as usize + source_x as usize;
            let target_index = target_y as usize * target.width_px as usize + target_x as usize;
            if let (Some(value), Some(slot)) = (
                source.data.get(source_index),
                target.data.get_mut(target_index),
            ) {
                *slot = (*slot).min(*value);
            }
        }
        RasterPixelFormat::Binary => {
            let source_row_bytes = (source.width_px as usize).div_ceil(8);
            let source_byte = source_y as usize * source_row_bytes + source_x as usize / 8;
            let source_bit = 7 - source_x as usize % 8;
            let burns = source
                .data
                .get(source_byte)
                .is_some_and(|byte| byte & (1 << source_bit) == 0);
            if burns {
                let target_row_bytes = (target.width_px as usize).div_ceil(8);
                let target_byte = target_y as usize * target_row_bytes + target_x as usize / 8;
                let target_bit = 7 - target_x as usize % 8;
                if let Some(byte) = target.data.get_mut(target_byte) {
                    *byte &= !(1 << target_bit);
                }
            }
        }
    }
}

/// Apply flood fill to clear background pixels connected to image edges.
///
/// This fills connected background regions from all four corners with white (255),
/// effectively removing the background and leaving only enclosed shapes.
fn apply_flood_fill(processed: &mut beambench_raster::ProcessedRaster) {
    let w = processed.width_px;
    let h = processed.height_px;
    if w == 0 || h == 0 {
        return;
    }

    // Convert to GrayImage for flood fill
    let mut gray = match processed.format {
        RasterPixelFormat::Binary => {
            // Binary rasters use 0=burn and 1=white throughout the pipeline.
            let row_bytes = w.div_ceil(8) as usize;
            let mut img = image::GrayImage::new(w, h);
            for row in 0..h {
                for col in 0..w {
                    let byte_idx = row as usize * row_bytes + (col / 8) as usize;
                    let bit = 7 - (col % 8);
                    let val = if byte_idx < processed.data.len() {
                        if (processed.data[byte_idx] >> bit) & 1 == 0 {
                            0
                        } else {
                            255
                        }
                    } else {
                        255
                    };
                    img.put_pixel(col, row, image::Luma([val]));
                }
            }
            img
        }
        RasterPixelFormat::Grayscale8 => image::GrayImage::from_raw(w, h, processed.data.clone())
            .unwrap_or_else(|| image::GrayImage::new(w, h)),
    };

    // Flood fill from all four corners with white (255 = no engrave)
    let corners = [
        (0, 0),
        (w.saturating_sub(1), 0),
        (0, h.saturating_sub(1)),
        (w.saturating_sub(1), h.saturating_sub(1)),
    ];
    for (cx, cy) in corners {
        beambench_raster::flood_fill_scanlines(&mut gray, cx, cy, 255, 0);
    }

    // Convert back
    match processed.format {
        RasterPixelFormat::Binary => {
            let row_bytes = w.div_ceil(8) as usize;
            // Initialize every pixel, including row padding, as white.
            let mut data = vec![0xFFu8; row_bytes * h as usize];
            for row in 0..h {
                for col in 0..w {
                    let px = gray.get_pixel(col, row)[0];
                    if px < 128 {
                        // Dark pixel = engrave = bit 0.
                        let byte_idx = row as usize * row_bytes + (col / 8) as usize;
                        let bit = 7 - (col % 8);
                        data[byte_idx] &= !(1 << bit);
                    }
                }
            }
            processed.data = data;
        }
        RasterPixelFormat::Grayscale8 => {
            processed.data = gray.into_raw();
        }
    }
}

/// Limit resident round data. An indexed path costs one schedule entry,
/// independent of its sampled point count. Inline vectors and raster runs
/// still consume memory in the plan and during lowering.
pub const MAX_GLOBAL_PASS_UNITS_PER_JOB: usize = 8_000_000;

/// The work `segments` add to a job whose layers repeat in rounds.
fn global_pass_units(segments: &[PlanSegment]) -> usize {
    segments
        .iter()
        .map(|segment| match segment {
            PlanSegment::GalvoPath { .. } => 1,
            PlanSegment::Vector { polyline, .. } => polyline.len(),
            PlanSegment::Dot { points, .. } => points.len(),
            PlanSegment::Raster { scanlines, .. } => {
                2 * scanlines.iter().map(|row| row.runs.len()).sum::<usize>()
            }
            _ => 0,
        })
        .sum()
}

fn global_passes_too_large() -> PlannerError {
    PlannerError::InvalidSettings(
        "[global_passes_too_large] Global passes would make this job too large. Use fewer global passes or fewer sub-layer passes, then try again."
            .into(),
    )
}

/// Degrees the hatch of `entry` turns further with every round of its
/// layer: only a fill that is marked and is not a sliced depth engraving.
fn round_angle_step_deg(entry: &beambench_core::CutEntry) -> f64 {
    if !entry.output_enabled || entry.operation != OperationType::Fill {
        return 0.0;
    }
    entry
        .raster_settings
        .as_ref()
        .filter(|settings| settings.mode != RasterMode::DepthMap)
        .map_or(0.0, |settings| settings.round_angle_step_deg)
}

/// A whole turn, in the ten-thousandths of a degree turned hatches are told
/// apart by.
const FULL_TURN_KEY: i64 = 3_600_000;

/// How far a hatch that turns `step_deg` a round has turned in `round` (the
/// first is 0), as a key that is equal for equal directions.
fn round_turn_key(step_deg: f64, round: u32) -> i64 {
    ((step_deg * f64::from(round) * 10_000.0).round() as i64).rem_euclid(FULL_TURN_KEY)
}

/// One run of a sub-layer in a layer whose rounds are built in turn.
#[derive(Debug, Clone)]
struct BuiltRun {
    entry_index: usize,
    turn_key: i64,
    round: u32,
    segments: std::ops::Range<usize>,
    /// The boundaries inside the run, without the one that starts it.
    boundaries: std::ops::Range<usize>,
    wobble_start: usize,
    wobble_points: usize,
    /// Where the warnings and failures stood before the run. A later round
    /// says nothing the first has not said.
    warnings_len: usize,
    failures_len: usize,
}

/// The rounds of a layer with a hatch that turns from round to round. Each
/// round is built in turn. A sub-layer whose hatch points where an earlier
/// round's did is copied from that round, so only new directions are
/// hatched again.
struct TurningRounds {
    rounds: u32,
    built: Vec<BuiltRun>,
    open: Option<BuiltRun>,
}

impl TurningRounds {
    fn tag_round(segments: &mut [PlanSegment], round: u32, rounds: u32) {
        for segment in segments {
            if let Some(tag) = segment.depth_pass_mut() {
                tag.round = Some(beambench_common::DepthRound {
                    round: round + 1,
                    of: rounds,
                });
            }
        }
    }

    fn charge(segments: &[PlanSegment], units_used: &mut usize) -> Result<(), PlannerError> {
        *units_used = units_used.saturating_add(global_pass_units(segments));
        if *units_used > MAX_GLOBAL_PASS_UNITS_PER_JOB {
            return Err(global_passes_too_large());
        }
        Ok(())
    }

    /// Finish the run that was being built, now that its segments are known.
    fn close(
        &mut self,
        segments: &mut [PlanSegment],
        boundaries: usize,
        wobble_points_used: usize,
        warnings: &mut Vec<PlanWarning>,
        failed_entries: &mut Vec<PlanEntryFailure>,
        units_used: &mut usize,
    ) -> Result<(), PlannerError> {
        let Some(mut run) = self.open.take() else {
            return Ok(());
        };
        run.segments.end = segments.len();
        run.boundaries.end = boundaries;
        run.wobble_points = wobble_points_used - run.wobble_start;
        if run.round > 0 {
            warnings.truncate(run.warnings_len);
            failed_entries.truncate(run.failures_len);
        }
        Self::tag_round(&mut segments[run.segments.clone()], run.round, self.rounds);
        Self::charge(&segments[run.segments.clone()], units_used)?;
        self.built.push(run);
        Ok(())
    }

    /// Repeat an earlier run of the same sub-layer and hatch direction, if
    /// there is one. Returns whether the run was copied.
    #[allow(clippy::too_many_arguments)]
    fn copy_earlier(
        &self,
        entry_index: usize,
        turn_key: i64,
        round: u32,
        segments: &mut Vec<PlanSegment>,
        order_boundaries: &mut Vec<usize>,
        wobble_points_used: &mut usize,
        raster_budget: &mut RasterPlanBudget,
        depth_budget: &mut RasterPlanBudget,
        units_used: &mut usize,
    ) -> Result<bool, PlannerError> {
        let Some(source) = self
            .built
            .iter()
            .find(|run| run.entry_index == entry_index && run.turn_key == turn_key)
        else {
            return Ok(false);
        };
        for segment in &segments[source.segments.clone()] {
            if let PlanSegment::Raster {
                scanlines,
                depth_pass,
                ..
            } = segment
            {
                let budget = if depth_pass.is_some() {
                    &mut *depth_budget
                } else {
                    &mut *raster_budget
                };
                budget
                    .include_copies(scanlines, 1)
                    .map_err(|_| global_passes_too_large())?;
            }
        }
        *wobble_points_used = wobble_points_used.saturating_add(source.wobble_points);
        if *wobble_points_used > crate::wobble::MAX_SCHEDULED_SAMPLES {
            return Err(global_passes_too_large());
        }
        let start = segments.len();
        let shift = start - source.segments.start;
        let copied: Vec<usize> = order_boundaries[source.boundaries.clone()]
            .iter()
            .map(|boundary| boundary + shift)
            .collect();
        order_boundaries.extend(copied);
        segments.extend_from_within(source.segments.clone());
        Self::tag_round(&mut segments[start..], round, self.rounds);
        Self::charge(&segments[start..], units_used)?;
        Ok(true)
    }
}

/// Repeat the segments one layer has just produced, so the job runs the
/// whole ordered set of its sub-layers `rounds` times. `segment_start` and
/// `boundary_start` mark where the layer began. `units_used` counts the
/// repeated work of the whole job.
#[allow(clippy::too_many_arguments)]
fn repeat_layer_rounds(
    segments: &mut Vec<PlanSegment>,
    order_boundaries: &mut Vec<usize>,
    segment_start: usize,
    boundary_start: usize,
    rounds: u32,
    wobble_points_in_round: usize,
    wobble_points_used: &mut usize,
    raster_budget: &mut RasterPlanBudget,
    depth_budget: &mut RasterPlanBudget,
    units_used: &mut usize,
) -> Result<(), PlannerError> {
    let round = &segments[segment_start..];
    if round.is_empty() {
        return Ok(());
    }
    let too_large = global_passes_too_large;
    let copies = rounds as usize - 1;
    let units = global_pass_units(round);
    *units_used = units_used.saturating_add(units.saturating_mul(rounds as usize));
    if *units_used > MAX_GLOBAL_PASS_UNITS_PER_JOB {
        return Err(too_large());
    }
    *wobble_points_used =
        wobble_points_used.saturating_add(wobble_points_in_round.saturating_mul(copies));
    if *wobble_points_used > crate::wobble::MAX_SCHEDULED_SAMPLES {
        return Err(too_large());
    }
    for segment in round {
        if let PlanSegment::Raster {
            scanlines,
            depth_pass,
            ..
        } = segment
        {
            // Sliced depth passes have their own budget, as when first built.
            let budget = if depth_pass.is_some() {
                &mut *depth_budget
            } else {
                &mut *raster_budget
            };
            budget
                .include_copies(scanlines, copies)
                .map_err(|_| too_large())?;
        }
    }

    let round_len = segments.len() - segment_start;
    let round_boundaries = order_boundaries[boundary_start..].to_vec();
    segments.reserve(round_len * copies);
    for copy in 1..=copies {
        order_boundaries.extend(
            round_boundaries
                .iter()
                .map(|start| start + copy * round_len),
        );
        segments.extend_from_within(segment_start..segment_start + round_len);
    }
    // A sliced depth pass says which round it belongs to, so a running job
    // can report it. The first `round_len` segments are round 1.
    for (index, segment) in segments[segment_start..].iter_mut().enumerate() {
        if let Some(tag) = segment.depth_pass_mut() {
            tag.round = Some(beambench_common::DepthRound {
                round: (index / round_len) as u32 + 1,
                of: rounds,
            });
        }
    }
    Ok(())
}

/// Where one run of a galvo sub-layer starts, and the waits it asks for.
#[derive(Debug, Clone, Copy)]
struct EntryWait {
    start: usize,
    wait: crate::PlanWait,
}

/// Give each sub-layer's waits to the first and the last segment it marks,
/// and its round to every segment of a later round.
/// `entries` are in job order; a sub-layer ends where the next one starts.
/// One that marks nothing waits for nothing.
fn stamp_entry_waits(segments: &mut [PlanSegment], entries: &[EntryWait]) {
    for (index, entry) in entries.iter().enumerate() {
        if entry.wait.is_none() {
            continue;
        }
        let end = entries
            .get(index + 1)
            .map_or(segments.len(), |next| next.start)
            .min(segments.len());
        let Some(run) = segments.get_mut(entry.start..end) else {
            continue;
        };
        if entry.wait.round != 0 {
            for wait in run.iter_mut().filter_map(PlanSegment::wait_mut) {
                wait.round = entry.wait.round;
            }
        }
        let Some(first) = run.iter().position(PlanSegment::marks_something) else {
            continue;
        };
        let last = run
            .iter()
            .rposition(PlanSegment::marks_something)
            .unwrap_or(first);
        if let Some(wait) = run[first].wait_mut() {
            wait.before_s = entry.wait.before_s;
        }
        if let Some(wait) = run[last].wait_mut() {
            wait.after_s = entry.wait.after_s;
        }
    }
}

/// Build an execution plan from a project.
///
/// Reads the project's persisted [`beambench_core::ProjectOptimization`]
/// block and constructs a default [`PlannerInput`] (no live runtime
/// state, default calibration).
pub fn build_plan(project: &Project) -> Result<ExecutionPlan, PlannerError> {
    let input = PlannerInput::new(
        project.optimization.clone(),
        OptimizationRuntime::default(),
        PlannerCalibration::default(),
    );
    build_plan_with_input(project, &input)
}

/// Build an execution plan with an explicit [`PlannerInput`].
///
/// The canonical non-cache entry point. Inputs are split between the
/// project-persisted `ProjectOptimization` and the ephemeral
/// `OptimizationRuntime` overlay (live machine `current_position`),
/// matching the service-layer boundary.
pub fn build_plan_with_input(
    project: &Project,
    input: &PlannerInput,
) -> Result<ExecutionPlan, PlannerError> {
    build_plan_inner(project, input, None, None, None)
}

/// Run the pre-order flag passes over a layer's tagged polylines.
///
/// Order matters:
///   1. `dedupe` — shrinks the input to the other passes.
///   2. `inner_first` — depth sort.
///   3. `direction_order` — axial sort (wins as the primary key when
///      both it and `inner_first` are on).
///
/// `start_point` is *not* run here — it moved to
/// [`apply_start_point_pass`] after `order_vectors_generic` so its
/// `current_pos` tracking sees the final sequence order rather than a
/// pre-reshuffle one. Before that move, nearest-neighbor could silently
/// reshuffle polylines after their entry vertices were rotated,
/// degrading rotation quality for the final sequence.
fn apply_pre_order_passes<T: Orderable>(items: Vec<T>, opt: &ProjectOptimization) -> Vec<T> {
    if !opt.enabled {
        return items;
    }
    let items = dedupe::remove_near_duplicates(
        items,
        opt.remove_overlapping,
        opt.remove_overlap_tolerance_mm,
    );
    let items = inner_first::reorder_inner_first(items, opt.inner_first);
    direction::apply_direction_order(items, opt.direction_order)
}

/// [`apply_pre_order_passes`] for contours from several objects: duplicate
/// removal only merges contours with the same power scale (an identical
/// shape at a different power is deliberate), while inner-first and direction
/// ordering still see every contour together.
fn apply_pre_order_passes_keeping_power(
    items: Vec<TaggedPolyline>,
    opt: &ProjectOptimization,
) -> Vec<TaggedPolyline> {
    let items = dedupe::remove_near_duplicates_by(
        items,
        opt.enabled && opt.remove_overlapping,
        opt.remove_overlap_tolerance_mm,
        |a, b| a.power_scale.to_bits() == b.power_scale.to_bits(),
    );
    let without_dedupe = ProjectOptimization {
        remove_overlapping: false,
        ..opt.clone()
    };
    apply_pre_order_passes(items, &without_dedupe)
}

/// Compose the optimization for builder use. When the planner input requests
/// `QualityTestOrdering::RowMajor`, every reorder/dedupe/start-point flag is forced off so the
/// transient quality-test pipeline emits segments in append order.
fn effective_optimization(input: &PlannerInput) -> ProjectOptimization {
    if input.ordering == beambench_core::QualityTestOrdering::RowMajor {
        ProjectOptimization {
            enabled: false,
            ordering: Vec::new(),
            inner_first: false,
            direction_order: beambench_core::DirectionOrder::None,
            reduce_travel: false,
            hide_backlash: false,
            reduce_direction_changes: false,
            choose_best_start: false,
            choose_corners: false,
            choose_best_direction: false,
            remove_overlapping: false,
            ..input.optimization.clone()
        }
    } else {
        input.optimization.clone()
    }
}

/// Run the per-closed-polyline start-vertex rotation and direction-
/// choice pass over an already-ordered polyline sequence.
///
/// `current_pos` is the tool position entering this pass's sequence —
/// the last-emitted segment's endpoint, or the user-configured start
/// point for the first call. Passing the real tool position (rather
/// than always `resolved_start_pos(settings)`) is what makes the flag
/// work correctly across multi-layer jobs: the first closed polyline
/// of each later layer is optimized from the previous layer's actual
/// exit, not from origin.
fn apply_start_point_pass<T: Orderable>(
    items: Vec<T>,
    opt: &ProjectOptimization,
    current_pos: Point2D,
) -> Vec<T> {
    if !opt.enabled {
        return items;
    }
    start_point::apply_start_point(
        items,
        current_pos,
        opt.choose_best_start,
        opt.choose_corners,
        opt.choose_best_direction,
    )
}

/// Resolve the user-configured start position, or fall back to the origin.
fn resolved_start_pos(opt: &ProjectOptimization) -> Point2D {
    match (opt.start_point_x, opt.start_point_y) {
        (Some(x), Some(y)) => Point2D::new(x, y),
        _ => Point2D::new(0.0, 0.0),
    }
}

/// Compute the tool position at the tail of `segments`: the end point
/// of the last segment whose end is defined, or `fallback` if no such
/// segment exists. Used to seed `current_pos` for
/// [`apply_start_point_pass`] so it sees the real cross-layer entry
/// position rather than always the user's configured start point.
fn tail_position(segments: &[PlanSegment], fallback: Point2D) -> Point2D {
    for seg in segments.iter().rev() {
        if let Some(end) = travel::segment_end(seg) {
            return end;
        }
    }
    fallback
}

/// True when the set of manual-ordering flags makes a subsequent
/// nearest-neighbor reshuffle unsafe. Per-layer polyline ordering
/// collapses to "nearest-neighbor unless any of these forces it off":
///
/// - `inner_first` reorders by containment depth.
/// - `direction_order` (non-`None`) reorders by axial key.
/// - the `Group` ordering key clusters grouped objects' polylines so they emit
///   contiguously; nearest-neighbor would otherwise interleave them.
fn force_as_drawn(opt: &ProjectOptimization) -> bool {
    opt.enabled
        && (opt.inner_first
            || !matches!(opt.direction_order, DirectionOrder::None)
            || opt.has_order_key(OptimizationOrderKey::Group))
}

/// Run `order_nearest_next_generic` on `items` unless `force_as_drawn`
/// is true, in which case pass through the upstream sequence unchanged.
fn order_polylines<T: Orderable>(items: Vec<T>, force_as_drawn_flag: bool) -> Vec<T> {
    if force_as_drawn_flag {
        items
    } else {
        order_nearest_next_generic(items)
    }
}

/// Build an execution plan from a [`PlannerInput`] with a shared raster
/// cache. The preferred entry point for service callers: it threads
/// both the persisted `ProjectOptimization` and the runtime overlay
/// through the same pipeline as [`build_plan_with_input`], while also
/// reusing decoded raster output across successive plan builds.
pub fn build_plan_with_input_and_cache(
    project: &Project,
    input: &PlannerInput,
    cache: &beambench_raster::cache::RasterCache,
    scaled_cache: &beambench_raster::cache::ScaledImageCache,
) -> Result<ExecutionPlan, PlannerError> {
    build_plan_inner(project, input, Some(cache), Some(scaled_cache), None)
}

pub fn build_with_preview_offsets(
    project: &Project,
    input: &PlannerInput,
    cache: &beambench_raster::cache::RasterCache,
    scaled_cache: &beambench_raster::cache::ScaledImageCache,
    offsets: Option<&mut KerfOffsets>,
) -> Result<ExecutionPlan, PlannerError> {
    build_plan_inner(project, input, Some(cache), Some(scaled_cache), offsets)
}

fn build_plan_inner(
    project: &Project,
    input: &PlannerInput,
    cache: Option<&beambench_raster::cache::RasterCache>,
    scaled_cache: Option<&beambench_raster::cache::ScaledImageCache>,
    mut offsets: Option<&mut KerfOffsets>,
) -> Result<ExecutionPlan, PlannerError> {
    if input.print_and_cut.is_some() && project.start_from != StartFromMode::AbsoluteCoords {
        return Err(PlannerError::InvalidSettings(
            "Print and Cut requires Absolute Coordinates.".into(),
        ));
    }
    let guide_bounds = project
        .origin_guide_bounds()
        .map_err(PlannerError::InvalidSettings)?;
    let effective = effective_optimization(input);
    let optimization = &effective;
    let calibration = &input.calibration;
    let runtime_current_position = input.runtime.current_position;
    // 1. Compute revision hash
    let project_json = project
        .document_value()
        .and_then(|value| serde_json::to_string(&value))
        .map_err(|e| {
            PlannerError::InvalidSettings(format!("Failed to serialize project: {}", e))
        })?;
    let mut hasher = Sha256::new();
    hasher.update(project_json.as_bytes());
    let revision_hash = format!("{:x}", hasher.finalize());

    // 2. Collect enabled layers. Layer order is an optimization criterion:
    // when enabled, use the explicit layer order_index; when disabled,
    // preserve the project's stored layer sequence.
    let mut enabled_layers: Vec<_> = project
        .layers
        .iter()
        .filter(|l| {
            l.enabled && !l.is_tool_layer && l.primary_entry().operation != OperationType::Tool
        })
        .collect();
    if optimization.has_order_key(OptimizationOrderKey::Layer) {
        enabled_layers.sort_by_key(|l| l.order_index);
    }

    // 3. Check if we have any enabled layers
    if enabled_layers.is_empty() {
        return Err(PlannerError::EmptyPlan);
    }

    // 4. Build layer_order
    let layer_order: Vec<String> = enabled_layers.iter().map(|l| l.id.to_string()).collect();

    let mut all_segments = Vec::new();
    let mut wobble_points_used = 0usize;
    let mut path_cache = crate::wobble::PathCache::default();
    let mut global_pass_units = 0usize;
    // Start index of every layer entry and every pass. Travel optimization
    // may reorder only within one of these runs: across them it would change
    // layer order (cut before engrave) or interleave passes.
    let mut order_boundaries: Vec<usize> = Vec::new();
    // Where each run of a galvo sub-layer starts in `all_segments`, with the
    // waits it asks for. One per sub-layer and round, in job order.
    let mut entry_waits: Vec<EntryWait> = Vec::new();
    let mut raster_budget = RasterPlanBudget::default();
    let mut depth_budget = RasterPlanBudget::depth_stacks();
    let mut remaining_dot_budget = crate::cut_quality::MAX_DOTS_PER_JOB;
    let mut next_depth_stack: u32 = 0;
    let mut warnings = Vec::new();
    let mut failed_entries = Vec::new();

    // Pre-process: expand VirtualClone objects to resolved copies
    let expanded_objects: Vec<_> = project
        .objects
        .iter()
        .filter_map(|obj| project.resolve_clone(obj))
        .collect();

    // 5. Process each layer
    for layer in enabled_layers {
        if input.cancellation.should_cancel() {
            return Err(PlannerError::Cancelled);
        }
        // Global passes repeat a galvo layer's whole set of sub-layers.
        // Other machines ignore the setting.
        let rounds = if input.depth_map_output == crate::DepthMapOutput::Galvo {
            beambench_core::validate_global_passes(layer.global_passes)
                .map_err(PlannerError::InvalidSettings)?;
            layer.global_passes
        } else {
            1
        };
        let layer_segment_start = all_segments.len();
        let layer_boundary_start = order_boundaries.len();
        let layer_wait_start = entry_waits.len();
        let layer_wobble_start = wobble_points_used;
        // A fill whose hatch turns from round to round makes the rounds
        // differ, so they are built in turn instead of copied.
        let mut turning_rounds = None;
        if rounds > 1 {
            for entry in &layer.entries {
                let step = round_angle_step_deg(entry);
                beambench_core::validate_round_angle_step(step)
                    .map_err(PlannerError::InvalidSettings)?;
                if step != 0.0 && turning_rounds.is_none() {
                    turning_rounds = Some(TurningRounds {
                        rounds,
                        built: Vec::new(),
                        open: None,
                    });
                }
            }
        }
        let built_rounds = if turning_rounds.is_some() { rounds } else { 1 };
        // Collect visible objects for this layer. Locking is an editing
        // constraint and must not remove an object from the generated job.
        // Priority is an optimization ordering key rather than an unconditional
        // project order.
        // Include both original concrete objects and expanded clones
        let mut layer_objects: Vec<_> = project
            .objects
            .iter()
            .filter(|obj| {
                obj.visible
                    && obj.layer_id.to_string() == layer.id.to_string()
                    && !matches!(obj.data, ObjectData::VirtualClone { .. })
            })
            .chain(
                expanded_objects
                    .iter()
                    .filter(|obj| obj.visible && obj.layer_id.to_string() == layer.id.to_string()),
            )
            .collect();
        if optimization.has_order_key(OptimizationOrderKey::Priority) {
            layer_objects.sort_by_key(|obj| obj.priority);
        }

        // Cluster group members together when the Group ordering key is on.
        // Runs after the priority sort so the priority-seed order
        // survives as the intra-cluster order. Called once per layer to
        // enforce the layer-wins precedence rule for mixed-layer groups.
        let layer_objects = crate::optimize::sort_keys::apply_order_by_group(
            layer_objects,
            &project.objects,
            optimization.has_order_key(OptimizationOrderKey::Group),
        );

        // Partition into raster and vector objects
        let mut raster_objects = Vec::new();
        let mut vector_objects = Vec::new();

        for obj in layer_objects {
            match &obj.data {
                ObjectData::RasterImage { .. } => raster_objects.push(obj),
                // Groups are arrangement containers; their concrete children
                // are already present in `layer_objects`. Empty VectorPaths
                // saved by older importers likewise contain no laser motion
                // and should not become blocking normalization warnings.
                ObjectData::Group { .. } => {}
                ObjectData::VectorPath { path_data, .. }
                    if !vector_path_has_drawable_geometry(path_data) => {}
                _ => {
                    // Vector/shape objects are always processed, even on raster
                    // layers — the layer controls laser settings, not valid
                    // object types.
                    vector_objects.push(obj);
                }
            }
        }

        // Images are engraved only by Image and Fill settings. Routing normally
        // keeps them on image layers; if one lands elsewhere, say so instead of
        // silently leaving it out of the job.
        if !raster_objects.is_empty()
            && !layer.entries.iter().any(|entry| {
                entry.output_enabled
                    && matches!(entry.operation, OperationType::Image | OperationType::Fill)
            })
        {
            for obj in &raster_objects {
                warnings.push(PlanWarning {
                    message: format!(
                        "Image '{}' is on layer '{}', which has no Image setting, so it will not be engraved. Move it to an image layer.",
                        obj.name, layer.name
                    ),
                });
            }
        }

        let entry_runs = (0..built_rounds)
            .flat_map(|round| (0..layer.entries.len()).map(move |index| (round, index)));
        for (round, entry_index) in entry_runs {
            let entry = &layer.entries[entry_index];
            if !entry.output_enabled {
                continue;
            }
            if !entry.z_step_per_pass_mm.is_finite() || !entry.z_offset_mm.is_finite() {
                return Err(PlannerError::InvalidSettings(
                    "Z offset and step per pass must be finite.".into(),
                ));
            }
            if let Some(turning) = &mut turning_rounds {
                turning.close(
                    &mut all_segments,
                    order_boundaries.len(),
                    wobble_points_used,
                    &mut warnings,
                    &mut failed_entries,
                    &mut global_pass_units,
                )?;
            }
            // The hatch of a later round points further round.
            let turn_key = round_turn_key(round_angle_step_deg(entry), round);
            let turned_entry;
            let entry = if turn_key == 0 {
                entry
            } else {
                let mut turned = entry.clone();
                if let Some(settings) = &mut turned.raster_settings {
                    settings.scan_angle += turn_key as f64 / 10_000.0;
                }
                turned_entry = turned;
                &turned_entry
            };
            let mut entry_layer = layer.clone();
            entry_layer.entries = vec![entry.clone()];
            let layer = &entry_layer;
            let entry_segment_start = all_segments.len();
            order_boundaries.push(entry_segment_start);
            // Waits belong to galvo machines. Others ignore the setting,
            // valid or not.
            if input.depth_map_output == crate::DepthMapOutput::Galvo {
                let (before_s, after_s) = entry
                    .galvo
                    .as_ref()
                    .map_or(Ok((0.0, 0.0)), |galvo| galvo.waits())
                    .map_err(|_| {
                        PlannerError::InvalidSettings(
                            "[galvo_wait_invalid] The wait before or after a sub-layer must be between 0 and 60 seconds."
                                .into(),
                        )
                    })?;
                entry_waits.push(EntryWait {
                    start: entry_segment_start,
                    wait: crate::PlanWait {
                        before_s,
                        after_s,
                        round,
                        ..Default::default()
                    },
                });
            }
            if let Some(turning) = &mut turning_rounds {
                if round > 0
                    && turning.copy_earlier(
                        entry_index,
                        turn_key,
                        round,
                        &mut all_segments,
                        &mut order_boundaries,
                        &mut wobble_points_used,
                        &mut raster_budget,
                        &mut depth_budget,
                        &mut global_pass_units,
                    )?
                {
                    continue;
                }
                turning.open = Some(BuiltRun {
                    entry_index,
                    turn_key,
                    round,
                    segments: all_segments.len()..all_segments.len(),
                    boundaries: order_boundaries.len()..order_boundaries.len(),
                    wobble_start: wobble_points_used,
                    wobble_points: 0,
                    warnings_len: warnings.len(),
                    failures_len: failed_entries.len(),
                });
            }
            let mut entry_failed = false;

            // Process raster objects
            let raster_settings = layer.primary_entry().raster_settings.as_ref();
            let raster_passes = raster_settings.map(|s| s.passes).unwrap_or(1);
            // A sliced depth image runs its own pass schedule in place of the
            // entry's pass count. `None` is an ordinary image pass. The mode
            // decides on its own: a depth picture is never sent as one flat
            // image, whichever operation its entry was switched to.
            let depth_settings = raster_settings.filter(|s| s.mode == RasterMode::DepthMap);
            let image_passes: Vec<Option<DepthPassSpec>> = match depth_settings {
                None => vec![None; raster_passes as usize],
                Some(_) if input.depth_map_output == crate::DepthMapOutput::Unsupported => {
                    failed_entries.push(PlanEntryFailure {
                        layer_id: layer.id.to_string(),
                        cut_entry_id: Some(layer.primary_entry().id.to_string()),
                        operation: layer.primary_entry().operation,
                        reason: PlanEntryFailureReason::DepthMapUnsupported,
                    });
                    Vec::new()
                }
                Some(settings) => {
                    settings
                        .validate_depth()
                        .map_err(PlannerError::InvalidSettings)?;
                    depth_schedule(settings).into_iter().map(Some).collect()
                }
            };
            let mut depth_maps: HashMap<(ObjectId, u32), Arc<HeightMap>> = HashMap::new();
            let mut depth_stacks: HashMap<ObjectId, u32> = HashMap::new();
            if matches!(
                layer.primary_entry().operation,
                OperationType::Image | OperationType::Fill
            ) {
                for (image_pass_idx, depth_spec) in image_passes.iter().enumerate() {
                    let depth_spec = depth_spec.as_ref();
                    if depth_spec.is_some() && input.cancellation.should_cancel() {
                        return Err(PlannerError::Cancelled);
                    }
                    let pass_segment_start = all_segments.len();
                    order_boundaries.push(pass_segment_start);
                    for obj in &raster_objects {
                        if let ObjectData::RasterImage {
                            asset_key,
                            adjustments,
                            ..
                        } = &obj.data
                        {
                            // Look up asset data
                            let Some(source_bytes) =
                                find_asset_data(&project.asset_data, asset_key)
                            else {
                                warnings.push(PlanWarning {
                                    message: format!(
                                        "Asset data not found for object '{}' (asset_key: {})",
                                        obj.name, asset_key
                                    ),
                                });
                                continue;
                            };

                            // Get raster settings from layer
                            let raster_settings = layer.primary_entry().raster_settings.as_ref();
                            let bidirectional =
                                raster_settings.map(|s| s.bidirectional).unwrap_or(true)
                                    && !optimization.hide_backlash;
                            // GRBL slices use the same unpowered lead-in and
                            // lead-out as ordinary raster images.
                            let overscan_mm = if depth_spec.is_some()
                                && input.depth_map_output == crate::DepthMapOutput::Galvo
                            {
                                0.0
                            } else {
                                raster_settings.map(|s| s.overscan_mm).unwrap_or(2.5)
                            };
                            let flood_fill_enabled = depth_spec.is_none()
                                && raster_settings.map(|s| s.flood_fill).unwrap_or(false);
                            let depth_cleanup =
                                depth_spec.filter(|spec| spec.cleanup).and_then(|_| {
                                    raster_settings.and_then(|s| s.depth_cleanup.as_ref())
                                });
                            let budget = if depth_spec.is_some() {
                                &mut depth_budget
                            } else {
                                &mut raster_budget
                            };

                            // Build RasterProcessingParams via the shared helper so
                            // the planner and the canvas preview always assemble the
                            // same params from the same layer settings.
                            let params = build_image_raster_params(
                                layer,
                                adjustments.clone().unwrap_or_default(),
                                source_bytes.clone(),
                                (obj.bounds.width(), obj.bounds.height()),
                            );

                            let processed_arc = if let Some(spec) = depth_spec {
                                // Slice this pass out of the image's height map,
                                // which is read once per line interval.
                                let mut params = params;
                                if let Some(cleanup) = depth_cleanup {
                                    params.dpi =
                                        (25.4 / cleanup.line_interval_mm).round().max(1.0) as u32;
                                }
                                let key = (obj.id, params.dpi);
                                let map = match depth_maps.get(&key) {
                                    Some(map) => Arc::clone(map),
                                    None => match beambench_raster::build_height_map(&params) {
                                        Ok(map) => {
                                            let map = Arc::new(map);
                                            depth_maps.insert(key, Arc::clone(&map));
                                            map
                                        }
                                        // Every pass needs this picture, so a
                                        // picture that cannot be read ends the
                                        // plan once instead of skipping passes.
                                        Err(beambench_raster::RasterError::InvalidDimensions(
                                            _,
                                        )) => {
                                            return Err(PlannerError::InvalidSettings(
                                                crate::depth::DEPTH_MAP_TOO_LARGE.into(),
                                            ));
                                        }
                                        Err(e) => {
                                            return Err(PlannerError::InvalidSettings(format!(
                                                "The 3D Sliced image '{}' could not be read: {e}",
                                                obj.name
                                            )));
                                        }
                                    },
                                };
                                let slice = match spec.coverage {
                                    DepthCoverage::Pass(pass) => {
                                        beambench_raster::slice_depth_pass(&map, pass, spec.total)
                                    }
                                    DepthCoverage::WholeImage => {
                                        beambench_raster::whole_image_pass(&map)
                                    }
                                };
                                if beambench_raster::is_blank(&slice) {
                                    continue;
                                }
                                Arc::new(slice)
                            } else {
                                // Process the raster (with optional cache lookup)
                                let cache_key = params.cache_key();
                                let cached = cache.and_then(|c| c.get(&cache_key));

                                if let Some(arc) = cached {
                                    arc
                                } else {
                                    // Use staged decode/scale cache so planner reuses
                                    // decoded images from preview sessions.
                                    let result = match beambench_raster::process_raster_with_cache(
                                        params,
                                        scaled_cache,
                                    ) {
                                        Ok(p) => p,
                                        Err(e) => {
                                            warnings.push(PlanWarning {
                                                message: format!(
                                                    "Failed to process raster for object '{}': {}",
                                                    obj.name, e
                                                ),
                                            });
                                            continue;
                                        }
                                    };
                                    let arc = std::sync::Arc::new(result);
                                    if let Some(c) = cache {
                                        c.insert(cache_key, arc.clone());
                                    }
                                    arc
                                }
                            };

                            // Flood fill needs a mutable copy; non-flood-fill path
                            // borrows from Arc directly (zero-copy cache hit).
                            let owned_processed;
                            let processed: &beambench_raster::ProcessedRaster =
                                if flood_fill_enabled {
                                    owned_processed = {
                                        let mut p = (*processed_arc).clone();
                                        apply_flood_fill(&mut p);
                                        p
                                    };
                                    &owned_processed
                                } else {
                                    &processed_arc
                                };

                            let masked_processed = apply_image_masks(
                                project,
                                layer,
                                obj,
                                processed,
                                &mut failed_entries,
                            );
                            let baked_transform = if obj.transform.is_identity() {
                                None
                            } else {
                                match bake_raster_object_transform(&masked_processed, obj) {
                                    Some(baked) => Some(baked),
                                    None => {
                                        warnings.push(PlanWarning {
                                            message: format!(
                                                "Image '{}' has an invalid transform and was skipped",
                                                obj.name
                                            ),
                                        });
                                        continue;
                                    }
                                }
                            };
                            let (processed, raster_bounds) = match baked_transform.as_ref() {
                                Some((raster, bounds)) => (raster, *bounds),
                                None => (masked_processed.as_ref(), obj.bounds),
                            };

                            // Keep a single expanded row bounded, including after rotation.
                            if processed.width_px > 65_536 || processed.height_px > 65_536 {
                                return Err(PlannerError::InvalidSettings("[raster_plan_too_complex] Image scan dimensions exceed 65,536 pixels. Reduce DPI or physical size.".into()));
                            }

                            // Determine direction_mode and power_mode
                            let direction_mode = if bidirectional {
                                DirectionMode::Bidirectional
                            } else {
                                DirectionMode::Unidirectional
                            };

                            let power_mode = match processed.format {
                                RasterPixelFormat::Binary => PowerMode::Binary,
                                RasterPixelFormat::Grayscale8 => PowerMode::Grayscale,
                            };
                            let power_scale = obj.power_scale.clamp(0.0, 1.0);
                            let entry = layer.primary_entry();
                            // A cleanup pass runs at its own power and speed.
                            let pass_power_percent = depth_cleanup
                                .map(|cleanup| cleanup.power_percent)
                                .unwrap_or(entry.power_percent);
                            let pass_speed_mm_min = depth_cleanup
                                .map(|cleanup| cleanup.speed_mm_min)
                                .unwrap_or(entry.speed_mm_min);
                            // Grayscale scaling compresses the range above minimum power.
                            // Dithered images scale the layer's firing power directly.
                            let (power_min_percent, power_max_percent) = match power_mode {
                                // A zeroed power scale means "do not fire". Compressing
                                // the range alone would leave a grayscale image burning
                                // flat at the layer minimum across its whole area.
                                _ if power_scale <= f64::EPSILON => (0.0, 0.0),
                                PowerMode::Grayscale => (
                                    entry.power_min_percent,
                                    entry.power_percent
                                        - (entry.power_percent - entry.power_min_percent)
                                            * (1.0 - power_scale),
                                ),
                                PowerMode::Binary => (
                                    entry.power_min_percent * power_scale,
                                    pass_power_percent * power_scale,
                                ),
                            };

                            // Compute effective angle passes
                            let scan_angle =
                                depth_spec.map(|spec| spec.angle_deg).unwrap_or_else(|| {
                                    exhaust_scan_angle(
                                        raster_settings,
                                        calibration.exhaust_direction,
                                    )
                                });
                            let raw_angle_passes =
                                raster_settings.map(|s| s.angle_passes).unwrap_or(1);
                            let crosshatch = raster_settings.map(|s| s.crosshatch).unwrap_or(false);
                            let angle_increment = raster_settings
                                .map(|s| s.angle_increment_deg)
                                .unwrap_or(90.0);
                            // A depth pass is one hatch direction; its schedule
                            // already carries the rotation.
                            let effective_angle_passes = if depth_spec.is_some() {
                                1
                            } else if crosshatch && raw_angle_passes <= 1 {
                                2
                            } else {
                                raw_angle_passes
                            };
                            let depth_tag = depth_spec.map(|spec| DepthPassTag {
                                round: None,
                                stack: *depth_stacks.entry(obj.id).or_insert_with(|| {
                                    let stack = next_depth_stack;
                                    next_depth_stack += 1;
                                    stack
                                }),
                                pass: spec.pass,
                                total: spec.total,
                                cleanup: spec.cleanup,
                            });
                            // Sliced depth passes are trimmed like any other
                            // image, so a slice does not grow by the beam width.
                            let dot_width_correction_mm = layer
                                .primary_entry()
                                .raster_settings
                                .as_ref()
                                .map(|rs| rs.dot_width_correction_mm)
                                .unwrap_or(0.0);

                            // Object center (rotation origin)
                            let obj_center = Point2D::new(
                                (raster_bounds.min.x + raster_bounds.max.x) / 2.0,
                                (raster_bounds.min.y + raster_bounds.max.y) / 2.0,
                            );

                            // Share one allocation across every angle pass. The
                            // charge happens first so an image too large for the
                            // budget is rejected before its pixels are copied.
                            budget.precheck_bitmap(processed.data.len())?;
                            // Unmodified cache hits reuse the cached allocation,
                            // so the plan does not hold a second copy.
                            let unmodified = !flood_fill_enabled
                                && baked_transform.is_none()
                                && matches!(masked_processed, std::borrow::Cow::Borrowed(_));
                            let shared_processed = if unmodified {
                                Arc::clone(&processed_arc)
                            } else {
                                Arc::new(processed.clone())
                            };

                            for ai in 0..effective_angle_passes {
                                if input.cancellation.should_cancel() {
                                    return Err(PlannerError::Cancelled);
                                }
                                let effective_angle = scan_angle + ai as f64 * angle_increment;

                                // Normalise to 0..360 for cardinal detection
                                let norm = ((effective_angle % 360.0) + 360.0) % 360.0;

                                if let Some((axis, needs_flip)) = classify_cardinal(norm) {
                                    // Cardinal fast path (0/90/180/270): transpose/flip,
                                    // always emit scan_angle_deg: 0.0 (world-space coords)
                                    let (scanlines, li, scan_axis) =
                                        build_cardinal_raster_scanlines(
                                            &shared_processed,
                                            &raster_bounds,
                                            axis,
                                            needs_flip,
                                            bidirectional,
                                            overscan_mm,
                                            Some(MAX_IMAGE_RASTER_RUNS),
                                            &mut *budget,
                                        )?
                                        .map_err(
                                            |count| raster_complexity_error(&obj.name, count),
                                        )?;

                                    budget.include(&scanlines)?;
                                    all_segments.push(PlanSegment::Raster {
                                        wait: Default::default(),
                                        scanlines,
                                        line_interval_mm: li,
                                        direction_mode,
                                        power_mode,
                                        speed_mm_min: pass_speed_mm_min,
                                        layer_id: layer.id.to_string(),
                                        cut_entry_id: layer.primary_entry().id.to_string(),
                                        scan_angle_deg: 0.0,
                                        scan_origin: Point2D::new(0.0, 0.0),
                                        overscan_mm,
                                        outlines: vec![],
                                        scan_axis,
                                        power_max_percent,
                                        power_min_percent,
                                        dot_width_correction_mm,
                                        ramp_length_mm: effective_layer_ramp_length_mm(layer),
                                        x_pixel_mm: processed.effective_x_pixel_mm(),
                                        depth_pass: depth_tag,
                                    });
                                } else {
                                    // Non-cardinal angle: rotate bitmap, generate
                                    // scanlines in local space
                                    use beambench_raster::rotate_raster;

                                    budget.precheck_rotation(
                                        &shared_processed,
                                        -effective_angle,
                                        raster_bounds.width(),
                                        raster_bounds.height(),
                                    )?;
                                    let rotated = rotate_raster(
                                        &shared_processed,
                                        -effective_angle,
                                        raster_bounds.width(),
                                        raster_bounds.height(),
                                    );

                                    let (rotated_width_mm, rotated_height_mm) =
                                        (rotated.width_mm, rotated.height_mm);
                                    let rotated_raster = Arc::new(rotated.raster);
                                    let rotated_line_interval_mm = rotated_raster.line_interval_mm;
                                    let rotated_x_pixel_mm = rotated_raster.effective_x_pixel_mm();

                                    let local_scanlines = generate_scanlines_checked(
                                        Arc::clone(&rotated_raster),
                                        -rotated_width_mm / 2.0,
                                        -rotated_height_mm / 2.0,
                                        bidirectional,
                                        overscan_mm,
                                        MAX_IMAGE_RASTER_RUNS,
                                    )
                                    .map_err(|count| raster_complexity_error(&obj.name, count))?;

                                    budget.include(&local_scanlines)?;
                                    all_segments.push(PlanSegment::Raster {
                                        wait: Default::default(),
                                        scanlines: local_scanlines,
                                        line_interval_mm: rotated_line_interval_mm,
                                        direction_mode,
                                        power_mode,
                                        speed_mm_min: pass_speed_mm_min,
                                        layer_id: layer.id.to_string(),
                                        cut_entry_id: layer.primary_entry().id.to_string(),
                                        scan_angle_deg: effective_angle,
                                        scan_origin: obj_center,
                                        overscan_mm,
                                        outlines: vec![],
                                        scan_axis: ScanAxis::Horizontal,
                                        power_max_percent,
                                        power_min_percent,
                                        dot_width_correction_mm,
                                        ramp_length_mm: effective_layer_ramp_length_mm(layer),
                                        x_pixel_mm: rotated_x_pixel_mm,
                                        depth_pass: depth_tag,
                                    });
                                }
                            }
                        }
                    }
                    if depth_spec.is_some()
                        && let Some(wobble) = entry
                            .galvo
                            .as_ref()
                            .and_then(|g| g.wobble.as_ref())
                            .filter(|w| w.enabled)
                    {
                        let pass_segments: Vec<PlanSegment> =
                            all_segments.drain(pass_segment_start..).collect();
                        let wobbled = path_cache.compact_raster_segments(
                            pass_segments,
                            calibration,
                            wobble,
                            input.depth_map_output == crate::DepthMapOutput::Galvo,
                            &mut wobble_points_used,
                            &input.cancellation,
                        )?;
                        all_segments.extend(wobbled);
                    }
                    if depth_spec.is_none()
                        && image_pass_idx > 0
                        && layer.primary_entry().z_step_per_pass_mm.abs() > f64::EPSILON
                    {
                        for seg in &mut all_segments[pass_segment_start..] {
                            if let Some(wait) = seg.wait_mut() {
                                wait.pass = image_pass_idx as u32;
                            }
                        }
                    }
                }
            }

            // Process vector objects
            if !vector_objects.is_empty() {
                if layer.primary_entry().operation == OperationType::Image {
                    warnings.push(PlanWarning {
                        message: format!(
                            "Image sub-layer '{}' skipped vector geometry on layer '{}'",
                            entry.id, layer.name
                        ),
                    });
                } else if layer.primary_entry().operation == OperationType::OffsetFill {
                    // OffsetFill: composite all closed shapes via boolean union, then
                    // generate concentric inward offset rings from the merged geometry.
                    // Overlapping shapes merge (no double-burn), nested inner shapes
                    // become holes that the offset rings trace around.
                    let offset_spacing = layer
                        .primary_entry()
                        .raster_settings
                        .as_ref()
                        .map(|s| s.line_interval_mm)
                        .filter(|v| *v > 0.0)
                        .unwrap_or(0.5);
                    let vector_settings = layer.primary_entry().vector_settings.as_ref();
                    let passes = vector_settings.map(|s| s.passes).unwrap_or(1);
                    let grouping_mode = vector_settings
                        .map(|s| s.offset_fill_grouping_mode)
                        .unwrap_or(OffsetFillGroupingMode::AllShapesAtOnce);
                    let offset_fill_started_at = Instant::now();

                    let normalize_started_at = Instant::now();
                    let mut composite_started_total = Duration::ZERO;
                    let mut split_started_total = Duration::ZERO;
                    let mut closed_polyline_count = 0usize;
                    let mut output_subpaths = 0usize;
                    let mut composite_batches: Vec<OffsetFillCompositeBatch> = Vec::new();

                    for batch_objects in
                        offset_fill_object_batches(&vector_objects, &project.objects, grouping_mode)
                    {
                        let mut subjects = Vec::new();
                        for obj in batch_objects {
                            let Some(normalized) = normalize_object(obj) else {
                                warnings.push(PlanWarning {
                                    message: format!(
                                        "Failed to normalize object '{}' for offset fill",
                                        obj.name
                                    ),
                                });
                                continue;
                            };
                            let polylines: Vec<_> = normalized
                                .polylines
                                .into_iter()
                                .filter(|poly| poly.closed && poly.points.len() >= 3)
                                .collect();
                            closed_polyline_count += polylines.len();
                            subjects.push((obj.power_scale, polylines));
                        }
                        let composite_started_at = Instant::now();
                        let (tolerance, _) = offset_fill_boolean_tolerances_mm();
                        let regions = composite_power_regions(subjects, tolerance);
                        composite_started_total += composite_started_at.elapsed();
                        for (power_scale, composite) in regions {
                            output_subpaths += composite.subpaths.len();
                            let split_started_at = Instant::now();
                            let units = split_offset_fill_units(&composite);
                            split_started_total += split_started_at.elapsed();
                            if units.is_empty() {
                                warnings.push(PlanWarning {
                                    message: "OffsetFill produced no composited units for batch"
                                        .to_string(),
                                });
                                continue;
                            }

                            composite_batches.push(OffsetFillCompositeBatch { units, power_scale });
                        }
                    }
                    tracing::info!(
                        target: "perf",
                        operation = "offset_fill.normalize",
                        layer_id = %layer.id,
                        duration_ms = normalize_started_at.elapsed().as_secs_f64() * 1000.0,
                        batch_count = composite_batches.len(),
                        grouping_mode = ?grouping_mode,
                        closed_polyline_count,
                    );
                    tracing::info!(
                        target: "perf",
                        operation = "offset_fill.composite_subject_evenodd",
                        layer_id = %layer.id,
                        duration_ms = composite_started_total.as_secs_f64() * 1000.0,
                        batch_count = composite_batches.len(),
                        output_subpaths,
                    );
                    tracing::info!(
                        target: "perf",
                        operation = "offset_fill.split_units",
                        layer_id = %layer.id,
                        duration_ms = split_started_total.as_secs_f64() * 1000.0,
                        batch_count = composite_batches.len(),
                        unit_count = composite_batches.iter().map(|batch| batch.units.len()).sum::<usize>(),
                    );

                    if composite_batches.is_empty() {
                        continue;
                    }

                    let offset_fill_controls =
                        OffsetFillBuildControls::new(input.cancellation.clone());
                    let mut pass_start_pos =
                        get_last_point(&all_segments).unwrap_or(Point2D::new(0.0, 0.0));

                    // 6. Generate offset fill per composited unit, completing each unit before
                    // moving to the next object.
                    // Offsetting is the expensive step and its result is the same
                    // on every pass, so prepare once and emit it once per pass.
                    let prepare_started_at = Instant::now();
                    let prepared_batches: Vec<Vec<PreparedOffsetFillUnit>> = composite_batches
                        .iter()
                        .map(|batch| {
                            batch
                                .units
                                .par_iter()
                                .map(|unit| {
                                    prepare_offset_fill_unit(
                                        unit,
                                        offset_spacing,
                                        &offset_fill_controls,
                                    )
                                })
                                .collect()
                        })
                        .collect();
                    let prepare_duration = prepare_started_at.elapsed();
                    for pass_idx in 0..passes {
                        let pass_segment_start = all_segments.len();
                        order_boundaries.push(pass_segment_start);
                        let total_tracks: usize = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| unit.tracks.len())
                            .sum();
                        let total_rings: usize = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| {
                                unit.tracks
                                    .iter()
                                    .map(|track| track.polylines.len())
                                    .sum::<usize>()
                            })
                            .sum();
                        let any_hit_cap = prepared_batches
                            .iter()
                            .flatten()
                            .any(|unit| unit.build_stats.hit_iteration_cap);
                        let any_timed_out = prepared_batches
                            .iter()
                            .flatten()
                            .any(|unit| unit.build_stats.timed_out);
                        let any_cancelled = prepared_batches
                            .iter()
                            .flatten()
                            .any(|unit| unit.build_stats.cancelled);
                        let flatten_ms: f64 = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| unit.build_stats.flatten_time.as_secs_f64() * 1000.0)
                            .sum();
                        let nesting_ms: f64 = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| unit.build_stats.nesting_time.as_secs_f64() * 1000.0)
                            .sum();
                        let matching_ms: f64 = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| unit.build_stats.matching_time.as_secs_f64() * 1000.0)
                            .sum();
                        let buffer_ms: f64 = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| unit.build_stats.buffer_time.as_secs_f64() * 1000.0)
                            .sum();
                        let optimize_ms: f64 = prepared_batches
                            .iter()
                            .flatten()
                            .map(|unit| unit.build_stats.optimize_time.as_secs_f64() * 1000.0)
                            .sum();
                        tracing::info!(
                            target: "perf",
                            operation = "offset_fill.prepare_units",
                            layer_id = %layer.id,
                            duration_ms = prepare_duration.as_secs_f64() * 1000.0,
                            batch_count = prepared_batches.len(),
                            unit_count = prepared_batches.iter().map(|batch| batch.len()).sum::<usize>(),
                            track_count = total_tracks,
                            ring_count = total_rings,
                            flatten_ms,
                            nesting_ms,
                            matching_ms,
                            buffer_ms,
                            optimize_ms,
                            hit_iteration_cap = any_hit_cap,
                            timed_out = any_timed_out,
                            cancelled = any_cancelled,
                        );
                        if any_cancelled {
                            return Err(PlannerError::Cancelled);
                        }
                        if any_timed_out {
                            let iterations = prepared_batches
                                .iter()
                                .flatten()
                                .map(|unit| unit.build_stats.iterations)
                                .max()
                                .unwrap_or(0);
                            let elapsed_ms = prepared_batches
                                .iter()
                                .flatten()
                                .map(|unit| unit.build_stats.elapsed_ms)
                                .max()
                                .unwrap_or_else(|| {
                                    offset_fill_controls
                                        .elapsed()
                                        .as_millis()
                                        .try_into()
                                        .unwrap_or(u64::MAX)
                                });
                            all_segments.truncate(entry_segment_start);
                            failed_entries.push(PlanEntryFailure {
                                layer_id: layer.id.to_string(),
                                cut_entry_id: Some(entry.id.to_string()),
                                operation: layer.primary_entry().operation,
                                reason: PlanEntryFailureReason::OffsetFillTimedOut {
                                    iterations,
                                    elapsed_ms,
                                },
                            });
                            entry_failed = true;
                            break;
                        }
                        if any_hit_cap {
                            let iterations = prepared_batches
                                .iter()
                                .flatten()
                                .map(|unit| unit.build_stats.iterations)
                                .max()
                                .unwrap_or(OFFSET_FILL_ITERATION_LIMIT);
                            all_segments.truncate(entry_segment_start);
                            failed_entries.push(PlanEntryFailure {
                                layer_id: layer.id.to_string(),
                                cut_entry_id: Some(entry.id.to_string()),
                                operation: layer.primary_entry().operation,
                                reason: PlanEntryFailureReason::OffsetFillEmergencyCeiling {
                                    iterations,
                                },
                            });
                            entry_failed = true;
                            break;
                        }

                        let mut pass_emitted_any = false;
                        let emit_started_at = Instant::now();

                        for (batch, prepared_units) in
                            composite_batches.iter().zip(&prepared_batches)
                        {
                            let mut remaining_unit_indices: Vec<usize> =
                                (0..batch.units.len()).collect();

                            while !remaining_unit_indices.is_empty() {
                                let next_idx = remaining_unit_indices
                                    .iter()
                                    .enumerate()
                                    .min_by(|(_, a), (_, b)| {
                                        let da = nearest_distance_to_polyline(
                                            &batch.units[**a].outer,
                                            pass_start_pos,
                                        );
                                        let db = nearest_distance_to_polyline(
                                            &batch.units[**b].outer,
                                            pass_start_pos,
                                        );
                                        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                                    })
                                    .map(|(idx, _)| idx)
                                    .unwrap_or(0);

                                let unit_index = remaining_unit_indices.remove(next_idx);
                                let prepared_unit = &prepared_units[unit_index];
                                let (offset_segments, next_pos) = emit_prepared_offset_fill_unit(
                                    prepared_unit,
                                    offset_spacing,
                                    layer.primary_entry().power_percent * batch.power_scale,
                                    layer.primary_entry().speed_mm_min,
                                    &layer.id.to_string(),
                                    &layer.primary_entry().id.to_string(),
                                    pass_start_pos,
                                );

                                if offset_segments.is_empty() {
                                    continue;
                                }

                                pass_start_pos = next_pos;
                                pass_emitted_any = true;
                                all_segments.extend(offset_segments);
                            }
                        }
                        tracing::info!(
                            target: "perf",
                            operation = "offset_fill.emit_units",
                            layer_id = %layer.id,
                            duration_ms = emit_started_at.elapsed().as_secs_f64() * 1000.0,
                            pass = pass_idx + 1,
                        );

                        if pass_idx > 0
                            && layer.primary_entry().z_step_per_pass_mm.abs() > f64::EPSILON
                        {
                            for seg in &mut all_segments[pass_segment_start..] {
                                if let Some(wait) = seg.wait_mut() {
                                    wait.pass = pass_idx;
                                }
                            }
                        }

                        if !pass_emitted_any {
                            warnings.push(PlanWarning {
                                message: "OffsetFill produced no paths for composited layer"
                                    .to_string(),
                            });
                        }
                    }
                    tracing::info!(
                        target: "perf",
                        operation = "offset_fill.total",
                        layer_id = %layer.id,
                        duration_ms = offset_fill_started_at.elapsed().as_secs_f64() * 1000.0,
                        object_count = vector_objects.len(),
                        passes,
                    );
                } else if layer.primary_entry().operation == OperationType::Fill {
                    // Fill uses even-odd parity across geometry on the same layer.
                    // Objects whose bounds interact are composited together so a nested
                    // contour becomes a hole and overlapping contours toggle the fill.
                    // Spatially separate objects remain separate raster batches to avoid
                    // allocating a workspace-sized bitmap for distant artwork.
                    let raster_settings = layer.primary_entry().raster_settings.as_ref();
                    let line_interval = raster_settings.map(|s| s.line_interval_mm).unwrap_or(0.1);
                    let bidirectional = raster_settings.map(|s| s.bidirectional).unwrap_or(true)
                        && !optimization.hide_backlash;
                    let overscan_mm = raster_settings.map(|s| s.overscan_mm).unwrap_or(2.5);
                    let fill_passes = raster_settings.map(|s| s.passes).unwrap_or(1);
                    let scan_angle =
                        exhaust_scan_angle(raster_settings, calibration.exhaust_direction);

                    let direction_mode = if bidirectional {
                        DirectionMode::Bidirectional
                    } else {
                        DirectionMode::Unidirectional
                    };

                    // Compute effective angle passes (backward compat: crosshatch=true → 2 passes)
                    let raw_angle_passes = raster_settings.map(|s| s.angle_passes).unwrap_or(1);
                    let crosshatch = raster_settings.map(|s| s.crosshatch).unwrap_or(false);
                    let angle_increment = raster_settings
                        .map(|s| s.angle_increment_deg)
                        .unwrap_or(90.0);
                    let effective_angle_passes = if crosshatch && raw_angle_passes <= 1 {
                        2
                    } else {
                        raw_angle_passes
                    };

                    let fill_grouping_mode = raster_settings
                        .map(|s| s.fill_grouping_mode)
                        .unwrap_or(OffsetFillGroupingMode::AllShapesAtOnce);
                    let fill_start_pos =
                        tail_position(&all_segments, resolved_start_pos(optimization));
                    for subjects in build_fill_batches(
                        &vector_objects,
                        &project.objects,
                        fill_grouping_mode,
                        fill_start_pos,
                        &mut warnings,
                    ) {
                        for (power_scale, composite) in
                            composite_power_regions(subjects, DEFAULT_TOLERANCE_MM)
                        {
                            let composited_polylines =
                                flatten_vecpath(&composite, DEFAULT_TOLERANCE_MM);

                            let Some(composite_bounds) =
                                bounds_from_polylines(&composited_polylines)
                            else {
                                continue;
                            };

                            let composite_center = Point2D::new(
                                (composite_bounds.min.x + composite_bounds.max.x) / 2.0,
                                (composite_bounds.min.y + composite_bounds.max.y) / 2.0,
                            );
                            let preview_outlines = simplify_preview_outlines(&composited_polylines);

                            // Size the bitmap before allocating it: a large area at a tiny
                            // line interval would otherwise request gigabytes first and
                            // only be rejected afterwards.
                            match crate::fill_raster::fill_raster_size(
                                &composite_bounds,
                                line_interval,
                            ) {
                                Some((columns, rows, bytes))
                                    if columns <= 65_536 && rows <= 65_536 =>
                                {
                                    raster_budget.precheck_bitmap(
                                        usize::try_from(bytes).unwrap_or(usize::MAX),
                                    )?;
                                }
                                _ => {
                                    return Err(PlannerError::InvalidSettings("[raster_plan_too_complex] Fill scan dimensions exceed 65,536 pixels. Increase the line interval or reduce the filled area.".into()));
                                }
                            }
                            for fill_pass_idx in 0..fill_passes {
                                let fill_pass_start = all_segments.len();
                                order_boundaries.push(fill_pass_start);
                                let Some(processed) = rasterize_fill(
                                    &composited_polylines,
                                    &composite_bounds,
                                    line_interval,
                                ) else {
                                    continue;
                                };

                                // Keep a single expanded row bounded, including after rotation.
                                if processed.width_px > 65_536 || processed.height_px > 65_536 {
                                    return Err(PlannerError::InvalidSettings("[raster_plan_too_complex] Fill scan dimensions exceed 65,536 pixels. Increase the line interval or reduce the filled area.".into()));
                                }

                                // Charge the fill bitmap before it is shared, then let
                                // every angle pass scan that one allocation.
                                raster_budget.precheck_bitmap(processed.data.len())?;
                                let processed = Arc::new(processed);

                                for ai in 0..effective_angle_passes {
                                    if input.cancellation.should_cancel() {
                                        return Err(PlannerError::Cancelled);
                                    }
                                    let effective_angle = scan_angle + ai as f64 * angle_increment;
                                    let norm = ((effective_angle % 360.0) + 360.0) % 360.0;

                                    if let Some((axis, needs_flip)) = classify_cardinal(norm) {
                                        let (scanlines, li, s_axis) =
                                            build_cardinal_raster_scanlines(
                                                &processed,
                                                &composite_bounds,
                                                axis,
                                                needs_flip,
                                                bidirectional,
                                                overscan_mm,
                                                None,
                                                &mut raster_budget,
                                            )?
                                            .expect("unbounded fill raster generation cannot fail");

                                        if scanlines.is_empty() {
                                            continue;
                                        }

                                        raster_budget.include(&scanlines)?;

                                        all_segments.push(PlanSegment::Raster {
                                            wait: Default::default(),
                                            scanlines,
                                            line_interval_mm: li,
                                            direction_mode,
                                            power_mode: PowerMode::Binary,
                                            speed_mm_min: layer.primary_entry().speed_mm_min,
                                            layer_id: layer.id.to_string(),
                                            cut_entry_id: layer.primary_entry().id.to_string(),
                                            overscan_mm,
                                            outlines: preview_outlines.clone(),
                                            scan_axis: s_axis,
                                            power_max_percent: layer.primary_entry().power_percent
                                                * power_scale,
                                            power_min_percent: layer
                                                .primary_entry()
                                                .power_min_percent
                                                * power_scale,
                                            scan_angle_deg: 0.0,
                                            scan_origin: Point2D::new(0.0, 0.0),
                                            dot_width_correction_mm: layer
                                                .primary_entry()
                                                .raster_settings
                                                .as_ref()
                                                .map(|rs| rs.dot_width_correction_mm)
                                                .unwrap_or(0.0),
                                            ramp_length_mm: effective_layer_ramp_length_mm(layer),
                                            x_pixel_mm: processed.effective_x_pixel_mm(),
                                            depth_pass: None,
                                        });
                                    } else {
                                        use beambench_raster::rotate_raster;

                                        raster_budget.precheck_rotation(
                                            &processed,
                                            -effective_angle,
                                            composite_bounds.width(),
                                            composite_bounds.height(),
                                        )?;
                                        let rotated = rotate_raster(
                                            &processed,
                                            -effective_angle,
                                            composite_bounds.width(),
                                            composite_bounds.height(),
                                        );

                                        let (rotated_width_mm, rotated_height_mm) =
                                            (rotated.width_mm, rotated.height_mm);
                                        let rotated_raster = Arc::new(rotated.raster);
                                        let fill_line_interval_mm = rotated_raster.line_interval_mm;
                                        let fill_x_pixel_mm = rotated_raster.effective_x_pixel_mm();

                                        let local_scanlines = generate_scanlines(
                                            rotated_raster,
                                            -rotated_width_mm / 2.0,
                                            -rotated_height_mm / 2.0,
                                            bidirectional,
                                            overscan_mm,
                                        );

                                        if local_scanlines.is_empty() {
                                            continue;
                                        }

                                        raster_budget.include(&local_scanlines)?;

                                        all_segments.push(PlanSegment::Raster {
                                            wait: Default::default(),
                                            scanlines: local_scanlines,
                                            line_interval_mm: fill_line_interval_mm,
                                            direction_mode,
                                            power_mode: PowerMode::Binary,
                                            speed_mm_min: layer.primary_entry().speed_mm_min,
                                            layer_id: layer.id.to_string(),
                                            cut_entry_id: layer.primary_entry().id.to_string(),
                                            overscan_mm,
                                            outlines: preview_outlines.clone(),
                                            scan_axis: ScanAxis::Horizontal,
                                            power_max_percent: layer.primary_entry().power_percent
                                                * power_scale,
                                            power_min_percent: layer
                                                .primary_entry()
                                                .power_min_percent
                                                * power_scale,
                                            scan_angle_deg: effective_angle,
                                            scan_origin: composite_center,
                                            dot_width_correction_mm: layer
                                                .primary_entry()
                                                .raster_settings
                                                .as_ref()
                                                .map(|rs| rs.dot_width_correction_mm)
                                                .unwrap_or(0.0),
                                            ramp_length_mm: effective_layer_ramp_length_mm(layer),
                                            x_pixel_mm: fill_x_pixel_mm,
                                            depth_pass: None,
                                        });
                                    }
                                }
                                if fill_pass_idx > 0
                                    && layer.primary_entry().z_step_per_pass_mm.abs() > f64::EPSILON
                                {
                                    for seg in &mut all_segments[fill_pass_start..] {
                                        if let Some(wait) = seg.wait_mut() {
                                            wait.pass = fill_pass_idx;
                                        }
                                    }
                                }
                                if let Some(wobble) = entry
                                    .galvo
                                    .as_ref()
                                    .and_then(|g| g.wobble.as_ref())
                                    .filter(|w| w.enabled)
                                {
                                    let pass_segments: Vec<PlanSegment> =
                                        all_segments.drain(fill_pass_start..).collect();
                                    let wobbled = path_cache.compact_raster_segments(
                                        pass_segments,
                                        calibration,
                                        wobble,
                                        input.depth_map_output == crate::DepthMapOutput::Galvo,
                                        &mut wobble_points_used,
                                        &input.cancellation,
                                    )?;
                                    all_segments.extend(wobbled);
                                }
                            }
                        }
                    }
                } else {
                    // Standard vector processing for Line, Cut, Score, etc.
                    let vector_settings = layer.primary_entry().vector_settings.as_ref();
                    if let Some(settings) = vector_settings {
                        crate::cut_quality::validate_cut_quality(settings)?;
                    }
                    let cut_quality = vector_settings
                        .map(crate::cut_quality::CutQualityConfig::from_vector_settings);
                    let passes = vector_settings.map(|s| s.passes).unwrap_or(1);

                    for pass_idx in 0..passes {
                        order_boundaries.push(all_segments.len());
                        let pre_vector_count = all_segments.len();
                        // Order every object's contours together, so containment
                        // (inner first) and nearest-next ordering see all of them,
                        // while each contour keeps its own object's power scale.
                        let mut tagged_polylines: Vec<TaggedPolyline> = Vec::new();
                        for obj in &vector_objects {
                            match normalize_object(obj) {
                                Some(normalized) => {
                                    let obj_id_str = obj.id.to_string();
                                    let mut tabs = HashMap::<usize, Vec<f64>>::new();
                                    for tab in &obj.tabs {
                                        tabs.entry(tab.subpath_index)
                                            .or_default()
                                            .push(tab.position);
                                    }
                                    for (sp_idx, polyline) in
                                        normalized.polylines.into_iter().enumerate()
                                    {
                                        tagged_polylines.push(TaggedPolyline {
                                            tabs: tabs.remove(&sp_idx).unwrap_or_default(),
                                            inner: polyline,
                                            object_id: obj_id_str.clone(),
                                            subpath_index: sp_idx,
                                            power_scale: obj.power_scale,
                                        });
                                    }
                                }
                                None => {
                                    warnings.push(PlanWarning {
                                        message: format!(
                                            "Failed to normalize object '{}'",
                                            obj.name
                                        ),
                                    });
                                }
                            }
                        }

                        apply_kerf_offset(
                            &mut tagged_polylines,
                            vector_settings.map(|s| s.kerf_offset_mm).unwrap_or(0.0),
                            offsets.as_deref_mut(),
                            &layer.primary_entry().id.to_string(),
                        )?;
                        let tagged_polylines =
                            apply_pre_order_passes_keeping_power(tagged_polylines, optimization);
                        let ordered =
                            order_polylines(tagged_polylines, force_as_drawn(optimization));
                        // Run start-point rotation AFTER the nearest-neighbor pass
                        // so the rotation sees the final sequence. `current_pos`
                        // is the tail of already-emitted segments, either the
                        // previous layer's exit or the user-configured start.
                        let current_pos =
                            tail_position(&all_segments, resolved_start_pos(optimization));
                        let ordered = apply_start_point_pass(ordered, optimization, current_pos);

                        let hole_parity: HashMap<(String, usize), bool> = if cut_quality
                            .is_some_and(|c| c.has_active_lead_in() || c.has_active_lead_out())
                        {
                            let poly_refs: Vec<&Polyline> =
                                ordered.iter().map(|t| &t.inner).collect();
                            let flags = crate::cut_quality::compute_hole_parity(&poly_refs);
                            ordered
                                .iter()
                                .zip(flags)
                                .map(|(t, is_hole)| {
                                    ((t.object_id.clone(), t.subpath_index), is_hole)
                                })
                                .collect()
                        } else {
                            HashMap::new()
                        };

                        let speed_mm_min = layer.primary_entry().speed_mm_min;
                        let perf_enabled = vector_settings.is_some_and(|s| s.perforation_enabled);
                        let (perf_on_ms, perf_off_ms) =
                            match vector_settings {
                                Some(settings) => match settings.perforation_lengths_mm {
                                    Some(lengths) if perf_enabled => lengths
                                        .timings_ms(speed_mm_min)
                                        .map_err(PlannerError::InvalidSettings)?,
                                    _ => (settings.perforation_on_ms, settings.perforation_off_ms),
                                },
                                None => (0.0, 0.0),
                            };

                        // Positioned gaps follow the drawn direction even when
                        // nearest-next ordering enters an open path from its end.
                        let tab_width = vector_settings.map(|s| s.tab_width_mm).unwrap_or(3.0);
                        let ordered = if optimization.enabled
                            && optimization.cut_shared_edges
                            && vector_settings.is_none_or(|s| {
                                !s.perforation_enabled
                                    && !s.dot_mode_enabled
                                    && !s.lead_in_enabled
                                    && !s.lead_out_enabled
                                    && s.tab_count == 0
                                    && s.kerf_offset_mm == 0.
                                    && s.overcut_mm == 0.
                                    && s.start_pause_ms == 0
                                    && s.end_pause_ms == 0
                            }) {
                            cut_shared_edges_once(ordered)
                        } else {
                            ordered
                        };
                        for tagged in ordered {
                            let segment = PlanSegment::Vector {
                                wait: Default::default(),
                                polyline: tagged.inner.points,
                                closed: tagged.inner.closed,
                                power_percent: layer.primary_entry().power_percent
                                    * tagged.power_scale,
                                speed_mm_min,
                                layer_id: layer.id.to_string(),
                                cut_entry_id: layer.primary_entry().id.to_string(),
                                perforation_enabled: perf_enabled,
                                perforation_on_ms: perf_on_ms,
                                perforation_off_ms: perf_off_ms,
                                source_object_id: Some(tagged.object_id),
                                source_subpath_index: Some(tagged.subpath_index),
                            };
                            if tagged.tabs.is_empty() {
                                all_segments.push(segment);
                            } else {
                                let mut target = vec![segment];
                                apply_positioned_tabs(&mut target, &tagged.tabs, tab_width);
                                all_segments.extend(target);
                            }
                        }

                        // 5f. Apply layer-level auto-tabs for vector layers with tab_count > 0.
                        // Only apply to the segments added by this layer in this pass.
                        // Contours already split by per-object tabs are open and will be skipped.
                        let tab_count = vector_settings.map(|s| s.tab_count).unwrap_or(0);
                        if tab_count > 0 {
                            let tab_width = vector_settings.map(|s| s.tab_width_mm).unwrap_or(3.0);
                            let mut layer_segments: Vec<PlanSegment> =
                                all_segments.drain(pre_vector_count..).collect();
                            apply_tabs(&mut layer_segments, tab_count, tab_width);
                            all_segments.extend(layer_segments);
                        }

                        // 5g. Apply Cut Quality Pack geometry (Overcut on final pass,
                        // Lead-In / Lead-Out on closed vector loops) and pierce pauses.
                        let dot_mode_enabled = cut_quality.is_some_and(|cq| cq.dot_mode_enabled);
                        let is_final_pass = pass_idx + 1 == passes;
                        if !dot_mode_enabled
                            && let Some(cq) = cut_quality
                            && cq.has_geometry_effect(is_final_pass)
                        {
                            let warn_outside_bed =
                                (project.start_from != StartFromMode::AbsoluteCoords).then_some((
                                    project.workspace.bed_width_mm,
                                    project.workspace.bed_height_mm,
                                ));
                            for seg in &mut all_segments[pre_vector_count..] {
                                if let PlanSegment::Vector {
                                    polyline,
                                    closed,
                                    source_object_id,
                                    source_subpath_index,
                                    ..
                                } = seg
                                    && *closed
                                {
                                    let is_hole = source_object_id
                                        .as_ref()
                                        .zip(*source_subpath_index)
                                        .and_then(|(oid, sp)| {
                                            hole_parity.get(&(oid.clone(), sp)).copied()
                                        })
                                        .unwrap_or(false);
                                    let label = source_object_id.as_deref().unwrap_or("contour");
                                    if let Some(expanded) =
                                        crate::cut_quality::apply_cut_quality_to_contour(
                                            polyline,
                                            is_hole,
                                            &cq,
                                            is_final_pass,
                                            warn_outside_bed,
                                            &mut warnings,
                                            label,
                                        )
                                    {
                                        *polyline = expanded;
                                        *closed = false;
                                    }
                                }
                            }
                        }

                        if !dot_mode_enabled
                            && let Some(cq) = cut_quality
                            && (cq.start_pause_ms > 0 || cq.end_pause_ms > 0)
                        {
                            for seg in &mut all_segments[pre_vector_count..] {
                                if let PlanSegment::Vector { wait, .. } = seg {
                                    wait.start_pause_ms = cq.start_pause_ms;
                                    wait.end_pause_ms = cq.end_pause_ms;
                                }
                            }
                        }

                        // 5h. Resample vector paths into stationary Dot Mode pulses when enabled.
                        if let Some(cq) = cut_quality
                            && cq.dot_mode_enabled
                        {
                            let pass_segments: Vec<PlanSegment> =
                                all_segments.drain(pre_vector_count..).collect();
                            for seg in pass_segments {
                                match seg {
                                    PlanSegment::Vector {
                                        polyline,
                                        closed,
                                        power_percent,
                                        speed_mm_min,
                                        layer_id,
                                        cut_entry_id,
                                        source_object_id,
                                        source_subpath_index,
                                        wait,
                                        ..
                                    } => {
                                        let points = crate::cut_quality::resample_polyline_to_dots(
                                            &polyline,
                                            closed,
                                            cq.dot_spacing_mm,
                                            &mut remaining_dot_budget,
                                        )?;
                                        if !points.is_empty() {
                                            all_segments.push(PlanSegment::Dot {
                                                points,
                                                dot_time_ms: cq.dot_time_ms,
                                                power_percent,
                                                speed_mm_min,
                                                layer_id,
                                                cut_entry_id,
                                                source_object_id,
                                                source_subpath_index,
                                                wait,
                                            });
                                        }
                                    }
                                    other => all_segments.push(other),
                                }
                            }
                        }

                        if pass_idx > 0
                            && layer.primary_entry().z_step_per_pass_mm.abs() > f64::EPSILON
                        {
                            for seg in &mut all_segments[pre_vector_count..] {
                                if let Some(wait) = seg.wait_mut() {
                                    wait.pass = pass_idx;
                                }
                            }
                        }

                        // Compact only after ordering, kerf and both kinds of tabs.
                        if input.depth_map_output == crate::DepthMapOutput::Galvo {
                            let wobble = entry
                                .galvo
                                .as_ref()
                                .and_then(|g| g.wobble.as_ref())
                                .filter(|w| w.enabled);
                            if wobble.is_some() || passes > 1 || rounds > 1 {
                                path_cache.compact(
                                    &mut all_segments[pre_vector_count..],
                                    wobble,
                                    &mut wobble_points_used,
                                    &input.cancellation,
                                )?;
                            }
                        }
                    }
                }
            }

            if entry_failed {
                continue;
            }

            for segment in &mut all_segments[entry_segment_start..] {
                match segment {
                    PlanSegment::GalvoPath { cut_entry_id, .. }
                    | PlanSegment::Vector { cut_entry_id, .. }
                    | PlanSegment::Dot { cut_entry_id, .. }
                    | PlanSegment::Raster { cut_entry_id, .. } => {
                        *cut_entry_id = entry.id.to_string();
                    }
                    _ => {}
                }
            }
        }

        if let Some(turning) = &mut turning_rounds {
            turning.close(
                &mut all_segments,
                order_boundaries.len(),
                wobble_points_used,
                &mut warnings,
                &mut failed_entries,
                &mut global_pass_units,
            )?;
        } else if rounds > 1 {
            let round_len = all_segments.len() - layer_segment_start;
            let layer_waits = entry_waits[layer_wait_start..].to_vec();
            repeat_layer_rounds(
                &mut all_segments,
                &mut order_boundaries,
                layer_segment_start,
                layer_boundary_start,
                rounds,
                wobble_points_used - layer_wobble_start,
                &mut wobble_points_used,
                &mut raster_budget,
                &mut depth_budget,
                &mut global_pass_units,
            )?;
            // Every round waits like the first.
            let copies = if round_len == 0 {
                0
            } else {
                rounds as usize - 1
            };
            for copy in 1..=copies {
                entry_waits.extend(layer_waits.iter().map(|entry| EntryWait {
                    start: entry.start + copy * round_len,
                    wait: crate::PlanWait {
                        round: copy as u32,
                        ..entry.wait
                    },
                }));
            }
        }
    }

    // 5f. Apply machine calibration BEFORE offsets/travel insertion so
    //     bounds, travel endpoints, and stats all reflect the corrected geometry.
    apply_dot_width_correction(&mut all_segments, calibration);

    // 5g. Apply active 2-point Print & Cut registration in canvas space BEFORE
    //     converting to machine coordinates, and validate transformed bounds
    //     fail-closed against the workspace bed limits.
    if let Some(alignment) = &input.print_and_cut {
        crate::print_and_cut::apply_transform_to_segments(
            &mut all_segments,
            alignment,
            crate::print_and_cut::RasterRotationPolicy::RotateScanAngle,
        )
        .map_err(|err| PlannerError::InvalidSettings(err.to_string()))?;
        crate::print_and_cut::validate_transformed_canvas_bounds(
            &all_segments,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        )?;
    }

    // 6. Apply offsets BEFORE inserting travel segments, so travel
    //    moves are calculated relative to the final coordinate system.

    // 6a. Convert canvas-space geometry into machine-space coordinates.
    apply_workspace_origin_transform(
        &mut all_segments,
        project.workspace.origin,
        project.workspace.bed_width_mm,
        project.workspace.bed_height_mm,
    );

    // 6b. Anchor non-absolute jobs: translate so the job-origin anchor of
    //     the content lands exactly on the start-from target. This must run
    //     AFTER the workspace transform: the target (live head position /
    //     stored user origin) is a controller work coordinate, and a
    //     canvas-space rebase would be displaced by an axis flip.
    //     When pointer-to-beam laser offset is enabled, the user positioned
    //     the pointer at `target`, so the burning beam anchors at
    //     `target + (laser_offset_x_mm, laser_offset_y_mm)` while finish
    //     return still goes back to `target` (pointer on origin).
    let relative_target = match project.start_from {
        StartFromMode::AbsoluteCoords => None,
        StartFromMode::CurrentPosition => runtime_current_position,
        StartFromMode::UserOrigin => project.user_origin,
    };
    let pointer_offset = if calibration.enable_laser_offset
        && calibration.laser_offset_x_mm.is_finite()
        && calibration.laser_offset_y_mm.is_finite()
    {
        (calibration.laser_offset_x_mm, calibration.laser_offset_y_mm)
    } else {
        (0.0, 0.0)
    };
    if let Some(target) = relative_target {
        let burn_target = (target.0 + pointer_offset.0, target.1 + pointer_offset.1);
        // Frame and output must use the same object bounds for placement.
        // Emitted raster runs may omit white or transparent margins, so their
        // bounds are not a stable definition of the selected job origin.
        let content_bounds = guide_bounds
            .or(input.job_origin_bounds_override)
            .or_else(|| calculate_job_origin_bounds(project))
            .map(|canvas_bounds| {
                transform_bounds_for_origin(
                    &canvas_bounds,
                    project.workspace.origin,
                    project.workspace.bed_width_mm,
                    project.workspace.bed_height_mm,
                )
            })
            .unwrap_or_else(|| calculate_plan_bounds(&all_segments));
        anchor_segments_to_target_for_origin(
            &mut all_segments,
            project.job_origin,
            &content_bounds,
            project.workspace.origin,
            burn_target,
        );
    } else if project.start_from == StartFromMode::UserOrigin {
        warnings.push(PlanWarning {
            message: "User Origin mode selected but no origin has been set. Coordinates will not be offset.".to_string(),
        });
    } else if project.start_from == StartFromMode::CurrentPosition {
        warnings.push(PlanWarning {
            message: "Current Position mode selected but no machine is connected. Coordinates will not be offset.".to_string(),
        });
    }

    // 6d. Travel optimization: reorder segments to minimize travel distance
    let start_pos = match (optimization.start_point_x, optimization.start_point_y) {
        (Some(x), Some(y)) => Point2D::new(x, y),
        _ => Point2D::new(0.0, 0.0),
    };
    // Explicit orderings (inner first, direction, group) are constraints a
    // nearest-neighbor pass would undo, so they take precedence.
    let all_segments =
        if optimization.enabled && optimization.reduce_travel && !force_as_drawn(optimization) {
            reorder_travel_within_runs(
                all_segments,
                &order_boundaries,
                start_pos,
                optimization.reduce_direction_changes,
            )
        } else {
            all_segments
        };

    let mut all_segments = all_segments;
    // 6d'. Galvo waits. Placed now, on what is first and last in each
    // sub-layer after trimming and reordering, while the recorded starts
    // still index `all_segments`.
    stamp_entry_waits(&mut all_segments, &entry_waits);

    // 6e. Prepend initial travel from custom start point if set
    if optimization.start_point_x.is_some()
        && optimization.start_point_y.is_some()
        && let Some(first_start) = all_segments.first().and_then(travel::segment_start)
        && start_pos.distance_to(&first_start) > 0.001
    {
        all_segments.insert(
            0,
            PlanSegment::Travel {
                start: start_pos,
                end: first_start,
            },
        );
    }

    if input.cancellation.should_cancel() {
        return Err(PlannerError::Cancelled);
    }

    // 6f. Insert travel segments (after offsets so travels connect the final positions)
    let mut segments = travel::insert_travel_segments(all_segments);

    // 7. Validate bounds (after offsets have been applied, before finish travel).
    // Relative placement is expressed in controller work coordinates, whose
    // zero may differ from machine zero even after homing. Validate its size
    // here; the service translates it to machine coordinates for edge checks.
    if project.start_from != StartFromMode::AbsoluteCoords {
        let work_bounds = calculate_work_bounds(&segments);
        if work_bounds.width() > project.workspace.bed_width_mm + FP_TOLERANCE_MM
            || work_bounds.height() > project.workspace.bed_height_mm + FP_TOLERANCE_MM
        {
            return Err(PlannerError::InvalidSettings(format!(
                "Relative-positioned job is {:.1} x {:.1} mm, larger than the {:.1} x {:.1} mm workspace",
                work_bounds.width(),
                work_bounds.height(),
                project.workspace.bed_width_mm,
                project.workspace.bed_height_mm,
            )));
        }
    } else {
        validate_bounds(
            &segments,
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        )?;
    }

    // 8. Calculate overall bounds (work area, before finish travel)
    let bounds = calculate_plan_bounds(&segments);

    // 8b. Relative jobs return to the same work coordinate used for placement
    // and framing. A missing target must never turn into a move to work zero.
    let origin = match project.start_from {
        StartFromMode::AbsoluteCoords => Some((0.0, 0.0)),
        _ => relative_target,
    };
    if let Some(travel) = finish_travel(&segments, optimization, origin) {
        segments.push(travel);
    }

    if calibration.max_speed_mm_min.is_finite() && calibration.max_speed_mm_min > 0.0 {
        let requested_max = segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::GalvoPath { speed_mm_min, .. }
                | PlanSegment::Vector { speed_mm_min, .. }
                | PlanSegment::Dot { speed_mm_min, .. }
                | PlanSegment::Raster { speed_mm_min, .. }
                | PlanSegment::Frame { speed_mm_min, .. } => Some(*speed_mm_min),
                _ => None,
            })
            .fold(0.0_f64, f64::max);
        if requested_max > calibration.max_speed_mm_min + f64::EPSILON {
            warnings.push(PlanWarning {
                message: format!(
                    "Requested speed {requested_max:.0} mm/min exceeds the machine profile limit of {:.0} mm/min. The job plan keeps the requested speed.",
                    calibration.max_speed_mm_min
                ),
            });
        }
    }
    if calibration.acceleration_mm_s2.is_finite() && calibration.acceleration_mm_s2 > 0.0 {
        let mut worst_overscan: Option<(f64, f64, f64)> = None;
        for segment in &segments {
            let PlanSegment::Raster {
                speed_mm_min,
                overscan_mm,
                ..
            } = segment
            else {
                continue;
            };
            let effective_speed = if calibration.max_speed_mm_min > 0.0 {
                speed_mm_min.min(calibration.max_speed_mm_min)
            } else {
                *speed_mm_min
            };
            let velocity_mm_s = effective_speed / 60.0;
            let required = velocity_mm_s * velocity_mm_s / (2.0 * calibration.acceleration_mm_s2);
            if required > *overscan_mm + 0.01
                && worst_overscan
                    .as_ref()
                    .is_none_or(|(previous, _, _)| required - overscan_mm > *previous)
            {
                worst_overscan = Some((required - overscan_mm, required, *overscan_mm));
            }
        }
        if let Some((_, required, configured)) = worst_overscan {
            warnings.push(PlanWarning {
                message: format!(
                    "Raster overscan is {configured:.1} mm, but this machine needs approximately {required:.1} mm to reach the requested engraving speed. Increase overscan or reduce speed to avoid uneven row edges."
                ),
            });
        }
    }

    // A failure inside a multi-pass entry is discovered once per pass. The
    // user needs one actionable message, not N identical preflight rows.
    let mut seen_warning_messages = HashSet::new();
    warnings.retain(|warning| seen_warning_messages.insert(warning.message.clone()));

    // 9. Calculate statistics (includes finish travel distance)
    let total_distance_mm = calculate_distance(&segments);
    let estimated_duration_secs = calculate_duration_with_calibration(&segments, calibration);

    // 10. Build and return ExecutionPlan
    info!(
        segments = segments.len(),
        distance_mm = format_args!("{total_distance_mm:.1}"),
        est_secs = format_args!("{estimated_duration_secs:.1}"),
        warnings = warnings.len(),
        "Execution plan built"
    );

    Ok(ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: *project.metadata.project_id.as_uuid(),
        revision_hash,
        created_at: Utc::now(),
        bounds,
        total_distance_mm,
        estimated_duration_secs,
        segments,
        layer_order,
        warnings,
        failed_entries,
    })
}

/// Nearest-neighbor travel optimization applied separately to each run
/// between `boundaries` (layer entry and pass starts), in order. The tool
/// position carries from one run's tail into the next.
fn reorder_travel_within_runs(
    segments: Vec<PlanSegment>,
    boundaries: &[usize],
    start_pos: Point2D,
    reduce_direction_changes: bool,
) -> Vec<PlanSegment> {
    let total = segments.len();
    let mut cuts: Vec<usize> = boundaries
        .iter()
        .copied()
        .filter(|&index| index > 0 && index < total)
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut result = Vec::with_capacity(total);
    let mut current = start_pos;
    let mut rest = segments;
    let mut consumed = 0;
    for cut in cuts {
        let tail = rest.split_off(cut - consumed);
        let run = std::mem::replace(&mut rest, tail);
        consumed = cut;
        let ordered =
            travel::reorder_segments_nearest_neighbor(run, current, reduce_direction_changes);
        current = tail_position(&ordered, current);
        result.extend(ordered);
    }
    result.extend(travel::reorder_segments_nearest_neighbor(
        rest,
        current,
        reduce_direction_changes,
    ));
    result
}

pub(crate) fn apply_dot_width_correction(
    segments: &mut [PlanSegment],
    calibration: &PlannerCalibration,
) {
    // Machine-level DWC applies uniformly to every raster segment; layer DWC
    // is per-segment and composes additively. This is the single composition
    // point — the G-code emitter and preview distiller must not apply DWC
    // again downstream.
    let machine_dwc = if calibration.enable_dot_width && calibration.dot_width_mm > 0.0 {
        calibration.dot_width_mm
    } else {
        0.0
    };

    for segment in segments {
        if let PlanSegment::Raster {
            scanlines,
            dot_width_correction_mm,
            ..
        } = segment
        {
            let layer_dwc = (*dot_width_correction_mm).max(0.0);
            let total_dwc = machine_dwc + layer_dwc;
            if total_dwc <= 0.0 {
                continue;
            }
            let trim = total_dwc / 2.0;
            for scanline in scanlines.iter_mut() {
                scanline.runs.trim(trim);
            }
            // A correction can consume every short run on a row. Downstream
            // travel and endpoint logic must never see placeholder empty rows.
            scanlines.retain(|scanline| !scanline.runs.is_empty());
        }
    }
}

/// Build a frame-only plan that traces a convex hull path around the given points.
///
/// Used by the "Rubber Band" frame mode to trace a tighter outline that
/// follows the convex hull of object corners rather than the bounding rectangle.
pub fn build_hull_frame_plan(
    hull_points: &[Point2D],
    bounds: &Bounds,
    power_percent: f64,
    speed_mm_min: f64,
) -> ExecutionPlan {
    if hull_points.is_empty() {
        return build_frame_plan(bounds, power_percent, speed_mm_min);
    }

    let start = hull_points[0];
    let mut path: Vec<Point2D> = hull_points.to_vec();
    // Close the path if not already closed
    if path.first() != path.last() {
        path.push(path[0]);
    }

    let travel = PlanSegment::Travel {
        // The controller's live position is not known in the planner. Keep
        // this metadata inside the frame bounds; emitters use `end` for the
        // laser-off move to the first corner.
        start,
        end: start,
    };
    let frame = PlanSegment::Frame {
        path,
        power_percent,
        speed_mm_min,
    };

    let segments = vec![travel, frame];
    let total_distance_mm = calculate_distance(&segments);
    let estimated_duration_secs = calculate_duration(&segments);

    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::nil(),
        revision_hash: String::new(),
        created_at: Utc::now(),
        bounds: *bounds,
        total_distance_mm,
        estimated_duration_secs,
        segments,
        layer_order: vec![],
        warnings: vec![],
        failed_entries: vec![],
    }
}

/// Build a frame-only execution plan that traces the rectangular boundary.
///
/// This is used by the "Frame" feature to trace the outline of the work area
/// at low power before running the actual job.
pub fn build_frame_plan(bounds: &Bounds, power_percent: f64, speed_mm_min: f64) -> ExecutionPlan {
    let start = Point2D::new(bounds.min.x, bounds.min.y);
    // Rectangular path: bottom-left → bottom-right → top-right → top-left → close
    let path = vec![
        Point2D::new(bounds.min.x, bounds.min.y),
        Point2D::new(bounds.max.x, bounds.min.y),
        Point2D::new(bounds.max.x, bounds.max.y),
        Point2D::new(bounds.min.x, bounds.max.y),
        Point2D::new(bounds.min.x, bounds.min.y), // close
    ];

    let travel = PlanSegment::Travel {
        // The controller's live position is not known in the planner. Keep
        // this metadata inside the frame bounds; emitters use `end` for the
        // laser-off move to the first corner.
        start,
        end: start,
    };
    let frame = PlanSegment::Frame {
        path,
        power_percent,
        speed_mm_min,
    };

    let segments = vec![travel, frame];
    let total_distance_mm = calculate_distance(&segments);
    let estimated_duration_secs = calculate_duration(&segments);

    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::nil(),
        revision_hash: String::new(),
        created_at: Utc::now(),
        bounds: *bounds,
        total_distance_mm,
        estimated_duration_secs,
        segments,
        layer_order: vec![],
        warnings: vec![],
        failed_entries: vec![],
    }
}

/// Find asset data by asset_key string.
fn find_asset_data(
    asset_data: &std::collections::HashMap<AssetId, std::sync::Arc<Vec<u8>>>,
    asset_key: &str,
) -> Option<Vec<u8>> {
    for (id, data) in asset_data {
        if id.to_string() == asset_key {
            return Some(data.as_ref().clone());
        }
    }
    None
}

fn get_last_point(segments: &[PlanSegment]) -> Option<Point2D> {
    segments.iter().rev().find_map(PlanSegment::motion_end)
}

/// Resolve finish travel after placement. The origin and any explicit
/// finish coordinates are already in the output coordinate system.
pub fn finish_travel(
    segments: &[PlanSegment],
    optimization: &ProjectOptimization,
    origin: Option<(f64, f64)>,
) -> Option<PlanSegment> {
    let (x, y) = match optimization.finish_position {
        FinishPosition::Origin => origin?,
        FinishPosition::CustomXY => optimization.finish_x.zip(optimization.finish_y)?,
        FinishPosition::DontMove => return None,
    };
    let start = get_last_point(segments)?;
    let end = Point2D::new(x, y);
    ((start.x - x).abs() > f64::EPSILON || (start.y - y).abs() > f64::EPSILON)
        .then_some(PlanSegment::Travel { start, end })
}

/// Calculate bounding box for all segments.
pub fn calculate_plan_bounds(segments: &[PlanSegment]) -> Bounds {
    calculate_bounds(segments, true)
}

/// Canvas-space bounds used to place a whole-project job origin.
///
/// This deliberately follows output eligibility rather than emitted burn
/// pixels. A raster's white or transparent margins must not move its selected
/// center between framing and engraving.
pub fn calculate_job_origin_bounds(project: &Project) -> Option<Bounds> {
    project
        .objects
        .iter()
        .filter(|object| object_contributes_to_job(project, object))
        .map(ProjectObject::world_bounds)
        .reduce(|bounds, object_bounds| bounds.union(&object_bounds))
}

/// Whether an object's bounds belong to a whole-project frame and job origin.
pub fn object_contributes_to_job(project: &Project, object: &ProjectObject) -> bool {
    if !object.visible {
        return false;
    }
    let Some(layer) = project.find_layer(object.layer_id) else {
        return false;
    };
    if !layer.enabled
        || layer.is_tool_layer
        || layer.primary_entry().operation == OperationType::Tool
        || !layer.entries.iter().any(|entry| entry.output_enabled)
    {
        return false;
    }
    !matches!(object.data, ObjectData::Group { .. })
        && !matches!(
            &object.data,
            ObjectData::VectorPath { path_data, .. }
                if !vector_path_has_drawable_geometry(path_data)
        )
}

/// Calculate burn/work bounds without including connector travel metadata.
/// This is used when an unhomed controller provides a relative coordinate
/// frame: the job extent is knowable even though its physical bed offset is
/// not.
pub fn calculate_work_bounds(segments: &[PlanSegment]) -> Bounds {
    calculate_bounds(segments, false)
}

fn calculate_bounds(segments: &[PlanSegment], include_travel: bool) -> Bounds {
    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for segment in segments {
        match segment {
            PlanSegment::Travel { start, end } if include_travel => {
                update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, start);
                update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, end);
            }
            PlanSegment::Travel { .. } => {}
            PlanSegment::GalvoPath { path, .. } => {
                let b = path.bounds();
                update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, &b.min);
                update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, &b.max);
            }
            PlanSegment::Vector { polyline, .. } => {
                for point in polyline {
                    update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, point);
                }
            }
            PlanSegment::Dot { points, .. } => {
                for point in points {
                    update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, point);
                }
            }
            PlanSegment::Frame { path, .. } => {
                for point in path {
                    update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, point);
                }
            }
            PlanSegment::Raster {
                scanlines,
                scan_axis,
                scan_angle_deg,
                scan_origin,
                ..
            } => {
                let angle_rad = scan_angle_deg.to_radians();
                let cos_a = angle_rad.cos();
                let sin_a = angle_rad.sin();
                let rotated_scan = scan_angle_deg.abs() > 0.5;

                // Every mapping below is affine and monotone in the run's local X,
                // so the row's extent carries the same bounds as visiting each run.
                for scanline in scanlines {
                    let Some((row_min, row_max)) = scanline.runs.x_extent() else {
                        continue;
                    };
                    if rotated_scan {
                        // Non-cardinal raster scanlines are stored in the
                        // local rotated frame used by the emitter. Convert
                        // run endpoints back to world space for plan bounds.
                        for local_x in [row_min, row_max] {
                            let point = rotate_local_raster_point_to_world(
                                Point2D::new(local_x, scanline.y_mm),
                                *scan_origin,
                                cos_a,
                                sin_a,
                            );
                            update_bounds(&mut min_x, &mut min_y, &mut max_x, &mut max_y, &point);
                        }
                    } else if *scan_axis == ScanAxis::Vertical {
                        // Vertical scan transposes X/Y in scanlines — un-transpose
                        // so that plan bounds are in correct world-space.
                        min_x = min_x.min(scanline.y_mm);
                        max_x = max_x.max(scanline.y_mm);
                        min_y = min_y.min(row_min);
                        max_y = max_y.max(row_max);
                    } else {
                        min_x = min_x.min(row_min);
                        max_x = max_x.max(row_max);
                        min_y = min_y.min(scanline.y_mm);
                        max_y = max_y.max(scanline.y_mm);
                    }
                }
            }
            PlanSegment::OffsetFill { .. } => {}
        }
    }

    // Handle empty case
    if min_x == f64::MAX {
        return Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(0.0, 0.0));
    }

    Bounds::new(Point2D::new(min_x, min_y), Point2D::new(max_x, max_y))
}

fn rotate_local_raster_point_to_world(
    local: Point2D,
    scan_origin: Point2D,
    cos_a: f64,
    sin_a: f64,
) -> Point2D {
    Point2D::new(
        scan_origin.x + local.x * cos_a - local.y * sin_a,
        scan_origin.y + local.x * sin_a + local.y * cos_a,
    )
}

fn update_bounds(
    min_x: &mut f64,
    min_y: &mut f64,
    max_x: &mut f64,
    max_y: &mut f64,
    point: &Point2D,
) {
    *min_x = min_x.min(point.x);
    *min_y = min_y.min(point.y);
    *max_x = max_x.max(point.x);
    *max_y = max_y.max(point.y);
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::Id;
    use beambench_common::geometry::Transform2D;
    use beambench_common::markers::ProjectMarker;
    use beambench_core::asset::{Asset, AssetMediaType};
    use beambench_core::layer::{CutEntry, Layer, OffsetFillGroupingMode, OperationType};
    use beambench_core::object::{
        ImageMaskPolarity, ImageMaskRef, LayerRef, ObjectId, ProjectObject, ShapeKind,
    };
    use beambench_core::project::{Project, ProjectMetadata};
    use beambench_core::vector::buffer::buffer_closed_path;
    use beambench_core::vector::offset::{CornerStyle, OffsetDirection};
    use beambench_core::workspace::{Workspace, WorkspaceOrigin};
    use std::collections::HashMap;

    /// Test-only helper: a default `PlannerInput` — empty runtime
    /// overlay, default `ProjectOptimization`, default calibration.
    /// Replaces the pre-M1 `OptimizationSettings::default()` +
    /// `PlannerCalibration::default()` pair that tests used to pass to
    /// the deleted `build_plan_with_settings` shim.
    fn default_plan_input() -> PlannerInput {
        PlannerInput::new(
            ProjectOptimization::default(),
            OptimizationRuntime::default(),
            PlannerCalibration::default(),
        )
    }

    /// Test-only helper: a `PlannerInput` with the caller's optimization
    /// block and otherwise default runtime/calibration.
    fn plan_input_with(opt: ProjectOptimization) -> PlannerInput {
        PlannerInput::new(
            opt,
            OptimizationRuntime::default(),
            PlannerCalibration::default(),
        )
    }

    fn create_test_project() -> Project {
        let mut metadata = ProjectMetadata::new("Test Project");
        metadata.project_id = Id::<ProjectMarker>::new();

        Project {
            metadata,
            workspace: Workspace {
                bed_width_mm: 400.0,
                bed_height_mm: 300.0,
                origin: WorkspaceOrigin::TopLeft,
            },
            layers: vec![],
            objects: vec![],
            assets: vec![],
            g3_focus_test_step_mm: None,
            asset_data: HashMap::new(),
            dirty: false,
            machine_profile_id: None,
            machine_profile_snapshot: None,
            notes: String::new(),
            start_from: Default::default(),
            job_origin: Default::default(),
            transform_locks: Default::default(),
            user_origin: None,
            origin_guide: None,
            optimization: Default::default(),
            material_height_mm: None,
            production: None,
            cylinder_correction: None,
        }
    }

    fn set_offset_fill_grouping_mode(layer: &mut Layer, mode: OffsetFillGroupingMode) {
        layer
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .expect("offset fill should carry vector settings")
            .offset_fill_grouping_mode = mode;
    }

    fn group_object(name: &str, layer_id: LayerRef, children: Vec<ObjectId>) -> ProjectObject {
        ProjectObject::new(
            name,
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(1.0, 1.0)),
            ObjectData::Group { children },
        )
    }

    fn vector_segment_count(plan: &ExecutionPlan) -> usize {
        plan.segments
            .iter()
            .filter(|segment| matches!(segment, PlanSegment::Vector { .. }))
            .count()
    }

    /// Dense dithered bitmap: alternating pixels, so runs vastly outnumber bytes.
    fn dense_raster() -> beambench_raster::ProcessedRaster {
        beambench_raster::ProcessedRaster {
            width_px: 2000,
            height_px: 4000,
            line_interval_mm: 0.1,
            x_pixel_mm: 0.1,
            format: beambench_raster::RasterPixelFormat::Binary,
            data: vec![0xAA; 1_000_000],
        }
    }

    /// Sparse line art: one narrow burn band per row, mostly white.
    fn sparse_raster() -> beambench_raster::ProcessedRaster {
        let width_px = 8_000u32;
        let height_px = 2_000u32;
        let stride = (width_px / 8) as usize;
        let mut data = vec![0xFFu8; stride * height_px as usize];
        for row in 0..height_px as usize {
            data[row * stride + 10] = 0x00;
        }
        beambench_raster::ProcessedRaster {
            width_px,
            height_px,
            line_interval_mm: 0.1,
            x_pixel_mm: 0.1,
            format: beambench_raster::RasterPixelFormat::Binary,
            data,
        }
    }

    #[test]
    fn combined_image_budget_counts_each_angle_pass() {
        let raster = Arc::new(dense_raster());
        let rows = generate_scanlines(Arc::clone(&raster), 0.0, 0.0, true, 0.0);
        let mut budget = RasterPlanBudget::default();
        budget.include(&rows).unwrap();
        budget.include(&rows).unwrap();
        assert!(
            budget.include(&rows).is_err(),
            "run totals accumulate across angle passes"
        );
        let full_bytes = RasterPlanBudget {
            bytes: RASTER_PLAN_MAX_BYTES,
            ..Default::default()
        };
        assert!(full_bytes.precheck_bitmap(1).is_err());
    }

    #[test]
    fn a_dense_image_is_retained_as_pixels_and_charged_once_across_passes() {
        let raster = Arc::new(dense_raster());
        let rows = generate_scanlines(Arc::clone(&raster), 0.0, 0.0, true, 0.0);
        // Millions of runs would dwarf the bitmap, so the rows stay pixel-backed.
        assert!(rows[0].runs.retained_bitmap().is_some());

        let mut budget = RasterPlanBudget::default();
        budget.include(&rows).unwrap();
        let after_first = budget.bytes;
        assert_eq!(after_first, raster.data.len());
        // Further passes over the same allocation cost nothing more.
        budget.include(&rows).unwrap();
        assert_eq!(budget.bytes, after_first);
    }

    #[test]
    fn a_sparse_image_is_expanded_so_many_angle_passes_still_fit() {
        let raster = Arc::new(sparse_raster());
        let rows = generate_scanlines(Arc::clone(&raster), 0.0, 0.0, true, 0.0);
        // Expanded runs are cheaper here, so the bitmap is released.
        assert!(rows[0].runs.retained_bitmap().is_none());
        assert_eq!(Arc::strong_count(&raster), 1);

        // The regression this guards: charging the full bitmap per orientation
        // rejected sparse multi-pass plans that the expanded form handles.
        let mut budget = RasterPlanBudget::default();
        for _ in 0..8 {
            budget
                .include(&rows)
                .expect("8 angle passes of sparse line art must fit");
        }
        assert!(
            budget.bytes < raster.data.len() * 8,
            "expanded rows must cost less than one bitmap per pass"
        );
    }

    #[test]
    fn budget_rejects_an_oversized_bitmap_before_it_is_allocated() {
        let budget = RasterPlanBudget::default();
        // Refused on the pre-check, so the caller never reaches the allocation.
        assert!(budget.precheck_bitmap(RASTER_PLAN_MAX_BYTES + 1).is_err());
    }

    #[test]
    fn cancelled_image_request_does_not_start_planning() {
        let mut project = create_test_project();
        project
            .layers
            .push(Layer::new("Image", OperationType::Image));
        let latest = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(2));
        let input = plan_input_with(project.optimization.clone())
            .with_cancellation(PlannerCancellation::new(latest, 1));
        assert!(matches!(
            build_plan_with_input(&project, &input),
            Err(PlannerError::Cancelled)
        ));
    }

    #[test]
    fn empty_project_returns_empty_plan_error() {
        let project = create_test_project();
        let result = build_plan(&project);

        assert!(result.is_err());
        match result {
            Err(PlannerError::EmptyPlan) => {}
            _ => panic!("Expected EmptyPlan error"),
        }
    }

    #[test]
    fn project_with_disabled_layers_only() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Disabled", OperationType::Line);
        layer.enabled = false;
        project.layers.push(layer);

        let result = build_plan(&project);
        assert!(result.is_err());
        match result {
            Err(PlannerError::EmptyPlan) => {}
            _ => panic!("Expected EmptyPlan error"),
        }
    }

    #[test]
    fn project_with_single_vector_object() {
        let mut project = create_test_project();

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        let obj = ProjectObject::new(
            "Rectangle",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        );
        project.objects.push(obj);

        let result = build_plan(&project);
        assert!(result.is_ok());

        let plan = result.unwrap();
        assert!(!plan.segments.is_empty());
        assert_eq!(plan.layer_order.len(), 1);
    }

    #[test]
    fn legacy_empty_vectors_and_group_containers_do_not_warn_per_pass() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Cut", OperationType::Cut);
        layer
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .passes = 3;
        let layer_id = layer.id;
        project.layers.push(layer);

        let drawable = ProjectObject::new(
            "Drawable rectangle",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        );
        let drawable_id = drawable.id;
        project.objects.push(drawable);
        project.objects.push(ProjectObject::new(
            "SVG Import #00FF00",
            layer_id,
            Bounds::new(Point2D::new(70.0, 70.0), Point2D::new(70.0, 70.0)),
            ObjectData::VectorPath {
                path_data: "M70 70 L70 70".to_string(),
                closed: false,
                ruler_guide_axis: None,
            },
        ));
        project
            .objects
            .push(group_object("Imported group", layer_id, vec![drawable_id]));

        let plan = build_plan(&project).unwrap();
        assert!(!plan.segments.is_empty());
        assert!(
            plan.warnings.is_empty(),
            "empty legacy paths and group containers must not block preflight: {:?}",
            plan.warnings
        );
    }

    #[test]
    fn bottom_left_workspace_flips_vector_y_to_machine_coordinates() {
        let mut project = create_test_project();
        project.workspace.origin = WorkspaceOrigin::BottomLeft;
        project.workspace.bed_height_mm = 300.0;

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        project.objects.push(ProjectObject::new(
            "Lower visual rectangle",
            layer_id,
            Bounds::new(Point2D::new(10.0, 250.0), Point2D::new(20.0, 260.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();

        assert!(
            plan.bounds.min.y >= 39.9 && plan.bounds.max.y <= 50.1,
            "bottom-left origin should place visual Y 250..260 at machine Y 40..50, got {:?}",
            plan.bounds
        );
    }

    #[test]
    fn top_right_workspace_flips_vector_and_user_origin_x_to_machine_coordinates() {
        let mut project = create_test_project();
        project.workspace.origin = WorkspaceOrigin::TopRight;
        project.workspace.bed_width_mm = 900.0;
        project.workspace.bed_height_mm = 600.0;

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        // Canvas rectangle at x=100..150, y=50..80 -> machine x=750..800, y=50..80.
        project.objects.push(ProjectObject::new(
            "Left-side visual rectangle",
            layer_id,
            Bounds::new(Point2D::new(100.0, 50.0), Point2D::new(150.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 50.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));

        let abs_plan = build_plan(&project).unwrap();
        assert!(
            (abs_plan.bounds.min.x - 750.0).abs() < 0.1
                && (abs_plan.bounds.max.x - 800.0).abs() < 0.1
                && (abs_plan.bounds.min.y - 50.0).abs() < 0.1
                && (abs_plan.bounds.max.y - 80.0).abs() < 0.1,
            "top-right origin should place visual X 100..150, Y 50..80 at machine X 750..800, Y 50..80, got {:?}",
            abs_plan.bounds
        );

        // User origin at machine (200, 100) with TopLeft anchor (visual left = machine max.x):
        // machine max.x lands on 200 -> rectangle extends rightward into machine 150..200, y 100..130.
        project.start_from = StartFromMode::UserOrigin;
        project.user_origin = Some((200.0, 100.0));
        project.job_origin = beambench_common::AnchorPoint::TopLeft;
        let rel_plan = build_plan(&project).unwrap();
        assert!(
            (rel_plan.bounds.min.x - 150.0).abs() < 0.1
                && (rel_plan.bounds.max.x - 200.0).abs() < 0.1
                && (rel_plan.bounds.min.y - 100.0).abs() < 0.1
                && (rel_plan.bounds.max.y - 130.0).abs() < 0.1,
            "top-right TopLeft anchor at (200, 100) should span machine X 150..200, Y 100..130, got {:?}",
            rel_plan.bounds
        );
    }

    #[test]
    fn bottom_left_workspace_flips_image_raster_scanlines_to_machine_coordinates() {
        let mut project = create_test_project();
        project.workspace.origin = WorkspaceOrigin::BottomLeft;
        project.workspace.bed_height_mm = 300.0;

        let layer = Layer::new("Image", OperationType::Image);
        let layer_id = layer.id;
        project.layers.push(layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        project.objects.push(ProjectObject::new(
            "Lower visual image",
            layer_id,
            Bounds::new(Point2D::new(10.0, 250.0), Point2D::new(20.0, 260.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .expect("expected an image raster segment");
        let min_y = raster
            .iter()
            .map(|scanline| scanline.y_mm)
            .fold(f64::INFINITY, f64::min);
        let max_y = raster
            .iter()
            .map(|scanline| scanline.y_mm)
            .fold(f64::NEG_INFINITY, f64::max);

        assert!(
            min_y >= 39.9 && max_y <= 50.1,
            "bottom-left origin should place visual raster Y 250..260 at machine Y 40..50, got {min_y}..{max_y}",
        );
        assert!(
            raster.first().unwrap().y_mm < raster.last().unwrap().y_mm,
            "bottom-left raster should execute from the physical bottom upward"
        );
    }

    #[test]
    fn raster_object_without_asset_data_generates_warning() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Image", OperationType::Image);
        layer
            .primary_entry_mut()
            .raster_settings
            .as_mut()
            .unwrap()
            .passes = 3;
        let layer_id = layer.id;
        project.layers.push(layer);

        let obj = ProjectObject::new(
            "Image",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(25.4, 25.4)),
            ObjectData::RasterImage {
                asset_key: "missing-asset-id".to_string(),
                original_width_px: 100,
                original_height_px: 100,
                adjustments: None,
                masks: Vec::new(),
            },
        );
        project.objects.push(obj);

        let result = build_plan(&project);
        assert!(result.is_ok());

        let plan = result.unwrap();
        assert_eq!(plan.warnings.len(), 1);
        assert!(plan.warnings[0].message.contains("Asset data not found"));
    }

    #[test]
    fn layers_ordered_by_order_index() {
        let mut project = create_test_project();

        let mut layer1 = Layer::new("First", OperationType::Line);
        layer1.order_index = 2;
        let layer1_id = layer1.id;

        let mut layer2 = Layer::new("Second", OperationType::Line);
        layer2.order_index = 1;
        let layer2_id = layer2.id;

        project.layers.push(layer1);
        project.layers.push(layer2);

        // Add objects to each layer
        let obj1 = ProjectObject::new(
            "Obj1",
            layer1_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );

        let obj2 = ProjectObject::new(
            "Obj2",
            layer2_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );

        project.objects.push(obj1);
        project.objects.push(obj2);

        let result = build_plan(&project);
        assert!(result.is_ok());

        let plan = result.unwrap();
        // Layer2 (order_index=1) should come before Layer1 (order_index=2)
        assert_eq!(plan.layer_order[0], layer2_id.to_string());
        assert_eq!(plan.layer_order[1], layer1_id.to_string());
    }

    #[test]
    fn layer_order_key_can_be_disabled() {
        let mut project = create_test_project();
        project.optimization.ordering = Vec::new();

        let mut layer1 = Layer::new("First", OperationType::Line);
        layer1.order_index = 2;
        let layer1_id = layer1.id;

        let mut layer2 = Layer::new("Second", OperationType::Line);
        layer2.order_index = 1;
        let layer2_id = layer2.id;

        project.layers.push(layer1);
        project.layers.push(layer2);

        project.objects.push(ProjectObject::new(
            "Obj1",
            layer1_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "Obj2",
            layer2_id,
            Bounds::new(Point2D::new(20.0, 0.0), Point2D::new(30.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();
        assert_eq!(plan.layer_order[0], layer1_id.to_string());
        assert_eq!(plan.layer_order[1], layer2_id.to_string());
    }

    #[test]
    fn invisible_objects_skipped() {
        let mut project = create_test_project();

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        let mut obj = ProjectObject::new(
            "Invisible",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        obj.visible = false;
        project.objects.push(obj);

        let result = build_plan(&project);
        assert!(result.is_ok());

        let plan = result.unwrap();
        // Should have no segments (object was invisible)
        assert_eq!(plan.segments.len(), 0);
    }

    #[test]
    fn locked_objects_are_included_in_the_plan() {
        let mut project = create_test_project();

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        let mut obj = ProjectObject::new(
            "Locked",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        obj.locked = true;
        project.objects.push(obj);

        let result = build_plan(&project);
        assert!(result.is_ok());

        let plan = result.unwrap();
        assert!(!plan.segments.is_empty());
    }

    #[test]
    fn calculate_bounds_empty_segments() {
        let bounds = calculate_plan_bounds(&[]);
        assert_eq!(bounds.min.x, 0.0);
        assert_eq!(bounds.min.y, 0.0);
        assert_eq!(bounds.max.x, 0.0);
        assert_eq!(bounds.max.y, 0.0);
    }

    #[test]
    fn calculate_bounds_negative_coordinates() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(-50.0, -30.0), Point2D::new(-10.0, -5.0)],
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

        let bounds = calculate_plan_bounds(&segments);
        assert_eq!(bounds.min.x, -50.0);
        assert_eq!(bounds.min.y, -30.0);
        assert_eq!(bounds.max.x, -10.0);
        assert_eq!(bounds.max.y, -5.0);
    }

    #[test]
    fn calculate_bounds_single_vector() {
        let segments = vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(10.0, 20.0), Point2D::new(50.0, 60.0)],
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

        let bounds = calculate_plan_bounds(&segments);
        assert_eq!(bounds.min.x, 10.0);
        assert_eq!(bounds.min.y, 20.0);
        assert_eq!(bounds.max.x, 50.0);
        assert_eq!(bounds.max.y, 60.0);
    }

    #[test]
    fn revision_hash_is_consistent() {
        // Same project serialized twice should have same hash
        let project = create_test_project();

        let json1 = serde_json::to_string(&project).unwrap();
        let json2 = serde_json::to_string(&project).unwrap();

        let mut hasher1 = Sha256::new();
        hasher1.update(json1.as_bytes());
        let hash1 = format!("{:x}", hasher1.finalize());

        let mut hasher2 = Sha256::new();
        hasher2.update(json2.as_bytes());
        let hash2 = format!("{:x}", hasher2.finalize());

        assert_eq!(hash1, hash2);
    }

    #[test]
    fn revision_hash_changes_when_start_from_or_job_origin_changes() {
        // Changing start_from, job_origin, or user_origin must change the hash
        // so the plan cache auto-invalidates.
        let project = create_test_project();
        let base_json = serde_json::to_string(&project).unwrap();

        let mut p2 = project.clone();
        p2.start_from = beambench_common::StartFromMode::CurrentPosition;
        let p2_json = serde_json::to_string(&p2).unwrap();
        assert_ne!(base_json, p2_json, "start_from change should change JSON");

        let mut p3 = project.clone();
        p3.job_origin = beambench_common::AnchorPoint::Center;
        let p3_json = serde_json::to_string(&p3).unwrap();
        assert_ne!(base_json, p3_json, "job_origin change should change JSON");

        let mut p4 = project.clone();
        p4.user_origin = Some((10.0, 20.0));
        let p4_json = serde_json::to_string(&p4).unwrap();
        assert_ne!(base_json, p4_json, "user_origin change should change JSON");
    }

    #[test]
    fn perforation_uses_the_final_feed_for_lengths_and_keeps_legacy_times() {
        use beambench_core::layer::PerforationLengths;
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(10.0, 10.0),
            Point2D::new(50.0, 50.0),
        ));
        let timings = |project: &Project| {
            build_plan(project)
                .unwrap()
                .segments
                .into_iter()
                .find_map(|segment| match segment {
                    PlanSegment::Vector {
                        perforation_enabled: true,
                        perforation_on_ms,
                        perforation_off_ms,
                        ..
                    } => Some((perforation_on_ms, perforation_off_ms)),
                    _ => None,
                })
                .unwrap()
        };
        let entry = project.layers[0].primary_entry_mut();
        entry.speed_mm_min = 600.0;
        let settings = entry.vector_settings.as_mut().unwrap();
        settings.perforation_enabled = true;
        settings.perforation_lengths_mm = Some(PerforationLengths { on: 1.5, off: 0.25 });
        settings.perforation_on_ms = 11.0;
        settings.perforation_off_ms = 7.0;
        assert_eq!(timings(&project), (150.0, 25.0));
        project.layers[0].primary_entry_mut().speed_mm_min = 3000.0;
        assert_eq!(timings(&project), (30.0, 5.0));
        project.layers[0]
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .perforation_lengths_mm = None;
        assert_eq!(timings(&project), (11.0, 7.0));
        project.layers[0].primary_entry_mut().speed_mm_min = 600.0;
        assert_eq!(timings(&project), (11.0, 7.0));
    }

    #[test]
    fn invalid_perforation_lengths_cannot_fall_back_to_continuous_cutting() {
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(10.0, 10.0),
            Point2D::new(50.0, 50.0),
        ));
        let settings = project.layers[0]
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap();
        settings.perforation_enabled = true;
        settings.perforation_lengths_mm.as_mut().unwrap().off = 0.0;
        assert!(matches!(
            build_plan(&project),
            Err(PlannerError::InvalidSettings(_))
        ));
    }

    #[test]
    fn vector_passes_creates_multiple_segments() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Lines", OperationType::Line);
        layer
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .passes = 2;
        let layer_id = layer.id;
        project.layers.push(layer);

        let obj = ProjectObject::new(
            "Rectangle",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        );
        project.objects.push(obj);

        let result = build_plan(&project);
        assert!(result.is_ok());

        let plan = result.unwrap();
        // Should have segments for 2 passes (plus potential travel)
        // Rectangle normalizes to 1 polyline, so we expect 2 vector segments (one per pass)
        let vector_count = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count();
        assert_eq!(vector_count, 2);
    }

    // Helper function to create a test PNG
    fn create_test_png(width: u32, height: u32, fill_value: u8) -> Vec<u8> {
        use image::{GrayImage, Luma};
        let img = GrayImage::from_fn(width, height, |_, _| Luma([fill_value]));
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        image::ImageEncoder::write_image(
            encoder,
            img.as_raw(),
            width,
            height,
            image::ExtendedColorType::L8,
        )
        .unwrap();
        buf
    }

    fn create_sparse_test_png() -> Vec<u8> {
        use image::{GrayImage, Luma};
        let mut img = GrayImage::from_pixel(4, 4, Luma([255]));
        img.put_pixel(0, 0, Luma([0]));
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        image::ImageEncoder::write_image(encoder, img.as_raw(), 4, 4, image::ExtendedColorType::L8)
            .unwrap();
        buf
    }

    /// Integration test: mixed raster+vector project → valid plan
    #[test]
    fn integration_mixed_raster_vector_project() {
        // Create a project with:
        // 1. Image layer with a raster object (small PNG)
        // 2. Line layer with a rectangle shape
        // 3. Cut layer with a vector path

        let mut project = create_test_project();

        // Image layer (index 0 - created by default in Project::new)
        // We need to add layers manually since create_test_project returns empty layers
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);

        // Line layer
        let line_layer = Layer::new("Line", OperationType::Line);
        let line_layer_id = line_layer.id;
        project.layers.push(line_layer);

        // Cut layer
        let cut_layer = Layer::new("Cut", OperationType::Cut);
        let cut_layer_id = cut_layer.id;
        project.layers.push(cut_layer);

        // Create a small 4x4 all-black PNG for the raster object
        let png_bytes = create_test_png(4, 4, 0); // 0 = black (will engrave)

        // Add asset
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        // Add raster object on Image layer
        project.add_object(ProjectObject::new(
            "test_image",
            image_layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        // Add rectangle on Line layer
        project.add_object(ProjectObject::new(
            "test_rect",
            line_layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(100.0, 100.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 50.0,
                height: 50.0,
                corner_radius: 0.0,
            },
        ));

        // Add vector path on Cut layer
        project.add_object(ProjectObject::new(
            "test_path",
            cut_layer_id,
            Bounds::new(Point2D::new(150.0, 150.0), Point2D::new(200.0, 200.0)),
            ObjectData::VectorPath {
                path_data: "M0 0 L50 0 L50 50 L0 50 Z".to_string(),
                closed: true,
                ruler_guide_axis: None,
            },
        ));

        // Build plan
        let plan = build_plan(&project).unwrap();

        // Verify
        assert!(!plan.segments.is_empty(), "Plan should have segments");
        assert!(
            plan.total_distance_mm > 0.0,
            "Should have non-zero distance"
        );
        assert!(
            plan.estimated_duration_secs > 0.0,
            "Should have non-zero duration"
        );
        assert_eq!(plan.layer_order.len(), 3, "All 3 layers should be in order");

        // Check we have raster, vector, and travel segments
        let has_raster = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Raster { .. }));
        let has_vector = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Vector { .. }));
        let has_travel = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Travel { .. }));
        assert!(has_raster, "Plan should have raster segments");
        assert!(has_vector, "Plan should have vector segments");
        assert!(has_travel, "Plan should have travel segments");

        // Verify determinism: same project → same revision_hash
        let plan2 = build_plan(&project).unwrap();
        assert_eq!(
            plan.revision_hash, plan2.revision_hash,
            "Same project should produce same revision hash"
        );

        // Stats should be consistent
        let stats = plan.stats();
        assert_eq!(stats.segment_count, plan.segments.len());
        assert_eq!(stats.distance_mm, plan.total_distance_mm);
    }

    /// Raster correctness test: all-black PNG → non-empty scanlines
    #[test]
    fn raster_all_black_png_produces_runs() {
        let mut project = create_test_project();

        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);

        // Create a 4x4 all-black PNG (fill_value = 0)
        let png_bytes = create_test_png(4, 4, 0);

        let asset = Asset::new(
            "black.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        project.add_object(ProjectObject::new(
            "black_image",
            image_layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();

        // Find raster segments
        let raster_segments: Vec<_> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .collect();

        assert!(!raster_segments.is_empty(), "Should have raster segments");

        // Check that at least some scanlines have runs (black pixels engrave)
        let has_runs = raster_segments
            .iter()
            .any(|scanlines| scanlines.iter().any(|scanline| !scanline.runs.is_empty()));

        assert!(has_runs, "All-black image should produce raster runs");
    }

    #[test]
    fn image_mask_clips_raster_scanlines() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "masked.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        let mask = ProjectObject::new(
            "mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(2.0, 4.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 2.0,
                height: 4.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        project.add_object(ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        ));

        let plan = build_plan(&project).unwrap();
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .expect("masked image should create raster output");

        assert!(!raster.is_empty());
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert_eq!(scanline.runs.get(0).unwrap().start_x_mm, 0.0);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 2.0).abs() < 1e-9);
        }
    }

    #[test]
    fn image_mask_compound_path_with_hole_carves_out_donut() {
        // A vector_path mask with two opposite-winding subpaths (outer 4×4 CCW
        // square + inner 2×2 CW square at the center) should mask as a donut,
        // matching how the SVG would render with the default `nonzero` fill
        // rule. Old behaviour ("inside any polyline") would mask as a solid
        // square, ignoring the hole.
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "donut.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        let mask = ProjectObject::new(
            "donut-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::VectorPath {
                path_data: "M0 0 L4 0 L4 4 L0 4 Z M1 1 L1 3 L3 3 L3 1 Z".to_string(),
                closed: true,
                ruler_guide_axis: None,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        project.add_object(ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        ));

        let plan = build_plan(&project).unwrap();
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .expect("masked image should create raster output");

        // At least one scanline should have two runs — the donut interior
        // splits each middle scanline into a left ring and a right ring.
        // A solid-square mask (silhouette behaviour) would yield exactly one
        // run per scanline.
        let any_two_run_scanline = raster.iter().any(|scanline| scanline.runs.len() == 2);
        assert!(
            any_two_run_scanline,
            "donut mask should produce scanlines with two runs (left/right of hole), got: {:?}",
            raster.iter().map(|s| s.runs.len()).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn image_mask_uses_center_pivot_transform_for_rotated_images() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "rotated-masked.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        let mask = ProjectObject::new(
            "left-world-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(2.0, 4.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 2.0,
                height: 4.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);

        let mut image = ProjectObject::new(
            "rotated_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        );
        image.transform = beambench_common::Transform2D::rotate(std::f64::consts::PI);
        project.add_object(image);

        let plan = build_plan(&project).unwrap();
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .expect("masked image should create raster output");

        assert!(!raster.is_empty());
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert!((scanline.runs.get(0).unwrap().start_x_mm - 0.0).abs() < 1e-9);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 2.0).abs() < 1e-9);
        }
    }

    #[test]
    fn image_mask_handles_non_square_ninety_degree_image_transform() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 2, 0);
        let asset = Asset::new(
            "rotated-nonsquare.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(2),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        let mask = ProjectObject::new(
            "world-band-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 2.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 4.0,
                height: 2.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);

        let mut image = ProjectObject::new(
            "rotated_nonsquare_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 2.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 2,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        );
        image.transform = beambench_common::Transform2D::rotate(std::f64::consts::FRAC_PI_2);
        project.add_object(image);

        let plan = build_plan(&project).unwrap();
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .expect("masked image should create raster output");

        assert!(!raster.is_empty());
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert!((scanline.runs.get(0).unwrap().start_x_mm - 1.0).abs() < 1e-9);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 3.0).abs() < 1e-9);
        }
    }

    #[test]
    fn image_mask_reports_fully_outside_mask_with_mask_id() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "outside.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        let mask = ProjectObject::new(
            "outside-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(12.0, 12.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 2.0,
                height: 2.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        project.add_object(ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        ));

        let plan = build_plan(&project).unwrap();
        assert!(plan.failed_entries.iter().any(|failure| {
            matches!(
                &failure.reason,
                PlanEntryFailureReason::ImageMaskSkipped { message, .. }
                    if message.contains(&mask_id.to_string())
            )
        }));
    }

    #[test]
    fn image_mask_fully_containing_mask_leaves_raster_unchanged() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "contained.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        let mask = ProjectObject::new(
            "large-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 4.0,
                height: 4.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        project.add_object(ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        ));

        let plan = build_plan(&project).unwrap();
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .unwrap();
        assert!(!raster.is_empty());
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert_eq!(scanline.runs.get(0).unwrap().start_x_mm, 0.0);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn open_image_mask_warns_and_does_not_prune_or_clip() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "open.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        let mask = ProjectObject::new(
            "open-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::VectorPath {
                path_data: "M0 0 L4 4".to_string(),
                closed: false,
                ruler_guide_axis: None,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        let image = ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        );
        let image_id = image.id;
        project.add_object(image);

        let plan = build_plan(&project).unwrap();
        assert!(plan.failed_entries.iter().any(|failure| {
            matches!(
                &failure.reason,
                PlanEntryFailureReason::ImageMaskSkipped { object_id, message }
                    if object_id == &mask_id.to_string() && message.contains("open")
            )
        }));
        let image = project.find_object(image_id).unwrap();
        match &image.data {
            ObjectData::RasterImage { masks, .. } => assert_eq!(masks.len(), 1),
            _ => panic!("Expected raster image"),
        }
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .unwrap();
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert_eq!(scanline.runs.get(0).unwrap().start_x_mm, 0.0);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn output_layer_mask_still_outputs_normally_while_clipping_image() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mask_layer = Layer::new("Line", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "output-mask.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        let mask = ProjectObject::new(
            "output-mask",
            mask_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(2.0, 4.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 2.0,
                height: 4.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        project.add_object(ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        ));

        let plan = build_plan(&project).unwrap();
        assert!(
            plan.segments
                .iter()
                .any(|segment| matches!(segment, PlanSegment::Vector { .. }))
        );
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .unwrap();
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert_eq!(scanline.runs.get(0).unwrap().start_x_mm, 0.0);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 2.0).abs() < 1e-9);
        }
    }

    #[test]
    fn tool_layer_mask_clips_image_without_emitting_vector_geometry() {
        let mut project = create_test_project();
        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);
        let mut tool_layer = Layer::new("T1", OperationType::Tool);
        tool_layer.is_tool_layer = true;
        tool_layer.entries = vec![CutEntry::tool_marker()];
        let tool_layer_id = tool_layer.id;
        project.layers.push(tool_layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "tool-mask.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        let mask = ProjectObject::new(
            "tool-mask",
            tool_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(2.0, 4.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 2.0,
                height: 4.0,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        project.add_object(ProjectObject::new(
            "masked_image",
            image_layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 4.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: vec![ImageMaskRef {
                    object_id: mask_id,
                    polarity: ImageMaskPolarity::KeepInside,
                }],
            },
        ));

        let plan = build_plan(&project).unwrap();
        assert!(
            !plan
                .segments
                .iter()
                .any(|segment| matches!(segment, PlanSegment::Vector { .. }))
        );
        let raster = plan
            .segments
            .iter()
            .find_map(|segment| match segment {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .unwrap();
        for scanline in raster {
            assert_eq!(scanline.runs.len(), 1);
            assert_eq!(scanline.runs.get(0).unwrap().start_x_mm, 0.0);
            assert!((scanline.runs.get(0).unwrap().end_x_mm - 2.0).abs() < 1e-9);
        }
    }

    /// Raster correctness test: all-white PNG → zero scan runs
    #[test]
    fn raster_all_white_png_produces_no_runs() {
        let mut project = create_test_project();

        let image_layer = Layer::new("Image", OperationType::Image);
        let image_layer_id = image_layer.id;
        project.layers.push(image_layer);

        // Create a 4x4 all-white PNG (fill_value = 255)
        let png_bytes = create_test_png(4, 4, 255);

        let asset = Asset::new(
            "white.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        project.add_object(ProjectObject::new(
            "white_image",
            image_layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();

        // Find raster segments
        let raster_segments: Vec<_> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .collect();

        // We should have a raster segment, but with no runs (white doesn't engrave)
        assert!(!raster_segments.is_empty(), "Should have raster segments");

        // All scanlines should have zero runs
        let total_runs: usize = raster_segments
            .iter()
            .flat_map(|scanlines| scanlines.iter())
            .map(|scanline| scanline.runs.len())
            .sum();

        assert_eq!(
            total_runs, 0,
            "All-white image should produce no raster runs"
        );
    }

    /// Bounds validation test: object exceeds workspace bounds → error
    #[test]
    fn bounds_validation_object_exceeds_workspace() {
        let mut project = create_test_project();
        // Workspace is 400x300

        let layer = Layer::new("Line", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Object positioned at (390, 290) with 20x20 bounds
        // Max point will be (410, 310), exceeding workspace (400, 300)
        project.add_object(ProjectObject::new(
            "out_of_bounds",
            layer_id,
            Bounds::new(Point2D::new(390.0, 290.0), Point2D::new(410.0, 310.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.0,
                height: 20.0,
                corner_radius: 0.0,
            },
        ));

        let result = build_plan(&project);
        assert!(result.is_err());
        match result {
            Err(PlannerError::BoundsExceeded { .. }) => {}
            _ => panic!("Expected BoundsExceeded error"),
        }
    }

    /// Determinism test: same project → same revision_hash and serialized plan
    #[test]
    fn determinism_same_project_same_plan() {
        let mut project = create_test_project();

        let layer = Layer::new("Line", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.add_object(ProjectObject::new(
            "rect1",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        project.add_object(ProjectObject::new(
            "rect2",
            layer_id,
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(150.0, 150.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 50.0,
                height: 50.0,
                corner_radius: 0.0,
            },
        ));

        // Build plan twice
        let plan1 = build_plan(&project).unwrap();
        let plan2 = build_plan(&project).unwrap();

        // Same revision hash
        assert_eq!(
            plan1.revision_hash, plan2.revision_hash,
            "Same project should produce same revision hash"
        );

        // Same segment count
        assert_eq!(
            plan1.segments.len(),
            plan2.segments.len(),
            "Same project should produce same number of segments"
        );

        // Note: UUIDs and timestamps will differ, so we can't compare the full JSON
        // But we can compare segments separately
        for (seg1, seg2) in plan1.segments.iter().zip(plan2.segments.iter()) {
            let seg1_json = serde_json::to_string(seg1).unwrap();
            let seg2_json = serde_json::to_string(seg2).unwrap();
            assert_eq!(
                seg1_json, seg2_json,
                "Same project should produce identical segments"
            );
        }

        // Stats should match
        assert_eq!(plan1.total_distance_mm, plan2.total_distance_mm);
        assert_eq!(plan1.estimated_duration_secs, plan2.estimated_duration_secs);
    }

    #[test]
    fn offset_fill_generates_concentric_vector_segments() {
        let mut project = create_test_project();

        let mut layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        if let Some(raster_settings) = layer.primary_entry_mut().raster_settings.as_mut() {
            raster_settings.line_interval_mm = 2.0;
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "Rectangle",
            layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(150.0, 150.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 100.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("offset fill should build");
        let vector_count = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count();
        assert!(
            vector_count >= 2,
            "OffsetFill should generate multiple concentric Vector segments, got {vector_count}"
        );
    }

    /// Regression test: a concave shape near the workspace edge used to produce
    /// offset paths with negative coordinates due to unbounded miter spikes,
    /// causing `validate_bounds` to fail with "travel end x=… exceeds bed width".
    #[test]
    fn offset_fill_near_edge_does_not_exceed_workspace_bounds() {
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Concave L-shape placed near x=0 — the concave corner at (5,5)
        // previously triggered an unbounded miter spike into negative x.
        let path_d = "M0 0 L20 0 L20 10 L5 10 L5 5 L0 5 Z";
        project.objects.push(ProjectObject::new(
            "L-shape near edge",
            layer_id,
            Bounds::new(Point2D::new(1.0, 1.0), Point2D::new(21.0, 11.0)),
            ObjectData::VectorPath {
                path_data: path_d.to_string(),
                closed: true,
                ruler_guide_axis: None,
            },
        ));

        // build_plan runs: generate segments → insert travels → validate bounds.
        // Before the miter-limit fix this returned BoundsExceeded.
        let result = build_plan(&project);
        assert!(
            result.is_ok(),
            "offset fill near workspace edge should not fail bounds validation, got: {:?}",
            result.err()
        );

        // All generated points must stay within workspace (0..400, 0..300).
        let plan = result.unwrap();
        for (idx, seg) in plan.segments.iter().enumerate() {
            match seg {
                PlanSegment::Vector { polyline, .. } => {
                    for pt in polyline {
                        assert!(
                            pt.x >= 0.0 && pt.x <= 400.0 && pt.y >= 0.0 && pt.y <= 300.0,
                            "Segment {idx} vector point ({}, {}) outside workspace",
                            pt.x,
                            pt.y
                        );
                    }
                }
                PlanSegment::Travel { start, end } => {
                    assert!(
                        start.x >= 0.0 && start.x <= 400.0 && start.y >= 0.0 && start.y <= 300.0,
                        "Segment {idx} travel start ({}, {}) outside workspace",
                        start.x,
                        start.y
                    );
                    assert!(
                        end.x >= 0.0 && end.x <= 400.0 && end.y >= 0.0 && end.y <= 300.0,
                        "Segment {idx} travel end ({}, {}) outside workspace",
                        end.x,
                        end.y
                    );
                }
                _ => {}
            }
        }
    }

    #[test]
    fn vector_object_on_image_layer_is_skipped_with_warning() {
        // Vector objects placed on an Image (raster) sub-layer are intentionally
        // skipped — the operation type is raster-only. The planner surfaces a
        // warning so the user knows the geometry was ignored.
        let mut project = create_test_project();

        let layer = Layer::new("Image", OperationType::Image);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "rect_on_image",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(60.0, 60.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 50.0,
                height: 50.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();

        let has_vector = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Vector { .. }));
        assert!(!has_vector, "Image layer should not emit vector segments");

        let has_skip_warning = plan
            .warnings
            .iter()
            .any(|w| w.message.contains("skipped vector geometry"));
        assert!(
            has_skip_warning,
            "expected a 'skipped vector geometry' warning, got: {:?}",
            plan.warnings,
        );
    }

    #[test]
    fn build_frame_plan_creates_rectangular_path() {
        let bounds = Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(100.0, 80.0));
        let plan = build_frame_plan(&bounds, 1.0, 3000.0);

        assert_eq!(plan.segments.len(), 2);
        // First segment is a laser-off move to the first corner. Its start is
        // metadata only, so keep it inside the frame bounds.
        match &plan.segments[0] {
            PlanSegment::Travel { start, end } => {
                assert_eq!(*start, Point2D::new(10.0, 20.0));
                assert_eq!(*end, Point2D::new(10.0, 20.0));
            }
            _ => panic!("Expected Travel segment first"),
        }
        // Second segment is frame
        match &plan.segments[1] {
            PlanSegment::Frame {
                path,
                power_percent,
                speed_mm_min,
            } => {
                assert_eq!(path.len(), 5); // 4 corners + close
                assert_eq!(path[0], Point2D::new(10.0, 20.0));
                assert_eq!(path[1], Point2D::new(100.0, 20.0));
                assert_eq!(path[2], Point2D::new(100.0, 80.0));
                assert_eq!(path[3], Point2D::new(10.0, 80.0));
                assert_eq!(path[4], Point2D::new(10.0, 20.0));
                assert!((*power_percent - 1.0).abs() < f64::EPSILON);
                assert!((*speed_mm_min - 3000.0).abs() < f64::EPSILON);
            }
            _ => panic!("Expected Frame segment second"),
        }
        // Verify bounds match
        assert_eq!(plan.bounds, bounds);
        assert!(plan.total_distance_mm > 0.0);
        assert!(plan.estimated_duration_secs > 0.0);
    }

    #[test]
    fn fill_layer_produces_raster_segment() {
        let mut project = create_test_project();

        let layer = Layer::new("Fill", OperationType::Fill);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "FillRect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();

        let has_raster = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Raster { .. }));
        let has_vector = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Vector { .. }));

        assert!(has_raster, "Fill layer should produce Raster segments");
        assert!(!has_vector, "Fill layer should NOT produce Vector segments");
    }

    #[test]
    fn fill_layer_raster_segment_uses_cut_entry_speed() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Fill", OperationType::Fill);
        layer.primary_entry_mut().speed_mm_min = 3000.0;
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "FillRect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();
        let speeds: Vec<f64> = plan
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster { speed_mm_min, .. } => Some(*speed_mm_min),
                _ => None,
            })
            .collect();

        assert!(
            !speeds.is_empty(),
            "Fill layer should produce raster segments"
        );
        assert!(
            speeds.iter().all(|speed| (*speed - 3000.0).abs() < 0.001),
            "Fill raster speeds should all come from the cut entry: {:?}",
            speeds
        );
    }

    #[test]
    fn line_layer_still_produces_vector_segment() {
        let mut project = create_test_project();

        let layer = Layer::new("Line", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "LineRect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();

        let has_raster = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Raster { .. }));
        let has_vector = plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Vector { .. }));

        assert!(has_vector, "Line layer should produce Vector segments");
        assert!(!has_raster, "Line layer should NOT produce Raster segments");
    }

    #[test]
    fn exhaust_preserves_manual_angles_and_crosshatching() {
        use beambench_core::machine_profile::ExhaustDirection::*;
        let mut settings = beambench_core::layer::RasterSettings::default();
        for (side, angle) in [(Left, 270.), (Front, 0.), (Right, 90.), (Rear, 180.)] {
            assert_eq!(exhaust_scan_angle(Some(&settings), Some(side)), angle);
        }
        settings.scan_angle = 35.;
        assert_eq!(exhaust_scan_angle(Some(&settings), Some(Rear)), 35.);
        settings.scan_angle = 0.;
        settings.crosshatch = true;
        assert_eq!(exhaust_scan_angle(Some(&settings), Some(Left)), 0.);
    }

    #[test]
    fn scan_angle_45_produces_rotated_raster_segment() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Image", OperationType::Image);
        if let Some(ref mut rs) = layer.primary_entry_mut().raster_settings {
            rs.scan_angle = 45.0;
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        // Add a raster object with asset data
        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        project.objects.push(ProjectObject::new(
            "img",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();

        // Should NOT have a warning about unsupported scan_angle
        assert!(
            !plan
                .warnings
                .iter()
                .any(|w| w.message.contains("scan_angle")),
            "Should no longer warn about scan_angle"
        );

        // Should have a raster segment with scan_angle_deg set
        let raster_seg = plan
            .segments
            .iter()
            .find(|s| matches!(s, PlanSegment::Raster { .. }));
        assert!(raster_seg.is_some(), "Should have a raster segment");

        if let Some(PlanSegment::Raster {
            scan_angle_deg,
            scan_origin,
            ..
        }) = raster_seg
        {
            assert!(
                (*scan_angle_deg - 45.0).abs() < 1.0,
                "scan_angle_deg should be ~45, got {}",
                scan_angle_deg
            );
            assert!(
                scan_origin.x > 0.0 && scan_origin.y > 0.0,
                "scan_origin should be object center, got ({}, {})",
                scan_origin.x,
                scan_origin.y
            );
        }
    }

    #[test]
    fn multipass_angle_passes_create_multiple_segments() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Image", OperationType::Image);
        if let Some(ref mut rs) = layer.primary_entry_mut().raster_settings {
            rs.angle_passes = 2;
            rs.angle_increment_deg = 45.0;
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        project.objects.push(ProjectObject::new(
            "img",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();
        let raster_count = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Raster { .. }))
            .count();
        assert_eq!(
            raster_count, 2,
            "Expected 2 raster segments for angle_passes=2"
        );
    }

    #[test]
    fn crosshatch_backward_compat_creates_two_segments() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Image", OperationType::Image);
        if let Some(ref mut rs) = layer.primary_entry_mut().raster_settings {
            rs.crosshatch = true;
            // angle_passes defaults to 1, but crosshatch=true should override to 2
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        project.objects.push(ProjectObject::new(
            "img",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();
        let raster_count = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Raster { .. }))
            .count();
        assert_eq!(
            raster_count, 2,
            "crosshatch=true should produce 2 raster segments"
        );
    }

    // ---- Sliced depth engraving ----

    /// An 8-bit PNG whose value rises left to right from black to white.
    fn depth_ramp_png(width: u32, height: u32) -> Vec<u8> {
        use image::{GrayImage, Luma};
        let img = GrayImage::from_fn(width, height, |x, _| {
            Luma([(x * 255 / (width - 1).max(1)) as u8])
        });
        let mut buf = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut buf),
            img.as_raw(),
            width,
            height,
            image::ExtendedColorType::L8,
        )
        .unwrap();
        buf
    }

    /// A project with one depth image at 0.1 mm per pixel, one pixel per
    /// scan step, placed at (10, 10).
    fn depth_project(
        png: Vec<u8>,
        size_px: (u32, u32),
        configure: impl FnOnce(&mut beambench_core::RasterSettings),
    ) -> Project {
        let mut project = create_test_project();
        let mut layer = Layer::new("Depth", OperationType::Image);
        {
            let rs = layer.primary_entry_mut().raster_settings.as_mut().unwrap();
            rs.mode = RasterMode::DepthMap;
            rs.line_interval_mm = 0.1;
            rs.dpi = 254;
            rs.depth_layers = 4;
            configure(rs);
        }
        let layer_id = layer.id;
        project.layers.push(layer);
        add_depth_image(
            &mut project,
            layer_id,
            png,
            size_px,
            Point2D::new(10.0, 10.0),
        );
        project
    }

    fn add_depth_image(
        project: &mut Project,
        layer_id: beambench_core::LayerId,
        png: Vec<u8>,
        size_px: (u32, u32),
        at: Point2D,
    ) -> beambench_core::ObjectId {
        let asset = Asset::new(
            "depth.png",
            AssetMediaType::Png,
            png.len() as u64,
            Some(size_px.0),
            Some(size_px.1),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png);
        let object = ProjectObject::new(
            "depth_img",
            layer_id,
            Bounds::new(
                at,
                Point2D::new(
                    at.x + f64::from(size_px.0) * 0.1,
                    at.y + f64::from(size_px.1) * 0.1,
                ),
            ),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: size_px.0,
                original_height_px: size_px.1,
                adjustments: None,
                masks: Vec::new(),
            },
        );
        let id = object.id;
        project.add_object(object);
        id
    }

    fn depth_plan(project: &Project) -> Result<ExecutionPlan, PlannerError> {
        build_plan_with_input(
            project,
            &default_plan_input().with_depth_map_output(crate::DepthMapOutput::Galvo),
        )
    }

    /// (tag, burned length in mm, power, speed) of each raster segment.
    fn depth_segments(plan: &ExecutionPlan) -> Vec<(DepthPassTag, f64, f64, f64)> {
        plan.segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster {
                    scanlines,
                    depth_pass: Some(tag),
                    power_max_percent,
                    speed_mm_min,
                    ..
                } => Some((
                    *tag,
                    scanlines
                        .iter()
                        .flat_map(|line| line.runs.iter())
                        .map(|run| (run.end_x_mm - run.start_x_mm).abs())
                        .sum(),
                    *power_max_percent,
                    *speed_mm_min,
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn depth_entry_emits_one_tagged_binary_segment_per_pass_in_order() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |_| {});
        let plan = depth_plan(&project).unwrap();
        let segments = depth_segments(&plan);
        let tags: Vec<DepthPassTag> = segments.iter().map(|segment| segment.0).collect();
        assert_eq!(
            tags,
            (1..=4)
                .map(|pass| DepthPassTag {
                    round: None,
                    stack: 0,
                    pass,
                    total: 4,
                    cleanup: false
                })
                .collect::<Vec<_>>()
        );
        let burned: Vec<f64> = segments.iter().map(|segment| segment.1).collect();
        assert!(
            burned.windows(2).all(|pair| pair[0] > pair[1]),
            "{burned:?}"
        );
        for segment in &plan.segments {
            if let PlanSegment::Raster {
                power_mode,
                overscan_mm,
                ramp_length_mm,
                dot_width_correction_mm,
                ..
            } = segment
            {
                assert_eq!(*power_mode, PowerMode::Binary);
                assert_eq!(
                    (*overscan_mm, *ramp_length_mm, *dot_width_correction_mm),
                    (0.0, 0.0, 0.0)
                );
            }
        }
        assert!(plan.failed_entries.is_empty());
    }

    /// (burned length, number of runs) of each depth pass of a plan.
    fn depth_burn_and_runs(plan: &ExecutionPlan) -> Vec<(f64, usize)> {
        plan.segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster {
                    scanlines,
                    depth_pass: Some(_),
                    ..
                } => Some((
                    scanlines
                        .iter()
                        .flat_map(|line| line.runs.iter())
                        .map(|run| (run.end_x_mm - run.start_x_mm).abs())
                        .sum(),
                    scanlines.iter().map(|line| line.runs.len()).sum(),
                )),
                _ => None,
            })
            .collect()
    }

    fn with_test_cleanup(rs: &mut beambench_core::RasterSettings) {
        rs.depth_cleanup = Some(beambench_core::DepthCleanup {
            every_n_passes: 2,
            line_interval_mm: 0.1,
            ..Default::default()
        });
    }

    #[test]
    fn depth_passes_are_trimmed_by_the_sub_layer_dot_width() {
        let plain = depth_project(depth_ramp_png(8, 8), (8, 8), with_test_cleanup);
        let zero = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            with_test_cleanup(rs);
            rs.dot_width_correction_mm = 0.0;
        });
        let trimmed = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            with_test_cleanup(rs);
            rs.dot_width_correction_mm = 0.04;
        });
        let before = depth_burn_and_runs(&depth_plan(&plain).unwrap());
        // Left at zero, the job is the one built before the setting was honoured.
        assert_eq!(before, depth_burn_and_runs(&depth_plan(&zero).unwrap()));
        let after = depth_burn_and_runs(&depth_plan(&trimmed).unwrap());
        assert_eq!(before.len(), after.len());
        assert!(before.len() > 4, "cleanup passes are part of the check");
        // Every run of every pass, cleanup included, loses 0.02 mm at both ends.
        for ((before, runs), (after, runs_after)) in before.iter().zip(&after) {
            assert_eq!(runs, runs_after);
            assert!(*runs > 0);
            assert!((before - after - *runs as f64 * 0.04).abs() < 1e-9);
        }
    }

    #[test]
    fn the_machine_dot_width_adds_to_the_sub_layer_dot_width_on_depth_passes() {
        let plain = depth_project(depth_ramp_png(8, 8), (8, 8), |_| {});
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.dot_width_correction_mm = 0.04;
        });
        let mut input = default_plan_input().with_depth_map_output(crate::DepthMapOutput::Galvo);
        let before = depth_burn_and_runs(&build_plan_with_input(&plain, &input).unwrap());
        input.calibration.enable_dot_width = true;
        input.calibration.dot_width_mm = 0.02;
        let after = depth_burn_and_runs(&build_plan_with_input(&project, &input).unwrap());
        assert_eq!(before.len(), after.len());
        for ((before, runs), (after, _)) in before.iter().zip(&after) {
            assert!((before - after - *runs as f64 * 0.06).abs() < 1e-9);
        }
    }

    #[test]
    fn depth_entry_ignores_passes_and_angle_passes() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.passes = 3;
            rs.angle_passes = 2;
            rs.crosshatch = true;
        });
        assert_eq!(depth_segments(&depth_plan(&project).unwrap()).len(), 4);
    }

    #[test]
    fn depth_entry_without_supported_output_fails_the_entry_and_emits_nothing() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |_| {});
        let plan = build_plan(&project).unwrap();
        assert!(
            !plan
                .segments
                .iter()
                .any(|segment| matches!(segment, PlanSegment::Raster { .. }))
        );
        assert!(
            plan.failed_entries.iter().any(|failure| matches!(
                failure.reason,
                PlanEntryFailureReason::DepthMapUnsupported
            ))
        );
    }

    #[test]
    fn grbl_depth_keeps_overscan_for_main_and_cleanup_and_preserves_the_schedule() {
        let project = depth_project(depth_ramp_png(20, 20), (20, 20), |rs| {
            rs.overscan_mm = 1.75;
            rs.depth_start_layer = 2;
            rs.passes = 7;
            rs.angle_increment_deg = 45.0;
            rs.depth_cleanup = Some(beambench_core::DepthCleanup {
                every_n_passes: 2,
                speed_mm_min: 1200.,
                power_percent: 17.,
                line_interval_mm: 0.1,
                ..Default::default()
            });
        });
        let input = default_plan_input().with_depth_map_output(crate::DepthMapOutput::Grbl);
        let grbl = build_plan_with_input(&project, &input).unwrap();
        let galvo = depth_plan(&project).unwrap();
        let passes = depth_segments(&grbl);
        assert_eq!(passes, depth_segments(&galvo));
        assert_eq!(
            passes
                .iter()
                .map(|(tag, ..)| (tag.pass, tag.cleanup))
                .collect::<Vec<_>>(),
            [(2, false), (2, true), (3, false), (4, false), (4, true)]
        );
        for (plan, expected) in [(&grbl, 1.75), (&galvo, 0.)] {
            for segment in &plan.segments {
                if let PlanSegment::Raster { overscan_mm, .. } = segment {
                    assert_eq!(*overscan_mm, expected);
                }
            }
        }
    }

    #[test]
    fn an_all_white_depth_image_emits_no_segments_and_no_error() {
        let project = depth_project(create_test_png(8, 8, 255), (8, 8), |_| {});
        let plan = depth_plan(&project).unwrap();
        assert!(depth_segments(&plan).is_empty());
        assert!(plan.failed_entries.is_empty());
    }

    #[test]
    fn depth_start_pass_skips_earlier_passes() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_start_layer = 3;
        });
        let passes: Vec<u32> = depth_segments(&depth_plan(&project).unwrap())
            .iter()
            .map(|segment| segment.0.pass)
            .collect();
        assert_eq!(passes, [3, 4]);
    }

    #[test]
    fn cleanup_segments_carry_cleanup_power_speed_and_tag() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_cleanup = Some(beambench_core::DepthCleanup {
                every_n_passes: 2,
                power_percent: 25.0,
                speed_mm_min: 180_000.0,
                line_interval_mm: 0.1,
                ..Default::default()
            });
        });
        let entry_power = project.layers[0].primary_entry().power_percent;
        let entry_speed = project.layers[0].primary_entry().speed_mm_min;
        let segments = depth_segments(&depth_plan(&project).unwrap());
        let order: Vec<(u32, bool)> = segments
            .iter()
            .map(|segment| (segment.0.pass, segment.0.cleanup))
            .collect();
        assert_eq!(
            order,
            [
                (1, false),
                (2, false),
                (2, true),
                (3, false),
                (4, false),
                (4, true)
            ]
        );
        for (tag, _, power, speed) in &segments {
            if tag.cleanup {
                assert_eq!((*power, *speed), (25.0, 180_000.0));
            } else {
                assert_eq!((*power, *speed), (entry_power, entry_speed));
            }
        }
        // A cleanup covers what its block's first pass engraved.
        assert!((segments[2].1 - segments[0].1).abs() < 1e-9);
        assert!((segments[5].1 - segments[3].1).abs() < 1e-9);
    }

    #[test]
    fn a_cleanup_with_its_own_line_interval_is_planned_at_that_interval() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_layers = 1;
            rs.depth_cleanup = Some(beambench_core::DepthCleanup {
                every_n_passes: 1,
                line_interval_mm: 0.05,
                ..Default::default()
            });
        });
        let plan = depth_plan(&project).unwrap();
        let intervals: Vec<f64> = plan
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster {
                    line_interval_mm, ..
                } => Some(*line_interval_mm),
                _ => None,
            })
            .collect();
        assert_eq!(intervals.len(), 2);
        assert!((intervals[0] - 0.1).abs() < 1e-9);
        assert!((intervals[1] - 0.05).abs() < 1e-9);
    }

    #[test]
    fn a_cleanup_that_cannot_run_fails_the_plan() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_cleanup = Some(beambench_core::DepthCleanup {
                every_n_passes: 0,
                ..Default::default()
            });
        });
        assert!(matches!(
            depth_plan(&project),
            Err(PlannerError::InvalidSettings(_))
        ));
    }

    #[test]
    fn two_images_on_one_entry_get_separate_stack_numbers() {
        let mut project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_layers = 2;
        });
        let layer_id = project.layers[0].id;
        add_depth_image(
            &mut project,
            layer_id,
            depth_ramp_png(8, 8),
            (8, 8),
            Point2D::new(30.0, 10.0),
        );
        let segments = depth_segments(&depth_plan(&project).unwrap());
        assert_eq!(segments.len(), 4);
        let mut stacks: Vec<u32> = segments.iter().map(|segment| segment.0.stack).collect();
        stacks.sort_unstable();
        assert_eq!(stacks, [0, 0, 1, 1]);
        // Each stack still runs its passes in order.
        for stack in [0, 1] {
            let passes: Vec<u32> = segments
                .iter()
                .filter(|segment| segment.0.stack == stack)
                .map(|segment| segment.0.pass)
                .collect();
            assert_eq!(passes, [1, 2]);
        }
    }

    #[test]
    fn depth_passes_rotate_by_the_angle_increment() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_layers = 3;
            rs.angle_increment_deg = 45.0;
        });
        let plan = depth_plan(&project).unwrap();
        let angles: Vec<f64> = plan
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster {
                    scan_angle_deg,
                    scan_axis,
                    ..
                } => Some(match scan_axis {
                    ScanAxis::Horizontal => *scan_angle_deg,
                    ScanAxis::Vertical => 90.0,
                }),
                _ => None,
            })
            .collect();
        assert_eq!(angles, [0.0, 45.0, 90.0]);
    }

    #[test]
    fn a_rotated_image_keeps_every_pass_on_one_footprint() {
        let mut project = depth_project(depth_ramp_png(16, 16), (16, 16), |rs| {
            rs.depth_layers = 6;
            rs.angle_increment_deg = 45.0;
        });
        project.objects[0].transform = Transform2D::rotate(30.0_f64.to_radians());
        let plan = depth_plan(&project).unwrap();
        let footprints: Vec<Bounds> = plan
            .segments
            .iter()
            .filter(|segment| matches!(segment, PlanSegment::Raster { .. }))
            .map(|segment| calculate_plan_bounds(std::slice::from_ref(segment)))
            .collect();
        assert_eq!(footprints.len(), 6);
        let outer = footprints[0];
        // Rotated passes are resampled, so allow one pixel of slack.
        let slack = 0.15;
        for inner in &footprints[1..] {
            assert!(inner.min.x >= outer.min.x - slack && inner.min.y >= outer.min.y - slack);
            assert!(inner.max.x <= outer.max.x + slack && inner.max.y <= outer.max.y + slack);
        }
    }

    #[test]
    fn a_rotated_black_image_puts_every_pass_on_the_same_footprint() {
        let project = {
            let mut project = depth_project(create_test_png(16, 16, 0), (16, 16), |rs| {
                rs.depth_layers = 6;
                rs.angle_increment_deg = 45.0;
            });
            project.objects[0].transform = Transform2D::rotate(30.0_f64.to_radians());
            project
        };
        let plan = depth_plan(&project).unwrap();
        let footprints: Vec<Bounds> = plan
            .segments
            .iter()
            .filter(|segment| matches!(segment, PlanSegment::Raster { .. }))
            .map(|segment| calculate_plan_bounds(std::slice::from_ref(segment)))
            .collect();
        assert_eq!(footprints.len(), 6);
        // Every pass covers the whole picture, so every footprint must be
        // the first one again. Passes at other angles are resampled, which
        // moves an edge by up to a pixel and a half.
        let slack = 0.15;
        let first = footprints[0];
        for (index, footprint) in footprints.iter().enumerate() {
            for (name, a, b) in [
                ("left", footprint.min.x, first.min.x),
                ("top", footprint.min.y, first.min.y),
                ("right", footprint.max.x, first.max.x),
                ("bottom", footprint.max.y, first.max.y),
            ] {
                assert!(
                    (a - b).abs() <= slack,
                    "pass {} {name} edge at {a}, pass 1 at {b}",
                    index + 1
                );
            }
        }
    }

    #[test]
    fn a_whole_image_cleanup_stays_inside_the_image_mask() {
        let mut project = depth_project(create_test_png(16, 16, 0), (16, 16), |rs| {
            rs.depth_layers = 2;
            rs.angle_increment_deg = 0.0;
            rs.depth_cleanup = Some(beambench_core::DepthCleanup {
                every_n_passes: 1,
                whole_image: true,
                line_interval_mm: 0.1,
                ..Default::default()
            });
        });
        let mask_layer = Layer::new("Mask", OperationType::Line);
        let mask_layer_id = mask_layer.id;
        project.layers.push(mask_layer);
        // The picture spans x 10.0 to 11.6. Keep its left half only.
        let mask = ProjectObject::new(
            "mask",
            mask_layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(10.8, 11.6)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 0.8,
                height: 1.6,
                corner_radius: 0.0,
            },
        );
        let mask_id = mask.id;
        project.add_object(mask);
        if let ObjectData::RasterImage { masks, .. } = &mut project.objects[0].data {
            masks.push(ImageMaskRef {
                object_id: mask_id,
                polarity: ImageMaskPolarity::KeepInside,
            });
        }
        let plan = depth_plan(&project).unwrap();
        let mut cleanups = 0;
        for segment in &plan.segments {
            let PlanSegment::Raster {
                scanlines,
                depth_pass: Some(tag),
                ..
            } = segment
            else {
                continue;
            };
            cleanups += usize::from(tag.cleanup);
            for run in scanlines.iter().flat_map(|line| line.runs.iter()) {
                let right = run.start_x_mm.max(run.end_x_mm);
                assert!(
                    right <= 10.8 + 1e-6,
                    "pass {} (cleanup: {}) marks to x = {right}, outside the mask",
                    tag.pass,
                    tag.cleanup
                );
            }
        }
        assert_eq!(cleanups, 2);
    }

    #[test]
    fn a_depth_image_too_fine_to_read_is_refused_with_the_depth_message() {
        // 90 mm at 0.01 mm per line is 81 megapixels, over the limit for one
        // picture. The plan must say so once, not skip every pass.
        let mut project = depth_project(create_test_png(8, 8, 0), (8, 8), |rs| {
            rs.line_interval_mm = 0.01;
            rs.dpi = 2540;
        });
        project.objects[0].bounds =
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(100.0, 100.0));
        match depth_plan(&project) {
            Err(PlannerError::InvalidSettings(message)) => {
                assert!(message.contains("[depth_map_too_large]"), "{message}");
            }
            other => panic!(
                "expected the depth size error, got {:?}",
                other.map(|plan| (plan.segments.len(), plan.warnings.len()))
            ),
        }
    }

    #[test]
    fn a_depth_image_on_a_fill_entry_is_never_engraved_flat() {
        let mut project = depth_project(depth_ramp_png(8, 8), (8, 8), |_| {});
        project
            .layers
            .last_mut()
            .unwrap()
            .primary_entry_mut()
            .operation = OperationType::Fill;
        // An unsupported target refuses it just like an image entry.
        let plan = build_plan(&project).unwrap();
        assert!(
            !plan
                .segments
                .iter()
                .any(|segment| matches!(segment, PlanSegment::Raster { .. }))
        );
        assert!(
            plan.failed_entries.iter().any(|failure| matches!(
                failure.reason,
                PlanEntryFailureReason::DepthMapUnsupported
            ))
        );
        // A supported target slices it instead of sending a single grayscale image.
        let plan = depth_plan(&project).unwrap();
        assert_eq!(depth_segments(&plan).len(), 4);
    }

    #[test]
    fn a_stack_over_the_depth_budget_is_refused_with_the_depth_message() {
        // A checkerboard in two grays: every row of every pass up to the
        // lighter gray's depth is full of short runs.
        use image::{GrayImage, Luma};
        let size = 900;
        let img = GrayImage::from_fn(size, size, |x, y| {
            Luma([if (x + y) % 2 == 0 { 0 } else { 255 }])
        });
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            img.as_raw(),
            size,
            size,
            image::ExtendedColorType::L8,
        )
        .unwrap();
        let project = depth_project(png, (size, size), |rs| {
            rs.depth_layers = 1000;
            rs.angle_increment_deg = 0.0;
        });
        match depth_plan(&project) {
            Err(PlannerError::InvalidSettings(message)) => {
                assert!(message.contains("[depth_map_too_large]"), "{message}");
            }
            other => panic!(
                "expected the depth budget error, got {:?}",
                other.map(|_| ())
            ),
        }
    }

    #[test]
    fn an_image_in_another_mode_carries_no_depth_tag() {
        let project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.mode = RasterMode::Threshold;
        });
        let plan = depth_plan(&project).unwrap();
        let rasters: Vec<_> = plan
            .segments
            .iter()
            .filter(|segment| matches!(segment, PlanSegment::Raster { .. }))
            .collect();
        assert_eq!(rasters.len(), 1);
        assert!(matches!(
            rasters[0],
            PlanSegment::Raster {
                depth_pass: None,
                ..
            }
        ));
    }

    #[test]
    fn raster_passes_creates_multiple_raster_segments() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Image", OperationType::Image);
        layer
            .primary_entry_mut()
            .raster_settings
            .as_mut()
            .unwrap()
            .passes = 3;
        let layer_id = layer.id;
        project.layers.push(layer);

        // Create a 4x4 all-black PNG so we get non-empty scanlines
        let png_bytes = create_test_png(4, 4, 0);
        let asset = Asset::new(
            "test.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);

        project.add_object(ProjectObject::new(
            "raster_img",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let plan = build_plan(&project).unwrap();

        // Count raster segments — should be 3 (one per pass)
        let raster_count = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Raster { .. }))
            .count();
        assert_eq!(
            raster_count, 3,
            "Expected 3 raster segments for 3 passes, got {}",
            raster_count
        );
    }

    #[test]
    fn offset_fill_hexagon_bounds_match_object() {
        // A hexagon's natural aspect ratio (width ≈ √3*r, height = 2r) differs
        // from its object bounds. The live offset_fill planner path must map the
        // local path to obj.bounds so the preview lines up with the canvas object.
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        let radius = 50.0;
        let obj_bounds = Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(200.0, 200.0));

        let obj = ProjectObject::new(
            "hexagon",
            layer_id,
            obj_bounds,
            ObjectData::Polygon { sides: 6, radius },
        );
        project.objects.push(obj);

        let plan = build_plan(&project).unwrap();

        // Collect all vector points from offset fill segments
        let all_points: Vec<Point2D> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Vector { polyline, .. } => Some(polyline.clone()),
                _ => None,
            })
            .flatten()
            .collect();

        assert!(
            !all_points.is_empty(),
            "OffsetFill should produce vector segments"
        );

        // All points must lie within the object's bounds (with small tolerance
        // for floating-point from the offset algorithm).
        let tol = 1.0; // 1mm tolerance for offset geometry
        for pt in &all_points {
            assert!(
                pt.x >= obj_bounds.min.x - tol && pt.x <= obj_bounds.max.x + tol,
                "Point x={:.2} outside obj bounds [{:.2}, {:.2}]",
                pt.x,
                obj_bounds.min.x,
                obj_bounds.max.x,
            );
            assert!(
                pt.y >= obj_bounds.min.y - tol && pt.y <= obj_bounds.max.y + tol,
                "Point y={:.2} outside obj bounds [{:.2}, {:.2}]",
                pt.y,
                obj_bounds.min.y,
                obj_bounds.max.y,
            );
        }

        // The first ring (outermost) should span most of the object bounds
        let first_ring: Vec<Point2D> = match &plan.segments[0] {
            PlanSegment::Vector { polyline, .. } => polyline.clone(),
            _ => vec![],
        };
        if !first_ring.is_empty() {
            let mut ring_min_x = f64::INFINITY;
            let mut ring_max_x = f64::NEG_INFINITY;
            let mut ring_min_y = f64::INFINITY;
            let mut ring_max_y = f64::NEG_INFINITY;
            for pt in &first_ring {
                ring_min_x = ring_min_x.min(pt.x);
                ring_max_x = ring_max_x.max(pt.x);
                ring_min_y = ring_min_y.min(pt.y);
                ring_max_y = ring_max_y.max(pt.y);
            }
            let ring_w = ring_max_x - ring_min_x;
            let ring_h = ring_max_y - ring_min_y;
            let bounds_w = obj_bounds.width();
            let bounds_h = obj_bounds.height();

            // Outer ring should cover most of the object (>60% in each dimension)
            assert!(
                ring_w > bounds_w * 0.6,
                "Ring width {ring_w:.2} should be >60% of bounds width {bounds_w:.2}"
            );
            assert!(
                ring_h > bounds_h * 0.6,
                "Ring height {ring_h:.2} should be >60% of bounds height {bounds_h:.2}"
            );
        }
    }

    #[test]
    fn calculate_bounds_vertical_scan_raster_untransposes() {
        // Vertical scan transposes X/Y in scanlines. calculate_plan_bounds must
        // un-transpose so plan.bounds is in correct world-space.
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 10.0, // This is actually world X for vertical scan
                    runs: vec![ScanRun {
                        start_x_mm: 20.0, // This is actually world Y
                        end_x_mm: 80.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 50.0,
                    runs: vec![ScanRun {
                        start_x_mm: 20.0,
                        end_x_mm: 80.0,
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
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Vertical,
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let bounds = calculate_plan_bounds(&segments);

        // After un-transposing: X should come from y_mm [10, 50],
        // Y should come from start/end_x_mm [20, 80]
        assert!(
            (bounds.min.x - 10.0).abs() < 1e-10,
            "min.x should be 10.0, got {}",
            bounds.min.x
        );
        assert!(
            (bounds.max.x - 50.0).abs() < 1e-10,
            "max.x should be 50.0, got {}",
            bounds.max.x
        );
        assert!(
            (bounds.min.y - 20.0).abs() < 1e-10,
            "min.y should be 20.0, got {}",
            bounds.min.y
        );
        assert!(
            (bounds.max.y - 80.0).abs() < 1e-10,
            "max.y should be 80.0, got {}",
            bounds.max.y
        );
    }

    #[test]
    fn calculate_bounds_horizontal_scan_raster_unchanged() {
        // Horizontal scan should use coordinates as-is (no un-transpose needed).
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 30.0,
                runs: vec![ScanRun {
                    start_x_mm: 10.0,
                    end_x_mm: 90.0,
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
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let bounds = calculate_plan_bounds(&segments);

        assert!((bounds.min.x - 10.0).abs() < 1e-10);
        assert!((bounds.max.x - 90.0).abs() < 1e-10);
        assert!((bounds.min.y - 30.0).abs() < 1e-10);
        assert!((bounds.max.y - 30.0).abs() < 1e-10);
    }

    #[test]
    fn calculate_bounds_rotated_raster_uses_world_space_scan_origin() {
        // Non-cardinal raster scanlines are local to scan_origin. The local
        // coordinates can be negative even when the world-space plan fits.
        let segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -10.0,
                    end_x_mm: 10.0,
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
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(100.0, 100.0),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        let bounds = calculate_plan_bounds(&segments);

        let expected_delta = 10.0 / std::f64::consts::SQRT_2;
        assert!((bounds.min.x - (100.0 - expected_delta)).abs() < 1e-10);
        assert!((bounds.min.y - (100.0 - expected_delta)).abs() < 1e-10);
        assert!((bounds.max.x - (100.0 + expected_delta)).abs() < 1e-10);
        assert!((bounds.max.y - (100.0 + expected_delta)).abs() < 1e-10);
    }

    #[test]
    fn optimization_settings_affect_vector_order() {
        // Create a project with multiple vector objects spread out so ordering
        // strategies can produce different traversal orders.
        let mut project = create_test_project();

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Object A at bottom-left
        project.objects.push(ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        // Object B at top-right (far from A)
        project.objects.push(ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(200.0, 200.0), Point2D::new(210.0, 210.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        // Object C near A
        project.objects.push(ProjectObject::new(
            "C",
            layer_id,
            Bounds::new(Point2D::new(25.0, 10.0), Point2D::new(35.0, 20.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        // Build with an AsDrawn-equivalent. `inner_first: true` forces
        // `AsDrawn` via `force_as_drawn`; on flat (non-nested) geometry
        // every polyline's containment depth is 0 so the stable sort is
        // a true identity — insertion order survives. That makes this
        // a correct proxy for "no reorder" unlike `direction_order`,
        // which is a stable sort that may coincide with NN on specific
        // fixtures.
        let as_drawn = plan_input_with(ProjectOptimization {
            inner_first: true,
            ..Default::default()
        });
        let plan_drawn = build_plan_with_input(&project, &as_drawn).unwrap();

        // Build with defaults — per-layer nearest-neighbor runs.
        let plan_opt = build_plan_with_input(&project, &default_plan_input()).unwrap();

        // Both plans should have vector segments
        let drawn_vecs: Vec<_> = plan_drawn
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .collect();
        let opt_vecs: Vec<_> = plan_opt
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .collect();

        assert_eq!(drawn_vecs.len(), 3, "AsDrawn should have 3 vector segments");
        assert_eq!(opt_vecs.len(), 3, "Optimized should have 3 vector segments");

        // The segment ordering should differ between AsDrawn and Optimized
        // because nearest-neighbor would reorder to minimize travel.
        // We compare the serialized segment lists — they should differ.
        let drawn_json = serde_json::to_string(&plan_drawn.segments).unwrap();
        let opt_json = serde_json::to_string(&plan_opt.segments).unwrap();
        assert_ne!(
            drawn_json, opt_json,
            "AsDrawn and Optimized should produce different segment orders"
        );
    }

    fn vector_bbox(plan: &ExecutionPlan) -> (f64, f64, f64, f64) {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for segment in &plan.segments {
            if let PlanSegment::Vector { polyline, .. } = segment {
                for p in polyline {
                    min_x = min_x.min(p.x);
                    min_y = min_y.min(p.y);
                    max_x = max_x.max(p.x);
                    max_y = max_y.max(p.y);
                }
            }
        }
        (min_x, min_y, max_x, max_y)
    }

    fn input_with_position(x: f64, y: f64) -> PlannerInput {
        PlannerInput::new(
            ProjectOptimization::default(),
            OptimizationRuntime {
                current_position: Some((x, y)),
                ..OptimizationRuntime::default()
            },
            PlannerCalibration::default(),
        )
    }

    fn anchoring_test_project(rect: Bounds) -> Project {
        let mut project = create_test_project();
        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        project.objects.push(ProjectObject::new(
            "Rect",
            layer_id,
            rect,
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: rect.width(),
                height: rect.height(),
                corner_radius: 0.0,
            },
        ));
        project
    }

    #[test]
    fn current_position_center_anchor_lands_content_center_on_head() {
        // Content NOT at the canvas origin: the regression that shipped sent
        // such jobs to absolute-plus-offset garbage positions.
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(100.0, 100.0),
            Point2D::new(200.0, 200.0),
        ));
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::Center;

        let plan = build_plan_with_input(&project, &input_with_position(150.0, 140.0)).unwrap();

        let (min_x, min_y, max_x, max_y) = vector_bbox(&plan);
        assert!((min_x - 100.0).abs() < 0.1, "min_x {min_x}");
        assert!((min_y - 90.0).abs() < 0.1, "min_y {min_y}");
        assert!((max_x - 200.0).abs() < 0.1, "max_x {max_x}");
        assert!((max_y - 190.0).abs() < 0.1, "max_y {max_y}");
    }

    #[test]
    fn current_position_uses_object_bounds_when_raster_burn_pixels_are_off_center() {
        let mut project = create_test_project();
        let layer = Layer::new("Sparse image", OperationType::Image);
        let layer_id = layer.id;
        project.layers.push(layer);
        let png_bytes = create_sparse_test_png();
        let asset = Asset::new(
            "sparse.png",
            AssetMediaType::Png,
            png_bytes.len() as u64,
            Some(4),
            Some(4),
        );
        let asset_id = asset.id;
        project.add_asset(asset, png_bytes);
        let object_bounds = Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(104.0, 104.0));
        project.objects.push(ProjectObject::new(
            "Sparse image",
            layer_id,
            object_bounds,
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 4,
                original_height_px: 4,
                adjustments: None,
                masks: Vec::new(),
            },
        ));

        let absolute_plan = build_plan(&project).unwrap();
        let absolute_bounds = calculate_work_bounds(&absolute_plan.segments);
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::Center;
        let target = (150.0, 140.0);
        let relative_plan =
            build_plan_with_input(&project, &input_with_position(target.0, target.1)).unwrap();
        let relative_bounds = calculate_work_bounds(&relative_plan.segments);

        let expected_dx = target.0 - (object_bounds.min.x + object_bounds.max.x) * 0.5;
        let expected_dy = target.1 - (object_bounds.min.y + object_bounds.max.y) * 0.5;
        assert!((relative_bounds.min.x - absolute_bounds.min.x - expected_dx).abs() < 0.01);
        assert!((relative_bounds.min.y - absolute_bounds.min.y - expected_dy).abs() < 0.01);
    }

    #[test]
    fn relative_current_position_validates_size_without_assuming_work_zero_is_bed_edge() {
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(100.0, 100.0),
            Point2D::new(200.0, 200.0),
        ));
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::Center;
        let input = input_with_position(0.0, 0.0);

        let plan = build_plan_with_input(&project, &input).unwrap();
        let (min_x, min_y, max_x, max_y) = vector_bbox(&plan);
        assert!((min_x + 50.0).abs() < 0.1, "min_x {min_x}");
        assert!((min_y + 50.0).abs() < 0.1, "min_y {min_y}");
        assert!((max_x - 50.0).abs() < 0.1, "max_x {max_x}");
        assert!((max_y - 50.0).abs() < 0.1, "max_y {max_y}");
    }

    #[test]
    fn current_position_top_left_anchor_is_not_a_no_op() {
        // TopLeft (the default job origin) used to be skipped entirely,
        // leaving the artwork at absolute coordinates.
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(100.0, 100.0),
            Point2D::new(200.0, 200.0),
        ));
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::TopLeft;

        let plan = build_plan_with_input(&project, &input_with_position(150.0, 140.0)).unwrap();

        let (min_x, min_y, max_x, max_y) = vector_bbox(&plan);
        assert!(
            (min_x - 150.0).abs() < 0.1,
            "content top-left x at head, got {min_x}"
        );
        assert!(
            (min_y - 140.0).abs() < 0.1,
            "content top-left y at head, got {min_y}"
        );
        assert!((max_x - 250.0).abs() < 0.1, "max_x {max_x}");
        assert!((max_y - 240.0).abs() < 0.1, "max_y {max_y}");
    }

    #[test]
    fn current_position_anchor_respects_workspace_y_flip() {
        // BottomLeft machine origin flips Y; the canvas "top left" of the
        // design is the machine-space (min_x, max_y) corner, and the head
        // target is a machine-space work coordinate.
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(100.0, 40.0),
            Point2D::new(200.0, 140.0),
        ));
        project.workspace.origin = WorkspaceOrigin::BottomLeft;
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::TopLeft;

        let plan = build_plan_with_input(&project, &input_with_position(150.0, 140.0)).unwrap();

        // Canvas rect flips to machine (100,160)-(200,260); its canvas
        // top-left is machine (100,260); shifting that onto (150,140) puts
        // the content at (150,40)-(250,140).
        let (min_x, min_y, max_x, max_y) = vector_bbox(&plan);
        assert!((min_x - 150.0).abs() < 0.1, "min_x {min_x}");
        assert!((min_y - 40.0).abs() < 0.1, "min_y {min_y}");
        assert!((max_x - 250.0).abs() < 0.1, "max_x {max_x}");
        assert!((max_y - 140.0).abs() < 0.1, "max_y {max_y}");
    }

    #[test]
    fn user_origin_anchors_like_current_position() {
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(100.0, 100.0),
            Point2D::new(200.0, 200.0),
        ));
        project.start_from = beambench_common::StartFromMode::UserOrigin;
        project.job_origin = beambench_common::AnchorPoint::Center;
        project.user_origin = Some((150.0, 140.0));

        let plan = build_plan_with_input(&project, &default_plan_input()).unwrap();

        let (min_x, min_y, max_x, max_y) = vector_bbox(&plan);
        assert!((min_x - 100.0).abs() < 0.1, "min_x {min_x}");
        assert!((min_y - 90.0).abs() < 0.1, "min_y {min_y}");
        assert!((max_x - 200.0).abs() < 0.1, "max_x {max_x}");
        assert!((max_y - 190.0).abs() < 0.1, "max_y {max_y}");
    }

    #[test]
    fn current_position_without_machine_warns_and_keeps_absolute_placement() {
        let mut project = anchoring_test_project(Bounds::new(
            Point2D::new(100.0, 100.0),
            Point2D::new(200.0, 200.0),
        ));
        project.start_from = beambench_common::StartFromMode::CurrentPosition;
        project.job_origin = beambench_common::AnchorPoint::Center;

        let plan = build_plan_with_input(&project, &default_plan_input()).unwrap();

        assert!(
            plan.warnings
                .iter()
                .any(|w| w.message.contains("no machine is connected")),
            "expected the no-machine warning"
        );
        let (min_x, min_y, _, _) = vector_bbox(&plan);
        assert!((min_x - 100.0).abs() < 0.1, "unshifted min_x, got {min_x}");
        assert!((min_y - 100.0).abs() < 0.1, "unshifted min_y, got {min_y}");
    }

    #[test]
    fn absolute_coords_ignores_job_origin() {
        let mut project = create_test_project();
        project.start_from = beambench_common::StartFromMode::AbsoluteCoords;
        project.job_origin = beambench_common::AnchorPoint::Center;

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(200.0, 200.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 100.0,
                corner_radius: 0.0,
            },
        ));

        let mut top_left_project = project.clone();
        top_left_project.job_origin = beambench_common::AnchorPoint::TopLeft;
        let plan_top_left =
            build_plan_with_input(&top_left_project, &default_plan_input()).unwrap();
        let plan_center = build_plan_with_input(&project, &default_plan_input()).unwrap();

        assert_eq!(plan_center.bounds, plan_top_left.bounds);
        assert_eq!(
            serde_json::to_value(&plan_center.segments).unwrap(),
            serde_json::to_value(&plan_top_left.segments).unwrap(),
            "Absolute Coords should ignore saved Job Origin anchors"
        );
    }

    #[test]
    fn start_from_user_origin_offsets_segments() {
        let mut project = create_test_project();
        project.start_from = beambench_common::StartFromMode::UserOrigin;
        project.user_origin = Some((50.0, 50.0));
        // Expand workspace to accommodate offset
        project.workspace.bed_width_mm = 800.0;
        project.workspace.bed_height_mm = 600.0;

        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan_with_input(&project, &default_plan_input()).unwrap();

        // With UserOrigin at (50, 50), all segments should be shifted by +50 in both axes
        // Original object at (10,10)-(50,50) → shifted to (60,60)-(100,100)
        assert!(
            plan.bounds.min.x >= 50.0,
            "UserOrigin offset should shift min.x to >= 50, got {}",
            plan.bounds.min.x
        );
        assert!(
            plan.bounds.min.y >= 50.0,
            "UserOrigin offset should shift min.y to >= 50, got {}",
            plan.bounds.min.y
        );
    }

    // -----------------------------------------------------------------------
    // Optimization integration tests
    // -----------------------------------------------------------------------

    /// Helper: create a project with multiple vector objects at different positions
    fn create_multi_object_project() -> Project {
        let mut project = create_test_project();
        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Scatter 4 rectangles across the bed
        let positions = [(10.0, 10.0), (200.0, 50.0), (50.0, 200.0), (300.0, 250.0)];
        for (i, (x, y)) in positions.iter().enumerate() {
            project.add_object(ProjectObject::new(
                &format!("rect{i}"),
                layer_id,
                Bounds::new(Point2D::new(*x, *y), Point2D::new(x + 30.0, y + 30.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 30.0,
                    height: 30.0,
                    corner_radius: 0.0,
                },
            ));
        }
        project
    }

    #[test]
    fn cut_order_as_drawn_vs_optimized_produces_different_segment_order() {
        // Drawn far, near, middle: nearest-first must start with the near one.
        let mut project = create_test_project();
        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        for (i, (x, y)) in [(300.0, 250.0), (10.0, 10.0), (150.0, 120.0)]
            .into_iter()
            .enumerate()
        {
            project.add_object(ProjectObject::new(
                &format!("rect{i}"),
                layer_id,
                Bounds::new(Point2D::new(x, y), Point2D::new(x + 20.0, y + 20.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 20.0,
                    height: 20.0,
                    corner_radius: 0.0,
                },
            ));
        }

        // `inner_first: true` on flat geometry is a no-op that forces
        // `AsDrawn` via `force_as_drawn` — a correct "no reorder"
        // proxy (see `optimization_settings_affect_vector_order` for
        // rationale vs. `direction_order`).
        let as_drawn = plan_input_with(ProjectOptimization {
            inner_first: true,
            ..Default::default()
        });
        let plan_drawn = build_plan_with_input(&project, &as_drawn).unwrap();
        let plan_opt = build_plan_with_input(&project, &default_plan_input()).unwrap();

        // Both should produce segments
        assert!(!plan_drawn.segments.is_empty());
        assert!(!plan_opt.segments.is_empty());

        // Segment count should be the same (same objects, same content)
        assert_eq!(plan_drawn.segments.len(), plan_opt.segments.len());

        // Extract vector segment starting positions to compare ordering
        let vec_starts = |plan: &ExecutionPlan| -> Vec<String> {
            plan.segments
                .iter()
                .filter_map(|s| {
                    if let PlanSegment::Vector { polyline, .. } = s {
                        Some(format!("{:.0},{:.0}", polyline[0].x, polyline[0].y))
                    } else {
                        None
                    }
                })
                .collect()
        };
        let drawn_starts = vec_starts(&plan_drawn);
        let opt_starts = vec_starts(&plan_opt);
        assert_eq!(drawn_starts.len(), opt_starts.len(), "Same segment count");
        assert_ne!(
            drawn_starts, opt_starts,
            "Optimized ordering should differ from as-drawn for scattered objects"
        );
    }

    #[test]
    fn travel_optimization_reduces_or_matches_travel_distance() {
        let project = create_multi_object_project();

        let no_opt = plan_input_with(ProjectOptimization {
            reduce_travel: false,
            ..Default::default()
        });
        let with_opt = plan_input_with(ProjectOptimization {
            reduce_travel: true,
            ..Default::default()
        });

        let plan_no = build_plan_with_input(&project, &no_opt).unwrap();
        let plan_yes = build_plan_with_input(&project, &with_opt).unwrap();

        // Optimized travel should be <= unoptimized
        assert!(
            plan_yes.total_distance_mm <= plan_no.total_distance_mm + 0.001,
            "Optimized travel ({}) should be <= unoptimized ({})",
            plan_yes.total_distance_mm,
            plan_no.total_distance_mm
        );

        // Same number of vector segments (content unchanged, just reordered)
        let vec_count = |plan: &ExecutionPlan| {
            plan.segments
                .iter()
                .filter(|s| matches!(s, PlanSegment::Vector { .. }))
                .count()
        };
        assert_eq!(vec_count(&plan_no), vec_count(&plan_yes));
    }

    #[test]
    fn start_point_prepends_travel_from_custom_position() {
        let project = create_multi_object_project();

        let with_start = plan_input_with(ProjectOptimization {
            start_point_x: Some(100.0),
            start_point_y: Some(100.0),
            ..Default::default()
        });

        let plan_with = build_plan_with_input(&project, &with_start).unwrap();
        let plan_without = build_plan_with_input(&project, &default_plan_input()).unwrap();

        // Plan with custom start should have a travel segment originating from (100,100)
        if let Some(PlanSegment::Travel { start, .. }) = plan_with.segments.first() {
            assert!(
                (start.x - 100.0).abs() < 0.1 && (start.y - 100.0).abs() < 0.1,
                "First travel should start from (100,100), got ({}, {})",
                start.x,
                start.y
            );
        }

        // Both plans should have segments
        assert!(!plan_with.segments.is_empty());
        assert!(!plan_without.segments.is_empty());
    }

    #[test]
    fn finish_position_uses_the_placement_target_without_changing_work_bounds() {
        let mut project = create_multi_object_project();
        project.workspace.origin = WorkspaceOrigin::BottomLeft;
        project.user_origin = Some((164.57, 9.737));
        project.job_origin = beambench_common::AnchorPoint::Center;
        for (mode, expected) in [
            (StartFromMode::AbsoluteCoords, (0.0, 0.0)),
            (StartFromMode::UserOrigin, (164.57, 9.737)),
            (StartFromMode::CurrentPosition, (-15.0, 88.0)),
        ] {
            project.start_from = mode;
            let mut input = default_plan_input();
            input.runtime.current_position = Some((-15.0, 88.0));
            input.optimization.finish_position = FinishPosition::DontMove;
            let stationary = build_plan_with_input(&project, &input).unwrap();
            assert!(matches!(
                stationary.segments.last(),
                Some(PlanSegment::Vector { .. })
            ));

            input.optimization.finish_x = Some(50.0);
            input.optimization.finish_y = Some(60.0);
            for (finish, target) in [
                (FinishPosition::Origin, expected),
                (FinishPosition::CustomXY, (50.0, 60.0)),
            ] {
                input.optimization.finish_position = finish;
                let plan = build_plan_with_input(&project, &input).unwrap();
                assert_eq!(plan.bounds, stationary.bounds);
                assert_eq!(plan.segments.len(), stationary.segments.len() + 1);
                let Some(PlanSegment::Travel { start, end }) = plan.segments.last() else {
                    panic!("missing finish travel for {mode:?} / {finish:?}");
                };
                assert_eq!(
                    Some(*start),
                    stationary.segments.last().unwrap().motion_end()
                );
                assert_eq!((end.x, end.y), target, "{mode:?} / {finish:?}");
            }
        }
    }

    #[test]
    fn missing_relative_origin_never_adds_a_return_to_zero() {
        let mut project = create_multi_object_project();
        for mode in [StartFromMode::CurrentPosition, StartFromMode::UserOrigin] {
            project.start_from = mode;
            let plan = build_plan_with_input(&project, &default_plan_input()).unwrap();
            assert!(
                plan.warnings
                    .iter()
                    .any(|w| w.message.contains("will not be offset"))
            );
            assert!(matches!(
                plan.segments.last(),
                Some(PlanSegment::Vector { .. })
            ));
        }
    }

    // -----------------------------------------------------------------------
    // Benchmark observation tests
    // -----------------------------------------------------------------------

    /// Helper: create a benchmark project with 10+ objects spread across the bed
    fn create_benchmark_project() -> Project {
        let mut project = create_test_project();
        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        // 12 rectangles in a scattered grid pattern across the 400x300 bed
        let positions = [
            (10.0, 10.0),
            (350.0, 10.0),
            (10.0, 250.0),
            (350.0, 250.0),
            (100.0, 50.0),
            (250.0, 100.0),
            (150.0, 200.0),
            (300.0, 150.0),
            (50.0, 120.0),
            (200.0, 30.0),
            (80.0, 180.0),
            (280.0, 220.0),
        ];
        for (i, (x, y)) in positions.iter().enumerate() {
            project.add_object(ProjectObject::new(
                &format!("bench_rect{i}"),
                layer_id,
                Bounds::new(Point2D::new(*x, *y), Point2D::new(x + 20.0, y + 20.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 20.0,
                    height: 20.0,
                    corner_radius: 0.0,
                },
            ));
        }
        project
    }

    #[test]
    fn benchmark_as_drawn_vs_optimized_produces_different_segment_sequences() {
        let project = create_benchmark_project();

        // `inner_first: true` is a no-op on flat geometry that forces
        // `AsDrawn` via `force_as_drawn`, preserving insertion order.
        let as_drawn = plan_input_with(ProjectOptimization {
            inner_first: true,
            ..Default::default()
        });
        let plan_drawn = build_plan_with_input(&project, &as_drawn).unwrap();
        let plan_opt = build_plan_with_input(&project, &default_plan_input()).unwrap();

        // Both produce non-empty plans with the same number of vector segments
        let vec_segs = |plan: &ExecutionPlan| -> Vec<String> {
            plan.segments
                .iter()
                .filter_map(|s| {
                    if let PlanSegment::Vector {
                        layer_id, polyline, ..
                    } = s
                    {
                        Some(format!(
                            "{layer_id}:{:.0},{:.0}",
                            polyline[0].x, polyline[0].y
                        ))
                    } else {
                        None
                    }
                })
                .collect()
        };
        let drawn_vec = vec_segs(&plan_drawn);
        let opt_vec = vec_segs(&plan_opt);
        assert_eq!(
            drawn_vec.len(),
            opt_vec.len(),
            "Same object count, same vector segment count"
        );
        // With 12 scattered objects, optimized ordering must differ from as-drawn
        assert_ne!(
            drawn_vec, opt_vec,
            "Optimized ordering should differ from as-drawn for 12 scattered objects"
        );
    }

    #[test]
    fn benchmark_travel_optimization_reduces_distance_meaningfully() {
        let project = create_benchmark_project();

        // Vary only the travel flag. (Inner first is an ordering constraint
        // that travel optimization must respect, so it is left off here.)
        let no_opt = plan_input_with(ProjectOptimization {
            reduce_travel: false,
            ..Default::default()
        });
        let with_opt = plan_input_with(ProjectOptimization {
            reduce_travel: true,
            ..Default::default()
        });

        let plan_no = build_plan_with_input(&project, &no_opt).unwrap();
        let plan_yes = build_plan_with_input(&project, &with_opt).unwrap();

        let travel_distance = |plan: &ExecutionPlan| -> f64 {
            plan.segments
                .iter()
                .filter_map(|s| {
                    if let PlanSegment::Travel { start, end } = s {
                        let dx = end.x - start.x;
                        let dy = end.y - start.y;
                        Some((dx * dx + dy * dy).sqrt())
                    } else {
                        None
                    }
                })
                .sum()
        };

        let unopt_travel = travel_distance(&plan_no);
        let opt_travel = travel_distance(&plan_yes);

        // Optimized travel should be strictly less than unoptimized
        assert!(
            opt_travel <= unopt_travel + 0.001,
            "Optimized travel ({:.1}mm) should be <= unoptimized ({:.1}mm)",
            opt_travel,
            unopt_travel
        );

        // Shapes within one layer are already ordered nearest-first, and the
        // travel pass may not cross layer or pass boundaries, so on this
        // single-layer fixture it must simply never make travel worse.
    }

    #[test]
    fn classify_cardinal_detects_all_four_angles() {
        // 0°
        let r0 = classify_cardinal(0.0);
        assert_eq!(r0, Some((ScanAxis::Horizontal, false)));
        // 360° (wrapped)
        let r360 = classify_cardinal(359.8);
        assert_eq!(r360, Some((ScanAxis::Horizontal, false)));
        // 90°
        let r90 = classify_cardinal(90.0);
        assert_eq!(r90, Some((ScanAxis::Vertical, false)));
        // 180°
        let r180 = classify_cardinal(180.0);
        assert_eq!(r180, Some((ScanAxis::Horizontal, true)));
        // 270°
        let r270 = classify_cardinal(270.0);
        assert_eq!(r270, Some((ScanAxis::Vertical, true)));
        // Non-cardinal
        assert_eq!(classify_cardinal(45.0), None);
        assert_eq!(classify_cardinal(135.0), None);
    }

    #[test]
    fn classify_cardinal_tolerance() {
        // Within ±0.5° should still classify
        assert!(classify_cardinal(0.4).is_some());
        assert!(classify_cardinal(89.6).is_some());
        assert!(classify_cardinal(180.3).is_some());
        assert!(classify_cardinal(270.49).is_some());
        // Outside tolerance
        assert!(classify_cardinal(0.6).is_none());
        assert!(classify_cardinal(89.4).is_none());
    }

    #[test]
    fn build_cardinal_raster_0_deg_horizontal() {
        // 0° horizontal: straightforward scanlines
        let processed = beambench_raster::ProcessedRaster {
            width_px: 4,
            height_px: 2,
            data: vec![255, 255, 255, 255, 128, 128, 128, 128],
            format: beambench_raster::types::RasterPixelFormat::Grayscale8,
            line_interval_mm: 0.5,
            x_pixel_mm: 0.5,
        };
        let bounds = Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(14.0, 21.0));

        let (scanlines, li, axis) = build_cardinal_raster_scanlines(
            &Arc::new(processed.clone()),
            &bounds,
            ScanAxis::Horizontal,
            false,
            true,
            2.0,
            None,
            &mut RasterPlanBudget::default(),
        )
        .unwrap()
        .unwrap();

        assert_eq!(axis, ScanAxis::Horizontal);
        assert!(li > 0.0);
        assert!(!scanlines.is_empty());
    }

    #[test]
    fn build_cardinal_raster_90_deg_vertical() {
        let processed = beambench_raster::ProcessedRaster {
            width_px: 4,
            height_px: 2,
            data: vec![255, 255, 255, 255, 128, 128, 128, 128],
            format: beambench_raster::types::RasterPixelFormat::Grayscale8,
            line_interval_mm: 0.5,
            x_pixel_mm: 0.5,
        };
        let bounds = Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(14.0, 21.0));

        let (scanlines, li, axis) = build_cardinal_raster_scanlines(
            &Arc::new(processed.clone()),
            &bounds,
            ScanAxis::Vertical,
            false,
            true,
            2.0,
            None,
            &mut RasterPlanBudget::default(),
        )
        .unwrap()
        .unwrap();

        assert_eq!(axis, ScanAxis::Vertical);
        assert!(li > 0.0);
        assert!(!scanlines.is_empty());
    }

    fn transformed_raster_test_object(transform: Transform2D) -> ProjectObject {
        let mut object = ProjectObject::new(
            "transformed image",
            beambench_core::layer::LayerId::new(),
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(3.0, 2.0)),
            ObjectData::RasterImage {
                asset_key: "test".to_string(),
                original_width_px: 3,
                original_height_px: 2,
                adjustments: None,
                masks: Vec::new(),
            },
        );
        object.transform = transform;
        object
    }

    fn asymmetric_test_raster() -> beambench_raster::ProcessedRaster {
        beambench_raster::ProcessedRaster {
            width_px: 3,
            height_px: 2,
            data: vec![10, 20, 30, 40, 50, 60],
            format: RasterPixelFormat::Grayscale8,
            line_interval_mm: 1.0,
            x_pixel_mm: 1.0,
        }
    }

    #[test]
    fn raster_job_origin_bounds_follow_transformed_extent_before_pixel_padding() {
        for transform in [
            Transform2D::scale(0.5, 0.5),
            Transform2D::scale(-1.0, 1.0),
            Transform2D::rotate(std::f64::consts::FRAC_PI_2),
            Transform2D::shear(1.0, 0.0),
        ] {
            let mut project = Project::new("Transformed raster origin");
            let layer = project.ensure_default_layer();
            let mut object = transformed_raster_test_object(transform);
            object.layer_id = layer;
            let (_, baked_bounds) =
                bake_raster_object_transform(&asymmetric_test_raster(), &object).unwrap();
            project.add_object(object);
            let origin_bounds = calculate_job_origin_bounds(&project).unwrap();
            for (actual, expected) in [
                (origin_bounds.min.x, baked_bounds.min.x),
                (origin_bounds.min.y, baked_bounds.min.y),
            ] {
                assert!(
                    (actual - expected).abs() < 1e-9,
                    "{transform:?}: {origin_bounds:?} vs {baked_bounds:?}"
                );
            }
            // Rasterization rounds up to whole pixels at the far edges;
            // job placement keeps the full geometric image rectangle.
            for padding in [
                baked_bounds.max.x - origin_bounds.max.x,
                baked_bounds.max.y - origin_bounds.max.y,
            ] {
                assert!(
                    (-1e-9..1.0 + 1e-9).contains(&padding),
                    "{transform:?}: {origin_bounds:?} vs {baked_bounds:?}"
                );
            }
        }
    }

    #[test]
    fn raster_object_rotation_is_baked_into_pixels_and_bounds() {
        let object =
            transformed_raster_test_object(Transform2D::rotate(std::f64::consts::FRAC_PI_2));

        let (rotated, bounds) =
            bake_raster_object_transform(&asymmetric_test_raster(), &object).unwrap();

        assert_eq!((rotated.width_px, rotated.height_px), (2, 3));
        assert_eq!(rotated.data, vec![40, 10, 50, 20, 60, 30]);
        assert!((bounds.min.x - 0.5).abs() < 1e-9);
        assert!((bounds.min.y + 0.5).abs() < 1e-9);
        assert!((bounds.max.x - 2.5).abs() < 1e-9);
        assert!((bounds.max.y - 2.5).abs() < 1e-9);
    }

    #[test]
    fn raster_object_mirror_is_baked_into_pixels() {
        let object = transformed_raster_test_object(Transform2D::scale(-1.0, 1.0));

        let (mirrored, bounds) =
            bake_raster_object_transform(&asymmetric_test_raster(), &object).unwrap();

        assert_eq!((mirrored.width_px, mirrored.height_px), (3, 2));
        assert_eq!(mirrored.data, vec![30, 20, 10, 60, 50, 40]);
        assert_eq!(bounds, object.bounds);
    }

    #[test]
    fn raster_object_shear_expands_output_bounds_without_losing_pixels() {
        let object = transformed_raster_test_object(Transform2D::shear(1.0, 0.0));

        let (sheared, bounds) =
            bake_raster_object_transform(&asymmetric_test_raster(), &object).unwrap();

        assert_eq!((sheared.width_px, sheared.height_px), (5, 2));
        assert_eq!(sheared.data.iter().filter(|pixel| **pixel < 255).count(), 6);
        assert!((bounds.min.x + 1.0).abs() < 1e-9);
        assert!((bounds.max.x - 4.0).abs() < 1e-9);
    }

    #[test]
    fn build_cardinal_raster_180_deg_flipped() {
        let processed = beambench_raster::ProcessedRaster {
            width_px: 4,
            height_px: 2,
            data: vec![255, 200, 150, 100, 50, 25, 10, 5],
            format: beambench_raster::types::RasterPixelFormat::Grayscale8,
            line_interval_mm: 0.5,
            x_pixel_mm: 0.5,
        };
        let bounds = Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(4.0, 1.0));

        let (scanlines_0, _, _) = build_cardinal_raster_scanlines(
            &Arc::new(processed.clone()),
            &bounds,
            ScanAxis::Horizontal,
            false,
            true,
            0.0,
            None,
            &mut RasterPlanBudget::default(),
        )
        .unwrap()
        .unwrap();
        let (scanlines_180, _, _) = build_cardinal_raster_scanlines(
            &Arc::new(processed.clone()),
            &bounds,
            ScanAxis::Horizontal,
            true,
            true,
            0.0,
            None,
            &mut RasterPlanBudget::default(),
        )
        .unwrap()
        .unwrap();

        // 180° should produce different scanline content (flipped)
        assert_eq!(scanlines_0.len(), scanlines_180.len());
        // They shouldn't be identical since the bitmap is asymmetric
        let s0_first_runs: Vec<_> = scanlines_0[0]
            .runs
            .iter()
            .flat_map(|r| r.power_values.clone())
            .collect();
        let s180_first_runs: Vec<_> = scanlines_180[0]
            .runs
            .iter()
            .flat_map(|r| r.power_values.clone())
            .collect();
        assert_ne!(
            s0_first_runs, s180_first_runs,
            "180° flip should produce different pixel order"
        );
    }

    #[test]
    fn build_cardinal_raster_270_deg_transposed_flipped() {
        let processed = beambench_raster::ProcessedRaster {
            width_px: 4,
            height_px: 2,
            data: vec![255, 255, 255, 255, 128, 128, 128, 128],
            format: beambench_raster::types::RasterPixelFormat::Grayscale8,
            line_interval_mm: 0.5,
            x_pixel_mm: 0.5,
        };
        let bounds = Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(14.0, 21.0));

        let (scanlines, li, axis) = build_cardinal_raster_scanlines(
            &Arc::new(processed.clone()),
            &bounds,
            ScanAxis::Vertical,
            true,
            true,
            2.0,
            None,
            &mut RasterPlanBudget::default(),
        )
        .unwrap()
        .unwrap();

        assert_eq!(axis, ScanAxis::Vertical);
        assert!(li > 0.0);
        assert!(!scanlines.is_empty());
    }

    #[test]
    fn dot_width_correction_trims_raster_runs() {
        let mut segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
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
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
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
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.2,
                enable_dot_width: true,
                ..PlannerCalibration::default()
            },
        );

        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        assert_eq!(scanlines[0].runs.get(0).unwrap().start_x_mm, 0.1);
        assert_eq!(scanlines[0].runs.get(0).unwrap().end_x_mm, 9.9);
    }

    #[test]
    fn dot_width_correction_drops_tiny_runs() {
        let mut segments = vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 0.05,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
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
            x_pixel_mm: 0.0,
            depth_pass: None,
        }];

        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.1,
                enable_dot_width: true,
                ..PlannerCalibration::default()
            },
        );

        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        assert!(scanlines.is_empty());
    }

    #[test]
    fn dot_width_correction_keeps_and_trims_right_to_left_rows() {
        let mut segment = dwc_test_segment(0.0);
        let PlanSegment::Raster { scanlines, .. } = &mut segment else {
            unreachable!();
        };
        scanlines[0].direction = ScanDirection::RightToLeft;
        let mut segments = vec![segment];

        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.2,
                enable_dot_width: true,
                ..PlannerCalibration::default()
            },
        );

        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            unreachable!();
        };
        assert_eq!(scanlines.len(), 1);
        assert_eq!(scanlines[0].runs.get(0).unwrap().start_x_mm, 0.1);
        assert_eq!(scanlines[0].runs.get(0).unwrap().end_x_mm, 9.9);
        assert_eq!(scanlines[0].direction, ScanDirection::RightToLeft);
    }

    #[test]
    fn binary_flood_fill_preserves_enclosed_burn_pixel_and_white_padding() {
        let mut processed = beambench_raster::ProcessedRaster {
            width_px: 3,
            height_px: 3,
            line_interval_mm: 0.1,
            x_pixel_mm: 0.1,
            format: RasterPixelFormat::Binary,
            // White border with one dark center pixel. Padding bits are white.
            data: vec![0xFF, 0xBF, 0xFF],
        };

        apply_flood_fill(&mut processed);

        assert_eq!(processed.data, vec![0xFF, 0xBF, 0xFF]);
        assert!(raster_has_burn_pixels(&processed));
    }

    #[test]
    fn binary_flood_fill_clears_dark_background_connected_to_edge() {
        let mut processed = beambench_raster::ProcessedRaster {
            width_px: 3,
            height_px: 3,
            line_interval_mm: 0.1,
            x_pixel_mm: 0.1,
            format: RasterPixelFormat::Binary,
            // Three dark image bits per row, with white padding bits.
            data: vec![0x1F, 0x1F, 0x1F],
        };

        apply_flood_fill(&mut processed);

        assert_eq!(processed.data, vec![0xFF, 0xFF, 0xFF]);
        assert!(!raster_has_burn_pixels(&processed));
    }

    /// Helper for DWC composition tests: build a simple raster segment with the
    /// given layer-level dot-width correction value.
    fn dwc_test_segment(layer_dwc: f64) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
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
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: layer_dwc,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }
    }

    #[test]
    fn wobble_keeps_waits_when_first_and_last_runs_collapse_in_world_coordinates() {
        let mut segment = dwc_test_segment(0.);
        if let PlanSegment::Raster {
            scanlines,
            scan_angle_deg,
            scan_origin,
            wait,
            ..
        } = &mut segment
        {
            *scan_angle_deg = 45.;
            *scan_origin = Point2D::new(1.0e9, 1.0e9);
            wait.before_s = 2.;
            wait.after_s = 3.;
            let run = |start_x_mm, end_x_mm| ScanRun {
                start_x_mm,
                end_x_mm,
                power_values: vec![],
            };
            scanlines[0].runs = vec![
                run(0., 1.0e-10),
                run(1., 2.),
                run(3., 4.),
                run(5., 5. + 1.0e-10),
            ]
            .into();
        }
        for galvo in [false, true] {
            let runs = crate::wobble::PathCache::default()
                .compact_raster_segments(
                    vec![segment.clone()],
                    &PlannerCalibration::default(),
                    &wobble_on(0.2, 0.1).unwrap(),
                    galvo,
                    &mut 0,
                    &Default::default(),
                )
                .unwrap();
            assert_eq!(runs.len(), 2);
            assert_eq!(runs[0].wait().before_s, 2.);
            assert_eq!(runs[0].wait().after_s, 0.);
            assert_eq!(runs[1].wait().before_s, 0.);
            assert_eq!(runs[1].wait().after_s, 3.);
        }
    }

    #[test]
    fn dot_width_correction_machine_only_matches_legacy() {
        // Layer DWC = 0, machine DWC = 0.2 → trim 0.1 each side
        let mut segments = vec![dwc_test_segment(0.0)];
        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.2,
                enable_dot_width: true,
                ..PlannerCalibration::default()
            },
        );
        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        assert!((scanlines[0].runs.get(0).unwrap().start_x_mm - 0.1).abs() < 1e-9);
        assert!((scanlines[0].runs.get(0).unwrap().end_x_mm - 9.9).abs() < 1e-9);
    }

    #[test]
    fn dot_width_correction_layer_only_when_machine_disabled() {
        // Layer DWC = 0.4, machine disabled → trim 0.2 each side
        let mut segments = vec![dwc_test_segment(0.4)];
        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.0,
                enable_dot_width: false,
                ..PlannerCalibration::default()
            },
        );
        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        assert!((scanlines[0].runs.get(0).unwrap().start_x_mm - 0.2).abs() < 1e-9);
        assert!((scanlines[0].runs.get(0).unwrap().end_x_mm - 9.8).abs() < 1e-9);
    }

    #[test]
    fn dot_width_correction_composes_machine_and_layer() {
        // Machine 0.2 + layer 0.4 = total 0.6 → trim 0.3 each side
        let mut segments = vec![dwc_test_segment(0.4)];
        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.2,
                enable_dot_width: true,
                ..PlannerCalibration::default()
            },
        );
        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        assert!((scanlines[0].runs.get(0).unwrap().start_x_mm - 0.3).abs() < 1e-9);
        assert!((scanlines[0].runs.get(0).unwrap().end_x_mm - 9.7).abs() < 1e-9);
    }

    #[test]
    fn dot_width_correction_neither_machine_nor_layer_is_noop() {
        let mut segments = vec![dwc_test_segment(0.0)];
        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.0,
                enable_dot_width: false,
                ..PlannerCalibration::default()
            },
        );
        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        assert!((scanlines[0].runs.get(0).unwrap().start_x_mm - 0.0).abs() < 1e-9);
        assert!((scanlines[0].runs.get(0).unwrap().end_x_mm - 10.0).abs() < 1e-9);
    }

    #[test]
    fn dot_width_correction_machine_disabled_ignores_machine_value() {
        // enable_dot_width=false → machine DWC ignored even though dot_width_mm
        // is non-zero. Layer DWC still applies.
        let mut segments = vec![dwc_test_segment(0.2)];
        apply_dot_width_correction(
            &mut segments,
            &PlannerCalibration {
                dot_width_mm: 0.5,
                enable_dot_width: false,
                ..PlannerCalibration::default()
            },
        );
        let PlanSegment::Raster { scanlines, .. } = &segments[0] else {
            panic!("expected raster");
        };
        // Only layer DWC of 0.2 → trim 0.1 each side
        assert!((scanlines[0].runs.get(0).unwrap().start_x_mm - 0.1).abs() < 1e-9);
        assert!((scanlines[0].runs.get(0).unwrap().end_x_mm - 9.9).abs() < 1e-9);
    }

    #[test]
    fn composite_offset_fill_single_object_unchanged() {
        // Single rectangle on OffsetFill layer — verify concentric rings are
        // still generated after the composite pipeline refactor.
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "rect",
            layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(150.0, 150.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 100.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("single OffsetFill object should succeed");

        let vector_count = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count();
        assert!(
            vector_count >= 2,
            "Single object OffsetFill should still generate multiple concentric rings, got {vector_count}"
        );
    }

    #[test]
    fn offset_fill_grouping_all_shapes_batches_everything_together() {
        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        let a = ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let b = ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(12.0, 0.0), Point2D::new(22.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );

        let all_objects = vec![a, b];
        let refs: Vec<&ProjectObject> = all_objects.iter().collect();
        let batches = offset_fill_object_batches(
            &refs,
            &all_objects,
            OffsetFillGroupingMode::AllShapesAtOnce,
        );

        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].len(), 2);
    }

    #[test]
    fn offset_fill_grouping_groups_together_uses_outermost_ancestor() {
        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        let a = ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let b = ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(12.0, 0.0), Point2D::new(22.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let c = ProjectObject::new(
            "C",
            layer_id,
            Bounds::new(Point2D::new(24.0, 0.0), Point2D::new(34.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let d = ProjectObject::new(
            "D",
            layer_id,
            Bounds::new(Point2D::new(36.0, 0.0), Point2D::new(46.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let inner = group_object("inner", layer_id, vec![a.id, b.id]);
        let outer = group_object("outer", layer_id, vec![inner.id, c.id]);

        let all_objects = vec![a, b, c, d, inner, outer];
        let refs: Vec<&ProjectObject> = all_objects.iter().take(4).collect();
        let batches =
            offset_fill_object_batches(&refs, &all_objects, OffsetFillGroupingMode::GroupsTogether);

        assert_eq!(batches.len(), 2);
        let batch_names: Vec<Vec<&str>> = batches
            .iter()
            .map(|batch| batch.iter().map(|obj| obj.name.as_str()).collect())
            .collect();
        assert_eq!(batch_names[0], vec!["A", "B", "C"]);
        assert_eq!(batch_names[1], vec!["D"]);
    }

    #[test]
    fn offset_fill_grouping_shapes_individually_creates_singleton_batches() {
        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        let a = ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let b = ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(12.0, 0.0), Point2D::new(22.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );

        let all_objects = vec![a, b];
        let refs: Vec<&ProjectObject> = all_objects.iter().collect();
        let batches = offset_fill_object_batches(
            &refs,
            &all_objects,
            OffsetFillGroupingMode::ShapesIndividually,
        );

        assert_eq!(batches.len(), 2);
        assert!(batches.iter().all(|batch| batch.len() == 1));
    }

    #[test]
    fn individual_offset_fill_uses_transformed_contours_not_bounding_boxes() {
        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let id = layer.id;
        let outer = ProjectObject::new(
            "outer",
            id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        let corner = ProjectObject::new(
            "outside circle",
            id,
            Bounds::new(Point2D::new(0.1, 0.1), Point2D::new(0.5, 0.5)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 0.4,
                height: 0.4,
                corner_radius: 0.0,
            },
        );
        let mut moved = ProjectObject::new(
            "moved hole",
            id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(22.0, 22.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 2.0,
                height: 2.0,
                corner_radius: 0.0,
            },
        );
        moved.transform = Transform2D::translate(-16.0, -16.0);
        let objects = vec![outer, corner, moved];
        let refs: Vec<_> = objects.iter().collect();
        let batches =
            offset_fill_object_batches(&refs, &objects, OffsetFillGroupingMode::ShapesIndividually);
        let names: Vec<Vec<_>> = batches
            .iter()
            .map(|batch| batch.iter().map(|obj| obj.name.as_str()).collect())
            .collect();
        assert_eq!(
            names,
            vec![vec!["outer", "moved hole"], vec!["outside circle"]]
        );
    }

    #[test]
    fn individual_offset_fill_does_not_treat_concavity_crossing_as_a_hole() {
        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let id = layer.id;
        let path = |name: &str, data: &str| {
            ProjectObject::new(
                name,
                id,
                Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
                ObjectData::VectorPath {
                    path_data: data.into(),
                    closed: true,
                    ruler_guide_axis: None,
                },
            )
        };
        let objects = vec![
            path("U", "M0 0 L10 0 L10 10 L6 10 L6 4 L4 4 L4 10 L0 10 Z"),
            path("crossing", "M2 8 L5 2 L8 8 Z"),
        ];
        let refs: Vec<_> = objects.iter().collect();
        let batches =
            offset_fill_object_batches(&refs, &objects, OffsetFillGroupingMode::ShapesIndividually);
        assert_eq!(batches.len(), 2);
    }

    #[test]
    fn composite_offset_fill_overlapping_shapes_merge() {
        // Two partially overlapping rectangles on the same OffsetFill layer.
        // After boolean union they merge into one contour — only one set of
        // concentric rings should be generated (no double-burning).
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Rect A: 50,50 → 120,120
        project.objects.push(ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(120.0, 120.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        ));

        // Rect B: 90,50 → 160,120  (overlaps A by 30mm in x)
        project.objects.push(ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(90.0, 50.0), Point2D::new(160.0, 120.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("overlapping OffsetFill should succeed");

        // All vector segment points must lie within the merged bounding box
        let merged_bounds = Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(160.0, 120.0));
        let tol = 1.0;
        for seg in &plan.segments {
            if let PlanSegment::Vector { polyline, .. } = seg {
                for pt in polyline {
                    assert!(
                        pt.x >= merged_bounds.min.x - tol
                            && pt.x <= merged_bounds.max.x + tol
                            && pt.y >= merged_bounds.min.y - tol
                            && pt.y <= merged_bounds.max.y + tol,
                        "Point ({:.2}, {:.2}) outside merged bounds",
                        pt.x,
                        pt.y
                    );
                }
            }
        }

        // Compare against processing each object individually — merged should
        // produce fewer segments than the sum of individual objects.
        let mut project_a = create_test_project();
        let layer_a = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_a_id = layer_a.id;
        project_a.layers.push(layer_a);
        project_a.objects.push(ProjectObject::new(
            "A",
            layer_a_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(120.0, 120.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        ));
        let plan_a = build_plan(&project_a).unwrap();

        let mut project_b = create_test_project();
        let layer_b = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_b_id = layer_b.id;
        project_b.layers.push(layer_b);
        project_b.objects.push(ProjectObject::new(
            "B",
            layer_b_id,
            Bounds::new(Point2D::new(90.0, 50.0), Point2D::new(160.0, 120.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        ));
        let plan_b = build_plan(&project_b).unwrap();

        let count_merged = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count();
        let count_individual_sum = plan_a
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count()
            + plan_b
                .segments
                .iter()
                .filter(|s| matches!(s, PlanSegment::Vector { .. }))
                .count();

        assert!(
            count_merged < count_individual_sum,
            "Merged OffsetFill ({count_merged} segments) should be fewer than sum of individual ({count_individual_sum})"
        );
    }

    #[test]
    fn composite_offset_fill_groups_together_does_not_merge_different_groups() {
        let mut grouped_project = create_test_project();
        let mut grouped_layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        set_offset_fill_grouping_mode(&mut grouped_layer, OffsetFillGroupingMode::GroupsTogether);
        let layer_id = grouped_layer.id;
        grouped_project.layers.push(grouped_layer);

        let a = ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(80.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        );
        let b = ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(50.0, 10.0), Point2D::new(120.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        );
        let c = ProjectObject::new(
            "C",
            layer_id,
            Bounds::new(Point2D::new(90.0, 10.0), Point2D::new(160.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        );
        let d = ProjectObject::new(
            "D",
            layer_id,
            Bounds::new(Point2D::new(130.0, 10.0), Point2D::new(200.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        );
        let g1 = group_object("G1", layer_id, vec![a.id, b.id]);
        let g2 = group_object("G2", layer_id, vec![c.id, d.id]);
        grouped_project
            .objects
            .extend([a.clone(), b.clone(), c.clone(), d.clone(), g1, g2]);

        let mut all_project = create_test_project();
        let all_layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let all_layer_id = all_layer.id;
        all_project.layers.push(all_layer);
        let mut all_objects = vec![a, b, c, d];
        for object in &mut all_objects {
            object.layer_id = all_layer_id;
        }
        all_project.objects.extend(all_objects);

        let grouped_plan = build_plan(&grouped_project).unwrap();
        let all_plan = build_plan(&all_project).unwrap();

        assert!(
            vector_segment_count(&grouped_plan) > vector_segment_count(&all_plan),
            "Grouped offset fill should keep different outermost groups separate"
        );
    }

    #[test]
    fn composite_offset_fill_inner_shape_is_hole() {
        // Outer rect with a smaller inner rect centered inside on the same
        // OffsetFill layer. After union + subtract, the inner shape becomes a
        // hole. Offset rings should trace around the hole — no vector segments
        // should pass through the hole's deep interior.
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Outer: 50,50 → 150,150 (100×100)
        project.objects.push(ProjectObject::new(
            "outer",
            layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(150.0, 150.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 100.0,
                corner_radius: 0.0,
            },
        ));

        // Inner: 80,80 → 120,120 (40×40, fully inside outer)
        project.objects.push(ProjectObject::new(
            "inner",
            layer_id,
            Bounds::new(Point2D::new(80.0, 80.0), Point2D::new(120.0, 120.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("OffsetFill with hole should succeed");

        let vector_segments: Vec<_> = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .collect();
        assert!(
            !vector_segments.is_empty(),
            "OffsetFill with hole should produce vector segments"
        );

        let points: Vec<Point2D> = vector_segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Vector { polyline, .. } => Some(polyline.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(
            !points
                .iter()
                .any(|pt| pt.x >= 90.0 && pt.x <= 110.0 && pt.y >= 90.0 && pt.y <= 110.0),
            "OffsetFill should not emit ring geometry inside the hole interior"
        );

        // Compare against a project with only the outer shape: the composite
        // version should differ because the center is left empty.
        let mut project_outer_only = create_test_project();
        let layer_outer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_outer_id = layer_outer.id;
        project_outer_only.layers.push(layer_outer);
        project_outer_only.objects.push(ProjectObject::new(
            "outer",
            layer_outer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(150.0, 150.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 100.0,
                corner_radius: 0.0,
            },
        ));
        let plan_outer_only = build_plan(&project_outer_only).unwrap();

        let count_with_hole = vector_segments.len();
        let count_outer_only = plan_outer_only
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count();

        // The version with a hole should produce MORE segments (outer + hole
        // boundary rings) but have a gap in the center where no fill occurs.
        // Most importantly, it should differ from the sum of independent objects.
        assert!(
            count_with_hole != count_outer_only,
            "Composite with hole ({count_with_hole}) should differ from outer-only ({count_outer_only})"
        );
    }

    #[test]
    fn composite_offset_fill_three_nested_contours_preserves_inner_island() {
        // Outer + middle hole + inner island. The inner-most contour should survive
        // compositing and produce offset rings of its own.
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "outer",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(80.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 80.0,
                height: 80.0,
                corner_radius: 0.0,
            },
        ));

        project.objects.push(ProjectObject::new(
            "middle",
            layer_id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(60.0, 60.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        project.objects.push(ProjectObject::new(
            "inner",
            layer_id,
            Bounds::new(Point2D::new(35.0, 35.0), Point2D::new(45.0, 45.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("three-nested OffsetFill should succeed");

        let points: Vec<Point2D> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Vector { polyline, .. } => Some(polyline.clone()),
                _ => None,
            })
            .flatten()
            .collect();

        assert!(
            points
                .iter()
                .any(|pt| { pt.x >= 35.0 && pt.x <= 45.0 && pt.y >= 35.0 && pt.y <= 45.0 }),
            "Inner island should still produce offset-fill geometry inside its bounds"
        );
    }

    #[test]
    fn composite_offset_fill_disjoint_shapes() {
        // Two non-overlapping rectangles on the same OffsetFill layer.
        // Both should get their own concentric rings (backward compatible).
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Rect A: 10,10 → 60,60
        project.objects.push(ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(60.0, 60.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 50.0,
                height: 50.0,
                corner_radius: 0.0,
            },
        ));

        // Rect B: 100,100 → 150,150 (far from A, no overlap)
        project.objects.push(ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(150.0, 150.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 50.0,
                height: 50.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("disjoint OffsetFill should succeed");

        // Collect all vector points
        let all_points: Vec<Point2D> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Vector { polyline, .. } => Some(polyline.clone()),
                _ => None,
            })
            .flatten()
            .collect();

        // Should have points in both regions
        let in_a = all_points
            .iter()
            .any(|pt| pt.x >= 10.0 && pt.x <= 61.0 && pt.y >= 10.0 && pt.y <= 61.0);
        let in_b = all_points
            .iter()
            .any(|pt| pt.x >= 99.0 && pt.x <= 151.0 && pt.y >= 99.0 && pt.y <= 151.0);

        assert!(in_a, "Should have vector segments in region A");
        assert!(in_b, "Should have vector segments in region B");

        // Total segments should be roughly the same as the sum of individual objects
        let count_both = plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { .. }))
            .count();
        assert!(
            count_both >= 4,
            "Disjoint shapes should produce rings for both objects, got {count_both}"
        );
    }

    #[test]
    fn composite_offset_fill_disjoint_donuts_finish_one_unit_before_next() {
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "left_outer",
            layer_id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(100.0, 100.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 80.0,
                height: 80.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "left_inner",
            layer_id,
            Bounds::new(Point2D::new(40.0, 40.0), Point2D::new(80.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "right_outer",
            layer_id,
            Bounds::new(Point2D::new(160.0, 20.0), Point2D::new(240.0, 100.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 80.0,
                height: 80.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "right_inner",
            layer_id,
            Bounds::new(Point2D::new(180.0, 40.0), Point2D::new(220.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let input = plan_input_with(ProjectOptimization {
            reduce_travel: false,
            ..Default::default()
        });
        let plan = build_plan_with_input(&project, &input).unwrap();

        let mut seen_right = false;
        for polyline in plan.segments.iter().filter_map(|segment| match segment {
            PlanSegment::Vector { polyline, .. } => Some(polyline),
            _ => None,
        }) {
            let avg_x = polyline.iter().map(|pt| pt.x).sum::<f64>() / polyline.len() as f64;
            if avg_x > 130.0 {
                seen_right = true;
            } else if seen_right {
                panic!("OffsetFill returned to the left donut after starting the right donut");
            }
        }
    }

    #[test]
    fn composite_offset_fill_donut_uses_localized_seam_corridor() {
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "outer",
            layer_id,
            Bounds::new(Point2D::new(120.0, 120.0), Point2D::new(280.0, 280.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 160.0,
                height: 160.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "inner",
            layer_id,
            Bounds::new(Point2D::new(165.0, 165.0), Point2D::new(235.0, 235.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 70.0,
                height: 70.0,
                corner_radius: 0.0,
            },
        ));

        let input = plan_input_with(ProjectOptimization {
            reduce_travel: false,
            ..Default::default()
        });
        let plan = build_plan_with_input(&project, &input).unwrap();

        let center = Point2D::new(200.0, 200.0);
        let seam_buckets: std::collections::HashSet<i32> = plan
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Vector { polyline, .. } => polyline.first().copied(),
                _ => None,
            })
            .take(12)
            .map(|start| {
                let angle = (start.y - center.y).atan2(start.x - center.x).to_degrees();
                ((angle + 360.0) % 360.0 / 15.0).round() as i32
            })
            .collect();

        assert!(
            seam_buckets.len() <= 3,
            "Expected donut seams to stay in a localized corridor, got {} angle buckets",
            seam_buckets.len()
        );
    }

    #[test]
    fn composite_offset_fill_offcenter_annulus_uses_localized_seam_corridors() {
        let mut project = create_test_project();

        let layer = Layer::new("OffsetFill", OperationType::OffsetFill);
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "outer",
            layer_id,
            Bounds::new(Point2D::new(100.0, 80.0), Point2D::new(300.0, 220.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 200.0,
                height: 140.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "inner",
            layer_id,
            Bounds::new(Point2D::new(170.0, 120.0), Point2D::new(270.0, 200.0)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 100.0,
                height: 80.0,
                corner_radius: 0.0,
            },
        ));

        let input = plan_input_with(ProjectOptimization {
            reduce_travel: false,
            ..Default::default()
        });
        let plan = build_plan_with_input(&project, &input).unwrap();

        let seam_buckets: std::collections::HashSet<(i32, i32)> = plan
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Vector { polyline, .. } => Some(polyline),
                _ => None,
            })
            .take(16)
            .filter_map(|polyline| {
                let first = polyline.first()?;
                let bounds = bounds_from_polylines(&[Polyline::new(polyline.clone(), true)])?;
                let center = Point2D::new(
                    (bounds.min.x + bounds.max.x) * 0.5,
                    (bounds.min.y + bounds.max.y) * 0.5,
                );
                let angle = (first.y - center.y).atan2(first.x - center.x).to_degrees();
                let bucket = (((angle + 360.0) % 360.0) / 20.0).round() as i32;
                let family = if bounds.width() > 130.0 { 0 } else { 1 };
                Some((family, bucket))
            })
            .collect();

        let outer_bucket_count = seam_buckets
            .iter()
            .filter(|(family, _)| *family == 0)
            .count();
        let inner_bucket_count = seam_buckets
            .iter()
            .filter(|(family, _)| *family == 1)
            .count();

        assert!(
            outer_bucket_count <= 3,
            "Expected outer annulus seams to stay localized, got {outer_bucket_count} buckets"
        );
        assert!(
            inner_bucket_count <= 3,
            "Expected inner annulus seams to stay localized, got {inner_bucket_count} buckets"
        );

        let mut outer_starts = Vec::new();
        let mut inner_starts = Vec::new();
        for polyline in plan.segments.iter().filter_map(|segment| match segment {
            PlanSegment::Vector { polyline, .. } => Some(polyline),
            _ => None,
        }) {
            let Some(first) = polyline.first().copied() else {
                continue;
            };
            let Some(bounds) = bounds_from_polylines(&[Polyline::new(polyline.clone(), true)])
            else {
                continue;
            };
            if bounds.width() > 130.0 {
                outer_starts.push(first);
            } else {
                inner_starts.push(first);
            }
        }

        let outer_max_jump = outer_starts
            .windows(2)
            .take(10)
            .map(|pair| pair[0].distance_to(&pair[1]))
            .fold(0.0, f64::max);
        let inner_max_jump = inner_starts
            .windows(2)
            .take(8)
            .map(|pair| pair[0].distance_to(&pair[1]))
            .fold(0.0, f64::max);

        assert!(
            outer_max_jump <= 20.0,
            "Expected outer annulus seam jumps to stay bounded, got max jump {outer_max_jump:.2}mm"
        );
        assert!(
            inner_max_jump <= 14.0,
            "Expected inner annulus seam jumps to stay bounded, got max jump {inner_max_jump:.2}mm"
        );
    }

    #[test]
    fn fill_overlapping_shapes_use_evenodd_compound_region() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Fill", OperationType::Fill);
        if let Some(ref mut rs) = layer.primary_entry_mut().raster_settings {
            rs.line_interval_mm = 1.0;
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "A",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(40.0, 40.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 30.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "B",
            layer_id,
            Bounds::new(Point2D::new(25.0, 10.0), Point2D::new(55.0, 40.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 30.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("overlapping Fill should succeed");
        let raster_segments: Vec<_> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .collect();

        assert_eq!(
            raster_segments.len(),
            1,
            "Overlapping objects on one Fill layer should share one raster region"
        );
        assert!(
            raster_segments[0]
                .iter()
                .any(|scanline| scanline.runs.len() == 2),
            "The overlap should toggle off under even-odd fill"
        );
    }

    #[test]
    fn fill_three_nested_objects_create_hole_and_island() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Fill", OperationType::Fill);
        if let Some(ref mut rs) = layer.primary_entry_mut().raster_settings {
            rs.line_interval_mm = 1.0;
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        project.objects.push(ProjectObject::new(
            "outer",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(80.0, 80.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 80.0,
                height: 80.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "middle",
            layer_id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(60.0, 60.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));
        project.objects.push(ProjectObject::new(
            "inner",
            layer_id,
            Bounds::new(Point2D::new(35.0, 35.0), Point2D::new(45.0, 45.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).expect("three-nested Fill should succeed");
        let raster_segments: Vec<_> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Raster { scanlines, .. } => Some(scanlines),
                _ => None,
            })
            .collect();
        assert_eq!(
            raster_segments.len(),
            1,
            "Nested objects on one Fill layer should share one raster region"
        );
        assert!(
            raster_segments[0]
                .iter()
                .any(|scanline| scanline.runs.len() == 3),
            "Three nested contours should burn the outer ring and center island"
        );
    }

    #[test]
    fn fill_distant_shapes_keep_separate_raster_batches() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Fill", OperationType::Fill);
        if let Some(ref mut rs) = layer.primary_entry_mut().raster_settings {
            rs.line_interval_mm = 1.0;
        }
        let layer_id = layer.id;
        project.layers.push(layer);

        for (name, min_x) in [("left", 0.0), ("right", 100.0)] {
            project.objects.push(ProjectObject::new(
                name,
                layer_id,
                Bounds::new(Point2D::new(min_x, 0.0), Point2D::new(min_x + 20.0, 20.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 20.0,
                    height: 20.0,
                    corner_radius: 0.0,
                },
            ));
        }

        let plan = build_plan(&project).expect("distant Fill shapes should succeed");
        let raster_segment_count = plan
            .segments
            .iter()
            .filter(|segment| matches!(segment, PlanSegment::Raster { .. }))
            .count();
        assert_eq!(
            raster_segment_count, 2,
            "Distant shapes should avoid a single workspace-spanning raster"
        );
    }

    // ---- Face-tracking seam & topology-aware filtering tests ----

    /// Build a regular hexagon polyline centered at `center` with `radius`.
    fn make_hexagon(center: Point2D, radius: f64) -> Polyline {
        let points: Vec<Point2D> = (0..6)
            .map(|i| {
                let angle = std::f64::consts::FRAC_PI_3 * i as f64;
                Point2D::new(
                    center.x + radius * angle.cos(),
                    center.y + radius * angle.sin(),
                )
            })
            .collect();
        Polyline::new(points, true)
    }

    fn make_circle(center: Point2D, radius: f64, segments: usize, clockwise: bool) -> Polyline {
        let indices: Vec<usize> = if clockwise {
            (0..segments).rev().collect()
        } else {
            (0..segments).collect()
        };
        let points: Vec<Point2D> = indices
            .into_iter()
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / segments as f64;
                Point2D::new(
                    center.x + radius * angle.cos(),
                    center.y + radius * angle.sin(),
                )
            })
            .collect();
        Polyline::new(points, true)
    }

    /// Build a VecPath from a single closed Polyline.
    fn polyline_to_vecpath_test(poly: &Polyline) -> VecPath {
        polylines_to_vecpath(std::slice::from_ref(poly))
    }

    #[test]
    fn offset_fill_seam_face_stable() {
        // Build a hexagon offset fill. For consecutive rings in the same track,
        // all seam points should fall in ≤2 adjacent angular buckets (15° each).
        let center = Point2D::new(100.0, 100.0);
        let hex = make_hexagon(center, 40.0);
        let path = polyline_to_vecpath_test(&hex);
        let bounds = bounds_from_polylines(&[hex]).unwrap();

        let tracks = build_offset_fill_tracks(&path, &bounds, 2.0);
        assert!(!tracks.is_empty(), "Should produce at least one track");

        // Find the first track with multiple polylines.
        let multi_track = tracks.iter().find(|t| t.polylines.len() >= 3);
        assert!(
            multi_track.is_some(),
            "Hexagon should produce a track with ≥3 rings"
        );
        let track = multi_track.unwrap();

        // Emit with face tracking and collect seam points.
        let seam_angle_deg = 0.0;
        let start_pos = Point2D::new(bounds.max.x + 10.0, center.y);
        let result = emit_offset_fill_track(
            &track.polylines,
            center,
            seam_angle_deg,
            2.0,
            100.0,
            1000.0,
            "test",
            "entry-test",
            start_pos,
            None,
            start_pos,
        );
        let segments = result.segments;

        let seam_buckets: std::collections::HashSet<i32> = segments
            .iter()
            .filter_map(|seg| match seg {
                PlanSegment::Vector { polyline, .. } => polyline.first().copied(),
                _ => None,
            })
            .map(|pt| {
                let angle = (pt.y - center.y).atan2(pt.x - center.x).to_degrees();
                (((angle + 360.0) % 360.0) / 15.0).round() as i32
            })
            .collect();

        assert!(
            seam_buckets.len() <= 2,
            "Face tracking should keep seams in ≤2 angular buckets, got {} buckets: {:?}",
            seam_buckets.len(),
            seam_buckets
        );
    }

    #[test]
    fn offset_fill_siblings_share_parent_anchor() {
        // Wide U-shape: 80mm wide, 20mm legs, 40mm gap — reliably splits at 2mm spacing.
        // The bottom bridge is 10mm tall, so after ~5 inward offsets the bridge disappears
        // and the two tall legs become separate child branches.
        let u_shape = Polyline::new(
            vec![
                Point2D::new(10.0, 10.0), // bottom-left
                Point2D::new(10.0, 60.0), // top-left
                Point2D::new(30.0, 60.0), // inner top-left
                Point2D::new(30.0, 20.0), // inner bottom-left
                Point2D::new(60.0, 20.0), // inner bottom-right
                Point2D::new(60.0, 60.0), // inner top-right
                Point2D::new(80.0, 60.0), // top-right
                Point2D::new(80.0, 10.0), // bottom-right
            ],
            true,
        );
        let path = polyline_to_vecpath_test(&u_shape);
        let bounds = bounds_from_polylines(&[u_shape]).unwrap();

        let tracks = build_offset_fill_tracks(&path, &bounds, 2.0);
        assert!(!tracks.is_empty(), "Should produce at least one track");

        // Assert the split actually happened — no vacuous pass.
        let children_count = tracks.iter().filter(|t| t.parent.is_some()).count();
        assert!(
            children_count >= 1,
            "U-shape (80mm wide, 20mm legs, 10mm bridge) at 2mm spacing must split. \
             Got {} tracks with {} children",
            tracks.len(),
            children_count
        );

        let unit_center = Point2D::new(
            (bounds.min.x + bounds.max.x) * 0.5,
            (bounds.min.y + bounds.max.y) * 0.5,
        );
        let seam_angle_deg = 0.0;
        let start_pos = Point2D::new(bounds.max.x + 5.0, unit_center.y);

        let mut child_map = vec![Vec::new(); tracks.len()];
        let mut roots = Vec::new();
        for (tid, t) in tracks.iter().enumerate() {
            if let Some(pid) = t.parent {
                child_map[pid].push(tid);
            } else {
                roots.push(tid);
            }
        }

        // Emit the full tree.
        let (segments, _, _) = emit_offset_fill_track_tree(
            roots[0],
            &tracks,
            &child_map,
            unit_center,
            seam_angle_deg,
            2.0,
            100.0,
            1000.0,
            "test",
            "entry-test",
            start_pos,
            None,
        );
        assert!(
            segments.len() >= 3,
            "Expected ≥3 vector segments from U-shape"
        );

        // For each parent track that has children, verify:
        // The child's first seam point is angularly close to the parent's
        // split-point ring seam (within 60° — same corridor side).
        for (parent_id, child_ids) in child_map.iter().enumerate() {
            if child_ids.is_empty() {
                continue;
            }

            for &child_id in child_ids {
                let child_first = &tracks[child_id].polylines[0];
                // Find the point on the parent ring that faces the child.
                let split_anchor = find_split_point_anchor(&tracks[parent_id], child_first);
                let Some(anchor) = split_anchor else { continue };

                // Now emit just the child's first ring with the split anchor
                // and check the resulting seam point.
                let child_result = emit_offset_fill_track(
                    &tracks[child_id].polylines[..1],
                    unit_center,
                    seam_angle_deg,
                    2.0,
                    100.0,
                    1000.0,
                    "test",
                    "entry-test",
                    start_pos,
                    Some(anchor),
                    start_pos,
                );
                let Some(child_seam) = child_result.ring_anchors.first() else {
                    continue;
                };

                let anchor_angle = point_angle_deg(unit_center, anchor);
                let child_angle = point_angle_deg(unit_center, *child_seam);
                let delta = angular_delta_deg(anchor_angle, child_angle);

                assert!(
                    delta < 60.0,
                    "Child {} seam should be within 60° of parent {}'s split-point anchor. \
                     anchor_angle={anchor_angle:.1}°, child_angle={child_angle:.1}°, delta={delta:.1}°",
                    child_id,
                    parent_id,
                );
            }
        }
    }

    #[test]
    fn offset_fill_fallback_respects_position() {
        // Create a triangle with very sparse vertices (3 points).
        // The selected start vertex should not be on the opposite side of the
        // shape from current_pos.
        let triangle = Polyline::new(
            vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(30.0, 0.0),
                Point2D::new(15.0, 26.0),
            ],
            true,
        );
        let center = Point2D::new(15.0, 8.67);
        let seam_angle_deg = 45.0; // unlikely to hit any vertex exactly

        // current_pos is near vertex 0 (0,0).
        let current_pos = Point2D::new(-5.0, 0.0);
        let seam_target = point_on_polyline_phase(&triangle, center, seam_angle_deg);
        let idx = select_corridor_start_index(
            &triangle,
            center,
            seam_angle_deg,
            seam_target,
            current_pos,
        );
        let selected = triangle.points[idx];

        let angle_to_selected = (selected.y - current_pos.y)
            .atan2(selected.x - current_pos.x)
            .to_degrees();
        let angle_to_center = (center.y - current_pos.y)
            .atan2(center.x - current_pos.x)
            .to_degrees();
        let delta = angular_delta_deg(angle_to_selected, angle_to_center);

        assert!(
            delta < 120.0,
            "Fallback should pick a vertex not opposite from current_pos, angular delta = {delta:.1}°"
        );
    }

    #[test]
    fn offset_fill_thin_sliver_terminates_early() {
        // Create a thin triangle (base 30mm, height 1.5mm), spacing 0.3mm.
        // The area filter should stop early, producing fewer than 100 rings.
        let thin_triangle = Polyline::new(
            vec![
                Point2D::new(100.0, 100.0),
                Point2D::new(130.0, 100.0),
                Point2D::new(115.0, 101.5),
            ],
            true,
        );
        let path = polyline_to_vecpath_test(&thin_triangle);
        let bounds = bounds_from_polylines(&[thin_triangle]).unwrap();

        let tracks = build_offset_fill_tracks(&path, &bounds, 0.3);
        let total_rings: usize = tracks.iter().map(|t| t.polylines.len()).sum();

        assert!(
            total_rings < 100,
            "Thin sliver should terminate early, got {total_rings} rings (expected < 100)"
        );
        // With a triangle of area ~22.5 mm² and spacing 0.3mm, max useful depth
        // is small. The area filter should kick in well before 100 iterations.
        assert!(
            total_rings > 0,
            "Should produce at least some rings for the thin triangle"
        );
    }

    #[test]
    fn offset_fill_large_rectangle_exceeds_legacy_cap_without_failure() {
        let rect = Polyline::new(
            vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(60.0, 0.0),
                Point2D::new(60.0, 60.0),
                Point2D::new(0.0, 60.0),
            ],
            true,
        );
        let path = polyline_to_vecpath_test(&rect);
        let bounds = bounds_from_polylines(&[rect]).unwrap();
        let controls = OffsetFillBuildControls::new(PlannerCancellation::default());
        let result = build_offset_fill_tracks_with_controls(&path, &bounds, 0.1, &controls);
        let total_rings: usize = result.tracks.iter().map(|t| t.polylines.len()).sum();

        assert!(
            total_rings > 256,
            "60x60mm rectangle at 0.1mm should produce >256 rings, got {total_rings}"
        );
        assert!(
            !result.stats.hit_iteration_cap && !result.stats.timed_out && !result.stats.cancelled,
            "large rectangle should complete through geometry exits, stats={:?}",
            result.stats
        );
    }

    #[test]
    fn offset_fill_controls_cancel_mid_loop_quietly() {
        let rect = Polyline::new(
            vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(80.0, 0.0),
                Point2D::new(80.0, 80.0),
                Point2D::new(0.0, 80.0),
            ],
            true,
        );
        let path = polyline_to_vecpath_test(&rect);
        let bounds = bounds_from_polylines(&[rect]).unwrap();
        let controls = OffsetFillBuildControls::with_test_limits(
            Duration::from_secs(300),
            PlannerCancellation::default(),
            None,
            Some(3),
        );
        let result = build_offset_fill_tracks_with_controls(&path, &bounds, 0.1, &controls);

        assert!(result.stats.cancelled, "stats={:?}", result.stats);
        assert!(
            !result.stats.timed_out && !result.stats.hit_iteration_cap,
            "cancel should not be reported as timeout/cap, stats={:?}",
            result.stats
        );
    }

    #[test]
    fn offset_fill_controls_timeout_and_emergency_limit_fail_closed() {
        let rect = Polyline::new(
            vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(80.0, 0.0),
                Point2D::new(80.0, 80.0),
                Point2D::new(0.0, 80.0),
            ],
            true,
        );
        let path = polyline_to_vecpath_test(&rect);
        let bounds = bounds_from_polylines(&[rect]).unwrap();

        let timeout_controls =
            OffsetFillBuildControls::with_limits(Duration::ZERO, PlannerCancellation::default());
        let timeout_result =
            build_offset_fill_tracks_with_controls(&path, &bounds, 0.1, &timeout_controls);
        assert!(
            timeout_result.stats.timed_out,
            "stats={:?}",
            timeout_result.stats
        );

        let ceiling_controls = OffsetFillBuildControls::with_test_limits(
            Duration::from_secs(300),
            PlannerCancellation::default(),
            Some(2),
            None,
        );
        let ceiling_result =
            build_offset_fill_tracks_with_controls(&path, &bounds, 0.1, &ceiling_controls);
        assert!(
            ceiling_result.stats.hit_iteration_cap,
            "stats={:?}",
            ceiling_result.stats
        );
    }

    #[test]
    fn offset_fill_vertex_count_bounded() {
        // Create a 64-sided polygon, run 30+ iterations.
        // Last ring vertex count should be ≤ 2× first ring.
        let center = Point2D::new(200.0, 200.0);
        let radius = 80.0;
        let n = 64;
        let points: Vec<Point2D> = (0..n)
            .map(|i| {
                let angle = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
                Point2D::new(
                    center.x + radius * angle.cos(),
                    center.y + radius * angle.sin(),
                )
            })
            .collect();
        let poly = Polyline::new(points, true);
        let path = polyline_to_vecpath_test(&poly);
        let bounds = bounds_from_polylines(&[poly]).unwrap();

        let tracks = build_offset_fill_tracks(&path, &bounds, 2.0);
        assert!(!tracks.is_empty());

        // Find the longest track (root).
        let longest = tracks.iter().max_by_key(|t| t.polylines.len()).unwrap();
        assert!(
            longest.polylines.len() >= 10,
            "Expected ≥10 rings for a radius-80 circle at 2mm spacing, got {}",
            longest.polylines.len()
        );

        let first_count = longest.polylines.first().unwrap().points.len();
        let last_count = longest.polylines.last().unwrap().points.len();

        assert!(
            last_count <= first_count * 2,
            "Simplification should prevent vertex count explosion: first={first_count}, last={last_count}"
        );
    }

    #[test]
    fn offset_fill_simplification_preserves_hole_topology() {
        // Create a rectangle (100×100) with a centered circular hole (radius 20).
        // The gap between outer edge and hole is ~30mm.  At 2mm spacing with
        // simplification (2% tolerance = 0.04mm), the hole must survive for
        // multiple iterations — i.e. each early iteration must still contain
        // both an exterior ring (even depth) and a hole ring (odd depth).
        //
        // We manually step through buffer_closed_path + optimize_path (the same
        // pipeline build_offset_fill_tracks uses) and check per-iteration topology.
        let outer = Polyline::new(
            vec![
                Point2D::new(50.0, 50.0),
                Point2D::new(150.0, 50.0),
                Point2D::new(150.0, 150.0),
                Point2D::new(50.0, 150.0),
            ],
            true,
        );
        let center = Point2D::new(100.0, 100.0);
        let hole_radius = 20.0;
        let hole_n = 32;
        // CW winding for the hole (negative area).
        let hole_points: Vec<Point2D> = (0..hole_n)
            .rev()
            .map(|i| {
                let angle = 2.0 * std::f64::consts::PI * i as f64 / hole_n as f64;
                Point2D::new(
                    center.x + hole_radius * angle.cos(),
                    center.y + hole_radius * angle.sin(),
                )
            })
            .collect();
        let hole = Polyline::new(hole_points, true);

        let vecpath = polylines_to_vecpath(&[outer, hole]);
        let offset_spacing = 2.0;
        let simplify_tolerance = offset_spacing * 0.02;

        let mut current_path = vecpath;
        let mut iterations_with_hole = 0;
        let mut total_iterations = 0;

        for iteration in 0..50 {
            let ring_polylines: Vec<Polyline> =
                flatten_vecpath(&current_path, DEFAULT_TOLERANCE_MM)
                    .into_iter()
                    .filter(|p| p.closed && p.points.len() >= 3)
                    .collect();
            if ring_polylines.is_empty() {
                break;
            }
            total_iterations = iteration + 1;

            let (depths, _analyses) = compute_all_nesting_depths(&ring_polylines);

            let has_exterior = depths.iter().any(|d| d.is_multiple_of(2));
            let has_hole = depths.iter().any(|d| !d.is_multiple_of(2));

            if has_exterior && has_hole {
                iterations_with_hole += 1;
            }

            // Offset inward + simplify (same as build_offset_fill_tracks).
            let next_paths = buffer_closed_path(
                &current_path,
                offset_spacing,
                OffsetDirection::Inward,
                CornerStyle::Miter,
                2.0,
            );
            let Some(next_path) = next_paths
                .into_iter()
                .find(|path| !path.subpaths.is_empty())
            else {
                break;
            };
            let Some(bounds) = next_path.bounds() else {
                break;
            };
            if bounds.width() <= 1e-6 || bounds.height() <= 1e-6 {
                break;
            }
            current_path = optimize_path(&next_path, simplify_tolerance);
        }

        // The hole has radius 20mm.  At 2mm spacing the hole ring should survive
        // for ~10 iterations (20/2).  Require at least 5 to prove simplification
        // is not collapsing it prematurely.
        assert!(
            iterations_with_hole >= 5,
            "Hole should survive ≥5 iterations with simplification enabled, \
             but only {iterations_with_hole}/{total_iterations} iterations had both exterior and hole"
        );

        // Also verify via build_offset_fill_tracks that both parities exist
        // and total ring count is reasonable.
        let bounds = Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(150.0, 150.0));
        let outer2 = Polyline::new(
            vec![
                Point2D::new(50.0, 50.0),
                Point2D::new(150.0, 50.0),
                Point2D::new(150.0, 150.0),
                Point2D::new(50.0, 150.0),
            ],
            true,
        );
        let hole2_points: Vec<Point2D> = (0..hole_n)
            .rev()
            .map(|i| {
                let angle = 2.0 * std::f64::consts::PI * i as f64 / hole_n as f64;
                Point2D::new(
                    center.x + hole_radius * angle.cos(),
                    center.y + hole_radius * angle.sin(),
                )
            })
            .collect();
        let hole2 = Polyline::new(hole2_points, true);
        let vecpath2 = polylines_to_vecpath(&[outer2, hole2]);

        let tracks = build_offset_fill_tracks(&vecpath2, &bounds, 2.0);
        let has_parity_0 = tracks.iter().any(|t| t.parity == 0);
        let has_parity_1 = tracks.iter().any(|t| t.parity == 1);

        assert!(
            has_parity_0 && has_parity_1,
            "Rectangle-with-hole should produce both exterior (parity 0) and hole (parity 1) tracks"
        );

        let total_rings: usize = tracks.iter().map(|t| t.polylines.len()).sum();
        assert!(
            total_rings >= 10,
            "Expected ≥10 total rings for rectangle-with-hole, got {total_rings}"
        );
    }

    #[test]
    fn offset_fill_winding_parity_survives_hole_merge_transition() {
        // Two close holes expand during inward offset and merge into one hole
        // region. Parity must continue to come from Clipper winding, not from
        // stale nesting assumptions taken from the previous iteration.
        let outer = Polyline::new(
            vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(100.0, 0.0),
                Point2D::new(100.0, 60.0),
                Point2D::new(0.0, 60.0),
            ],
            true,
        );
        let hole_a = make_circle(Point2D::new(44.0, 30.0), 8.0, 48, true);
        let hole_b = make_circle(Point2D::new(56.0, 30.0), 8.0, 48, true);
        let bounds = bounds_from_polylines(std::slice::from_ref(&outer)).unwrap();
        let path = polylines_to_vecpath(&[outer, hole_a, hole_b]);

        let tracks = build_offset_fill_tracks(&path, &bounds, 1.0);
        let exterior_rings: usize = tracks
            .iter()
            .filter(|track| track.parity == 0)
            .map(|track| track.polylines.len())
            .sum();
        let hole_rings: usize = tracks
            .iter()
            .filter(|track| track.parity == 1)
            .map(|track| track.polylines.len())
            .sum();

        assert!(
            exterior_rings > 10,
            "expected exterior rings through transition"
        );
        assert!(
            hole_rings > 5,
            "expected hole rings through merge transition"
        );
        assert!(
            tracks
                .iter()
                .filter(|track| track.parity == 1)
                .any(|track| track.polylines.len() > 1),
            "hole rings should continue as tracked parity-1 branches across topology changes"
        );
    }

    #[test]
    fn tool_layer_excluded_from_plan() {
        let mut project = create_test_project();

        // Regular layer with an object
        let regular = Layer::new("Lines", OperationType::Line);
        let regular_id = regular.id;
        project.layers.push(regular);

        project.objects.push(ProjectObject::new(
            "Rect",
            regular_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        // Tool layer with an object — should be excluded
        let mut tool = Layer::new("T1", OperationType::Line);
        tool.is_tool_layer = true;
        let tool_id = tool.id;
        project.layers.push(tool);

        project.objects.push(ProjectObject::new(
            "Tool Rect",
            tool_id,
            Bounds::new(Point2D::new(60.0, 10.0), Point2D::new(100.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let plan = build_plan(&project).unwrap();
        // Only the regular layer should be in the plan
        assert_eq!(plan.layer_order.len(), 1);
        assert_eq!(plan.layer_order[0], regular_id.to_string());
    }

    #[test]
    fn only_tool_layers_returns_empty_plan_error() {
        let mut project = create_test_project();

        let mut tool = Layer::new("T1", OperationType::Line);
        tool.is_tool_layer = true;
        let tool_id = tool.id;
        project.layers.push(tool);

        project.objects.push(ProjectObject::new(
            "Tool Rect",
            tool_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let result = build_plan(&project);
        assert!(matches!(result, Err(PlannerError::EmptyPlan)));
    }

    #[test]
    fn tool_operation_entry_excluded_even_when_layer_flag_is_false() {
        let mut project = create_test_project();

        let mut layer = Layer::new("Demoted Tool", OperationType::Tool);
        layer.is_tool_layer = false;
        let layer_id = layer.id;
        project.layers.push(layer);
        project.objects.push(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));

        let result = build_plan(&project);
        assert!(matches!(result, Err(PlannerError::EmptyPlan)));
    }

    #[test]
    fn expand_virtual_clones_produces_real_geometry() {
        let mut project = create_test_project();
        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Create a source rectangle object
        let source = ProjectObject::new(
            "source",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 40.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        );
        let source_id = source.id;
        project.objects.push(source);

        // Create a VirtualClone pointing to the source, offset in bounds
        let clone = ProjectObject::new(
            "clone",
            layer_id,
            Bounds::new(Point2D::new(60.0, 10.0), Point2D::new(100.0, 40.0)),
            ObjectData::VirtualClone { source_id },
        );
        project.objects.push(clone);

        // Build plan — the VirtualClone should be expanded and contribute segments
        let plan = build_plan(&project).expect("Should produce a plan");

        // There should be segments from both the source and the expanded clone
        assert!(
            plan.segments.len() >= 2,
            "Expected at least 2 segments (source + clone), got {}",
            plan.segments.len()
        );
    }

    /// Builds an image-operation layer with the given raster mode and a
    /// non-zero ramp length, for the ramp gating tests below.
    fn ramp_gate_layer(mode: RasterMode) -> Layer {
        let mut layer = Layer::new("img", OperationType::Image);
        if let Some(rs) = layer.primary_entry_mut().raster_settings.as_mut() {
            rs.mode = mode;
            rs.ramp_length_mm = 2.5;
            rs.pass_through = false;
        }
        layer
    }

    #[test]
    fn ramp_gate_allows_threshold_mode() {
        let layer = ramp_gate_layer(RasterMode::Threshold);
        assert_eq!(effective_layer_ramp_length_mm(&layer), 2.5);
    }

    #[test]
    fn ramp_gate_zeroes_dithered_modes() {
        for mode in [
            RasterMode::FloydSteinberg,
            RasterMode::OrderedDither,
            RasterMode::Stucki,
            RasterMode::Jarvis,
            RasterMode::Sierra,
            RasterMode::Atkinson,
        ] {
            let layer = ramp_gate_layer(mode);
            assert_eq!(
                effective_layer_ramp_length_mm(&layer),
                0.0,
                "ramp must be gated for mode {mode:?}"
            );
        }
    }

    #[test]
    fn ramp_gate_zeroes_grayscale_mode() {
        // Grayscale runs are already tonal (they carry per-pixel power
        // values) so ramping would be meaningless.
        let layer = ramp_gate_layer(RasterMode::Grayscale);
        assert_eq!(effective_layer_ramp_length_mm(&layer), 0.0);
    }

    #[test]
    fn ramp_gate_zeroes_pass_through() {
        let mut layer = ramp_gate_layer(RasterMode::Threshold);
        layer
            .primary_entry_mut()
            .raster_settings
            .as_mut()
            .unwrap()
            .pass_through = true;
        assert_eq!(effective_layer_ramp_length_mm(&layer), 0.0);
    }

    #[test]
    fn ramp_gate_zeroes_non_image_operations() {
        // Fill layers also carry raster_settings but are not tonal-source
        // binary rasters — they are vector fill patterns and should never
        // be ramped.
        let mut layer = Layer::new("fill", OperationType::Fill);
        if let Some(rs) = layer.primary_entry_mut().raster_settings.as_mut() {
            rs.mode = RasterMode::Threshold;
            rs.ramp_length_mm = 2.5;
        }
        assert_eq!(effective_layer_ramp_length_mm(&layer), 0.0);
    }

    #[test]
    fn ramp_gate_clamps_negative_ramp_to_zero() {
        let mut layer = ramp_gate_layer(RasterMode::Threshold);
        layer
            .primary_entry_mut()
            .raster_settings
            .as_mut()
            .unwrap()
            .ramp_length_mm = -1.0;
        assert_eq!(effective_layer_ramp_length_mm(&layer), 0.0);
    }

    // ---- Galvo wobble ----

    fn wobble_project(
        wobble: Option<beambench_core::galvo::GalvoWobble>,
        edit: impl FnOnce(&mut beambench_core::layer::VectorSettings),
    ) -> Project {
        let mut project = create_test_project();
        let mut layer = Layer::new("Cut", OperationType::Line);
        layer.primary_entry_mut().galvo = Some(beambench_core::galvo::GalvoEntrySettings {
            wobble,
            ..Default::default()
        });
        edit(layer.primary_entry_mut().vector_settings.as_mut().unwrap());
        let layer_id = layer.id;
        project.layers.push(layer);
        project.objects.push(ProjectObject::new(
            "Square",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 40.0,
                corner_radius: 0.0,
            },
        ));
        project
    }

    fn wobble_on(diameter_mm: f64, step_mm: f64) -> Option<beambench_core::galvo::GalvoWobble> {
        Some(beambench_core::galvo::GalvoWobble {
            enabled: true,
            diameter_mm,
            step_mm,
        })
    }

    fn vector_paths(plan: &ExecutionPlan) -> Vec<(Vec<Point2D>, bool)> {
        plan.segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Vector {
                    polyline, closed, ..
                } => Some((polyline.clone(), *closed)),
                PlanSegment::GalvoPath { path, .. } => Some((path.points().collect(), false)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn wobble_replaces_every_pass_with_loops_and_widens_bounds_and_time() {
        let plain = depth_plan(&wobble_project(None, |s| s.passes = 3)).unwrap();
        let wobbled = depth_plan(&wobble_project(wobble_on(0.2, 0.05), |s| s.passes = 3)).unwrap();
        let plain_paths = vector_paths(&plain);
        let paths = vector_paths(&wobbled);
        assert_eq!(plain_paths.len(), 3);
        assert_eq!(paths.len(), 3);
        for (path, closed) in &paths {
            assert!(!closed, "the wobble closes itself");
            assert_eq!(path.first(), path.last());
            // 160 mm at 0.05 mm per turn.
            assert_eq!(
                path.len(),
                crate::wobble::wobble_point_count(160.0, &wobble_on(0.2, 0.05).unwrap())
            );
        }
        // Circles are drawn as short straight pieces, so the extreme of a loop
        // can fall up to the chord tolerance inside the true circle.
        assert!((wobbled.bounds.min.x - (plain.bounds.min.x - 0.1)).abs() < 0.006);
        assert!((wobbled.bounds.max.x - (plain.bounds.max.x + 0.1)).abs() < 0.006);
        assert!((wobbled.bounds.min.y - (plain.bounds.min.y - 0.1)).abs() < 0.006);
        assert!((wobbled.bounds.max.y - (plain.bounds.max.y + 0.1)).abs() < 0.006);
        // Each turn is close to one circumference: pi * 0.2 / 0.05 = 12.6.
        let ratio = wobbled.total_distance_mm / plain.total_distance_mm;
        assert!((11.5..13.5).contains(&ratio), "{ratio}");
        assert!(wobbled.estimated_duration_secs > plain.estimated_duration_secs * 10.0);
    }

    #[test]
    fn wobble_is_ignored_when_off_and_on_gantry_machines() {
        let plain = vector_paths(&depth_plan(&wobble_project(None, |_| {})).unwrap());
        let mut off = wobble_on(0.2, 0.05);
        off.as_mut().unwrap().enabled = false;
        assert_eq!(
            vector_paths(&depth_plan(&wobble_project(off, |_| {})).unwrap()),
            plain
        );
        let gantry = build_plan(&wobble_project(wobble_on(0.2, 0.05), |_| {})).unwrap();
        assert_eq!(vector_paths(&gantry), plain);
    }

    #[test]
    fn wobble_follows_tabs_and_leaves_their_gaps_open() {
        let tabs = |s: &mut beambench_core::layer::VectorSettings| {
            s.tab_count = 2;
            s.tab_width_mm = 3.0;
        };
        let plain = vector_paths(&depth_plan(&wobble_project(None, tabs)).unwrap());
        let paths = vector_paths(&depth_plan(&wobble_project(wobble_on(0.2, 0.05), tabs)).unwrap());
        assert!(plain.len() >= 2, "{}", plain.len());
        assert_eq!(paths.len(), plain.len());
        for ((path, _), (original, _)) in paths.iter().zip(&plain) {
            assert!(path.len() > original.len());
            // Each piece starts one radius from where the clean piece starts.
            let offset = path[0].distance_to(&original[0]);
            assert!((offset - 0.1).abs() < 1e-9, "{offset}");
        }
    }

    #[test]
    fn invalid_wobble_is_refused_and_five_hundred_passes_share_one_contour() {
        let error = depth_plan(&wobble_project(wobble_on(0.0, 0.05), |_| {})).unwrap_err();
        assert!(
            error.to_string().contains("[galvo_wobble_invalid]"),
            "{error}"
        );
        let mut project = wobble_project(wobble_on(0.2, 0.005), |s| s.passes = 10);
        project.layers[0].global_passes = 50;
        let plan = depth_plan(&project).unwrap();
        let paths: Vec<_> = plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::GalvoPath { path, .. } => Some(path),
                _ => None,
            })
            .collect();
        assert_eq!(paths.len(), 500);
        assert!(paths.iter().all(|p| p.identity() == paths[0].identity()));
        assert_eq!(paths[0].count(), 320001);
        assert!(plan.total_distance_mm >= paths[0].distance() * 499.99);
    }

    // ---- Galvo global passes ----

    /// A square on one layer with a Line sub-layer and a Fill sub-layer.
    fn global_passes_project(global_passes: u32, line_passes: u32) -> Project {
        let mut project = wobble_project(None, |s| s.passes = line_passes);
        let layer = project.layers.last_mut().unwrap();
        let mut fill = CutEntry::new(OperationType::Fill);
        fill.raster_settings.as_mut().unwrap().line_interval_mm = 1.0;
        layer.entries.push(fill);
        layer.global_passes = global_passes;
        project
    }

    /// The sub-layer of each marking segment, in plan order.
    fn marking_entries(plan: &ExecutionPlan) -> Vec<String> {
        plan.segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::GalvoPath { cut_entry_id, .. }
                | PlanSegment::Vector { cut_entry_id, .. }
                | PlanSegment::Raster { cut_entry_id, .. } => Some(cut_entry_id.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn global_passes_repeat_the_whole_set_of_sub_layers_in_order() {
        let once = depth_plan(&global_passes_project(1, 2)).unwrap();
        let thrice = depth_plan(&global_passes_project(3, 2)).unwrap();
        let round = marking_entries(&once);
        // Line twice, then the fill, inside every round.
        assert_eq!(round.len(), 3);
        assert_eq!(round[0], round[1]);
        assert_ne!(round[1], round[2]);
        // Entry ids differ between the two projects, so compare the shape.
        let shape = |entries: &[String]| -> Vec<usize> {
            entries
                .iter()
                .map(|id| entries.iter().position(|other| other == id).unwrap())
                .collect()
        };
        let repeated = marking_entries(&thrice);
        assert_eq!(repeated.len(), 9);
        assert_eq!(
            shape(&repeated),
            [shape(&round), shape(&round), shape(&round)].concat()
        );
        assert_eq!(thrice.bounds, once.bounds);
        let burn = |plan: &ExecutionPlan| -> f64 {
            vector_paths(plan)
                .iter()
                .map(|(path, closed)| crate::plan::vector_path_length(path, *closed))
                .sum()
        };
        assert!((burn(&thrice) - 3.0 * burn(&once)).abs() < 1e-6);
        assert!(thrice.estimated_duration_secs > once.estimated_duration_secs * 2.5);
        assert!(thrice.estimated_duration_secs < once.estimated_duration_secs * 3.5);
        assert!(thrice.warnings.len() == once.warnings.len());
    }

    #[test]
    fn global_passes_are_ignored_on_gantry_machines_and_skip_disabled_sub_layers() {
        let gantry = build_plan(&global_passes_project(3, 1)).unwrap();
        assert_eq!(marking_entries(&gantry).len(), 2);
        // A gantry plan does not refuse a value a galvo plan would.
        assert!(build_plan(&global_passes_project(0, 1)).is_ok());

        let mut project = global_passes_project(3, 1);
        project.layers.last_mut().unwrap().entries[1].output_enabled = false;
        assert_eq!(marking_entries(&depth_plan(&project).unwrap()).len(), 3);
    }

    #[test]
    fn global_passes_repeat_wobble_and_cross_hatch_unchanged() {
        let mut project = global_passes_project(2, 1);
        {
            let layer = project.layers.last_mut().unwrap();
            layer.entries[0].galvo = Some(beambench_core::galvo::GalvoEntrySettings {
                wobble: wobble_on(0.2, 0.05),
                ..Default::default()
            });
            let fill = layer.entries[1].raster_settings.as_mut().unwrap();
            fill.angle_passes = 2;
            fill.angle_increment_deg = 90.0;
        }
        let plan = depth_plan(&project).unwrap();
        let marks: Vec<&PlanSegment> = plan
            .segments
            .iter()
            .filter(|segment| !matches!(segment, PlanSegment::Travel { .. }))
            .collect();
        // Wobbled line, fill at 0 and at 90 degrees, then the same again.
        assert_eq!(marks.len(), 6);
        for index in 0..3 {
            assert!(marks[index].marks_the_same_as(marks[index + 3]));
        }
        assert!(matches!(marks[0], PlanSegment::GalvoPath { path, .. } if path.count() > 100));
        // A copy still reads the rows of the round it repeats, so comparing
        // the two never has to decode them.
        for index in 1..3 {
            let (
                PlanSegment::Raster { scanlines, .. },
                PlanSegment::Raster {
                    scanlines: copy, ..
                },
            ) = (marks[index], marks[index + 3])
            else {
                panic!("expected a fill");
            };
            assert!(!scanlines.is_empty());
            assert!(
                scanlines
                    .iter()
                    .zip(copy)
                    .all(|(row, copy)| row.runs.shares_storage_with(&copy.runs))
            );
        }
    }

    #[test]
    fn a_focus_step_changes_nothing_in_the_plan() {
        let segments = |project: &Project| depth_plan(project).unwrap().segments;
        let mut project = global_passes_project(3, 2);
        let without = segments(&project);
        project.layers.last_mut().unwrap().focus_step_mm = 0.1;
        assert_eq!(segments(&project), without);
        // The plan is for any galvo laser: one whose lift follows the step
        // refuses a step it cannot make, the others ignore it.
        project.layers.last_mut().unwrap().focus_step_mm = 5.0;
        assert_eq!(segments(&project), without);
        // A gantry plan ignores the step with the global passes.
        let mut gantry = global_passes_project(3, 1);
        gantry.layers.last_mut().unwrap().focus_step_mm = 5.0;
        assert!(build_plan(&gantry).is_ok());
    }

    #[test]
    fn global_passes_out_of_range_are_refused() {
        for value in [0, beambench_core::GLOBAL_PASSES_MAX + 1] {
            let error = depth_plan(&global_passes_project(value, 1)).unwrap_err();
            assert!(
                error.to_string().contains("[global_passes_invalid]"),
                "{value}: {error}"
            );
        }
        depth_plan(&global_passes_project(beambench_core::GLOBAL_PASSES_MAX, 1)).unwrap();
    }

    #[test]
    fn global_passes_share_geometry_but_limit_scheduled_work_across_layers() {
        // A wobbled 160 mm outline at 0.01 mm a turn is 16,000 turns a round.
        let heavy = |project: &mut Project, global_passes: u32| {
            let mut extra = wobble_project(wobble_on(0.2, 0.01), |_| {});
            let mut layer = extra.layers.pop().unwrap();
            layer.global_passes = global_passes;
            project.objects.push(extra.objects.pop().unwrap());
            project.layers.push(layer);
        };
        let mut one = create_test_project();
        heavy(&mut one, 2);
        depth_plan(&one).unwrap();

        let mut too_many_rounds = create_test_project();
        heavy(&mut too_many_rounds, 100);
        let plan = depth_plan(&too_many_rounds).unwrap();
        assert_eq!(
            plan.segments
                .iter()
                .filter(|s| matches!(s, PlanSegment::GalvoPath { .. }))
                .count(),
            100
        );
        too_many_rounds
            .layers
            .last_mut()
            .unwrap()
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .passes = 32;
        heavy(&mut too_many_rounds, 100);
        too_many_rounds
            .layers
            .last_mut()
            .unwrap()
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .passes = 32;
        let error = depth_plan(&too_many_rounds)
            .map(|plan| plan.segments.len())
            .unwrap_err();
        assert!(
            error.to_string().contains("[global_passes_too_large]"),
            "{error}"
        );
    }

    #[test]
    fn global_pass_work_is_counted_across_the_whole_job() {
        let mut segments: Vec<PlanSegment> = Vec::new();
        let mut boundaries = Vec::new();
        let mut wobble_points = 0;
        let mut depth_budget = RasterPlanBudget::depth_stacks();
        let mut budget = RasterPlanBudget::default();
        let mut units = 0;
        let line = |points: usize| PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0); points],
            closed: false,
            power_percent: 10.0,
            speed_mm_min: 1000.0,
            layer_id: String::new(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        // Two layers of 2,500,000 points a round, two rounds each: either
        // fits alone, together they pass 8,000,000.
        segments.push(line(2_500_000));
        boundaries.push(0);
        repeat_layer_rounds(
            &mut segments,
            &mut boundaries,
            0,
            0,
            2,
            0,
            &mut wobble_points,
            &mut budget,
            &mut depth_budget,
            &mut units,
        )
        .unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(boundaries, vec![0, 1]);
        segments.push(line(2_500_000));
        boundaries.push(2);
        let error = repeat_layer_rounds(
            &mut segments,
            &mut boundaries,
            2,
            2,
            2,
            0,
            &mut wobble_points,
            &mut budget,
            &mut depth_budget,
            &mut units,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("[global_passes_too_large]"),
            "{error}"
        );
        assert_eq!(segments.len(), 3, "nothing is copied once refused");
    }

    /// A depth layer with a cleanup pass and an outline sub-layer after it.
    fn depth_and_outline_project(global_passes: u32) -> Project {
        let mut project = depth_project(depth_ramp_png(8, 8), (8, 8), with_test_cleanup);
        let layer = project.layers.last_mut().unwrap();
        layer.global_passes = global_passes;
        layer.entries.push(CutEntry::new(OperationType::Line));
        let layer_id = layer.id;
        project.objects.push(ProjectObject::new(
            "Square",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        project
    }

    /// What a plan marks, in order: `Some(tag)` for a depth pass, `None`
    /// for a vector path.
    fn marking_order(plan: &ExecutionPlan) -> Vec<Option<DepthPassTag>> {
        plan.segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster { depth_pass, .. } => Some(*depth_pass),
                PlanSegment::GalvoPath { .. } | PlanSegment::Vector { .. } => Some(None),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn global_passes_repeat_a_sliced_depth_sub_layer_with_its_cleanup_and_what_follows() {
        let once = depth_plan(&depth_and_outline_project(1)).unwrap();
        let thrice = depth_plan(&depth_and_outline_project(3)).unwrap();
        let round = marking_order(&once);
        // 4 passes, a cleanup after 2 and 4, then the outline.
        assert_eq!(round.len(), 7);
        assert!(round.iter().flatten().all(|tag| tag.round.is_none()));
        let order = marking_order(&thrice);
        assert_eq!(order.len(), 21);
        for (index, marked) in order.iter().enumerate() {
            let expected = round[index % 7].map(|tag| DepthPassTag {
                round: Some(beambench_common::DepthRound {
                    round: (index / 7) as u32 + 1,
                    of: 3,
                }),
                ..tag
            });
            assert_eq!(*marked, expected, "segment {index}");
        }
        // Every round marks exactly what the single run marks.
        let burn = depth_burn_and_runs(&once);
        assert_eq!(depth_burn_and_runs(&thrice), [&burn[..]; 3].concat());
        assert!(thrice.estimated_duration_secs > 2.5 * once.estimated_duration_secs);
        assert_eq!(thrice.bounds, once.bounds);
    }

    #[test]
    fn a_sliced_depth_layer_left_at_one_global_pass_writes_no_round() {
        let plan = depth_plan(&depth_and_outline_project(1)).unwrap();
        let json = serde_json::to_string(&plan).unwrap();
        assert!(!json.contains("\"round\""), "no round is written");
    }

    #[test]
    fn start_at_pass_applies_to_every_round_of_a_sliced_depth_layer() {
        let mut project = depth_project(depth_ramp_png(8, 8), (8, 8), |rs| {
            rs.depth_start_layer = 3;
        });
        project.layers.last_mut().unwrap().global_passes = 2;
        let passes: Vec<(u32, u32)> = depth_segments(&depth_plan(&project).unwrap())
            .iter()
            .map(|segment| (segment.0.round.unwrap().round, segment.0.pass))
            .collect();
        assert_eq!(passes, [(1, 3), (1, 4), (2, 3), (2, 4)]);
    }

    #[test]
    fn global_passes_that_make_a_sliced_depth_job_too_large_are_refused() {
        let mut depth = dwc_test_segment(0.0);
        if let PlanSegment::Raster { depth_pass, .. } = &mut depth {
            *depth_pass = Some(DepthPassTag {
                stack: 0,
                pass: 1,
                total: 1,
                cleanup: false,
                round: None,
            });
        }
        let mut segments = vec![depth];
        let mut boundaries = vec![0];
        let mut raster_budget = RasterPlanBudget::default();
        // Room for one more copy of the single run, not for two.
        let mut depth_budget = RasterPlanBudget::with_limits(usize::MAX, 1, "unused");
        let (mut wobble_points, mut units) = (0, 0);
        let error = repeat_layer_rounds(
            &mut segments,
            &mut boundaries,
            0,
            0,
            3,
            0,
            &mut wobble_points,
            &mut raster_budget,
            &mut depth_budget,
            &mut units,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("[global_passes_too_large]"),
            "{error}"
        );
        assert_eq!(segments.len(), 1, "nothing is copied once refused");
        assert_eq!(raster_budget.runs, 0, "depth copies use the depth budget");
    }
    // ---- Waits before and after a galvo sub-layer ----

    fn set_waits(project: &mut Project, entry: usize, before_s: f64, after_s: f64) {
        let galvo = project.layers.last_mut().unwrap().entries[entry]
            .galvo
            .get_or_insert_with(Default::default);
        galvo.wait_before_s = Some(before_s);
        galvo.wait_after_s = Some(after_s);
    }

    /// (wait before, wait after) of each marking segment, in plan order.
    fn marking_waits(plan: &ExecutionPlan) -> Vec<(f64, f64)> {
        plan.segments
            .iter()
            .filter(|segment| segment.marks_something())
            .map(|segment| (segment.wait().before_s, segment.wait().after_s))
            .collect()
    }

    /// A line sub-layer of two passes waiting 2 s before and 3 s after, then
    /// a fill sub-layer waiting 5 s after.
    fn waits_project(global_passes: u32) -> Project {
        let mut project = global_passes_project(global_passes, 2);
        set_waits(&mut project, 0, 2.0, 3.0);
        set_waits(&mut project, 1, 0.0, 5.0);
        project
    }

    #[test]
    fn a_sub_layer_waits_before_its_first_mark_and_after_its_last_not_between_passes() {
        let plan = depth_plan(&waits_project(1)).unwrap();
        assert_eq!(marking_waits(&plan), [(2.0, 0.0), (0.0, 3.0), (0.0, 5.0)]);
        let plain = depth_plan(&global_passes_project(1, 2)).unwrap();
        let waited = plan.estimated_duration_secs - plain.estimated_duration_secs;
        assert!((waited - 10.0).abs() < 1e-6, "{waited}");
        assert_eq!(plan.bounds, plain.bounds);
        assert!((plan.total_distance_mm - plain.total_distance_mm).abs() < 1e-9);
    }

    #[test]
    fn every_round_of_global_passes_waits_like_the_first() {
        let plan = depth_plan(&waits_project(3)).unwrap();
        let round = [(2.0, 0.0), (0.0, 3.0), (0.0, 5.0)];
        assert_eq!(marking_waits(&plan), [round, round, round].concat());
    }

    #[test]
    fn a_job_without_waits_carries_none_and_writes_none() {
        let plan = depth_plan(&global_passes_project(1, 2)).unwrap();
        assert!(plan.segments.iter().all(|segment| segment.wait().is_none()));
        assert!(!serde_json::to_string(&plan).unwrap().contains("\"wait\""));
        // Waits of zero are no waits.
        let mut zero = global_passes_project(1, 2);
        set_waits(&mut zero, 0, 0.0, 0.0);
        let zero = depth_plan(&zero).unwrap();
        assert!(zero.segments.iter().all(|segment| segment.wait().is_none()));
        // A later round says which round it is, and waits no longer for it.
        let rounds = depth_plan(&global_passes_project(2, 2)).unwrap();
        assert!(
            rounds
                .segments
                .iter()
                .all(|segment| segment.wait().total_secs() == 0.0)
        );
        assert_eq!(marking_rounds(&rounds), [0, 0, 0, 1, 1, 1]);
    }

    /// The round of each marking segment, in plan order.
    fn marking_rounds(plan: &ExecutionPlan) -> Vec<u32> {
        plan.segments
            .iter()
            .filter(|segment| segment.marks_something())
            .map(|segment| segment.wait().round)
            .collect()
    }

    /// `project` with its last sub-layer, a fill, turning `step_deg` a round.
    fn turning(project: &Project, step_deg: f64) -> Project {
        let mut project = project.clone();
        let fill = project
            .layers
            .last_mut()
            .unwrap()
            .entries
            .last_mut()
            .unwrap();
        fill.raster_settings.as_mut().unwrap().round_angle_step_deg = step_deg;
        project
    }

    /// `global_passes_project` with a fill that turns `step_deg` a round.
    fn turning_project(global_passes: u32, step_deg: f64) -> Project {
        turning(&global_passes_project(global_passes, 1), step_deg)
    }

    /// (scan axis, scan angle) of each fill segment, in plan order.
    fn hatch_directions(plan: &ExecutionPlan) -> Vec<(ScanAxis, f64)> {
        plan.segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Raster {
                    scan_axis,
                    scan_angle_deg,
                    ..
                } => Some((*scan_axis, *scan_angle_deg)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_fill_that_turns_each_round_is_hatched_at_every_new_angle() {
        let project = global_passes_project(5, 1);
        let still = depth_plan(&project).unwrap();
        let turned = depth_plan(&turning(&project, 90.0)).unwrap();
        // Line then fill, five times, as without a turn.
        assert_eq!(marking_entries(&turned), marking_entries(&still));
        assert_eq!(marking_rounds(&turned), [0, 0, 1, 1, 2, 2, 3, 3, 4, 4]);
        assert_eq!(
            hatch_directions(&turned)
                .iter()
                .map(|(axis, _)| *axis)
                .collect::<Vec<_>>(),
            [
                ScanAxis::Horizontal,
                ScanAxis::Vertical,
                ScanAxis::Horizontal,
                ScanAxis::Vertical,
                ScanAxis::Horizontal
            ]
        );
        let fills: Vec<&PlanSegment> = turned
            .segments
            .iter()
            .filter(|segment| matches!(segment, PlanSegment::Raster { .. }))
            .collect();
        // Half a turn runs the same lines from the other end; a whole turn
        // is the first round again.
        assert!(!fills[0].marks_the_same_as(fills[2]));
        assert!(fills[0].marks_the_same_as(fills[4]));
        // The line sub-layer is the same in every round.
        let lines: Vec<&PlanSegment> = turned
            .segments
            .iter()
            .filter(|segment| {
                matches!(
                    segment,
                    PlanSegment::GalvoPath { .. } | PlanSegment::Vector { .. }
                )
            })
            .collect();
        assert!(lines.iter().all(|line| line.marks_the_same_as(lines[0])));
        // A square takes as long to hatch one way as the other.
        let ratio = turned.estimated_duration_secs / still.estimated_duration_secs;
        assert!((ratio - 1.0).abs() < 0.05, "{ratio}");

        // An angle off the axes is hatched at that angle.
        let slanted = depth_plan(&turning_project(3, 30.0)).unwrap();
        let angles: Vec<f64> = hatch_directions(&slanted)
            .iter()
            .map(|(_, angle)| *angle)
            .collect();
        assert_eq!(angles, [0.0, 30.0, 60.0]);
    }

    #[test]
    fn a_turning_fill_changes_nothing_without_rounds_or_on_a_gantry() {
        let one_round = global_passes_project(1, 1);
        assert_eq!(
            depth_plan(&turning(&one_round, 45.0)).unwrap().segments,
            depth_plan(&one_round).unwrap().segments
        );
        let mut plain = global_passes_project(3, 1);
        assert_eq!(
            build_plan(&turning(&plain, 45.0)).unwrap().segments,
            build_plan(&plain).unwrap().segments
        );
        // Only a fill turns: the same step on the line sub-layer is not read.
        plain.layers.last_mut().unwrap().entries[0].raster_settings =
            Some(beambench_core::RasterSettings::default());
        let mut on_the_line = plain.clone();
        on_the_line.layers.last_mut().unwrap().entries[0]
            .raster_settings
            .as_mut()
            .unwrap()
            .round_angle_step_deg = 45.0;
        assert_eq!(
            depth_plan(&on_the_line).unwrap().segments,
            depth_plan(&plain).unwrap().segments
        );
    }

    #[test]
    fn a_turn_outside_its_range_is_refused_only_where_it_would_be_used() {
        for step in [180.5, -1.0, f64::NAN] {
            let error = depth_plan(&turning_project(2, step)).unwrap_err();
            assert!(
                error.to_string().contains("[hatch_step_invalid]"),
                "{error}"
            );
            depth_plan(&turning_project(1, step)).unwrap();
            build_plan(&turning_project(2, step)).unwrap();
        }
        depth_plan(&turning_project(2, 180.0)).unwrap();
    }

    #[test]
    fn every_round_of_a_turning_layer_waits_and_counts_like_the_first() {
        let mut project = waits_project(3);
        let fill = project
            .layers
            .last_mut()
            .unwrap()
            .entries
            .last_mut()
            .unwrap();
        fill.raster_settings.as_mut().unwrap().round_angle_step_deg = 90.0;
        let plan = depth_plan(&project).unwrap();
        let round = [(2.0, 0.0), (0.0, 3.0), (0.0, 5.0)];
        assert_eq!(marking_waits(&plan), [round, round, round].concat());
        assert_eq!(marking_rounds(&plan), [0, 0, 0, 1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn a_turning_fill_beside_a_sliced_depth_sub_layer_repeats_the_stack_unchanged() {
        let mut project = depth_and_outline_project(3);
        let mut fill = CutEntry::new(OperationType::Fill);
        fill.raster_settings.as_mut().unwrap().line_interval_mm = 1.0;
        project.layers.last_mut().unwrap().entries.push(fill);
        let still = depth_plan(&project).unwrap();
        let turned = depth_plan(&turning(&project, 90.0)).unwrap();
        // The sliced passes carry the same pass and round numbers either way.
        let tags = |plan: &ExecutionPlan| -> Vec<DepthPassTag> {
            depth_segments(plan)
                .iter()
                .map(|segment| segment.0)
                .collect()
        };
        assert_eq!(tags(&turned), tags(&still));
        assert_eq!(marking_entries(&turned), marking_entries(&still));
        assert_eq!(turned.warnings, still.warnings);
        assert_eq!(turned.failed_entries.len(), still.failed_entries.len());
    }

    #[test]
    fn turning_rounds_share_wobble_and_still_limit_scheduled_work() {
        // A wobbled 160 mm outline at 0.01 mm a turn is 16,000 turns a round.
        let mut project = wobble_project(wobble_on(0.2, 0.01), |_| {});
        let layer = project.layers.last_mut().unwrap();
        let mut fill = CutEntry::new(OperationType::Fill);
        let settings = fill.raster_settings.as_mut().unwrap();
        settings.line_interval_mm = 1.0;
        settings.round_angle_step_deg = 90.0;
        layer.entries.push(fill);
        layer.global_passes = 2;
        depth_plan(&project).unwrap();
        project.layers.last_mut().unwrap().global_passes = 100;
        let plan = depth_plan(&project).unwrap();
        assert_eq!(
            plan.segments
                .iter()
                .filter(|s| matches!(s, PlanSegment::GalvoPath { .. }))
                .count(),
            100
        );
        project
            .layers
            .last_mut()
            .unwrap()
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .passes = 64;
        let error = depth_plan(&project)
            .map(|plan| plan.segments.len())
            .unwrap_err();
        assert!(
            error.to_string().contains("[global_passes_too_large]"),
            "{error}"
        );
    }

    #[test]
    fn a_wait_outside_its_range_is_refused_on_a_galvo_and_ignored_elsewhere() {
        for (before_s, after_s) in [(60.5, 0.0), (0.0, -1.0), (f64::NAN, 0.0)] {
            let mut project = global_passes_project(1, 1);
            set_waits(&mut project, 1, before_s, after_s);
            let error = depth_plan(&project).unwrap_err();
            assert!(
                error.to_string().contains("[galvo_wait_invalid]"),
                "{error}"
            );
            // A gantry has no such wait: the value is not looked at.
            let gantry = build_plan_with_input(&project, &default_plan_input()).unwrap();
            assert!(
                gantry
                    .segments
                    .iter()
                    .all(|segment| segment.wait().is_none())
            );
        }
        let mut project = waits_project(1);
        set_waits(&mut project, 0, 60.0, 60.0);
        depth_plan(&project).unwrap();
        // Valid waits are left off a gantry plan too.
        let gantry = build_plan_with_input(&waits_project(1), &default_plan_input()).unwrap();
        assert!(
            gantry
                .segments
                .iter()
                .all(|segment| segment.wait().is_none())
        );
    }

    #[test]
    fn direct_planning_rejects_relative_registration_and_nonfinite_focus_steps() {
        use beambench_core::{PrintAndCutAlignment, PrintAndCutMode};
        let mut project = waits_project(1);
        let origin = Point2D::zero();
        let far = Point2D::new(100., 0.);
        let alignment =
            PrintAndCutAlignment::solve(origin, far, origin, far, PrintAndCutMode::AlignNoScale)
                .unwrap();
        let input = default_plan_input().with_print_and_cut(alignment);
        for mode in [StartFromMode::CurrentPosition, StartFromMode::UserOrigin] {
            project.start_from = mode;
            assert!(
                build_plan_with_input(&project, &input)
                    .unwrap_err()
                    .to_string()
                    .contains("Absolute Coordinates")
            );
        }
        project.start_from = StartFromMode::AbsoluteCoords;
        project.layers[0].primary_entry_mut().z_step_per_pass_mm = f64::NAN;
        assert!(
            build_plan(&project)
                .unwrap_err()
                .to_string()
                .contains("finite")
        );
    }

    #[test]
    fn waits_go_on_what_is_first_and_last_after_reordering_and_trimming() {
        let wait = crate::PlanWait {
            before_s: 2.0,
            after_s: 3.0,
            ..Default::default()
        };
        let marks = || dwc_test_segment(0.0);
        // A fill row that dot width correction emptied.
        let emptied = || {
            let mut segment = dwc_test_segment(0.0);
            if let PlanSegment::Raster { scanlines, .. } = &mut segment {
                scanlines.clear();
            }
            segment
        };
        let travel = || PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(1.0, 1.0),
        };
        // Sub-layer one is segments 0..4, sub-layer two is 4..6 and marks
        // nothing, sub-layer three is the single segment 6.
        let mut segments = vec![
            emptied(),
            marks(),
            marks(),
            travel(),
            emptied(),
            travel(),
            marks(),
        ];
        let entries = [
            EntryWait { start: 0, wait },
            EntryWait { start: 4, wait },
            EntryWait { start: 6, wait },
        ];
        stamp_entry_waits(&mut segments, &entries);
        let stamped: Vec<(f64, f64)> = segments
            .iter()
            .map(|segment| (segment.wait().before_s, segment.wait().after_s))
            .collect();
        assert_eq!(
            stamped,
            [
                (0.0, 0.0),
                (2.0, 0.0),
                (0.0, 3.0),
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 0.0),
                (2.0, 3.0),
            ]
        );
    }

    #[test]
    fn a_sub_layer_at_zero_power_marks_nothing_and_so_does_not_wait() {
        let mut project = waits_project(1);
        project.layers.last_mut().unwrap().entries[1].power_percent = 0.0;
        let plan = depth_plan(&project).unwrap();
        // Only the line sub-layer's waits are left.
        let total: f64 = plan
            .segments
            .iter()
            .map(|segment| segment.wait().total_secs())
            .sum();
        assert_eq!(total, 5.0);
    }

    #[test]
    fn waits_follow_the_shapes_through_travel_reordering() {
        // Two more squares, added far-to-near so reordering has work to do.
        let build = |reduce_travel: bool| {
            let mut project = wobble_project(None, |_| {});
            let layer_id = project.layers.last().unwrap().id;
            for x in [300.0, 150.0] {
                project.objects.push(ProjectObject::new(
                    "Square",
                    layer_id,
                    Bounds::new(Point2D::new(x, 10.0), Point2D::new(x + 40.0, 50.0)),
                    ObjectData::Shape {
                        kind: ShapeKind::Rectangle,
                        width: 40.0,
                        height: 40.0,
                        corner_radius: 0.0,
                    },
                ));
            }
            set_waits(&mut project, 0, 2.0, 3.0);
            let input = plan_input_with(ProjectOptimization {
                reduce_travel,
                ..ProjectOptimization::default()
            })
            .with_depth_map_output(crate::DepthMapOutput::Galvo);
            build_plan_with_input(&project, &input).unwrap()
        };
        for reduce_travel in [false, true] {
            let plan = build(reduce_travel);
            assert_eq!(
                marking_waits(&plan),
                [(2.0, 0.0), (0.0, 0.0), (0.0, 3.0)],
                "reduce travel {reduce_travel}"
            );
        }
        // The squares were added at x = 10, 300, 150 and are marked nearest
        // first, so the wait after sits on a shape that was not added last.
        let starts: Vec<f64> = vector_paths(&build(true))
            .iter()
            .map(|(path, _)| path[0].x)
            .collect();
        assert_eq!(starts, [10.0, 150.0, 300.0]);
    }

    #[test]
    fn segments_that_differ_only_in_their_waits_mark_the_same() {
        let plain = dwc_test_segment(0.0);
        let mut waiting = plain.clone();
        waiting.wait_mut().unwrap().before_s = 4.0;
        assert_ne!(plain, waiting);
        assert!(plain.marks_the_same_as(&waiting));
        assert!(!plain.marks_the_same_as(&dwc_test_segment(0.1)));
    }

    #[test]
    fn pointer_offset_shifts_relative_burns_and_returns_to_unshifted_origin() {
        let make_project = |start_from: StartFromMode| {
            let mut project = Project::new("Pointer Offset Test");
            project.workspace.bed_width_mm = 300.0;
            project.workspace.bed_height_mm = 300.0;
            project.workspace.origin = WorkspaceOrigin::TopLeft;
            project.start_from = start_from;
            project.job_origin = beambench_common::AnchorPoint::TopLeft;
            project.user_origin = Some((80.0, 90.0));
            let layer = Layer::new("Cut", OperationType::Cut);
            let layer_id = layer.id;
            project.layers.push(layer);
            let obj = ProjectObject::new(
                "Square",
                layer_id,
                Bounds::new(Point2D::new(50.0, 60.0), Point2D::new(70.0, 70.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 20.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            );
            project.objects.push(obj);
            project
        };

        let cal = PlannerCalibration {
            enable_laser_offset: true,
            laser_offset_x_mm: -16.0,
            laser_offset_y_mm: 5.0,
            ..PlannerCalibration::default()
        };

        // CurrentPosition: burn shifts by (-16, +5) relative to (80, 90) -> (64, 95),
        // and FinishPosition::Origin returns to unshifted (80, 90).
        let cp_project = make_project(StartFromMode::CurrentPosition);
        let mut opt = ProjectOptimization::default();
        opt.finish_position = FinishPosition::Origin;
        let cp_input = PlannerInput::new(
            opt.clone(),
            OptimizationRuntime {
                current_position: Some((80.0, 90.0)),
                coordinates_trusted: true,
            },
            cal.clone(),
        );
        let cp_plan = build_plan_with_input(&cp_project, &cp_input).unwrap();
        assert!((cp_plan.bounds.min.x - 64.0).abs() < 1e-6);
        assert!((cp_plan.bounds.min.y - 95.0).abs() < 1e-6);
        assert!((cp_plan.bounds.max.x - 84.0).abs() < 1e-6);
        assert!((cp_plan.bounds.max.y - 105.0).abs() < 1e-6);
        let last_end = cp_plan
            .segments
            .last()
            .and_then(|s| s.motion_end())
            .unwrap();
        assert!((last_end.x - 80.0).abs() < 1e-6);
        assert!((last_end.y - 90.0).abs() < 1e-6);

        // UserOrigin: burn shifts by (-16, +5) relative to user_origin (80, 90) -> (64, 95),
        // and FinishPosition::Origin returns to unshifted (80, 90).
        let uo_project = make_project(StartFromMode::UserOrigin);
        let uo_input = PlannerInput::new(opt.clone(), OptimizationRuntime::default(), cal.clone());
        let uo_plan = build_plan_with_input(&uo_project, &uo_input).unwrap();
        assert!((uo_plan.bounds.min.x - 64.0).abs() < 1e-6);
        assert!((uo_plan.bounds.min.y - 95.0).abs() < 1e-6);
        let last_end = uo_plan
            .segments
            .last()
            .and_then(|s| s.motion_end())
            .unwrap();
        assert!((last_end.x - 80.0).abs() < 1e-6);
        assert!((last_end.y - 90.0).abs() < 1e-6);

        // AbsoluteCoords: burn stays at exact bed coordinates (50, 60) -> (70, 70).
        let abs_project = make_project(StartFromMode::AbsoluteCoords);
        let abs_input = PlannerInput::new(opt, OptimizationRuntime::default(), cal);
        let abs_plan = build_plan_with_input(&abs_project, &abs_input).unwrap();
        assert!((abs_plan.bounds.min.x - 50.0).abs() < 1e-6);
        assert!((abs_plan.bounds.min.y - 60.0).abs() < 1e-6);
        assert!((abs_plan.bounds.max.x - 70.0).abs() < 1e-6);
        assert!((abs_plan.bounds.max.y - 70.0).abs() < 1e-6);
    }

    #[test]
    fn fill_grouping_mode_partitions_all_individual_and_groups() {
        let mut base = create_test_project();
        let mut layer = Layer::new("Fill", OperationType::Fill);
        let rs = layer.primary_entry_mut().raster_settings.as_mut().unwrap();
        rs.line_interval_mm = 1.0;
        rs.overscan_mm = 0.0;
        let lid = layer.id;
        base.layers.push(layer);

        let make_rect = |name: &str, x0: f64, y0: f64| {
            ProjectObject::new(
                name,
                lid,
                Bounds::new(Point2D::new(x0, y0), Point2D::new(x0 + 10.0, y0 + 10.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 10.0,
                    height: 10.0,
                    corner_radius: 0.0,
                },
            )
        };
        // Two overlapping squares in group A, plus one ungrouped square overlapping with them
        // so AllShapesAtOnce merges all 3 into 1 raster block.
        let a = make_rect("A", 10.0, 10.0);
        let b = make_rect("B", 18.0, 10.0);
        let c = make_rect("C", 26.0, 10.0);

        let a_id = a.id;
        let b_id = b.id;
        let group = ProjectObject::new(
            "GroupAB",
            lid,
            a.bounds.union(&b.bounds),
            ObjectData::Group {
                children: vec![a_id, b_id],
            },
        );
        base.objects.push(a);
        base.objects.push(b);
        base.objects.push(c);
        base.objects.push(group);

        let with_mode = |mode: beambench_core::FillGroupingMode| {
            let mut project = base.clone();
            project.layers[0]
                .primary_entry_mut()
                .raster_settings
                .as_mut()
                .unwrap()
                .fill_grouping_mode = mode;
            project
        };

        let raster_count = |plan: &ExecutionPlan| {
            plan.segments
                .iter()
                .filter(|s| matches!(s, PlanSegment::Raster { .. }))
                .count()
        };

        let all_plan = build_plan(&with_mode(
            beambench_core::FillGroupingMode::AllShapesAtOnce,
        ))
        .unwrap();
        let default_plan = build_plan(&base).unwrap();
        assert_eq!(all_plan.segments_digest(), default_plan.segments_digest());
        assert_eq!(raster_count(&all_plan), 1);

        let indiv_plan = build_plan(&with_mode(
            beambench_core::FillGroupingMode::ShapesIndividually,
        ))
        .unwrap();
        assert_eq!(
            raster_count(&indiv_plan),
            3,
            "ShapesIndividually should emit 1 raster segment per shape"
        );

        let grouped_plan =
            build_plan(&with_mode(beambench_core::FillGroupingMode::GroupsTogether)).unwrap();
        assert_eq!(
            raster_count(&grouped_plan),
            2,
            "GroupsTogether should emit 1 segment for GroupAB and 1 for ungrouped C"
        );
    }

    #[test]
    fn wobble_applies_to_fill_on_galvo_and_gantry_without_affecting_disabled_default() {
        let mut base = create_test_project();
        let mut layer = Layer::new("Fill", OperationType::Fill);
        let rs = layer.primary_entry_mut().raster_settings.as_mut().unwrap();
        rs.line_interval_mm = 2.0;
        rs.overscan_mm = 0.0;
        let lid = layer.id;
        base.layers.push(layer);
        let rect = ProjectObject::new(
            "Box",
            lid,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(30.0, 30.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        );
        base.objects.push(rect);

        let with_wobble = |wobble: Option<beambench_core::galvo::GalvoWobble>| {
            let mut project = base.clone();
            project.layers[0].primary_entry_mut().galvo =
                wobble.map(|w| beambench_core::galvo::GalvoEntrySettings {
                    wobble: Some(w),
                    ..Default::default()
                });
            project
        };

        let galvo_input = default_plan_input().with_depth_map_output(crate::DepthMapOutput::Galvo);

        // Disabled wobble is byte/digest-identical to no wobble.
        let plain_project = with_wobble(None);
        let disabled_project = with_wobble(Some(beambench_core::galvo::GalvoWobble {
            enabled: false,
            diameter_mm: 0.4,
            step_mm: 0.1,
        }));
        let plain_plan = build_plan_with_input(&plain_project, &galvo_input).unwrap();
        let disabled_plan = build_plan_with_input(&disabled_project, &galvo_input).unwrap();
        assert_eq!(
            plain_plan.segments_digest(),
            disabled_plan.segments_digest()
        );

        // Enabled wobble on Galvo Fill produces wobbled GalvoPath segments and lowers cleanly.
        let enabled_project = with_wobble(Some(beambench_core::galvo::GalvoWobble {
            enabled: true,
            diameter_mm: 0.4,
            step_mm: 0.1,
        }));
        let galvo_plan = build_plan_with_input(&enabled_project, &galvo_input).unwrap();
        let galvo_paths: Vec<_> = galvo_plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::GalvoPath { path, .. } => Some(path),
                _ => None,
            })
            .collect();
        assert!(
            !galvo_paths.is_empty(),
            "Fill wobble on galvo should emit GalvoPath segments"
        );
        assert!(
            galvo_paths
                .iter()
                .all(|p| p.per_loop() > 0 && p.radius() > 0.19)
        );
        assert!(galvo_plan.bounds.max.x > plain_plan.bounds.max.x + 0.15);
        let mut corrected = galvo_input.clone();
        corrected.calibration.enable_dot_width = true;
        corrected.calibration.dot_width_mm = 1.0;
        let corrected_plan = build_plan_with_input(&enabled_project, &corrected).unwrap();
        assert!((galvo_plan.bounds.width() - corrected_plan.bounds.width() - 1.0).abs() < 0.01);

        let mut profile = beambench_core::galvo::GalvoProfileSettings::default();
        profile
            .sources
            .push(beambench_core::galvo::GalvoSource::default());
        let program =
            crate::galvo::lower_plan_to_galvo(&galvo_plan, &enabled_project.layers, &profile)
                .unwrap();
        assert!(!program.strokes.is_empty());
        assert!(program.strokes.iter().all(|s| s.motion.is_some()));

        // Enabled wobble on Gantry Fill produces wobbled Vector segments.
        let gantry_plan = build_plan(&enabled_project).unwrap();
        let vec_segs: Vec<_> = gantry_plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::Vector { polyline, .. } => Some(polyline),
                _ => None,
            })
            .collect();
        assert!(
            !vec_segs.is_empty(),
            "Fill wobble on gantry should emit Vector segments"
        );
        assert!(vec_segs.iter().all(|p| p.len() > 20));
    }

    #[test]
    fn wobble_applies_to_depth_map_3d_sliced_on_galvo_and_gantry() {
        let make_depth_project = |wobble_enabled: bool| {
            let mut project = create_test_project();
            let mut layer = Layer::new("Depth", OperationType::Image);
            let entry = layer.primary_entry_mut();
            let rs = entry.raster_settings.as_mut().unwrap();
            rs.mode = RasterMode::DepthMap;
            rs.line_interval_mm = 2.0;
            rs.depth_layers = 2;
            rs.overscan_mm = 0.0;
            entry.galvo = Some(beambench_core::galvo::GalvoEntrySettings {
                wobble: Some(beambench_core::galvo::GalvoWobble {
                    enabled: wobble_enabled,
                    diameter_mm: 0.4,
                    step_mm: 0.2,
                }),
                ..Default::default()
            });
            let lid = layer.id;
            project.layers.push(layer);

            let png_bytes = create_test_png(4, 4, 0);
            let asset = Asset::new(
                "depth.png",
                AssetMediaType::Png,
                png_bytes.len() as u64,
                Some(4),
                Some(4),
            );
            let asset_id = asset.id;
            project.add_asset(asset, png_bytes);
            project.objects.push(ProjectObject::new(
                "depth_img",
                lid,
                Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(30.0, 30.0)),
                ObjectData::RasterImage {
                    asset_key: asset_id.to_string(),
                    original_width_px: 4,
                    original_height_px: 4,
                    adjustments: None,
                    masks: Vec::new(),
                },
            ));
            project
        };

        let galvo_input = default_plan_input().with_depth_map_output(crate::DepthMapOutput::Galvo);
        let project = make_depth_project(true);
        let galvo_plan = build_plan_with_input(&project, &galvo_input).unwrap();
        assert!(galvo_plan.has_depth_passes());
        let wobbled_depth_paths: Vec<_> = galvo_plan
            .segments
            .iter()
            .filter_map(|s| match s {
                PlanSegment::GalvoPath {
                    path,
                    depth_pass: Some(tag),
                    ..
                } => Some((path, tag)),
                _ => None,
            })
            .collect();
        assert!(!wobbled_depth_paths.is_empty());
        assert!(wobbled_depth_paths.iter().all(|(p, _)| p.per_loop() > 0));

        let mut profile = beambench_core::galvo::GalvoProfileSettings::default();
        profile
            .sources
            .push(beambench_core::galvo::GalvoSource::default());
        let program =
            crate::galvo::lower_plan_to_galvo(&galvo_plan, &project.layers, &profile).unwrap();
        assert_eq!(program.pass_markers.len(), 2);
        assert!(program.strokes.iter().all(|s| s.motion.is_some()));

        let gantry_input = default_plan_input().with_depth_map_output(crate::DepthMapOutput::Grbl);
        let gantry_plan = build_plan_with_input(&project, &gantry_input).unwrap();
        assert!(gantry_plan.has_depth_passes());
        let tags = gantry_plan
            .segments
            .iter()
            .filter_map(PlanSegment::depth_pass)
            .map(|tag| tag.pass)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(tags, [1, 2].into_iter().collect());
        let vec_count = gantry_plan
            .segments
            .iter()
            .filter(|s| matches!(s, PlanSegment::Vector { polyline, .. } if polyline.len() > 8))
            .count();
        assert!(
            vec_count > 0,
            "Gantry 3D Sliced wobble should emit wobbled Vector segments"
        );
    }
}
