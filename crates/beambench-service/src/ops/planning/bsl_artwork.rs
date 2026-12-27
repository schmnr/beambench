//! Rehearse planned artwork in drawing order using only mirror jumps. Each
//! contiguous group with the same source and focus gets its own list and ends at field center.
use super::{CylinderCentre, lower_galvo_artwork, offline_galvo_plan};
use crate::error::{ServiceError, ServiceResult};
use crate::ops::bsl_calibration::{SourceGrids, read_source_grids};
use beambench_common::geometry::Point2D;
use beambench_core::{MachineProfile, Project, galvo::GalvoSourceKind};
use beambench_galvo::{
    GalvoCompileConfig,
    bsl::{
        calibration::{CorrectionSetup, GridCorrection},
        mirror::{MirrorCall, MirrorList},
    },
};
use beambench_planner::{GalvoMarkParams, GalvoStrokeKind, PlanWarning};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct BslArtworkRehearsal {
    pub groups: Vec<ArtworkGroup>,
    pub warnings: Vec<PlanWarning>,
}

/// Summarize the mirror-only rehearsal without building individual SDK calls.
pub fn summarize_bsl_artwork_for_profile(
    project: Project,
    profile: &MachineProfile,
    area: Option<PathBuf>,
) -> ServiceResult<BslArtworkSummary> {
    let grids = lens_grids(area, profile)?;
    let artwork = plan_paths(project, profile, &grids, PathMode::Compact)?;
    let groups = artwork
        .groups
        .into_iter()
        .map(|g| ArtworkGroupSummary {
            source_id: g.source_id,
            focus: g.focus,
            strokes: g.strokes.len(),
            segments: g
                .strokes
                .iter()
                .map(|s| s.motion.as_ref().map_or(s.count - 1, |path| path.marks()))
                .sum(),
            estimated_pwm_high_us: None,
            source_output: None,
        })
        .collect();
    Ok(BslArtworkSummary {
        groups,
        warnings: artwork.warnings,
    })
}

#[derive(Debug, Serialize)]
pub struct ArtworkGroupSummary {
    pub source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<BslFocusSetting>,
    pub strokes: usize,
    pub segments: usize,
    /// Minimum and maximum modeled PWM high times for this source group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_pwm_high_us: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_output: Option<super::bsl_job::BslSourceOutput>,
}

#[derive(Debug, Serialize)]
pub struct BslArtworkSummary {
    pub groups: Vec<ArtworkGroupSummary>,
    pub warnings: Vec<PlanWarning>,
}

/// Project requirements for one list. A material height is not a machine Z coordinate.
#[derive(Debug, Default, Copy, Clone, PartialEq, Serialize, Deserialize)]
pub struct BslFocusSetting {
    pub z_offset_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_height_mm: Option<f64>,
}

pub(super) fn artwork_profile(profile_path: Option<PathBuf>) -> ServiceResult<MachineProfile> {
    let profile_path = profile_path
        .or_else(|| std::env::var_os("BEAMBENCH_BSL_ARTWORK_PROFILE").map(PathBuf::from))
        .ok_or_else(|| {
            ServiceError::invalid_input("Choose a galvo machine profile for the artwork rehearsal.")
        })?;
    Ok(crate::ops::profiles::read_portable_machine_profile(&profile_path)?.profile)
}

pub(super) fn saved_area(
    galvo: Option<&beambench_core::galvo::GalvoProfileSettings>,
) -> Option<PathBuf> {
    galvo?.g3_area_profile.as_deref().map(PathBuf::from)
}

/// The lens settings file of the active galvo profile, when one is known.
pub fn active_bsl_area(ctx: &crate::ServiceContext) -> ServiceResult<Option<PathBuf>> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    Ok(bsl_area_for_profile(&profile))
}

pub(in crate::ops) fn bsl_area_for_profile(profile: &MachineProfile) -> Option<PathBuf> {
    saved_area(profile.galvo.as_ref())
        .or_else(|| std::env::var_os("BEAMBENCH_BSL_AREA_PROFILE").map(PathBuf::from))
}

pub(super) fn active_artwork_profile(ctx: &crate::ServiceContext) -> ServiceResult<MachineProfile> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    if profile.galvo.is_some() {
        Ok(profile)
    } else {
        artwork_profile(None)
    }
}

/// This laser's lens settings file: the one named by the caller, else the one galvo
/// setup saved on the profile, else the development environment variable.
pub(super) fn artwork_area(
    area_path: Option<PathBuf>,
    profile: &MachineProfile,
) -> ServiceResult<PathBuf> {
    area_path
        .or_else(|| bsl_area_for_profile(profile))
        .ok_or_else(|| {
            ServiceError::invalid_input(
                "Choose this laser's local Area profile for the artwork rehearsal.",
            )
        })
}

/// This laser's lens settings: from the file named by the caller or saved by
/// galvo setup, else the standard ones when its own were never read.
pub(super) fn lens_grids(
    area_path: Option<PathBuf>,
    profile: &MachineProfile,
) -> ServiceResult<SourceGrids> {
    if area_path.is_none()
        && bsl_area_for_profile(profile).is_none()
        && let Some(standard) = crate::ops::bsl_calibration::standard_grids(profile)
    {
        return standard;
    }
    read_source_grids(&artwork_area(area_path, profile)?)
}

#[derive(Debug, Serialize)]
pub struct ArtworkGroup {
    pub source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<BslFocusSetting>,
    pub source_kind: GalvoSourceKind,
    /// Number of destinations for each uninterrupted stroke, excluding park.
    pub stroke_point_counts: Vec<usize>,
    pub calibration: CorrectionSetup,
    pub sdk_calls: Vec<MirrorCall>,
}

pub fn rehearse_configured_bsl_artwork(
    project: Project,
    profile_path: Option<PathBuf>,
    area_path: Option<PathBuf>,
) -> ServiceResult<BslArtworkRehearsal> {
    rehearse_bsl_artwork_for_profile(project, &artwork_profile(profile_path)?, area_path)
}

pub fn rehearse_bsl_artwork_for_profile(
    project: Project,
    profile: &MachineProfile,
    area_path: Option<PathBuf>,
) -> ServiceResult<BslArtworkRehearsal> {
    let grids = lens_grids(area_path, profile)?;
    let artwork = plan_paths(project, profile, &grids, PathMode::Explicit)?;
    let mut groups = Vec::new();
    for g in artwork.groups {
        let mut sdk_calls = Vec::new();
        g.list
            .stage(|call| {
                sdk_calls.push(call);
                Ok(())
            })
            .map_err(ServiceError::invalid_state)?;
        groups.push(ArtworkGroup {
            source_id: g.source_id,
            focus: g.focus,
            source_kind: g.source_kind,
            stroke_point_counts: g.strokes.iter().map(|s| s.count).collect(),
            calibration: g
                .calibration
                .ok_or_else(|| ServiceError::invalid_state("Missing BSL correction data."))?,
            sdk_calls,
        });
    }
    Ok(BslArtworkRehearsal {
        groups,
        warnings: artwork.warnings,
    })
}

pub(super) fn source_grid<'a>(
    grids: &'a SourceGrids,
    kind: GalvoSourceKind,
    id: &str,
) -> ServiceResult<&'a GridCorrection> {
    grids.of_kind(kind).ok_or_else(|| {
        ServiceError::invalid_input(format!("Source {id} has no matching Area profile."))
    })
}

pub(super) struct StrokeSpan {
    pub motion: Option<std::sync::Arc<beambench_galvo::bsl::mark_list::MarkPath>>,
    pub count: usize,
    pub params_index: usize,
    /// The sliced depth pass this stroke starts, if it is the first one of
    /// a pass that is sent.
    pub pass: Option<beambench_common::DepthPassProgress>,
    /// Seconds to hold still, beam off, before this stroke is marked.
    pub wait_before_s: f64,
}

pub(super) struct SourcePaths {
    /// Seconds to hold still after the last stroke of the job. Only ever set
    /// on the last group.
    pub wait_after_s: f64,
    pub source_id: String,
    pub focus: Option<BslFocusSetting>,
    pub source_kind: GalvoSourceKind,
    /// Where the focus lift stands for this list, in pulses from where it
    /// stood at the start of the job.
    pub lift_pulses: i32,
    pub strokes: Vec<StrokeSpan>,
    /// One flag per retained artwork point, excluding the final park jump.
    pub smooth: Vec<bool>,
    pub list: MirrorList,
    pub calibration: Option<CorrectionSetup>,
}

pub(super) struct ArtworkPaths {
    pub groups: Vec<SourcePaths>,
    pub params: Vec<GalvoMarkParams>,
    pub warnings: Vec<PlanWarning>,
}

/// Resolve one project point for both artwork and its matching outline.
/// Field units identify coincident destinations; the SDK takes centered mm.
pub(super) fn field_destination(
    p: Point2D,
    project_center: Point2D,
    settings: &beambench_core::galvo::GalvoProfileSettings,
) -> ServiceResult<(beambench_galvo::FieldPoint, Point2D)> {
    beambench_galvo::bsl::mark_list::destination(p, project_center, settings)
        .map_err(ServiceError::invalid_input)
}

/// Only exports of individual moves need to materialize every destination.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PathMode {
    Explicit,
    Compact,
    /// Logical command inspection without local lens or correction files.
    Virtual,
}

pub(super) fn plan_paths(
    mut project: Project,
    profile: &MachineProfile,
    grids: &SourceGrids,
    mode: PathMode,
) -> ServiceResult<ArtworkPaths> {
    let (settings, plan) = offline_galvo_plan(&mut project, profile)?;
    paths_from_plan(
        &plan,
        &project,
        settings,
        grids,
        profile.max_power_percent,
        profile.focus_step_pulses_per_mm(),
        mode,
    )
}

/// Where the focus lift stands for each stroke, in pulses from where it
/// stood at the start of the job. The lift cannot make a move smaller than
/// its smallest step, so it follows the wanted height in moves of at least
/// that size and is never further from it than one of them. Without a lift
/// that can move during a job, it stays where it is.
pub(super) fn lift_positions(
    drops_mm: impl Iterator<Item = f64>,
    pulses_per_mm: Option<f64>,
) -> Vec<i32> {
    let smallest = beambench_galvo::bsl::native::SMALLEST_LIFT_MOVE;
    let mut at = 0_i32;
    drops_mm
        .map(|drop_mm| {
            if let Some(per_mm) = pulses_per_mm {
                let wanted = (drop_mm * per_mm).round() as i32;
                if wanted.abs_diff(at) >= smallest {
                    at = wanted;
                }
            }
            at
        })
        .collect()
}

#[test]
fn the_lift_follows_small_focus_steps_in_moves_it_can_make() {
    let drops = |step: f64, rounds: u32| (0..rounds).map(move |round| step * f64::from(round));
    // 0.02 mm a round on a lift of 6400 pulses a millimetre: 128 pulses a
    // round, moved as 512 every fourth round.
    assert_eq!(
        lift_positions(drops(0.02, 10), Some(6400.0)),
        [0, 0, 0, 0, 512, 512, 512, 512, 1024, 1024]
    );
    assert_eq!(
        lift_positions(drops(0.1, 4), Some(-6400.0)),
        [0, -640, -1280, -1920]
    );
    // Back to the start for the next layer, whatever the last height was.
    assert_eq!(
        lift_positions([0.0, 0.07, 0.0, 0.05].into_iter(), Some(6400.0)),
        [0, 448, 0, 0]
    );
    // No lift, no move.
    assert_eq!(lift_positions(drops(0.5, 3), None), [0, 0, 0]);
}

pub(super) const POWER_NOTICE: &str = "Fiber power is rounded to the nearest whole percent within the machine and source limits. Values below 0.5% are omitted.";

pub(in crate::ops) fn fiber_percent(power: f64, machine_limit: f64, source_limit: f64) -> f64 {
    power.round().min(machine_limit.min(source_limit).floor())
}

pub(super) const HIGHLIGHT_NOTICE: &str =
    "Diode grayscale highlights below the minimum PWM pulse are omitted.";

fn below_minimum(p: &GalvoMarkParams, source: &beambench_core::galvo::GalvoSource) -> bool {
    use beambench_galvo::bsl::pulses::{ControllerPower, SourceSignal};
    if source.kind == GalvoSourceKind::Fiber {
        return false;
    }
    let Some(map) = &source.pwm_duty_map_percent else {
        return false;
    };
    let Some(target) = ControllerPower::for_source(source, p.power_percent, p.frequency_khz) else {
        return false;
    };
    target.is_zero_in_2_0_65()
        || SourceSignal::from_request(source.kind, p.frequency_khz, None, p.power_percent)
            .ok()
            .and_then(|signal| signal.estimate_pwm(p.power_percent, map))
            .is_some_and(|estimate| estimate.below_sdk_minimum())
}

/// Only spans on the same scanline may be joined. In particular do not bridge
/// a highlight, reverse direction, or turn a cylinder bend into a chord.
fn join_spans(
    left: &mut beambench_planner::GalvoStroke,
    right: &beambench_planner::GalvoStroke,
) -> bool {
    if left.kind != right.kind
        || left.z_offset_mm != right.z_offset_mm
        || left.focus_drop_mm != right.focus_drop_mm
    {
        return false;
    }
    let ([a, b], [c, d]) = (left.points.as_slice(), right.points.as_slice()) else {
        return false;
    };
    let (x, y, u, v) = (b.x - a.x, b.y - a.y, d.x - c.x, d.y - c.y);
    let dot = x * u + y * v;
    if b != c || dot <= 0. || (x * v - y * u).abs() > 1e-8 * dot {
        return false;
    }
    left.points[1] = *d;
    true
}

/// Filter before grouping and lift hysteresis. Keep every stroke-indexed
/// annotation attached to the same surviving geometry, including in Dry Run.
pub(super) fn compact_strokes(
    program: &mut beambench_planner::GalvoProgram,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    center: Point2D,
    warnings: &mut Vec<PlanWarning>,
) -> ServiceResult<()> {
    let omit: Vec<_> = program
        .params
        .iter()
        .map(|p| below_minimum(p, &settings.sources[p.source_index]))
        .collect();
    let mut highlights = false;
    let mut ranges = std::mem::take(&mut program.grayscale_ranges)
        .into_iter()
        .peekable();
    let mut kept = 0;
    let mut waits = program.waits.iter_mut().peekable();
    let mut markers = program.pass_markers.iter_mut().peekable();
    let mut may_join = false;
    for i in 0..=program.strokes.len() {
        while let Some(wait) = waits.next_if(|w| w.before_stroke == i) {
            wait.before_stroke = kept;
            may_join = false;
        }
        while let Some(marker) = markers.next_if(|m| m.first_stroke == i) {
            marker.first_stroke = kept;
            may_join = false;
        }
        if i == program.strokes.len() {
            break;
        }
        while ranges.next_if(|r| r.end <= i).is_some() {
            may_join = false;
        }
        let raster = ranges.peek().is_some_and(|r| r.contains(&i));
        let stroke = &program.strokes[i];
        if let GalvoStrokeKind::Mark { params_index } = stroke.kind {
            if program.params[params_index].power_percent == 0. {
                may_join = false;
                continue;
            }
            if raster && omit[params_index] {
                highlights = true;
                may_join = false;
                continue;
            }
        }
        let mut first = None;
        let mut distinct = false;
        for (pt, _) in stroke.samples(&[]) {
            let unit = field_destination(pt, center, settings)?.0;
            if first.is_some_and(|u| u != unit) {
                distinct = true;
                break;
            }
            first = Some(unit);
        }
        if !distinct {
            may_join = false;
            continue;
        }
        if raster && may_join {
            let (prev, next) = program.strokes.split_at_mut(i);
            if join_spans(&mut prev[kept - 1], &next[0]) {
                continue;
            }
        }
        may_join = raster;
        program.strokes.swap(i, kept);
        if i < program.smooth_points.len() {
            program.smooth_points.swap(i, kept);
        } else if let Some(flags) = program.smooth_points.get_mut(kept) {
            flags.clear();
        }
        kept += 1;
    }
    program.strokes.truncate(kept);
    program.smooth_points.truncate(kept);
    program.pass_markers.retain(|m| m.first_stroke < kept);
    if highlights {
        warnings.push(PlanWarning {
            message: HIGHLIGHT_NOTICE.into(),
        });
    }
    Ok(())
}

/// Normalize after grayscale and object scaling, before deriving *any* power
/// curves or list settings. Never round an out-of-range request into range.
pub(super) fn prepare_power(
    program: &mut beambench_planner::GalvoProgram,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    machine_limit: f64,
    warnings: &mut Vec<PlanWarning>,
) -> ServiceResult<()> {
    let mut changed = false;
    for p in &mut program.params {
        if !machine_limit.is_finite() || p.power_percent > machine_limit {
            return Err(ServiceError::invalid_input(format!(
                "The requested {}% power exceeds the machine profile limit of {}%.",
                p.power_percent, machine_limit
            )));
        }
        let source = &settings.sources[p.source_index];
        if source.kind == GalvoSourceKind::Fiber {
            // Source limits were already checked by the galvo planner.
            let effective = fiber_percent(p.power_percent, machine_limit, source.max_power_percent);
            changed |= effective != p.power_percent;
            p.power_percent = effective;
        }
    }
    if changed {
        // A grayscale palette has at most 255 entries per raster. Match on
        // all pen settings so identical percentages on different pens stay distinct.
        let mut canonical = Vec::new();
        let remap: Vec<_> = program
            .params
            .drain(..)
            .map(|p| {
                if let Some(existing) = canonical.iter().position(|v| *v == p) {
                    existing
                } else {
                    canonical.push(p);
                    canonical.len() - 1
                }
            })
            .collect();
        program.params = canonical;
        for stroke in &mut program.strokes {
            if let GalvoStrokeKind::Mark { params_index } = &mut stroke.kind {
                *params_index = remap[*params_index];
            }
        }
        warnings.push(PlanWarning {
            message: POWER_NOTICE.into(),
        });
    }
    Ok(())
}

#[test]
fn only_adjacent_equal_raster_shades_merge_and_omissions_preserve_indices() {
    use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
    use beambench_planner::{GalvoPassMarker, GalvoProgram, GalvoStroke, GalvoWait};
    let settings = GalvoProfileSettings {
        sources: vec![
            GalvoSource::default(),
            GalvoSource {
                kind: GalvoSourceKind::Diode,
                pwm_duty_map_percent: Some(std::array::from_fn(|i| (10 * i) as f64)),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut program = GalvoProgram::default();
    for (i, (source_index, power_percent, start, end, drop)) in [
        (0, 20.1, 5., 6., 0.),
        (0, 20.2, 6., 7., 0.),
        (0, 0.1, 7., 8., 1.),
        (1, 100. / 255., 8., 9., 1.),
        (0, 20.1, 9., 9., 1.),
        (0, 20.2, 9., 10., 0.03),
        (1, 100. / 255., 10., 11., 0.03),
    ]
    .into_iter()
    .enumerate()
    {
        program.params.push(GalvoMarkParams {
            source_index,
            power_percent,
            speed_mm_min: 60000.,
            frequency_khz: 200.,
            pulse_width_ns: None,
            timing: Default::default(),
        });
        program.strokes.push(GalvoStroke {
            motion: None,
            kind: GalvoStrokeKind::Mark { params_index: i },
            z_offset_mm: 0.,
            focus_drop_mm: drop,
            points: vec![Point2D::new(start, 5.), Point2D::new(end, 5.)],
        });
        program.smooth_points.push(vec![i == 5, false]);
    }
    program.grayscale_ranges.push(0..6);
    program.waits.push(GalvoWait {
        before_stroke: 2,
        seconds: 2.,
    });
    program.pass_markers.push(GalvoPassMarker {
        first_stroke: 3,
        pass: 1,
        total: 1,
        round: None,
    });
    let mut warnings = vec![];
    prepare_power(&mut program, &settings, 100., &mut warnings).unwrap();
    compact_strokes(
        &mut program,
        &settings,
        Point2D::new(20., 20.),
        &mut warnings,
    )
    .unwrap();
    assert_eq!(program.strokes.len(), 3);
    assert_eq!(program.strokes[0].points[1].x, 7.);
    assert_eq!(program.strokes[1].points[0].x, 9.);
    assert_eq!(program.strokes[0].kind, program.strokes[1].kind);
    assert!(program.is_smooth(1, 0));
    assert_eq!(program.wait_before(1), 2.);
    assert_eq!(program.pass_markers[0].first_stroke, 1);
    assert_eq!(
        lift_positions(program.strokes.iter().map(|s| s.focus_drop_mm), Some(6400.)),
        [0, 0, 0]
    );
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.message == HIGHLIGHT_NOTICE)
            .count(),
        1
    );
}

#[test]
fn fiber_power_respects_limits_and_leaves_diode_precision_unchanged() {
    use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
    let settings = GalvoProfileSettings {
        sources: vec![
            GalvoSource::default(),
            GalvoSource {
                kind: GalvoSourceKind::Diode,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut program = beambench_planner::GalvoProgram::default();
    for (source_index, power_percent) in [(0, 24.90196), (0, 0.3), (0, 50.7), (1, 50.01)] {
        program.params.push(GalvoMarkParams {
            source_index,
            power_percent,
            speed_mm_min: 60000.,
            frequency_khz: 30.,
            pulse_width_ns: None,
            timing: Default::default(),
        });
    }
    let mut warnings = Vec::new();
    prepare_power(&mut program, &settings, 50.8, &mut warnings).unwrap();
    assert_eq!(
        program
            .params
            .iter()
            .map(|p| p.power_percent)
            .collect::<Vec<_>>(),
        [25., 0., 50., 50.01]
    );
    assert_eq!(warnings.len(), 1);
    program.params[0].power_percent = 50.1;
    assert!(prepare_power(&mut program, &settings, 50., &mut warnings).is_err());
}

pub(super) fn paths_from_plan(
    plan: &beambench_planner::ExecutionPlan,
    project: &Project,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    grids: &SourceGrids,
    machine_limit: f64,
    lift_pulses_per_mm: Option<f64>,
    mode: PathMode,
) -> ServiceResult<ArtworkPaths> {
    let width = project.workspace.bed_width_mm;
    let height = project.workspace.bed_height_mm;
    let project_center = Point2D::new(width / 2., height / 2.);
    if ![width, height].iter().all(|n| n.is_finite() && *n > 0.) {
        return Err(ServiceError::invalid_input(
            "The project field must have positive finite dimensions.",
        ));
    }
    let material_height_mm = project.material_height_mm;
    if material_height_mm.is_some_and(|height| !height.is_finite()) {
        return Err(ServiceError::invalid_input(
            "The project material height must be finite.",
        ));
    }
    let program = lower_galvo_artwork(plan, project, settings, true, CylinderCentre::Workspace)?;
    paths_from_program(
        program,
        &plan.warnings,
        project,
        settings,
        grids,
        project_center,
        machine_limit,
        lift_pulses_per_mm,
        mode,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paths_from_program(
    mut program: beambench_planner::GalvoProgram,
    plan_warnings: &[PlanWarning],
    project: &Project,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    grids: &SourceGrids,
    project_center: Point2D,
    machine_limit: f64,
    lift_pulses_per_mm: Option<f64>,
    mode: PathMode,
) -> ServiceResult<ArtworkPaths> {
    let material_height_mm = project.material_height_mm;
    if material_height_mm.is_some_and(|height| !height.is_finite()) {
        return Err(ServiceError::invalid_input(
            "The project material height must be finite.",
        ));
    }
    // Only a laser whose lift follows the focus step has to refuse one.
    if let (Some(_), Some(problem)) = (lift_pulses_per_mm, &program.focus_step_problem) {
        return Err(ServiceError::invalid_input(problem.clone()));
    }
    let mut warnings = plan_warnings.to_vec();
    prepare_power(&mut program, settings, machine_limit, &mut warnings)?;
    compact_strokes(&mut program, settings, project_center, &mut warnings)?;
    if let Some(step) = project.g3_focus_test_step_mm {
        use beambench_core::quality_test::G3FocusTest;
        // Every row must survive lowering intact, in order, with the same
        // source and two distinct pens. Never move for a partial row.
        let count = G3FocusTest::strokes_per_row();
        let stripes = G3FocusTest::stripe_count();
        if program.strokes.len() != G3FocusTest::ROWS * count
            || ![0.1, 0.2, 0.5].contains(&step)
            || !lift_pulses_per_mm.is_some_and(|pitch| {
                (pitch.abs() * step).floor()
                    >= f64::from(beambench_galvo::bsl::native::SMALLEST_LIFT_MOVE)
            })
        {
            return Err(ServiceError::invalid_input(
                "The G3 needs seven complete focus rows. Check the step and both marking powers.",
            ));
        }
        let pen = |kind| match kind {
            GalvoStrokeKind::Mark { params_index } => Some(&program.params[params_index]),
            GalvoStrokeKind::Trace | GalvoStrokeKind::Dots { .. } => None,
        };
        let bars = pen(program.strokes[0].kind);
        let square = pen(program.strokes[stripes].kind);
        if !matches!((bars, square), (Some(a), Some(b)) if a.source_index == b.source_index
            && a.power_percent > b.power_percent && b.power_percent > 0.)
        {
            return Err(ServiceError::invalid_input(
                "The G3 focus test needs two powers on one source.",
            ));
        }
        for (i, stroke) in program.strokes.iter_mut().enumerate() {
            let expected = if i % count < stripes { bars } else { square };
            if stroke.z_offset_mm != G3FocusTest::offset(i / count, step)
                || pen(stroke.kind) != expected
            {
                return Err(ServiceError::invalid_input(
                    "The G3 focus test rows changed order or settings.",
                ));
            }
            stroke.focus_drop_mm = -stroke.z_offset_mm;
            stroke.z_offset_mm = 0.;
        }
    }
    let mut groups = Vec::new();
    let shared_settings = std::sync::Arc::new(settings.clone());
    let mut contours = std::collections::HashMap::new();
    let mut pieces = 0u64;
    let mut total_calls = 0usize;
    let limit = GalvoCompileConfig::default().max_commands;
    // A pass whose first stroke is too short to send starts at the next one.
    let mut markers = program.pass_markers.iter().peekable();
    let mut pass = None;
    // A wait whose stroke is not sent is kept for the next stroke that is.
    let mut wait_s = 0.0;
    let mut waits = program.waits.iter().peekable();
    let mut stroke_index = 0;
    // Lowering resolves and validates every params index and source reference.
    let source_index = |kind: GalvoStrokeKind| match kind {
        GalvoStrokeKind::Mark { params_index } => Some(program.params[params_index].source_index),
        GalvoStrokeKind::Trace | GalvoStrokeKind::Dots { .. } => None,
    };
    let lifts = lift_positions(
        program.strokes.iter().map(|stroke| stroke.focus_drop_mm),
        lift_pulses_per_mm,
    );
    let lifted: Vec<_> = program.strokes.iter().zip(lifts).collect();
    for lifted_strokes in lifted.chunk_by(|(a, a_lift), (b, b_lift)| {
        source_index(a.kind) == source_index(b.kind)
            && a.z_offset_mm == b.z_offset_mm
            && a_lift == b_lift
    }) {
        let lift_pulses = lifted_strokes[0].1;
        let strokes = lifted_strokes.iter().map(|(stroke, _)| *stroke);
        let first = lifted_strokes[0].0;
        let index = source_index(first.kind).ok_or_else(|| ServiceError::invalid_input(
            "The artwork rehearsal expects marking geometry. Use the frame rehearsal for a pointer trace."))?;
        let source = &settings.sources[index];
        let z_offset_mm = first.z_offset_mm;
        let grid = if mode == PathMode::Virtual {
            None
        } else {
            Some(source_grid(grids, source.kind, &source.id)?)
        };
        let mut points = Vec::new();
        let mut spans = Vec::new();
        let mut smooth = Vec::new();
        for stroke in strokes {
            while let Some(wait) = waits.next_if(|wait| wait.before_stroke <= stroke_index) {
                wait_s += wait.seconds;
            }
            while let Some(marker) = markers.next_if(|marker| marker.first_stroke <= stroke_index) {
                pass = Some(beambench_common::DepthPassProgress {
                    pass: marker.pass,
                    total: marker.total,
                    round: marker.round,
                });
            }
            let index = stroke_index;
            stroke_index += 1;
            let GalvoStrokeKind::Mark { params_index } = stroke.kind else {
                return Err(ServiceError::invalid_input(
                    "A pointer trace cannot be prepared as marking artwork.",
                ));
            };
            let start = points.len();
            let mut previous = None;
            let mut motion = None;
            if let Some(m) = stroke
                .motion
                .as_ref()
                .filter(|_| mode != PathMode::Explicit)
            {
                use std::collections::hash_map::Entry;
                let speed = program.params[params_index].speed_mm_min / 60.;
                let path = match contours.entry((m.identity(), speed.to_bits())) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(std::sync::Arc::new(
                        beambench_galvo::bsl::mark_list::MarkPath::new(
                            *m.clone(),
                            shared_settings.clone(),
                            project_center,
                            speed,
                        )
                        .map_err(ServiceError::invalid_input)?,
                    )),
                };
                if grid.is_some_and(|g| !path.fits_work_area(g.work_area_mm())) {
                    return Err(ServiceError::invalid_input(
                        "The mirror path extends beyond the calibrated work area.",
                    ));
                }
                pieces = pieces.saturating_add(path.pieces());
                if pieces > beambench_planner::wobble::MAX_SCHEDULED_SAMPLES as u64 {
                    return Err(ServiceError::invalid_input(
                        "Too many controller moves for one job.",
                    ));
                }
                // Keep distinct reference points for MirrorList field and
                // calibration checks. Only the compact path drives marking.
                points.extend(path.anchors());
                smooth.extend([false; 3]);
                motion = Some(path.clone());
            } else {
                let flags = program
                    .smooth_points
                    .get(index)
                    .map_or(&[][..], Vec::as_slice);
                for (p, pass_through) in stroke.samples(flags) {
                    let (unit, destination) = field_destination(p, project_center, settings)?;
                    if previous == Some(unit) {
                        // A real corner wins when it shares a field unit with a smooth point.
                        *smooth.last_mut().expect("previous point") &= pass_through;
                    } else {
                        // Disable output, open, speed, return to center, close.
                        if total_calls + points.len() + 6 > limit {
                            return Err(ServiceError::invalid_input(
                                "The artwork exceeds the galvo command limit.",
                            ));
                        }
                        points.push(destination);
                        smooth.push(pass_through);
                        previous = Some(unit);
                    }
                }
            }
            let count = points.len() - start;
            if count < 2 {
                points.truncate(start);
                smooth.truncate(start);
            } else {
                spans.push(StrokeSpan {
                    motion,
                    count,
                    params_index,
                    pass: pass.take(),
                    wait_before_s: std::mem::take(&mut wait_s),
                });
            }
        }
        if points.is_empty() {
            continue;
        }
        points.push(Point2D::zero());
        let list = MirrorList::new(
            settings.field_width_mm,
            settings.field_height_mm,
            600.,
            points,
        )
        .map_err(ServiceError::invalid_input)?;
        let calibration = grid
            .map(|grid| grid.for_list(&list))
            .transpose()
            .map_err(ServiceError::invalid_input)?;
        total_calls += list.destinations().len() + 4;
        groups.push(SourcePaths {
            wait_after_s: 0.0,
            lift_pulses,
            source_id: source.id.clone(),
            focus: (z_offset_mm != 0.0 || material_height_mm.is_some()).then_some(
                BslFocusSetting {
                    z_offset_mm,
                    material_height_mm,
                },
            ),
            source_kind: source.kind,
            strokes: spans,
            smooth,
            calibration,
            list,
        });
    }
    // What is still owed once every stroke is placed ends the job.
    wait_s += waits.map(|wait| wait.seconds).sum::<f64>();
    if let Some(last) = groups.last_mut() {
        last.wait_after_s = wait_s;
    }
    if groups.iter().any(|g| g.focus.is_some()) {
        // In a multi-height job, a return to zero is an explicit focus requirement.
        for group in &mut groups {
            group.focus.get_or_insert_with(BslFocusSetting::default);
        }
        warnings.push(PlanWarning { message:
            "The plan records the requested focus for each group. Automatic Z movement is unavailable in Beam Bench.".into()
        });
    }
    Ok(ArtworkPaths {
        groups,
        params: program.params,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::galvo::GalvoProfileSettings;

    #[test]
    fn the_lens_settings_saved_on_the_profile_are_used_unless_a_file_is_named() {
        let saved = MachineProfile {
            galvo: Some(GalvoProfileSettings {
                g3_area_profile: Some("/data/g3/one/area.json".to_owned()),
                ..GalvoProfileSettings::default()
            }),
            ..MachineProfile::default()
        };
        assert_eq!(
            artwork_area(None, &saved).unwrap(),
            PathBuf::from("/data/g3/one/area.json")
        );
        assert_eq!(
            artwork_area(Some(PathBuf::from("/named.json")), &saved).unwrap(),
            PathBuf::from("/named.json")
        );
        assert_eq!(saved_area(MachineProfile::default().galvo.as_ref()), None);
    }
}
