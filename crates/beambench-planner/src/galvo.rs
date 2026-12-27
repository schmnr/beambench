//! Lowering of an execution plan into a program for a galvo marking machine.
//!
//! A galvo head has no gantry: mirrors jump between marks almost instantly,
//! so travel moves, overscan and ramping have no meaning. This pass keeps the
//! existing plan untouched and derives a separate, millimetre-space program
//! from it: mark strokes with their laser parameters, and trace strokes that
//! only move the framing pointer.
//!
//! Limits are checked here and a job that breaks one is refused. Nothing is
//! clamped, because a silently changed frequency, pulse width or power is not
//! what the operator asked for.

use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::galvo::{
    GalvoEntrySettings, GalvoProfileSettings, GalvoSettingsError, GalvoTiming,
};
use beambench_core::layer::Layer;
use thiserror::Error;

use crate::plan::{
    DepthPassTag, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, Scanline,
    raster_local_to_world,
};

/// Laser parameters shared by one or more mark strokes.
#[derive(Debug, Clone, PartialEq)]
pub struct GalvoMarkParams {
    /// Index into the profile's source list.
    pub source_index: usize,
    pub power_percent: f64,
    pub speed_mm_min: f64,
    pub frequency_khz: f64,
    /// `None` when the source's pulse width cannot be changed.
    pub pulse_width_ns: Option<u32>,
    pub timing: GalvoTiming,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GalvoStrokeKind {
    /// The laser marks along the stroke with `params[params_index]`.
    Mark { params_index: usize },
    /// Independent positions. Never interpolate a marked line between them.
    Dots { params_index: usize, ticks: u32 },
    /// The mirrors follow the stroke with the laser off, for framing.
    Trace,
}

/// A connected path. The mirrors jump to the first point with the laser off.
#[derive(Debug, Clone, PartialEq)]
pub struct GalvoStroke {
    pub kind: GalvoStrokeKind,
    /// Requested cut-entry Z offset relative to the job's focus reference.
    pub z_offset_mm: f64,
    /// How far below the job's starting focus this stroke is marked, for a
    /// layer that steps the focus between rounds. 0 without a focus step.
    pub focus_drop_mm: f64,
    /// Inline strokes use points. Scheduled contours use motion instead.
    pub points: Vec<Point2D>,
    pub motion: Option<Box<MotionStroke>>,
}

/// A contour after ordering. Smooth points are told from corners before the
/// cylinder warp. Splitting a chord must never introduce a corner delay.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionStroke {
    pub path: crate::wobble::MotionPath,
    pub(crate) cylinder: Option<crate::CylinderWarp>,
    /// Whether smooth points were looked for.
    curves: bool,
    flags: std::sync::Arc<Vec<bool>>,
}

impl MotionStroke {
    /// Geometry and smoothing are shared within one lowered program.
    pub fn identity(&self) -> impl Eq + std::hash::Hash + use<> {
        (
            self.path.identity(),
            self.cylinder.map(|w| w.projection_key()),
            self.curves,
            std::sync::Arc::as_ptr(&self.flags) as usize,
        )
    }
    pub fn samples(&self) -> impl Iterator<Item = (Point2D, bool)> + '_ {
        let mut input = self.path.points().enumerate().peekable();
        let mut previous = None;
        let mut pending = Vec::new();
        let mut added = Vec::new();
        std::iter::from_fn(move || {
            if let Some(p) = pending.pop() {
                return Some(p);
            }
            let (i, p) = input.next()?;
            let smooth = if self.curves && self.path.per_loop() > 0 {
                match (previous, input.peek()) {
                    (Some(a), Some((_, c))) => curves::smooth_loop(a, p, *c),
                    _ => false,
                }
            } else {
                self.flags.get(i).copied().unwrap_or(false)
            };
            let from = previous.replace(p);
            if let Some(warp) = self.cylinder {
                if let Some(a) = from {
                    warp.insert_samples(a, p, &mut added);
                }
                pending.push((warp.map(p), smooth));
                pending.extend(added.drain(..).rev().map(|p| (p, true)));
                pending.pop()
            } else {
                Some((p, smooth))
            }
        })
    }
}
impl GalvoStroke {
    pub fn samples<'a>(&'a self, flags: &'a [bool]) -> impl Iterator<Item = (Point2D, bool)> + 'a {
        let inline = if self.motion.is_some() {
            &[][..]
        } else {
            self.points.as_slice()
        };
        inline
            .iter()
            .enumerate()
            .map(|(i, &p)| (p, flags.get(i).copied().unwrap_or(false)))
            .chain(self.motion.iter().flat_map(|motion| motion.samples()))
    }
}

/// Where one pass of a sliced depth engraving starts, so a running job can
/// report which pass it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalvoPassMarker {
    pub pass: u32,
    pub total: u32,
    /// Which repeat of the layer the pass belongs to, when it runs more than once.
    pub round: Option<beambench_common::DepthRound>,
    /// Index into `GalvoProgram::strokes` of the first stroke of the pass.
    pub first_stroke: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GalvoProgram {
    pub params: Vec<GalvoMarkParams>,
    pub strokes: Vec<GalvoStroke>,
    /// One marker per sliced depth pass, in stroke order. Cleanup passes
    /// belong to the pass they follow and add none.
    pub pass_markers: Vec<GalvoPassMarker>,
    /// Waits with the beam off, in stroke order. A wait is tied to a place
    /// between strokes, not to a stroke, so it still happens when a stroke
    /// next to it turns out too small to mark.
    pub waits: Vec<GalvoWait>,
    /// Why a layer's focus step was left out of `strokes`, for a laser that
    /// would have followed it. Lasers without a focus lift ignore the step
    /// and this with it.
    pub focus_step_problem: Option<String>,
    /// Interior points that bend a line without forming a corner. The outer
    /// index is the stroke and the inner index the point. Missing flags are false.
    pub smooth_points: Vec<Vec<bool>>,
    /// Stroke ranges of individual grayscale rasters, before BSL power normalization.
    pub grayscale_ranges: Vec<std::ops::Range<usize>>,
}

/// Hold still with the beam off before a stroke starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GalvoWait {
    /// Index into `GalvoProgram::strokes` of the stroke the wait comes
    /// before. Equal to the number of strokes for a wait that ends the job.
    pub before_stroke: usize,
    pub seconds: f64,
}

impl GalvoProgram {
    /// Add a wait before the next stroke to be pushed.
    fn wait_here(&mut self, seconds: f64) {
        if seconds <= 0.0 {
            return;
        }
        let before_stroke = self.strokes.len();
        match self.waits.last_mut() {
            Some(last) if last.before_stroke == before_stroke => last.seconds += seconds,
            _ => self.waits.push(GalvoWait {
                before_stroke,
                seconds,
            }),
        }
    }

    /// Seconds of waiting due before stroke `index`: pass the number of
    /// strokes for the waits that end the job.
    pub fn wait_before(&self, index: usize) -> f64 {
        self.waits
            .iter()
            .filter(|wait| wait.before_stroke == index)
            .map(|wait| wait.seconds)
            .sum()
    }

    /// All the time the job spends waiting, in seconds.
    pub fn total_wait_secs(&self) -> f64 {
        self.waits.iter().map(|wait| wait.seconds).sum()
    }

    /// Bounds of every point the mirrors visit.
    pub fn bounds(&self) -> Option<Bounds> {
        let mut warped = std::collections::HashSet::new();
        self.strokes
            .iter()
            .filter_map(|stroke| {
                if let Some(motion) = &stroke.motion {
                    if motion.cylinder.is_none() {
                        return Some(motion.path.bounds());
                    }
                    // Projection adds samples, so measure each placed contour once.
                    if !warped.insert(motion.identity()) {
                        return None;
                    }
                }
                stroke
                    .samples(&[])
                    .map(|(p, _)| Bounds::new(p, p))
                    .reduce(|a, b| a.union(&b))
            })
            .reduce(|a, b| a.union(&b))
    }

    /// Whether a point was added to bend a line and is no corner.
    pub fn is_smooth(&self, stroke: usize, point: usize) -> bool {
        self.smooth_points
            .get(stroke)
            .and_then(|points| points.get(point))
            .copied()
            .unwrap_or(false)
    }

    pub fn has_marks(&self) -> bool {
        self.strokes.iter().any(|stroke| {
            matches!(
                stroke.kind,
                GalvoStrokeKind::Mark { .. } | GalvoStrokeKind::Dots { .. }
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum GalvoPlanError {
    #[error(transparent)]
    Settings(#[from] GalvoSettingsError),
    #[error("the machine profile has no laser source to mark with")]
    NoSources,
    #[error("layer `{layer_id}` is not in the project")]
    MissingLayer { layer_id: String },
    #[error("cut settings `{cut_entry_id}` are not on layer `{layer_id}`")]
    MissingCutEntry {
        layer_id: String,
        cut_entry_id: String,
    },
    #[error("layer `{layer_id}` uses laser source `{source_id}`, which this machine does not have")]
    UnknownSource { layer_id: String, source_id: String },
    #[error(
        "layer `{layer_id}` asks for {requested_khz} kHz, but source `{source_id}` accepts {min_khz} to {max_khz} kHz"
    )]
    FrequencyOutOfRange {
        layer_id: String,
        source_id: String,
        requested_khz: f64,
        min_khz: f64,
        max_khz: f64,
    },
    #[error(
        "layer `{layer_id}` asks for a {requested_ns} ns pulse width, which source `{source_id}` does not offer"
    )]
    PulseWidthNotAllowed {
        layer_id: String,
        source_id: String,
        requested_ns: u32,
    },
    #[error(
        "layer `{layer_id}` asks for {requested_percent} % power, but source `{source_id}` is limited to {max_percent} %"
    )]
    PowerAboveSourceLimit {
        layer_id: String,
        source_id: String,
        requested_percent: f64,
        max_percent: f64,
    },
    #[error("layer `{layer_id}` has a power value that is not valid")]
    InvalidPower { layer_id: String },
    #[error("layer `{layer_id}` has a speed that is not valid")]
    InvalidSpeed { layer_id: String },
    #[error("layer `{layer_id}` has a non-finite Z offset")]
    InvalidZOffset { layer_id: String },
    #[error("layer `{layer_id}` is a grayscale image, which galvo output does not support yet")]
    GrayscaleRasterUnsupported { layer_id: String },
    #[error("the grayscale image exceeds the galvo command limit")]
    GrayscaleStrokeLimit,
    #[error("layer `{layer_id}` uses perforation, which galvo output does not support")]
    PerforationUnsupported { layer_id: String },
    #[error("layer `{layer_id}` uses Dot Mode, which galvo output does not support")]
    DotModeUnsupported { layer_id: String },
    #[error("JCZ dot time must be 0.1 to 5000 ms in steps of 0.01 ms")]
    InvalidDotTime,
    #[error("the plan contains a `{segment}` step that galvo output does not support")]
    UnsupportedSegment { segment: &'static str },
    #[error("the plan contains a coordinate that is not a number")]
    InvalidCoordinate,
}

/// Derive a galvo program from a plan. `layers` supplies the galvo settings of
/// each cut entry the plan refers to.
pub fn lower_plan_to_galvo(
    plan: &ExecutionPlan,
    layers: &[Layer],
    settings: &GalvoProfileSettings,
) -> Result<GalvoProgram, GalvoPlanError> {
    lower_plan(plan, layers, settings, None, 0, None, false)
}

/// Lower tonal spans for a backend that can plan a change in power between
/// them. Bound the expansion before allocating a stroke for each transition.
pub fn lower_plan_to_galvo_with_grayscale(
    plan: &ExecutionPlan,
    layers: &[Layer],
    settings: &GalvoProfileSettings,
    max_strokes: usize,
) -> Result<GalvoProgram, GalvoPlanError> {
    lower_plan(plan, layers, settings, Some(max_strokes), 0, None, false)
}

/// Lower grayscale tonal spans quantized into `buckets` power levels (e.g. 64
/// for JCZ boards), collapsing adjacent pixels in the same bucket into one
/// stroke to keep command counts bounded.
pub fn lower_plan_to_galvo_with_grayscale_buckets(
    plan: &ExecutionPlan,
    project: &beambench_core::Project,
    settings: &GalvoProfileSettings,
    max_strokes: usize,
    buckets: u8,
) -> Result<GalvoProgram, GalvoPlanError> {
    let curves = curves::Curves::new(project);
    lower_plan(
        plan,
        &project.layers,
        settings,
        Some(max_strokes),
        buckets,
        Some(&curves),
        false,
    )
}

/// JCZ list cards have a finite, controller-timed point exposure command.
/// Other galvo backends still require continuous paths.
pub fn lower_plan_to_jcz(
    plan: &ExecutionPlan,
    project: &beambench_core::Project,
    settings: &GalvoProfileSettings,
    max_strokes: usize,
    buckets: u8,
) -> Result<GalvoProgram, GalvoPlanError> {
    let curves = curves::Curves::new(project);
    lower_plan(
        plan,
        &project.layers,
        settings,
        Some(max_strokes),
        buckets,
        Some(&curves),
        true,
    )
}

mod curves;

/// Lower BSL artwork while the original objects and entry settings are
/// available to distinguish curve samples from polygon vertices.
pub fn lower_plan_to_bsl(
    plan: &ExecutionPlan,
    project: &beambench_core::Project,
    settings: &GalvoProfileSettings,
    max_strokes: usize,
) -> Result<GalvoProgram, GalvoPlanError> {
    let curves = curves::Curves::new(project);
    lower_plan(
        plan,
        &project.layers,
        settings,
        Some(max_strokes),
        0,
        Some(&curves),
        false,
    )
}

/// How far below its starting focus each plan segment is marked: a layer may
/// step the focus after every round of its global passes, and a sliced depth
/// sub-layer after every pass.
struct FocusSteps {
    /// By layer id: the layer's focus step per round.
    rounds: std::collections::HashMap<String, f64>,
    /// By layer id and cut entry id: the focus step per sliced pass.
    passes: std::collections::HashMap<(String, String), f64>,
}

impl FocusSteps {
    /// The steps of every layer whose focus can be followed, and the reason
    /// the first one that cannot be was left without any.
    fn new(plan: &ExecutionPlan, layers: &[Layer]) -> (Self, Option<String>) {
        let mut steps = Self {
            rounds: std::collections::HashMap::new(),
            passes: std::collections::HashMap::new(),
        };
        let mut problem = None;
        for layer in layers {
            let id = layer.id.to_string();
            let layer_marked = plan
                .segments
                .iter()
                .any(|segment| segment_layer(segment) == Some(id.as_str()));
            let entry_sliced = |entry: &str| {
                plan.segments.iter().any(|segment| {
                    matches!(
                        segment,
                        PlanSegment::Raster {
                            layer_id,
                            cut_entry_id,
                            depth_pass: Some(_),
                            ..
                        } | PlanSegment::GalvoPath {
                            layer_id,
                            cut_entry_id,
                            depth_pass: Some(_),
                            ..
                        } if *layer_id == id && cut_entry_id == entry
                    )
                })
            };
            let round_step = if layer.global_passes > 1 {
                layer.focus_step_mm
            } else {
                0.0
            };
            // Sliced sub-layers the plan engraves, with a step of their own.
            let sliced: Vec<_> = layer
                .entries
                .iter()
                .filter_map(|entry| {
                    let settings = entry.raster_settings.as_ref()?;
                    (settings.depth_focus_step_mm != 0.0 && entry_sliced(&entry.id.to_string()))
                        .then_some((entry.id.to_string(), settings))
                })
                .collect();
            if (round_step == 0.0 || !layer_marked) && sliced.is_empty() {
                continue;
            }
            let furthest_pass = sliced
                .iter()
                .map(|(_, settings)| settings.depth_focus_drop_mm(settings.depth_pass_total()))
                .fold(0.0, f64::max);
            let refused = beambench_core::validate_focus_step(round_step)
                .and_then(|()| {
                    sliced.iter().try_for_each(|(_, settings)| {
                        beambench_core::validate_focus_step(settings.depth_focus_step_mm)
                    })
                })
                .and_then(|()| {
                    beambench_core::validate_focus_total(
                        beambench_core::focus_drop_mm(
                            round_step,
                            layer.global_passes.saturating_sub(1),
                        ) + furthest_pass,
                    )
                });
            if let Err(reason) = refused {
                problem.get_or_insert(reason);
                continue;
            }
            if round_step != 0.0 {
                steps.rounds.insert(id.clone(), round_step);
            }
            for (entry, settings) in sliced {
                steps
                    .passes
                    .insert((id.clone(), entry), settings.depth_focus_step_mm);
            }
        }
        (steps, problem)
    }

    /// The focus drop of `segment`.
    fn drop_mm(&self, segment: &PlanSegment) -> f64 {
        let Some(layer_id) = segment_layer(segment) else {
            return 0.0;
        };
        let round = self.rounds.get(layer_id).map_or(0.0, |step| {
            beambench_core::focus_drop_mm(*step, segment.wait().round)
        });
        let pass = match segment {
            PlanSegment::Raster {
                cut_entry_id,
                depth_pass: Some(tag),
                ..
            }
            | PlanSegment::GalvoPath {
                cut_entry_id,
                depth_pass: Some(tag),
                ..
            } if !self.passes.is_empty() => self
                .passes
                .get(&(layer_id.to_string(), cut_entry_id.clone()))
                .map_or(0.0, |step| {
                    beambench_core::focus_drop_mm(*step, tag.pass.saturating_sub(1))
                }),
            _ => 0.0,
        };
        round + pass
    }
}

fn segment_layer(segment: &PlanSegment) -> Option<&str> {
    match segment {
        PlanSegment::GalvoPath { layer_id, .. }
        | PlanSegment::Vector { layer_id, .. }
        | PlanSegment::Dot { layer_id, .. }
        | PlanSegment::Raster { layer_id, .. } => Some(layer_id),
        _ => None,
    }
}

fn lower_plan(
    plan: &ExecutionPlan,
    layers: &[Layer],
    settings: &GalvoProfileSettings,
    grayscale_stroke_limit: Option<usize>,
    grayscale_buckets: u8,
    curves: Option<&curves::Curves>,
    point_exposure: bool,
) -> Result<GalvoProgram, GalvoPlanError> {
    settings.validate()?;
    let mut program = GalvoProgram::default();
    // The wait after a segment is placed once its strokes are known, at the
    // top of the next turn: an arm below may leave early.
    let mut wait_after_previous = 0.0;
    let (focus_steps, focus_step_problem) = FocusSteps::new(plan, layers);
    program.focus_step_problem = focus_step_problem;

    let mut curve_flags = std::collections::HashMap::new();
    for segment in &plan.segments {
        let focus_drop_mm = focus_steps.drop_mm(segment);
        program.wait_here(wait_after_previous);
        let wait = segment.wait();
        program.wait_here(wait.before_s);
        wait_after_previous = wait.after_s;
        match segment {
            // Jumps between strokes are implicit and cost almost nothing.
            PlanSegment::Travel { .. } => {}
            PlanSegment::GalvoPath {
                path,
                layer_id,
                cut_entry_id,
                source_object_id,
                power_percent,
                speed_mm_min,
                depth_pass,
                ..
            } => {
                if *power_percent == 0. {
                    continue;
                }
                let (params_index, z_offset_mm) = mark_params(
                    &mut program,
                    layers,
                    settings,
                    layer_id,
                    cut_entry_id,
                    *power_percent,
                    *speed_mm_min,
                    depth_pass.is_some_and(|tag| tag.cleanup),
                )?;
                let first_stroke = program.strokes.len();
                let flags = curve_flags
                    .entry((path.identity(), layer_id, source_object_id, cut_entry_id))
                    .or_insert_with(|| {
                        let mut temp = GalvoProgram::default();
                        if let Some(curves) = curves
                            && path.per_loop() == 0
                        {
                            curves.flag(
                                &mut temp,
                                &path.points().collect::<Vec<_>>(),
                                source_object_id.as_deref(),
                                layer_id,
                                cut_entry_id,
                            );
                        }
                        std::sync::Arc::new(temp.smooth_points.pop().unwrap_or_default())
                    })
                    .clone();
                let motion = MotionStroke {
                    path: path.clone(),
                    cylinder: None,
                    curves: curves.is_some(),
                    flags,
                };
                program.strokes.push(GalvoStroke {
                    motion: Some(Box::new(motion)),
                    points: Vec::new(),
                    kind: GalvoStrokeKind::Mark { params_index },
                    z_offset_mm,
                    focus_drop_mm,
                });
                if let Some(DepthPassTag {
                    pass,
                    total,
                    cleanup: false,
                    round,
                    ..
                }) = *depth_pass
                {
                    let already_marked = program.pass_markers.last().is_some_and(|marker| {
                        marker.pass == pass && marker.total == total && marker.round == round
                    });
                    if !already_marked {
                        program.pass_markers.push(GalvoPassMarker {
                            pass,
                            total,
                            round,
                            first_stroke,
                        });
                    }
                }
            }
            PlanSegment::Vector {
                polyline,
                closed,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                source_object_id,
                perforation_enabled,
                ..
            } => {
                if *perforation_enabled {
                    return Err(GalvoPlanError::PerforationUnsupported {
                        layer_id: layer_id.clone(),
                    });
                }
                check_points(polyline)?;
                if polyline.len() < 2 || *power_percent == 0.0 {
                    continue;
                }
                let (params_index, z_offset_mm) = mark_params(
                    &mut program,
                    layers,
                    settings,
                    layer_id,
                    cut_entry_id,
                    *power_percent,
                    *speed_mm_min,
                    false,
                )?;
                let mut points = polyline.clone();
                if *closed && points.last() != points.first() {
                    points.push(points[0]);
                }
                if let Some(curves) = curves {
                    points.dedup();
                    if points.len() < 2 {
                        continue;
                    }
                    curves.flag(
                        &mut program,
                        &points,
                        source_object_id.as_deref(),
                        layer_id,
                        cut_entry_id,
                    );
                }
                program.strokes.push(GalvoStroke {
                    motion: None,
                    kind: GalvoStrokeKind::Mark { params_index },
                    z_offset_mm,
                    focus_drop_mm,
                    points,
                });
            }
            PlanSegment::Dot {
                layer_id,
                cut_entry_id,
                points,
                dot_time_ms,
                power_percent,
                speed_mm_min,
                ..
            } if point_exposure => {
                check_points(points)?;
                let ticks = dot_time_ms * 100.;
                if !(beambench_core::layer::DOT_TIME_MIN_MS
                    ..=beambench_core::layer::DOT_TIME_MAX_MS)
                    .contains(dot_time_ms)
                    || (ticks.round() - ticks).abs() > 1e-7
                {
                    return Err(GalvoPlanError::InvalidDotTime);
                }
                if points.is_empty() || *power_percent == 0. {
                    continue;
                }
                let (params_index, z_offset_mm) = mark_params(
                    &mut program,
                    layers,
                    settings,
                    layer_id,
                    cut_entry_id,
                    *power_percent,
                    *speed_mm_min,
                    false,
                )?;
                program.strokes.push(GalvoStroke {
                    kind: GalvoStrokeKind::Dots {
                        params_index,
                        ticks: ticks.round() as u32,
                    },
                    points: points.clone(),
                    motion: None,
                    z_offset_mm,
                    focus_drop_mm,
                });
            }
            PlanSegment::Dot { layer_id, .. } => {
                return Err(GalvoPlanError::DotModeUnsupported {
                    layer_id: layer_id.clone(),
                });
            }
            PlanSegment::Raster {
                scanlines,
                power_mode,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                scan_angle_deg,
                scan_origin,
                scan_axis,
                power_max_percent,
                depth_pass,
                power_min_percent,
                ..
            } => {
                let grayscale = *power_mode == PowerMode::Grayscale;
                if grayscale && grayscale_stroke_limit.is_none() {
                    return Err(GalvoPlanError::GrayscaleRasterUnsupported {
                        layer_id: layer_id.clone(),
                    });
                }
                if !(scan_angle_deg.is_finite()
                    && scan_origin.x.is_finite()
                    && scan_origin.y.is_finite())
                {
                    return Err(GalvoPlanError::InvalidCoordinate);
                }
                // Overscan and ramp length are gantry concepts and are left
                // out: each binary run is marked exactly where it lies.
                if grayscale
                    && *power_max_percent != 0.0
                    && !(power_min_percent.is_finite()
                        && *power_min_percent >= 0.0
                        && power_min_percent <= power_max_percent
                        && power_max_percent.is_finite())
                {
                    return Err(GalvoPlanError::InvalidPower {
                        layer_id: layer_id.clone(),
                    });
                }
                let first_stroke = program.strokes.len();
                let mut params_by_level = [None; 256];
                visit_raster_spans(
                    scanlines,
                    *scan_axis,
                    *scan_angle_deg,
                    *scan_origin,
                    grayscale && power_min_percent != power_max_percent,
                    grayscale_buckets,
                    |start, end, level| {
                        if *power_max_percent == 0.0 {
                            return Ok(());
                        }
                        // Check the layer's requested maximum even if this picture contains
                        // no fully dark pixel. Resolve each used shade only once per layer segment.
                        let resolve = |program: &mut GalvoProgram, power| {
                            mark_params(
                                program,
                                layers,
                                settings,
                                layer_id,
                                cut_entry_id,
                                power,
                                *speed_mm_min,
                                depth_pass.is_some_and(|tag| tag.cleanup),
                            )
                        };
                        if params_by_level[255].is_none() {
                            params_by_level[255] = Some(resolve(&mut program, *power_max_percent)?);
                        }
                        let (params_index, z_offset_mm) = match params_by_level[usize::from(level)]
                        {
                            Some(index) => index,
                            None => {
                                let power = power_min_percent
                                    + (power_max_percent - power_min_percent) * f64::from(level)
                                        / 255.0;
                                if power == 0.0 {
                                    return Ok(());
                                }
                                let index = resolve(&mut program, power)?;
                                params_by_level[usize::from(level)] = Some(index);
                                index
                            }
                        };
                        if grayscale
                            && grayscale_stroke_limit.is_some_and(|n| program.strokes.len() >= n)
                        {
                            return Err(GalvoPlanError::GrayscaleStrokeLimit);
                        }
                        program.strokes.push(GalvoStroke {
                            motion: None,
                            kind: GalvoStrokeKind::Mark { params_index },
                            z_offset_mm,
                            focus_drop_mm,
                            points: vec![start, end],
                        });
                        Ok(())
                    },
                )?;
                if grayscale && program.strokes.len() > first_stroke {
                    program
                        .grayscale_ranges
                        .push(first_stroke..program.strokes.len());
                }
                if program.strokes.len() > first_stroke
                    && let Some(DepthPassTag {
                        pass,
                        total,
                        cleanup: false,
                        round,
                        ..
                    }) = *depth_pass
                {
                    // The round is part of the test: a stack of one pass
                    // repeats the same pass number in every round.
                    let already_marked = program.pass_markers.last().is_some_and(|marker| {
                        marker.pass == pass && marker.total == total && marker.round == round
                    });
                    if !already_marked {
                        program.pass_markers.push(GalvoPassMarker {
                            pass,
                            total,
                            round,
                            first_stroke,
                        });
                    }
                }
            }
            PlanSegment::Frame { path, .. } => {
                check_points(path)?;
                if path.len() < 2 {
                    continue;
                }
                program.strokes.push(GalvoStroke {
                    motion: None,
                    kind: GalvoStrokeKind::Trace,
                    z_offset_mm: 0.0,
                    focus_drop_mm: 0.0,
                    points: path.clone(),
                });
            }
            PlanSegment::OffsetFill { .. } => {
                return Err(GalvoPlanError::UnsupportedSegment {
                    segment: "offset fill",
                });
            }
        }
    }

    program.wait_here(wait_after_previous);
    Ok(program)
}

/// Estimated run time. A galvo job is mark length over mark speed plus the
/// settling delays; there is no acceleration term.
///
/// `start` is where the mirrors rest before the job, normally the field
/// centre. `frame_timing` is used for trace strokes, which carry no
/// parameters of their own.
pub fn estimate_galvo_duration_secs(
    program: &GalvoProgram,
    frame_timing: &GalvoTiming,
    start: Point2D,
) -> f64 {
    let mut micros = 0.0;
    // The list waits once after its last mark, with that mark's timing.
    let mut list_end_micros = 0.0;
    let mut metrics = std::collections::HashMap::new();
    let mut position = start;
    for (stroke_index, stroke) in program.strokes.iter().enumerate() {
        let mut iter = stroke.samples(
            program
                .smooth_points
                .get(stroke_index)
                .map_or(&[], Vec::as_slice),
        );
        let Some((first, _)) = iter.next() else {
            continue;
        };
        match stroke.kind {
            GalvoStrokeKind::Dots {
                params_index,
                ticks,
            } => {
                let Some(params) = program.params.get(params_index) else {
                    continue;
                };
                let timing = &params.timing;
                for point in &stroke.points {
                    micros += jump_micros(position.distance_to(point), timing)
                        + 10. * f64::from(ticks)
                        + f64::from(timing.stroke_end_delay_us);
                    position = *point;
                }
                list_end_micros = f64::from(timing.mark_end_delay_us);
            }
            GalvoStrokeKind::Trace => {
                for point in &stroke.points {
                    micros += jump_micros(position.distance_to(point), frame_timing);
                    position = *point;
                }
            }
            GalvoStrokeKind::Mark { params_index } => {
                let Some(params) = program.params.get(params_index) else {
                    continue;
                };
                let timing = &params.timing;
                micros += jump_micros(position.distance_to(&first), timing);
                micros += f64::from(timing.laser_on_delay_us.max(0));
                let (length, corners, last) = if let Some(m) = &stroke.motion
                    && m.cylinder.is_none()
                    && !m.curves
                {
                    (m.path.distance(), m.path.count() - 2, m.path.ends()[3])
                } else {
                    let measure = || {
                        let mut length = 0.;
                        let mut corners = 0;
                        let mut at = first;
                        let mut iter = iter.peekable();
                        while let Some((p, smooth)) = iter.next() {
                            length += at.distance_to(&p);
                            if !smooth && iter.peek().is_some() {
                                corners += 1;
                            }
                            at = p;
                        }
                        (length, corners, at)
                    };
                    if let Some(m) = &stroke.motion {
                        *metrics.entry(m.identity()).or_insert_with(measure)
                    } else {
                        measure()
                    }
                };
                micros += length / params.speed_mm_min * 60.0e6;
                micros += f64::from(timing.polygon_delay_us) * corners as f64;
                micros += f64::from(timing.laser_off_delay_us);
                micros += f64::from(timing.stroke_end_delay_us);
                list_end_micros = f64::from(timing.mark_end_delay_us);
                position = last;
            }
        }
    }
    (micros + list_end_micros) / 1.0e6 + program.total_wait_secs()
}

fn jump_micros(distance_mm: f64, timing: &GalvoTiming) -> f64 {
    if distance_mm <= 0.0 {
        return 0.0;
    }
    distance_mm / timing.jump_speed_mm_min * 60.0e6 + f64::from(timing.jump_delay_us(distance_mm))
}

fn check_points(points: &[Point2D]) -> Result<(), GalvoPlanError> {
    if points
        .iter()
        .all(|point| point.x.is_finite() && point.y.is_finite())
    {
        Ok(())
    } else {
        Err(GalvoPlanError::InvalidCoordinate)
    }
}

fn quantize_grayscale_level(level: u8, buckets: u8) -> u8 {
    if level == 0 || buckets == 0 || buckets == 255 {
        return level;
    }
    let b = u16::from(buckets);
    let bin = ((u16::from(level) * b + 127) / 255).clamp(1, b);
    ((bin * 255 + b / 2) / b) as u8
}

/// Visit equal-tone spans in actual scan order. Pixel samples are always
/// stored from left to right, including on rows scanned right to left.
fn visit_raster_spans(
    scanlines: &[Scanline],
    scan_axis: ScanAxis,
    scan_angle_deg: f64,
    scan_origin: Point2D,
    use_tones: bool,
    grayscale_buckets: u8,
    mut visit: impl FnMut(Point2D, Point2D, u8) -> Result<(), GalvoPlanError>,
) -> Result<(), GalvoPlanError> {
    for scanline in scanlines {
        if !scanline.y_mm.is_finite() {
            return Err(GalvoPlanError::InvalidCoordinate);
        }
        let forwards = matches!(scanline.direction, ScanDirection::LeftToRight);
        let mut runs = Vec::new();
        for run in scanline.runs.iter() {
            if !(run.start_x_mm.is_finite() && run.end_x_mm.is_finite()) {
                return Err(GalvoPlanError::InvalidCoordinate);
            }
            let min = run.start_x_mm.min(run.end_x_mm);
            let max = run.start_x_mm.max(run.end_x_mm);
            if max - min > f64::EPSILON {
                runs.push((min, max, run));
            }
        }
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !forwards {
            runs.reverse();
        }
        let world = |x| {
            raster_local_to_world(
                Point2D::new(x, scanline.y_mm),
                scan_axis,
                scan_angle_deg,
                scan_origin,
            )
        };
        for (min, max, run) in runs {
            let (from, to) = if forwards { (min, max) } else { (max, min) };
            // Legacy explicit runs with no samples carry full power.
            if !use_tones || run.power_values.is_empty() {
                visit(world(from), world(to), 255)?;
                continue;
            }
            let count = run.power_values.len();
            let quantize = |v: u8| quantize_grayscale_level(v, grayscale_buckets);
            let mut groups = run
                .power_values
                .chunk_by(|a, b| quantize(*a) == quantize(*b));
            let mut start = world(from);
            let mut consumed = 0;
            while let Some(equal) = if forwards {
                groups.next()
            } else {
                groups.next_back()
            } {
                consumed += equal.len();
                let pixel = if forwards { consumed } else { count - consumed };
                let x = if consumed == count {
                    to
                } else {
                    min + (max - min) * (pixel as f64 / count as f64)
                };
                let end = world(x);
                visit(start, end, quantize(equal[0]))?;
                start = end;
            }
        }
    }
    Ok(())
}

/// Resolve and check the laser parameters for one plan segment, returning the
/// parameter index and mechanical Z offset. A sliced depth cleanup
/// pass (`depth_cleanup`) takes its frequency and pulse width from the
/// entry's cleanup settings where those are set.
#[allow(clippy::too_many_arguments)]
fn mark_params(
    program: &mut GalvoProgram,
    layers: &[Layer],
    settings: &GalvoProfileSettings,
    layer_id: &str,
    cut_entry_id: &str,
    power_percent: f64,
    speed_mm_min: f64,
    depth_cleanup: bool,
) -> Result<(usize, f64), GalvoPlanError> {
    let layer = layers
        .iter()
        .find(|layer| layer.id.to_string() == layer_id)
        .ok_or_else(|| GalvoPlanError::MissingLayer {
            layer_id: layer_id.to_owned(),
        })?;
    let entry = if cut_entry_id.is_empty() {
        layer.entries.first()
    } else {
        layer
            .entries
            .iter()
            .find(|entry| entry.id.to_string() == cut_entry_id)
    }
    .ok_or_else(|| GalvoPlanError::MissingCutEntry {
        layer_id: layer_id.to_owned(),
        cut_entry_id: cut_entry_id.to_owned(),
    })?;
    let unset = GalvoEntrySettings::default();
    let entry_settings = entry.galvo.as_ref().unwrap_or(&unset);
    let cleanup = depth_cleanup
        .then(|| {
            entry
                .raster_settings
                .as_ref()
                .and_then(|raster| raster.depth_cleanup.as_ref())
        })
        .flatten();
    if !entry.z_offset_mm.is_finite() {
        return Err(GalvoPlanError::InvalidZOffset {
            layer_id: layer_id.to_owned(),
        });
    }

    let (source_index, source) = match entry_settings.source_id.as_deref() {
        Some(source_id) => {
            settings
                .source(source_id)
                .ok_or_else(|| GalvoPlanError::UnknownSource {
                    layer_id: layer_id.to_owned(),
                    source_id: source_id.to_owned(),
                })?
        }
        None => (
            0,
            settings.sources.first().ok_or(GalvoPlanError::NoSources)?,
        ),
    };

    if !(power_percent.is_finite() && power_percent > 0.0) {
        return Err(GalvoPlanError::InvalidPower {
            layer_id: layer_id.to_owned(),
        });
    }
    if power_percent > source.max_power_percent {
        return Err(GalvoPlanError::PowerAboveSourceLimit {
            layer_id: layer_id.to_owned(),
            source_id: source.id.clone(),
            requested_percent: power_percent,
            max_percent: source.max_power_percent,
        });
    }
    if !(speed_mm_min.is_finite() && speed_mm_min > 0.0) {
        return Err(GalvoPlanError::InvalidSpeed {
            layer_id: layer_id.to_owned(),
        });
    }

    let frequency_khz = cleanup
        .and_then(|cleanup| cleanup.frequency_khz)
        .or(entry_settings.frequency_khz)
        .unwrap_or(source.default_frequency_khz);
    if !(frequency_khz >= source.frequency_khz_min
        && frequency_khz <= source.max_job_frequency_khz())
    {
        return Err(GalvoPlanError::FrequencyOutOfRange {
            layer_id: layer_id.to_owned(),
            source_id: source.id.clone(),
            requested_khz: frequency_khz,
            min_khz: source.frequency_khz_min,
            max_khz: source.max_job_frequency_khz(),
        });
    }

    let requested_pulse_width_ns = cleanup
        .and_then(|cleanup| cleanup.pulse_width_ns)
        .or(entry_settings.pulse_width_ns);
    // The first preset is the saved default even when a layer accepts typed widths.
    let pulse_width_ns =
        requested_pulse_width_ns.or_else(|| source.pulse_widths_ns.first().copied());
    let mopa = source.kind == beambench_core::galvo::GalvoSourceKind::Fiber
        && source.g3_laser_mode == Some(3);
    // A fixed-width MOPA source with no selectable widths still fires the
    // saved pen width. Check that fallback without making it selectable.
    let inherited = source
        .g3_pen_pulses
        .filter(|_| mopa)
        .map(|pen| u32::from(pen.mopa_width_ns));
    if let Some(requested_ns) = pulse_width_ns.or(inherited) {
        let selectable = pulse_width_ns.is_none()
            || settings.numeric_mopa_width(source)
            || source.pulse_widths_ns.contains(&requested_ns);
        let width_fits = if mopa {
            beambench_core::galvo::bsl_mopa_width_fits(requested_ns, frequency_khz)
        } else if settings.is_jcz_mopa_source(source) {
            beambench_core::galvo::jcz_mopa_width_fits(requested_ns, frequency_khz)
        } else {
            true
        };
        if !selectable || !width_fits {
            return Err(GalvoPlanError::PulseWidthNotAllowed {
                layer_id: layer_id.to_owned(),
                source_id: source.id.clone(),
                requested_ns,
            });
        }
    }

    let timing = entry_settings.timing.unwrap_or(settings.timing);
    timing.validate()?;
    let params = GalvoMarkParams {
        source_index,
        power_percent,
        speed_mm_min,
        frequency_khz,
        pulse_width_ns,
        timing,
    };
    let index = match program.params.iter().position(|known| *known == params) {
        Some(index) => index,
        None => {
            program.params.push(params);
            program.params.len() - 1
        }
    };
    Ok((index, entry.z_offset_mm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DirectionMode, ScanRun};
    use beambench_core::galvo::{GalvoSource, GalvoSourceKind};
    use beambench_core::layer::OperationType;
    use beambench_core::{ObjectData, Project, ProjectObject, ShapeKind};
    use chrono::Utc;
    use uuid::Uuid;

    fn fiber() -> GalvoSource {
        GalvoSource {
            id: "fiber".to_owned(),
            name: "Fiber".to_owned(),
            kind: GalvoSourceKind::Fiber,
            max_power_percent: 80.0,
            frequency_khz_min: 20.0,
            frequency_khz_max: 60.0,
            default_frequency_khz: 30.0,
            pulse_widths_ns: vec![100, 200],
            ..GalvoSource::default()
        }
    }

    fn diode() -> GalvoSource {
        GalvoSource {
            id: "diode".to_owned(),
            name: "Diode".to_owned(),
            kind: GalvoSourceKind::Diode,
            frequency_khz_min: 1.0,
            frequency_khz_max: 20.0,
            default_frequency_khz: 5.0,
            ..GalvoSource::default()
        }
    }

    fn settings() -> GalvoProfileSettings {
        GalvoProfileSettings {
            field_width_mm: 100.0,
            field_height_mm: 100.0,
            sources: vec![fiber(), diode()],
            ..GalvoProfileSettings::default()
        }
    }

    fn plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_owned(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments,
            layer_order: Vec::new(),
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    fn vector(layer: &Layer, points: &[(f64, f64)], closed: bool) -> PlanSegment {
        PlanSegment::Vector {
            wait: Default::default(),
            polyline: points.iter().map(|(x, y)| Point2D::new(*x, *y)).collect(),
            closed,
            power_percent: 40.0,
            speed_mm_min: 60_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }
    }

    fn row(y_mm: f64, runs: &[(f64, f64)], direction: ScanDirection) -> Scanline {
        Scanline {
            y_mm,
            runs: runs
                .iter()
                .map(|(start, end)| ScanRun {
                    start_x_mm: *start,
                    end_x_mm: *end,
                    power_values: Vec::new(),
                })
                .collect::<Vec<_>>()
                .into(),
            direction,
        }
    }

    fn raster(layer: &Layer, scanlines: Vec<Scanline>, power_mode: PowerMode) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines,
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode,
            speed_mm_min: 120_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 5.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 50.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 2.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }
    }

    fn line_layer() -> Layer {
        Layer::new("Line", OperationType::Line)
    }

    fn with_galvo(mut layer: Layer, galvo: GalvoEntrySettings) -> Layer {
        layer.primary_entry_mut().galvo = Some(galvo);
        layer
    }

    #[test]
    fn vector_becomes_one_mark_stroke_and_closes() {
        let layer = line_layer();
        let square = [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)];
        let program = lower_plan_to_galvo(
            &plan(vec![vector(&layer, &square, true)]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(program.strokes.len(), 1);
        assert_eq!(
            program.strokes[0].kind,
            GalvoStrokeKind::Mark { params_index: 0 }
        );
        assert_eq!(program.strokes[0].points.len(), 5);
        assert_eq!(program.strokes[0].points[4], Point2D::new(10.0, 10.0));
        assert_eq!(
            program.bounds(),
            Some(Bounds::new(
                Point2D::new(10.0, 10.0),
                Point2D::new(20.0, 20.0)
            ))
        );
        assert!(program.has_marks());
    }

    #[test]
    fn missing_entry_settings_use_source_defaults() {
        let layer = line_layer();
        let program = lower_plan_to_galvo(
            &plan(vec![vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false)]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(
            program.params,
            vec![GalvoMarkParams {
                source_index: 0,
                power_percent: 40.0,
                speed_mm_min: 60_000.0,
                frequency_khz: 30.0,
                pulse_width_ns: Some(100),
                timing: GalvoTiming::default(),
            }]
        );
    }

    #[test]
    fn timing_left_alone_plans_exactly_like_the_machine_timing_spelled_out() {
        // Both drivers build their output from this program alone, so an
        // equal program is the same job on the wire.
        let untouched = line_layer();
        let spelled_out = with_galvo(
            line_layer(),
            GalvoEntrySettings {
                timing: Some(settings().timing),
                ..GalvoEntrySettings::default()
            },
        );
        let program = |layer: &Layer| {
            lower_plan_to_galvo(
                &plan(vec![
                    vector(layer, &[(0.0, 0.0), (5.0, 0.0)], false),
                    vector(layer, &[(0.0, 5.0), (5.0, 5.0), (5.0, 9.0)], false),
                ]),
                std::slice::from_ref(layer),
                &settings(),
            )
            .unwrap()
        };
        assert_eq!(program(&untouched), program(&spelled_out));
    }

    #[test]
    fn entry_settings_choose_source_frequency_pulse_width_and_timing() {
        let timing = GalvoTiming {
            polygon_delay_us: 40,
            ..GalvoTiming::default()
        };
        let fiber_layer = with_galvo(
            line_layer(),
            GalvoEntrySettings {
                wait_after_s: None,
                wait_before_s: None,
                source_id: Some("fiber".to_owned()),
                frequency_khz: Some(45.0),
                pulse_width_ns: Some(200),
                timing: Some(timing),
                wobble: None,
            },
        );
        let diode_layer = with_galvo(
            line_layer(),
            GalvoEntrySettings {
                source_id: Some("diode".to_owned()),
                ..GalvoEntrySettings::default()
            },
        );
        let layers = [fiber_layer.clone(), diode_layer.clone()];
        let program = lower_plan_to_galvo(
            &plan(vec![
                vector(&fiber_layer, &[(0.0, 0.0), (5.0, 0.0)], false),
                vector(&diode_layer, &[(0.0, 5.0), (5.0, 5.0)], false),
                vector(&fiber_layer, &[(0.0, 9.0), (5.0, 9.0)], false),
            ]),
            &layers,
            &settings(),
        )
        .unwrap();
        // Two parameter sets for three strokes: identical sets are shared.
        assert_eq!(program.params.len(), 2);
        assert_eq!(program.params[0].source_index, 0);
        assert_eq!(program.params[0].frequency_khz, 45.0);
        assert_eq!(program.params[0].pulse_width_ns, Some(200));
        assert_eq!(program.params[0].timing, timing);
        assert_eq!(program.params[1].source_index, 1);
        assert_eq!(program.params[1].frequency_khz, 5.0);
        assert_eq!(program.params[1].pulse_width_ns, None);
        let indexes = program
            .strokes
            .iter()
            .map(|stroke| stroke.kind)
            .collect::<Vec<_>>();
        assert_eq!(
            indexes,
            vec![
                GalvoStrokeKind::Mark { params_index: 0 },
                GalvoStrokeKind::Mark { params_index: 1 },
                GalvoStrokeKind::Mark { params_index: 0 },
            ]
        );
    }

    #[test]
    fn travel_segments_are_dropped_and_zero_power_vectors_are_skipped() {
        let layer = line_layer();
        let mut silent = vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false);
        if let PlanSegment::Vector { power_percent, .. } = &mut silent {
            *power_percent = 0.0;
        }
        let program = lower_plan_to_galvo(
            &plan(vec![
                PlanSegment::Travel {
                    start: Point2D::new(0.0, 0.0),
                    end: Point2D::new(50.0, 50.0),
                },
                silent,
            ]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(program, GalvoProgram::default());
        assert_eq!(program.bounds(), None);
        assert!(!program.has_marks());
    }

    #[test]
    fn binary_raster_runs_become_hatch_strokes_without_overscan() {
        let layer = Layer::new("Fill", OperationType::Fill);
        let program = lower_plan_to_galvo(
            &plan(vec![raster(
                &layer,
                vec![row(
                    10.0,
                    &[(20.0, 30.0), (40.0, 45.0)],
                    ScanDirection::LeftToRight,
                )],
                PowerMode::Binary,
            )]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        // The segment asks for 5 mm of overscan and a 2 mm ramp. Neither
        // appears: the strokes start and end exactly on the runs.
        assert_eq!(
            program
                .strokes
                .iter()
                .map(|stroke| stroke.points.clone())
                .collect::<Vec<_>>(),
            vec![
                vec![Point2D::new(20.0, 10.0), Point2D::new(30.0, 10.0)],
                vec![Point2D::new(40.0, 10.0), Point2D::new(45.0, 10.0)],
            ]
        );
        assert_eq!(program.params[0].power_percent, 50.0);
        assert_eq!(program.params[0].speed_mm_min, 120_000.0);
    }

    #[test]
    fn bidirectional_rows_alternate_direction() {
        let layer = Layer::new("Fill", OperationType::Fill);
        let program = lower_plan_to_galvo(
            &plan(vec![raster(
                &layer,
                vec![
                    row(
                        10.0,
                        &[(20.0, 30.0), (40.0, 45.0)],
                        ScanDirection::LeftToRight,
                    ),
                    row(
                        10.1,
                        &[(20.0, 30.0), (40.0, 45.0)],
                        ScanDirection::RightToLeft,
                    ),
                ],
                PowerMode::Binary,
            )]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        let second_row = &program.strokes[2..];
        assert_eq!(
            second_row[0].points,
            vec![Point2D::new(45.0, 10.1), Point2D::new(40.0, 10.1)]
        );
        assert_eq!(
            second_row[1].points,
            vec![Point2D::new(30.0, 10.1), Point2D::new(20.0, 10.1)]
        );
    }

    #[test]
    fn vertical_and_angled_scans_are_placed_in_workspace_coordinates() {
        let layer = Layer::new("Fill", OperationType::Fill);
        let mut vertical = raster(
            &layer,
            vec![row(10.0, &[(20.0, 30.0)], ScanDirection::LeftToRight)],
            PowerMode::Binary,
        );
        if let PlanSegment::Raster { scan_axis, .. } = &mut vertical {
            *scan_axis = ScanAxis::Vertical;
        }
        let mut angled = raster(
            &layer,
            vec![row(0.0, &[(0.0, 10.0)], ScanDirection::LeftToRight)],
            PowerMode::Binary,
        );
        if let PlanSegment::Raster {
            scan_angle_deg,
            scan_origin,
            ..
        } = &mut angled
        {
            *scan_angle_deg = 45.0;
            *scan_origin = Point2D::new(50.0, 50.0);
        }
        let program = lower_plan_to_galvo(
            &plan(vec![vertical, angled]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(
            program.strokes[0].points,
            vec![Point2D::new(10.0, 20.0), Point2D::new(10.0, 30.0)]
        );
        let end = program.strokes[1].points[1];
        let step = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert_eq!(program.strokes[1].points[0], Point2D::new(50.0, 50.0));
        assert!((end.x - (50.0 + step)).abs() < 1e-9);
        assert!((end.y - (50.0 + step)).abs() < 1e-9);
    }

    #[test]
    fn frame_becomes_trace_stroke_with_no_params() {
        let program = lower_plan_to_galvo(
            &plan(vec![PlanSegment::Frame {
                path: vec![
                    Point2D::new(10.0, 10.0),
                    Point2D::new(20.0, 10.0),
                    Point2D::new(20.0, 20.0),
                    Point2D::new(10.0, 20.0),
                    Point2D::new(10.0, 10.0),
                ],
                power_percent: 5.0,
                speed_mm_min: 3000.0,
            }]),
            &[],
            &settings(),
        )
        .unwrap();
        assert_eq!(program.strokes.len(), 1);
        assert_eq!(program.strokes[0].kind, GalvoStrokeKind::Trace);
        // A frame never carries laser parameters, whatever power the plan
        // segment states.
        assert!(program.params.is_empty());
        assert!(!program.has_marks());
    }

    #[test]
    fn grayscale_keeps_shades_at_the_same_field_positions_on_reverse_rows() {
        let mut layer = Layer::new("Image", OperationType::Image);
        layer.primary_entry_mut().z_offset_mm = 0.75;
        let lines = [ScanDirection::LeftToRight, ScanDirection::RightToLeft]
            .into_iter()
            .enumerate()
            .map(|(row, direction)| Scanline {
                y_mm: 20.0 + row as f64,
                direction,
                runs: vec![
                    ScanRun {
                        start_x_mm: 15.0,
                        end_x_mm: 16.0,
                        power_values: vec![],
                    },
                    ScanRun {
                        start_x_mm: 10.0,
                        end_x_mm: 14.0,
                        power_values: vec![51, 51, 153, 255],
                    },
                ]
                .into(),
            })
            .collect();
        let mut segment = raster(&layer, lines, PowerMode::Grayscale);
        if let PlanSegment::Raster {
            power_min_percent,
            scan_axis,
            ..
        } = &mut segment
        {
            *power_min_percent = 10.0;
            *scan_axis = ScanAxis::Vertical;
        }
        let plan = plan(vec![segment]);
        let layers = std::slice::from_ref(&layer);
        let program = lower_plan_to_galvo_with_grayscale(&plan, layers, &settings(), 8).unwrap();
        assert!(program.strokes.iter().all(|s| s.z_offset_mm == 0.75));
        let spans: Vec<_> = program
            .strokes
            .iter()
            .map(|s| {
                let GalvoStrokeKind::Mark { params_index } = s.kind else {
                    panic!("unexpected trace")
                };
                (
                    s.points[0].x,
                    s.points[0].y,
                    s.points[1].y,
                    program.params[params_index].power_percent,
                )
            })
            .collect();
        assert_eq!(
            spans,
            [
                (20., 10., 12., 18.),
                (20., 12., 13., 34.),
                (20., 13., 14., 50.),
                (20., 15., 16., 50.),
                (21., 16., 15., 50.),
                (21., 14., 13., 50.),
                (21., 13., 12., 34.),
                (21., 12., 10., 18.),
            ]
        );
        assert_eq!(program.params.len(), 3);
        assert_eq!(
            lower_plan_to_galvo_with_grayscale(&plan, layers, &settings(), 7).unwrap_err(),
            GalvoPlanError::GrayscaleStrokeLimit
        );
    }

    #[test]
    fn grayscale_checks_the_requested_source_limit_even_if_the_picture_is_pale() {
        let layer = Layer::new("Image", OperationType::Image);
        let row = Scanline {
            y_mm: 0.,
            direction: ScanDirection::LeftToRight,
            runs: vec![ScanRun {
                start_x_mm: 0.,
                end_x_mm: 2.,
                power_values: vec![0, 1],
            }]
            .into(),
        };
        let mut segment = raster(&layer, vec![row], PowerMode::Grayscale);
        let mut profile = settings();
        profile.sources[0].max_power_percent = 10.;
        let layers = std::slice::from_ref(&layer);
        assert!(matches!(
            lower_plan_to_galvo_with_grayscale(&plan(vec![segment.clone()]), layers, &profile, 8),
            Err(GalvoPlanError::PowerAboveSourceLimit { .. })
        ));
        if let PlanSegment::Raster {
            power_max_percent, ..
        } = &mut segment
        {
            *power_max_percent = 0.;
        }
        assert!(
            lower_plan_to_galvo_with_grayscale(&plan(vec![segment]), layers, &profile, 8)
                .unwrap()
                .strokes
                .is_empty()
        );
    }

    #[test]
    fn grayscale_raster_is_refused() {
        let layer = Layer::new("Image", OperationType::Image);
        let error = lower_plan_to_galvo(
            &plan(vec![raster(
                &layer,
                vec![row(10.0, &[(20.0, 30.0)], ScanDirection::LeftToRight)],
                PowerMode::Grayscale,
            )]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap_err();
        assert_eq!(
            error,
            GalvoPlanError::GrayscaleRasterUnsupported {
                layer_id: layer.id.to_string()
            }
        );
    }

    #[test]
    fn every_galvo_board_pauses_at_real_corners_and_not_along_a_curve() {
        let round = |sides: u32| -> Vec<(f64, f64)> {
            (0..sides)
                .map(|i| {
                    let (sin, cos) =
                        (f64::from(i) * std::f64::consts::TAU / f64::from(sides)).sin_cos();
                    (50.0 + 5.0 * cos, 50.0 + 5.0 * sin)
                })
                .collect()
        };
        let path = |points: &[(f64, f64)]| {
            let steps: Vec<_> = points.iter().map(|(x, y)| format!("{x} {y}")).collect();
            ObjectData::VectorPath {
                path_data: format!("M {} Z", steps.join(" L ")),
                closed: true,
                ruler_guide_axis: None,
            }
        };
        // How often each outline pauses, read back from the time it takes.
        let pauses = |points: &[(f64, f64)], data: Option<ObjectData>| {
            let layer = line_layer();
            let mut segment = vector(&layer, points, true);
            let mut project = Project::new("Outline");
            project.layers = vec![layer.clone()];
            if let Some(data) = data {
                let bounds = Bounds::new(Point2D::new(45., 45.), Point2D::new(55., 55.));
                let object = ProjectObject::new("Outline", layer.id, bounds, data);
                let PlanSegment::Vector {
                    source_object_id, ..
                } = &mut segment
                else {
                    unreachable!()
                };
                *source_object_id = Some(object.id.to_string());
                project.objects.push(object);
            }
            let job = plan(vec![segment]);
            [true, false].map(|bsl| {
                let secs = |polygon_delay_us| {
                    let mut settings = settings();
                    settings.timing.polygon_delay_us = polygon_delay_us;
                    let program = if bsl {
                        lower_plan_to_bsl(&job, &project, &settings, 1000)
                    } else {
                        lower_plan_to_galvo_with_grayscale_buckets(
                            &job, &project, &settings, 1000, 64,
                        )
                    }
                    .unwrap();
                    estimate_galvo_duration_secs(&program, &settings.timing, Point2D::zero())
                };
                ((secs(100) - secs(0)) * 1.0e4).round() as usize
            })
        };
        let ring = round(48);
        // A curve saved as short straight lines, from a file or a weld, and
        // artwork the plan no longer ties to one object.
        assert_eq!(pauses(&ring, Some(path(&ring))), [0, 0]);
        assert_eq!(pauses(&ring, None), [0, 0]);
        let ellipse = ObjectData::Shape {
            kind: ShapeKind::Ellipse,
            width: 10.,
            height: 10.,
            corner_radius: 0.,
        };
        assert_eq!(pauses(&ring, Some(ellipse)), [0, 0]);
        // Squares, octagons and cut corners keep every one. The point where
        // an outline starts and ends has none.
        let (square, octagon) = (round(4), round(8));
        assert_eq!(pauses(&square, Some(path(&square))), [3, 3]);
        assert_eq!(pauses(&octagon, Some(path(&octagon))), [7, 7]);
        let chamfered = [(45., 45.), (54., 45.), (55., 46.), (55., 55.), (45., 55.)];
        assert_eq!(pauses(&chamfered, Some(path(&chamfered))), [4, 4]);
        // Sides somebody asked for are corners, however many there are.
        let many = round(20);
        let polygon = ObjectData::Polygon {
            sides: 20,
            radius: 5.,
        };
        assert_eq!(pauses(&many, Some(polygon)), [19, 19]);
        // A rounded end between two straight sides: only the sharp corners.
        let mut slot = vec![(40., 45.)];
        slot.extend((0..=12).map(|i| {
            let (sin, cos) = (f64::from(i) * std::f64::consts::PI / 12.).sin_cos();
            (50. + 5. * sin, 50. - 5. * cos)
        }));
        slot.push((40., 55.));
        assert_eq!(pauses(&slot, Some(path(&slot))), [1, 1]);
    }

    #[test]
    fn quantized_grayscale_buckets_collapse_adjacent_shades_and_preserve_endpoints() {
        let layer = Layer::new("Image", OperationType::Image);
        // 8 distinct nearby levels that collapse into fewer buckets at 16 levels.
        let line = Scanline {
            y_mm: 10.0,
            direction: ScanDirection::LeftToRight,
            runs: vec![ScanRun {
                start_x_mm: 10.0,
                end_x_mm: 20.0,
                power_values: vec![0, 127, 128, 129, 250, 255],
            }]
            .into(),
        };
        let segment = raster(&layer, vec![line], PowerMode::Grayscale);
        let mut project = Project::new("Image");
        project.layers = vec![layer.clone()];
        let program = lower_plan_to_galvo_with_grayscale_buckets(
            &plan(vec![segment]),
            &project,
            &settings(),
            100,
            16,
        )
        .unwrap();
        // Level 0 is skipped (0% power); 127/128/129 merge into one bucket; 250/255 merge at top.
        assert_eq!(program.strokes.len(), 2);
        let GalvoStrokeKind::Mark { params_index } = program.strokes[1].kind else {
            panic!("expected mark stroke");
        };
        assert_eq!(program.params[params_index].power_percent, 50.0);
    }

    #[test]
    fn jcz_mopa_accepts_continuous_integer_ns_within_period_and_rejects_overflow() {
        let mut profile = settings();
        profile.sources[0].frequency_khz_min = 1.0;
        profile.sources[0].frequency_khz_max = 4000.0;
        profile.sources[0].adjustable_pulse_width = true;
        profile.sources[0].pulse_widths_ns =
            beambench_core::galvo::JCZ_MOPA_PRESET_WIDTHS_NS.to_vec();

        let lower = |width: u32, freq: f64| {
            let layer = with_galvo(
                line_layer(),
                GalvoEntrySettings {
                    pulse_width_ns: Some(width),
                    frequency_khz: Some(freq),
                    ..Default::default()
                },
            );
            lower_plan_to_galvo(
                &plan(vec![vector(&layer, &[(10., 10.), (20., 10.)], false)]),
                &[layer],
                &profile,
            )
            .map(|p| p.params[0].pulse_width_ns)
        };
        assert_eq!(lower(37, 40.0).unwrap(), Some(37));
        assert_eq!(lower(350, 100.0).unwrap(), Some(350));
        assert_eq!(lower(499, 2000.0).unwrap(), Some(499));
        assert!(matches!(
            lower(500, 2000.0),
            Err(GalvoPlanError::PulseWidthNotAllowed {
                requested_ns: 500,
                ..
            })
        ));
        assert!(matches!(
            lower(0, 30.0),
            Err(GalvoPlanError::PulseWidthNotAllowed {
                requested_ns: 0,
                ..
            })
        ));
    }

    #[test]
    fn perforation_and_offset_fill_are_refused() {
        let layer = line_layer();
        let mut perforated = vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false);
        if let PlanSegment::Vector {
            perforation_enabled,
            ..
        } = &mut perforated
        {
            *perforation_enabled = true;
        }
        assert_eq!(
            lower_plan_to_galvo(
                &plan(vec![perforated]),
                std::slice::from_ref(&layer),
                &settings()
            ),
            Err(GalvoPlanError::PerforationUnsupported {
                layer_id: layer.id.to_string()
            })
        );
        assert_eq!(
            lower_plan_to_galvo(
                &plan(vec![PlanSegment::OffsetFill {
                    layer_id: layer.id.to_string(),
                    object_id: "object".to_owned(),
                    offset_mm: 0.1,
                    angle_deg: 0.0,
                }]),
                std::slice::from_ref(&layer),
                &settings()
            ),
            Err(GalvoPlanError::UnsupportedSegment {
                segment: "offset fill"
            })
        );
    }

    fn lower_with(galvo: GalvoEntrySettings, power: f64, speed: f64) -> GalvoPlanError {
        let layer = with_galvo(line_layer(), galvo);
        let mut segment = vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false);
        if let PlanSegment::Vector {
            power_percent,
            speed_mm_min,
            ..
        } = &mut segment
        {
            *power_percent = power;
            *speed_mm_min = speed;
        }
        lower_plan_to_galvo(
            &plan(vec![segment]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap_err()
    }

    #[test]
    fn frequency_outside_source_range_is_refused() {
        for requested in [19.9, 60.1, f64::NAN] {
            let error = lower_with(
                GalvoEntrySettings {
                    frequency_khz: Some(requested),
                    ..GalvoEntrySettings::default()
                },
                40.0,
                60_000.0,
            );
            assert!(
                matches!(
                    &error,
                    GalvoPlanError::FrequencyOutOfRange { source_id, min_khz, max_khz, .. }
                        if source_id == "fiber" && *min_khz == 20.0 && *max_khz == 60.0
                ),
                "{error:?}"
            );
        }
    }

    #[test]
    fn imported_mopa_accepts_whole_ns_beyond_presets_within_one_period() {
        use beambench_core::galvo::{BslImportRecord, BslPenPulseDefaults};
        let mut profile = settings();
        profile.g3_import = Some(BslImportRecord {
            schema_version: 1,
            imported_at: String::new(),
            provenance: vec![],
            unresolved: vec![],
        });
        let fiber = &mut profile.sources[0];
        fiber.g3_laser_mode = Some(3);
        fiber.g3_pen_pulses = Some(BslPenPulseDefaults {
            pulse_width_us: 1.0,
            mopa_width_ns: 100,
        });
        fiber.frequency_khz_max = 4000.;
        fiber.frequency_khz_min = 1.;
        let lower = |profile: &GalvoProfileSettings, width, freq| {
            let layer = with_galvo(
                line_layer(),
                GalvoEntrySettings {
                    pulse_width_ns: width,
                    frequency_khz: Some(freq),
                    ..Default::default()
                },
            );
            let segment = vector(&layer, &[(0., 0.), (5., 0.)], false);
            lower_plan_to_galvo(&plan(vec![segment]), &[layer], profile)
                .map(|p| p.params[0].pulse_width_ns)
        };
        assert_eq!(lower(&profile, Some(37), 400.).unwrap(), Some(37));
        assert_eq!(lower(&profile, Some(5), 4000.).unwrap(), Some(5));
        assert!(lower(&profile, Some(5), 4001.).is_err());
        assert!(lower(&profile, Some(251), 3900.).is_err());
        assert_eq!(lower(&profile, None, 400.).unwrap(), Some(100));
        for (width, khz) in [(0, 400.), (2500, 400.), (65536, 1.)] {
            assert!(matches!(
                lower(&profile, Some(width), khz),
                Err(GalvoPlanError::PulseWidthNotAllowed { .. })
            ));
        }
        profile.other_bsl_machine = true;
        assert!(lower(&profile, Some(37), 400.).is_err());
        profile.other_bsl_machine = false;
        profile.sources[0].pulse_widths_ns.truncate(1);
        assert!(lower(&profile, Some(37), 400.).is_err());
        profile.sources[0].pulse_widths_ns.clear();
        profile.sources[0]
            .g3_pen_pulses
            .as_mut()
            .unwrap()
            .mopa_width_ns = 250;
        assert!(lower(&profile, None, 4000.).is_err());
        assert_eq!(lower(&profile, None, 2000.).unwrap(), None);
    }

    #[test]
    fn pulse_width_not_in_source_list_is_refused() {
        let error = lower_with(
            GalvoEntrySettings {
                pulse_width_ns: Some(150),
                ..GalvoEntrySettings::default()
            },
            40.0,
            60_000.0,
        );
        assert!(matches!(
            error,
            GalvoPlanError::PulseWidthNotAllowed {
                requested_ns: 150,
                ..
            }
        ));
        // The diode source offers no pulse widths at all.
        let error = lower_with(
            GalvoEntrySettings {
                source_id: Some("diode".to_owned()),
                pulse_width_ns: Some(100),
                ..GalvoEntrySettings::default()
            },
            40.0,
            60_000.0,
        );
        assert!(matches!(error, GalvoPlanError::PulseWidthNotAllowed { .. }));
    }

    #[test]
    fn power_above_source_limit_is_refused() {
        let error = lower_with(GalvoEntrySettings::default(), 80.5, 60_000.0);
        assert_eq!(
            error.to_string(),
            format!(
                "layer `{}` asks for 80.5 % power, but source `fiber` is limited to 80 %",
                match &error {
                    GalvoPlanError::PowerAboveSourceLimit { layer_id, .. } => layer_id.clone(),
                    other => panic!("{other:?}"),
                }
            )
        );
        assert!(matches!(
            lower_with(GalvoEntrySettings::default(), f64::NAN, 60_000.0),
            GalvoPlanError::InvalidPower { .. }
        ));
        assert!(matches!(
            lower_with(GalvoEntrySettings::default(), -1.0, 60_000.0),
            GalvoPlanError::InvalidPower { .. }
        ));
    }

    #[test]
    fn invalid_speed_is_refused() {
        for speed in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                lower_with(GalvoEntrySettings::default(), 40.0, speed),
                GalvoPlanError::InvalidSpeed { .. }
            ));
        }
    }

    #[test]
    fn unknown_source_is_refused() {
        let error = lower_with(
            GalvoEntrySettings {
                source_id: Some("co2".to_owned()),
                ..GalvoEntrySettings::default()
            },
            40.0,
            60_000.0,
        );
        assert!(matches!(
            error,
            GalvoPlanError::UnknownSource { source_id, .. } if source_id == "co2"
        ));
    }

    #[test]
    fn a_profile_without_sources_or_with_bad_settings_is_refused() {
        let layer = line_layer();
        let job = plan(vec![vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false)]);
        let mut no_sources = settings();
        no_sources.sources.clear();
        assert_eq!(
            lower_plan_to_galvo(&job, std::slice::from_ref(&layer), &no_sources),
            Err(GalvoPlanError::NoSources)
        );
        let mut bad_field = settings();
        bad_field.field_width_mm = -1.0;
        assert!(matches!(
            lower_plan_to_galvo(&job, std::slice::from_ref(&layer), &bad_field),
            Err(GalvoPlanError::Settings(_))
        ));
    }

    #[test]
    fn missing_layer_or_cut_entry_is_refused() {
        let layer = line_layer();
        let job = plan(vec![vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false)]);
        assert!(matches!(
            lower_plan_to_galvo(&job, &[], &settings()),
            Err(GalvoPlanError::MissingLayer { .. })
        ));
        let mut other_entry = layer.clone();
        other_entry.primary_entry_mut().id = Default::default();
        assert!(matches!(
            lower_plan_to_galvo(&job, std::slice::from_ref(&other_entry), &settings()),
            Err(GalvoPlanError::MissingCutEntry { .. })
        ));
        // A plan segment with no cut entry id uses the layer's first entry.
        let mut unnamed = vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false);
        if let PlanSegment::Vector { cut_entry_id, .. } = &mut unnamed {
            cut_entry_id.clear();
        }
        assert!(
            lower_plan_to_galvo(
                &plan(vec![unnamed]),
                std::slice::from_ref(&layer),
                &settings()
            )
            .is_ok()
        );
    }

    #[test]
    fn nan_coordinate_is_refused() {
        let layer = line_layer();
        assert_eq!(
            lower_plan_to_galvo(
                &plan(vec![vector(&layer, &[(0.0, 0.0), (f64::NAN, 0.0)], false)]),
                std::slice::from_ref(&layer),
                &settings()
            ),
            Err(GalvoPlanError::InvalidCoordinate)
        );
        let fill = Layer::new("Fill", OperationType::Fill);
        assert_eq!(
            lower_plan_to_galvo(
                &plan(vec![raster(
                    &fill,
                    vec![row(
                        10.0,
                        &[(20.0, f64::INFINITY)],
                        ScanDirection::LeftToRight
                    )],
                    PowerMode::Binary,
                )]),
                std::slice::from_ref(&fill),
                &settings()
            ),
            Err(GalvoPlanError::InvalidCoordinate)
        );
        assert_eq!(
            lower_plan_to_galvo(
                &plan(vec![PlanSegment::Frame {
                    path: vec![Point2D::new(0.0, 0.0), Point2D::new(0.0, f64::NAN)],
                    power_percent: 0.0,
                    speed_mm_min: 1000.0,
                }]),
                &[],
                &settings()
            ),
            Err(GalvoPlanError::InvalidCoordinate)
        );
    }

    #[test]
    fn jcz_points_keep_round_focus_validate_ticks_and_skip_dark_points() {
        let mut project = beambench_core::Project::new("Dots");
        let mut layer = line_layer();
        layer.global_passes = 3;
        layer.focus_step_mm = 0.25;
        let dots = |time, power| {
            plan(
                (0..3)
                    .map(|round| {
                        let mut dot = PlanSegment::Dot {
                            points: vec![Point2D::new(5., 5.)],
                            dot_time_ms: time,
                            power_percent: power,
                            speed_mm_min: 600.,
                            layer_id: layer.id.to_string(),
                            cut_entry_id: layer.primary_entry().id.to_string(),
                            source_object_id: None,
                            source_subpath_index: None,
                            wait: Default::default(),
                        };
                        dot.wait_mut().unwrap().round = round;
                        dot
                    })
                    .collect(),
            )
        };
        project.layers = vec![layer.clone()];
        let lower = |project: &beambench_core::Project, time, power| {
            lower_plan_to_jcz(&dots(time, power), project, &settings(), 1000, 8)
        };
        let program = lower(&project, 5.01, 30.).unwrap();
        assert_eq!(
            program
                .strokes
                .iter()
                .map(|s| s.focus_drop_mm)
                .collect::<Vec<_>>(),
            [0., 0.25, 0.5]
        );
        assert!(
            program
                .strokes
                .iter()
                .all(|s| matches!(s.kind, GalvoStrokeKind::Dots { ticks: 501, .. }))
        );
        for invalid in [0.01, 0.101, 5000.01, f64::NAN] {
            assert!(matches!(
                lower(&project, invalid, 30.),
                Err(GalvoPlanError::InvalidDotTime)
            ));
        }
        assert!(
            lower(&project, 10., 0.)
                .ok()
                .is_none_or(|program| program.strokes.is_empty())
        );
        assert!(matches!(
            lower(&project, 0.105, 0.),
            Err(GalvoPlanError::InvalidDotTime)
        ));
        project.layers[0].focus_step_mm = 6.;
        assert!(
            lower(&project, 10., 30.)
                .unwrap()
                .focus_step_problem
                .is_some()
        );
    }

    #[test]
    fn a_focus_step_lowers_each_round_and_none_leaves_the_program_as_it_was() {
        let mut layer = line_layer();
        // Three rounds of two segments each, with a travel between them.
        let in_round = |round: u32, mut segment: PlanSegment| {
            segment.wait_mut().unwrap().round = round;
            segment
        };
        let round = |round: u32| {
            vec![
                in_round(round, vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false)),
                PlanSegment::Travel {
                    start: Point2D::new(5.0, 0.0),
                    end: Point2D::new(0.0, 5.0),
                },
                in_round(round, vector(&layer, &[(0.0, 5.0), (5.0, 5.0)], false)),
            ]
        };
        let plan = plan((0..3).flat_map(round).collect());
        let lower =
            |layer: &Layer| lower_plan_to_galvo(&plan, std::slice::from_ref(layer), &settings());
        let drops = |layer: &Layer| -> Vec<f64> {
            lower(layer)
                .unwrap()
                .strokes
                .iter()
                .map(|stroke| stroke.focus_drop_mm)
                .collect()
        };
        layer.global_passes = 3;
        let without = lower(&layer).unwrap();
        assert!(without.strokes.iter().all(|s| s.focus_drop_mm == 0.0));
        layer.focus_step_mm = 0.25;
        assert_eq!(drops(&layer), [0.0, 0.0, 0.25, 0.25, 0.5, 0.5]);
        // Nothing but the drop differs.
        let mut with = lower(&layer).unwrap();
        for stroke in &mut with.strokes {
            stroke.focus_drop_mm = 0.0;
        }
        assert_eq!(with, without);
        // One round never steps.
        layer.global_passes = 1;
        assert!(drops(&layer).iter().all(|drop| *drop == 0.0));
        assert_eq!(lower(&layer).unwrap().focus_step_problem, None);
        // A step that cannot be followed is left out, with the reason for a
        // laser that would have followed it: a total beyond the allowed
        // travel, a step out of range.
        for (global_passes, step, code) in [
            (3, 6.0, "[focus_step_invalid]"),
            (30, 0.5, "[focus_step_too_far]"),
        ] {
            layer.global_passes = global_passes;
            layer.focus_step_mm = step;
            let mut program = lower(&layer).unwrap();
            let problem = program.focus_step_problem.take().unwrap();
            assert!(problem.contains(code), "{problem}");
            assert_eq!(program, without);
        }
    }

    #[test]
    fn a_layer_that_marks_nothing_cannot_raise_a_focus_step_problem() {
        // A disabled layer has no segments, whatever its step says.
        let layer = line_layer();
        let mut off = line_layer();
        off.enabled = false;
        off.global_passes = 200;
        off.focus_step_mm = 0.5;
        let segments = vec![vector(&layer, &[(0.0, 0.0), (5.0, 0.0)], false)];
        let program = lower_plan_to_galvo(&plan(segments), &[layer, off], &settings()).unwrap();
        assert_eq!(program.focus_step_problem, None);
        assert!(program.strokes.iter().all(|s| s.focus_drop_mm == 0.0));
    }

    /// The focus drop of each stroke of `segments`, with any problem found.
    fn sliced_drops(layer: &Layer, segments: Vec<PlanSegment>) -> (Vec<f64>, Option<String>) {
        let program =
            lower_plan_to_galvo(&plan(segments), std::slice::from_ref(layer), &settings()).unwrap();
        (
            program
                .strokes
                .iter()
                .map(|stroke| stroke.focus_drop_mm)
                .collect(),
            program.focus_step_problem,
        )
    }

    fn sliced_step(layer: &mut Layer, passes: u32, step_mm: f64) {
        let settings = layer.primary_entry_mut().raster_settings.as_mut().unwrap();
        settings.depth_layers = passes;
        settings.depth_focus_step_mm = step_mm;
    }

    #[test]
    fn a_sliced_depth_sub_layer_lowers_the_focus_after_every_pass() {
        let mut layer = depth_layer(Some(beambench_core::DepthCleanup::default()));
        // Three passes of one hatch line each, a cleanup after the second.
        let passes = |layer: &Layer| {
            vec![
                depth_pass(layer, 1, 3, false, 1),
                depth_pass(layer, 2, 3, false, 1),
                depth_pass(layer, 2, 3, true, 1),
                depth_pass(layer, 3, 3, false, 1),
            ]
        };
        sliced_step(&mut layer, 3, 0.0);
        let without = lower_plan_to_galvo(
            &plan(passes(&layer)),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert!(without.strokes.iter().all(|s| s.focus_drop_mm == 0.0));
        sliced_step(&mut layer, 3, 0.02);
        // The cleanup is marked at the height of the pass it follows.
        assert_eq!(
            sliced_drops(&layer, passes(&layer)),
            (vec![0.0, 0.02, 0.02, 0.04], None)
        );
        // Nothing but the drop differs.
        let mut with = lower_plan_to_galvo(
            &plan(passes(&layer)),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        for stroke in &mut with.strokes {
            stroke.focus_drop_mm = 0.0;
        }
        assert_eq!(with, without);
        // A job continued at a later pass starts as low as that pass is.
        assert_eq!(
            sliced_drops(&layer, vec![depth_pass(&layer, 3, 3, false, 1)]).0,
            [0.04]
        );
    }

    #[test]
    fn a_focus_step_per_round_and_one_per_sliced_pass_add_up() {
        let mut layer = depth_layer(None);
        layer.global_passes = 2;
        layer.focus_step_mm = 0.5;
        sliced_step(&mut layer, 2, 0.1);
        let rounds = |layer: &Layer| -> Vec<PlanSegment> {
            (0..2)
                .flat_map(|round| {
                    (1..=2).map(move |pass| {
                        let mut segment = depth_pass(layer, pass, 2, false, 1);
                        segment.wait_mut().unwrap().round = round;
                        segment
                    })
                })
                .collect()
        };
        // Each round starts at its own height and steps down again.
        assert_eq!(
            sliced_drops(&layer, rounds(&layer)),
            (vec![0.0, 0.1, 0.5, 0.6], None)
        );
        // A step per round alone no longer stops at a sliced sub-layer.
        sliced_step(&mut layer, 2, 0.0);
        assert_eq!(
            sliced_drops(&layer, rounds(&layer)),
            (vec![0.0, 0.0, 0.5, 0.5], None)
        );
    }

    #[test]
    fn a_sliced_focus_step_that_cannot_be_followed_is_left_out_with_the_reason() {
        let mut layer = depth_layer(None);
        let pass = |layer: &Layer| vec![depth_pass(layer, 1, 1, false, 2)];
        for (passes, step, rounds, round_step, code) in [
            // Out of range.
            (10, 1.5, 1, 0.0, "[focus_step_invalid]"),
            (10, -0.1, 1, 0.0, "[focus_step_invalid]"),
            // 0.05 mm over 300 passes is 14.95 mm.
            (300, 0.05, 1, 0.0, "[focus_step_too_far]"),
            // 6 mm of passes and 5 mm of rounds.
            (61, 0.1, 11, 0.5, "[focus_step_too_far]"),
        ] {
            sliced_step(&mut layer, passes, step);
            layer.global_passes = rounds;
            layer.focus_step_mm = round_step;
            let (drops, problem) = sliced_drops(&layer, pass(&layer));
            assert!(drops.iter().all(|drop| *drop == 0.0));
            let problem = problem.unwrap();
            assert!(problem.contains(code), "{problem}");
        }
        // Ten millimetres exactly is allowed.
        sliced_step(&mut layer, 101, 0.1);
        layer.global_passes = 1;
        layer.focus_step_mm = 0.0;
        assert_eq!(sliced_drops(&layer, pass(&layer)).1, None);
        // A sliced sub-layer the plan does not engrave raises nothing.
        sliced_step(&mut layer, 300, 0.05);
        let line = line_layer();
        let program = lower_plan_to_galvo(
            &plan(vec![vector(&line, &[(0.0, 0.0), (5.0, 0.0)], false)]),
            &[line.clone(), layer],
            &settings(),
        )
        .unwrap();
        assert_eq!(program.focus_step_problem, None);
    }

    #[test]
    fn duration_counts_the_stroke_end_delay_per_stroke_and_the_list_end_delay_once() {
        let mut layer = line_layer();
        let lines = plan(vec![
            vector(&layer, &[(10.0, 0.0), (20.0, 0.0)], false),
            vector(&layer, &[(10.0, 1.0), (20.0, 1.0)], false),
            vector(&layer, &[(10.0, 2.0), (20.0, 2.0)], false),
        ]);
        let secs = |layer: &Layer| {
            let program =
                lower_plan_to_galvo(&lines, std::slice::from_ref(layer), &settings()).unwrap();
            estimate_galvo_duration_secs(&program, &GalvoTiming::default(), Point2D::zero())
        };
        let timing = |stroke_end_delay_us, mark_end_delay_us| {
            Some(GalvoEntrySettings {
                timing: Some(GalvoTiming {
                    stroke_end_delay_us,
                    mark_end_delay_us,
                    ..Default::default()
                }),
                ..Default::default()
            })
        };
        layer.entries[0].galvo = timing(0, 0);
        let bare = secs(&layer);
        // The wait that closes the list counts once, however many strokes.
        layer.entries[0].galvo = timing(0, 300);
        assert!((secs(&layer) - bare - 300.0e-6).abs() < 1e-12);
        // The stroke end delay counts on each of the three strokes.
        layer.entries[0].galvo = timing(500, 0);
        assert!((secs(&layer) - bare - 1500.0e-6).abs() < 1e-12);
    }

    #[test]
    fn duration_counts_marks_jumps_and_delays() {
        let layer = line_layer();
        // An L shape: 10 mm then 10 mm, one interior corner.
        let program = lower_plan_to_galvo(
            &plan(vec![vector(
                &layer,
                &[(10.0, 0.0), (20.0, 0.0), (20.0, 10.0)],
                false,
            )]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        let timing = GalvoTiming::default();
        let seconds = estimate_galvo_duration_secs(&program, &timing, Point2D::new(0.0, 0.0));
        // Jump 10 mm at 2000 mm/s = 5000 us, plus the short 8 us jump delay
        // because 10 mm is not past the long-jump threshold. Laser on 100 us.
        // Mark 20 mm at 1000 mm/s = 20000 us. One corner at 100 us. Laser off
        // 100 us. Mark end 300 us.
        let expected_us = 5000.0 + 8.0 + 100.0 + 20_000.0 + 100.0 + 100.0 + 300.0;
        assert!((seconds - expected_us / 1.0e6).abs() < 1e-12, "{seconds}");

        // A trace stroke costs jumps only, with the frame timing. 20 mm is a
        // long jump, so it takes the 200 us delay.
        let frame = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![GalvoStroke {
                motion: None,
                kind: GalvoStrokeKind::Trace,
                z_offset_mm: 0.0,
                focus_drop_mm: 0.0,
                points: vec![Point2D::new(0.0, 0.0), Point2D::new(20.0, 0.0)],
            }],
            pass_markers: Vec::new(),
        };
        let seconds = estimate_galvo_duration_secs(&frame, &timing, Point2D::new(0.0, 0.0));
        assert!(
            (seconds - (10_000.0 + 200.0) / 1.0e6).abs() < 1e-12,
            "{seconds}"
        );
        assert_eq!(
            estimate_galvo_duration_secs(&GalvoProgram::default(), &timing, Point2D::new(0.0, 0.0)),
            0.0
        );
    }

    // ---- Sliced depth engraving ----

    fn depth_layer(cleanup: Option<beambench_core::DepthCleanup>) -> Layer {
        let mut layer = Layer::new("Depth", OperationType::Image);
        layer.primary_entry_mut().galvo = Some(GalvoEntrySettings {
            source_id: Some("fiber".to_owned()),
            frequency_khz: Some(50.0),
            pulse_width_ns: Some(100),
            ..GalvoEntrySettings::default()
        });
        layer
            .primary_entry_mut()
            .raster_settings
            .as_mut()
            .unwrap()
            .depth_cleanup = cleanup;
        layer
    }

    /// A binary depth pass with `rows` hatch lines.
    fn depth_pass(layer: &Layer, pass: u32, total: u32, cleanup: bool, rows: usize) -> PlanSegment {
        let scanlines = (0..rows)
            .map(|index| {
                row(
                    10.0 + index as f64 * 0.1,
                    &[(20.0, 30.0)],
                    ScanDirection::LeftToRight,
                )
            })
            .collect();
        let mut segment = raster(layer, scanlines, PowerMode::Binary);
        if let PlanSegment::Raster { depth_pass, .. } = &mut segment {
            *depth_pass = Some(DepthPassTag {
                round: None,
                stack: 0,
                pass,
                total,
                cleanup,
            });
        }
        segment
    }

    #[test]
    fn waits_sit_between_strokes_and_survive_a_segment_that_marks_nothing() {
        let layer = depth_layer(None);
        let waiting = |rows: usize, before_s: f64, after_s: f64| {
            let mut segment = depth_pass(&layer, 1, 1, false, rows);
            *segment.wait_mut().unwrap() = crate::PlanWait {
                before_s,
                after_s,
                ..Default::default()
            };
            segment
        };
        let segments = vec![
            waiting(2, 1.0, 2.0),
            // No rows, so no strokes: its waits are still owed.
            waiting(0, 4.0, 8.0),
            waiting(2, 0.0, 16.0),
        ];
        let program =
            lower_plan_to_galvo(&plan(segments), std::slice::from_ref(&layer), &settings())
                .unwrap();
        assert_eq!(program.strokes.len(), 4);
        let waits: Vec<(usize, f64)> = program
            .waits
            .iter()
            .map(|wait| (wait.before_stroke, wait.seconds))
            .collect();
        assert_eq!(waits, [(0, 1.0), (2, 14.0), (4, 16.0)]);
        assert_eq!(program.wait_before(2), 14.0);
        assert_eq!(program.total_wait_secs(), 31.0);

        let mut silent = program.clone();
        silent.waits.clear();
        let timing = GalvoTiming::default();
        let start = Point2D::new(0.0, 0.0);
        let waited = estimate_galvo_duration_secs(&program, &timing, start)
            - estimate_galvo_duration_secs(&silent, &timing, start);
        assert!((waited - 31.0).abs() < 1e-9, "{waited}");
    }

    #[test]
    fn a_one_pass_depth_stack_keeps_a_marker_for_every_round() {
        let layer = depth_layer(None);
        let rounds: Vec<PlanSegment> = (1..=3)
            .map(|round| {
                let mut segment = depth_pass(&layer, 1, 1, false, 2);
                if let PlanSegment::Raster {
                    depth_pass: Some(tag),
                    ..
                } = &mut segment
                {
                    tag.round = Some(beambench_common::DepthRound { round, of: 3 });
                }
                segment
            })
            .collect();
        let program =
            lower_plan_to_galvo(&plan(rounds), std::slice::from_ref(&layer), &settings()).unwrap();
        let markers: Vec<(u32, usize)> = program
            .pass_markers
            .iter()
            .map(|marker| (marker.round.unwrap().round, marker.first_stroke))
            .collect();
        assert_eq!(markers, [(1, 0), (2, 2), (3, 4)]);
    }

    #[test]
    fn a_depth_stack_lowers_to_hatch_strokes_with_one_marker_per_pass() {
        let layer = depth_layer(None);
        let program = lower_plan_to_galvo(
            &plan(vec![
                depth_pass(&layer, 1, 3, false, 4),
                depth_pass(&layer, 2, 3, false, 3),
                depth_pass(&layer, 3, 3, false, 2),
            ]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(program.strokes.len(), 9);
        assert_eq!(
            program.pass_markers,
            vec![
                GalvoPassMarker {
                    round: None,
                    pass: 1,
                    total: 3,
                    first_stroke: 0
                },
                GalvoPassMarker {
                    round: None,
                    pass: 2,
                    total: 3,
                    first_stroke: 4
                },
                GalvoPassMarker {
                    round: None,
                    pass: 3,
                    total: 3,
                    first_stroke: 7
                },
            ]
        );
    }

    #[test]
    fn two_stacks_running_the_same_pass_share_one_marker() {
        let layer = depth_layer(None);
        let mut second = depth_pass(&layer, 1, 2, false, 2);
        if let PlanSegment::Raster {
            depth_pass: Some(tag),
            ..
        } = &mut second
        {
            tag.stack = 1;
        }
        let program = lower_plan_to_galvo(
            &plan(vec![
                depth_pass(&layer, 1, 2, false, 2),
                second,
                depth_pass(&layer, 2, 2, false, 1),
            ]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        let passes: Vec<(u32, usize)> = program
            .pass_markers
            .iter()
            .map(|marker| (marker.pass, marker.first_stroke))
            .collect();
        assert_eq!(passes, [(1, 0), (2, 4)]);
    }

    #[test]
    fn cleanup_strokes_use_the_cleanup_frequency_and_pulse_width() {
        let layer = depth_layer(Some(beambench_core::DepthCleanup {
            frequency_khz: Some(60.0),
            pulse_width_ns: Some(200),
            ..Default::default()
        }));
        let program = lower_plan_to_galvo(
            &plan(vec![
                depth_pass(&layer, 1, 1, false, 2),
                depth_pass(&layer, 1, 1, true, 2),
            ]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(program.params.len(), 2);
        assert_eq!(
            (
                program.params[0].frequency_khz,
                program.params[0].pulse_width_ns
            ),
            (50.0, Some(100))
        );
        assert_eq!(
            (
                program.params[1].frequency_khz,
                program.params[1].pulse_width_ns
            ),
            (60.0, Some(200))
        );
        assert_eq!(
            program.strokes[3].kind,
            GalvoStrokeKind::Mark { params_index: 1 }
        );
        assert_eq!(program.pass_markers.len(), 1, "a cleanup adds no marker");
    }

    #[test]
    fn a_cleanup_without_its_own_frequency_uses_the_entry_frequency() {
        let layer = depth_layer(Some(beambench_core::DepthCleanup::default()));
        let program = lower_plan_to_galvo(
            &plan(vec![depth_pass(&layer, 1, 1, true, 1)]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert_eq!(program.params[0].frequency_khz, 50.0);
        assert_eq!(program.params[0].pulse_width_ns, Some(100));
    }

    #[test]
    fn saved_bsl_fiber_timing_limits_main_and_cleanup_frequencies() {
        let mut settings = settings();
        settings.sources[0].frequency_khz_max = 4000.0;
        let pen = beambench_core::galvo::BslPenPulseDefaults {
            pulse_width_us: 1.0,
            mopa_width_ns: 10,
        };
        settings.sources[0].g3_pen_pulses = Some(pen);
        for cleanup in [false, true] {
            for frequency in [1000., 1001.] {
                let mut layer = depth_layer(Some(beambench_core::DepthCleanup {
                    frequency_khz: Some(frequency),
                    ..Default::default()
                }));
                if !cleanup {
                    layer
                        .primary_entry_mut()
                        .galvo
                        .as_mut()
                        .unwrap()
                        .frequency_khz = Some(frequency);
                }
                let result = lower_plan_to_galvo(
                    &plan(vec![depth_pass(&layer, 1, 1, cleanup, 1)]),
                    &[layer],
                    &settings,
                );
                if frequency == 1000. {
                    result.unwrap();
                } else {
                    assert!(matches!(
                        result,
                        Err(GalvoPlanError::FrequencyOutOfRange { max_khz: 1000., .. })
                    ));
                }
            }
        }
        settings.sources[1].g3_pen_pulses = Some(pen);
        settings.sources[1].frequency_khz_max = 4000.;
        assert_eq!(settings.sources[1].max_job_frequency_khz(), 4000.);
    }

    #[test]
    fn a_cleanup_frequency_outside_the_source_range_is_refused() {
        let layer = depth_layer(Some(beambench_core::DepthCleanup {
            frequency_khz: Some(100.0),
            ..Default::default()
        }));
        let error = lower_plan_to_galvo(
            &plan(vec![depth_pass(&layer, 1, 1, true, 1)]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap_err();
        assert!(
            matches!(error, GalvoPlanError::FrequencyOutOfRange { requested_khz, .. } if requested_khz == 100.0),
            "{error:?}"
        );
    }

    #[test]
    fn a_plan_without_depth_tags_has_no_markers() {
        let layer = line_layer();
        let program = lower_plan_to_galvo(
            &plan(vec![vector(&layer, &[(10.0, 10.0), (20.0, 10.0)], false)]),
            std::slice::from_ref(&layer),
            &settings(),
        )
        .unwrap();
        assert!(program.pass_markers.is_empty());
    }

    #[test]
    fn the_duration_estimate_grows_with_every_pass() {
        let layer = depth_layer(None);
        let estimate = |passes: u32| {
            let segments = (1..=passes)
                .map(|pass| depth_pass(&layer, pass, passes, false, 5))
                .collect();
            let program =
                lower_plan_to_galvo(&plan(segments), std::slice::from_ref(&layer), &settings())
                    .unwrap();
            // Start on the first hatch so the opening jump adds nothing.
            estimate_galvo_duration_secs(
                &program,
                &GalvoTiming::default(),
                Point2D::new(20.0, 10.0),
            )
        };
        assert!(estimate(4) > estimate(2) * 1.9);
    }

    #[test]
    fn lowering_is_deterministic() {
        let layer = Layer::new("Fill", OperationType::Fill);
        let job = plan(vec![raster(
            &layer,
            vec![
                row(
                    10.0,
                    &[(20.0, 30.0), (40.0, 45.0)],
                    ScanDirection::LeftToRight,
                ),
                row(10.1, &[(20.0, 30.0)], ScanDirection::RightToLeft),
            ],
            PowerMode::Binary,
        )]);
        let first = lower_plan_to_galvo(&job, std::slice::from_ref(&layer), &settings()).unwrap();
        let second = lower_plan_to_galvo(&job, std::slice::from_ref(&layer), &settings()).unwrap();
        assert_eq!(first, second);
    }
}
