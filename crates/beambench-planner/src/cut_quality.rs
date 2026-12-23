//! Controller-agnostic vector cut quality geometry:
//! - **Overcut**: extends closed vector loops past the start seam along the loop
//!   perimeter on the final pass so parts release cleanly without uncut nibs.
//! - **Lead-In / Lead-Out**: prepends/appends line or tangential circular-arc
//!   entry/exit segments on closed vector loops, auto-selecting the scrap side
//!   from outer-contour vs. inner-hole nesting parity.

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::path::Polyline;
use beambench_core::layer::VectorSettings;
use beambench_core::vector::offset::signed_area;

use crate::error::PlannerError;
use crate::optimize::{dedupe, inner_first};
use crate::plan::PlanWarning;

const EPS: f64 = 1e-9;
/// Safety ceiling on the total number of stationary dot pulses per planned job.
pub const MAX_DOTS_PER_JOB: usize = 250_000;
/// Target chord length for discretizing circular lead-in / lead-out arcs (mm).
const ARC_CHORD_MM: f64 = 0.25;
const MIN_ARC_STEPS: usize = 4;
const MAX_ARC_STEPS: usize = 48;

/// Normalized cut-quality parameters extracted from [`VectorSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutQualityConfig {
    pub overcut_mm: f64,
    pub lead_in_enabled: bool,
    pub lead_in_length_mm: f64,
    pub lead_in_angle_deg: f64,
    pub lead_in_arc: bool,
    pub lead_out_enabled: bool,
    pub lead_out_length_mm: f64,
    pub lead_out_angle_deg: f64,
    pub start_pause_ms: u32,
    pub end_pause_ms: u32,
    pub dot_mode_enabled: bool,
    pub dot_time_ms: f64,
    pub dot_spacing_mm: f64,
}

impl CutQualityConfig {
    pub fn from_vector_settings(settings: &VectorSettings) -> Self {
        Self {
            overcut_mm: settings.overcut_mm,
            lead_in_enabled: settings.lead_in_enabled,
            lead_in_length_mm: settings.lead_in_length_mm,
            lead_in_angle_deg: settings.lead_in_angle_deg,
            lead_in_arc: settings.lead_in_arc,
            lead_out_enabled: settings.lead_out_enabled,
            lead_out_length_mm: settings.lead_out_length_mm,
            lead_out_angle_deg: settings.lead_out_angle_deg,
            start_pause_ms: settings.start_pause_ms,
            end_pause_ms: settings.end_pause_ms,
            dot_mode_enabled: settings.dot_mode_enabled,
            dot_time_ms: settings.dot_time_ms,
            dot_spacing_mm: settings.dot_spacing_mm,
        }
    }

    pub fn has_active_lead_in(&self) -> bool {
        self.lead_in_enabled && self.lead_in_length_mm > EPS
    }

    pub fn has_active_lead_out(&self) -> bool {
        self.lead_out_enabled && self.lead_out_length_mm > EPS
    }

    pub fn has_geometry_effect(&self, is_final_pass: bool) -> bool {
        (is_final_pass && self.overcut_mm > EPS)
            || self.has_active_lead_in()
            || self.has_active_lead_out()
    }
}

/// Resample a polyline (open or closed) into evenly spaced dot positions at
/// `dot_spacing_mm` arc-length intervals.
///
/// Decrements `remaining_budget` for every emitted dot and fails closed with
/// `PlannerError::InvalidSettings` when the job dot budget is exceeded.
pub fn resample_polyline_to_dots(
    points: &[Point2D],
    closed: bool,
    dot_spacing_mm: f64,
    remaining_budget: &mut usize,
) -> Result<Vec<Point2D>, PlannerError> {
    if !dot_spacing_mm.is_finite() || dot_spacing_mm <= EPS {
        return Err(PlannerError::InvalidSettings(
            "Dot spacing must be finite and greater than zero.".to_string(),
        ));
    }
    if points.is_empty() {
        return Ok(Vec::new());
    }

    let mut dots = Vec::new();
    let push_dot = |dots: &mut Vec<Point2D>,
                    pt: Point2D,
                    budget: &mut usize|
     -> Result<(), PlannerError> {
        if *budget == 0 {
            return Err(PlannerError::InvalidSettings(format!(
                "Dot Mode exceeds the maximum limit of {MAX_DOTS_PER_JOB} dots per job. Increase Dot Spacing or reduce artwork size."
            )));
        }
        *budget -= 1;
        dots.push(pt);
        Ok(())
    };

    let first = points[0];
    push_dot(&mut dots, first, remaining_budget)?;

    if points.len() < 2 {
        return Ok(dots);
    }

    let needs_closing_edge = closed && points.last().unwrap().distance_to(&first) > EPS;
    let mut dist_since_last = 0.0;

    let edge_iter = points
        .windows(2)
        .map(|w| (w[0], w[1]))
        .chain(needs_closing_edge.then_some((*points.last().unwrap(), first)));

    for (a, b) in edge_iter {
        let edge_len = a.distance_to(&b);
        if !edge_len.is_finite() || edge_len <= EPS {
            continue;
        }
        let mut cursor = 0.0;
        while dist_since_last + (edge_len - cursor) >= dot_spacing_mm - 1e-9 {
            let step = (dot_spacing_mm - dist_since_last).max(0.0);
            cursor = (cursor + step).min(edge_len);
            let t = (cursor / edge_len).clamp(0.0, 1.0);
            let pt = Point2D::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            // Avoid double-firing on top of the starting dot at the end of a closed loop.
            if closed && pt.distance_to(&first) <= 1e-6 {
                dist_since_last = 0.0;
                continue;
            }
            push_dot(&mut dots, pt, remaining_budget)?;
            dist_since_last = 0.0;
        }
        dist_since_last += (edge_len - cursor).max(0.0);
    }

    Ok(dots)
}

/// Validate cut-quality settings before vector toolpath generation.
pub fn validate_cut_quality(settings: &VectorSettings) -> Result<(), PlannerError> {
    settings
        .validate_cut_quality()
        .map_err(PlannerError::InvalidSettings)
}

/// Compute whether each polyline in `polylines` is an inner hole (`depth % 2 == 1`)
/// versus an outer contour (`depth % 2 == 0`).
///
/// Only closed polylines participate as containers or holes. Duplicate containers
/// are deduplicated so identical stacked contours never flip a hole's parity.
pub fn compute_hole_parity(polylines: &[&Polyline]) -> Vec<bool> {
    let bounds: Vec<Option<Bounds>> = polylines
        .iter()
        .map(|poly| polyline_bounds(&poly.points))
        .collect();
    let abs_areas: Vec<f64> = polylines
        .iter()
        .map(|poly| {
            if poly.closed && poly.points.len() >= 3 {
                signed_area(&poly.points).abs()
            } else {
                0.0
            }
        })
        .collect();

    polylines
        .iter()
        .enumerate()
        .map(|(i, poly)| {
            if !poly.closed || poly.points.len() < 3 {
                return false;
            }
            let Some(inner_bounds) = bounds[i] else {
                return false;
            };
            let mut containers: Vec<usize> = Vec::new();
            for (j, outer) in polylines.iter().enumerate() {
                if i == j || !outer.closed || outer.points.len() < 3 {
                    continue;
                }
                if abs_areas[j] <= abs_areas[i] + EPS {
                    continue;
                }
                let Some(outer_bounds) = bounds[j] else {
                    continue;
                };
                if outer_bounds.min.x > inner_bounds.min.x
                    || outer_bounds.min.y > inner_bounds.min.y
                    || outer_bounds.max.x < inner_bounds.max.x
                    || outer_bounds.max.y < inner_bounds.max.y
                {
                    continue;
                }
                if !inner_first::polyline_contains(&outer.points, &poly.points) {
                    continue;
                }
                if containers.iter().any(|&k| {
                    dedupe::near_duplicate(&polylines[k].points, true, &outer.points, true, 0.0)
                }) {
                    continue;
                }
                containers.push(j);
            }
            containers.len() % 2 == 1
        })
        .collect()
}

/// Apply Overcut, Lead-In, and Lead-Out to a closed contour polyline.
///
/// Returns `Some(expanded_open_polyline)` when at least one geometric feature
/// modified the loop (the caller must set `closed = false` because the closing
/// edge is now explicit). Returns `None` when no geometry change applies.
pub fn apply_cut_quality_to_contour(
    points: &[Point2D],
    is_hole: bool,
    config: &CutQualityConfig,
    is_final_pass: bool,
    warn_outside_bed: Option<(f64, f64)>,
    warnings: &mut Vec<PlanWarning>,
    object_label: &str,
) -> Option<Vec<Point2D>> {
    if !config.has_geometry_effect(is_final_pass) {
        return None;
    }

    let ring = normalize_closed_ring(points);
    if ring.len() < 3 {
        return None;
    }
    let area = signed_area(&ring);
    if !area.is_finite() || area.abs() <= EPS {
        return None;
    }
    let area_sign = area.signum();

    // If lead-in is enabled, pick the seam: prefer ring[0], or if a sharp
    // convex corner (typically on an inner hole) pushes the lead-in onto the
    // part side, shift the seam cleanly to the midpoint of the first edge.
    let (working_ring, lead_in_points) = if config.has_active_lead_in() {
        build_best_lead_in(&ring, area_sign, is_hole, config, warnings, object_label)
    } else {
        (ring, Vec::new())
    };

    // Build explicit closed traversal [v0, v1, ..., v_{n-1}, v0]
    let mut contour = Vec::with_capacity(working_ring.len() + 1);
    contour.extend_from_slice(&working_ring);
    contour.push(working_ring[0]);

    // Apply overcut on the final pass: continue forward along the loop perimeter past v0.
    let effective_overcut = if is_final_pass && config.overcut_mm > EPS {
        config.overcut_mm
    } else {
        0.0
    };
    if effective_overcut > EPS {
        append_overcut(&working_ring, effective_overcut, &mut contour);
    }

    // Apply lead-out from the final point of the cut (either seam or overcut end).
    let lead_out_points = if config.has_active_lead_out() {
        build_lead_out(
            &working_ring,
            &contour,
            area_sign,
            is_hole,
            config,
            warnings,
            object_label,
        )
    } else {
        Vec::new()
    };

    // Check if generated lead-in / lead-out extends past workspace bounds.
    if let Some((bed_w, bed_h)) = warn_outside_bed {
        let out_of_bounds = lead_in_points
            .iter()
            .chain(lead_out_points.iter())
            .any(|pt| pt.x < -1e-6 || pt.y < -1e-6 || pt.x > bed_w + 1e-6 || pt.y > bed_h + 1e-6);
        if out_of_bounds {
            warnings.push(PlanWarning {
                message: format!(
                    "Lead-in/out for '{object_label}' extends outside the {bed_w:.1} x {bed_h:.1} mm workspace bounds."
                ),
            });
        }
    }

    // Assemble final continuous open polyline: [lead_in..., contour..., lead_out...]
    let mut result =
        Vec::with_capacity(lead_in_points.len() + contour.len() + lead_out_points.len());
    result.extend(lead_in_points);
    result.extend(contour);
    result.extend(lead_out_points);

    Some(result)
}

/// Remove consecutive duplicate points and trailing closing duplicate so `ring`
/// contains the unique ordered polygon vertices `[v0, v1, ..., v_{n-1}]`.
fn normalize_closed_ring(points: &[Point2D]) -> Vec<Point2D> {
    let mut ring: Vec<Point2D> = Vec::with_capacity(points.len());
    for &pt in points {
        if ring.last().is_none_or(|prev| prev.distance_to(&pt) > EPS) {
            ring.push(pt);
        }
    }
    if ring.len() > 1 && ring.first().unwrap().distance_to(ring.last().unwrap()) <= EPS {
        ring.pop();
    }
    ring
}

fn polyline_bounds(points: &[Point2D]) -> Option<Bounds> {
    let first = *points.first()?;
    let mut min = first;
    let mut max = first;
    for &pt in &points[1..] {
        min.x = min.x.min(pt.x);
        min.y = min.y.min(pt.y);
        max.x = max.x.max(pt.x);
        max.y = max.y.max(pt.y);
    }
    Some(Bounds::new(min, max))
}

fn unit_vector(from: Point2D, to: Point2D) -> Option<(f64, f64)> {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let len = dx.hypot(dy);
    if len <= EPS {
        None
    } else {
        Some((dx / len, dy / len))
    }
}

/// Scrap-side unit normal for an edge with unit tangent `t`, polygon `area_sign`,
/// and `is_hole` parity.
///
/// With `signed_area > 0`:
/// - right normal `(t.y, -t.x)` points outward (scrap for outer contours)
/// - left normal `(-t.y, t.x)` points inward (scrap for inner holes)
///
/// With `signed_area < 0`, outward and inward swap.
fn scrap_normal(tangent: (f64, f64), area_sign: f64, is_hole: bool) -> (f64, f64) {
    let use_inward = is_hole;
    let use_left = (area_sign > 0.0) == use_inward;
    if use_left {
        (-tangent.1, tangent.0)
    } else {
        (tangent.1, -tangent.0)
    }
}

/// Generate lead-in points ending strictly BEFORE `seam` (caller appends `seam`).
fn generate_lead_in_geometry(
    seam: Point2D,
    tangent: (f64, f64),
    normal: (f64, f64),
    length_mm: f64,
    angle_deg: f64,
    arc: bool,
) -> Vec<Point2D> {
    let angle = angle_deg.to_radians();
    if !arc {
        // Approach seam from behind `tangent`, tilted by `angle` into `normal`.
        let dx = -angle.cos() * tangent.0 + angle.sin() * normal.0;
        let dy = -angle.cos() * tangent.1 + angle.sin() * normal.1;
        let start = Point2D::new(seam.x + dx * length_mm, seam.y + dy * length_mm);
        return vec![start];
    }

    // Circular arc of arc-length `length_mm` and sweep `angle` arriving tangentially
    // along `tangent` at `seam`, curving from the `normal` (scrap) side.
    let radius = length_mm / angle;
    let cx = seam.x + radius * normal.0;
    let cy = seam.y + radius * normal.1;
    let steps = ((length_mm / ARC_CHORD_MM).ceil() as usize).clamp(MIN_ARC_STEPS, MAX_ARC_STEPS);
    let mut pts = Vec::with_capacity(steps);
    for i in 0..steps {
        let phi = angle * (1.0 - (i as f64) / (steps as f64));
        let cos_p = phi.cos();
        let sin_p = phi.sin();
        let px = cx - radius * (cos_p * normal.0 + sin_p * tangent.0);
        let py = cy - radius * (cos_p * normal.1 + sin_p * tangent.1);
        pts.push(Point2D::new(px, py));
    }
    pts
}

/// Generate lead-out points starting strictly AFTER `end_pt` (caller already has `end_pt`).
fn generate_lead_out_geometry(
    end_pt: Point2D,
    tangent: (f64, f64),
    normal: (f64, f64),
    length_mm: f64,
    angle_deg: f64,
    arc: bool,
) -> Vec<Point2D> {
    let angle = angle_deg.to_radians();
    if !arc {
        let dx = angle.cos() * tangent.0 + angle.sin() * normal.0;
        let dy = angle.cos() * tangent.1 + angle.sin() * normal.1;
        let end = Point2D::new(end_pt.x + dx * length_mm, end_pt.y + dy * length_mm);
        return vec![end];
    }

    let radius = length_mm / angle;
    let cx = end_pt.x + radius * normal.0;
    let cy = end_pt.y + radius * normal.1;
    let steps = ((length_mm / ARC_CHORD_MM).ceil() as usize).clamp(MIN_ARC_STEPS, MAX_ARC_STEPS);
    let mut pts = Vec::with_capacity(steps);
    for i in 1..=steps {
        let phi = angle * (i as f64) / (steps as f64);
        let cos_p = phi.cos();
        let sin_p = phi.sin();
        let px = cx - radius * (cos_p * normal.0 - sin_p * tangent.0);
        let py = cy - radius * (cos_p * normal.1 - sin_p * tangent.1);
        pts.push(Point2D::new(px, py));
    }
    pts
}

fn point_in_ring(pt: Point2D, ring: &[Point2D]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (ring[i].x, ring[i].y);
        let (xj, yj) = (ring[j].x, ring[j].y);
        if ((yi > pt.y) != (yj > pt.y)) && (pt.x < (xj - xi) * (pt.y - yi) / (yj - yi) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn segments_intersect_strict(a1: Point2D, a2: Point2D, b1: Point2D, b2: Point2D) -> bool {
    let rx = a2.x - a1.x;
    let ry = a2.y - a1.y;
    let sx = b2.x - b1.x;
    let sy = b2.y - b1.y;
    let denom = rx * sy - ry * sx;
    if denom.abs() < 1e-12 {
        return false;
    }
    let dx = b1.x - a1.x;
    let dy = b1.y - a1.y;
    let t = (dx * sy - dy * sx) / denom;
    let u = (dx * ry - dy * rx) / denom;
    t > EPS && t < 1.0 - EPS && u > EPS && u < 1.0 - EPS
}

/// True when every point of `lead_pts` lies on the expected scrap side of `ring`
/// and no segment of the lead path crosses any edge of `ring`.
fn lead_is_cleanly_on_scrap_side(
    lead_pts: &[Point2D],
    attach: Point2D,
    is_lead_in: bool,
    ring: &[Point2D],
    is_hole: bool,
) -> bool {
    if lead_pts.is_empty() {
        return true;
    }
    // Check all lead points sit on the scrap side (`inside == is_hole`).
    if !lead_pts
        .iter()
        .all(|&pt| point_in_ring(pt, ring) == is_hole)
    {
        return false;
    }
    // Check no lead segment crosses any edge of the ring.
    let mut full: Vec<Point2D> = Vec::with_capacity(lead_pts.len() + 1);
    if is_lead_in {
        full.extend_from_slice(lead_pts);
        full.push(attach);
    } else {
        full.push(attach);
        full.extend_from_slice(lead_pts);
    }
    let n = ring.len();
    for seg in full.windows(2) {
        for i in 0..n {
            let e1 = ring[i];
            let e2 = ring[(i + 1) % n];
            if segments_intersect_strict(seg[0], seg[1], e1, e2) {
                return false;
            }
        }
    }
    true
}

/// Rotate a ring so it starts at the midpoint of edge `edge_idx -> (edge_idx + 1) % n`.
fn ring_starting_at_edge_midpoint(ring: &[Point2D], edge_idx: usize) -> Vec<Point2D> {
    let n = ring.len();
    let a = ring[edge_idx];
    let b = ring[(edge_idx + 1) % n];
    let mid = Point2D::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    let mut out = Vec::with_capacity(n + 1);
    out.push(mid);
    for step in 1..=n {
        out.push(ring[(edge_idx + step) % n]);
    }
    out
}

fn build_best_lead_in(
    ring: &[Point2D],
    area_sign: f64,
    is_hole: bool,
    config: &CutQualityConfig,
    warnings: &mut Vec<PlanWarning>,
    object_label: &str,
) -> (Vec<Point2D>, Vec<Point2D>) {
    // Attempt 1: attach at the existing seam ring[0].
    if let Some(tangent) = unit_vector(ring[0], ring[1]) {
        let normal = scrap_normal(tangent, area_sign, is_hole);
        let candidate = generate_lead_in_geometry(
            ring[0],
            tangent,
            normal,
            config.lead_in_length_mm,
            config.lead_in_angle_deg,
            config.lead_in_arc,
        );
        if lead_is_cleanly_on_scrap_side(&candidate, ring[0], true, ring, is_hole) {
            return (ring.to_vec(), candidate);
        }
    }

    // Attempt 2: try the midpoint of the longest / first viable edge so convex
    // corners (especially on inner holes) never push the pierce into the part.
    let n = ring.len();
    let mut edge_indices: Vec<usize> = (0..n).collect();
    edge_indices.sort_by(|&a, &b| {
        let la = ring[a].distance_to(&ring[(a + 1) % n]);
        let lb = ring[b].distance_to(&ring[(b + 1) % n]);
        lb.total_cmp(&la)
    });

    for &edge_idx in &edge_indices {
        let rotated = ring_starting_at_edge_midpoint(ring, edge_idx);
        let Some(tangent) = unit_vector(rotated[0], rotated[1]) else {
            continue;
        };
        let normal = scrap_normal(tangent, area_sign, is_hole);
        let candidate = generate_lead_in_geometry(
            rotated[0],
            tangent,
            normal,
            config.lead_in_length_mm,
            config.lead_in_angle_deg,
            config.lead_in_arc,
        );
        if lead_is_cleanly_on_scrap_side(&candidate, rotated[0], true, ring, is_hole) {
            return (rotated, candidate);
        }
    }

    // Fallback: emit lead-in at the original seam (or longest-edge midpoint) and
    // warn the operator that the contour is too tight for the configured length.
    let fallback_ring = ring.to_vec();
    let fallback = unit_vector(fallback_ring[0], fallback_ring[1])
        .map(|tangent| {
            let normal = scrap_normal(tangent, area_sign, is_hole);
            generate_lead_in_geometry(
                fallback_ring[0],
                tangent,
                normal,
                config.lead_in_length_mm,
                config.lead_in_angle_deg,
                config.lead_in_arc,
            )
        })
        .unwrap_or_default();

    warnings.push(PlanWarning {
        message: format!(
            "Lead-in ({:.2} mm) for '{object_label}' could not stay completely on the scrap side; consider reducing lead-in length.",
            config.lead_in_length_mm
        ),
    });

    (fallback_ring, fallback)
}

fn build_lead_out(
    working_ring: &[Point2D],
    contour: &[Point2D],
    area_sign: f64,
    is_hole: bool,
    config: &CutQualityConfig,
    warnings: &mut Vec<PlanWarning>,
    object_label: &str,
) -> Vec<Point2D> {
    if contour.len() < 2 {
        return Vec::new();
    }
    let end_pt = *contour.last().unwrap();
    let Some(tangent) = contour
        .iter()
        .rev()
        .skip(1)
        .find_map(|&prev| unit_vector(prev, end_pt))
    else {
        return Vec::new();
    };
    let normal = scrap_normal(tangent, area_sign, is_hole);
    let candidate = generate_lead_out_geometry(
        end_pt,
        tangent,
        normal,
        config.lead_out_length_mm,
        config.lead_out_angle_deg,
        config.lead_in_arc,
    );
    if !lead_is_cleanly_on_scrap_side(&candidate, end_pt, false, working_ring, is_hole) {
        warnings.push(PlanWarning {
            message: format!(
                "Lead-out ({:.2} mm) for '{object_label}' could not stay completely on the scrap side; consider reducing lead-out length.",
                config.lead_out_length_mm
            ),
        });
    }
    candidate
}

/// Walk forward along `working_ring`'s closed perimeter from `working_ring[0]`
/// for `overcut_mm` (capped at one full perimeter), appending vertices to `out`.
fn append_overcut(working_ring: &[Point2D], overcut_mm: f64, out: &mut Vec<Point2D>) {
    let n = working_ring.len();
    if n < 2 || overcut_mm <= EPS {
        return;
    }
    let perimeter: f64 = (0..n)
        .map(|i| working_ring[i].distance_to(&working_ring[(i + 1) % n]))
        .sum();
    if perimeter <= EPS {
        return;
    }
    let mut remaining = overcut_mm.min(perimeter);
    for i in 0..n {
        let a = working_ring[i];
        let b = working_ring[(i + 1) % n];
        let edge_len = a.distance_to(&b);
        if edge_len <= EPS {
            continue;
        }
        if remaining >= edge_len - EPS {
            out.push(b);
            remaining -= edge_len;
            if remaining <= EPS {
                break;
            }
        } else {
            let t = remaining / edge_len;
            out.push(Point2D::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, size: f64, cw: bool) -> Polyline {
        let mut pts = vec![
            Point2D::new(x, y),
            Point2D::new(x + size, y),
            Point2D::new(x + size, y + size),
            Point2D::new(x, y + size),
        ];
        if cw {
            pts.reverse();
        }
        Polyline {
            points: pts,
            closed: true,
        }
    }

    fn path_len(points: &[Point2D]) -> f64 {
        points.windows(2).map(|w| w[0].distance_to(&w[1])).sum()
    }

    #[test]
    fn overcut_extends_closed_loop_past_seam_on_final_pass_only() {
        let sq = square(10.0, 10.0, 20.0, false);
        let cfg = CutQualityConfig {
            overcut_mm: 3.5,
            lead_in_enabled: false,
            lead_in_length_mm: 0.0,
            lead_in_angle_deg: 45.0,
            lead_in_arc: false,
            lead_out_enabled: false,
            lead_out_length_mm: 0.0,
            lead_out_angle_deg: 45.0,
            start_pause_ms: 0,
            end_pause_ms: 0,
            dot_mode_enabled: false,
            dot_time_ms: 1.0,
            dot_spacing_mm: 0.5,
        };
        let mut warnings = Vec::new();
        assert!(
            apply_cut_quality_to_contour(&sq.points, false, &cfg, false, None, &mut warnings, "sq")
                .is_none()
        );

        let expanded =
            apply_cut_quality_to_contour(&sq.points, false, &cfg, true, None, &mut warnings, "sq")
                .expect("final pass should apply overcut");

        assert!(warnings.is_empty());
        // Original perimeter = 80 mm; with 3.5 mm overcut -> 83.5 mm.
        assert!((path_len(&expanded) - 83.5).abs() < 1e-6);
        assert_eq!(expanded.first(), Some(&Point2D::new(10.0, 10.0)));
        assert!((expanded.last().unwrap().x - 13.5).abs() < 1e-6);
        assert!((expanded.last().unwrap().y - 10.0).abs() < 1e-6);
    }

    #[test]
    fn overcut_wraps_across_corner_and_caps_at_perimeter() {
        let sq = square(0.0, 0.0, 2.0, false); // perimeter = 8 mm
        let cfg = CutQualityConfig {
            overcut_mm: 5.0, // wraps around 2 corners: 2 + 2 + 1
            lead_in_enabled: false,
            lead_in_length_mm: 0.0,
            lead_in_angle_deg: 45.0,
            lead_in_arc: false,
            lead_out_enabled: false,
            lead_out_length_mm: 0.0,
            lead_out_angle_deg: 45.0,
            start_pause_ms: 0,
            end_pause_ms: 0,
            dot_mode_enabled: false,
            dot_time_ms: 1.0,
            dot_spacing_mm: 0.5,
        };
        let mut warnings = Vec::new();
        let expanded =
            apply_cut_quality_to_contour(&sq.points, false, &cfg, true, None, &mut warnings, "sq")
                .unwrap();
        assert!((path_len(&expanded) - 13.0).abs() < 1e-6);
        assert!((expanded.last().unwrap().x - 1.0).abs() < 1e-6);
        assert!((expanded.last().unwrap().y - 2.0).abs() < 1e-6);

        // Overcut larger than perimeter caps cleanly at one extra perimeter.
        let cfg_cap = CutQualityConfig {
            overcut_mm: 10.0,
            ..cfg
        };
        let capped = apply_cut_quality_to_contour(
            &sq.points,
            false,
            &cfg_cap,
            true,
            None,
            &mut warnings,
            "sq",
        )
        .unwrap();
        assert!((path_len(&capped) - 16.0).abs() < 1e-6);
    }

    #[test]
    fn lead_in_selects_scrap_side_for_outer_and_inner_hole_regardless_of_winding() {
        for cw in [false, true] {
            let outer = square(10.0, 10.0, 80.0, cw);
            let hole = square(30.0, 30.0, 40.0, cw);
            let refs = vec![&outer, &hole];
            let parity = compute_hole_parity(&refs);
            assert_eq!(parity, vec![false, true], "cw={cw}");

            let cfg = CutQualityConfig {
                overcut_mm: 0.0,
                lead_in_enabled: true,
                lead_in_length_mm: 4.0,
                lead_in_angle_deg: 45.0,
                lead_in_arc: false,
                lead_out_enabled: true,
                lead_out_length_mm: 4.0,
                lead_out_angle_deg: 45.0,
                start_pause_ms: 0,
                end_pause_ms: 0,
                dot_mode_enabled: false,
                dot_time_ms: 1.0,
                dot_spacing_mm: 0.5,
            };

            let mut warnings = Vec::new();
            let outer_cut = apply_cut_quality_to_contour(
                &outer.points,
                parity[0],
                &cfg,
                true,
                Some((200.0, 200.0)),
                &mut warnings,
                "outer",
            )
            .unwrap();
            let hole_cut = apply_cut_quality_to_contour(
                &hole.points,
                parity[1],
                &cfg,
                true,
                Some((200.0, 200.0)),
                &mut warnings,
                "hole",
            )
            .unwrap();

            assert!(warnings.is_empty(), "cw={cw}, warnings={warnings:?}");
            // Outer contour: lead-in start & lead-out end must lie OUTSIDE outer square.
            assert!(
                !point_in_ring(outer_cut[0], &outer.points),
                "outer lead-in must be outside (cw={cw}): {:?}",
                outer_cut[0]
            );
            assert!(
                !point_in_ring(*outer_cut.last().unwrap(), &outer.points),
                "outer lead-out must be outside (cw={cw}): {:?}",
                outer_cut.last()
            );
            // Inner hole: lead-in start & lead-out end must lie INSIDE hole square.
            assert!(
                point_in_ring(hole_cut[0], &hole.points),
                "hole lead-in must be inside hole (cw={cw}): {:?}",
                hole_cut[0]
            );
            assert!(
                point_in_ring(*hole_cut.last().unwrap(), &hole.points),
                "hole lead-out must be inside hole (cw={cw}): {:?}",
                hole_cut.last()
            );
        }
    }

    #[test]
    fn arc_lead_in_arrives_tangentially_with_expected_length() {
        let outer = square(20.0, 20.0, 40.0, false);
        let cfg = CutQualityConfig {
            overcut_mm: 0.0,
            lead_in_enabled: true,
            lead_in_length_mm: 5.0,
            lead_in_angle_deg: 90.0,
            lead_in_arc: true,
            lead_out_enabled: false,
            lead_out_length_mm: 0.0,
            lead_out_angle_deg: 45.0,
            start_pause_ms: 0,
            end_pause_ms: 0,
            dot_mode_enabled: false,
            dot_time_ms: 1.0,
            dot_spacing_mm: 0.5,
        };
        let mut warnings = Vec::new();
        let expanded = apply_cut_quality_to_contour(
            &outer.points,
            false,
            &cfg,
            true,
            Some((200.0, 200.0)),
            &mut warnings,
            "outer",
        )
        .unwrap();
        assert!(warnings.is_empty());
        // Arc should produce multiple points before the contour seam.
        assert!(expanded.len() > outer.points.len() + 3);
        // Total length should be perimeter (160) + chord-approximated arc (~5.0 mm).
        let extra = path_len(&expanded) - 160.0;
        assert!((extra - 5.0).abs() < 0.05, "arc extra length was {extra}");
        // Entry point must be outside the outer contour.
        assert!(!point_in_ring(expanded[0], &outer.points));
    }

    #[test]
    fn warns_when_lead_in_exceeds_workspace_bounds_or_tiny_hole() {
        let near_edge = square(1.0, 1.0, 20.0, false);
        let cfg = CutQualityConfig {
            overcut_mm: 0.0,
            lead_in_enabled: true,
            lead_in_length_mm: 5.0,
            lead_in_angle_deg: 45.0,
            lead_in_arc: false,
            lead_out_enabled: false,
            lead_out_length_mm: 0.0,
            lead_out_angle_deg: 45.0,
            start_pause_ms: 0,
            end_pause_ms: 0,
            dot_mode_enabled: false,
            dot_time_ms: 1.0,
            dot_spacing_mm: 0.5,
        };
        let mut warnings = Vec::new();
        let expanded = apply_cut_quality_to_contour(
            &near_edge.points,
            false,
            &cfg,
            true,
            Some((100.0, 100.0)),
            &mut warnings,
            "edge",
        )
        .unwrap();
        assert!(expanded[0].x < 0.0 || expanded[0].y < 0.0);
        assert!(
            warnings
                .iter()
                .any(|w| w.message.contains("workspace bounds")),
            "expected bounds warning, got {warnings:?}"
        );

        let tiny_hole = square(40.0, 40.0, 2.0, false);
        let mut hole_warnings = Vec::new();
        let _ = apply_cut_quality_to_contour(
            &tiny_hole.points,
            true,
            &cfg,
            true,
            None,
            &mut hole_warnings,
            "tiny-hole",
        )
        .unwrap();
        assert!(
            hole_warnings
                .iter()
                .any(|w| w.message.contains("scrap side")),
            "expected scrap-side warning for tiny hole, got {hole_warnings:?}"
        );
    }

    #[test]
    fn dot_resampling_handles_open_and_closed_paths_and_budget_cap() {
        let mut budget = MAX_DOTS_PER_JOB;
        let open = vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)];
        let dots = resample_polyline_to_dots(&open, false, 2.0, &mut budget).unwrap();
        assert_eq!(dots.len(), 6);
        assert_eq!(dots[0], Point2D::new(0.0, 0.0));
        assert!((dots[5].x - 10.0).abs() < 1e-9);
        assert_eq!(budget, MAX_DOTS_PER_JOB - 6);

        // Closed 10x10 square (perimeter 40 mm) at 1 mm spacing -> 40 dots (no duplicate at seam).
        let sq = square(0.0, 0.0, 10.0, false);
        let mut sq_budget = MAX_DOTS_PER_JOB;
        let sq_dots = resample_polyline_to_dots(&sq.points, true, 1.0, &mut sq_budget).unwrap();
        assert_eq!(sq_dots.len(), 40);
        assert_eq!(sq_dots[0], Point2D::new(0.0, 0.0));
        assert!(sq_dots.last().unwrap().distance_to(&sq_dots[0]) > 0.9);

        // Exceeding remaining dot budget fails closed.
        let mut tiny_budget = 3;
        let err = resample_polyline_to_dots(&open, false, 1.0, &mut tiny_budget).unwrap_err();
        assert!(matches!(err, PlannerError::InvalidSettings(_)));
    }
}
