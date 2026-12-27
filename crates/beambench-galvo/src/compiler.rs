//! Compile a galvo program into the board-neutral command list.
//!
//! Positions are quantized once onto the 16-bit field. A point outside the
//! field is refused; it is never clamped onto the edge, because that would
//! mark somewhere the operator did not ask for.

use beambench_common::geometry::Point2D;
use beambench_core::galvo::{GalvoProfileSettings, GalvoSettingsError};
use beambench_planner::{GalvoProgram, GalvoStrokeKind};
use thiserror::Error;

use crate::command::{FIELD_CENTRE, FieldPoint, GalvoCommand, GalvoCommandList, GalvoListParams};

/// Largest distance from the centre in field units. The field spans 1 to
/// 65535 so the centre is exactly [`FIELD_CENTRE`] and both edges are the
/// same distance from it.
const HALF_RANGE: f64 = 32_767.0;
/// Rounding slack at the field edge, in millimetres. Geometry that sits on
/// the edge can land a hair outside after earlier arithmetic.
const EDGE_TOLERANCE_MM: f64 = 1.0e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalvoCompileConfig {
    /// Limit for a materialized list. Streaming uses the planner work budget.
    pub max_commands: usize,
}

impl Default for GalvoCompileConfig {
    fn default() -> Self {
        Self {
            // Room for a sliced depth engraving of a few hundred passes.
            max_commands: 10_000_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum GalvoCompileError {
    #[error("{0}")]
    Output(String),
    #[error(transparent)]
    Settings(#[from] GalvoSettingsError),
    #[error(
        "the job reaches ({x_mm:.3}, {y_mm:.3}) mm, outside the {width_mm} x {height_mm} mm field"
    )]
    OutsideField {
        x_mm: f64,
        y_mm: f64,
        width_mm: f64,
        height_mm: f64,
    },
    #[error("the job contains a coordinate that is not a number")]
    InvalidCoordinate,
    #[error("the job needs more than {limit} commands")]
    CommandLimit { limit: usize },
    #[error("the job has nothing to mark or trace")]
    EmptyJob,
    #[error("a job cannot mix framing and marking")]
    MixedTraceAndMark,
    #[error("the job refers to laser parameters that do not exist")]
    UnknownParameters,
    #[error("the job refers to a laser source this machine does not have")]
    UnknownSource,
}

/// Map a workspace position in millimetres onto the field.
pub fn field_point(
    point: Point2D,
    settings: &GalvoProfileSettings,
) -> Result<FieldPoint, GalvoCompileError> {
    if !(point.x.is_finite() && point.y.is_finite()) {
        return Err(GalvoCompileError::InvalidCoordinate);
    }
    let (width, height) = (settings.field_width_mm, settings.field_height_mm);
    let inside =
        |value: f64, size: f64| value >= -EDGE_TOLERANCE_MM && value <= size + EDGE_TOLERANCE_MM;
    if !(inside(point.x, width) && inside(point.y, height)) {
        return Err(GalvoCompileError::OutsideField {
            x_mm: point.x,
            y_mm: point.y,
            width_mm: width,
            height_mm: height,
        });
    }
    // Position as a fraction of the field, -0.5 to 0.5 from the centre.
    let fraction = orient_axes(
        Point2D::new(
            point.x.clamp(0.0, width) / width - 0.5,
            point.y.clamp(0.0, height) / height - 0.5,
        ),
        settings,
        1.0,
        1.0,
    );
    let quantize = |fraction: f64| {
        let units = f64::from(FIELD_CENTRE) + (fraction * 2.0 * HALF_RANGE).round();
        units as u16
    };
    Ok(FieldPoint::new(quantize(fraction.x), quantize(fraction.y)))
}

/// Apply the job profile's axis orientation in centered millimeters, before
/// the SDK applies the machine's own scanner and lens correction.
pub fn oriented_centered_mm(point: Point2D, settings: &GalvoProfileSettings) -> Point2D {
    orient_axes(
        point,
        settings,
        settings.field_width_mm,
        settings.field_height_mm,
    )
}

fn orient_axes(
    mut p: Point2D,
    settings: &GalvoProfileSettings,
    width: f64,
    height: f64,
) -> Point2D {
    if settings.swap_xy {
        std::mem::swap(&mut p.x, &mut p.y);
        if width != height {
            p.x = p.x / height * width;
            p.y = p.y / width * height;
        }
    }
    if settings.flip_x {
        p.x = -p.x;
    }
    if settings.flip_y {
        p.y = -p.y;
    }
    p
}

/// Compile a program. A marking program selects parameters only when they
/// change and never touches the pointer. A framing program switches the
/// pointer and holds no mark and no parameters, so it cannot fire a source.
pub fn compile_galvo_program(
    program: &GalvoProgram,
    settings: &GalvoProfileSettings,
    config: &GalvoCompileConfig,
) -> Result<GalvoCommandList, GalvoCompileError> {
    compile_galvo_program_with_pass_starts(program, settings, config).map(|(list, _)| list)
}

/// Compile a program and say where each of its depth passes begins: for
/// every entry of `program.pass_markers`, in order, the index of the first
/// command of that pass.
pub fn compile_galvo_program_with_pass_starts(
    program: &GalvoProgram,
    settings: &GalvoProfileSettings,
    config: &GalvoCompileConfig,
) -> Result<(GalvoCommandList, Vec<usize>), GalvoCompileError> {
    let mut commands = Vec::new();
    let starts = visit_program(program, settings, config, |command, _| {
        commands.push(command);
        Ok(())
    })?;
    Ok((GalvoCommandList { commands }, starts))
}

/// Count the actual marks after field quantization without recording a
/// copy of every mark on a virtual board.
pub fn mark_counts(
    program: &GalvoProgram,
    settings: &GalvoProfileSettings,
) -> Result<Vec<usize>, GalvoCompileError> {
    let mut counts = vec![0; settings.sources.len()];
    let mut active = None;
    let result = visit_runs(
        program,
        settings,
        &GalvoCompileConfig {
            max_commands: usize::MAX,
        },
        true,
        |command, _, run| {
            match command {
                GalvoCommand::SetParameters(params) => active = Some(params.source_index),
                GalvoCommand::Mark(_)
                | GalvoCommand::SmoothMark(_)
                | GalvoCommand::MarkPoint { .. } => {
                    counts[active.ok_or(GalvoCompileError::UnknownParameters)?] +=
                        run.map_or(1, |r| r.count);
                }
                _ => {}
            }
            Ok(())
        },
    );
    match result {
        Ok(_) | Err(GalvoCompileError::EmptyJob) => Ok(counts),
        Err(e) => Err(e),
    }
}

/// Compile in execution order with one pending destination. The second
/// argument to emit is the cumulative number of passes started.
pub fn visit_program(
    program: &GalvoProgram,
    settings: &GalvoProfileSettings,
    config: &GalvoCompileConfig,
    mut emit: impl FnMut(GalvoCommand, usize) -> Result<(), GalvoCompileError>,
) -> Result<Vec<usize>, GalvoCompileError> {
    visit_runs(program, settings, config, false, |command, n, _| {
        emit(command, n)
    })
}

/// A run follows a positioning jump. All destinations are distinct from
/// their predecessor. JCZ needs one MarkTo each, plus changes of delay.
#[derive(Clone, Copy)]
pub(crate) struct MarkRun {
    first: (FieldPoint, bool),
    pub last: (FieldPoint, bool),
    pub changes: usize,
    pub count: usize,
}

type Emit<'a> =
    dyn FnMut(GalvoCommand, usize, Option<MarkRun>) -> Result<(), GalvoCompileError> + 'a;

pub(crate) fn visit_runs(
    program: &GalvoProgram,
    settings: &GalvoProfileSettings,
    config: &GalvoCompileConfig,
    summarize: bool,
    mut emit: impl FnMut(GalvoCommand, usize, Option<MarkRun>) -> Result<(), GalvoCompileError>,
) -> Result<Vec<usize>, GalvoCompileError> {
    let mut checked = std::collections::HashMap::new();
    settings.validate()?;
    let strokes = program
        .strokes
        .iter()
        .enumerate()
        .filter(|(_, stroke)| {
            stroke.motion.is_some()
                || stroke.points.len() >= 2
                || (matches!(stroke.kind, GalvoStrokeKind::Dots { .. })
                    && !stroke.points.is_empty())
        })
        .collect::<Vec<_>>();
    if strokes.is_empty() {
        return Err(GalvoCompileError::EmptyJob);
    }
    let tracing = strokes
        .iter()
        .any(|(_, stroke)| stroke.kind == GalvoStrokeKind::Trace);
    if tracing
        && strokes
            .iter()
            .any(|(_, stroke)| stroke.kind != GalvoStrokeKind::Trace)
    {
        return Err(GalvoCompileError::MixedTraceAndMark);
    }

    let mut list = Builder {
        count: 0,
        passes: 0,
        emit: &mut emit,
        limit: config.max_commands,
    };
    let mut pass_starts = Vec::with_capacity(program.pass_markers.len());
    if tracing {
        let center_x = settings.field_width_mm / 2.0;
        let center_y = settings.field_height_mm / 2.0;
        list.push(GalvoCommand::Pointer { on: true })?;
        for (_, stroke) in &strokes {
            let mut last = None;
            for (point, _) in stroke.samples(&[]) {
                // Scale the framing pointer around the field centre (to match
                // chromatic magnification differences) and shift by its offset
                // so the pointer lands on the outline.
                let scaled_x = if settings.pointer_scale_x_pct == 100.0 {
                    point.x
                } else {
                    center_x + (point.x - center_x) * (settings.pointer_scale_x_pct / 100.0)
                };
                let scaled_y = if settings.pointer_scale_y_pct == 100.0 {
                    point.y
                } else {
                    center_y + (point.y - center_y) * (settings.pointer_scale_y_pct / 100.0)
                };
                let aimed = Point2D::new(
                    scaled_x - settings.pointer_offset_x_mm,
                    scaled_y - settings.pointer_offset_y_mm,
                );
                let target = field_point(aimed, settings)?;
                if last != Some(target) {
                    list.push(GalvoCommand::Jump(target))?;
                    last = Some(target);
                }
            }
        }
        list.push(GalvoCommand::Pointer { on: false })?;
    } else {
        let parameters = |params_index: usize| -> Result<GalvoCommand, GalvoCompileError> {
            let params = program
                .params
                .get(params_index)
                .ok_or(GalvoCompileError::UnknownParameters)?;
            if params.source_index >= settings.sources.len() {
                return Err(GalvoCompileError::UnknownSource);
            }
            Ok(GalvoCommand::set_parameters(GalvoListParams {
                source_index: params.source_index,
                power_percent: params.power_percent,
                mark_speed_mm_s: params.speed_mm_min / 60.0,
                frequency_khz: params.frequency_khz,
                pulse_width_ns: params.pulse_width_ns,
                timing: params.timing,
            }))
        };
        let mut active = None;
        let mut waits = program.waits.iter().peekable();
        for (stroke_index, stroke) in &strokes {
            // A wait comes before the pass it precedes is reported, and is
            // sent even when the stroke after it is too small to mark.
            while let Some(wait) = waits.next_if(|wait| wait.before_stroke <= *stroke_index) {
                list.push_wait(wait.seconds)?;
            }
            // A pass begins at the first command made for its first stroke.
            while let Some(marker) = program.pass_markers.get(pass_starts.len())
                && marker.first_stroke <= *stroke_index
            {
                pass_starts.push(list.count);
                list.passes += 1;
            }
            if let GalvoStrokeKind::Dots {
                params_index,
                ticks,
            } = stroke.kind
            {
                if active != Some(params_index) {
                    list.push(parameters(params_index)?)?;
                    active = Some(params_index);
                }
                for &point in &stroke.points {
                    list.push(GalvoCommand::Jump(field_point(point, settings)?))?;
                    list.push(GalvoCommand::MarkPoint { ticks })?;
                }
                continue;
            }
            let GalvoStrokeKind::Mark { params_index } = stroke.kind else {
                continue;
            };
            let flags = program
                .smooth_points
                .get(*stroke_index)
                .map_or(&[][..], Vec::as_slice);
            let mut samples = stroke.samples(flags);
            let Some((first, _)) = samples.next() else {
                continue;
            };
            let first = field_point(first, settings)?;
            let mut pending = None;
            for (point, smooth) in &mut samples {
                let target = field_point(point, settings)?;
                if target != first {
                    pending = Some((target, smooth));
                    break;
                }
            }
            let Some((mut at, mut smooth)) = pending else {
                continue;
            };
            if active != Some(params_index) {
                list.push(parameters(params_index)?)?;
                active = Some(params_index);
            }
            list.push(GalvoCommand::Jump(first))?;
            let mark = |p, s| {
                if s {
                    GalvoCommand::SmoothMark(p)
                } else {
                    GalvoCommand::Mark(p)
                }
            };
            let key = stroke
                .motion
                .as_ref()
                .filter(|_| summarize)
                .map(|m| m.identity());
            if let Some(key) = &key
                && let Some(&run) = checked.get(key)
            {
                list.run(run)?;
                continue;
            }
            let mut run = None::<MarkRun>;
            let mut destination = |target, flag| -> Result<(), GalvoCompileError> {
                if key.is_none() {
                    return list.push(mark(target, flag));
                }
                let r = run.get_or_insert(MarkRun {
                    first: (target, flag),
                    last: (target, flag),
                    changes: 0,
                    count: 0,
                });
                r.changes += usize::from(r.last.1 != flag);
                r.last = (target, flag);
                r.count += 1;
                Ok(())
            };
            let mut before = None;
            for (point, flag) in samples {
                let target = field_point(point, settings)?;
                if target == at {
                    smooth &= flag;
                } else {
                    destination(at, smooth)?;
                    before = Some(smooth);
                    at = target;
                    smooth = flag;
                }
            }
            // Nothing follows the last mark, so it has no corner of its own.
            // Leave the pause as it is: a board then never has to change it
            // along a plain curve, with the laser on.
            destination(at, before.unwrap_or(smooth))?;
            if let (Some(key), Some(run)) = (key, run) {
                checked.insert(key, run);
                list.run(run)?;
            }
        }
        if active.is_none() {
            return Err(GalvoCompileError::EmptyJob);
        }
        for wait in waits {
            list.push_wait(wait.seconds)?;
        }
    }
    // A pass whose strokes all came out empty begins where the job ends.
    pass_starts.resize(program.pass_markers.len(), list.count);
    list.passes = pass_starts.len();
    list.push(GalvoCommand::End)?;
    Ok(pass_starts)
}

struct Builder<'a> {
    count: usize,
    passes: usize,
    emit: &'a mut Emit<'a>,
    limit: usize,
}
impl Builder<'_> {
    fn push(&mut self, command: GalvoCommand) -> Result<(), GalvoCompileError> {
        if self.count >= self.limit {
            return Err(GalvoCompileError::CommandLimit { limit: self.limit });
        }
        self.count += 1;
        (self.emit)(command, self.passes, None)
    }

    fn run(&mut self, run: MarkRun) -> Result<(), GalvoCompileError> {
        if run.count > self.limit - self.count {
            return Err(GalvoCompileError::CommandLimit { limit: self.limit });
        }
        self.count += run.count;
        let command = if run.first.1 {
            GalvoCommand::SmoothMark(run.first.0)
        } else {
            GalvoCommand::Mark(run.first.0)
        };
        (self.emit)(command, self.passes, Some(run))
    }

    /// Hold still with the laser off for `seconds`.
    fn push_wait(&mut self, seconds: f64) -> Result<(), GalvoCompileError> {
        let micros = (seconds * 1.0e6).round().clamp(0.0, f64::from(u32::MAX)) as u32;
        if micros == 0 {
            return Ok(());
        }
        self.push(GalvoCommand::Delay { micros })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::galvo::{GalvoSource, GalvoTiming};
    use beambench_planner::{GalvoMarkParams, GalvoStroke};

    fn settings() -> GalvoProfileSettings {
        GalvoProfileSettings {
            field_width_mm: 100.0,
            field_height_mm: 200.0,
            sources: vec![GalvoSource::default()],
            ..GalvoProfileSettings::default()
        }
    }

    fn params(power_percent: f64) -> GalvoMarkParams {
        GalvoMarkParams {
            source_index: 0,
            power_percent,
            speed_mm_min: 60_000.0,
            frequency_khz: 30.0,
            pulse_width_ns: None,
            timing: GalvoTiming::default(),
        }
    }

    fn mark(params_index: usize, points: &[(f64, f64)]) -> GalvoStroke {
        GalvoStroke {
            motion: None,
            kind: GalvoStrokeKind::Mark { params_index },
            z_offset_mm: 0.0,
            focus_drop_mm: 0.0,
            points: points.iter().map(|(x, y)| Point2D::new(*x, *y)).collect(),
        }
    }

    fn trace(points: &[(f64, f64)]) -> GalvoStroke {
        GalvoStroke {
            motion: None,
            kind: GalvoStrokeKind::Trace,
            z_offset_mm: 0.0,
            focus_drop_mm: 0.0,
            points: points.iter().map(|(x, y)| Point2D::new(*x, *y)).collect(),
        }
    }

    fn compile(program: &GalvoProgram) -> Result<GalvoCommandList, GalvoCompileError> {
        compile_galvo_program(program, &settings(), &GalvoCompileConfig::default())
    }

    #[test]
    fn waits_are_sent_between_strokes_ahead_of_the_pass_they_precede() {
        use beambench_planner::GalvoWait;
        let stroke = |y: f64| mark(0, &[(10.0, y), (20.0, y)]);
        let mut program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(10.0)],
            strokes: vec![
                stroke(30.0),
                // Too small to mark: the waits around it are still sent.
                mark(0, &[(10.0, 31.0), (10.0, 31.0)]),
                stroke(32.0),
            ],
            pass_markers: vec![beambench_planner::GalvoPassMarker {
                round: None,
                pass: 1,
                total: 1,
                first_stroke: 2,
            }],
        };
        let plain = compile(&program).unwrap();
        program.waits = vec![
            GalvoWait {
                before_stroke: 1,
                seconds: 0.5,
            },
            GalvoWait {
                before_stroke: 2,
                seconds: 2.0,
            },
            GalvoWait {
                before_stroke: 3,
                seconds: 60.0,
            },
        ];
        let (list, pass_starts) = compile_galvo_program_with_pass_starts(
            &program,
            &settings(),
            &GalvoCompileConfig::default(),
        )
        .unwrap();
        let delays: Vec<(usize, u32)> = list
            .commands
            .iter()
            .enumerate()
            .filter_map(|(index, command)| match command {
                GalvoCommand::Delay { micros } => Some((index, *micros)),
                _ => None,
            })
            .collect();
        // Parameters, jump, mark; both waits; the pass; jump, mark; the last wait; end.
        assert_eq!(delays, [(3, 500_000), (4, 2_000_000), (7, 60_000_000)]);
        assert_eq!(pass_starts, [5]);
        assert_eq!(list.commands.last(), Some(&GalvoCommand::End));
        // Without waits the list is the one compiled before waits existed.
        let without: Vec<&GalvoCommand> = list
            .commands
            .iter()
            .filter(|command| !matches!(command, GalvoCommand::Delay { .. }))
            .collect();
        assert_eq!(without, plain.commands.iter().collect::<Vec<_>>());
    }

    #[test]
    fn pass_starts_point_at_the_first_command_of_each_pass() {
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(10.0)],
            strokes: vec![
                // An outline: one set of parameters, one jump, four marks.
                mark(
                    0,
                    &[
                        (10.0, 10.0),
                        (20.0, 10.0),
                        (20.0, 20.0),
                        (10.0, 20.0),
                        (10.0, 10.0),
                    ],
                ),
                mark(0, &[(10.0, 30.0), (20.0, 30.0)]),
                // A stroke with nothing to mark makes no command.
                mark(0, &[(10.0, 31.0), (10.0, 31.0)]),
                mark(0, &[(10.0, 32.0), (20.0, 32.0)]),
            ],
            pass_markers: vec![
                beambench_planner::GalvoPassMarker {
                    round: None,
                    pass: 1,
                    total: 3,
                    first_stroke: 1,
                },
                beambench_planner::GalvoPassMarker {
                    round: None,
                    pass: 2,
                    total: 3,
                    first_stroke: 2,
                },
                beambench_planner::GalvoPassMarker {
                    round: None,
                    pass: 3,
                    total: 3,
                    first_stroke: 4,
                },
            ],
        };
        let (list, starts) = compile_galvo_program_with_pass_starts(
            &program,
            &settings(),
            &GalvoCompileConfig::default(),
        )
        .unwrap();
        // 6 outline commands, then 2 per hatch, then the end.
        assert_eq!(list.commands.len(), 11);
        assert_eq!(starts, [6, 8, 10]);
    }

    #[test]
    fn centre_of_field_is_0x8000() {
        assert_eq!(
            field_point(Point2D::new(50.0, 100.0), &settings()),
            Ok(FieldPoint::new(0x8000, 0x8000))
        );
    }

    #[test]
    fn corners_map_to_1_and_65535() {
        let settings = settings();
        assert_eq!(
            field_point(Point2D::new(0.0, 0.0), &settings),
            Ok(FieldPoint::new(1, 1))
        );
        assert_eq!(
            field_point(Point2D::new(100.0, 200.0), &settings),
            Ok(FieldPoint::new(65_535, 65_535))
        );
        // A quarter of the way across each axis, whatever the axis length.
        assert_eq!(
            field_point(Point2D::new(25.0, 50.0), &settings),
            Ok(FieldPoint::new(0x8000 - 16_384, 0x8000 - 16_384))
        );
    }

    #[test]
    fn flip_and_swap_apply_before_quantizing() {
        let point = Point2D::new(25.0, 200.0);
        let low = 0x8000 - 16_384;
        let high = 0x8000 + 16_384;
        let mut flipped = settings();
        flipped.flip_x = true;
        assert_eq!(
            field_point(point, &flipped),
            Ok(FieldPoint::new(high, 65_535))
        );
        flipped.flip_y = true;
        assert_eq!(field_point(point, &flipped), Ok(FieldPoint::new(high, 1)));
        let mut swapped = settings();
        swapped.swap_xy = true;
        assert_eq!(
            field_point(point, &swapped),
            Ok(FieldPoint::new(65_535, low))
        );
        // Swap happens first, then the flips act on the mirror axes.
        swapped.flip_x = true;
        assert_eq!(field_point(point, &swapped), Ok(FieldPoint::new(1, low)));
    }

    #[test]
    fn point_outside_field_is_refused_not_clamped() {
        let settings = settings();
        for (x, y) in [
            (-0.001, 10.0),
            (100.001, 10.0),
            (10.0, -0.001),
            (10.0, 200.001),
        ] {
            assert_eq!(
                field_point(Point2D::new(x, y), &settings),
                Err(GalvoCompileError::OutsideField {
                    x_mm: x,
                    y_mm: y,
                    width_mm: 100.0,
                    height_mm: 200.0,
                })
            );
        }
        // Rounding noise on the edge itself is accepted and lands on the edge.
        assert_eq!(
            field_point(Point2D::new(100.000_000_1, -0.000_000_1), &settings),
            Ok(FieldPoint::new(65_535, 1))
        );
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![mark(0, &[(10.0, 10.0), (150.0, 10.0)])],
            pass_markers: Vec::new(),
        };
        assert!(matches!(
            compile(&program),
            Err(GalvoCompileError::OutsideField { .. })
        ));
    }

    #[test]
    fn nan_is_refused() {
        for point in [
            Point2D::new(f64::NAN, 1.0),
            Point2D::new(1.0, f64::INFINITY),
        ] {
            assert_eq!(
                field_point(point, &settings()),
                Err(GalvoCompileError::InvalidCoordinate)
            );
        }
    }

    #[test]
    fn parameters_are_emitted_only_on_change() {
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0), params(60.0)],
            strokes: vec![
                mark(0, &[(10.0, 10.0), (20.0, 10.0)]),
                mark(0, &[(10.0, 20.0), (20.0, 20.0)]),
                mark(1, &[(10.0, 30.0), (20.0, 30.0)]),
                mark(0, &[(10.0, 40.0), (20.0, 40.0)]),
            ],
            pass_markers: Vec::new(),
        };
        let list = compile(&program).unwrap();
        let powers = list
            .commands
            .iter()
            .filter_map(|command| match command {
                GalvoCommand::SetParameters(params) => Some(params.power_percent),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(powers, vec![40.0, 60.0, 40.0]);
        assert_eq!(list.mark_count(), 4);
        assert_eq!(list.jump_count(), 4);
        // Speed is carried in mm/s for the board.
        assert!(matches!(
            &list.commands[0],
            GalvoCommand::SetParameters(params) if params.mark_speed_mm_s == 1000.0
        ));
    }

    #[test]
    fn every_list_ends_with_end_and_has_only_one() {
        let marking = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![mark(0, &[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)])],
            pass_markers: Vec::new(),
        };
        let framing = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![trace(&[(10.0, 10.0), (20.0, 10.0)])],
            pass_markers: Vec::new(),
        };
        for program in [marking, framing] {
            let list = compile(&program).unwrap();
            assert_eq!(list.commands.last(), Some(&GalvoCommand::End));
            assert_eq!(
                list.commands
                    .iter()
                    .filter(|command| **command == GalvoCommand::End)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn frame_list_has_pointer_and_no_mark_or_parameters() {
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![trace(&[
                (10.0, 10.0),
                (20.0, 10.0),
                (20.0, 20.0),
                (10.0, 10.0),
            ])],
            pass_markers: Vec::new(),
        };
        let list = compile(&program).unwrap();
        assert!(list.is_zero_output());
        assert_eq!(list.commands[0], GalvoCommand::Pointer { on: true });
        assert_eq!(
            list.commands[list.commands.len() - 2],
            GalvoCommand::Pointer { on: false }
        );
        assert_eq!(list.jump_count(), 4);
    }

    #[test]
    fn pointer_offset_moves_the_frame_and_is_bounds_checked() {
        let mut offset = settings();
        offset.pointer_offset_x_mm = 5.0;
        offset.pointer_offset_y_mm = -10.0;
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![trace(&[(55.0, 90.0), (60.0, 90.0)])],
            pass_markers: Vec::new(),
        };
        let list =
            compile_galvo_program(&program, &offset, &GalvoCompileConfig::default()).unwrap();
        // 55 - 5 = 50 mm and 90 + 10 = 100 mm: the field centre.
        assert_eq!(list.commands[1], GalvoCommand::Jump(FieldPoint::CENTRE));

        let near_edge = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![trace(&[(2.0, 90.0), (60.0, 90.0)])],
            pass_markers: Vec::new(),
        };
        assert!(matches!(
            compile_galvo_program(&near_edge, &offset, &GalvoCompileConfig::default()),
            Err(GalvoCompileError::OutsideField { .. })
        ));
        // Marks ignore the pointer offset.
        let marking = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![mark(0, &[(50.0, 100.0), (60.0, 100.0)])],
            pass_markers: Vec::new(),
        };
        let list =
            compile_galvo_program(&marking, &offset, &GalvoCompileConfig::default()).unwrap();
        assert_eq!(list.commands[1], GalvoCommand::Jump(FieldPoint::CENTRE));
    }

    #[test]
    fn pointer_scale_scales_framing_around_field_center_and_ignores_marks() {
        let mut scaled = settings();
        // Field is 100 x 200 mm -> center is (50, 100).
        scaled.pointer_scale_x_pct = 110.0;
        scaled.pointer_scale_y_pct = 90.0;
        scaled.pointer_offset_x_mm = 2.0;
        scaled.pointer_offset_y_mm = -4.0;
        // (70, 140) is (+20, +40) from center -> scaled (+22, +36) -> (72, 136) -> offset (70, 140).
        // (50, 100) is center -> scaled (50, 100) -> offset (48, 104).
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![trace(&[(50.0, 100.0), (70.0, 140.0)])],
            pass_markers: Vec::new(),
        };
        let list =
            compile_galvo_program(&program, &scaled, &GalvoCompileConfig::default()).unwrap();
        assert_eq!(
            list.commands[1],
            GalvoCommand::Jump(field_point(Point2D::new(48.0, 104.0), &scaled).unwrap())
        );
        assert_eq!(
            list.commands[2],
            GalvoCommand::Jump(field_point(Point2D::new(70.0, 140.0), &scaled).unwrap())
        );

        // Scaling past the edge is refused rather than clamped.
        let out_of_bounds = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![trace(&[(98.0, 100.0), (99.0, 100.0)])],
            pass_markers: Vec::new(),
        };
        assert!(matches!(
            compile_galvo_program(&out_of_bounds, &scaled, &GalvoCompileConfig::default()),
            Err(GalvoCompileError::OutsideField { .. })
        ));

        // Marking ignores pointer scale completely.
        let marking = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![mark(0, &[(70.0, 140.0), (80.0, 140.0)])],
            pass_markers: Vec::new(),
        };
        let list =
            compile_galvo_program(&marking, &scaled, &GalvoCompileConfig::default()).unwrap();
        assert_eq!(
            list.commands[1],
            GalvoCommand::Jump(field_point(Point2D::new(70.0, 140.0), &scaled).unwrap())
        );
    }

    #[test]
    fn zero_length_marks_are_dropped() {
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![
                // Collapses to one field position: no jump, no mark.
                mark(0, &[(10.0, 10.0), (10.0, 10.000_000_1)]),
                // The repeated middle point is marked once.
                mark(0, &[(10.0, 20.0), (20.0, 20.0), (20.0, 20.0), (30.0, 20.0)]),
            ],
            pass_markers: Vec::new(),
        };
        let list = compile(&program).unwrap();
        assert_eq!(list.jump_count(), 1);
        assert_eq!(list.mark_count(), 2);

        let only_dots = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![mark(0, &[(10.0, 10.0), (10.0, 10.0)])],
            pass_markers: Vec::new(),
        };
        assert_eq!(compile(&only_dots), Err(GalvoCompileError::EmptyJob));
    }

    #[test]
    fn empty_mixed_and_inconsistent_programs_are_refused() {
        assert_eq!(
            compile(&GalvoProgram::default()),
            Err(GalvoCompileError::EmptyJob)
        );
        let mixed = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![
                mark(0, &[(10.0, 10.0), (20.0, 10.0)]),
                trace(&[(10.0, 10.0), (20.0, 10.0)]),
            ],
            pass_markers: Vec::new(),
        };
        assert_eq!(compile(&mixed), Err(GalvoCompileError::MixedTraceAndMark));
        let dangling = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: Vec::new(),
            strokes: vec![mark(3, &[(10.0, 10.0), (20.0, 10.0)])],
            pass_markers: Vec::new(),
        };
        assert_eq!(
            compile(&dangling),
            Err(GalvoCompileError::UnknownParameters)
        );
        let mut wrong_source = params(40.0);
        wrong_source.source_index = 4;
        let unknown = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![wrong_source],
            strokes: vec![mark(0, &[(10.0, 10.0), (20.0, 10.0)])],
            pass_markers: Vec::new(),
        };
        assert_eq!(compile(&unknown), Err(GalvoCompileError::UnknownSource));
        let mut bad_field = settings();
        bad_field.field_height_mm = 0.0;
        assert!(matches!(
            compile_galvo_program(&mixed, &bad_field, &GalvoCompileConfig::default()),
            Err(GalvoCompileError::Settings(_))
        ));
    }

    #[test]
    fn the_default_command_limit_allows_a_full_depth_stack() {
        assert_eq!(GalvoCompileConfig::default().max_commands, 10_000_000);
    }

    #[test]
    fn command_limit_is_enforced() {
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0)],
            strokes: vec![mark(0, &[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)])],
            pass_markers: Vec::new(),
        };
        // Parameters, jump, two marks and the end: five commands.
        assert!(
            compile_galvo_program(
                &program,
                &settings(),
                &GalvoCompileConfig { max_commands: 5 }
            )
            .is_ok()
        );
        assert_eq!(
            compile_galvo_program(
                &program,
                &settings(),
                &GalvoCompileConfig { max_commands: 4 }
            ),
            Err(GalvoCompileError::CommandLimit { limit: 4 })
        );
    }

    #[test]
    fn compile_is_deterministic() {
        let program = GalvoProgram {
            waits: Vec::new(),
            focus_step_problem: None,
            smooth_points: Vec::new(),
            grayscale_ranges: Vec::new(),
            params: vec![params(40.0), params(60.0)],
            strokes: vec![
                mark(0, &[(10.0, 10.0), (20.0, 10.0)]),
                mark(1, &[(33.3, 77.7), (66.6, 133.3)]),
            ],
            pass_markers: Vec::new(),
        };
        assert_eq!(compile(&program), compile(&program));
        assert_eq!(
            compile(&program).unwrap().to_text(),
            compile(&program).unwrap().to_text()
        );
    }

    #[test]
    fn the_end_of_a_curve_does_not_bring_the_corner_pause_back() {
        let mut program = GalvoProgram {
            params: vec![params(10.0)],
            strokes: vec![
                mark(0, &[(10.0, 10.0), (20.0, 10.5), (30.0, 12.0), (40.0, 14.5)]),
                mark(0, &[(10.0, 20.0), (20.0, 20.0)]),
            ],
            ..GalvoProgram::default()
        };
        program.smooth_points = vec![vec![false, true, true, false]];
        let kinds: Vec<bool> = compile(&program)
            .unwrap()
            .commands
            .iter()
            .filter_map(|command| match command {
                GalvoCommand::Mark(_) => Some(false),
                GalvoCommand::SmoothMark(_) => Some(true),
                _ => None,
            })
            .collect();
        // Nothing follows the third mark, so there is no corner to pause at
        // and no setting to change with the laser on. The next line has its own.
        assert_eq!(kinds, [true, true, true, false]);
    }

    #[test]
    fn points_added_to_bend_a_line_are_marked_without_a_corner_pause() {
        let mut program = GalvoProgram {
            params: vec![params(10.0)],
            strokes: vec![mark(
                0,
                &[
                    (10.0, 10.0),
                    (20.0, 10.5),
                    (30.0, 10.0),
                    (30.0, 40.0),
                    (30.0, 40.0),
                ],
            )],
            ..GalvoProgram::default()
        };
        let plain = compile_galvo_program(&program, &settings(), &Default::default()).unwrap();
        assert!(
            !plain
                .commands
                .iter()
                .any(|command| matches!(command, GalvoCommand::SmoothMark(_)))
        );
        // The second point was added. The last two land on one position: the
        // added one must not turn the stroke's end into a smooth point.
        program.smooth_points = vec![vec![false, true, false, true, false]];
        let bent = compile_galvo_program(&program, &settings(), &Default::default()).unwrap();
        let kinds: Vec<&str> = bent
            .commands
            .iter()
            .map(|command| match command {
                GalvoCommand::SetParameters(_) => "params",
                GalvoCommand::Jump(_) => "jump",
                GalvoCommand::Mark(_) => "mark",
                GalvoCommand::SmoothMark(_) => "smooth",
                GalvoCommand::End => "end",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["params", "jump", "smooth", "mark", "mark", "end"]);
        // The same places are marked either way.
        assert_eq!(bent.mark_count(), plain.mark_count());
        assert!(bent.to_text().contains(" smooth\n"));
        assert!(!bent.is_zero_output());
    }
}
