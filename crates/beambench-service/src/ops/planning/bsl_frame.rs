//! Plan and rehearse a project's mirror-only outline. Live staging is explicit.
use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::{Project, galvo::GalvoProfileSettings};
use beambench_galvo::bsl::calibration::{CorrectionSetup, GridCorrection};
use beambench_galvo::bsl::mirror::{MIRROR_SLOT, MirrorCall, MirrorList};
use beambench_galvo::{GalvoCommand, GalvoCommandList, VirtualGalvoBoard, field_point};
use beambench_planner::{
    PlanSegment, apply_workspace_origin_transform, build_frame_plan, calculate_job_origin_bounds,
};
use serde::Serialize;
use std::path::Path;

use crate::error::{ServiceError, ServiceResult};
use crate::ops::bsl_calibration::{SourceGrids, read_source_grids};
use crate::ops::{machine, project};

#[derive(Debug, Serialize)]
pub struct BslFrameRehearsal {
    pub width_mm: f64,
    pub height_mm: f64,
    /// Outline midpoint relative to the scanner field center, before factory correction.
    pub outline_center_mm: Point2D,
    pub speed_mm_min: f64,
    /// Original outline vertices and park position, relative to field center.
    pub jumps_from_center_mm: Vec<Point2D>,
    /// Number of absolute jumps that the SDK receives, including intermediate points.
    pub mirror_move_count: usize,
    /// Ordered instructions the mirror-only LCS2 adapter would receive.
    pub sdk_calls: Vec<MirrorCall>,
    /// Source settings checked against this frame, when the local machine has a profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration: Option<FrameCalibration>,
}

#[derive(Debug, Serialize)]
pub struct FrameCalibration {
    /// Left out on a laser without that source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub red: Option<CorrectionSetup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blue: Option<CorrectionSetup>,
}

/// Project coordinates are centered in the workspace, then oriented within the
/// machine field. The factory correction is applied separately by the SDK.
#[derive(Default)]
pub struct BslFramePlanner {
    galvo: Option<GalvoProfileSettings>,
}

impl BslFramePlanner {
    pub fn from_profile(profile: Option<beambench_core::MachineProfile>) -> ServiceResult<Self> {
        let Some(profile) = profile else {
            return Ok(Self::default());
        };
        if profile.rotary_enabled {
            return Err(ServiceError::invalid_input(
                "The G3 frame supports flat jobs only.",
            ));
        }
        let galvo = profile.galvo.ok_or_else(|| {
            ServiceError::invalid_input("The supplied machine profile has no galvo settings")
        })?;
        Ok(Self { galvo: Some(galvo) })
    }

    pub fn active(ctx: &crate::ServiceContext) -> ServiceResult<Self> {
        let active = machine::active_profile(ctx)?;
        if active.galvo.is_some() {
            Self::from_profile(Some(active))
        } else if std::env::var_os("BEAMBENCH_BSL_ARTWORK_PROFILE").is_some() {
            Self::from_profile(Some(super::bsl_artwork::artwork_profile(None)?))
        } else {
            Ok(Self::default())
        }
    }

    pub fn rehearse(&self, project: Project) -> ServiceResult<BslFrameRehearsal> {
        let area = super::bsl_artwork::saved_area(self.galvo.as_ref())
            .or_else(|| std::env::var_os("BEAMBENCH_BSL_AREA_PROFILE").map(Into::into));
        let grids = area.as_deref().map(read_source_grids).transpose()?;
        prepare_frame(project, grids.as_ref(), self.galvo.as_ref()).map(|(frame, _)| frame)
    }

    pub fn stage(
        &self,
        project: Project,
        area_profile: &Path,
        source: Option<&str>,
    ) -> ServiceResult<StagedBslFrame> {
        self.stage_interruptible(project, area_profile, source, &|| false)
    }

    pub fn stage_interruptible(
        &self,
        project: Project,
        area_profile: &Path,
        source: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> ServiceResult<StagedBslFrame> {
        self.stage_with(project, area_profile, source, |list, grid| {
            beambench_galvo::bsl::sdk::stage_mirror_list_interruptible_at(
                None, list, grid, cancelled,
            )
            .map_err(ServiceError::machine)
        })
    }

    fn stage_with(
        &self,
        project: Project,
        area_profile: &Path,
        source: Option<&str>,
        write: impl FnOnce(&MirrorList, Option<&GridCorrection>) -> ServiceResult<u32>,
    ) -> ServiceResult<StagedBslFrame> {
        let grids = read_source_grids(area_profile)?;
        let correction = source.map(|s| grids.select(s)).transpose()?;
        let (frame, list) = prepare_frame(project, Some(&grids), self.galvo.as_ref())?;
        let last_write_position = write(&list, correction)?;
        Ok(StagedBslFrame {
            slot: MIRROR_SLOT,
            last_write_position,
            applied_area_source: source.map(str::to_owned),
            frame,
        })
    }

    pub fn run_once(
        &self,
        project: Project,
        area_profile: &Path,
        source: &str,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> ServiceResult<beambench_galvo::bsl::sdk::MirrorRunResult> {
        let grids = read_source_grids(area_profile)?;
        let correction = grids.select(source)?;
        let (_, list) = prepare_frame(project, Some(&grids), self.galvo.as_ref())?;
        beambench_galvo::bsl::sdk::run_mirror_list_once(&list, correction, cancelled)
            .map_err(ServiceError::invalid_state)
    }
}

pub fn rehearse_bsl_frame(project: Project) -> ServiceResult<BslFrameRehearsal> {
    BslFramePlanner::default().rehearse(project)
}

#[derive(Debug, Serialize)]
pub struct StagedBslFrame {
    pub slot: u32,
    pub last_write_position: u32,
    /// Only set if the SDK accepted this source's correction file and scanner settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_area_source: Option<String>,
    pub frame: BslFrameRehearsal,
}

/// Check the saved field bounds, then stage the same rehearsed path in a volatile slot.
/// No scanner configuration, table selection or execution is requested.
pub fn stage_bsl_frame(project: Project, area_profile: &Path) -> ServiceResult<StagedBslFrame> {
    stage_bsl_frame_with_source(project, area_profile, None)
}

pub fn stage_bsl_frame_with_source(
    project: Project,
    area_profile: &Path,
    source: Option<&str>,
) -> ServiceResult<StagedBslFrame> {
    BslFramePlanner::default().stage(project, area_profile, source)
}

pub fn stage_active_bsl_frame(
    ctx: &crate::ServiceContext,
    project: Project,
    area_profile: &Path,
    source: Option<&str>,
    stop_generation: u64,
) -> ServiceResult<StagedBslFrame> {
    BslFramePlanner::active(ctx)?.stage_with(project, area_profile, source, |list, grid| {
        crate::bsl_runtime::stage_mirrors(ctx, stop_generation, list, grid, true)
    })
}

/// Frame the active project's outer bounds with the G3 guide used by factory Preview.
pub fn preview_g3_frame(
    ctx: &crate::ServiceContext,
    project_id: uuid::Uuid,
    generation: u64,
) -> ServiceResult<()> {
    let project = project::require_project(ctx)?;
    if project.metadata.project_id.as_uuid() != &project_id {
        return Err(ServiceError::invalid_state(
            "The open project changed before framing.",
        ));
    }
    let profile = machine::active_profile(ctx)?;
    if profile.firmware_type != "bsl" || profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Select a flat G3 profile for framing.",
        ));
    }
    let settings = profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Missing G3 scanner settings."))?;
    let area = super::bsl_artwork::artwork_area(None, &profile)?;
    let grids = read_source_grids(&area)?;
    let (frame, _) = prepare_frame(project, Some(&grids), Some(settings))?;
    let (_, outline) = frame
        .jumps_from_center_mm
        .split_last()
        .ok_or_else(|| ServiceError::invalid_input("Empty G3 frame."))?;
    let batch =
        MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, outline)
            .map_err(ServiceError::invalid_input)?;
    crate::bsl_runtime::preview_frame(ctx, generation, &batch, grids.framing()?).inspect_err(
        |error| {
            // Kept for a bug report: where framing stopped on this laser.
            ctx.record_support_diagnostic(
                machine::BSL_LOG,
                "failed",
                serde_json::json!({ "frame": error.message }),
            );
        },
    )
}

/// Where a position on a G3 profile's bed lands in the scanner's field, in
/// millimeters from the field center, the way a job places it.
pub(crate) fn bed_field_point(
    profile: &beambench_core::MachineProfile,
    settings: &GalvoProfileSettings,
    bed: Point2D,
) -> Point2D {
    let mut centered = Point2D::new(
        bed.x - profile.bed_width_mm / 2.,
        bed.y - profile.bed_height_mm / 2.,
    );
    if profile.origin != beambench_core::WorkspaceOrigin::TopLeft {
        centered.y = -centered.y;
    }
    beambench_galvo::compiler::oriented_centered_mm(centered, settings)
}

/// The mirror moves that draw a closed four-sided outline with the
/// positioning light, and this G3's lens tables. The corners are in field
/// millimeters from the field center.
pub(crate) fn outline_preview(
    profile: &beambench_core::MachineProfile,
    settings: &GalvoProfileSettings,
    corners: [Point2D; 4],
) -> ServiceResult<(MirrorList, SourceGrids)> {
    let area = super::bsl_artwork::artwork_area(None, profile)?;
    let grids = read_source_grids(&area)?;
    let mut outline = corners.to_vec();
    outline.push(corners[0]);
    let list =
        MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, &outline)
            .map_err(ServiceError::invalid_input)?;
    Ok((list, grids))
}

/// Execute only a newly rehearsed outline, using the same saved Area data that was validated.
pub fn run_bsl_frame_once(
    project: Project,
    area_profile: &Path,
    source: &str,
    cancelled: &std::sync::atomic::AtomicBool,
) -> ServiceResult<beambench_galvo::bsl::sdk::MirrorRunResult> {
    BslFramePlanner::default().run_once(project, area_profile, source, cancelled)
}

fn prepare_frame(
    mut project: Project,
    grids: Option<&SourceGrids>,
    galvo: Option<&GalvoProfileSettings>,
) -> ServiceResult<(BslFrameRehearsal, MirrorList)> {
    machine::require_absolute_coordinates_for_galvo(&project)?;
    project::refresh_project_text_caches(&mut project);
    let workspace = &project.workspace;
    if ![workspace.bed_width_mm, workspace.bed_height_mm]
        .iter()
        .all(|n| n.is_finite() && *n > 0.)
    {
        return Err(ServiceError::invalid_input(
            "The project field must have positive finite dimensions.",
        ));
    }
    let fallback = GalvoProfileSettings {
        field_width_mm: workspace.bed_width_mm,
        field_height_mm: workspace.bed_height_mm,
        ..Default::default()
    };
    let settings = galvo.unwrap_or(&fallback);
    settings
        .validate()
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    let bounds = calculate_job_origin_bounds(&project).ok_or_else(|| {
        ServiceError::invalid_input("The project has no enabled geometry to frame.")
    })?;
    const FRAME_SPEED_MM_MIN: f64 = 600.0;
    let mut plan = build_frame_plan(&bounds, 0.0, FRAME_SPEED_MM_MIN);
    apply_workspace_origin_transform(
        &mut plan.segments,
        workspace.origin,
        workspace.bed_height_mm,
    );
    let [
        PlanSegment::Travel { .. },
        PlanSegment::Frame {
            path, speed_mm_min, ..
        },
    ] = plan.segments.as_slice()
    else {
        return Err(ServiceError::invalid_state(
            "Unexpected rectangular frame segments.",
        ));
    };
    let center = Point2D::new(workspace.bed_width_mm / 2.0, workspace.bed_height_mm / 2.0);
    let mut jumps_from_center_mm: Vec<_> = path
        .iter()
        .map(|p| super::bsl_artwork::field_destination(*p, center, settings).map(|(_, mm)| mm))
        .collect::<ServiceResult<_>>()?;
    let outline = jumps_from_center_mm
        .iter()
        .map(|&p| Bounds::new(p, p))
        .reduce(|bounds, point| bounds.union(&point))
        .ok_or_else(|| ServiceError::invalid_state("Empty rectangular frame path."))?;
    // The return to field center is a travel move outside the outline on off-center jobs.
    jumps_from_center_mm.push(Point2D::zero());
    let program = MirrorList::new(
        settings.field_width_mm,
        settings.field_height_mm,
        *speed_mm_min,
        jumps_from_center_mm.clone(),
    )
    .and_then(MirrorList::with_timed_frame_segments)
    .map_err(ServiceError::invalid_input)?;
    let calibration = grids
        .map(|grids| -> ServiceResult<_> {
            let setup = |grid: &Option<GridCorrection>, name: &str| {
                grid.as_ref()
                    .map(|grid| grid.for_list(&program))
                    .transpose()
                    .map_err(|e| ServiceError::invalid_input(format!("{name} source: {e}")))
            };
            Ok(FrameCalibration {
                red: setup(&grids.red, "Red")?,
                blue: setup(&grids.blue, "Blue")?,
            })
        })
        .transpose()?;
    // The physical destinations already include the job orientation. Only
    // quantize them for the virtual board; applying the axes again would undo it.
    let scanner_field = GalvoProfileSettings {
        field_width_mm: settings.field_width_mm,
        field_height_mm: settings.field_height_mm,
        ..Default::default()
    };
    let mut list = GalvoCommandList::default();
    let mut sdk_calls = Vec::new();
    program
        .stage(|op| {
            match op {
                MirrorCall::JumpAbsolute { x_mm, y_mm } => {
                    let workspace_point = Point2D::new(
                        x_mm + scanner_field.field_width_mm / 2.,
                        y_mm + scanner_field.field_height_mm / 2.,
                    );
                    let target =
                        field_point(workspace_point, &scanner_field).map_err(|e| e.to_string())?;
                    list.commands.push(GalvoCommand::Jump(target));
                }
                MirrorCall::EndList => list.commands.push(GalvoCommand::End),
                MirrorCall::DisableOutput
                | MirrorCall::BeginList
                | MirrorCall::SetJumpSpeed { .. } => {}
            }
            sdk_calls.push(op);
            Ok(())
        })
        .map_err(ServiceError::invalid_state)?;
    let mut board = VirtualGalvoBoard::new(2);
    board.load(list);
    while !board.state().finished {
        board
            .step()
            .map_err(|e| ServiceError::internal(e.to_string()))?;
        if !board.is_dark() {
            return Err(ServiceError::internal(
                "A simulated output opened during the mirror rehearsal.",
            ));
        }
    }
    if board.state().position != beambench_galvo::FieldPoint::CENTRE
        || board.jumps() != program.destinations().len()
    {
        return Err(ServiceError::internal(
            "The simulated mirror path did not finish at center.",
        ));
    }
    Ok((
        BslFrameRehearsal {
            width_mm: outline.width(),
            height_mm: outline.height(),
            outline_center_mm: outline.min.lerp(&outline.max, 0.5),
            speed_mm_min: *speed_mm_min,
            jumps_from_center_mm,
            mirror_move_count: board.jumps(),
            sdk_calls,
            calibration,
        },
        program,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::{MachineProfile, WorkspaceOrigin};

    #[test]
    fn a_bed_position_lands_in_the_field_where_a_job_puts_it() {
        for (origin, swap_xy, flip_x, flip_y) in [
            (WorkspaceOrigin::BottomLeft, false, false, false),
            (WorkspaceOrigin::TopLeft, false, false, false),
            (WorkspaceOrigin::BottomLeft, true, false, true),
            (WorkspaceOrigin::TopLeft, false, true, false),
        ] {
            let settings = GalvoProfileSettings {
                field_width_mm: 170.,
                field_height_mm: 170.,
                swap_xy,
                flip_x,
                flip_y,
                ..Default::default()
            };
            let profile = MachineProfile {
                bed_width_mm: 170.,
                bed_height_mm: 170.,
                origin,
                ..MachineProfile::default()
            };
            for bed in [Point2D::new(30., 50.), Point2D::new(160., 5.)] {
                // What a job does with the same point of a drawing on that bed.
                let mut segments = [PlanSegment::Travel {
                    start: bed,
                    end: bed,
                }];
                apply_workspace_origin_transform(&mut segments, origin, 170.);
                let PlanSegment::Travel { start, .. } = segments[0] else {
                    unreachable!()
                };
                let (_, job) = super::super::bsl_artwork::field_destination(
                    start,
                    Point2D::new(85., 85.),
                    &settings,
                )
                .unwrap();
                assert_eq!(bed_field_point(&profile, &settings, bed), job);
            }
        }
    }
}
