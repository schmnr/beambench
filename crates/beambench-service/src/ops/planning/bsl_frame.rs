//! Plan and rehearse a project's mirror-only outline. Live staging is explicit.
use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::{Project, galvo::GalvoProfileSettings};
use beambench_galvo::bsl::calibration::{CorrectionSetup, GridCorrection};
use beambench_galvo::bsl::mirror::{MirrorCall, MirrorList};
use beambench_galvo::{GalvoCommand, GalvoCommandList, VirtualGalvoBoard, field_point};
use beambench_planner::{
    PlanSegment, apply_workspace_origin_transform, build_frame_plan, build_hull_frame_plan,
    calculate_job_origin_bounds,
};
use serde::Serialize;

use crate::error::{ServiceError, ServiceResult};
use crate::ops::bsl_calibration::{SourceGrids, read_source_grids};
use crate::ops::{machine, project};

/// What a frame goes around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameShape {
    /// The rectangle around the whole job.
    #[default]
    Box,
    /// The outline stretched tight around the job's shapes, like a rubber band.
    Outline,
    /// The real outside edges of the job's shapes, one after another.
    Contour,
}

impl FrameShape {
    /// The shape for a frame mode as the app names it.
    pub fn from_mode(mode: &str) -> Self {
        match mode {
            "rubber_band" => Self::Outline,
            "contour" => Self::Contour,
            _ => Self::Box,
        }
    }
}

/// The most corners a traced outline keeps. A circle the width of the
/// largest field stays within 0.2 mm of its true edge.
const OUTLINE_CORNERS: usize = 48;

/// Drop the corners of a convex outline that change it least, until no more
/// than `keep` are left. `ring` is open: its last corner joins its first.
fn fewer_corners(mut ring: Vec<Point2D>, keep: usize) -> Vec<Point2D> {
    ring.dedup();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    while ring.len() > keep.max(3) {
        let n = ring.len();
        // Twice the area the outline loses without corner `i`.
        let loss = |i: usize| {
            let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs()
        };
        let least = (0..n)
            .min_by(|&i, &j| loss(i).total_cmp(&loss(j)))
            .expect("the ring has corners");
        ring.remove(least);
    }
    ring
}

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub co2: Option<CorrectionSetup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uv: Option<CorrectionSetup>,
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
                "The frame supports flat jobs only.",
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
        prepare_frame(
            project,
            grids.as_ref(),
            self.galvo.as_ref(),
            FrameShape::Box,
            &[],
        )
        .map(|(frame, _)| frame)
    }
}

pub fn rehearse_bsl_frame(project: Project) -> ServiceResult<BslFrameRehearsal> {
    BslFramePlanner::default().rehearse(project)
}

/// A frame started from the laser panel, and what its outline is planned
/// with. The lens tables are read once, when the frame starts.
pub(crate) struct LiveFrame {
    pub(crate) id: uuid::Uuid,
    project_id: uuid::Uuid,
    generation: u64,
    profile: beambench_core::MachineProfile,
    grids: SourceGrids,
    red_dot_alignment: bool,
    pub(crate) outline: beambench_galvo::bsl::sdk::LiveOutline,
}

impl LiveFrame {
    pub(crate) fn framing_grid(&self) -> ServiceResult<&GridCorrection> {
        self.grids.framing()
    }
}

/// Frame the active project with the guide used by factory Preview:
/// around its outer bounds, or around the outline of its shapes. A frame
/// given an id follows the artwork through `update_bsl_frame`.
pub fn preview_bsl_frame(
    ctx: &crate::ServiceContext,
    project_id: uuid::Uuid,
    shape: FrameShape,
    generation: u64,
    frame_id: Option<uuid::Uuid>,
    selection: &[String],
) -> ServiceResult<()> {
    let project = project::require_project(ctx)?;
    if project.metadata.project_id.as_uuid() != &project_id {
        return Err(ServiceError::invalid_state(
            "The open project changed before framing.",
        ));
    }
    preview_bsl_frame_of(ctx, project, shape, generation, None, frame_id, selection)
}

/// The laps that trace a project's frame with the positioning light.
fn outline_laps(
    project: Project,
    grids: &SourceGrids,
    settings: &GalvoProfileSettings,
    shape: FrameShape,
    selection: &[String],
) -> ServiceResult<MirrorList> {
    let (frame, _) = prepare_frame(project, Some(grids), Some(settings), shape, selection)?;
    let (_, outline) = frame
        .jumps_from_center_mm
        .split_last()
        .ok_or_else(|| ServiceError::invalid_input("Empty frame."))?;
    MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, outline)
        .map(|list| list.with_pointer_light(settings.is_other_bsl_laser()))
        .map_err(ServiceError::invalid_input)
}

/// Frame any project with the guide, such as a generated material test.
/// Returns when framing is stopped.
pub(crate) fn preview_bsl_frame_of(
    ctx: &crate::ServiceContext,
    project: Project,
    shape: FrameShape,
    generation: u64,
    test: Option<&crate::ops::quality_test::QualityTestLaunch>,
    frame_id: Option<uuid::Uuid>,
    selection: &[String],
) -> ServiceResult<()> {
    if let Some(test) = test {
        test.check(ctx)?;
    }
    let profile = match test {
        Some(test) => test
            .profile
            .clone()
            .ok_or_else(|| ServiceError::invalid_state("Select a galvo profile before framing."))?,
        None => machine::active_profile(ctx)?,
    };
    if profile.firmware_type != "bsl" || profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Select a flat galvo profile for framing.",
        ));
    }
    let settings = profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Missing scanner settings."))?;
    crate::ops::galvo_io::require_frame_profile(&profile)?;
    crate::ops::galvo_io::require_done_inactive(ctx)?;
    if let Some(galvo) = &profile.galvo {
        crate::ops::profiles::validate_bsl_inputs(&galvo.io)?;
    }
    let grids = super::bsl_artwork::lens_grids(None, &profile)?;
    let project_id = *project.metadata.project_id.as_uuid();
    let batch = outline_laps(project, &grids, settings, shape, selection)?;
    let failed = |error: &ServiceError| {
        // Kept for a bug report: where framing stopped on this laser.
        ctx.record_support_diagnostic(
            machine::BSL_LOG,
            "failed",
            serde_json::json!({ "frame": error.message }),
        );
    };
    // Only a frame of the open project, started with an id, can be followed.
    let Some(id) = frame_id.filter(|_| test.is_none()) else {
        return crate::bsl_runtime::preview_frame(
            ctx,
            generation,
            &batch,
            grids.framing()?,
            test,
            None,
        )
        .inspect_err(failed);
    };
    grids.framing()?;
    let live = std::sync::Arc::new(LiveFrame {
        id,
        project_id,
        generation,
        outline: beambench_galvo::bsl::sdk::LiveOutline::new(&batch)
            .map_err(ServiceError::invalid_input)?,
        profile: profile.clone(),
        grids,
        red_dot_alignment: false,
    });
    crate::bsl_runtime::preview_frame(
        ctx,
        generation,
        &batch,
        live.grids.framing()?,
        None,
        Some(std::sync::Arc::clone(&live)),
    )
    .inspect_err(failed)
}

/// Have the running frame `frame_id` trace the open project as it is now.
/// `false` when its outline has not changed. An outline that cannot be
/// traced is refused and the frame keeps the one it has.
pub fn update_bsl_frame(
    ctx: &crate::ServiceContext,
    frame_id: uuid::Uuid,
    project_id: uuid::Uuid,
    shape: FrameShape,
    selection: &[String],
) -> ServiceResult<bool> {
    let stopped = machine::frame_not_running;
    let live = {
        let session = ctx
            .session
            .lock()
            .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
        let Some(crate::runtime::MachineSessionHandle::Bsl(board)) = session.as_ref() else {
            return Err(stopped());
        };
        board.require_framing()?;
        board
            .live_frame
            .clone()
            .filter(|live| live.id == frame_id)
            .ok_or_else(stopped)?
    };
    if ctx.shutting_down.load(std::sync::atomic::Ordering::Acquire)
        || ctx
            .emergency_stop_generation
            .load(std::sync::atomic::Ordering::Acquire)
            != live.generation
    {
        return Err(stopped());
    }
    let project = project::require_project(ctx)?;
    if project.metadata.project_id.as_uuid() != &project_id || project_id != live.project_id {
        return Err(ServiceError::invalid_state(
            "The open project changed while framing.",
        ));
    }
    if machine::active_profile(ctx)? != live.profile {
        return Err(ServiceError::invalid_state(
            "The machine profile changed while framing. Stop and frame again.",
        ));
    }
    let settings = live
        .profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Missing scanner settings."))?;
    let laps = outline_laps(project, &live.grids, settings, shape, selection)?;
    let map = live
        .grids
        .framing()?
        .lens_map()
        .ok_or_else(|| ServiceError::invalid_state("This laser has no lens settings."))?;
    live.outline
        .replace(&laps, map)
        .map_err(ServiceError::invalid_input)
}

/// Where a position on a galvo profile's bed lands in the scanner's field, in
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
    if profile.origin.flips_x() {
        centered.x = -centered.x;
    }
    if profile.origin.flips_y() {
        centered.y = -centered.y;
    }
    beambench_galvo::compiler::oriented_centered_mm(centered, settings)
}

/// Scale around the field center and subtract the offset specified in drawing
/// axes. The frame points are already in scanner axes, so apply the swapped
/// scale when X and Y are swapped and orient the offset exactly as the artwork was.
pub(crate) fn aim_pointer(settings: &GalvoProfileSettings, point: Point2D) -> Point2D {
    let (scale_x, scale_y) = if settings.swap_xy {
        (settings.pointer_scale_y_pct, settings.pointer_scale_x_pct)
    } else {
        (settings.pointer_scale_x_pct, settings.pointer_scale_y_pct)
    };
    let scaled_x = if scale_x == 100.0 {
        point.x
    } else {
        point.x * (scale_x / 100.0)
    };
    let scaled_y = if scale_y == 100.0 {
        point.y
    } else {
        point.y * (scale_y / 100.0)
    };
    let offset = beambench_galvo::compiler::oriented_centered_mm(
        Point2D::new(settings.pointer_offset_x_mm, settings.pointer_offset_y_mm),
        settings,
    );
    Point2D::new(scaled_x - offset.x, scaled_y - offset.y)
}

/// The mirror moves that draw a closed four-sided outline with the
/// positioning light, and this laser's lens tables. The corners are in field
/// millimeters from the field center.
pub(crate) fn outline_preview(
    profile: &beambench_core::MachineProfile,
    settings: &GalvoProfileSettings,
    corners: [Point2D; 4],
) -> ServiceResult<(MirrorList, SourceGrids)> {
    let grids = super::bsl_artwork::lens_grids(None, profile)?;
    let mut outline = corners.map(|p| aim_pointer(settings, p)).to_vec();
    outline.push(outline[0]);
    let list =
        MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, &outline)
            .map(|list| list.with_pointer_light(settings.is_other_bsl_laser()))
            .map_err(ServiceError::invalid_input)?;
    Ok((list, grids))
}

/// Continuously trace the rotary centerline and strip window with the BSL
/// positioning light until Stop. Used to align a workpiece apex under the lens.
pub fn preview_bsl_rotary_centerline(
    ctx: &crate::ServiceContext,
    profile: &beambench_core::MachineProfile,
    settings: &GalvoProfileSettings,
    workspace_points: &[Point2D],
    generation: u64,
) -> ServiceResult<()> {
    crate::ops::galvo_io::require_done_inactive(ctx)?;
    if let Some(galvo) = &profile.galvo {
        crate::ops::profiles::validate_bsl_inputs(&galvo.io)?;
    }
    let outline: Vec<Point2D> = workspace_points
        .iter()
        .map(|&p| {
            let centered = Point2D::new(
                p.x - settings.field_width_mm / 2.0,
                p.y - settings.field_height_mm / 2.0,
            );
            let oriented = beambench_galvo::compiler::oriented_centered_mm(centered, settings);
            aim_pointer(settings, oriented)
        })
        .collect();
    let batch =
        MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, &outline)
            .map(|list| list.with_pointer_light(settings.is_other_bsl_laser()))
            .map_err(ServiceError::invalid_input)?;
    start_bsl_static_frame(ctx, profile, batch, generation)
}

/// Start (or live-update) a continuous BSL red-dot alignment square preview
/// tracing `batch` with the candidate pointer offset/scale already applied.
pub(crate) fn start_or_update_bsl_red_dot_frame(
    ctx: &crate::ServiceContext,
    profile: &beambench_core::MachineProfile,
    batch: MirrorList,
    generation: u64,
) -> ServiceResult<()> {
    crate::ops::galvo_io::require_frame_profile(profile)?;
    crate::ops::galvo_io::require_done_inactive(ctx)?;
    if let Some(galvo) = &profile.galvo {
        crate::ops::profiles::validate_bsl_inputs(&galvo.io)?;
    }
    let active_red_dot = {
        let mut session = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The laser is busy."))?;
        let Some(crate::runtime::MachineSessionHandle::Bsl(board)) = session.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect a BSL or JCZ galvo laser before framing.",
            ));
        };
        board.require_framing()?;
        board.reap_wait();
        board
            .live_frame
            .clone()
            .filter(|live| live.red_dot_alignment && live.generation == generation)
    };

    if let Some(live) = active_red_dot {
        if ctx.shutting_down.load(std::sync::atomic::Ordering::Acquire)
            || ctx
                .emergency_stop_generation
                .load(std::sync::atomic::Ordering::Acquire)
                != live.generation
        {
            return Err(machine::frame_not_running());
        }
        let map = live
            .grids
            .framing()?
            .lens_map()
            .ok_or_else(|| ServiceError::invalid_state("This laser has no lens settings."))?;
        live.outline
            .replace(&batch, map)
            .map_err(ServiceError::invalid_input)?;
        return Ok(());
    }

    let grids = super::bsl_artwork::lens_grids(None, profile)?;
    // Verify framing grid exists before spawning the preview worker.
    let _ = grids.framing()?;
    let outline =
        beambench_galvo::bsl::sdk::LiveOutline::new(&batch).map_err(ServiceError::invalid_input)?;
    let live = std::sync::Arc::new(LiveFrame {
        id: uuid::Uuid::new_v4(),
        project_id: uuid::Uuid::nil(),
        generation,
        profile: profile.clone(),
        grids,
        red_dot_alignment: true,
        outline,
    });
    crate::bsl_runtime::start_live_red_dot_frame(ctx, generation, batch, live)
}

/// Start a non-blocking continuous laser-off BSL preview loop tracing `batch`
/// for static alignment geometry (field-calibration square or center crosshair).
/// Fails closed if the board is busy, disconnected, or missing lens settings.
pub(crate) fn start_bsl_static_frame(
    ctx: &crate::ServiceContext,
    profile: &beambench_core::MachineProfile,
    batch: MirrorList,
    generation: u64,
) -> ServiceResult<()> {
    crate::ops::galvo_io::require_frame_profile(profile)?;
    crate::ops::galvo_io::require_done_inactive(ctx)?;
    if let Some(galvo) = &profile.galvo {
        crate::ops::profiles::validate_bsl_inputs(&galvo.io)?;
    }
    let grids = super::bsl_artwork::lens_grids(None, profile)?;
    let _ = grids.framing()?;
    let outline =
        beambench_galvo::bsl::sdk::LiveOutline::new(&batch).map_err(ServiceError::invalid_input)?;
    let live = std::sync::Arc::new(LiveFrame {
        id: uuid::Uuid::new_v4(),
        project_id: uuid::Uuid::nil(),
        generation,
        profile: profile.clone(),
        grids,
        red_dot_alignment: false,
        outline,
    });
    crate::bsl_runtime::start_live_red_dot_frame(ctx, generation, batch, live)
}

fn prepare_frame(
    mut project: Project,
    grids: Option<&SourceGrids>,
    galvo: Option<&GalvoProfileSettings>,
    shape: FrameShape,
    selection: &[String],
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
    // The whole job, or only the selected objects, as every other frame.
    let selected = (!selection.is_empty())
        .then(|| machine::frame_subject(&project, selection))
        .transpose()?;
    let bounds = match &selected {
        Some(subject) => subject.physical_bounds,
        None => calculate_job_origin_bounds(&project).ok_or_else(|| {
            ServiceError::invalid_input("The project has no enabled geometry to frame.")
        })?,
    };
    const FRAME_SPEED_MM_MIN: f64 = 600.0;
    let mut plan = match shape {
        FrameShape::Box => build_frame_plan(&bounds, 0.0, FRAME_SPEED_MM_MIN),
        // Shapes with no area to go around fall back to the box.
        FrameShape::Outline => build_hull_frame_plan(
            &fewer_corners(
                match &selected {
                    Some(subject) => machine::rubber_band_points(&subject.physical_objects),
                    None => machine::job_rubber_band_points(&project)?,
                },
                OUTLINE_CORNERS,
            ),
            &bounds,
            0.0,
            FRAME_SPEED_MM_MIN,
        ),
        FrameShape::Contour => build_hull_frame_plan(
            &match &selected {
                Some(subject) => super::contour_loop(&subject.physical_objects)?,
                None => machine::job_contour_loop(&project)?,
            },
            &bounds,
            0.0,
            FRAME_SPEED_MM_MIN,
        ),
    };
    apply_workspace_origin_transform(
        &mut plan.segments,
        workspace.origin,
        workspace.bed_width_mm,
        workspace.bed_height_mm,
    );
    let [
        PlanSegment::Travel { .. },
        PlanSegment::Frame {
            path, speed_mm_min, ..
        },
    ] = plan.segments.as_slice()
    else {
        return Err(ServiceError::invalid_state("Unexpected frame segments."));
    };
    let center = Point2D::new(workspace.bed_width_mm / 2.0, workspace.bed_height_mm / 2.0);
    // With cylinder correction the light traces the bent outline, so it
    // sits where the mark will.
    let path = match super::cylinder_warp(&project, settings, super::CylinderCentre::Workspace)? {
        Some(cylinder) => {
            cylinder
                .bend(path, beambench_planner::cylinder::FRAME_TOLERANCE_MM)
                .map_err(|err| ServiceError::invalid_input(err.to_string()))?
                .0
        }
        None => path.clone(),
    };
    let mut jumps_from_center_mm: Vec<_> = path
        .iter()
        .map(|p| {
            super::bsl_artwork::field_destination(*p, center, settings)
                .map(|(_, mm)| aim_pointer(settings, mm))
        })
        .collect::<ServiceResult<_>>()?;
    let outline = jumps_from_center_mm
        .iter()
        .map(|&p| Bounds::new(p, p))
        .reduce(|bounds, point| bounds.union(&point))
        .ok_or_else(|| ServiceError::invalid_state("Empty frame path."))?;
    // The return to field center is a travel move outside the outline on off-center jobs.
    jumps_from_center_mm.push(Point2D::zero());
    let program = MirrorList::new(
        settings.field_width_mm,
        settings.field_height_mm,
        *speed_mm_min,
        jumps_from_center_mm.clone(),
    )
    .and_then(MirrorList::with_timed_frame_segments)
    .map(|list| list.with_pointer_light(settings.is_other_bsl_laser()))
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
                co2: setup(&grids.co2, "CO2")?,
                uv: setup(&grids.uv, "UV")?,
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

    fn ellipse_project() -> Project {
        use beambench_core::object::{ObjectData, ShapeKind};
        use beambench_core::{Layer, OperationType, ProjectObject};
        let mut project = Project::new("Frame");
        project.workspace.bed_width_mm = 110.;
        project.workspace.bed_height_mm = 110.;
        project.layers.clear();
        let layer = Layer::new("Line", OperationType::Line);
        let layer_id = layer.id;
        project.add_layer(layer);
        project.add_object(ProjectObject::new(
            "Ellipse",
            layer_id,
            Bounds::new(Point2D::new(60., 20.), Point2D::new(100., 50.)),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 40.,
                height: 30.,
                corner_radius: 0.,
            },
        ));
        project
    }

    #[test]
    fn legacy_bsl_controls_and_pending_output_block_framing_before_usb() {
        use crate::ops::galvo_io::{PendingDonePulse, poll_galvo_io_once};
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            galvo: Some(Default::default()),
            ..Default::default()
        };
        profile.galvo.as_mut().unwrap().io.stop_input_bit = Some(4);
        let ctx = crate::ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile.clone()],
            ..Default::default()
        });
        assert!(
            poll_galvo_io_once(&ctx)
                .unwrap_err()
                .message
                .contains("BSL cannot monitor")
        );
        let result =
            preview_bsl_frame_of(&ctx, ellipse_project(), FrameShape::Box, 0, None, None, &[]);
        assert!(result.unwrap_err().message.contains("BSL cannot monitor"));
        let settings = profile.galvo.as_mut().unwrap();
        settings.io.stop_input_bit = None;
        ctx.galvo_io.lock().unwrap().pending_done_pulse = Some(PendingDonePulse {
            bit: 1,
            active_high: true,
            ends_at: std::time::Instant::now() + std::time::Duration::from_secs(1),
            session_epoch: ctx.session_epoch.load(std::sync::atomic::Ordering::Acquire),
            estop_gen: 0,
        });
        let result =
            preview_bsl_rotary_centerline(&ctx, &profile, profile.galvo.as_ref().unwrap(), &[], 0);
        assert!(result.unwrap_err().message.contains("job-complete"));
    }

    #[test]
    fn uv_preset_blocks_frames_even_with_legacy_source_settings() {
        let profile = MachineProfile {
            firmware_type: "bsl".into(),
            preset_id: Some("sculpfun_v5_70mm".into()),
            galvo: Some(Default::default()),
            ..Default::default()
        };
        let ctx = crate::ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        });
        let error =
            preview_bsl_frame_of(&ctx, ellipse_project(), FrameShape::Box, 0, None, None, &[])
                .unwrap_err();
        assert_eq!(error.message, crate::ops::galvo_io::UV_FRAME_DISABLED);
    }

    #[test]
    fn status_only_bsl_cannot_update_live_mirror_outlines() {
        use crate::bsl_runtime::{BslStatusSession, NEEDS_OWN_SETTINGS};
        let ctx = crate::ServiceContext::new();
        *ctx.session.lock().unwrap() = Some(crate::runtime::MachineSessionHandle::Bsl(
            BslStatusSession::idle_for_test(),
        ));
        let batch = MirrorList::preview_outline(
            110.,
            110.,
            &[
                Point2D::zero(),
                Point2D::new(10., 0.),
                Point2D::new(0., 10.),
                Point2D::zero(),
            ],
        )
        .unwrap();
        let error = start_or_update_bsl_red_dot_frame(&ctx, &MachineProfile::default(), batch, 0)
            .unwrap_err();
        assert_eq!(error.message, NEEDS_OWN_SETTINGS);
        let error = update_bsl_frame(
            &ctx,
            uuid::Uuid::nil(),
            uuid::Uuid::nil(),
            FrameShape::Box,
            &[],
        )
        .unwrap_err();
        assert_eq!(error.message, NEEDS_OWN_SETTINGS);
    }

    #[test]
    fn an_update_with_no_frame_running_is_refused() {
        let ctx = crate::ServiceContext::new();
        let error = update_bsl_frame(
            &ctx,
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            FrameShape::Box,
            &[],
        )
        .unwrap_err();
        assert_eq!(error.message, "[frame_not_running] Framing has stopped.");
    }

    #[test]
    fn an_outline_frame_goes_around_the_shape_and_a_box_frame_around_its_bounds() {
        let (boxed, _) =
            prepare_frame(ellipse_project(), None, None, FrameShape::Box, &[]).unwrap();
        let (outline, list) =
            prepare_frame(ellipse_project(), None, None, FrameShape::Outline, &[]).unwrap();

        // Four corners, the first again, then the field center.
        assert_eq!(boxed.jumps_from_center_mm.len(), 6);
        let corners = &outline.jumps_from_center_mm;
        assert!(corners.len() > 20 && corners.len() <= OUTLINE_CORNERS + 2);
        assert_eq!(corners[0], corners[corners.len() - 2]);
        assert_eq!(corners.last(), Some(&Point2D::zero()));

        // The same place and size as the box, to within what dropped corners lose.
        assert!((outline.width_mm - boxed.width_mm).abs() < 0.2);
        assert!((outline.height_mm - boxed.height_mm).abs() < 0.2);
        assert!(
            outline
                .outline_center_mm
                .distance_to(&boxed.outline_center_mm)
                < 0.2
        );

        // Every corner is on the ellipse, so none is at a corner of the box.
        let center = boxed.outline_center_mm;
        for corner in &corners[..corners.len() - 1] {
            let (x, y) = ((corner.x - center.x) / 20., (corner.y - center.y) / 15.);
            assert!((x.hypot(y) - 1.).abs() < 0.02, "{corner:?}");
        }

        // The guide light can trace it.
        let (_, outline) = corners.split_last().unwrap();
        MirrorList::preview_outline(110., 110., outline).unwrap();
        assert!(!list.destinations().is_empty());
    }

    #[test]
    fn pointer_offset_moves_only_the_outline_and_is_bounds_checked() {
        let project = ellipse_project();
        let mut settings = GalvoProfileSettings {
            field_width_mm: project.workspace.bed_width_mm,
            field_height_mm: project.workspace.bed_height_mm,
            ..Default::default()
        };
        let frame = |s: &GalvoProfileSettings| {
            prepare_frame(project.clone(), None, Some(s), FrameShape::Box, &[])
        };
        let base = frame(&settings).unwrap().0;
        settings.pointer_offset_x_mm = 2.;
        settings.pointer_offset_y_mm = -1.;
        let shifted = frame(&settings).unwrap().0;
        assert_eq!(shifted.outline_center_mm.x, base.outline_center_mm.x - 2.);
        assert_eq!(shifted.outline_center_mm.y, base.outline_center_mm.y + 1.);
        assert_eq!(shifted.jumps_from_center_mm.last(), Some(&Point2D::zero()));
        settings.pointer_offset_x_mm = -50.;
        assert!(frame(&settings).is_err());
    }

    #[test]
    fn a_frame_of_the_selection_goes_around_the_selected_objects_only() {
        use beambench_core::object::{ObjectData, ShapeKind};
        let mut project = ellipse_project();
        let layer_id = project.layers[0].id;
        let square = beambench_core::ProjectObject::new(
            "Square",
            layer_id,
            Bounds::new(Point2D::new(10., 70.), Point2D::new(30., 90.)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.,
                height: 20.,
                corner_radius: 0.,
            },
        );
        let selection = [square.id.to_string()];
        project.add_object(square);
        let frame = |shape, selection: &[String]| {
            prepare_frame(project.clone(), None, None, shape, selection)
                .unwrap()
                .0
        };
        let whole = frame(FrameShape::Box, &[]);
        assert!(whole.width_mm > 80.);
        for shape in [FrameShape::Box, FrameShape::Outline, FrameShape::Contour] {
            let selected = frame(shape, &selection);
            assert!(
                (selected.width_mm - 20.).abs() < 1e-6,
                "{}",
                selected.width_mm
            );
            assert!((selected.height_mm - 20.).abs() < 1e-6);
        }
        // With nothing named, every shape is the frame it always was.
        assert_eq!(
            frame(FrameShape::Box, &[]).jumps_from_center_mm,
            whole.jumps_from_center_mm
        );
        // An object that is not in the project frames nothing.
        assert!(
            prepare_frame(
                project.clone(),
                None,
                None,
                FrameShape::Box,
                &[uuid::Uuid::new_v4().to_string()]
            )
            .is_err()
        );
    }

    #[test]
    fn a_traced_frame_follows_each_shape_and_fits_one_guide_light_batch() {
        use beambench_core::object::{ObjectData, ShapeKind};
        let mut project = ellipse_project();
        let layer_id = project.layers[0].id;
        project.add_object(beambench_core::ProjectObject::new(
            "Square",
            layer_id,
            Bounds::new(Point2D::new(10., 70.), Point2D::new(30., 90.)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.,
                height: 20.,
                corner_radius: 0.,
            },
        ));
        let (boxed, _) = prepare_frame(project.clone(), None, None, FrameShape::Box, &[]).unwrap();
        let (traced, _) = prepare_frame(project, None, None, FrameShape::Contour, &[]).unwrap();
        let (park, tour) = traced.jumps_from_center_mm.split_last().unwrap();
        assert_eq!(*park, Point2D::zero());
        assert_eq!(tour.first(), tour.last());

        // The same extent as the box, but no position at the box's own
        // corners beside the ellipse: the light stays on the artwork.
        assert!((traced.width_mm - boxed.width_mm).abs() < 0.2);
        assert!((traced.height_mm - boxed.height_mm).abs() < 0.2);
        let half = (boxed.width_mm / 2., boxed.height_mm / 2.);
        let center = boxed.outline_center_mm;
        let square_corners = tour
            .iter()
            .filter(|p| {
                ((p.x - center.x).abs() - half.0).abs() < 1e-6
                    && ((p.y - center.y).abs() - half.1).abs() < 1e-6
            })
            .count();
        // Only the square's own outer corner reaches a corner of the box,
        // once when the square is entered or left and at most once more.
        assert!((1..=2).contains(&square_corners), "{square_corners}");

        let list = MirrorList::preview_outline(110., 110., tour).unwrap();
        assert!(list.destinations().len() <= 512);
        assert!(FrameShape::from_mode("contour") == FrameShape::Contour);
    }

    #[test]
    fn a_traced_frame_that_leaves_the_field_is_refused() {
        let mut project = ellipse_project();
        project.objects[0].bounds = Bounds::new(Point2D::new(90., 20.), Point2D::new(130., 50.));
        assert!(prepare_frame(project, None, None, FrameShape::Contour, &[]).is_err());
    }

    #[test]
    fn dropping_corners_keeps_the_ones_that_shape_the_outline() {
        // A square with three extra corners along one side.
        let ring = vec![
            Point2D::new(0., 0.),
            Point2D::new(2., 0.),
            Point2D::new(5., 0.),
            Point2D::new(8., 0.),
            Point2D::new(10., 0.),
            Point2D::new(10., 10.),
            Point2D::new(0., 10.),
            Point2D::new(0., 0.),
        ];
        assert_eq!(
            fewer_corners(ring.clone(), 4),
            [ring[0], ring[4], ring[5], ring[6]]
        );
        // Never fewer than a triangle.
        assert_eq!(fewer_corners(ring, 1).len(), 3);
    }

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
                apply_workspace_origin_transform(&mut segments, origin, 170., 170.);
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

    #[test]
    fn with_cylinder_correction_the_light_traces_the_bent_outline() {
        use beambench_core::galvo::{CylinderAxis, CylinderCorrection};
        let flat = prepare_frame(ellipse_project(), None, None, FrameShape::Box, &[])
            .unwrap()
            .0;
        // Set up but switched off: the frame is exactly the flat one.
        let mut project = ellipse_project();
        project.cylinder_correction = Some(CylinderCorrection {
            enabled: false,
            diameter_mm: 120.0,
            axis: CylinderAxis::X,
            concave: false,
        });
        let off = prepare_frame(project.clone(), None, None, FrameShape::Box, &[])
            .unwrap()
            .0;
        assert_eq!(off.jumps_from_center_mm, flat.jumps_from_center_mm);

        project.cylinder_correction.as_mut().unwrap().enabled = true;
        let bent = prepare_frame(project.clone(), None, None, FrameShape::Box, &[])
            .unwrap()
            .0;
        // The box reaches 45 mm round a 120 mm object from the centre line.
        // No mirror distance is saved, so 2.4 x 110 = 264 mm is used:
        // 60 * sin(0.75) = 40.898, the surface is 60 * (1 - cos(0.75)) = 16.099
        // lower there, and 40.898 * 264 / 280.099 = 38.548.
        let right = bent
            .jumps_from_center_mm
            .iter()
            .map(|point| point.x)
            .fold(f64::MIN, f64::max);
        assert!((right - 38.548).abs() < 0.001, "{right}");
        assert!(bent.width_mm < flat.width_mm);
        // Its top and bottom edges bow, so they are traced in pieces, and the
        // guide light can still trace the whole outline in one batch.
        assert!(bent.jumps_from_center_mm.len() > flat.jumps_from_center_mm.len());
        let (_, outline) = bent.jumps_from_center_mm.split_last().unwrap();
        assert!(outline.len() < 512);
        MirrorList::preview_outline(110., 110., outline).unwrap();

        // An object too small for the artwork refuses the frame like the job.
        project.cylinder_correction.as_mut().unwrap().diameter_mm = 30.0;
        let error = prepare_frame(project, None, None, FrameShape::Box, &[])
            .map(|_| ())
            .unwrap_err();
        assert!(
            error.message.starts_with("[cylinder_out_of_reach] "),
            "{}",
            error.message
        );
    }

    #[test]
    fn pointer_scale_scales_bsl_frame_around_center_and_respects_swap_xy() {
        let project = ellipse_project();
        let mut settings = GalvoProfileSettings {
            field_width_mm: project.workspace.bed_width_mm,
            field_height_mm: project.workspace.bed_height_mm,
            ..Default::default()
        };
        let base = prepare_frame(project.clone(), None, Some(&settings), FrameShape::Box, &[])
            .unwrap()
            .0;

        settings.pointer_scale_x_pct = 110.0;
        settings.pointer_scale_y_pct = 90.0;
        let scaled = prepare_frame(project.clone(), None, Some(&settings), FrameShape::Box, &[])
            .unwrap()
            .0;
        assert!((scaled.width_mm - base.width_mm * 1.1).abs() < 1e-6);
        assert!((scaled.height_mm - base.height_mm * 0.9).abs() < 1e-6);
        assert_eq!(scaled.jumps_from_center_mm.last(), Some(&Point2D::zero()));

        // With swap_xy, scanner X maps to drawing Y (90%) and scanner Y maps to drawing X (110%).
        settings.swap_xy = true;
        let swapped = prepare_frame(project, None, Some(&settings), FrameShape::Box, &[])
            .unwrap()
            .0;
        assert!((swapped.width_mm - base.height_mm * 0.9).abs() < 1e-6);
        assert!((swapped.height_mm - base.width_mm * 1.1).abs() < 1e-6);
    }
}
