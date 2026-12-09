//! Rehearse planned artwork in drawing order using only mirror jumps. Each
//! contiguous group with the same source and focus gets its own list and ends at field center.
use super::{lower_galvo_artwork, offline_galvo_plan};
use crate::error::{ServiceError, ServiceResult};
use crate::ops::bsl_calibration::{SourceGrids, read_source_grids};
use beambench_common::geometry::Point2D;
use beambench_core::{MachineProfile, Project, galvo::GalvoSourceKind};
use beambench_galvo::{
    GalvoCompileConfig,
    bsl::{
        calibration::{CorrectionSetup, GridCorrection},
        mirror::{MIRROR_SLOT, MirrorCall, MirrorList},
        sdk::stage_mirror_list_interruptible_at,
    },
    field_point,
};
use beambench_planner::{GalvoMarkParams, GalvoStrokeKind, PlanWarning};
use serde::{Deserialize, Serialize};
use std::num::NonZeroUsize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct BslArtworkRehearsal {
    pub groups: Vec<ArtworkGroup>,
    pub warnings: Vec<PlanWarning>,
}

impl BslArtworkRehearsal {
    /// The desktop only needs a summary. Large jobs keep their points out of IPC.
    pub fn into_summary(self) -> BslArtworkSummary {
        let groups = self
            .groups
            .into_iter()
            .map(|g| ArtworkGroupSummary {
                source_id: g.source_id,
                focus: g.focus,
                strokes: g.stroke_point_counts.len(),
                segments: g.stroke_point_counts.iter().map(|n| n - 1).sum(),
                estimated_pwm_high_us: None,
                source_output: None,
            })
            .collect();
        BslArtworkSummary {
            groups,
            warnings: self.warnings,
        }
    }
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

/// The lens settings file of the active G3 profile, when one is known.
pub fn active_bsl_area(ctx: &crate::ServiceContext) -> ServiceResult<Option<PathBuf>> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    Ok(saved_area(profile.galvo.as_ref())
        .or_else(|| std::env::var_os("BEAMBENCH_BSL_AREA_PROFILE").map(PathBuf::from)))
}

pub(super) fn active_artwork_profile(ctx: &crate::ServiceContext) -> ServiceResult<MachineProfile> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    if profile.galvo.is_some() {
        Ok(profile)
    } else {
        artwork_profile(None)
    }
}

/// This G3's lens settings file: the one named by the caller, else the one G3
/// setup saved on the profile, else the development environment variable.
pub(super) fn artwork_area(
    area_path: Option<PathBuf>,
    profile: &MachineProfile,
) -> ServiceResult<PathBuf> {
    area_path
        .or_else(|| saved_area(profile.galvo.as_ref()))
        .or_else(|| std::env::var_os("BEAMBENCH_BSL_AREA_PROFILE").map(PathBuf::from))
        .ok_or_else(|| {
            ServiceError::invalid_input(
                "Choose this G3's local Area profile for the artwork rehearsal.",
            )
        })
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
    let grids = read_source_grids(&artwork_area(area_path, profile)?)?;
    let artwork = plan_paths(project, profile, &grids)?;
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
            calibration: g.calibration,
            sdk_calls,
        });
    }
    Ok(BslArtworkRehearsal {
        groups,
        warnings: artwork.warnings,
    })
}

#[derive(Debug, Serialize)]
pub struct StagedBslArtwork {
    pub group: NonZeroUsize,
    pub source_id: String,
    pub source_kind: GalvoSourceKind,
    /// Requested focus for this group. Staging only writes XY mirror coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<BslFocusSetting>,
    pub strokes: usize,
    pub segments: usize,
    pub mirror_moves: usize,
    pub calibration: CorrectionSetup,
    pub slot: u32,
    pub last_write_position: u32,
    pub warnings: Vec<PlanWarning>,
}

/// Stage one group of the jump-only rehearsal using timed, collinear travel.
/// The optical source and all marking parameters are outside this transport.
pub fn stage_bsl_artwork_for_profile(
    project: Project,
    profile: &MachineProfile,
    area_path: Option<PathBuf>,
    group: NonZeroUsize,
) -> ServiceResult<StagedBslArtwork> {
    stage_bsl_artwork_interruptible(project, profile, area_path, group, &|| false)
}

pub fn stage_bsl_artwork_interruptible(
    project: Project,
    profile: &MachineProfile,
    area_path: Option<PathBuf>,
    group: NonZeroUsize,
    cancelled: &dyn Fn() -> bool,
) -> ServiceResult<StagedBslArtwork> {
    stage_group(project, profile, area_path, group, |_, _, list, grid| {
        stage_mirror_list_interruptible_at(None, list, Some(grid), cancelled)
            .map_err(ServiceError::machine)
    })
}

/// Stage against the same profile used for rehearsal and the currently connected G3 port.
pub fn stage_active_bsl_artwork(
    ctx: &crate::ServiceContext,
    project: Project,
    group: NonZeroUsize,
    source_id: &str,
    expected_focus: Option<BslFocusSetting>,
    stop_generation: u64,
) -> ServiceResult<StagedBslArtwork> {
    let profile = active_artwork_profile(ctx)?;
    stage_group(
        project,
        &profile,
        None,
        group,
        |source, focus, list, grid| {
            if source != source_id || focus != expected_focus {
                return Err(ServiceError::invalid_state(
                    "The artwork group changed. Simulate the artwork again.",
                ));
            }
            crate::bsl_runtime::stage_mirrors(ctx, stop_generation, list, Some(grid), false)
        },
    )
}

fn stage_group(
    project: Project,
    profile: &MachineProfile,
    area_path: Option<PathBuf>,
    group: NonZeroUsize,
    stage: impl FnOnce(
        &str,
        Option<BslFocusSetting>,
        &MirrorList,
        &GridCorrection,
    ) -> ServiceResult<u32>,
) -> ServiceResult<StagedBslArtwork> {
    let grids = read_source_grids(&artwork_area(area_path, profile)?)?;
    let artwork = plan_paths(project, profile, &grids)?;
    let count = artwork.groups.len();
    let g = artwork
        .groups
        .into_iter()
        .nth(group.get() - 1)
        .ok_or_else(|| {
            ServiceError::invalid_input(format!(
                "Artwork group {group} is unavailable. The rehearsal contains {count} groups."
            ))
        })?;
    let grid = source_grid(&grids, g.source_kind, &g.source_id)?;
    let list = g
        .list
        .with_timed_travel()
        .map_err(ServiceError::invalid_input)?;
    let last_write_position = stage(&g.source_id, g.focus, &list, grid)?;
    Ok(StagedBslArtwork {
        group,
        source_id: g.source_id,
        source_kind: g.source_kind,
        focus: g.focus,
        strokes: g.strokes.len(),
        segments: g.strokes.iter().map(|s| s.count - 1).sum(),
        mirror_moves: list.destinations().len(),
        calibration: g.calibration,
        slot: MIRROR_SLOT,
        last_write_position,
        warnings: artwork.warnings,
    })
}

pub(super) fn source_grid<'a>(
    grids: &'a SourceGrids,
    kind: GalvoSourceKind,
    id: &str,
) -> ServiceResult<&'a GridCorrection> {
    match kind {
        GalvoSourceKind::Fiber => Ok(&grids.red),
        GalvoSourceKind::Diode => Ok(&grids.blue),
        _ => Err(ServiceError::invalid_input(format!(
            "Source {id} has no matching G3 Area profile."
        ))),
    }
}

pub(super) struct StrokeSpan {
    pub count: usize,
    pub params_index: usize,
}

pub(super) struct SourcePaths {
    pub source_id: String,
    pub focus: Option<BslFocusSetting>,
    pub source_kind: GalvoSourceKind,
    pub strokes: Vec<StrokeSpan>,
    pub list: MirrorList,
    pub calibration: CorrectionSetup,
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
    let centered = Point2D::new(p.x - project_center.x, p.y - project_center.y);
    if centered.x.abs() > project_center.x || centered.y.abs() > project_center.y {
        return Err(ServiceError::invalid_input(
            "A destination is outside the project field.",
        ));
    }
    let on_field = Point2D::new(
        centered.x + settings.field_width_mm / 2.,
        centered.y + settings.field_height_mm / 2.,
    );
    let unit =
        field_point(on_field, settings).map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    Ok((
        unit,
        beambench_galvo::compiler::oriented_centered_mm(centered, settings),
    ))
}

pub(super) fn plan_paths(
    mut project: Project,
    profile: &MachineProfile,
    grids: &SourceGrids,
) -> ServiceResult<ArtworkPaths> {
    let (settings, plan) = offline_galvo_plan(&mut project, profile)?;
    paths_from_plan(&plan, &project, settings, grids)
}

pub(super) fn paths_from_plan(
    plan: &beambench_planner::ExecutionPlan,
    project: &Project,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    grids: &SourceGrids,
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
    let program = lower_galvo_artwork(plan, project, settings, true)?;
    let mut warnings = plan.warnings.clone();
    let mut groups = Vec::new();
    let mut total_calls = 0usize;
    let limit = GalvoCompileConfig::default().max_commands;
    // Lowering resolves and validates every params index and source reference.
    let source_index = |kind: GalvoStrokeKind| match kind {
        GalvoStrokeKind::Mark { params_index } => Some(program.params[params_index].source_index),
        GalvoStrokeKind::Trace => None,
    };
    for strokes in program.strokes.chunk_by(|a, b| {
        source_index(a.kind) == source_index(b.kind) && a.z_offset_mm == b.z_offset_mm
    }) {
        let index = source_index(strokes[0].kind).ok_or_else(|| ServiceError::invalid_input(
            "The artwork rehearsal expects marking geometry. Use the frame rehearsal for a pointer trace."))?;
        let source = &settings.sources[index];
        let z_offset_mm = strokes[0].z_offset_mm;
        let grid = source_grid(grids, source.kind, &source.id)?;
        let mut points = Vec::new();
        let mut spans = Vec::new();
        for stroke in strokes {
            let GalvoStrokeKind::Mark { params_index } = stroke.kind else {
                return Err(ServiceError::invalid_input(
                    "A pointer trace cannot be prepared as marking artwork.",
                ));
            };
            let start = points.len();
            let mut previous = None;
            for p in &stroke.points {
                let (unit, destination) = field_destination(*p, project_center, settings)?;
                if previous != Some(unit) {
                    // Disable output, open, speed, return to center, close.
                    if total_calls + points.len() + 6 > limit {
                        return Err(ServiceError::invalid_input(
                            "The artwork exceeds the galvo command limit.",
                        ));
                    }
                    points.push(destination);
                    previous = Some(unit);
                }
            }
            let count = points.len() - start;
            if count < 2 {
                points.truncate(start);
            } else {
                spans.push(StrokeSpan {
                    count,
                    params_index,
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
        let calibration = grid.for_list(&list).map_err(ServiceError::invalid_input)?;
        total_calls += list.destinations().len() + 4;
        groups.push(SourcePaths {
            source_id: source.id.clone(),
            focus: (z_offset_mm != 0.0 || material_height_mm.is_some()).then_some(
                BslFocusSetting {
                    z_offset_mm,
                    material_height_mm,
                },
            ),
            source_kind: source.kind,
            strokes: spans,
            calibration,
            list,
        });
    }
    if groups.iter().any(|g| g.focus.is_some()) {
        // In a multi-height job, a return to zero is an explicit focus requirement.
        for group in &mut groups {
            group.focus.get_or_insert_with(BslFocusSetting::default);
        }
        warnings.push(PlanWarning { message:
            "The G3 plan records the requested focus for each group. Automatic Z movement is unavailable in Beam Bench.".into()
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
