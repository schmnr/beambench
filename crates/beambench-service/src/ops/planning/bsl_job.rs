//! File-only galvo job preparation. Geometric list instructions use LCS2 units.
//! Source-output levels describe the factory software's ordinary marking mode. This planner
//! has no hardware transport.
use beambench_galvo::bsl::pulses::MopaPowerCurve;
mod native;
mod staging;
pub use staging::{
    BslStagingSummary, PreparedBslGroup, PreparedBslRun, prepare_bsl_staging_group,
    summarize_bsl_staging_group,
};

pub use beambench_galvo::bsl::source::BslSourceOutput;
use beambench_galvo::bsl::source::SourceSetup;
use beambench_galvo::bsl::staging::BslDelayMode;

use super::bsl_artwork::{
    ArtworkGroupSummary, ArtworkPaths, BslArtworkSummary, BslFocusSetting, PathMode,
    active_artwork_profile, artwork_profile, lens_grids, paths_from_plan, plan_paths,
};
use crate::error::{ServiceError, ServiceResult};
use beambench_common::geometry::Point2D;
use beambench_core::{
    MachineProfile, Project,
    galvo::{BslMasterOscillatorTiming, BslPenPulseDefaults, GalvoSourceKind, GalvoTiming},
};
use beambench_galvo::{
    GalvoCompileConfig,
    bsl::{
        calibration::CorrectionSetup,
        mirror::timed_jump_points,
        pulses::{ControllerPower, Lcs2PwmTiming, PwmEstimate, SourceSignal},
        sdk::list_delay_chunks,
    },
};
use beambench_planner::PlanWarning;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct BslJobPlan<Op = BslJobStep> {
    pub groups: Vec<BslJobGroup<Op>>,
    /// Job-level reference for offline inspection, outside all staged artwork lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fiber_oscillator: Option<FiberOscillatorPlan>,
    pub warnings: Vec<PlanWarning>,
}

impl BslJobPlan {
    /// How long the board takes to run the lists: travel at the set speeds
    /// plus every settling delay. At high mark speeds the delays are most of
    /// the time, so a figure from travel alone runs far short.
    pub(super) fn estimated_secs(&self) -> f64 {
        use BslJobStep::*;
        use beambench_galvo::bsl::native::{jump_duration_us, mark_timing};
        let mut micros = 0.0;
        for group in &self.groups {
            // As when the list is prepared, the first approach is from field center.
            let mut at = Point2D::zero();
            let (mut jump_speed, mut mark_speed) = (0.0, 0.0);
            let (mut on, mut off, mut polygon) = (0.0, 0.0, 0.0);
            let mut positioned = false;
            let mut active_width = None;
            let opening = match self.fiber_oscillator.as_ref().map(|p| &p.job_ready) {
                Some(OscillatorCommand::NEnableLaser { delay_us }) => f64::from(*delay_us),
                _ => 0.,
            };
            micros += opening;
            // The other records that switch a source on, and its warm-up.
            if let Some(start_us) = group.source_start_us {
                micros += 101.;
                if group.source_kind == GalvoSourceKind::Fiber {
                    micros += f64::from(beambench_galvo::bsl::native::WARM_UP_US);
                    if opening == 0. {
                        micros += f64::from(start_us);
                    }
                }
            }
            let mut marking = false;
            let mut smooth_end = false;
            for op in &group.operations {
                // A new pen or pass finishes the held mark using its old delays.
                if marking && matches!(op, RequireSourceSettings { .. } | PassStart { .. }) {
                    micros += off;
                    marking = false;
                }
                match *op {
                    RequireSourceSettings { pulse_width_ns, .. } => {
                        if active_width != Some(pulse_width_ns) {
                            micros += opening;
                            active_width = Some(pulse_width_ns);
                        }
                    }
                    SetJumpSpeed { mm_per_second } => jump_speed = mm_per_second,
                    SetMarkSpeed { mm_per_second } => mark_speed = mm_per_second,
                    SetLaserDelays { on_us, off_us } => {
                        on = f64::from(on_us);
                        off = f64::from(off_us);
                    }
                    // The controller is never sent the mark delay, so it
                    // adds no time.
                    SetScannerDelays { polygon_us, .. } => polygon = f64::from(polygon_us),
                    JumpAbsolute { x_mm, y_mm } => {
                        if std::mem::take(&mut marking) {
                            micros += off;
                        }
                        let to = Point2D::new(x_mm, y_mm);
                        micros += f64::from(
                            jump_duration_us(at.distance_to(&to), jump_speed)
                                .max(u16::from(!positioned)),
                        );
                        positioned = true;
                        at = to;
                    }
                    LongDelay { microseconds } => micros += f64::from(microseconds),
                    MarkContour(ref path) => {
                        micros += if !marking {
                            on
                        } else if smooth_end {
                            0.
                        } else {
                            polygon
                        };
                        micros += path.duration_us(polygon);
                        at = path.anchors()[2];
                        smooth_end = path.smooth_end();
                        marking = true;
                    }
                    MarkAbsolute { x_mm, y_mm, smooth } => {
                        micros += if !marking {
                            on
                        } else if smooth_end {
                            0.0
                        } else {
                            polygon
                        };
                        smooth_end = smooth;
                        marking = true;
                        let to = Point2D::new(x_mm, y_mm);
                        if let Ok((pieces, us)) = mark_timing(at.distance_to(&to), mark_speed) {
                            micros += f64::from(pieces) * f64::from(us);
                        }
                        at = to;
                    }
                    BeginList | PassStart { .. } | EndList => {}
                }
            }
            if marking {
                micros += off;
            }
        }
        micros / 1.0e6 + lift_secs(self.groups.iter().map(|group| group.lift_pulses).chain([0]))
    }
}

/// How long the focus lift takes to visit `positions` in order from where it
/// starts: each step at the lift's full speed, plus the stops around it.
pub(crate) fn lift_secs(positions: impl Iterator<Item = i32>) -> f64 {
    use beambench_galvo::bsl::native::{LARGEST_LIFT_STEP, LIFT_PULSES_PER_SECOND};
    let mut at = 0_i32;
    let mut seconds = 0.0;
    for position in positions {
        let pulses = position.abs_diff(at);
        if pulses > 0 {
            let steps = pulses.div_ceil(LARGEST_LIFT_STEP);
            seconds += f64::from(pulses) / f64::from(LIFT_PULSES_PER_SECOND) + f64::from(steps);
        }
        at = position;
    }
    seconds
}

#[test]
fn lift_moves_add_their_travel_and_a_second_a_step() {
    assert_eq!(lift_secs([0, 0, 0].into_iter()), 0.0);
    // 0.1 mm three times, then back up 0.3 mm: four steps and 1.2 s of travel.
    assert!((lift_secs([640, 1280, 1920, 0].into_iter()) - 5.2).abs() < 1e-9);
    // 2 mm in one go takes two steps.
    assert!((lift_secs([12800].into_iter()) - 6.0).abs() < 1e-9);
}

#[derive(Debug, Serialize)]
pub struct FiberOscillatorPlan {
    pub job_ready: OscillatorCommand,
    pub job_exit: OscillatorCommand,
    pub stopped_job_cleanup: OscillatorCommand,
}

#[derive(Debug, Serialize)]
#[serde(tag = "function", rename_all = "snake_case")]
pub enum OscillatorCommand {
    NEnableLaser { delay_us: u16 },
    NDisableLaser { delay_us: u16 },
}

fn fiber_oscillator_plan(
    groups: &[BslJobGroup],
    warnings: &mut Vec<PlanWarning>,
) -> Option<FiberOscillatorPlan> {
    // The traced factory lifecycle covers one fiber source with leakType 0.
    // Source transitions and the other leak modes use different paths. A
    // job holds more than one list only where the focus lift moves between
    // them: each list is then that whole lifecycle, run one after another.
    let (group, rest) = groups.split_first()?;
    if rest.iter().any(|other| other.source_id != group.source_id)
        || groups
            .windows(2)
            .any(|pair| pair[0].lift_pulses == pair[1].lift_pulses)
    {
        return None;
    }
    let timing = group.g3_mo_timing?;
    if timing.leak_type != Some(0) {
        return None;
    }
    let Ok(delay_us) = u16::try_from(timing.open_us) else {
        warnings.push(PlanWarning {
            message: format!(
                "Fiber oscillator startup for {} requires {} µs, which exceeds the command limit of 65535 µs.",
                group.source_id, timing.open_us
            ),
        });
        return None;
    };
    // Both factory exit paths explicitly queue off with zero delay, even though
    // the source configuration also has a closing delay for other operations.
    Some(FiberOscillatorPlan {
        job_ready: OscillatorCommand::NEnableLaser { delay_us },
        job_exit: OscillatorCommand::NDisableLaser { delay_us: 0 },
        stopped_job_cleanup: OscillatorCommand::NDisableLaser { delay_us: 0 },
    })
}

impl BslJobPlan {
    /// Summarize the actual prepared movements for desktop IPC.
    pub fn into_summary(self) -> BslArtworkSummary {
        use BslJobStep::{MarkAbsolute, MarkContour};
        let groups = self
            .groups
            .into_iter()
            .map(|g| {
                let mut strokes = 0;
                let mut segments = 0;
                let mut inline = false;
                for step in &g.operations {
                    match step {
                        MarkAbsolute { .. } => {
                            strokes += usize::from(!inline);
                            segments += 1;
                        }
                        MarkContour(path) => {
                            strokes += 1;
                            segments += path.marks();
                        }
                        _ => {}
                    }
                    inline = matches!(step, MarkAbsolute { .. });
                }
                ArtworkGroupSummary {
                    estimated_pwm_high_us: g.pwm_high_times(),
                    source_output: g.source_output,
                    source_id: g.source_id,
                    focus: g.focus,
                    strokes,
                    segments,
                }
            })
            .collect();
        BslArtworkSummary {
            groups,
            warnings: self.warnings,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BslJobGroup<Op = BslJobStep> {
    /// Where the focus lift stands for this list, in pulses from where it
    /// stood at the start of the job.
    #[serde(skip_serializing_if = "is_zero_lift")]
    pub lift_pulses: i32,
    pub source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<BslFocusSetting>,
    pub source_kind: GalvoSourceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_laser_mode: Option<u32>,
    /// Saved source timing for a future marking run. Output-disabled staging uses no oscillator commands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_mo_timing: Option<BslMasterOscillatorTiming>,
    /// Every list of a laser that is not a Gweike G3 switches its source on
    /// itself, and gives it this long to come on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_start_us: Option<u16>,
    /// Absent only in virtual jobs, which cannot be staged.
    pub calibration: Option<CorrectionSetup>,
    /// Expected selector level for this marking group. Frame and pointer modes differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_output: Option<BslSourceOutput>,
    /// Controller setup required before opening this list.
    pub delay_mode: BslDelayMode,
    pub operations: Vec<Op>,
    #[serde(skip)]
    pen_pulses: Option<BslPenPulseDefaults>,
    #[serde(skip)]
    mopa_curve: Option<MopaPowerCurve>,
}

fn is_zero_lift(pulses: &i32) -> bool {
    *pulses == 0
}

impl<Op> BslJobGroup<Op> {
    pub fn source_setup(&self) -> ServiceResult<SourceSetup> {
        SourceSetup::new(self.source_kind, self.g3_laser_mode, self.source_output)
            .map(|setup| setup.with_mopa_curve(self.mopa_curve.unwrap_or_default()))
            .map_err(|error| {
                ServiceError::invalid_input(format!("Source '{}': {error}", self.source_id))
            })
    }
}

impl BslJobGroup {
    fn pwm_high_times(&self) -> Option<[f64; 2]> {
        let mut times = self.operations.iter().filter_map(|op| match op {
            BslJobStep::RequireSourceSettings {
                pwm_estimate: Some(estimate),
                ..
            } => Some(estimate.high_time_us),
            _ => None,
        });
        let first = times.next()?;
        Some(times.fold([first; 2], |[min, max], time| {
            [min.min(time), max.max(time)]
        }))
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum BslJobStep {
    #[serde(skip)]
    MarkContour(std::sync::Arc<beambench_galvo::bsl::mark_list::MarkPath>),
    BeginList,
    /// Requested source parameters and the jump timing used to prepare this list.
    RequireSourceSettings {
        power_percent: f64,
        frequency_khz: f64,
        pulse_width_ns: Option<u32>,
        /// Translation of the documented fields, without opening the SDK.
        lcs2: SourceSignal,
        /// Values the factory software would encode for the saved source curve.
        #[serde(skip_serializing_if = "Option::is_none")]
        controller_power: Option<ControllerPower>,
        /// Expected blue-channel waveform from the selected machine's power map.
        #[serde(skip_serializing_if = "Option::is_none")]
        pwm_estimate: Option<PwmEstimate>,
        /// Documented PWM timing arguments only when both native tick counts match.
        #[serde(skip_serializing_if = "Option::is_none")]
        lcs2_pwm_timing: Option<Lcs2PwmTiming>,
        jump_delay_short_us: u32,
        jump_delay_long_us: u32,
        jump_delay_long_distance_mm: f64,
    },
    SetJumpSpeed {
        mm_per_second: f64,
    },
    SetMarkSpeed {
        mm_per_second: f64,
    },
    SetLaserDelays {
        on_us: u16,
        off_us: u16,
    },
    SetScannerDelays {
        mark_us: u16,
        polygon_us: u16,
    },
    JumpAbsolute {
        x_mm: f64,
        y_mm: f64,
    },
    /// LCS2 n_long_delay takes an unsigned duration in microseconds.
    LongDelay {
        microseconds: u32,
    },
    MarkAbsolute {
        x_mm: f64,
        y_mm: f64,
        /// Pass through this endpoint without settling if the stroke continues.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        smooth: bool,
    },
    /// A sliced depth pass starts here. Sent as a mark the controller counts.
    PassStart {
        pass: u32,
        total: u32,
        round: Option<beambench_common::DepthRound>,
    },
    EndList,
}

/// The time of the same command list that Start will build. Only a configured
/// galvo laser has the local calibration needed for it. A depth job that Start
/// would refuse is refused here too; other artwork previews without the figure.
pub(super) fn preview_seconds(
    plan: &beambench_planner::ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> ServiceResult<Option<f64>> {
    // Lift moves are part of the job's time and are known only to the lists.
    let steps_focus = profile.focus_step_pulses_per_mm().is_some()
        && project
            .layers
            .iter()
            .any(|layer| layer.enabled && layer.focus_step_mm != 0.0 && layer.global_passes > 1);
    if !profile.firmware_type.eq_ignore_ascii_case("bsl")
        || !plan.failed_entries.is_empty()
        || lens_grids(None, profile).is_err()
    {
        return Ok(None);
    }
    let refuse = plan.has_depth_passes()
        || steps_focus
        || plan
            .segments
            .iter()
            .any(|s| matches!(s, beambench_planner::PlanSegment::GalvoPath { .. }));
    match PreparedBslRun::from_execution_plan(plan, project, profile, None) {
        Ok(prepared) => Ok(Some(prepared.estimated_secs())),
        Err(error) if refuse => Err(error),
        Err(_) => Ok(None),
    }
}

fn charge_commands(remaining: &mut usize, count: usize) -> ServiceResult<()> {
    *remaining = remaining.checked_sub(count).ok_or_else(|| {
        ServiceError::invalid_input("The prepared galvo job exceeds the galvo command limit. Use fewer passes, a wider line interval or a smaller image.")
    })?;
    Ok(())
}

/// Each source list may begin with a different calibration and an unknown
/// mirror position. Use the larger configured wait for that first jump.
fn append_jump(
    operations: &mut Vec<BslJobStep>,
    from: Option<Point2D>,
    to: Point2D,
    timing: GalvoTiming,
    remaining: &mut usize,
) -> ServiceResult<()> {
    let wait = match from {
        Some(previous) if previous == to => 0,
        Some(previous) => timing.jump_delay_us(previous.distance_to(&to)),
        None => timing.jump_delay_short_us.max(timing.jump_delay_long_us),
    };
    // Only the final destination is already budgeted. Apply the configured
    // settling time once, after the entire jump. As in a frame, model the
    // first approach from field center; its physical starting point is unknown.
    let waits = list_delay_chunks(wait);
    let points = timed_jump_points(
        from.unwrap_or_else(Point2D::zero),
        to,
        timing.jump_speed_mm_min / 60.0,
        *remaining + 1,
    )
    .map_err(ServiceError::invalid_input)?;
    charge_commands(remaining, (points.len() - 1) + waits.len())?;
    operations.extend(points.map(|p| BslJobStep::JumpAbsolute {
        x_mm: p.x,
        y_mm: p.y,
    }));
    operations.extend(waits.map(|microseconds| BslJobStep::LongDelay { microseconds }));
    Ok(())
}

/// Hold still for `seconds` with the beam off. Sent in the same short pieces
/// as a jump's settling time, each charged to the command budget.
fn append_wait(
    operations: &mut Vec<BslJobStep>,
    seconds: f64,
    remaining: &mut usize,
) -> ServiceResult<()> {
    let micros = (seconds * 1.0e6).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    let waits = list_delay_chunks(micros);
    charge_commands(remaining, waits.len())?;
    operations.extend(waits.map(|microseconds| BslJobStep::LongDelay { microseconds }));
    Ok(())
}

/// Prepare only. This interface has no session, SDK handle or device address.
pub fn prepare_bsl_job(
    project: Project,
    profile: Option<PathBuf>,
    area: Option<PathBuf>,
) -> ServiceResult<BslJobPlan> {
    prepare_bsl_job_for_profile(project, &artwork_profile(profile)?, area)
}

/// The desktop uses the same source settings the layer editor displays.
pub fn summarize_active_bsl_job(
    ctx: &crate::ServiceContext,
    project: Project,
) -> ServiceResult<BslArtworkSummary> {
    summarize_bsl_job_for_profile(project, &active_artwork_profile(ctx)?, None)
}

pub fn summarize_bsl_job_for_profile(
    project: Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
) -> ServiceResult<BslArtworkSummary> {
    let grids = lens_grids(area, profile)?;
    let paths = plan_paths(project, profile, &grids, PathMode::Compact)?;
    Ok(job_from_paths(paths, profile)?.into_summary())
}

pub fn prepare_bsl_job_for_profile(
    project: Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
) -> ServiceResult<BslJobPlan> {
    let grids = lens_grids(area, profile)?;
    job_from_paths(
        plan_paths(project, profile, &grids, PathMode::Explicit)?,
        profile,
    )
}

#[derive(Debug)]
pub(in crate::ops) struct BslJobPreflight {
    pub instructions: String,
    pub power_notice: Option<String>,
    pub fixed_focus: ServiceResult<String>,
    pub source_selection: ServiceResult<String>,
    pub calibrated_staging: Option<ServiceResult<String>>,
    pub marking_sources: ServiceResult<String>,
}

fn planned_sources<'a, Op: 'a>(
    groups: impl Iterator<Item = &'a BslJobGroup<Op>>,
) -> ServiceResult<String> {
    let mut seen = std::collections::HashSet::new();
    let mut sources = Vec::new();
    for group in groups {
        let setup = group.source_setup()?;
        if seen.insert(&group.source_id) {
            let output = setup.output();
            let level = if output.value == 0 { "low" } else { "high" };
            sources.push(if output.is_switched() {
                format!(
                    "Planned {} with controller mode {} and OUT{} {level}.",
                    group.source_id,
                    setup.mode(),
                    output.output_bit + 1
                )
            } else {
                format!(
                    "Planned {} with controller mode {}. This laser has one source, so no output is switched.",
                    group.source_id,
                    setup.mode()
                )
            });
            if let Some(timing) = group.g3_mo_timing {
                sources.push(format!(
                    "Saved {} master oscillator delays are {} us open and {} us close.",
                    group.source_id, timing.open_us, timing.close_us
                ));
            }
        }
    }
    Ok(sources.join(" "))
}

/// Compare the requested layer offsets in the order the controller will see them.
/// This check describes programmed Z travel; physical focus is set independently.
fn check_focus_offsets(mut offsets: impl Iterator<Item = f64>) -> ServiceResult<String> {
    let first = offsets.next().ok_or_else(|| {
        ServiceError::invalid_input("The enabled artwork contains no marking paths.")
    })?;
    if let Some((index, next)) = offsets.enumerate().find(|(_, offset)| *offset != first) {
        let group = index + 2;
        return Err(ServiceError::invalid_input(format!(
            "Group {group} changes the requested Z offset from {first} mm to {next} mm. Beam Bench cannot move Z during a galvo job. Run artwork at each focus height separately."
        )));
    }
    Ok(format!(
        "The selected artwork uses a single Z offset of {first} mm. Set the physical focus before engraving."
    ))
}

/// Check the actual preflight snapshot, including its selected objects and optimized paths.
pub(in crate::ops) fn check_bsl_job_instructions(
    plan: &beambench_planner::ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
) -> ServiceResult<(BslJobPreflight, PreparedBslRun)> {
    if let Some(galvo) = &profile.galvo {
        crate::ops::profiles::validate_bsl_inputs(&galvo.io)?;
    }
    let prepared = PreparedBslRun::from_execution_plan(plan, project, profile, area)?;
    let job = &prepared.job;
    let groups = prepared.groups().count();
    let instructions = prepared.instruction_count();
    let noun = if groups == 1 { "group" } else { "groups" };
    let mut message =
        format!("Prepared {instructions} list instructions offline for {groups} galvo job {noun}.");
    if prepared.jobs().any(|job| job.fiber_oscillator.is_some()) {
        message.push_str(" The fiber plan includes oscillator startup and a separate shutdown command after completion or cancellation.");
    }
    if prepared.groups().any(|group| group.focus.is_some()) {
        message
            .push_str(" This job specifies focus settings. Automatic Z movement is unavailable.");
    }
    if let Some(first) = job.groups.first().filter(|g| g.lift_pulses != 0)
        && let Some(per_mm) = profile.focus_step_pulses_per_mm()
    {
        let drop = f64::from(first.lift_pulses) / per_mm;
        message.push_str(&format!(" Before the first mark the lift will move {drop:.3} mm from its current focus reference. Verify the original starting height and clearance, especially after an interrupted job."));
    }
    let source_selection = planned_sources(prepared.groups());
    let calibrated_staging = source_selection.is_ok().then(|| {
        prepared.jobs().try_for_each(|job| prepared.lists_for(job).map(|_| ()))?;
        let mut order = prepared.groups().take(8).map(|g| g.source_id.as_str()).collect::<Vec<_>>().join(" → ");
        if groups > 8 {
            order.push_str(&format!(" → … ({} more groups)", groups - 8));
        }
        Ok(format!("Checked the scanner correction, delay mode and list bounds for {groups} galvo job {noun} offline. Planned source order is {order}."))
    });
    let marking_sources = prepared.fixed_focus().and_then(|_| {
        if let Some(reason) = prepared.mopa_oscillator_blocker() {
            return Err(ServiceError::invalid_input(reason));
        }
        for job in prepared.jobs() {
            let lists = prepared.lists_for(job)?;
            beambench_galvo::bsl::staging::validate_marking_job(&lists, job.fiber_start_us())
                .map_err(ServiceError::invalid_input)?;
        }
        let startup = prepared.jobs().find_map(|job| job.fiber_start_us());
        let standard_fiber = prepared.groups().any(|group| {
            group
                .source_setup()
                .is_ok_and(|source| source.is_standard_fiber())
        });
        Ok(if startup.is_some() && groups > 1 {
            "Multiple MOPA fiber lists. Start and Stop require a controller acknowledgement for oscillator shutdown after every list."
        } else if startup.is_some() {
            "Single MOPA fiber group. Start and Stop require a controller acknowledgement for oscillator shutdown."
        } else if standard_fiber {
            "Fiber groups use a standard fiber, which takes power and frequency only. Any other group uses the PWM diode."
        } else if prepared.groups().all(|group| group.source_kind == GalvoSourceKind::Diode) {
            "All selected marking groups use the blue PWM diode."
        } else {
            "All selected marking groups use PWM."
        }.to_owned())
    });
    let power_notice = prepared
        .jobs()
        .flat_map(|job| &job.warnings)
        .find(|w| {
            matches!(
                w.message.as_str(),
                super::bsl_artwork::POWER_NOTICE | super::bsl_artwork::HIGHLIGHT_NOTICE
            )
        })
        .map(|w| w.message.clone());
    Ok((
        BslJobPreflight {
            instructions: message,
            power_notice,
            fixed_focus: prepared.fixed_focus().map(|original| {
                if let Some(step) = project.g3_focus_test_step_mm {
                    format!("Seven focus rows, {step:.1} mm apart in Z, centered on the current lift position.")
                } else { original }
            }),
            source_selection,
            calibrated_staging,
            marking_sources,
        },
        prepared,
    ))
}

fn job_from_paths(paths: ArtworkPaths, profile: &MachineProfile) -> ServiceResult<BslJobPlan> {
    use BslJobStep::*;
    let mut groups = Vec::new();
    let mut warnings = paths.warnings;
    let mut short_pwm_sources = std::collections::HashSet::new();
    let mut unlisted_width_sources = std::collections::HashSet::new();
    let mut zero_power_sources = std::collections::HashSet::new();
    let mut unmatched_pwm_sources = std::collections::HashSet::new();
    let mut remaining = GalvoCompileConfig::default().max_commands;
    let selector = profile
        .galvo
        .as_ref()
        .and_then(|galvo| galvo.g3_source_selector);
    let other_laser = profile
        .galvo
        .as_ref()
        .is_some_and(|galvo| galvo.is_other_bsl_laser());
    // A laser with one source has nothing to switch.
    let one_source = selector.is_none()
        && profile
            .galvo
            .as_ref()
            .is_some_and(|galvo| galvo.sources.len() == 1);
    for g in paths.groups {
        let changes = g
            .strokes
            .chunk_by(|a, b| a.params_index == b.params_index)
            .count();
        let passes = g
            .strokes
            .iter()
            .filter(|stroke| stroke.pass.is_some())
            .count();
        let length = 2 + g.list.destinations().len() + 5 * changes + passes;
        // Fiber expands each pen to separate frequency and power calls.
        charge_commands(
            &mut remaining,
            length
                + if g.source_kind == GalvoSourceKind::Fiber {
                    changes
                } else {
                    0
                },
        )?;
        let mut operations = Vec::with_capacity(length);
        operations.push(BeginList);
        let mut points = g.list.destinations();
        let mut smooth_points = g.smooth.as_slice();
        let mut active = None;
        let mut previous = None;
        for stroke in &g.strokes {
            let p = &paths.params[stroke.params_index];
            let t = p.timing;
            // A pass that waits first is reported once the wait is over.
            let mut pass_start = stroke.pass.map(|start| PassStart {
                pass: start.pass,
                total: start.total,
                round: start.round,
            });
            let waits_first = stroke.wait_before_s > 0.0;
            if !waits_first {
                operations.extend(pass_start.take());
            }
            if active != Some(stroke.params_index) {
                let lcs2 = SourceSignal::from_request(
                    g.source_kind,
                    p.frequency_khz,
                    p.pulse_width_ns,
                    p.power_percent,
                )
                .map_err(ServiceError::invalid_input)?;
                let source = profile
                    .galvo
                    .as_ref()
                    .and_then(|s| s.sources.get(p.source_index));
                if let (Some(source), Some(ns)) = (source, p.pulse_width_ns)
                    && !source.pulse_widths_ns.contains(&ns)
                    && unlisted_width_sources.insert(p.source_index)
                {
                    warnings.push(PlanWarning { message: format!(
                        "Source {} uses a pulse width of {ns} ns outside its presets. Verify all custom widths against your laser source specifications.",
                        g.source_id
                    ) });
                }
                let controller_power = source
                    .and_then(|s| ControllerPower::for_source(s, p.power_percent, p.frequency_khz));
                if p.power_percent > 0.0
                    && controller_power
                        .as_ref()
                        .is_some_and(ControllerPower::is_zero_in_2_0_65)
                    && zero_power_sources.insert(p.source_index)
                {
                    warnings.push(PlanWarning { message: format!(
                        "For source {}, at least one nonzero power setting maps to zero in factory software version 2.0.65's Executor7 format.",
                        g.source_id
                    ) });
                }
                let pwm_estimate = source
                    .and_then(|source| source.pwm_duty_map_percent.as_ref())
                    .and_then(|map| lcs2.estimate_pwm(p.power_percent, map));
                let lcs2_pwm_timing = pwm_estimate
                    .as_ref()
                    .zip(controller_power.as_ref())
                    .and_then(|(estimate, target)| {
                        Lcs2PwmTiming::for_waveform(&lcs2, estimate, target)
                    });
                if let (
                    Some(estimate),
                    Some(ControllerPower::DiodePwm {
                        period_ticks,
                        high_ticks,
                    }),
                ) = (&pwm_estimate, &controller_power)
                    && lcs2_pwm_timing.is_none()
                    && *high_ticks > 0
                    && !estimate.below_sdk_minimum()
                    && unmatched_pwm_sources.insert(p.source_index)
                {
                    warnings.push(PlanWarning { message: format!(
                        "Source {} at {}% and {} kHz produces a factory PWM target of {} high ticks per {} period ticks. Beam Bench could not prepare a valid matching pulse.",
                        g.source_id, p.power_percent, p.frequency_khz, high_ticks, period_ticks
                    ) });
                }
                if pwm_estimate
                    .as_ref()
                    .is_some_and(PwmEstimate::below_sdk_minimum)
                    && short_pwm_sources.insert(p.source_index)
                {
                    warnings.push(PlanWarning { message: format!(
                        "Source {} requests a PWM high time below the BSL SDK minimum of 0.021 µs under the saved power map. The simulation retains the requested power.",
                        g.source_id
                    ) });
                }
                let range = || {
                    ServiceError::invalid_input(
                        "A requested timing delay exceeds the LCS2 list instruction range.",
                    )
                };
                operations.extend([
                    RequireSourceSettings {
                        power_percent: p.power_percent,
                        frequency_khz: p.frequency_khz,
                        pulse_width_ns: p.pulse_width_ns,
                        lcs2,
                        controller_power,
                        pwm_estimate,
                        lcs2_pwm_timing,
                        jump_delay_short_us: t.jump_delay_short_us,
                        jump_delay_long_us: t.jump_delay_long_us,
                        jump_delay_long_distance_mm: t.jump_delay_long_distance_mm,
                    },
                    SetJumpSpeed {
                        mm_per_second: t.jump_speed_mm_min / 60.0,
                    },
                    SetMarkSpeed {
                        mm_per_second: p.speed_mm_min / 60.0,
                    },
                    SetLaserDelays {
                        on_us: t.laser_on_delay_us.try_into().map_err(|_| range())?,
                        off_us: t.laser_off_delay_us.try_into().map_err(|_| range())?,
                    },
                    SetScannerDelays {
                        mark_us: t.mark_end_delay_us.try_into().map_err(|_| range())?,
                        polygon_us: t.polygon_delay_us.try_into().map_err(|_| range())?,
                    },
                ]);
                active = Some(stroke.params_index);
            }
            let (stroke_points, rest) = points.split_at(stroke.count);
            points = rest;
            let start = stroke_points[0];
            append_jump(&mut operations, previous, start, t, &mut remaining)?;
            // A sub-layer's wait follows the jump to its next stroke, where
            // the beam is off and the mirrors have arrived.
            append_wait(&mut operations, stroke.wait_before_s, &mut remaining)?;
            operations.extend(pass_start);
            if let Some(path) = &stroke.motion {
                previous = stroke_points.last().copied();
                smooth_points = &smooth_points[stroke.count..];
                operations.push(MarkContour(path.clone()));
                continue;
            }
            // A single mark can occupy thousands of controller records.
            for pair in stroke_points.windows(2) {
                let pieces = beambench_galvo::bsl::native::mark_pieces(
                    pair[0].distance_to(&pair[1]),
                    p.speed_mm_min / 60.,
                )
                .map_err(ServiceError::invalid_input)?;
                charge_commands(&mut remaining, pieces as usize - 1)?;
            }
            previous = stroke_points.last().copied();
            let (flags, rest) = smooth_points.split_at(stroke.count);
            smooth_points = rest;
            operations.extend(
                stroke_points[1..]
                    .iter()
                    .zip(&flags[1..])
                    .map(|(p, &smooth)| MarkAbsolute {
                        x_mm: p.x,
                        y_mm: p.y,
                        smooth,
                    }),
            );
        }
        // MirrorList guarantees the last destination is the park at field center.
        let last = g
            .strokes
            .last()
            .expect("source group has at least one stroke");
        append_jump(
            &mut operations,
            previous,
            points[0],
            paths.params[last.params_index].timing,
            &mut remaining,
        )?;
        append_wait(&mut operations, g.wait_after_s, &mut remaining)?;
        operations.push(EndList);
        let source = profile
            .galvo
            .as_ref()
            .and_then(|galvo| galvo.source(&g.source_id))
            .map(|(_, source)| source);
        groups.push(BslJobGroup {
            lift_pulses: g.lift_pulses,
            mopa_curve: source.and_then(MopaPowerCurve::for_source),
            pen_pulses: source.and_then(|source| source.g3_pen_pulses),
            source_start_us: other_laser.then(|| match g.source_kind {
                GalvoSourceKind::Fiber => source
                    .filter(|source| source.g3_laser_mode == Some(3))
                    .and_then(|source| source.g3_mo_timing)
                    .and_then(|timing| u16::try_from(timing.open_us).ok())
                    .unwrap_or(8000),
                _ => 0,
            }),
            g3_laser_mode: source.and_then(|source| source.g3_laser_mode),
            g3_mo_timing: source
                .filter(|s| s.kind == GalvoSourceKind::Fiber && s.g3_laser_mode == Some(3))
                .and_then(|s| s.g3_mo_timing),
            source_id: g.source_id,
            focus: g.focus,
            source_kind: g.source_kind,
            source_output: if one_source {
                Some(BslSourceOutput::unswitched())
            } else {
                selector.and_then(|s| BslSourceOutput::for_marking(s, g.source_kind))
            },
            calibration: g.calibration,
            delay_mode: BslDelayMode::default(),
            operations,
        });
    }
    let fiber_oscillator = fiber_oscillator_plan(&groups, &mut warnings);
    Ok(BslJobPlan {
        groups,
        fiber_oscillator,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_galvo::bsl::mark_list::ListCall;

    /// A galvo laser with one fiber source and lens settings for it, written to `dir`.
    fn fiber_bsl(dir: &std::path::Path) -> (MachineProfile, PathBuf) {
        use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
        use serde_json::json;
        let mut grid = [0u8; 256];
        grid[..7].copy_from_slice(b"BSLCLDT");
        grid[10..18].copy_from_slice(&185f64.to_le_bytes());
        grid[18..26].copy_from_slice(&170f64.to_le_bytes());
        std::fs::write(dir.join("test.cor"), grid).unwrap();
        let scanner = json!({"work_area_mm":170., "galvo_size_mm":185., "swap_xy":false,
            "reverse_x":false,"reverse_y":true,"rotation_deg":0.,"offset_x_mm":0.,
            "offset_y_mm":0.,"grid_file":"test.cor",
            "grid_sha256":"9057be38c4593b374a603f097b8426be5d92365acd2c1b27efb0070362978fd3"});
        let area = dir.join("area.json");
        std::fs::write(&area, json!({"red":scanner}).to_string()).unwrap();
        let profile = MachineProfile {
            galvo: Some(GalvoProfileSettings {
                sources: vec![GalvoSource {
                    pulse_widths_ns: vec![100],
                    fiber_power_map_percent: Some(std::array::from_fn(|i| (i * 10) as f64)),
                    g3_pen_pulses: Some(BslPenPulseDefaults {
                        pulse_width_us: 1.,
                        mopa_width_ns: 10,
                    }),
                    g3_laser_mode: Some(3),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        (profile, area)
    }

    /// A fiber laser of a type Beam Bench does not know: power and
    /// frequency, no MOPA width and no oscillator.
    fn standard_fiber_bsl(dir: &std::path::Path) -> (MachineProfile, PathBuf) {
        let (mut profile, area) = fiber_bsl(dir);
        let fiber = &mut profile.galvo.as_mut().unwrap().sources[0];
        fiber.g3_laser_mode = Some(5);
        fiber.pulse_widths_ns.clear();
        fiber.g3_pen_pulses = Some(BslPenPulseDefaults {
            pulse_width_us: 1.,
            mopa_width_ns: 0,
        });
        (profile, area)
    }

    fn standard_fiber_test(
        profile: &MachineProfile,
    ) -> (beambench_planner::ExecutionPlan, Project) {
        use beambench_core::{MaterialTestSettings, QualityTestRequest};
        let mut settings = MaterialTestSettings::default();
        settings.sample_entry.speed_mm_min = 60_000.0;
        // Match the smaller starting grid used on short lenses, labels included.
        if profile.bed_width_mm.min(profile.bed_height_mm) <= 70.0 {
            settings.cell_w_mm = 6.;
            settings.cell_h_mm = 6.;
            settings.cell_spacing_mm = 2.;
        }
        let request = QualityTestRequest::Material(settings);
        crate::ops::quality_test::offline_galvo_test(&request, profile)
    }

    #[test]
    fn a_uv_or_co2_laser_saved_as_a_fiber_is_refused_before_reading_its_lens_settings() {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, _) = standard_fiber_bsl(temp.path());
        let (plan, project) = standard_fiber_test(&profile);
        profile.preset_id = Some("commarker_cox".into());
        let missing = Some(temp.path().join("missing"));
        let Err(error) = check_bsl_job_instructions(&plan, &project, &profile, missing) else {
            panic!("accepted a fiber job for a CO2 laser");
        };
        assert_eq!(error.message, crate::bsl_runtime::NEEDS_OWN_SETTINGS);
    }

    #[test]
    fn a_laser_straight_from_its_preset_prepares_a_whole_job() {
        // One of each kind of source, none with settings of its own.
        for (id, start_us, message) in [
            ("sculpfun_v5", 0, "use PWM"),
            ("sculpfun_v5_70mm", 0, "use PWM"),
            ("commarker_cox", 0, "use PWM"),
            ("gweike_g2_pro", 8000, "standard fiber"),
            ("monport_gm_pro_mopa", 8000, "Single MOPA fiber group"),
        ] {
            let mut profile = crate::ops::profiles::profile_from_preset_for_test(id);
            profile.max_speed_mm_min = 600_000.0;
            let (plan, project) = standard_fiber_test(&profile);
            let (checks, prepared) =
                check_bsl_job_instructions(&plan, &project, &profile, None).unwrap();
            checks.calibrated_staging.unwrap().unwrap();
            let sources = checks.marking_sources.unwrap();
            assert!(sources.contains(message), "{id}: {sources}");
            for group in prepared.groups() {
                assert_eq!(group.source_start_us, Some(start_us), "{id}");
            }
            // The controller's own commands, with the source switched on.
            prepared.encode_native().unwrap();
            assert!(prepared.estimated_secs() > 0.0);
        }
    }

    #[test]
    fn a_gweike_g3_list_never_switches_the_source_itself() {
        let temp = tempfile::tempdir().unwrap();
        let (profile, area) = fiber_bsl(temp.path());
        let (plan, project) = standard_fiber_test(&profile);
        let (_, prepared) =
            check_bsl_job_instructions(&plan, &project, &profile, Some(area)).unwrap();
        assert!(prepared.groups().all(|g| g.source_start_us.is_none()));
    }

    #[test]
    fn a_standard_fiber_test_job_marks_with_power_and_frequency_only() {
        let temp = tempfile::tempdir().unwrap();
        let (profile, area) = standard_fiber_bsl(temp.path());
        let (plan, project) = standard_fiber_test(&profile);

        let (checks, prepared) =
            check_bsl_job_instructions(&plan, &project, &profile, Some(area)).unwrap();

        let sources = checks.marking_sources.unwrap();
        assert!(sources.contains("standard fiber"), "{sources}");
        assert!(prepared.job.fiber_oscillator.is_none());
        checks.calibrated_staging.unwrap().unwrap();
        let calls = &prepared.job.groups[0].operations;
        assert!(
            calls
                .iter()
                .any(|call| matches!(call, ListCall::NSetLaserPower { .. }))
        );
        assert!(calls.iter().all(|call| !matches!(
            call,
            ListCall::NSetLaserPulses { mopa_width_ns, .. } if *mopa_width_ns != 0
        )));
    }

    #[test]
    fn a_standard_fiber_without_a_power_curve_refuses_to_mark() {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = standard_fiber_bsl(temp.path());
        profile.galvo.as_mut().unwrap().sources[0].fiber_power_map_percent = None;
        let (plan, project) = standard_fiber_test(&profile);

        let refused = match check_bsl_job_instructions(&plan, &project, &profile, Some(area)) {
            Err(error) => error.message,
            Ok((checks, _)) => checks.marking_sources.unwrap_err().message,
        };
        assert!(refused.contains("power"), "{refused}");
    }

    #[test]
    fn a_fiber_with_a_fixed_pulse_width_marks_with_its_saved_width() {
        use beambench_core::{MaterialTestSettings, QualityTestRequest};
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        let fiber = &mut profile.galvo.as_mut().unwrap().sources[0];
        fiber.g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        // The laser's own settings say the pulse width cannot be changed.
        fiber.pulse_widths_ns.clear();
        let saved = fiber.g3_pen_pulses.unwrap().mopa_width_ns;
        let mut settings = MaterialTestSettings::default();
        settings.sample_entry.speed_mm_min = 60_000.0;
        let request = QualityTestRequest::Material(settings);
        let (plan, project) = crate::ops::quality_test::offline_galvo_test(&request, &profile);

        let (_, prepared) =
            check_bsl_job_instructions(&plan, &project, &profile, Some(area)).unwrap();

        let widths: std::collections::BTreeSet<u32> = prepared.job.groups[0]
            .operations
            .iter()
            .filter_map(|call| match call {
                ListCall::NSetLaserPulses { mopa_width_ns, .. } => Some(u32::from(*mopa_width_ns)),
                _ => None,
            })
            .collect();
        assert_eq!(widths, [u32::from(saved)].into());
    }

    #[test]
    fn saved_mopa_curve_reaches_the_native_source_and_unknown_curves_fail() {
        use beambench_core::{MaterialTestSettings, QualityTestRequest};
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        let source = &mut profile.galvo.as_mut().unwrap().sources[0];
        source.g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        let mut settings = MaterialTestSettings::default();
        settings.sample_entry.speed_mm_min = 60_000.0;
        let request = QualityTestRequest::Material(settings);
        for (start, expected) in [
            (0., Some(MopaPowerCurve::Linear)),
            (10., Some(MopaPowerCurve::HalfSlopeBelow20)),
            (9., None),
        ] {
            let map = profile.galvo.as_mut().unwrap().sources[0]
                .fiber_power_map_percent
                .as_mut()
                .unwrap();
            map[0] = start;
            map[1] = 10. + start / 2.;
            let (plan, project) = crate::ops::quality_test::offline_galvo_test(&request, &profile);
            let result = check_bsl_job_instructions(&plan, &project, &profile, Some(area.clone()));
            if let Some(curve) = expected {
                let (_, prepared) = result.unwrap();
                assert_eq!(
                    prepared.job.groups[0].source_setup().unwrap().mopa_curve(),
                    curve
                );
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn g3_focus_test_preflights_seven_single_source_steps_and_cannot_be_imported() {
        use beambench_core::{QualityTestRequest, quality_test::G3FocusTest};
        let dir = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(dir.path());
        profile.firmware_type = "bsl".into();
        profile.bed_width_mm = 170.;
        profile.bed_height_mm = 170.;
        let g = profile.galvo.as_mut().unwrap();
        g.sources[0].g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        g.g3_z_axis_index = Some(1);
        g.g3_lift_half_mm_pulses = Some(-3200);
        let settings = beambench_core::galvo::GalvoEntrySettings {
            source_id: Some(g.sources[0].id.clone()),
            ..Default::default()
        };
        for step_mm in [0.1, 0.2, 0.5] {
            use beambench_core::workspace::WorkspaceOrigin;
            let top_left = step_mm == 0.2;
            profile.origin = if top_left {
                WorkspaceOrigin::TopLeft
            } else {
                WorkspaceOrigin::BottomLeft
            };
            let request = QualityTestRequest::G3Focus(G3FocusTest {
                profile_id: profile.id,
                step_mm,
                speed_mm_min: 30000.,
                power_percent: 20.,
                galvo: settings.clone(),
            });
            let (plan, project) = crate::ops::quality_test::offline_galvo_test(&request, &profile);
            let count = G3FocusTest::strokes_per_row();
            assert_eq!(count, 234);
            assert_eq!(project.objects.len(), 7 * count);
            let y = |row: usize| project.objects[row * count].bounds.min.y;
            let bounds = beambench_planner::calculate_work_bounds(&plan.segments);
            assert!((bounds.width() - 19.2).abs() < 1e-5);
            assert!((bounds.height() - 25.).abs() < 1e-5);
            let first_mark = plan
                .segments
                .iter()
                .find(|seg| !matches!(seg, beambench_planner::PlanSegment::Travel { .. }))
                .unwrap();
            let first_y =
                beambench_planner::calculate_work_bounds(std::slice::from_ref(first_mark))
                    .min
                    .y;
            let high_edge = if top_left { bounds.min.y } else { bounds.max.y };
            assert!((first_y - high_edge).abs() < 1e-5);
            assert!((y(1) - y(0) - 5.1).abs() < 1e-8);
            assert!((y(6) - y(5) - 3.5).abs() < 1e-8);
            for (row, objects) in project.objects.chunks_exact(count).enumerate() {
                let mut first = 0;
                for (column, pitch) in [200, 150, 100, 50, 30, 50].into_iter().enumerate() {
                    let layer = &project.layers[row * 2 + usize::from(column == 5)];
                    assert_eq!(
                        layer.entries[0].power_percent,
                        if column == 5 { 10. } else { 20. }
                    );
                    let x = 85. - 9.6
                        + if column == 5 {
                            16.8
                        } else {
                            column as f64 * 3.2
                        };
                    for i in 0..=2400 / pitch {
                        let obj = &objects[first + i];
                        assert_eq!(obj.layer_id, layer.id);
                        assert!((obj.bounds.min.x - x).abs() < 1e-7);
                        assert!((obj.bounds.width() - 2.4).abs() < 1e-7);
                        assert!(
                            (obj.bounds.min.y - y(row) - (i * pitch) as f64 / 1000.).abs() < 1e-7
                        );
                    }
                    first += 2400 / pitch + 1;
                }
                assert_eq!(first, count);
            }
            let check =
                |p: &Project| check_bsl_job_instructions(&plan, p, &profile, Some(area.clone()));
            let (checks, prepared) = check(&project).unwrap();
            checks.marking_sources.unwrap();
            checks.fixed_focus.unwrap();
            checks.calibrated_staging.unwrap().unwrap();
            assert!(prepared.moves_lift());
            for group in &prepared.job.groups {
                let powers: Vec<_> = group
                    .operations
                    .iter()
                    .filter_map(|op| match op {
                        ListCall::NSetLaserPower { percent } => Some(*percent),
                        _ => None,
                    })
                    .collect();
                assert_eq!(powers, [20, 10]);
            }
            let per_step = (step_mm * 6400.) as i32;
            assert_eq!(
                prepared
                    .job
                    .groups
                    .iter()
                    .map(|g| g.lift_pulses)
                    .collect::<Vec<_>>(),
                (-3..=3).map(|n| n * per_step).collect::<Vec<_>>()
            );
            let mut as_file = serde_json::to_value(&project).unwrap();
            assert!(as_file.get("g3_focus_test_step_mm").is_none());
            as_file["g3_focus_test_step_mm"] = serde_json::json!(step_mm);
            let loaded: Project = serde_json::from_value(as_file).unwrap();
            assert!(loaded.g3_focus_test_step_mm.is_none());
            assert!(check(&loaded).unwrap().0.fixed_focus.is_err());
            let mut changed = project.clone();
            changed.layers[0].entries[0].z_offset_mm = 0.;
            assert!(check(&changed).is_err());
        }
    }

    #[test]
    fn a_material_test_is_one_fiber_group_across_the_mopa_frequency_range() {
        use beambench_core::{
            MaterialTestAxis, MaterialTestAxisParam, MaterialTestSettings, QualityTestRequest,
        };
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.galvo.as_mut().unwrap().sources[0].g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        profile.galvo.as_mut().unwrap().sources[0].frequency_khz_max = 4000.;
        let mut settings = MaterialTestSettings {
            x_axis: MaterialTestAxis {
                param: MaterialTestAxisParam::Frequency,
                count: 3,
                min: 20.0,
                max: 4000.0,
            },
            y_axis: MaterialTestAxis {
                param: MaterialTestAxisParam::Power,
                count: 2,
                min: 20.0,
                max: 40.0,
            },
            cell_w_mm: 6.0,
            cell_h_mm: 6.0,
            ..MaterialTestSettings::default()
        };
        settings.sample_entry.speed_mm_min = 60_000.0;
        let request = QualityTestRequest::Material(settings);
        let (plan, project) = crate::ops::quality_test::offline_galvo_test(&request, &profile);

        let (checks, prepared) =
            check_bsl_job_instructions(&plan, &project, &profile, Some(area)).unwrap();
        // Squares, labels and border share the source: the laser runs one fiber group.
        assert!(
            checks.instructions.contains("1 galvo job group."),
            "{}",
            checks.instructions
        );
        checks.marking_sources.unwrap();
        assert_eq!(
            prepared.planned_source(),
            Some(beambench_common::machine::PlannedLaserSource::Fiber)
        );
        checks.source_selection.unwrap();
        checks.fixed_focus.unwrap();
        checks.calibrated_staging.unwrap().unwrap();
        let periods: std::collections::BTreeSet<u32> = prepared.job.groups[0]
            .operations
            .iter()
            .filter_map(|call| match call {
                ListCall::NSetLaserPulses { period_us, .. } => Some((period_us * 1000.0) as u32),
                _ => None,
            })
            .collect();
        assert!(periods.len() >= 3, "{periods:?}");
        assert!(periods.contains(&250), "{periods:?}");
    }

    /// One pass of a sliced depth stack, five hatch lines, or the same lines
    /// as an ordinary image when `depth` is `None`.
    fn hatch(
        layer: &beambench_core::Layer,
        depth: Option<(u32, u32, bool)>,
    ) -> beambench_planner::PlanSegment {
        use beambench_planner::{
            DepthPassTag, DirectionMode, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
            Scanline,
        };
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: (0..5)
                .map(|row| Scanline {
                    y_mm: 40.0 + f64::from(row) * 0.1,
                    runs: vec![ScanRun {
                        start_x_mm: 40.0,
                        end_x_mm: 50.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                })
                .collect(),
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Unidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 120_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::default(),
            power_max_percent: 10.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: depth.map(|(pass, total, cleanup)| DepthPassTag {
                round: None,
                stack: 0,
                pass,
                total,
                cleanup,
            }),
        }
    }

    fn depth_plan(
        layer: &beambench_core::Layer,
        segments: Vec<beambench_planner::PlanSegment>,
    ) -> (Project, beambench_planner::ExecutionPlan) {
        use beambench_common::geometry::Bounds;
        let mut project = Project::new("Depth");
        project.workspace.bed_width_mm = 100.;
        project.workspace.bed_height_mm = 100.;
        project.layers = vec![layer.clone()];
        let plan = beambench_planner::ExecutionPlan {
            id: uuid::Uuid::nil(),
            project_id: uuid::Uuid::nil(),
            revision_hash: "bsl-depth".to_owned(),
            created_at: chrono::DateTime::UNIX_EPOCH,
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments,
            layer_order: Vec::new(),
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };
        (project, plan)
    }

    fn prepared(
        layer: &beambench_core::Layer,
        segments: Vec<beambench_planner::PlanSegment>,
    ) -> PreparedBslRun {
        let temp = tempfile::tempdir().unwrap();
        let (profile, area) = fiber_bsl(temp.path());
        let (project, plan) = depth_plan(layer, segments);
        PreparedBslRun::from_execution_plan(&plan, &project, &profile, Some(area)).unwrap()
    }

    fn wobble_project(passes: u32, rounds: u32, step_mm: f64) -> Project {
        use beambench_common::geometry::Bounds;
        use beambench_core::galvo::{GalvoEntrySettings, GalvoWobble};
        use beambench_core::{Layer, ObjectData, OperationType, ProjectObject, ShapeKind};
        let mut layer = Layer::new("Line", OperationType::Line);
        layer.global_passes = rounds;
        let entry = layer.primary_entry_mut();
        entry.vector_settings.as_mut().unwrap().passes = passes;
        entry.galvo = Some(GalvoEntrySettings {
            wobble: Some(GalvoWobble {
                enabled: true,
                diameter_mm: 0.2,
                step_mm,
            }),
            ..Default::default()
        });
        let (mut project, _) = depth_plan(&layer, Vec::new());
        project.objects.push(ProjectObject::new(
            "Square",
            layer.id,
            Bounds::new(Point2D::new(45., 45.), Point2D::new(55., 55.)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.,
                height: 10.,
                corner_radius: 0.,
            },
        ));
        project
    }

    #[test]
    fn bsl_wobble_summary_matches_individual_exported_moves() {
        let temp = tempfile::tempdir().unwrap();
        let (profile, area) = fiber_bsl(temp.path());
        let small = wobble_project(2, 1, 0.2);
        let summary =
            summarize_bsl_job_for_profile(small.clone(), &profile, Some(area.clone())).unwrap();
        let export = prepare_bsl_job_for_profile(small, &profile, Some(area)).unwrap();
        assert!(
            export.groups[0]
                .operations
                .iter()
                .any(|step| matches!(step, BslJobStep::MarkAbsolute { .. }))
        );
        serde_json::to_string(&export).unwrap();
        assert_eq!(
            serde_json::to_value(summary).unwrap(),
            serde_json::to_value(export.into_summary()).unwrap()
        );
    }

    #[test]
    fn bsl_preview_rehearsal_and_preflight_share_repeated_contours() {
        use beambench_planner::{DepthMapOutput, PlannerInput, build_plan_with_input};
        let temp = tempfile::tempdir().unwrap();
        let (profile, area) = fiber_bsl(temp.path());
        let project = wobble_project(10, 50, 0.005);
        let input = PlannerInput::new(Default::default(), Default::default(), Default::default())
            .with_depth_map_output(DepthMapOutput::Galvo);
        let plan = build_plan_with_input(&project, &input).unwrap();
        let preview = beambench_preview::distill_preview(&plan);
        let paths = &preview.layers[0].vector_paths;
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].repeats.len(), 499);
        assert_eq!(paths[0].points.len(), 5);
        assert_eq!(paths[0].wobble.as_ref().unwrap().count, 80001);
        let summary =
            summarize_bsl_job_for_profile(project.clone(), &profile, Some(area.clone())).unwrap();
        assert_eq!(summary.groups.len(), 1);
        assert_eq!(summary.groups[0].strokes, 500);
        assert_eq!(summary.groups[0].segments, 40_000_000);

        let mirror = crate::ops::planning::summarize_bsl_artwork_for_profile(
            project.clone(),
            &profile,
            Some(area.clone()),
        )
        .unwrap();
        assert_eq!(mirror.groups[0].strokes, 500);
        assert_eq!(mirror.groups[0].segments, 40_000_000);
        let staged = summarize_bsl_staging_group(
            project.clone(),
            &profile,
            Some(area.clone()),
            std::num::NonZeroUsize::MIN,
        )
        .unwrap();

        let prepared =
            PreparedBslRun::from_execution_plan(&plan, &project, &profile, Some(area)).unwrap();
        assert_eq!(prepared.sequence().unwrap().len(), 1);
        assert!(prepared.instruction_count() >= 40_000_000);
        assert_eq!(staged.instructions, prepared.instruction_count());
        let calls = &prepared.job.groups[0].operations;
        assert!(calls.len() < 2000);
        let contours: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                ListCall::Contour(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(contours.len(), 500);
        assert!(
            contours
                .iter()
                .all(|c| std::sync::Arc::ptr_eq(c, contours[0]))
        );
    }

    #[test]
    fn bsl_keeps_curve_flags_through_planning_and_field_deduplication() {
        use beambench_common::geometry::Bounds;
        use beambench_core::galvo::{GalvoEntrySettings, GalvoWobble};
        use beambench_core::{Layer, ObjectData, OperationType, ProjectObject, ShapeKind};
        use beambench_planner::PlanSegment;
        let temp = tempfile::tempdir().unwrap();
        let (profile, area) = fiber_bsl(temp.path());
        let layer = Layer::new("Line", OperationType::Line);
        let object = ProjectObject::new(
            "Arc",
            layer.id,
            Bounds::new(Point2D::new(0., 0.), Point2D::new(20., 20.)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 20.,
                height: 20.,
                corner_radius: 0.,
            },
        );
        let run = |curved: bool, wobble: bool, duplicate: bool| {
            let mut layer = layer.clone();
            if wobble {
                layer.entries[0].galvo = Some(GalvoEntrySettings {
                    wobble: Some(GalvoWobble {
                        enabled: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            let mut polyline = vec![Point2D::new(40., 40.), Point2D::new(41., 40.)];
            if duplicate {
                // The real corner immediately after this smooth point shares its field unit.
                polyline.push(Point2D::new(41.000001, 40.000001));
            }
            polyline.extend([Point2D::new(42., 40.5), Point2D::new(41., 41.)]);
            if duplicate {
                polyline[3] = Point2D::new(41., 39.);
            }
            let segment = PlanSegment::Vector {
                wait: Default::default(),
                polyline,
                closed: false,
                power_percent: 20.,
                speed_mm_min: 60_000.,
                layer_id: layer.id.to_string(),
                cut_entry_id: layer.primary_entry().id.to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.,
                perforation_off_ms: 0.,
                source_object_id: curved.then(|| object.id.to_string()),
                source_subpath_index: None,
            };
            let (mut project, plan) = depth_plan(&layer, vec![segment]);
            project.objects.push(object.clone());
            let prepared =
                PreparedBslRun::from_execution_plan(&plan, &project, &profile, Some(area.clone()))
                    .unwrap();
            let flags: Vec<_> = prepared.job.groups[0]
                .operations
                .iter()
                .filter_map(|op| match op {
                    ListCall::NMarkAbs { smooth, .. } => Some(*smooth),
                    _ => None,
                })
                .collect();
            (flags, prepared.estimated_secs())
        };
        let (polygon, full) = run(false, false, false);
        assert_eq!(polygon, [false, false, false]);
        let (curve, shorter) = run(true, false, false);
        assert_eq!(curve, [true, false, false]);
        assert!((full - shorter - 0.0001).abs() < 1e-9);
        assert_eq!(run(false, true, false).0, curve);
        assert_eq!(run(true, false, true).0, [false, false, false]);
    }

    #[test]
    fn depth_preview_checks_the_same_commands_as_start_with_a_configured_bsl() {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.firmware_type = "grbl".into();
        let layer = depth_layer();
        let (project, plan) = depth_plan(&layer, vec![hatch(&layer, Some((1, 2, false)))]);
        profile.galvo.as_mut().unwrap().g3_area_profile = Some(area.to_string_lossy().into_owned());
        assert_eq!(preview_seconds(&plan, &project, &profile).unwrap(), None);
        profile.firmware_type = "bsl".into();
        let run = PreparedBslRun::from_execution_plan(&plan, &project, &profile, None).unwrap();
        assert_eq!(
            preview_seconds(&plan, &project, &profile).unwrap(),
            Some(run.estimated_secs())
        );
    }

    #[test]
    fn every_bsl_preview_shows_the_time_of_the_list_start_will_send() {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.firmware_type = "bsl".into();
        let layer = depth_layer();
        let (project, plan) = depth_plan(&layer, vec![hatch(&layer, None)]);
        // The laser's own lens files are not set up yet.
        assert_eq!(preview_seconds(&plan, &project, &profile).unwrap(), None);
        profile.galvo.as_mut().unwrap().g3_area_profile = Some(area.to_string_lossy().into_owned());
        let run = PreparedBslRun::from_execution_plan(&plan, &project, &profile, None).unwrap();
        assert_eq!(
            preview_seconds(&plan, &project, &profile).unwrap(),
            Some(run.estimated_secs())
        );
        // Artwork the laser would refuse still previews, as it did before.
        // Only a depth job is refused here.
        let mut far = hatch(&layer, None);
        let mut far_depth = hatch(&layer, Some((1, 2, false)));
        for segment in [&mut far, &mut far_depth] {
            if let beambench_planner::PlanSegment::Raster { scanlines, .. } = segment {
                scanlines.iter_mut().for_each(|line| line.y_mm += 5_000.0);
            }
        }
        let (project, plan) = depth_plan(&layer, vec![far]);
        assert_eq!(preview_seconds(&plan, &project, &profile).unwrap(), None);
        let (project, plan) = depth_plan(&layer, vec![far_depth]);
        assert!(preview_seconds(&plan, &project, &profile).is_err());
    }

    fn depth_layer() -> beambench_core::Layer {
        let mut layer =
            beambench_core::Layer::new_single_entry("Depth", beambench_core::OperationType::Image);
        layer.entries[0].power_percent = 10.0;
        layer
    }

    #[test]
    fn waits_are_sent_after_the_jump_in_short_pieces_and_counted_in_the_time() {
        let layer = depth_layer();
        let waiting = |before_s: f64, after_s: f64| {
            let mut segment = hatch(&layer, None);
            *segment.wait_mut().unwrap() = beambench_planner::PlanWait {
                before_s,
                after_s,
                ..Default::default()
            };
            segment
        };
        let plain = prepared(&layer, vec![waiting(0.0, 0.0), waiting(0.0, 0.0)]);
        // 1.5 s before the first sub-layer, 0.25 s between the two, 2 s to end.
        let waited = prepared(&layer, vec![waiting(1.5, 0.25), waiting(0.0, 2.0)]);
        let calls = &waited.job.groups[0].operations;
        let plain_calls = &plain.job.groups[0].operations;

        // Apart from the added waits the list is the one sent before.
        let mut plain_iter = plain_calls.iter().peekable();
        let mut added = Vec::new();
        let mut run = 0u64;
        for (index, call) in calls.iter().enumerate() {
            if plain_iter.peek() == Some(&call) {
                plain_iter.next();
                if run > 0 {
                    added.push((index, std::mem::take(&mut run)));
                }
            } else {
                let ListCall::NLongDelay { microseconds } = call else {
                    panic!("only waits are added, found {call:?} at {index}");
                };
                assert!(*microseconds <= 10_000, "sent in pieces of 10 ms");
                run += u64::from(*microseconds);
            }
        }
        assert!(plain_iter.next().is_none());
        let totals: Vec<u64> = added.iter().map(|(_, micros)| *micros).collect();
        assert_eq!(totals, [1_500_000, 250_000, 2_000_000]);
        // Each wait follows a jump, never a mark: the beam is off.
        for (end, micros) in &added {
            let first = end - (*micros as usize).div_ceil(10_000);
            let before = calls[..first]
                .iter()
                .rev()
                .find(|call| !matches!(call, ListCall::NLongDelay { .. }))
                .unwrap();
            assert!(matches!(before, ListCall::NJumpAbs { .. }), "{before:?}");
        }
        assert_eq!(calls.last(), Some(&ListCall::NSetEndOfList));
        let extra = waited.estimated_secs() - plain.estimated_secs();
        assert!((extra - 3.75).abs() < 1e-6, "{extra}");
    }

    #[test]
    fn a_pass_that_waits_first_is_reported_once_its_wait_is_over() {
        let layer = depth_layer();
        let pass = |before_s: f64| {
            let mut segment = hatch(&layer, Some((1, 1, false)));
            segment.wait_mut().unwrap().before_s = before_s;
            segment
        };
        let position = |calls: &[ListCall], wanted: fn(&ListCall) -> bool| {
            calls.iter().position(wanted).unwrap()
        };
        let is_pass: fn(&ListCall) -> bool = |call| matches!(call, ListCall::PassStart { .. });
        let waited = prepared(&layer, vec![pass(0.5)]);
        let calls = &waited.job.groups[0].operations;
        let last_wait = calls
            .iter()
            .rposition(|call| {
                matches!(
                    call,
                    ListCall::NLongDelay {
                        microseconds: 10_000
                    }
                )
            })
            .unwrap();
        let first_mark = position(calls, |call| matches!(call, ListCall::NMarkAbs { .. }));
        let reported = position(calls, is_pass);
        assert!(last_wait < reported && reported < first_mark);
        // Without a wait the pass is reported where it always was.
        let plain = prepared(&layer, vec![pass(0.0)]);
        let plain_calls = &plain.job.groups[0].operations;
        let first_jump = position(plain_calls, |call| {
            matches!(call, ListCall::NJumpAbs { .. })
        });
        assert!(position(plain_calls, is_pass) < first_jump);
    }

    #[test]
    fn a_repeated_depth_layer_marks_every_pass_of_every_round() {
        use beambench_common::DepthRound;
        let layer = depth_layer();
        let mut segments = Vec::new();
        for round in 1..=3 {
            let mut segment = hatch(&layer, Some((1, 1, false)));
            if let beambench_planner::PlanSegment::Raster {
                depth_pass: Some(tag),
                ..
            } = &mut segment
            {
                tag.round = Some(DepthRound { round, of: 3 });
            }
            segments.push(segment);
        }
        let run = prepared(&layer, segments);
        let rounds: Vec<(u32, u32)> = run
            .pass_markers()
            .into_iter()
            .map(|(tag, _)| (tag.round.unwrap().round, tag.pass))
            .collect();
        // One pass a round: the markers differ only by their round.
        assert_eq!(rounds, [(1, 1), (2, 1), (3, 1)]);
    }

    #[test]
    fn a_depth_job_marks_where_each_main_pass_starts() {
        use beambench_common::DepthPassProgress;
        let layer = depth_layer();
        let mut segments = Vec::new();
        for pass in 1..=4 {
            segments.push(hatch(&layer, Some((pass, 4, false))));
            if pass % 2 == 0 {
                segments.push(hatch(&layer, Some((pass, 4, true))));
            }
        }
        let run = prepared(&layer, segments);
        assert_eq!(
            run.pass_markers()
                .into_iter()
                .map(|(tag, _)| tag)
                .collect::<Vec<_>>(),
            (1..=4)
                .map(|pass| DepthPassProgress {
                    round: None,
                    pass,
                    total: 4
                })
                .collect::<Vec<_>>()
        );
        // Each marker comes before the marks of its pass.
        let calls = &run.job.groups[0].operations;
        let first_marker = calls
            .iter()
            .position(|call| matches!(call, ListCall::PassStart { .. }))
            .unwrap();
        let first_mark = calls
            .iter()
            .position(|call| matches!(call, ListCall::NMarkAbs { .. }))
            .unwrap();
        assert!(first_marker < first_mark);
        let markers = run.pass_markers();
        assert_eq!(markers[0].1, first_marker + 1);
        assert!(markers[2].1 - markers[1].1 > markers[1].1 - markers[0].1);
        assert!(markers.last().unwrap().1 < run.instruction_count());
    }

    #[test]
    fn the_run_time_counts_the_settling_delays_as_well_as_travel() {
        let layer = depth_layer();
        let run = prepared(&layer, vec![hatch(&layer, None)]);
        // Five 10 mm lines at 2000 mm/s are 25 ms of marking. The jumps
        // between them and the delays around each line come on top.
        let secs = run.estimated_secs();
        assert!(secs > 0.025, "{secs}");
        assert!(secs < 1.0, "{secs}");
    }

    #[test]
    fn straight_hatch_lines_take_the_same_time_at_any_corner_delay() {
        let mut layer = depth_layer();
        let duration = |layer: &beambench_core::Layer| {
            prepared(layer, vec![hatch(layer, None)]).estimated_secs()
        };
        let mut timing = GalvoTiming {
            polygon_delay_us: 0,
            ..Default::default()
        };
        let mut settings = beambench_core::galvo::GalvoEntrySettings {
            timing: Some(timing),
            ..Default::default()
        };
        layer.entries[0].galvo = Some(settings.clone());
        let without = duration(&layer);
        timing.polygon_delay_us = 100;
        settings.timing = Some(timing);
        layer.entries[0].galvo = Some(settings);
        // Five 10 mm lines have no corners, even though each needs five records.
        assert_eq!(duration(&layer), without);
    }

    #[test]
    fn delays_this_board_is_never_sent_change_neither_the_list_nor_the_time() {
        let with = |timing: GalvoTiming| {
            let mut layer = depth_layer();
            layer.entries[0].galvo = Some(beambench_core::galvo::GalvoEntrySettings {
                timing: Some(timing),
                ..Default::default()
            });
            let run = prepared(&layer, vec![hatch(&layer, None)]);
            let secs = run.estimated_secs();
            let calls = run
                .job
                .groups
                .into_iter()
                .flat_map(|group| group.operations)
                // The record builder drops the mark delay this call carries.
                .filter(|call| !matches!(call, ListCall::NSetScannerDelays { .. }))
                .collect::<Vec<_>>();
            (calls, secs)
        };
        let plain = with(GalvoTiming::default());
        let stroke_end = with(GalvoTiming {
            stroke_end_delay_us: 2000,
            ..Default::default()
        });
        let no_mark_end = with(GalvoTiming {
            mark_end_delay_us: 0,
            ..Default::default()
        });
        assert_eq!(stroke_end.0, plain.0);
        assert_eq!(no_mark_end.0, plain.0);
        assert_eq!(stroke_end.1, plain.1);
        assert_eq!(no_mark_end.1, plain.1);
    }

    #[test]
    fn timing_left_alone_sends_the_same_list_as_the_default_timing_spelled_out() {
        let untouched = depth_layer();
        let mut spelled_out = depth_layer();
        spelled_out.entries[0].galvo = Some(beambench_core::galvo::GalvoEntrySettings {
            timing: Some(GalvoTiming::default()),
            ..Default::default()
        });
        let calls = |layer: &beambench_core::Layer| {
            prepared(layer, vec![hatch(layer, None)])
                .job
                .groups
                .into_iter()
                .map(|group| group.operations)
                .collect::<Vec<_>>()
        };
        assert_eq!(calls(&untouched), calls(&spelled_out));
    }

    #[test]
    fn layer_timing_reaches_the_list_calls() {
        let mut layer = depth_layer();
        layer.entries[0].galvo = Some(beambench_core::galvo::GalvoEntrySettings {
            timing: Some(GalvoTiming {
                jump_speed_mm_min: 240_000.0,
                jump_delay_short_us: 30,
                jump_delay_long_us: 450,
                jump_delay_long_distance_mm: 10.0,
                laser_on_delay_us: 70,
                laser_off_delay_us: 180,
                mark_end_delay_us: 300,
                stroke_end_delay_us: 0,
                polygon_delay_us: 250,
            }),
            ..Default::default()
        });
        let run = prepared(&layer, vec![hatch(&layer, None)]);
        let calls = &run.job.groups[0].operations;
        assert!(calls.contains(&ListCall::NSetJumpSpeed {
            mm_per_second: 4000.0
        }));
        assert!(calls.contains(&ListCall::NSetLaserDelays {
            on_us: 70,
            off_us: 180
        }));
        assert!(calls.iter().any(|call| matches!(
            call,
            ListCall::NSetScannerDelays {
                polygon_us: 250,
                ..
            }
        )));
        // The first approach is a long jump; the hops between hatch lines
        // are short ones.
        let waits = calls
            .iter()
            .filter_map(|call| match call {
                ListCall::NLongDelay { microseconds } => Some(*microseconds),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(waits.first(), Some(&450));
        assert!(waits.contains(&30));
    }

    #[test]
    fn repeated_rounds_stay_one_fiber_group_and_run_proportionally_longer() {
        // Global passes reach the job as the same segments again, in order.
        let layer = depth_layer();
        let once = prepared(&layer, vec![hatch(&layer, None)]);
        let twice = prepared(&layer, vec![hatch(&layer, None); 2]);
        let thrice = prepared(&layer, vec![hatch(&layer, None); 3]);
        assert_eq!(once.job.groups.len(), 1);
        assert_eq!(thrice.job.groups.len(), 1);
        // Each further round adds the same commands and the same time on
        // top of the job's fixed start and end.
        let commands = |run: &PreparedBslRun| run.job.groups[0].operations.len();
        let round = commands(&twice) - commands(&once);
        assert!(round > 0);
        assert_eq!(commands(&thrice) - commands(&twice), round);
        let round_secs = twice.estimated_secs() - once.estimated_secs();
        assert!(round_secs > 0.0);
        assert!((thrice.estimated_secs() - twice.estimated_secs() - round_secs).abs() < 1e-6);
        assert!(thrice.pass_markers().is_empty());
    }

    /// `segment` once for each of `rounds` rounds of global passes.
    fn in_rounds(
        segment: beambench_planner::PlanSegment,
        rounds: u32,
    ) -> Vec<beambench_planner::PlanSegment> {
        (0..rounds)
            .map(|round| {
                let mut segment = segment.clone();
                segment.wait_mut().unwrap().round = round;
                segment
            })
            .collect()
    }

    /// Three rounds of `layer` on a fiber galvo laser, with or without a lift that
    /// can move during a job.
    fn try_three_rounds(
        layer: &beambench_core::Layer,
        lift: bool,
    ) -> ServiceResult<(PreparedBslRun, MachineProfile)> {
        try_lifted(layer, in_rounds(hatch(layer, None), 3), lift)
    }

    /// `segments` of `layer` on a fiber galvo laser, with or without a lift that can
    /// move during a job.
    fn try_lifted(
        layer: &beambench_core::Layer,
        segments: Vec<beambench_planner::PlanSegment>,
        lift: bool,
    ) -> ServiceResult<(PreparedBslRun, MachineProfile)> {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.firmware_type = "bsl".into();
        let galvo = profile.galvo.as_mut().unwrap();
        galvo.sources[0].g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        if lift {
            galvo.g3_z_axis_index = Some(1);
            galvo.g3_lift_half_mm_pulses = Some(-3200);
        }
        let (project, plan) = depth_plan(layer, segments);
        let run = PreparedBslRun::from_execution_plan(&plan, &project, &profile, Some(area))?;
        Ok((run, profile))
    }

    pub(super) fn staged_with_empty_middle(rotary: bool) -> PreparedBslRun {
        let mut layer = depth_layer();
        let settings = layer.entries[0].raster_settings.as_mut().unwrap();
        settings.mode = beambench_common::RasterMode::DepthMap;
        settings.depth_layers = 3;
        settings.depth_focus_step_mm = 0.1;
        let mut middle = hatch(&layer, Some((2, 3, false)));
        // The scanner rounds this entire pass to a single field unit.
        if let beambench_planner::PlanSegment::Raster { scanlines, .. } = &mut middle {
            for row in scanlines {
                row.runs = vec![beambench_planner::ScanRun {
                    start_x_mm: 40.,
                    end_x_mm: 40.000001,
                    power_values: vec![],
                }]
                .into();
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.firmware_type = "bsl".into();
        let galvo = profile.galvo.as_mut().unwrap();
        galvo.z_axis.enabled = true;
        galvo.sources[0].g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        let mut segments = vec![
            hatch(&layer, Some((1, 3, false))),
            middle,
            hatch(&layer, Some((3, 3, false))),
        ];
        if rotary {
            galvo.z_axis.enabled = false;
            profile.rotary_enabled = true;
            profile.rotary_type = beambench_core::RotaryType::Chuck;
            profile.rotary_object_diameter_mm = 100.0 / std::f64::consts::PI;
            profile.galvo_rotary_steps_per_rotation = Some(3200.);
            profile.galvo_rotary_strip_width_mm = Some(10.);
            for (index, segment) in segments.iter_mut().enumerate() {
                if let beambench_planner::PlanSegment::Raster {
                    scanlines,
                    depth_pass,
                    ..
                } = segment
                {
                    *depth_pass = None;
                    for row in scanlines {
                        row.y_mm += 11. * index as f64;
                    }
                }
            }
        }
        let (project, plan) = depth_plan(&layer, segments);
        PreparedBslRun::from_execution_plan(&plan, &project, &profile, Some(area)).unwrap()
    }

    #[test]
    fn a_sliced_depth_job_lowers_the_lift_as_its_passes_go_deeper() {
        let mut layer = depth_layer();
        let sliced = |layer: &mut beambench_core::Layer, passes: u32, step_mm: f64| {
            let settings = layer.entries[0].raster_settings.as_mut().unwrap();
            settings.mode = beambench_common::RasterMode::DepthMap;
            settings.depth_layers = passes;
            settings.depth_focus_step_mm = step_mm;
        };
        // Three passes and a cleanup after the second.
        let passes = |layer: &beambench_core::Layer| {
            vec![
                hatch(layer, Some((1, 3, false))),
                hatch(layer, Some((2, 3, false))),
                hatch(layer, Some((2, 3, true))),
                hatch(layer, Some((3, 3, false))),
            ]
        };
        let lifts = |run: &PreparedBslRun| -> Vec<i32> {
            run.job
                .groups
                .iter()
                .map(|group| group.lift_pulses)
                .collect()
        };
        let lists = |run: &PreparedBslRun| serde_json::to_string(&run.job.groups).unwrap();
        sliced(&mut layer, 3, 0.0);
        let (plain, _) = try_lifted(&layer, passes(&layer), true).unwrap();
        assert_eq!(lifts(&plain), [0]);
        assert!(!plain.moves_lift());

        // 0.1 mm a pass: one list per height, the cleanup with its pass.
        sliced(&mut layer, 3, 0.1);
        let (stepped, _) = try_lifted(&layer, passes(&layer), true).unwrap();
        assert_eq!(lifts(&stepped), [0, 640, 1280]);
        assert!(stepped.moves_lift());
        assert_eq!(stepped.pass_markers().len(), plain.pass_markers().len());
        let sequence = stepped.sequence().unwrap();
        beambench_galvo::bsl::staging::validate_marking_job(&sequence, stepped.fiber_start_us())
            .unwrap();
        assert!(
            stepped.estimated_secs()
                > plain.estimated_secs() + lift_secs([640, 1280].into_iter()) - 0.5
        );

        // 0.04 mm a pass is 256 pulses: the lift first moves for pass three.
        sliced(&mut layer, 3, 0.04);
        let (small, _) = try_lifted(&layer, passes(&layer), true).unwrap();
        assert_eq!(lifts(&small), [0, 512]);

        // A laser whose lift cannot move during a job runs the job it
        // always ran, whatever the step says.
        sliced(&mut layer, 300, 0.5);
        let (ignored, _) = try_lifted(&layer, passes(&layer), false).unwrap();
        assert_eq!(lists(&ignored), lists(&plain));
        // One whose lift would move refuses a total it may not travel.
        let error = try_lifted(&layer, passes(&layer), true)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("[focus_step_too_far]"), "{error}");
    }

    fn three_rounds(layer: &beambench_core::Layer, lift: bool) -> (PreparedBslRun, MachineProfile) {
        try_three_rounds(layer, lift).unwrap()
    }

    #[test]
    fn a_focus_step_the_lift_cannot_make_is_refused_only_where_the_lift_would_move() {
        let mut layer = depth_layer();
        layer.global_passes = 3;
        // Out of range: only a hand-edited project can carry it.
        layer.focus_step_mm = 6.0;
        let error = try_three_rounds(&layer, true).err().unwrap().to_string();
        assert!(error.contains("[focus_step_invalid]"), "{error}");
        // A laser that ignores the step runs the job it always ran.
        layer.focus_step_mm = 0.0;
        let (plain, _) = three_rounds(&layer, false);
        layer.focus_step_mm = 6.0;
        let (ignored, _) = three_rounds(&layer, false);
        assert_eq!(
            serde_json::to_string(&ignored.job.groups).unwrap(),
            serde_json::to_string(&plain.job.groups).unwrap()
        );
    }

    #[test]
    fn a_focus_step_splits_the_rounds_into_lists_with_the_lift_lower_for_each() {
        let mut layer = depth_layer();
        layer.global_passes = 3;
        let (plain, _) = three_rounds(&layer, true);
        let lists = |run: &PreparedBslRun| serde_json::to_string(&run.job.groups).unwrap();
        assert_eq!(plain.job.groups.len(), 1);
        assert!(!plain.moves_lift());

        layer.focus_step_mm = 0.1;
        let (stepped, _) = three_rounds(&layer, true);
        assert_eq!(
            stepped
                .job
                .groups
                .iter()
                .map(|group| group.lift_pulses)
                .collect::<Vec<_>>(),
            [0, 640, 1280]
        );
        assert!(stepped.moves_lift());
        // Every list is a whole fiber job of its own, and the set can be sent.
        assert!(stepped.fiber_start_us().is_some());
        let sequence = stepped.sequence().unwrap();
        beambench_galvo::bsl::staging::validate_marking_job(&sequence, stepped.fiber_start_us())
            .unwrap();
        // The marks are the same; only the two lift moves take longer.
        let marks = |run: &PreparedBslRun| {
            run.job
                .groups
                .iter()
                .flat_map(|group| &group.operations)
                .filter(|call| matches!(call, ListCall::NMarkAbs { .. }))
                .count()
        };
        assert_eq!(marks(&stepped), marks(&plain));
        assert!(
            stepped.estimated_secs()
                > plain.estimated_secs() + lift_secs([640, 1280].into_iter()) - 0.5
        );

        // No step, or a laser whose lift cannot move during a job: the job
        // is the one it always was.
        layer.focus_step_mm = 0.0;
        let (zero, _) = three_rounds(&layer, true);
        assert_eq!(lists(&zero), lists(&plain));
        assert_eq!(zero.estimated_secs(), plain.estimated_secs());
        layer.focus_step_mm = 0.1;
        let (no_lift, _) = three_rounds(&layer, false);
        assert_eq!(lists(&no_lift), lists(&plain));
        assert!(!no_lift.moves_lift());
    }

    #[test]
    fn waits_stay_with_their_round_when_a_focus_step_splits_the_job() {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.firmware_type = "bsl".into();
        let galvo = profile.galvo.as_mut().unwrap();
        galvo.g3_z_axis_index = Some(1);
        galvo.g3_lift_half_mm_pulses = Some(-3200);
        galvo.sources[0].g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: Some(0),
        });
        let mut layer = depth_layer();
        layer.global_passes = 3;
        layer.focus_step_mm = 0.1;
        let mut round = hatch(&layer, None);
        *round.wait_mut().unwrap() = beambench_planner::PlanWait {
            before_s: 1.0,
            after_s: 0.5,
            ..Default::default()
        };
        let delays = |round: beambench_planner::PlanSegment| -> Vec<u64> {
            let (project, plan) = depth_plan(&layer, in_rounds(round, 3));
            let run =
                PreparedBslRun::from_execution_plan(&plan, &project, &profile, Some(area.clone()))
                    .unwrap();
            run.job
                .groups
                .iter()
                .map(|group| {
                    group
                        .operations
                        .iter()
                        .map(|call| match call {
                            ListCall::NLongDelay { microseconds } => u64::from(*microseconds),
                            _ => 0,
                        })
                        .sum()
                })
                .collect()
        };
        let plain = delays(hatch(&layer, None));
        let waited: Vec<u64> = delays(round)
            .iter()
            .zip(&plain)
            .map(|(with, without)| with - without)
            .collect();
        // Each list waits before its own round. The wait after a round is
        // made at the start of the next list, with the lift already moved;
        // the last one ends the job.
        assert_eq!(waited, [1_000_000, 1_500_000, 2_000_000]);
    }

    #[test]
    fn a_small_focus_step_moves_the_lift_only_when_enough_has_added_up() {
        let mut layer = depth_layer();
        layer.global_passes = 3;
        // 0.04 mm a round is 256 pulses: the lift first moves for round three.
        layer.focus_step_mm = 0.04;
        let (run, _) = three_rounds(&layer, true);
        assert_eq!(
            run.job
                .groups
                .iter()
                .map(|group| group.lift_pulses)
                .collect::<Vec<_>>(),
            [0, 512]
        );
    }

    #[test]
    fn the_preview_time_of_a_focus_stepping_job_includes_its_lift_moves() {
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        profile.firmware_type = "bsl".into();
        let galvo = profile.galvo.as_mut().unwrap();
        galvo.g3_area_profile = Some(area.to_string_lossy().into_owned());
        galvo.g3_z_axis_index = Some(1);
        galvo.g3_lift_half_mm_pulses = Some(-3200);
        let mut layer = depth_layer();
        layer.global_passes = 3;
        let (project, plan) = depth_plan(&layer, in_rounds(hatch(&layer, None), 3));
        let without_lift = preview_seconds(&plan, &project, &profile).unwrap().unwrap();
        layer.focus_step_mm = 0.1;
        let (project, plan) = depth_plan(&layer, in_rounds(hatch(&layer, None), 3));
        let run = PreparedBslRun::from_execution_plan(&plan, &project, &profile, None).unwrap();
        assert_eq!(
            preview_seconds(&plan, &project, &profile).unwrap(),
            Some(run.estimated_secs())
        );
        assert!(run.estimated_secs() > without_lift);
    }

    #[test]
    fn an_ordinary_job_has_no_pass_markers() {
        let layer = depth_layer();
        let run = prepared(&layer, vec![hatch(&layer, None)]);
        assert!(run.pass_markers().is_empty());
        assert!(
            !run.job.groups[0]
                .operations
                .iter()
                .any(|call| matches!(call, ListCall::PassStart { .. }))
        );
    }

    #[test]
    fn preflight_rounds_fiber_power_only_for_selected_artwork() {
        use crate::ops::planning::{
            SessionJobOptions, apply_session_job_options, offline_galvo_plan,
        };
        use beambench_common::geometry::Bounds;
        use beambench_core::{
            Layer, ObjectData, OperationType, ProjectObject, ShapeKind,
            galvo::{GalvoProfileSettings, GalvoSource},
        };
        use serde_json::json;

        let temp = tempfile::tempdir().unwrap();
        let mut grid = [0u8; 256];
        grid[..7].copy_from_slice(b"BSLCLDT");
        grid[10..18].copy_from_slice(&185f64.to_le_bytes());
        grid[18..26].copy_from_slice(&170f64.to_le_bytes());
        std::fs::write(temp.path().join("test.cor"), grid).unwrap();
        let scanner = json!({"work_area_mm":170., "galvo_size_mm":185., "swap_xy":false,
            "reverse_x":false,"reverse_y":true,"rotation_deg":0.,"offset_x_mm":0.,
            "offset_y_mm":0.,"grid_file":"test.cor",
            "grid_sha256":"9057be38c4593b374a603f097b8426be5d92365acd2c1b27efb0070362978fd3"});
        let area = temp.path().join("area.json");
        std::fs::write(&area, json!({"red":scanner,"blue":scanner}).to_string()).unwrap();
        let profile = MachineProfile {
            galvo: Some(GalvoProfileSettings {
                sources: vec![GalvoSource {
                    pulse_widths_ns: vec![100],
                    fiber_power_map_percent: Some(std::array::from_fn(|i| (i * 10) as f64)),
                    g3_pen_pulses: Some(BslPenPulseDefaults {
                        pulse_width_us: 1.,
                        mopa_width_ns: 10,
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut project = Project::new("Two fiber layers");
        project.workspace.bed_width_mm = 100.;
        project.workspace.bed_height_mm = 100.;
        project.start_from = beambench_common::StartFromMode::AbsoluteCoords;
        for (name, power, x) in [("Whole", 1., 35.), ("Fractional", 0.5, 45.)] {
            let mut layer = Layer::new_single_entry(name, OperationType::Line);
            layer.entries[0].power_percent = power;
            let id = project.add_layer(layer).id;
            project.add_object(ProjectObject::new(
                name,
                id,
                Bounds::new(Point2D::new(x, 40.), Point2D::new(x + 5., 45.)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 5.,
                    height: 5.,
                    corner_radius: 0.,
                },
            ));
        }
        let preflight = |options| {
            let (mut effective, _) = apply_session_job_options(project.clone(), &options).unwrap();
            let (_, plan) = offline_galvo_plan(&mut effective, &profile).unwrap();
            check_bsl_job_instructions(&plan, &project, &profile, Some(area.clone()))
        };
        let (both, _) = preflight(SessionJobOptions::default()).unwrap();
        assert!(both.power_notice.is_some());
        let (single, _) = preflight(SessionJobOptions {
            cut_selected_graphics: true,
            selected_object_ids: vec![project.objects[0].id.to_string()],
            ..Default::default()
        })
        .unwrap();
        assert!(single.power_notice.is_none());
        assert!(single.instructions.contains("1 galvo job group."));
        assert!(
            single
                .source_selection
                .unwrap_err()
                .message
                .contains("missing the saved controller mode")
        );
        // A laser with one source, its saved mode and lens settings for that
        // source alone: the job is planned without an output to switch.
        let mut fiber_only = profile.clone();
        fiber_only.galvo.as_mut().unwrap().sources[0].g3_laser_mode = Some(3);
        let red_only = temp.path().join("red-only.json");
        std::fs::write(&red_only, json!({"red":scanner}).to_string()).unwrap();
        let options = SessionJobOptions {
            cut_selected_graphics: true,
            selected_object_ids: vec![project.objects[0].id.to_string()],
            ..Default::default()
        };
        let (mut effective, _) = apply_session_job_options(project.clone(), &options).unwrap();
        let (_, plan) = offline_galvo_plan(&mut effective, &fiber_only).unwrap();
        let (planned, _) =
            check_bsl_job_instructions(&plan, &project, &fiber_only, Some(red_only)).unwrap();
        assert!(
            planned
                .source_selection
                .unwrap()
                .contains("This laser has one source, so no output is switched.")
        );
        for layer in &mut project.layers {
            for entry in &mut layer.entries {
                entry.output_enabled = false;
            }
        }
        let (_, empty_plan) = offline_galvo_plan(&mut project, &profile).unwrap();
        assert!(empty_plan.segments.is_empty());
        let empty_message = |project: &Project| {
            check_bsl_job_instructions(&empty_plan, project, &profile, Some(area.clone()))
                .err()
                .unwrap()
                .message
        };
        assert!(empty_message(&project).contains("Output is off for every artwork operation"));
        project.objects.clear();
        assert_eq!(
            empty_message(&project),
            "The enabled artwork contains no marking paths."
        );
    }

    #[test]
    fn preflight_checks_focus_changes_in_execution_order() {
        for offsets in [vec![0.], vec![-1.25, -1.25]] {
            assert!(check_focus_offsets(offsets.into_iter()).is_ok());
        }
        let err = check_focus_offsets([0., 0., -1.25, 0.].into_iter()).unwrap_err();
        assert!(
            err.message
                .contains("Group 3 changes the requested Z offset from 0 mm to -1.25 mm")
        );
        let back_to_zero = check_focus_offsets([-1.25, 0.].into_iter()).unwrap_err();
        assert!(
            back_to_zero
                .message
                .contains("Group 2 changes the requested Z offset from -1.25 mm to 0 mm")
        );
    }

    #[test]
    fn marking_selection_changes_only_the_configured_bit() {
        use beambench_core::galvo::BslSourceSelector;
        for bit in [0, 4, 31] {
            for active_high in [false, true] {
                let selector = BslSourceSelector {
                    output_bit: bit,
                    active_high,
                };
                for (source, expected_high) in [
                    (GalvoSourceKind::Diode, active_high),
                    (GalvoSourceKind::Fiber, !active_high),
                ] {
                    let output = BslSourceOutput::for_marking(selector, source).unwrap();
                    assert_eq!(output.mask, 1_u32 << bit);
                    for baseline in [0, 9, 0xa5a55a5a, u32::MAX] {
                        let result = (baseline & !output.mask) | output.value;
                        assert_eq!((result >> bit) & 1, u32::from(expected_high));
                        assert_eq!(baseline & !output.mask, result & !output.mask);
                    }
                }
                assert!(BslSourceOutput::for_marking(selector, GalvoSourceKind::Co2).is_none());
            }
        }
    }

    #[test]
    fn slow_jumps_keep_one_settling_delay_and_share_the_job_command_budget() {
        let timing = GalvoTiming {
            jump_speed_mm_min: 600.,
            jump_delay_long_distance_mm: 1.,
            jump_delay_short_us: 7,
            jump_delay_long_us: 93,
            ..Default::default()
        };
        let origin = Point2D::zero();
        let endpoint = Point2D::new(1.2, 1.6);
        for from in [None, Some(origin)] {
            let mut ops = Vec::new();
            let mut remaining = 3; // Three intermediate points fit, but the wait would not.
            assert!(append_jump(&mut ops, from, endpoint, timing, &mut remaining).is_err());
            assert!(ops.is_empty());
            assert_eq!(remaining, 3);
            remaining += 1;
            append_jump(&mut ops, from, endpoint, timing, &mut remaining).unwrap();
            assert_eq!(remaining, 0);
            for (index, op) in ops[..4].iter().enumerate() {
                let BslJobStep::JumpAbsolute { x_mm, y_mm } = op else {
                    panic!("expected travel")
                };
                let point = origin.lerp(&endpoint, (index + 1) as f64 / 4.);
                assert_eq!((*x_mm, *y_mm), (point.x, point.y));
            }
            assert!(matches!(
                ops[4..],
                [BslJobStep::LongDelay { microseconds: 93 }]
            ));
        }
    }

    #[test]
    fn explicit_waits_respect_threshold_and_remaining_list_capacity() {
        let timing = GalvoTiming {
            jump_delay_short_us: 24,
            jump_delay_long_us: 12,
            jump_delay_long_distance_mm: 5.,
            ..Default::default()
        };
        let origin = Point2D::zero();
        let mut ops = Vec::new();
        let mut remaining = 3;
        for from in [
            None,
            Some(Point2D::new(3., 4.)),
            Some(Point2D::new(3., 4.1)),
        ] {
            append_jump(&mut ops, from, origin, timing, &mut remaining).unwrap();
        }
        assert!(matches!(ops[1], BslJobStep::LongDelay { microseconds: 24 }));
        assert!(matches!(ops[3], BslJobStep::LongDelay { microseconds: 24 }));
        assert!(matches!(ops[5], BslJobStep::LongDelay { microseconds: 12 }));
        assert_eq!(remaining, 0);
        assert!(append_jump(&mut ops, None, origin, timing, &mut remaining).is_err());
        assert_eq!(ops.len(), 6);
        let no_wait = GalvoTiming {
            jump_delay_short_us: 0,
            jump_delay_long_us: 0,
            ..timing
        };
        append_jump(&mut ops, None, origin, no_wait, &mut remaining).unwrap();
        assert!(matches!(ops[6..], [BslJobStep::JumpAbsolute { .. }]));
    }

    #[test]
    fn mopa_preflight_explains_mixed_sources_and_oscillator_blockers() {
        use beambench_core::{
            Layer, MaterialTestSettings, OperationType, QualityTestRequest,
            galvo::{BslSourceSelector, GalvoSource},
        };
        let temp = tempfile::tempdir().unwrap();
        let (mut profile, area) = fiber_bsl(temp.path());
        {
            let mut area_doc: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&area).unwrap()).unwrap();
            let red = area_doc["red"].clone();
            area_doc["blue"] = red;
            std::fs::write(&area, area_doc.to_string()).unwrap();

            let galvo = profile.galvo.as_mut().unwrap();
            galvo.g3_source_selector = Some(BslSourceSelector {
                output_bit: 4,
                active_high: true,
            });
            galvo.sources[0].g3_mo_timing = Some(BslMasterOscillatorTiming {
                open_us: 8000,
                close_us: 0,
                leak_type: Some(0),
            });
            galvo.sources.push(GalvoSource {
                id: "diode".into(),
                name: "Blue diode".into(),
                kind: GalvoSourceKind::Diode,
                default_frequency_khz: 20.0,
                g3_laser_mode: Some(0),
                g3_pen_pulses: galvo.sources[0].g3_pen_pulses,
                pwm_duty_map_percent: Some(std::array::from_fn(|i| (i * 10) as f64)),
                ..Default::default()
            });
        }
        // Build a mixed fiber + diode job.
        let fiber_id = profile.galvo.as_ref().unwrap().sources[0].id.clone();
        let mut fiber_layer = Layer::new_single_entry("Fiber", OperationType::Image);
        fiber_layer.entries[0].galvo = Some(beambench_core::galvo::GalvoEntrySettings {
            source_id: Some(fiber_id),
            ..Default::default()
        });
        fiber_layer.entries[0].power_percent = 10.0;
        let mut diode_layer = Layer::new_single_entry("Diode", OperationType::Image);
        diode_layer.entries[0].galvo = Some(beambench_core::galvo::GalvoEntrySettings {
            source_id: Some("diode".into()),
            ..Default::default()
        });
        diode_layer.entries[0].power_percent = 10.0;
        let (mut project, plan) = depth_plan(
            &fiber_layer,
            vec![hatch(&fiber_layer, None), hatch(&diode_layer, None)],
        );
        project.layers.push(diode_layer);
        let (checks, prepared) =
            check_bsl_job_instructions(&plan, &project, &profile, Some(area.clone())).unwrap();
        let mixed_err = checks.marking_sources.unwrap_err().message;
        assert!(mixed_err.contains("cannot mix MOPA fiber"), "{mixed_err}");
        assert_eq!(
            prepared.mopa_oscillator_blocker().as_deref(),
            Some(mixed_err.as_str())
        );

        // Now check single-source MOPA oscillator configuration blockers.
        let mut settings = MaterialTestSettings::default();
        settings.sample_entry.speed_mm_min = 60_000.0;
        let request = QualityTestRequest::Material(settings);
        let (plan, project) = crate::ops::quality_test::offline_galvo_test(&request, &profile);

        for (timing, expected_fragment) in [
            (None, "missing the saved MOPA master oscillator timing"),
            (
                Some(BslMasterOscillatorTiming {
                    open_us: 8000,
                    close_us: 0,
                    leak_type: None,
                }),
                "missing the saved MOPA leak mode",
            ),
            (
                Some(BslMasterOscillatorTiming {
                    open_us: 8000,
                    close_us: 0,
                    leak_type: Some(1),
                }),
                "MOPA leak mode 1",
            ),
            (
                Some(BslMasterOscillatorTiming {
                    open_us: 65_536,
                    close_us: 0,
                    leak_type: Some(0),
                }),
                "65535 µs",
            ),
        ] {
            let mut p = profile.clone();
            p.galvo.as_mut().unwrap().sources[0].g3_mo_timing = timing;
            let (checks, _) =
                check_bsl_job_instructions(&plan, &project, &p, Some(area.clone())).unwrap();
            let err = checks.marking_sources.unwrap_err().message;
            assert!(
                err.contains(expected_fragment),
                "expected '{expected_fragment}' in '{err}'"
            );
            assert!(!err.contains("PWM diode group"), "{err}");
        }
    }
}
