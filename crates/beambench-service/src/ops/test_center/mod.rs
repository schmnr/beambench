//! Offline controller checks. Only owned snapshots enter the compilers. No
//! session handles, transport selection, or machine dispatch on this path.
use super::{output, profiles};
use crate::ServiceContext;
use beambench_core::{MachineProfile, Project};
use beambench_planner::{ExecutionPlan, PlanSegment, PlannerInput, build_plan_with_input};
pub use catalog::Target;
use fixtures::FIXTURES;
pub use fixtures::Fixture;
use serde::Serialize;

mod archive;
mod boards;
mod catalog;
mod fixtures;
mod gcode;
mod limitations;
pub use limitations::LimitationCheck;
#[cfg(test)]
mod tests;

const MAX_MOTIONS: usize = 200_000;
const TRACE_LIMIT: &str = "Virtual trace exceeds 200,000 moves. Try a smaller job.";

#[derive(Clone, Debug, Default, Serialize)]
pub struct Motion {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub a: f64,
    pub power: f64,
    pub ms: f64,
    pub command: String,
}

#[derive(Debug, Serialize)]
pub struct Trace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    pub fidelity: String,
    pub warnings: Vec<String>,
    pub motions: Vec<Motion>,
}

impl Trace {
    fn new(fidelity: &str) -> Self {
        Self {
            width: None,
            height: None,
            fidelity: fidelity.into(),
            warnings: Vec::new(),
            motions: Vec::new(),
        }
    }

    fn push(&mut self, motion: Motion) -> Result<(), String> {
        if self.motions.len() >= MAX_MOTIONS {
            return Err(TRACE_LIMIT.into());
        }
        if ![motion.x, motion.y, motion.z, motion.a, motion.ms]
            .iter()
            .all(|n| n.is_finite())
            || motion.ms < 0.
            || !(0.0..=100.).contains(&motion.power)
        {
            return Err(format!("Invalid virtual motion at {}", motion.command));
        }
        self.motions.push(motion);
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub targets: Vec<Target>,
    pub fixtures: &'static [Fixture],
    pub has_project: bool,
}

pub fn catalog(ctx: &ServiceContext) -> Result<Catalog, String> {
    let profiles = ctx
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .machine_profiles
        .clone();
    let has_project = ctx.project.lock().map_err(|e| e.to_string())?.is_some();
    Ok(Catalog {
        targets: catalog::targets(profiles::profile_presets(), profiles),
        fixtures: FIXTURES,
        has_project,
    })
}

pub fn trace(ctx: &ServiceContext, target_id: &str, fixture_id: &str) -> Result<Trace, String> {
    let target = catalog(ctx)?
        .targets
        .into_iter()
        .find(|t| t.matches_id(target_id))
        .ok_or("Unknown virtual target")?;
    let current = if fixture_id == "current" {
        Some(
            ctx.project
                .lock()
                .map_err(|e| e.to_string())?
                .clone()
                .ok_or("Open a project first.")?,
        )
    } else {
        None
    };
    compile(&target, fixture_id, current)
}

fn compile(target: &Target, id: &str, current: Option<Project>) -> Result<Trace, String> {
    if current.is_none()
        && let Some((_, reason)) = fixtures::unsupported(target, id)
    {
        return Err(format!("unsupported: {reason}"));
    }
    let trace = generate(target, id, current)?;
    validate(target, id, &trace)?;
    Ok(trace)
}

const D1_START_MODE: &str = "xTool D1 needs Current Position and a top-left workspace.";

// Generate offline output separately so the matrix can also test a known
// refusal or conversion without exposing that output as a supported job.
fn generate(target: &Target, id: &str, current: Option<Project>) -> Result<Trace, String> {
    if target.status_only {
        return Err(format!(
            "unsupported: {}",
            crate::bsl_runtime::NEEDS_OWN_SETTINGS
        ));
    }
    let mut profile = target.profile.clone();
    if target.driver == "unknown" {
        return Err("untested: No adapter for this firmware.".into());
    }
    if ![target.width, target.height, profile.max_speed_mm_min]
        .iter()
        .all(|n| n.is_finite() && *n > 0.)
    {
        return Err("Invalid target dimensions or speed.".into());
    }
    let (width, height) = if current.is_some() && !target.galvo {
        profile.workspace_dimensions_mm()
    } else {
        (target.width, target.height)
    };
    if ![width, height].iter().all(|n| n.is_finite() && *n > 0.) {
        return Err("Invalid virtual workspace.".into());
    }
    let project = if let Some(mut job) = current {
        job.workspace = super::project::new_project_workspace_from_machine_profile(&profile);
        job.workspace.bed_width_mm = width;
        job.workspace.bed_height_mm = height;
        job.machine_profile_id = Some(profile.id);
        job.machine_profile_snapshot = None;
        super::project::refresh_project_text_caches(&mut job);
        job.start_from = output::machine_start_from(job.start_from, &profile);
        if job.start_from == beambench_common::StartFromMode::UserOrigin
            && job.user_origin.is_none()
        {
            return Err("Set a project origin before replaying a User Origin job.".into());
        }
        job
    } else {
        fixtures::build(target, &mut profile, id)?
    };
    // Resolve Current Position without consulting a connected machine.
    // Leave clearance for overscan on each side of the virtual bed.
    let mut runtime = beambench_planner::OptimizationRuntime::default();
    if project.start_from == beambench_common::StartFromMode::CurrentPosition {
        use beambench_common::geometry::{Bounds, Point2D};
        let margin = 2_f64.min(width.min(height) / 4.);
        let area = Bounds::new(
            Point2D::new(margin, margin),
            Point2D::new(width - margin, height - margin),
        );
        runtime.current_position = Some(beambench_planner::job_anchor_point_for_origin(
            project.job_origin,
            &area,
            project.workspace.origin,
        ));
    }
    let virtual_head = runtime.current_position;
    if target.driver == "xtool_d1"
        && (project.start_from != beambench_common::StartFromMode::CurrentPosition
            || project.workspace.origin != beambench_core::WorkspaceOrigin::TopLeft
            || profile.origin != beambench_core::WorkspaceOrigin::TopLeft)
    {
        return Err(format!("unsupported: {D1_START_MODE}"));
    }
    let input = PlannerInput::new(
        project.optimization.clone(),
        runtime,
        output::build_planner_calibration(&profile),
    )
    .with_depth_map_output(target.depth_map_output);
    let plan = build_plan_with_input(&project, &input).map_err(|e| e.to_string())?;
    if !plan.failed_entries.is_empty() {
        return Err("Incomplete job. Planning failed for one or more operations.".into());
    }
    limit_plan(&plan)?;
    let d = target.driver;
    // Probe native dot output only for the bundled test tile. Keep the
    // current-project guard in place even if a compiler accepts dwell words.
    if matches!(d, "xtool_d1" | "xtool_m1")
        && id != "dots"
        && beambench_grbl::gcode::has_stationary_pulses(&plan)
    {
        return Err("unsupported: Native xTool pulse output is unverified.".into());
    }
    let mut trace = match d {
        "aliencell_wifi" | "xtool_v2" => {
            archive::compile(d, &profile, &project, &plan, virtual_head)
        }
        "jcz" | "bsl" | "ruida" | "lihuiyu" | "trocen" | "topwisdom" | "hpgl" => {
            boards::compile(d, &profile, &project, &plan, virtual_head)
        }
        _ => gcode::compile(d, &profile, &project, &plan, virtual_head),
    }?;
    if let Some((x, y)) = virtual_head {
        trace.warnings.push(format!(
            "Current Position uses a virtual anchor at X {x:.2}, Y {y:.2} mm."
        ));
    }
    if Scope::for_fixture(id) == Scope::SyntheticAccessory {
        trace.warnings.push("This job adds a virtual accessory. Physical accessory support and calibration are not verified.".into());
    }
    if id == "current" {
        trace.warnings.push("Replanned all enabled layers on the virtual bed. No live head position, selection filter or session alignment.".into());
    }
    trace
        .warnings
        .extend(plan.warnings.into_iter().map(|w| w.message));
    trace.width = Some(width);
    trace.height = Some(height);
    normalize_edges(target, &mut trace);
    Ok(trace)
}

// Some adapters allocate whole archives or expand compact galvo paths before
// the first move reaches Trace::push. Check input size before that expansion.
fn limit_plan(plan: &ExecutionPlan) -> Result<(), String> {
    let mut remaining = MAX_MOTIONS;
    let mut charge = |count: usize| {
        remaining=remaining.checked_sub(count).ok_or("Job exceeds the virtual input limit of 200,000 points or raster runs. Try a smaller job.")?;
        Ok::<_, String>(())
    };
    for segment in &plan.segments {
        match segment {
            PlanSegment::Vector { polyline, .. } => charge(polyline.len())?,
            PlanSegment::GalvoPath { path, .. } => charge(path.count())?,
            PlanSegment::Dot { points, .. } => charge(points.len())?,
            PlanSegment::Raster { scanlines, .. } => {
                for row in scanlines {
                    charge(row.runs.len())?;
                }
            }
            PlanSegment::Frame { path, .. } => charge(path.len())?,
            PlanSegment::Travel { .. } | PlanSegment::OffsetFill { .. } => charge(1)?,
        }
    }
    Ok(())
}

// Preserve the encoded command in the inspector. Snap only quantization
// spill at a physical edge, so playback and validation share one boundary.
fn normalize_edges(target: &Target, trace: &mut Trace) {
    let epsilon = match target.driver {
        "lihuiyu" => beambench_lihuiyu::M2_MILLIMETRES_PER_STEP * 0.5,
        "hpgl" => 0.5 / 40.,
        "trocen" | "topwisdom" => 0.01,
        // A D1 file rounds both the G92 shift and its endpoints.
        "xtool_v2" | "xtool_d1" => 0.001,
        _ => 1e-7,
    } + 1e-9;
    let width = trace.width.unwrap_or(target.width);
    let height = trace.height.unwrap_or(target.height);
    let mut rounded = false;
    for m in &mut trace.motions {
        for (axis, limit) in [(&mut m.x, width), (&mut m.y, height)] {
            let value = axis.clamp(0., limit);
            if *axis != value && (*axis - value).abs() <= epsilon {
                *axis = value;
                rounded = true;
            }
        }
    }
    if rounded {
        trace.warnings.push(
            "Rounded controller steps at the workspace boundary are shown on the bed edge.".into(),
        );
    }
}

fn validate(target: &Target, id: &str, trace: &Trace) -> Result<(), String> {
    let moves = &trace.motions;
    let duration: f64 = moves.iter().map(|m| m.ms).sum();
    if !duration.is_finite() || duration <= 0. {
        return Err("No valid run duration in output.".into());
    }
    if !moves.iter().any(|m| m.power > 0.) {
        return Err("No marking motion in output.".into());
    }
    if let Some(m) = moves.iter().find(|m| {
        m.x < 0.
            || m.y < 0.
            || m.x > trace.width.unwrap_or(target.width)
            || m.y > trace.height.unwrap_or(target.height)
    }) {
        return Err(format!(
            "Outside the virtual bed at ({:.3}, {:.3}) mm.",
            m.x, m.y
        ));
    }
    let size = (target.width.min(target.height) * 0.12).min(16.);
    let marking_length: f64 = moves
        .windows(2)
        .filter(|w| w[1].power > 0.)
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .sum();
    let modulated = || {
        let mut powers = moves.iter().map(|m| m.power).filter(|p| *p > 0.);
        powers
            .next()
            .is_some_and(|p| powers.any(|q| (p - q).abs() > 0.1))
    };
    if matches!(id, "raster" | "grayscale") {
        // The 4 mm tile has at least 39 distinct rows, including on a
        // quantized Nano. Count scan rows rather than subdivisions of a line.
        // Galvo lists already include the profile's exchanged axes.
        let swapped = matches!(target.driver, "jcz" | "bsl")
            && target.profile.galvo.as_ref().is_some_and(|g| g.swap_xy);
        let rows: std::collections::HashSet<_> = moves
            .iter()
            .filter(|m| m.power > 0.)
            .map(|m| ((if swapped { m.x } else { m.y }) * 1000.).round() as i64)
            .collect();
        let tile = size.min(4.);
        if rows.len() < ((tile / 0.1).floor() as usize).saturating_sub(1).max(1) {
            return Err(format!(
                "Incomplete raster, only {} marking rows.",
                rows.len()
            ));
        }
        // DSP files carry scan rows. The controller supplies the run-up,
        // unlike adapters that explicitly send laser-off overscan moves.
        if id == "raster"
            && target.kind != "export"
            && !matches!(target.driver, "jcz" | "bsl" | "topwisdom")
        {
            let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
            for pair in moves.windows(2).filter(|pair| pair[1].power > 0.) {
                min = min.min(pair[0].x).min(pair[1].x);
                max = max.max(pair[0].x).max(pair[1].x);
            }
            // Native encoders can require more than the requested 1 mm.
            // Ignore vertical transitions and park moves when checking run-out.
            let mut left = false;
            let mut right = false;
            for pair in moves.windows(2) {
                let (start, end) = (&pair[0], &pair[1]);
                if end.power == 0.
                    && (start.y - end.y).abs() < 0.001
                    && (start.x - end.x).abs() > 0.9
                {
                    left |= start.x.min(end.x) < min - 0.9;
                    right |= start.x.max(end.x) > max + 0.9;
                }
            }
            if !left || !right {
                return Err("Missing laser-off overscan at a raster edge.".into());
            }
        }
    }
    match id {
        "vector" if (marking_length - 6. * size).abs() > 0.5 => Err(format!(
            "Expected two contours, got {marking_length:.2} mm of marking."
        )),
        "vector" if !matches!(target.driver, "lihuiyu" | "hpgl") && !modulated() => {
            Err("Missing vector power change.".into())
        }
        "passes" if (marking_length - 8. * size).abs() > 0.5 => Err(format!(
            "Expected two full passes, got {marking_length:.2} mm of marking."
        )),
        "grayscale" if !modulated() => Err("No grayscale power modulation in output.".into()),
        "focus" if (marking_length - 8. * size).abs() > 0.5 => {
            Err("Incomplete focus passes.".into())
        }
        "focus"
            if !moves
                .iter()
                .any(|m| m.power > 0. && (m.z.abs() - 0.5).abs() < 0.01)
                || !moves.iter().any(|m| m.power > 0. && m.z.abs() < 0.01) =>
        {
            Err("No Z motion in two-pass output.".into())
        }
        "rotary" if target.galvo && !moves.iter().any(|m| m.a.abs() > 0.001) => {
            Err("No rotary indexing between marking strips.".into())
        }
        "rotary"
            if !target.galvo
                && ((marking_length - 4. * size).abs() > 0.5
                    || !moves
                        .windows(2)
                        .any(|w| w[1].power > 0. && (w[1].a - w[0].a).abs() > 0.001)) =>
        {
            Err("Missing powered rotation or incomplete rotary contour.".into())
        }
        "dots"
            if !moves.windows(2).any(|w| {
                w[1].power > 0.
                    && (w[1].ms - 20.).abs() < 0.01
                    && w[1].x == w[0].x
                    && w[1].y == w[0].y
            }) =>
        {
            Err("No stationary powered dwell in output.".into())
        }
        _ => Ok(()),
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Passed,
    Failed,
    Unsupported,
    Untested,
}

/// Describes what a successful simulator run exercises, never a physical
/// capability claim. A skipped accessory fixture keeps its intended scope.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Standard,
    SyntheticAccessory,
}

impl Scope {
    fn for_fixture(id: &str) -> Self {
        match id {
            "focus" | "rotary" => Self::SyntheticAccessory,
            _ => Self::Standard,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnsupportedReason {
    HardwareLimit,
    DriverUnsupported,
    SimulatorGap,
    Unverified,
    ModeRestriction,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub target_id: String,
    pub fixture_id: &'static str,
    pub status: Status,
    pub scope: Scope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<UnsupportedReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limitation_check: Option<LimitationCheck>,
    pub detail: String,
    pub motions: usize,
    pub ms: f64,
    pub fidelity: String,
}

fn check(target: &Target, fixture: &Fixture) -> Row {
    check_with_trace(target, fixture).0
}

/// Return one cell at a time so automated checks can replay the entire
/// bundled catalog without retaining thousands of traces in memory.
pub fn check_with_trace(target: &Target, fixture: &Fixture) -> (Row, Option<Trace>) {
    let mut row = Row {
        target_id: target.id.clone(),
        fixture_id: fixture.id,
        status: Status::Failed,
        scope: Scope::for_fixture(fixture.id),
        reason: None,
        limitation_check: None,
        detail: String::new(),
        motions: 0,
        ms: 0.,
        fidelity: String::new(),
    };
    if target.kind != "profile" && target.status_only {
        row.detail = "Bundled target is missing the settings required for marking.".into();
        return (row, None);
    }
    if target.kind != "profile"
        && let Some((reason, detail)) = fixtures::unsupported(target, fixture.id)
    {
        match limitations::check(target, fixture.id, generate(target, fixture.id, None)) {
            Ok(verified) => {
                row.status = Status::Unsupported;
                row.reason = Some(reason);
                row.detail = detail.to_owned();
                row.limitation_check = Some(verified);
            }
            Err(problem) => row.detail = problem,
        }
        return (row, None);
    }
    match compile(target, fixture.id, None) {
        Ok(trace) => {
            row.status = Status::Passed;
            row.detail = trace.warnings.join(" ");
            row.motions = trace.motions.len();
            row.ms = trace.motions.iter().map(|m| m.ms).sum();
            row.fidelity = trace.fidelity.clone();
            return (row, Some(trace));
        }
        Err(error) => {
            if let Some(reason) = error.strip_prefix("unsupported: ") {
                // A newly rejected bundled fixture is a failure. Do not let
                // a compiler regression turn into a new expected omission.
                row.reason = fixtures::unsupported(target, fixture.id)
                    .map(|(kind, _)| kind)
                    .or_else(|| {
                        (target.kind == "profile").then(|| {
                            if reason.starts_with(gcode::REPLAY_GAP) {
                                UnsupportedReason::SimulatorGap
                            } else if reason == D1_START_MODE {
                                UnsupportedReason::ModeRestriction
                            } else {
                                UnsupportedReason::Unverified
                            }
                        })
                    });
                if row.reason.is_some() {
                    row.status = Status::Unsupported;
                }
                row.detail = reason.into();
            } else if let Some(reason) = error.strip_prefix("untested: ") {
                row.status = Status::Untested;
                row.detail = reason.into();
            } else {
                row.detail = error;
            }
        }
    }
    (row, None)
}

fn rows(target: &Target) -> impl Iterator<Item = Row> + '_ {
    FIXTURES.iter().map(|fixture| check(target, fixture))
}

pub fn matrix(ctx: &ServiceContext, ids: &[String]) -> Result<Vec<Row>, String> {
    if ids.is_empty() || ids.len() > 12 {
        return Err("Select 1–12 targets per batch.".into());
    }
    let targets = catalog(ctx)?.targets;
    let mut report = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        let target = targets
            .iter()
            .find(|t| t.matches_id(id))
            .ok_or("Virtual target no longer exists.")?;
        if seen.insert(&target.id) {
            report.extend(rows(target));
        }
    }
    Ok(report)
}

/// Reproducible offline run. Never consult user settings or downloaded catalogs.
pub fn release_catalog() -> Catalog {
    Catalog {
        targets: catalog::targets(profiles::release_presets(), Vec::new()),
        fixtures: FIXTURES,
        has_project: false,
    }
}

pub fn save_report(path: &std::path::Path, contents: &str) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err("Choose a .json report file.".into());
    }
    let report: serde_json::Value = serde_json::from_str(contents).map_err(|e| e.to_string())?;
    if report["simulation_only"] != true
        || !report["rows"].is_array()
        || !report["fault_suites"].is_array()
    {
        return Err("Invalid virtual machine report.".into());
    }
    super::feedback::write_file_atomic(path, contents.as_bytes()).map_err(|e| e.to_string())
}
