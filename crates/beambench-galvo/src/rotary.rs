//! Galvo rotary (split-by-width) geometry for BSL and JCZ galvo controllers.
//!
//! Adapted from PiLight `crates/core/src/galvo_rotary.rs` (commit `1aed62f`),
//! Copyright (c) 2026 PiLight Developers, licensed under the MIT License.
//!
//! Because a galvo head cannot follow a rotating workpiece continuously, the
//! marking program is sliced into flat strips across the rotary surface axis
//! (`Y` when the object lies left-to-right in the field, `X` when
//! `front_to_back` is true). Each strip is shifted to the field centre and
//! marked flat, with the rotary stepper advancing by `turn` motor steps before
//! each strip. Before slicing, the program is rotated 180° about the field
//! centre and cut from bottom up so the marked surface rolls toward the front
//! where the operator can see it.

use beambench_common::geometry::Point2D;
use beambench_core::galvo::GalvoProfileSettings;
use beambench_core::machine_profile::{MachineProfile, RotaryType};
use beambench_planner::{GalvoProgram, GalvoStroke, GalvoStrokeKind};
use thiserror::Error;

/// Default strip width in millimetres when the profile does not specify one.
pub const DEFAULT_STRIP_WIDTH_MM: f64 = 5.0;
/// Minimum clamped strip width in millimetres.
pub const MIN_STRIP_WIDTH_MM: f64 = 0.5;
/// Maximum symmetric overlap between adjacent strips in millimetres.
pub const MAX_OVERLAP_MM: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum GalvoRotaryError {
    #[error("galvo rotary requires positive, finite field dimensions")]
    InvalidFieldDimensions,
    #[error("galvo rotary requires a positive, finite steps-per-rotation setting")]
    InvalidStepsPerRotation,
    #[error("galvo rotary requires a positive, finite roller or object diameter")]
    InvalidSurfaceDiameter,
    #[error("galvo rotary strip width must be finite and positive when set")]
    InvalidStripWidth,
    #[error("galvo rotary overlap must be finite and between 0 and 2 mm")]
    InvalidOverlap,
    #[error("galvo rotary max shape size must be finite and non-negative")]
    InvalidMaxShapeSize,
    #[error("the rotary job has nothing to mark")]
    EmptyProgram,
}

/// Configuration for split-by-width galvo rotary marking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GalvoRotaryConfig {
    pub field_width_mm: f64,
    pub field_height_mm: f64,
    pub strip_width_mm: f64,
    pub overlap_mm: f64,
    pub run_whole_shapes: bool,
    pub max_shape_size_mm: f64,
    pub front_to_back: bool,
    pub steps_per_rotation: f64,
    pub surface_per_rotation_mm: f64,
    pub is_roller: bool,
    pub reverse: bool,
}

/// Alias matching roadmap terminology for rotary strip-splitting configuration.
pub type SplitConfig = GalvoRotaryConfig;

impl GalvoRotaryConfig {
    /// Derive a validated galvo rotary configuration from a machine profile
    /// and its galvo field settings.
    pub fn from_profile(
        profile: &MachineProfile,
        settings: &GalvoProfileSettings,
    ) -> Result<Self, GalvoRotaryError> {
        if !(settings.field_width_mm.is_finite()
            && settings.field_width_mm > 0.0
            && settings.field_height_mm.is_finite()
            && settings.field_height_mm > 0.0)
        {
            return Err(GalvoRotaryError::InvalidFieldDimensions);
        }
        let steps_per_rotation = match profile.galvo_rotary_steps_per_rotation {
            Some(v) if v.is_finite() && v > 0.0 => v,
            Some(_) => return Err(GalvoRotaryError::InvalidStepsPerRotation),
            None => profile.galvo_rotary_steps_per_rotation_value(),
        };
        let surface_per_rotation_mm = profile
            .galvo_rotary_surface_per_rotation_mm()
            .ok_or(GalvoRotaryError::InvalidSurfaceDiameter)?;
        let strip_width_mm = match profile.galvo_rotary_strip_width_mm {
            Some(v) if v.is_finite() && v > 0.0 => v,
            Some(_) => return Err(GalvoRotaryError::InvalidStripWidth),
            None => DEFAULT_STRIP_WIDTH_MM,
        };
        if !(profile.galvo_rotary_overlap_mm.is_finite()
            && (0.0..=MAX_OVERLAP_MM).contains(&profile.galvo_rotary_overlap_mm))
        {
            return Err(GalvoRotaryError::InvalidOverlap);
        }
        if !(profile.galvo_rotary_max_shape_size_mm.is_finite()
            && profile.galvo_rotary_max_shape_size_mm >= 0.0)
        {
            return Err(GalvoRotaryError::InvalidMaxShapeSize);
        }
        Ok(Self {
            field_width_mm: settings.field_width_mm,
            field_height_mm: settings.field_height_mm,
            strip_width_mm,
            overlap_mm: profile.galvo_rotary_overlap_mm,
            run_whole_shapes: profile.galvo_rotary_run_whole_shapes,
            max_shape_size_mm: profile.galvo_rotary_max_shape_size_mm,
            front_to_back: profile.galvo_rotary_front_to_back_value(),
            steps_per_rotation,
            surface_per_rotation_mm,
            is_roller: matches!(profile.rotary_type, RotaryType::Roller),
            reverse: profile.rotary_reverse_direction,
        })
    }

    /// Field extent along the rotary slicing axis in millimetres.
    pub fn rotary_field_span_mm(&self) -> f64 {
        if self.front_to_back {
            self.field_width_mm
        } else {
            self.field_height_mm
        }
    }

    /// Effective strip width in millimetres, clamped to `0.5..=field`.
    pub fn effective_strip_width_mm(&self) -> f64 {
        let w = if self.strip_width_mm.is_finite() && self.strip_width_mm > 0.0 {
            self.strip_width_mm
        } else {
            DEFAULT_STRIP_WIDTH_MM
        };
        let field = self.rotary_field_span_mm();
        w.clamp(MIN_STRIP_WIDTH_MM, field.max(MIN_STRIP_WIDTH_MM))
    }

    /// Effective symmetric strip overlap in millimetres, clamped to `0.0..=2.0`
    /// and limited to one strip pitch and the remaining field span.
    pub fn effective_overlap_mm(&self) -> f64 {
        if !self.overlap_mm.is_finite() || self.overlap_mm <= 0.0 {
            return 0.0;
        }
        let max_by_field = (self.rotary_field_span_mm() - self.effective_strip_width_mm()).max(0.0);
        self.overlap_mm
            .clamp(0.0, MAX_OVERLAP_MM)
            .min(max_by_field)
            .min(self.effective_strip_width_mm())
    }

    /// Effective maximum discrete shape span along the rotary axis when
    /// `run_whole_shapes` is enabled (`<= 0.0` defaults to strip width).
    pub fn effective_max_shape_size_mm(&self) -> f64 {
        let raw = if self.max_shape_size_mm.is_finite() && self.max_shape_size_mm > 0.0 {
            self.max_shape_size_mm
        } else {
            self.effective_strip_width_mm()
        };
        raw.min(self.rotary_field_span_mm())
    }

    /// Motor steps per millimetre of workpiece surface, signed for turn
    /// direction. Rollers turn opposite to chucks; `reverse` flips either.
    pub fn steps_per_mm(&self) -> f64 {
        let k = self.steps_per_rotation / self.surface_per_rotation_mm.max(1e-9);
        if self.reverse != self.is_roller {
            -k
        } else {
            k
        }
    }
}

/// One rotary strip ready to compile and mark at the middle of the galvo field.
#[derive(Debug, Clone, PartialEq)]
pub struct GalvoRotaryStrip {
    /// Marking program already shifted to the field centre along the rotary axis.
    pub program: GalvoProgram,
    /// Relative motor steps to turn before marking this strip (0 for the first strip).
    pub turn: i64,
    /// 0-based index of this strip among the emitted non-empty strips.
    pub strip_index: usize,
}

/// Total relative motor steps turned across all strips. On clean job
/// completion, turning by `-total_turn(strips)` returns the rotary to origin.
pub fn total_turn(strips: &[GalvoRotaryStrip]) -> i64 {
    strips.iter().map(|s| s.turn).sum()
}

/// Estimated duration in seconds spent turning the rotary between strips and
/// returning to origin at the end (one full turn takes ~2.5 s at the default
/// rotary speed profile, plus a small per-strip start margin).
pub fn estimated_turn_secs(strips: &[GalvoRotaryStrip], steps_per_rotation: f64) -> f64 {
    let per_step = 2.5 / steps_per_rotation.max(1.0);
    let between: f64 = strips
        .iter()
        .map(|s| s.turn.unsigned_abs() as f64 * per_step + 0.4)
        .sum();
    let return_turn = total_turn(strips).unsigned_abs() as f64 * per_step;
    between + return_turn
}

/// Alias for [`split_galvo_program`].
pub fn split_for_rotary(
    program: &GalvoProgram,
    config: &GalvoRotaryConfig,
) -> Vec<GalvoRotaryStrip> {
    split_galvo_program(program, config)
}

/// Build a closed red-dot framing path in workspace millimetres (`[0, field_w]`
/// × `[0, field_h]`) that traces the rotary apex centerline and the active
/// strip window (`±strip_width/2` around the field centre).
///
/// `artwork_span` optionally supplies `(min, max)` along the non-rotary axis
/// (`X` when `!front_to_back`, `Y` when `front_to_back`); when absent or
/// degenerate, defaults to the central 80% of the field along that axis.
pub fn rotary_centerline_frame_points(
    config: &GalvoRotaryConfig,
    artwork_span: Option<(f64, f64)>,
) -> Vec<Point2D> {
    let fw = config.field_width_mm.max(1.0);
    let fh = config.field_height_mm.max(1.0);
    let cx = fw / 2.0;
    let cy = fh / 2.0;
    let hw = config.effective_strip_width_mm() / 2.0;

    let clamp_span = |limit: f64| -> (f64, f64) {
        if let Some((a, b)) = artwork_span
            && a.is_finite()
            && b.is_finite()
        {
            let lo = a.min(b).clamp(0.0, limit);
            let hi = a.max(b).clamp(0.0, limit);
            if hi - lo >= 1.0 {
                return (lo, hi);
            }
        }
        (limit * 0.1, limit * 0.9)
    };

    if config.front_to_back {
        let (y0, y1) = clamp_span(fh);
        let x_lo = (cx - hw).clamp(0.0, fw);
        let x_hi = (cx + hw).clamp(0.0, fw);
        vec![
            Point2D::new(cx, y0),
            Point2D::new(cx, y1),
            Point2D::new(x_lo, y1),
            Point2D::new(x_lo, y0),
            Point2D::new(x_hi, y0),
            Point2D::new(x_hi, y1),
            Point2D::new(cx, y1),
            Point2D::new(cx, y0),
        ]
    } else {
        let (x0, x1) = clamp_span(fw);
        let y_lo = (cy - hw).clamp(0.0, fh);
        let y_hi = (cy + hw).clamp(0.0, fh);
        vec![
            Point2D::new(x0, cy),
            Point2D::new(x1, cy),
            Point2D::new(x1, y_lo),
            Point2D::new(x0, y_lo),
            Point2D::new(x0, y_hi),
            Point2D::new(x1, y_hi),
            Point2D::new(x1, cy),
            Point2D::new(x0, cy),
        ]
    }
}

/// Split a galvo marking program into strips across the rotary surface axis.
///
/// Empty strips are skipped, with their step count accumulated into the next
/// non-empty strip's relative `turn`. Each emitted strip is shifted to the
/// centre of the galvo field along the rotary axis.
pub fn split_galvo_program(
    program: &GalvoProgram,
    config: &GalvoRotaryConfig,
) -> Vec<GalvoRotaryStrip> {
    let turned = half_turn_program(program, config.field_width_mm, config.field_height_mm);
    if config.front_to_back {
        let swapped = swap_program_axes(&turned);
        let mut strips = split_across_y(&swapped, config, config.field_width_mm / 2.0);
        for strip in &mut strips {
            strip.program = swap_program_axes(&strip.program);
        }
        strips
    } else {
        split_across_y(&turned, config, config.field_height_mm / 2.0)
    }
}

/// Rotate every stroke point 180° about the field centre `(field_w/2, field_h/2)`
/// (a half-turn, never a mirror) so the top of the design is sliced first from
/// the bottom up and rolls toward the front where the operator can see it.
fn half_turn_program(program: &GalvoProgram, field_w: f64, field_h: f64) -> GalvoProgram {
    transform_program(program, |p| Point2D::new(field_w - p.x, field_h - p.y))
}

/// Swap X and Y on every stroke point so a `front_to_back` object can be sliced
/// with the same Y-axis routine.
fn swap_program_axes(program: &GalvoProgram) -> GalvoProgram {
    transform_program(program, |p| Point2D::new(p.y, p.x))
}

fn transform_program(program: &GalvoProgram, map: impl Fn(Point2D) -> Point2D) -> GalvoProgram {
    let mut strokes = Vec::with_capacity(program.strokes.len());
    let mut smooth_points = Vec::with_capacity(program.strokes.len());
    for (idx, stroke) in program.strokes.iter().enumerate() {
        let flags = program
            .smooth_points
            .get(idx)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut pts = Vec::new();
        let mut smooth = Vec::new();
        for (p, is_smooth) in stroke.samples(flags) {
            pts.push(map(p));
            smooth.push(is_smooth);
        }
        strokes.push(GalvoStroke {
            kind: stroke.kind,
            z_offset_mm: stroke.z_offset_mm,
            focus_drop_mm: stroke.focus_drop_mm,
            points: pts,
            motion: None,
        });
        smooth_points.push(smooth);
    }
    GalvoProgram {
        params: program.params.clone(),
        strokes,
        pass_markers: Vec::new(),
        waits: Vec::new(),
        focus_step_problem: program.focus_step_problem.clone(),
        smooth_points,
        grayscale_ranges: Vec::new(),
    }
}

fn split_across_y(
    program: &GalvoProgram,
    config: &GalvoRotaryConfig,
    centre: f64,
) -> Vec<GalvoRotaryStrip> {
    let mut top = f64::INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    let mut has_mark_segment = false;

    for (idx, stroke) in program.strokes.iter().enumerate() {
        if !matches!(stroke.kind, GalvoStrokeKind::Mark { .. }) {
            continue;
        }
        let flags = program
            .smooth_points
            .get(idx)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut count = 0usize;
        for (p, _) in stroke.samples(flags) {
            if p.x.is_finite() && p.y.is_finite() {
                top = top.min(p.y);
                bottom = bottom.max(p.y);
                count += 1;
            }
        }
        if count >= 2 {
            has_mark_segment = true;
        }
    }

    if !has_mark_segment || !top.is_finite() || !bottom.is_finite() {
        return Vec::new();
    }

    let w = config.effective_strip_width_mm();
    let half_overlap = config.effective_overlap_mm() / 2.0;
    let field_span = config.rotary_field_span_mm();
    let max_whole_span = config.effective_max_shape_size_mm();
    let k = config.steps_per_mm();
    let n = (((bottom - top) / w).ceil() as usize).max(1);

    // Pre-assign discrete vector shapes kept intact when `run_whole_shapes` is on.
    // A stroke with non-zero rotary-axis span `<= max_whole_span` that fits inside
    // `[0, field_span]` when shifted to its owning strip is emitted whole in that
    // strip only rather than sliced across strip boundaries.
    let whole_owner: Vec<Option<usize>> = if config.run_whole_shapes {
        program
            .strokes
            .iter()
            .enumerate()
            .map(|(idx, stroke)| {
                if !matches!(stroke.kind, GalvoStrokeKind::Mark { .. }) {
                    return None;
                }
                let flags = program
                    .smooth_points
                    .get(idx)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let mut y_min = f64::INFINITY;
                let mut y_max = f64::NEG_INFINITY;
                let mut count = 0usize;
                for (p, _) in stroke.samples(flags) {
                    if p.x.is_finite() && p.y.is_finite() {
                        y_min = y_min.min(p.y);
                        y_max = y_max.max(p.y);
                        count += 1;
                    }
                }
                if count < 2 {
                    return None;
                }
                let span = y_max - y_min;
                if span <= 1e-6 || span > max_whole_span + 1e-9 {
                    return None;
                }
                let y_mid = 0.5 * (y_min + y_max);
                let owner = (((bottom - y_mid) / w).floor() as isize)
                    .clamp(0, n.saturating_sub(1) as isize) as usize;
                let a_owner = bottom - (owner + 1) as f64 * w;
                let shift_owner = centre - (a_owner + w / 2.0);
                if y_min + shift_owner >= -1e-6 && y_max + shift_owner <= field_span + 1e-6 {
                    Some(owner)
                } else {
                    None
                }
            })
            .collect()
    } else {
        vec![None; program.strokes.len()]
    };

    let mut out = Vec::new();
    let mut turned = 0_i64;

    for i in 0..n {
        // Nominal strip window `[a_nom, b_nom)`; the first strip includes the
        // bottom edge itself. Overlap extends the clipping window symmetrically
        // by `overlap_mm / 2` without changing the rotary step pitch `w`.
        let b_nom = if i == 0 {
            bottom + 1e-9
        } else {
            bottom - i as f64 * w
        };
        let a_nom = bottom - (i + 1) as f64 * w;
        let shift = centre - (a_nom + w / 2.0);

        let mut strip_strokes = Vec::new();
        let mut strip_smooth = Vec::new();

        for (idx, stroke) in program.strokes.iter().enumerate() {
            if !matches!(stroke.kind, GalvoStrokeKind::Mark { .. }) {
                continue;
            }
            let flags = program
                .smooth_points
                .get(idx)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if let Some(owner) = whole_owner[idx] {
                if owner == i {
                    let mut pts = Vec::new();
                    let mut smooth = Vec::new();
                    for (p, is_smooth) in stroke.samples(flags) {
                        pts.push(Point2D::new(p.x, p.y + shift));
                        smooth.push(is_smooth);
                    }
                    if pts.len() >= 2 {
                        if let Some(last) = smooth.last_mut() {
                            *last = false;
                        }
                        strip_strokes.push(GalvoStroke {
                            kind: stroke.kind,
                            z_offset_mm: stroke.z_offset_mm,
                            focus_drop_mm: stroke.focus_drop_mm,
                            points: pts,
                            motion: None,
                        });
                        strip_smooth.push(smooth);
                    }
                }
                continue;
            }
            clip_stroke(
                stroke,
                flags,
                (a_nom, b_nom),
                half_overlap,
                shift,
                &mut strip_strokes,
                &mut strip_smooth,
            );
        }

        if strip_strokes.is_empty() {
            continue;
        }

        let at = -(i as f64 * w * k).round() as i64;
        let strip_index = out.len();
        out.push(GalvoRotaryStrip {
            program: GalvoProgram {
                params: program.params.clone(),
                strokes: strip_strokes,
                pass_markers: Vec::new(),
                waits: Vec::new(),
                focus_step_problem: program.focus_step_problem.clone(),
                smooth_points: strip_smooth,
                grayscale_ranges: Vec::new(),
            },
            turn: at - turned,
            strip_index,
        });
        turned = at;
    }

    out
}

fn points_equal(a: Point2D, b: Point2D) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
}

/// Clip a single stroke to `a <= y < b`, shifting every emitted point in Y by
/// `shift`. Discontinuous pieces become separate [`GalvoStroke`] entries so
/// the galvo compiler emits a jump (laser off) before each piece.
fn clip_stroke(
    stroke: &GalvoStroke,
    flags: &[bool],
    nominal: (f64, f64),
    half_overlap: f64,
    shift: f64,
    out_strokes: &mut Vec<GalvoStroke>,
    out_smooth: &mut Vec<Vec<bool>>,
) {
    let (a, b) = (nominal.0 - half_overlap, nominal.1 + half_overlap);
    let mut samples = stroke.samples(flags);
    let Some((mut prev, _)) = samples.next() else {
        return;
    };

    let mut current_points: Vec<Point2D> = Vec::new();
    let mut current_smooth: Vec<bool> = Vec::new();

    let flush = |points: &mut Vec<Point2D>,
                 smooth: &mut Vec<bool>,
                 out_strokes: &mut Vec<GalvoStroke>,
                 out_smooth: &mut Vec<Vec<bool>>| {
        // Overlap extends a crossing stroke. It must never introduce an
        // isolated pass in a strip the original path did not touch.
        if points.len() >= 2
            && (half_overlap == 0.0
                || points
                    .windows(2)
                    .any(|pair| clip_segment(pair[0], pair[1], nominal.0, nominal.1).is_some()))
        {
            for point in points.iter_mut() {
                point.y += shift;
            }
            // The final endpoint of a stroke is never a smooth interior bend.
            if let Some(last) = smooth.last_mut() {
                *last = false;
            }
            out_strokes.push(GalvoStroke {
                kind: stroke.kind,
                z_offset_mm: stroke.z_offset_mm,
                focus_drop_mm: stroke.focus_drop_mm,
                points: std::mem::take(points),
                motion: None,
            });
            out_smooth.push(std::mem::take(smooth));
        } else {
            points.clear();
            smooth.clear();
        }
    };

    for (to, to_smooth) in samples {
        if let Some((cp, cq)) = clip_segment(prev, to, a, b) {
            let keep_q_smooth = to_smooth && points_equal(cq, to);

            let continues = current_points
                .last()
                .is_some_and(|last| points_equal(*last, cp));
            if continues {
                current_points.push(cq);
                current_smooth.push(keep_q_smooth);
            } else {
                flush(
                    &mut current_points,
                    &mut current_smooth,
                    out_strokes,
                    out_smooth,
                );
                current_points.push(cp);
                current_points.push(cq);
                current_smooth.push(false);
                current_smooth.push(keep_q_smooth);
            }
        } else {
            flush(
                &mut current_points,
                &mut current_smooth,
                out_strokes,
                out_smooth,
            );
        }
        prev = to;
    }

    flush(
        &mut current_points,
        &mut current_smooth,
        out_strokes,
        out_smooth,
    );
}

/// The portion of segment `p -> q` with `a <= y < b`, if any. A horizontal
/// segment belongs to the single strip containing its `y`.
fn clip_segment(p: Point2D, q: Point2D, a: f64, b: f64) -> Option<(Point2D, Point2D)> {
    let dy = q.y - p.y;
    if dy.abs() < 1e-12 {
        return (p.y >= a && p.y < b).then_some((p, q));
    }
    let t_at = |y: f64| (y - p.y) / dy;
    let (mut t0, mut t1) = if dy > 0.0 {
        (t_at(a), t_at(b))
    } else {
        (t_at(b), t_at(a))
    };
    t0 = t0.max(0.0);
    t1 = t1.min(1.0);
    if t1 - t0 <= 1e-12 {
        return None;
    }
    let at = |t: f64| Point2D::new(p.x + (q.x - p.x) * t, p.y + dy * t);
    Some((at(t0), at(t1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::galvo::GalvoTiming;
    use beambench_planner::GalvoMarkParams;

    fn test_config() -> GalvoRotaryConfig {
        GalvoRotaryConfig {
            field_width_mm: 140.0,
            field_height_mm: 140.0,
            strip_width_mm: 10.0,
            overlap_mm: 0.0,
            run_whole_shapes: false,
            max_shape_size_mm: 0.0,
            front_to_back: false,
            steps_per_rotation: 3200.0,
            surface_per_rotation_mm: 100.0, // 32 steps/mm
            is_roller: false,
            reverse: false,
        }
    }

    fn program_with_strokes(strokes: Vec<Vec<(f64, f64)>>) -> GalvoProgram {
        let params = vec![GalvoMarkParams {
            source_index: 0,
            power_percent: 50.0,
            speed_mm_min: 60_000.0,
            frequency_khz: 30.0,
            pulse_width_ns: None,
            timing: GalvoTiming::default(),
        }];
        let strokes = strokes
            .into_iter()
            .map(|pts| GalvoStroke {
                kind: GalvoStrokeKind::Mark { params_index: 0 },
                z_offset_mm: 0.0,
                focus_drop_mm: 0.0,
                points: pts.into_iter().map(|(x, y)| Point2D::new(x, y)).collect(),
                motion: None,
            })
            .collect();
        GalvoProgram {
            params,
            strokes,
            ..Default::default()
        }
    }

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "expected {a} ≈ {b}");
    }

    #[test]
    fn tall_line_is_cut_into_strips_centred_on_the_field() {
        // Vertical line 25 mm long from y=100..125 at x=50:
        // After 180° half-turn about (70, 70): x=90, y=40..15.
        // Cut from bottom (40) up in 10 mm strips: [30,40], [20,30], [10,20].
        let prog = program_with_strokes(vec![vec![(50.0, 100.0), (50.0, 125.0)]]);
        let strips = split_galvo_program(&prog, &test_config());
        assert_eq!(strips.len(), 3);

        let spans: Vec<(f64, f64)> = strips
            .iter()
            .map(|st| {
                let pts = &st.program.strokes[0].points;
                (pts[0].y, pts.last().unwrap().y)
            })
            .collect();
        approx(spans[0].0, 75.0);
        approx(spans[0].1, 65.0);
        approx(spans[1].0, 75.0);
        approx(spans[1].1, 65.0);
        approx(spans[2].0, 75.0);
        approx(spans[2].1, 70.0);

        assert_eq!(
            strips.iter().map(|s| s.turn).collect::<Vec<_>>(),
            vec![0, -320, -320]
        );
        assert_eq!(total_turn(&strips), -640);
        assert!(
            strips
                .iter()
                .flat_map(|s| s.program.strokes.iter())
                .flat_map(|st| st.points.iter())
                .all(|p| (p.x - 90.0).abs() < 1e-6)
        );
    }

    #[test]
    fn horizontal_rows_stay_whole_and_empty_strips_accumulate_their_turn() {
        let prog = program_with_strokes(vec![
            vec![(10.0, 0.0), (30.0, 0.0)],
            vec![(10.0, 35.0), (30.0, 35.0)],
        ]);
        let strips = split_galvo_program(&prog, &test_config());
        assert_eq!(strips.len(), 2);
        assert_eq!(strips[0].turn, 0);
        assert_eq!(strips[1].turn, -960); // 3 strips * 10 mm * 32 steps/mm
        let pts = &strips[1].program.strokes[0].points;
        approx(pts[0].x, 130.0);
        approx(pts[0].y, 70.0);
        approx(pts[1].x, 110.0);
        approx(pts[1].y, 70.0);
    }

    #[test]
    fn reverse_flips_direction_and_turns_sum_to_job_span() {
        let mut cfg = test_config();
        cfg.reverse = true;
        let prog = program_with_strokes(vec![vec![(0.0, 0.0), (0.0, 40.0)]]);
        let strips = split_galvo_program(&prog, &cfg);
        assert_eq!(strips.len(), 4);
        assert_eq!(strips[0].turn, 0);
        assert!(strips[1..].iter().all(|s| s.turn == 320));
        assert_eq!(total_turn(&strips), 960);
    }

    #[test]
    fn front_to_back_slices_along_x_via_axis_swap() {
        let mut cfg = test_config();
        cfg.front_to_back = true;
        cfg.field_width_mm = 120.0; // centre X = 60
        let prog = program_with_strokes(vec![vec![(100.0, 30.0), (125.0, 30.0)]]);
        let strips = split_galvo_program(&prog, &cfg);
        assert_eq!(strips.len(), 3);
        let pts = &strips[0].program.strokes[0].points;
        approx(pts[0].x, 65.0);
        approx(pts[0].y, 110.0);
        approx(pts[1].x, 55.0);
        approx(pts[1].y, 110.0);
        assert_eq!(strips[1].turn, -320);
        assert_eq!(strips[2].turn, -320);
    }

    #[test]
    fn roller_turns_opposite_to_chuck_and_uses_roller_circumference() {
        let mut profile = MachineProfile {
            rotary_enabled: true,
            rotary_type: RotaryType::Roller,
            rotary_roller_diameter_mm: 50.0 / std::f64::consts::PI, // 50 mm round => 64 steps/mm
            rotary_object_diameter_mm: 100.0 / std::f64::consts::PI,
            galvo_rotary_steps_per_rotation: Some(3200.0),
            galvo_rotary_strip_width_mm: Some(10.0),
            ..Default::default()
        };
        let settings = GalvoProfileSettings {
            field_width_mm: 140.0,
            field_height_mm: 140.0,
            ..Default::default()
        };
        let prog = program_with_strokes(vec![vec![(0.0, 0.0), (0.0, 15.0)]]);

        let roller_cfg = GalvoRotaryConfig::from_profile(&profile, &settings).unwrap();
        let roller_strips = split_galvo_program(&prog, &roller_cfg);
        assert_eq!(roller_strips[1].turn, 640);

        profile.rotary_type = RotaryType::Chuck;
        profile.galvo_rotary_steps_per_rotation = Some(6400.0);
        let chuck_cfg = GalvoRotaryConfig::from_profile(&profile, &settings).unwrap();
        let chuck_strips = split_galvo_program(&prog, &chuck_cfg);
        assert_eq!(chuck_strips[1].turn, -640);
    }

    #[test]
    fn discontinuous_piece_in_same_strip_becomes_separate_stroke_with_jump() {
        // A V-shape that dips out of strip 0 and comes back into strip 0 produces
        // two separate strokes so the compiler inserts a laser-off Jump between them.
        let prog = program_with_strokes(vec![vec![(20.0, 0.0), (40.0, 25.0), (60.0, 0.0)]]);
        let strips = split_galvo_program(&prog, &test_config());
        assert_eq!(strips[0].program.strokes.len(), 2);
        // Compiling strip 0 produces two Jump commands (one before each piece).
        let settings = GalvoProfileSettings {
            field_width_mm: 140.0,
            field_height_mm: 140.0,
            sources: vec![Default::default()],
            ..Default::default()
        };
        let list = crate::compile_galvo_program(
            &strips[0].program,
            &settings,
            &crate::GalvoCompileConfig::default(),
        )
        .unwrap();
        assert_eq!(list.jump_count(), 2);
        assert_eq!(list.mark_count(), 2);
    }

    #[test]
    fn strip_width_is_clamped_to_half_mm_through_field() {
        let mut cfg = test_config();
        cfg.strip_width_mm = 0.0;
        approx(cfg.effective_strip_width_mm(), DEFAULT_STRIP_WIDTH_MM);
        cfg.strip_width_mm = 0.1;
        approx(cfg.effective_strip_width_mm(), MIN_STRIP_WIDTH_MM);
        cfg.strip_width_mm = 500.0;
        approx(cfg.effective_strip_width_mm(), 140.0);
    }

    #[test]
    fn empty_or_trace_only_program_yields_no_strips() {
        let empty = GalvoProgram::default();
        assert!(split_galvo_program(&empty, &test_config()).is_empty());

        let trace_only = GalvoProgram {
            strokes: vec![GalvoStroke {
                kind: GalvoStrokeKind::Trace,
                z_offset_mm: 0.0,
                focus_drop_mm: 0.0,
                points: vec![Point2D::new(10.0, 10.0), Point2D::new(20.0, 40.0)],
                motion: None,
            }],
            ..Default::default()
        };
        assert!(split_galvo_program(&trace_only, &test_config()).is_empty());
    }

    #[test]
    fn turn_time_estimate_includes_strip_turns_and_return_to_origin() {
        let prog = program_with_strokes(vec![vec![(0.0, 0.0), (0.0, 25.0)]]);
        let strips = split_galvo_program(&prog, &test_config());
        let secs = estimated_turn_secs(&strips, 3200.0);
        // 3 strips (0, -320, -320) + return (+640) = 1280 steps * (2.5/3200) = 1.0s + 3*0.4 = 2.2s
        approx(secs, 2.2);
    }

    #[test]
    fn overlap_does_not_copy_isolated_rows_across_empty_strips() {
        for front_to_back in [false, true] {
            for run_whole_shapes in [false, true] {
                let mut cfg = test_config();
                cfg.front_to_back = front_to_back;
                cfg.run_whole_shapes = run_whole_shapes;
                let prog = program_with_strokes(
                    [15., 24.96, 40.]
                        .into_iter()
                        .map(|y| {
                            if front_to_back {
                                vec![(y, 10.), (y, 15.)]
                            } else {
                                vec![(10., y), (15., y)]
                            }
                        })
                        .collect(),
                );
                for pitch in [10., 0.5] {
                    cfg.strip_width_mm = pitch;
                    cfg.overlap_mm = 0.;
                    let expected = split_for_rotary(&prog, &cfg);
                    for overlap in [0.1, 0.15, 2.] {
                        cfg.overlap_mm = overlap;
                        assert!(cfg.effective_overlap_mm() <= pitch);
                        let strips = split_for_rotary(&prog, &cfg);
                        assert_eq!(strips.len(), expected.len());
                        assert_eq!(total_turn(&strips), total_turn(&expected));
                        assert_eq!(
                            strips
                                .iter()
                                .map(|s| s.program.strokes.len())
                                .sum::<usize>(),
                            3
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn overlap_does_not_add_a_pass_for_a_stroke_ending_at_a_seam() {
        let mut cfg = test_config();
        cfg.overlap_mm = 0.2;
        let prog = program_with_strokes(vec![
            vec![(10., 15.), (12., 25.)],
            vec![(12., 32.), (13., 35.)],
        ]);
        let strips = split_for_rotary(&prog, &cfg);
        assert_eq!(
            strips
                .iter()
                .map(|s| s.program.strokes.len())
                .sum::<usize>(),
            2
        );
    }

    #[test]
    fn symmetric_overlap_extends_adjacent_strip_windows_without_changing_step_pitch() {
        let mut cfg = test_config();
        cfg.overlap_mm = 0.2; // +0.1 mm on each side
        let prog = program_with_strokes(vec![vec![(50.0, 100.0), (50.0, 125.0)]]);
        let strips = split_for_rotary(&prog, &cfg);
        assert_eq!(strips.len(), 3);
        // Step pitch stays 10 mm * 32 = -320 steps per strip.
        assert_eq!(
            strips.iter().map(|s| s.turn).collect::<Vec<_>>(),
            vec![0, -320, -320]
        );
        // Strip 0 covers [30 - 0.1, 40] -> shifted to [64.9, 75.0].
        let p0 = &strips[0].program.strokes[0].points;
        approx(p0[0].y, 75.0);
        approx(p0[1].y, 64.9);
        // Strip 1 covers [20 - 0.1, 30 + 0.1] -> shifted to [64.9, 75.1].
        let p1 = &strips[1].program.strokes[0].points;
        approx(p1[0].y, 75.1);
        approx(p1[1].y, 64.9);
        // Strip 2 covers [15, 20 + 0.1] -> shifted to [70.0, 75.1].
        let p2 = &strips[2].program.strokes[0].points;
        approx(p2[0].y, 75.1);
        approx(p2[1].y, 70.0);
    }

    #[test]
    fn run_whole_shapes_keeps_small_straddling_vector_intact_and_slices_large_ones() {
        // After 180° half-turn about (70, 70):
        // - Tall reference line y=100..125 -> y=40..15 (span 25 mm -> sliced across 3 strips)
        // - Small 6 mm square at y=107..113 -> y=33..27 (straddles strip 0/1 boundary at y=30!)
        let small_square = vec![
            (30.0, 107.0),
            (36.0, 107.0),
            (36.0, 113.0),
            (30.0, 113.0),
            (30.0, 107.0),
        ];
        let prog = program_with_strokes(vec![vec![(50.0, 100.0), (50.0, 125.0)], small_square]);

        // Without run_whole_shapes: the small square is sliced across strip 0 and strip 1.
        let sliced = split_galvo_program(&prog, &test_config());
        assert!(sliced[0].program.strokes.len() >= 2);
        assert!(sliced[1].program.strokes.len() >= 2);

        // With run_whole_shapes (max 8 mm): the 6 mm square stays intact in one strip!
        let mut cfg = test_config();
        cfg.run_whole_shapes = true;
        cfg.max_shape_size_mm = 8.0;
        let whole = split_galvo_program(&prog, &cfg);
        let square_strokes: Vec<(usize, usize)> = whole
            .iter()
            .enumerate()
            .flat_map(|(si, strip)| {
                strip
                    .program
                    .strokes
                    .iter()
                    .filter(|st| st.points.len() == 5)
                    .map(move |st| (si, st.points.len()))
            })
            .collect();
        // Appears exactly once, intact with all 5 closed vertices, and never sliced.
        assert_eq!(square_strokes.len(), 1);
        assert_eq!(square_strokes[0].1, 5);
        // The tall 25 mm line (> 8 mm) is still sliced across all 3 strips.
        assert_eq!(whole.len(), 3);
        let total_strokes: usize = whole.iter().map(|s| s.program.strokes.len()).sum();
        assert_eq!(total_strokes, 4); // 3 line pieces + 1 intact square
    }

    #[test]
    fn from_profile_validates_overlap_and_max_shape_size() {
        let settings = GalvoProfileSettings {
            field_width_mm: 140.0,
            field_height_mm: 140.0,
            ..Default::default()
        };
        let mut profile = MachineProfile {
            rotary_enabled: true,
            galvo_rotary_overlap_mm: 2.5,
            ..Default::default()
        };
        assert_eq!(
            GalvoRotaryConfig::from_profile(&profile, &settings),
            Err(GalvoRotaryError::InvalidOverlap)
        );
        profile.galvo_rotary_overlap_mm = -0.1;
        assert_eq!(
            GalvoRotaryConfig::from_profile(&profile, &settings),
            Err(GalvoRotaryError::InvalidOverlap)
        );
        profile.galvo_rotary_overlap_mm = 0.1;
        profile.galvo_rotary_max_shape_size_mm = -1.0;
        assert_eq!(
            GalvoRotaryConfig::from_profile(&profile, &settings),
            Err(GalvoRotaryError::InvalidMaxShapeSize)
        );
        profile.galvo_rotary_run_whole_shapes = true;
        profile.galvo_rotary_max_shape_size_mm = 12.0;
        let cfg = GalvoRotaryConfig::from_profile(&profile, &settings).unwrap();
        approx(cfg.overlap_mm, 0.1);
        assert!(cfg.run_whole_shapes);
        approx(cfg.max_shape_size_mm, 12.0);
    }

    #[test]
    fn centerline_frame_traces_apex_and_strip_window_in_both_orientations() {
        let cfg = test_config(); // 140x140, strip 10 mm, !front_to_back -> cy=70, window y=65..75
        let pts = rotary_centerline_frame_points(&cfg, Some((20.0, 120.0)));
        assert_eq!(pts.first(), pts.last());
        assert!(
            pts.iter()
                .all(|p| p.x >= 20.0 - 1e-9 && p.x <= 120.0 + 1e-9)
        );
        assert!(pts.iter().all(|p| p.y >= 65.0 - 1e-9 && p.y <= 75.0 + 1e-9));
        // Includes apex centerline at y = 70.
        assert!(pts.iter().any(|p| (p.y - 70.0).abs() < 1e-9));

        let mut ftb = cfg;
        ftb.front_to_back = true;
        let ftb_pts = rotary_centerline_frame_points(&ftb, None);
        assert_eq!(ftb_pts.first(), ftb_pts.last());
        // Default 80% span along Y: 14..126; strip window X: 65..75; apex at x=70.
        assert!(
            ftb_pts
                .iter()
                .all(|p| p.x >= 65.0 - 1e-9 && p.x <= 75.0 + 1e-9)
        );
        assert!(
            ftb_pts
                .iter()
                .all(|p| p.y >= 14.0 - 1e-9 && p.y <= 126.0 + 1e-9)
        );
        assert!(ftb_pts.iter().any(|p| (p.x - 70.0).abs() < 1e-9));
    }
}
