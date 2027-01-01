mod bsl_artwork;
mod bsl_frame;
mod bsl_job;
mod contour_frame;
pub use bsl_artwork::{
    BslArtworkSummary, BslFocusSetting, active_bsl_area, rehearse_bsl_artwork_for_profile,
    rehearse_configured_bsl_artwork, summarize_bsl_artwork_for_profile,
};
pub(super) use bsl_artwork::{bsl_area_for_profile, fiber_percent};
pub use bsl_frame::{
    BslFramePlanner, BslFrameRehearsal, FrameShape, preview_bsl_frame,
    preview_bsl_rotary_centerline, rehearse_bsl_frame, update_bsl_frame,
};
pub(crate) use bsl_frame::{
    LiveFrame, aim_pointer, bed_field_point, outline_preview, preview_bsl_frame_of,
    start_bsl_static_frame, start_or_update_bsl_red_dot_frame,
};
#[cfg(any(test, feature = "test-center"))]
pub(super) use bsl_job::BslJobStep;
pub use bsl_job::{
    BslStagingSummary, PreparedBslGroup, PreparedBslRun, prepare_bsl_job,
    prepare_bsl_job_for_profile, prepare_bsl_staging_group, summarize_active_bsl_job,
    summarize_bsl_job_for_profile, summarize_bsl_staging_group,
};
pub(super) use bsl_job::{check_bsl_job_instructions, lift_secs};
pub(crate) use contour_frame::contour_loop;

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::{ControllerDriverId, ControllerSelection, StartFromMode};
use beambench_core::object::{ObjectData, ProjectObject};
use beambench_core::{DisplayUnit, MachineProfile, Project, WorkspaceOrigin};
use beambench_grbl::GcodeSpool;
use beambench_planner::DepthMapOutput;
use beambench_planner::{
    BoundsAxis, BoundsBoundary, BoundsViolation, ExecutionPlan, PlanStats, PlannerCancellation,
    PlannerError, PlannerInput, translate_segments,
};
use beambench_preview::{PreviewData, distill_with_offsets};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use uuid::Uuid;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;
use crate::ops::{output, project};
use crate::runtime::MachineSessionHandle;

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionJobOptions {
    #[serde(default)]
    pub cut_selected_graphics: bool,
    #[serde(default)]
    pub use_selection_origin: bool,
    #[serde(default)]
    pub selected_object_ids: Vec<String>,
    /// Pause cleanly between distinct layers on hardware-panel-power K40
    /// (Lihuiyu) jobs so the operator can adjust the analog power dial.
    #[serde(default)]
    pub pause_between_layers: bool,
}

impl SessionJobOptions {
    fn affects_plan(&self) -> bool {
        self.cut_selected_graphics || self.use_selection_origin
    }
}

pub fn revision_hash(project: &Project) -> ServiceResult<String> {
    hash_document(project, false)
}

pub fn hash_document(project: &Project, include_production: bool) -> ServiceResult<String> {
    let json = project
        .document_value()
        .and_then(|mut value| {
            // Counting a finished part changes nothing a plan is built from.
            if !include_production && let Some(fields) = value.as_object_mut() {
                fields.remove("production");
            }
            serde_json::to_string(&value)
        })
        .map_err(|e| ServiceError::internal(format!("Failed to serialize project: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(json.as_bytes());
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn is_cached_plan_valid(ctx: &ServiceContext, project: &Project) -> bool {
    let Ok(current_hash) = revision_hash(project) else {
        return false;
    };
    let current_project_id = *project.metadata.project_id.as_uuid();
    let Ok(guard) = ctx.plan_cache.lock() else {
        return false;
    };
    guard
        .as_ref()
        .is_some_and(|p| p.project_id == current_project_id && p.revision_hash == current_hash)
}

fn profile_selection(profile: &MachineProfile) -> Option<&ControllerSelection> {
    use beambench_core::MachineConnectionPreference::{Network, Serial};
    profile
        .connection_preference
        .as_ref()
        .map(|pref| match pref {
            Serial {
                controller_selection,
                ..
            }
            | Network {
                controller_selection,
                ..
            } => controller_selection,
        })
}

/// Whether a profile targets a Ruida controller (by explicit driver selection
/// or firmware type, excluding galvo profiles).
pub(crate) fn is_ruida_profile(profile: &MachineProfile) -> bool {
    if profile.uses_ruida_rotary() {
        return true;
    }
    if profile.galvo.is_some() {
        return false;
    }
    match profile_selection(profile) {
        Some(ControllerSelection::KnownDriver { driver }) => *driver == ControllerDriverId::Ruida,
        Some(ControllerSelection::GenericGrblCompatible) => false,
        _ => profile.firmware_type.trim().eq_ignore_ascii_case("ruida"),
    }
}

/// Whether the active connected controller (or, when disconnected, the active
/// machine profile) is a Ruida controller.
fn is_ruida_active(ctx: &ServiceContext, profile: &MachineProfile) -> ServiceResult<bool> {
    let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    Ok(match session_lock.as_ref() {
        Some(MachineSessionHandle::Ruida(_)) => true,
        Some(_) => false,
        None => is_ruida_profile(profile),
    })
}

fn require_guide_support(ctx: &ServiceContext, profile: &MachineProfile) -> ServiceResult<()> {
    let live_supported = match ctx
        .session
        .lock()
        .map_err(|e| lock_err("session", e))?
        .as_ref()
    {
        Some(MachineSessionHandle::Grbl(grbl)) => grbl_depth_driver(grbl.driver()),
        None => true,
        _ => false,
    };
    if !live_supported
        || profile.rotary_enabled
        || profile.uses_snapmaker_2_preset()
        || !uses_grbl_driver(profile)
        || crate::ops::print_and_cut::active_alignment(ctx)?.is_some()
    {
        return Err(ServiceError::invalid_state(
            "The User Origin guide requires a flat GRBL job. Clear the guide for this setup.",
        ));
    }
    Ok(())
}

pub(crate) fn require_active_guide_support(ctx: &ServiceContext) -> ServiceResult<()> {
    require_guide_support(ctx, &active_profile(ctx)?)
}

/// A copy of the open project as jobs, frames, previews and exports use it on
/// the active machine.
pub fn current_project(ctx: &ServiceContext) -> ServiceResult<Project> {
    let mut project = {
        let guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        guard
            .clone()
            .ok_or_else(|| ServiceError::not_found("No project open"))?
    };
    project::refresh_project_text_caches(&mut project);
    let profile = active_profile(ctx)?;
    if project
        .origin_guide_bounds()
        .map_err(ServiceError::invalid_input)?
        .is_some()
    {
        require_guide_support(ctx, &profile)?;
    }
    project.start_from = output::machine_start_from(project.start_from, &profile);
    if crate::ops::print_and_cut::active_alignment(ctx)?.is_some() {
        // Print & Cut registers design targets directly onto physical bed
        // coordinates, so jobs/frames/previews execute in Absolute Coordinates
        // without mutating the saved project's start_from preference.
        project.start_from = StartFromMode::AbsoluteCoords;
    }
    if project.start_from == StartFromMode::UserOrigin && is_ruida_active(ctx, &profile)? {
        // Ruida User Origin (0xD8 0x11) anchors to the controller's physical
        // keypad Origin rather than a host-measured work coordinate.
        project.user_origin = Some((0.0, 0.0));
    }
    Ok(project)
}

pub fn invalidate_plan_cache(ctx: &ServiceContext) -> ServiceResult<()> {
    let mut guard = ctx
        .plan_cache
        .lock()
        .map_err(|e| lock_err("plan_cache", e))?;
    *guard = None;
    Ok(())
}

fn active_profile(ctx: &ServiceContext) -> ServiceResult<MachineProfile> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    Ok(settings
        .active_profile_id
        .and_then(|id| settings.machine_profiles.iter().find(|p| p.id == id))
        .cloned()
        .unwrap_or_default())
}

fn bounds_of_objects(objects: &[ProjectObject]) -> Option<Bounds> {
    objects
        .iter()
        .map(ProjectObject::world_bounds)
        .reduce(|acc, bounds| acc.union(&bounds))
}

/// UI selections contain group IDs; output needs their visible descendants.
pub(crate) fn selected_objects_with_children(
    project: &Project,
    selected_object_ids: &[String],
) -> Vec<ProjectObject> {
    let requested: HashSet<&str> = selected_object_ids.iter().map(String::as_str).collect();
    let by_id: HashMap<_, _> = project
        .objects
        .iter()
        .map(|object| (object.id, object))
        .collect();
    let mut pending: Vec<_> = project
        .objects
        .iter()
        .filter(|object| requested.contains(object.id.to_string().as_str()))
        .map(|object| object.id)
        .collect();
    let mut selected = HashSet::new();
    while let Some(id) = pending.pop() {
        let Some(object) = by_id.get(&id) else {
            continue;
        };
        if !object.visible || !selected.insert(id) {
            continue;
        }
        if let ObjectData::Group { children } = &object.data {
            pending.extend(children.iter().copied());
        }
    }
    project
        .objects
        .iter()
        .filter(|object| selected.contains(&object.id))
        .cloned()
        .collect()
}

pub(super) fn apply_session_job_options(
    mut project: Project,
    options: &SessionJobOptions,
) -> ServiceResult<(Project, Option<Bounds>)> {
    let guide = project
        .origin_guide_bounds()
        .map_err(ServiceError::invalid_input)?;
    if !options.affects_plan() {
        return Ok((project, guide));
    }

    if options.use_selection_origin && !options.cut_selected_graphics {
        return Err(ServiceError::invalid_input(
            "use_selection_origin requires cut_selected_graphics",
        ));
    }

    if options.selected_object_ids.is_empty() {
        return Err(ServiceError::invalid_input(
            "Select at least one graphic before using selection-dependent job options",
        ));
    }

    let selected_objects = selected_objects_with_children(&project, &options.selected_object_ids);
    let selected_ids: HashSet<_> = selected_objects.iter().map(|object| object.id).collect();

    if selected_objects.is_empty() {
        return Err(ServiceError::invalid_input(
            "Selected-only job options require at least one visible selected graphic",
        ));
    }

    if guide.is_some() && options.use_selection_origin {
        return Err(ServiceError::invalid_input(
            "Choose either a User Origin guide or the selection origin.",
        ));
    }
    let selection_bounds = if options.use_selection_origin {
        Some(bounds_of_objects(&selected_objects).ok_or_else(|| {
            ServiceError::invalid_input("Selected graphics do not have usable bounds")
        })?)
    } else {
        None
    };

    if options.cut_selected_graphics {
        // Keep dependency geometry available to masks, text guides and clones.
        // Visibility controls output; resolution does not require visibility.
        for object in &mut project.objects {
            object.visible &= selected_ids.contains(&object.id)
                || (guide.is_some() && Some(object.id) == project.origin_guide);
        }
    }

    Ok((project, guide.or(selection_bounds)))
}

/// The serial texts a job with these options engraves: set to advance after
/// each completed job, and part of the output (visible, on a layer that
/// outputs, inside the selection of a selected-only job).
pub(crate) fn advancing_text_ids(project: &Project, options: &SessionJobOptions) -> Vec<Uuid> {
    let Ok((effective, _)) = apply_session_job_options(project.clone(), options) else {
        return Vec::new();
    };
    effective
        .objects
        .iter()
        .filter(|object| {
            object.data.advancing_text().is_some()
                && beambench_planner::object_contributes_to_job(&effective, object)
        })
        .map(|object| *object.id.as_uuid())
        .collect()
}

/// The last number of a serial this job would engrave that has already run
/// past it. `None` while every serial in the job still has numbers left.
pub(crate) fn finished_serial_last(project: &Project, options: &SessionJobOptions) -> Option<i64> {
    let engraved = advancing_text_ids(project, options);
    project
        .objects
        .iter()
        .filter(|object| engraved.contains(object.id.as_uuid()))
        .filter_map(|object| object.data.advancing_text())
        .find(|config| config.source.range_done())
        .and_then(|config| config.source.last)
}

fn build_plan_for_project(
    ctx: &ServiceContext,
    project: &Project,
    selection_origin_bounds: Option<Bounds>,
    offsets: Option<&mut beambench_planner::builder::KerfOffsets>,
) -> ServiceResult<ExecutionPlan> {
    build_plan_for_snapshot(
        ctx,
        project,
        selection_origin_bounds,
        &active_profile(ctx)?,
        &ctx.latest_planning_request_id,
        offsets,
    )
}

pub(super) fn grbl_depth_driver(driver: ControllerDriverId) -> bool {
    matches!(
        driver,
        ControllerDriverId::Grbl | ControllerDriverId::FluidNc | ControllerDriverId::GrblHal
    )
}

pub(super) fn is_laserpecker_lx_preset(preset: &str) -> bool {
    matches!(
        preset,
        "laserpecker_lx1" | "laserpecker_lx1_max" | "laserpecker_lx2"
    )
}

/// Match the saved driver used by the layer editor, including profiles
/// with an explicit serial or network controller override.
pub(super) fn depth_map_output(profile: &MachineProfile) -> DepthMapOutput {
    if profile.galvo.is_some() {
        DepthMapOutput::Galvo
    } else if uses_grbl_driver(profile) {
        DepthMapOutput::Grbl
    } else {
        DepthMapOutput::Unsupported
    }
}

fn uses_grbl_driver(profile: &MachineProfile) -> bool {
    if profile.galvo.is_some() || profile.uses_ruida_rotary() {
        return false;
    }
    let firmware = profile.firmware_type.trim().to_ascii_lowercase();
    let preset = profile.preset_id.as_deref().unwrap_or_default();
    // Regular and slide LP presets always select the named adapter, even
    // over a stale GRBL choice. LX uses it only as the default.
    if matches!(firmware.as_str(), "grbl" | "laser_pecker") && preset.starts_with("laserpecker_lp")
    {
        return false;
    }
    match profile_selection(profile) {
        Some(ControllerSelection::GenericGrblCompatible) => true,
        Some(ControllerSelection::KnownDriver { driver }) => grbl_depth_driver(*driver),
        _ if firmware == "grbl" && is_laserpecker_lx_preset(preset) => false,
        _ => matches!(
            firmware.as_str(),
            "grbl" | "fluid_nc" | "fluidnc" | "fluid-nc" | "grbl_hal" | "grblhal" | "grbl-hal"
        ),
    }
}

/// With tube one off, plan from tube two so per-object power scaling,
/// grayscale and zero-power moves still work. Never alter the saved design.
pub(super) fn effective_tube_project<'a>(
    project: &'a Project,
    profile: &MachineProfile,
) -> Cow<'a, Project> {
    use beambench_core::{LaserTube, LaserTubeSettings};
    let mut result = Cow::Borrowed(project);
    if profile.ruida_two_tubes && is_ruida_profile(profile) {
        for (i, layer) in project.layers.iter().enumerate() {
            for (j, entry) in layer.entries.iter().enumerate() {
                if entry.power_percent == 0.0
                    && let Some(LaserTubeSettings {
                        tube: LaserTube::Both,
                        second: Some(power),
                    }) = entry.laser_tube
                    && power.power_percent > 0.0
                    && (0.0..=100.0).contains(&power.power_percent)
                    && (0.0..=100.0).contains(&power.power_min_percent)
                {
                    let target = &mut result.to_mut().layers[i].entries[j];
                    target.power_percent = power.power_percent;
                    target.power_min_percent = power.power_min_percent.min(power.power_percent);
                    target.laser_tube = Some(LaserTubeSettings {
                        tube: LaserTube::Second,
                        second: None,
                    });
                }
            }
        }
    }
    result
}

fn build_plan_for_snapshot(
    ctx: &ServiceContext,
    project: &Project,
    selection_origin_bounds: Option<Bounds>,
    profile: &MachineProfile,
    request_counter: &Arc<AtomicU64>,
    offsets: Option<&mut beambench_planner::builder::KerfOffsets>,
) -> ServiceResult<ExecutionPlan> {
    ensure_positioning_ready(ctx, project)?;
    let runtime = ctx
        .optimization_runtime
        .lock()
        .map_err(|e| lock_err("optimization_runtime", e))?
        .clone();
    let calibration = output::build_planner_calibration(profile);
    let display_unit = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .display_unit;
    let request_id = request_counter.fetch_add(1, Ordering::AcqRel) + 1;
    let input = PlannerInput::new(project.optimization.clone(), runtime, calibration)
        .with_cancellation(PlannerCancellation::new(
            Arc::clone(request_counter),
            request_id,
        ))
        .with_depth_map_output(depth_map_output(profile));
    let input = if let Some(bounds) = selection_origin_bounds {
        input.with_job_origin_bounds(bounds)
    } else {
        input
    };
    let input = if let Some(alignment) = crate::ops::print_and_cut::active_alignment(ctx)? {
        input.with_print_and_cut(alignment)
    } else {
        input
    };

    // A build that ran to completion is returned even if a newer request has
    // since been queued. The planner already aborts stale work from inside its
    // own loops; re-checking afterwards only discarded finished plans, so an
    // Export or Start-job build failed whenever a routine preview refresh was
    // issued while it was running.
    let effective = effective_tube_project(project, profile);
    let mut plan = beambench_planner::builder::build_with_preview_offsets(
        &effective,
        &input,
        &ctx.raster_cache,
        &ctx.scaled_image_cache,
        offsets,
    )
    .map_err(|e| match e {
        PlannerError::Cancelled => ServiceError::stale_revision("Plan generation cancelled"),
        PlannerError::BoundsExceeded(violation) => {
            bounds_exceeded_error(project, violation, display_unit)
        }
        other => ServiceError::invalid_state(format!("Plan generation failed: {other}")),
    })?;
    if matches!(effective, Cow::Owned(_)) {
        // Cache validity compares the document the user edited, before mapping tubes.
        plan.revision_hash = revision_hash(project)?;
    }
    Ok(plan)
}

fn ensure_positioning_ready(ctx: &ServiceContext, project: &Project) -> ServiceResult<()> {
    match project.start_from {
        StartFromMode::UserOrigin if project.user_origin.is_none() => Err(
            ServiceError::invalid_state(
                "[user_origin_not_set] User Origin is selected, but no user origin has been set. Move the laser to the intended origin and choose Set Here before framing or running the job.",
            )
            .with_details(json!({ "kind": "user_origin_not_set" })),
        ),
        StartFromMode::CurrentPosition => {
            let runtime = ctx
                .optimization_runtime
                .lock()
                .map_err(|e| lock_err("optimization_runtime", e))?;
            if runtime.current_position.is_none() {
                Err(ServiceError::invalid_state(
                    "[current_position_unavailable] Current Position requires a connected machine with a reported work position.",
                )
                .with_details(json!({ "kind": "current_position_unavailable" })))
            } else {
                Ok(())
            }
        }
        _ => Ok(()),
    }
}

pub(crate) fn bounds_exceeded_error(
    project: &Project,
    violation: BoundsViolation,
    display_unit: DisplayUnit,
) -> ServiceError {
    let edge = match (violation.axis, violation.boundary, project.workspace.origin) {
        (BoundsAxis::X, BoundsBoundary::Min, WorkspaceOrigin::TopRight) => "right",
        (BoundsAxis::X, BoundsBoundary::Max, WorkspaceOrigin::TopRight) => "left",
        (BoundsAxis::X, BoundsBoundary::Min, _) => "left",
        (BoundsAxis::X, BoundsBoundary::Max, _) => "right",
        (BoundsAxis::Y, BoundsBoundary::Min, WorkspaceOrigin::BottomLeft) => "bottom",
        (BoundsAxis::Y, BoundsBoundary::Max, WorkspaceOrigin::BottomLeft) => "top",
        (BoundsAxis::Y, BoundsBoundary::Min, _) => "top",
        (BoundsAxis::Y, BoundsBoundary::Max, _) => "bottom",
    };
    let object_name = violation.source_object_id.as_deref().and_then(|source_id| {
        project
            .objects
            .iter()
            .find(|object| object.id.to_string() == source_id)
            .map(|object| object.name.as_str())
    });
    let (amount, unit) = match display_unit {
        DisplayUnit::Mm => (format!("{:.2}", violation.amount_mm), "mm"),
        DisplayUnit::Inches => (format!("{:.4}", violation.amount_mm / 25.4), "in"),
    };
    let message = match object_name {
        Some(name) => format!(
            "\"{name}\" extends {amount} {unit} beyond the {edge} edge of the workspace. Move it inside the workspace before previewing or running the job."
        ),
        None => format!(
            "Part of your artwork extends {amount} {unit} beyond the {edge} edge of the workspace. Move it inside the workspace before previewing or running the job."
        ),
    };

    ServiceError::invalid_state(message).with_details(json!({
        "kind": "bounds_exceeded",
        "violation": violation,
        "object_name": object_name,
        "workspace_origin": project.workspace.origin,
    }))
}

pub(crate) fn machine_bounds_exceeded_error(
    project: &Project,
    profile: &MachineProfile,
    violation: BoundsViolation,
    display_unit: DisplayUnit,
) -> ServiceError {
    let edge = match (violation.axis, violation.boundary, project.workspace.origin) {
        (BoundsAxis::X, BoundsBoundary::Min, WorkspaceOrigin::TopRight) => "right",
        (BoundsAxis::X, BoundsBoundary::Max, WorkspaceOrigin::TopRight) => "left",
        (BoundsAxis::X, BoundsBoundary::Min, _) => "left",
        (BoundsAxis::X, BoundsBoundary::Max, _) => "right",
        (BoundsAxis::Y, BoundsBoundary::Min, WorkspaceOrigin::BottomLeft) => "bottom",
        (BoundsAxis::Y, BoundsBoundary::Max, WorkspaceOrigin::BottomLeft) => "top",
        (BoundsAxis::Y, BoundsBoundary::Min, _) => "top",
        (BoundsAxis::Y, BoundsBoundary::Max, _) => "bottom",
    };
    let (amount, unit) = match display_unit {
        DisplayUnit::Mm => (format!("{:.2}", violation.amount_mm), "mm"),
        DisplayUnit::Inches => (format!("{:.4}", violation.amount_mm / 25.4), "in"),
    };
    let (machine_width_mm, machine_height_mm) = profile.workspace_dimensions_mm();
    let message = format!(
        "The planned motion extends {amount} {unit} beyond the {edge} edge of the active machine profile \"{}\" ({machine_width_mm:.0} × {machine_height_mm:.0} mm). Resize or reposition the artwork, or correct the project and machine profile dimensions before framing or running the job.",
        profile.name,
    );

    ServiceError::invalid_state(message).with_details(json!({
        "kind": "machine_bounds_exceeded",
        "violation": violation,
        "machine_profile_id": profile.id,
        "machine_profile_name": profile.name,
        "machine_workspace": {
            "bed_width_mm": machine_width_mm,
            "bed_height_mm": machine_height_mm,
            "origin": profile.origin,
        },
        "project_workspace": project.workspace,
    }))
}

/// If the project uses CurrentPosition mode and a machine session is
/// available, capture the live `work_position` into the runtime overlay
/// (`ctx.optimization_runtime.current_position`) and invalidate the
/// plan cache so the next build uses it. For other modes, ensures the
/// overlay's `current_position` is `None`.
///
/// The persisted `project.optimization` block is **never touched** here —
/// `current_position` is runtime-only by design and lives solely on the
/// ephemeral overlay (see `context::ServiceContext::optimization_runtime`).
pub fn sync_current_position(ctx: &ServiceContext) -> ServiceResult<()> {
    let start_from = {
        let proj_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        match proj_guard.as_ref() {
            Some(p) => p.start_from,
            None => return Ok(()),
        }
    };
    let profile = active_profile(ctx)?;
    let start_from = output::machine_start_from(start_from, &profile);

    let (live_pos, coordinates_trusted) = if start_from == StartFromMode::CurrentPosition {
        let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        match session_lock.as_mut() {
            Some(
                session @ (MachineSessionHandle::Grbl(_)
                | MachineSessionHandle::Marlin(_)
                | MachineSessionHandle::Smoothieware(_)),
            ) => {
                let hint = if profile
                    .preset_id
                    .as_deref()
                    .is_some_and(super::profiles::flux_bridge)
                {
                    " Check the FLUX USB icon and bridge cable. Home the machine and verify the work zero before using Absolute Coordinates."
                } else {
                    ""
                };
                let position = session
                    .fresh_work_position(Duration::from_secs(1), &ctx.emergency_stop_generation)
                    .map_err(|error| {
                        ServiceError::machine(format!(
                            "Could not capture Current Position: {error}{hint}"
                        ))
                    })?
                    .ok_or_else(|| {
                        ServiceError::invalid_state(format!(
                            "The connected controller does not report a current position.{hint}"
                        ))
                    })?;
                (
                    Some((position.x, position.y)),
                    ctx.machine_coordinates_valid.load(Ordering::Acquire)
                        && session.work_to_machine_offset().is_some(),
                )
            }
            Some(MachineSessionHandle::Dsp(session)) => {
                let wp = &session.machine_status.work_position;
                (Some((wp.x, wp.y)), true)
            }
            // The native file sets G92 at the current laser spot. This is a
            // job-local anchor, not a measured or homed machine position.
            Some(MachineSessionHandle::XToolD1(_)) => (Some((0.0, 0.0)), false),
            // Ruida Current Position (0xD8 0x12) executes relative to the head
            // position tracked by the controller without host position readback.
            Some(MachineSessionHandle::Ruida(_)) => (Some((0.0, 0.0)), false),
            None if is_ruida_profile(&profile) => (Some((0.0, 0.0)), false),
            Some(_) => (None, true),
            None => (None, false),
        }
    } else {
        let session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        let trusted = match session_lock.as_ref() {
            Some(
                session @ (MachineSessionHandle::Grbl(_)
                | MachineSessionHandle::Marlin(_)
                | MachineSessionHandle::Smoothieware(_)),
            ) => super::machine::trusted_gcode_work_offset(ctx, session).is_some(),
            Some(MachineSessionHandle::XToolD1(_) | MachineSessionHandle::Ruida(_)) => false,
            None if is_ruida_profile(&profile) => false,
            Some(_) => true,
            None => false,
        };
        (None, trusted)
    };

    let mut runtime = ctx
        .optimization_runtime
        .lock()
        .map_err(|e| lock_err("optimization_runtime", e))?;
    if runtime.current_position != live_pos || runtime.coordinates_trusted != coordinates_trusted {
        runtime.current_position = live_pos;
        runtime.coordinates_trusted = coordinates_trusted;
        drop(runtime);
        invalidate_plan_cache(ctx)?;
    }
    Ok(())
}

pub fn generate_plan(ctx: &ServiceContext) -> ServiceResult<ExecutionPlan> {
    generate_plan_with_options(ctx, &SessionJobOptions::default())
}

pub fn generate_plan_with_options(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<ExecutionPlan> {
    sync_current_position(ctx)?;
    generate_plan_with_options_after_sync(ctx, options).map(|plan| (*plan.plan).clone())
}

fn generate_plan_with_options_after_sync(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<crate::context::CachedPlan> {
    let project = current_project(ctx)?;
    let use_project_cache = !options.affects_plan();
    let (effective_project, selection_origin_bounds) =
        apply_session_job_options(project.clone(), options)?;
    let mut offsets = beambench_planner::builder::KerfOffsets::new();
    let plan = crate::context::CachedPlan {
        plan: Arc::new(build_plan_for_project(
            ctx,
            &effective_project,
            selection_origin_bounds,
            Some(&mut offsets),
        )?),
        offsets: Arc::new(offsets),
    };
    if use_project_cache {
        let mut guard = ctx
            .plan_cache
            .lock()
            .map_err(|e| lock_err("plan_cache", e))?;
        *guard = Some(plan.clone());
    }
    let path = {
        let path_guard = ctx
            .project_path
            .lock()
            .map_err(|e| lock_err("project_path", e))?;
        path_guard.clone()
    };
    ctx.emit_event(
        "plan.generated",
        json!({
            "project": events::project_summary(&project, path.as_deref()),
            "stats": plan.stats(),
            "bounds": plan.bounds,
            "session_options": options.affects_plan(),
        }),
    );
    Ok(plan)
}

/// Capture output inputs once and build without borrowing a potentially stale cache.
pub(crate) fn prepare_job_snapshot(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<(ExecutionPlan, Project, MachineProfile)> {
    prepare_job_snapshot_with(ctx, options, |_| active_profile(ctx))
}

fn prepare_job_snapshot_with(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
    resolve_profile: impl FnOnce(&Project) -> ServiceResult<MachineProfile>,
) -> ServiceResult<(ExecutionPlan, Project, MachineProfile)> {
    sync_current_position(ctx)?;
    let project = current_project(ctx)?;
    let profile = resolve_profile(&project)?;
    plan_snapshot(ctx, options, project, profile)
}

pub(super) fn plan_snapshot(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
    project: Project,
    profile: MachineProfile,
) -> ServiceResult<(ExecutionPlan, Project, MachineProfile)> {
    let (effective, origin) = apply_session_job_options(project.clone(), options)?;
    let plan = build_plan_for_snapshot(
        ctx,
        &effective,
        origin,
        &profile,
        &ctx.latest_job_planning_request_id,
        None,
    )?;
    Ok((plan, project, profile))
}

pub fn cancel_planning(ctx: &ServiceContext) -> ServiceResult<()> {
    ctx.latest_planning_request_id
        .fetch_add(1, Ordering::AcqRel);
    ctx.latest_job_planning_request_id
        .fetch_add(1, Ordering::AcqRel);
    ctx.emit_event("planning.cancelled", json!({}));
    Ok(())
}

pub fn ensure_current_plan(ctx: &ServiceContext) -> ServiceResult<ExecutionPlan> {
    ensure_current_plan_with_options(ctx, &SessionJobOptions::default())
}

pub fn ensure_current_plan_with_options(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<ExecutionPlan> {
    ensure_shared_plan_with_options(ctx, options).map(|plan| (*plan.plan).clone())
}

fn ensure_shared_plan_with_options(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<crate::context::CachedPlan> {
    if options.affects_plan() {
        sync_current_position(ctx)?;
        return generate_plan_with_options_after_sync(ctx, options);
    }

    // Sync live machine position so CurrentPosition mode always uses fresh data.
    // This may invalidate the cache, forcing a rebuild below.
    sync_current_position(ctx)?;

    let project = current_project(ctx)?;

    if is_cached_plan_valid(ctx, &project) {
        let guard = ctx
            .plan_cache
            .lock()
            .map_err(|e| lock_err("plan_cache", e))?;
        if let Some(plan) = guard.as_ref() {
            return Ok(plan.clone());
        }
    }

    generate_plan_with_options_after_sync(ctx, options)
}

pub fn require_current_plan(ctx: &ServiceContext) -> ServiceResult<ExecutionPlan> {
    let project = current_project(ctx)?;
    if !is_cached_plan_valid(ctx, &project) {
        return Err(ServiceError::stale_revision(
            "Cached plan is stale — project has changed. Regenerate the plan.",
        ));
    }
    let guard = ctx
        .plan_cache
        .lock()
        .map_err(|e| lock_err("plan_cache", e))?;
    guard
        .as_ref()
        .map(|plan| (*plan.plan).clone())
        .ok_or_else(|| {
            ServiceError::invalid_state("No execution plan available. Generate a plan first.")
        })
}

pub fn get_plan_stats(ctx: &ServiceContext) -> ServiceResult<PlanStats> {
    let plan = ensure_shared_plan_with_options(ctx, &SessionJobOptions::default())?;
    let mut stats = plan.stats();
    if let Ok(Some(seconds)) =
        galvo_job_seconds(&plan, &current_project(ctx)?, &active_profile(ctx)?)
    {
        stats.duration_secs = seconds;
    }
    Ok(stats)
}

/// How long a galvo laser takes over `plan`, from the job Start would build.
/// The plan's own figure is made for a laser head that has to be moved, which
/// is far too long for mirrors. `None` on any other laser, and where the job
/// cannot be built.
pub(crate) fn galvo_job_seconds(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> ServiceResult<Option<f64>> {
    if profile.is_jcz_profile() {
        let estimate = jcz_job_seconds(plan, project, profile);
        // Existing previews allow a fallback for general artwork, but a
        // gantry estimate cannot represent an invalid stationary exposure.
        if has_dot_segments(plan) {
            return estimate.map(Some);
        }
        return Ok(estimate.ok());
    }
    bsl_job::preview_seconds(plan, project, profile)
}

fn has_dot_segments(plan: &ExecutionPlan) -> bool {
    plan.segments
        .iter()
        .any(|s| matches!(s, beambench_planner::PlanSegment::Dot { .. }))
}

fn jcz_job_seconds(
    plan: &ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> ServiceResult<f64> {
    use crate::jcz_runtime::{JczJobInputs, build_jcz_mark_job, build_jcz_rotary_mark_job};
    if !plan.failed_entries.is_empty() {
        return Err(ServiceError::invalid_state(
            "One or more operations failed planning",
        ));
    }
    let settings = profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_input("Missing JCZ galvo settings"))?;
    let inputs = JczJobInputs {
        settings: settings.clone(),
        start: beambench_galvo::FieldPoint::CENTRE,
    };
    let built = if profile.rotary_enabled {
        let rotary = beambench_galvo::GalvoRotaryConfig::from_profile(profile, settings)
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
        build_jcz_rotary_mark_job(&inputs, plan, project, &rotary)
    } else {
        let cylinder = cylinder_warp(project, settings, CylinderCentre::Field)?;
        build_jcz_mark_job(&inputs, plan, project, cylinder.as_ref())
    };
    built
        .map(|job| job.estimated_secs)
        .map_err(ServiceError::invalid_state)
}

pub fn generate_preview(ctx: &ServiceContext) -> ServiceResult<PreviewData> {
    generate_preview_with_options(ctx, &SessionJobOptions::default())
}

pub fn generate_preview_with_options(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<PreviewData> {
    let plan = ensure_shared_plan_with_options(ctx, options)?;
    let project = current_project(ctx)?;
    let profile = active_profile(ctx)?;
    let display_plan = if only_the_controller_knows_the_start(ctx, &project, &profile)? {
        plan_where_drawn(&plan, &project, &profile, options)?
    } else {
        let offset = trusted_gcode_work_to_machine_offset(ctx)?;
        plan_in_machine_coordinates(&plan, &project, offset)
    };
    if profile
        .custom_gcode_dialect
        .as_ref()
        .is_some_and(|d| d.enabled)
    {
        let mut config = output::build_gcode_config(&project.optimization, &profile);
        output::apply_project_gcode_metadata(&mut config, &project);
        beambench_grbl::custom_dialect::validate_custom_mapping(&config, profile.rotary_enabled)
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    }
    // The preview is drawn from the flat plan, so artwork that is too wide
    // for the object is refused here the way the job would refuse it. A
    // project saved with the correction on is left alone on any other laser.
    if let Some(galvo) = profile.galvo.as_ref()
        && let Some(cylinder) = cylinder_warp(&project, galvo, cylinder_centre(&profile))?
    {
        cylinder
            .check_plan(&plan)
            .map_err(|err| ServiceError::invalid_input(err.to_string()))?;
    }
    let galvo_seconds = galvo_job_seconds(&plan, &project, &profile)?;
    let mut preview = distill_with_offsets(
        &display_plan,
        &output::build_planner_calibration(&profile),
        &plan.offsets,
    );
    if let Some(seconds) = galvo_seconds {
        preview.stats.estimated_duration_secs = seconds;
    }
    ctx.emit_event(
        "preview.generated",
        json!({
            "project_id": display_plan.project_id,
            "revision_hash": display_plan.revision_hash,
            "segment_count": preview.stats.segment_count,
            "bounds": display_plan.bounds,
        }),
    );
    Ok(preview)
}

pub fn export_gcode_to_path(ctx: &ServiceContext, path: &std::path::Path) -> ServiceResult<String> {
    export_gcode_to_path_with_options(ctx, path, &SessionJobOptions::default())
}

pub fn export_gcode_to_path_with_options(
    ctx: &ServiceContext,
    path: &std::path::Path,
    options: &SessionJobOptions,
) -> ServiceResult<String> {
    let (plan, mut gcode_lines) = prepare_gcode_export(ctx, options)?;
    // Preparation and validation finish before replacing any destination file.
    write_gcode_export(&mut gcode_lines, path)
        .map_err(|e| ServiceError::persistence(e.to_string()))?;
    ctx.emit_event(
        "preview.gcode.exported",
        json!({
            "project_id": plan.project_id,
            "revision_hash": plan.revision_hash,
            "path": path.to_string_lossy().to_string(),
            "line_count": gcode_lines.len(),
        }),
    );
    Ok(path.to_string_lossy().to_string())
}

/// Write a prepared export to `path`, shared by the desktop and the CLI.
///
/// A regular file is staged beside the resolved destination and renamed over
/// it, so the rename stays within one filesystem even through a symlink to
/// another volume. Devices and pipes (`/dev/stdout`, a FIFO) cannot be renamed
/// over and are written directly, as is an existing file in a directory the
/// user cannot create files in.
pub fn write_gcode_export(
    spool: &mut GcodeSpool,
    path: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let target = crate::persist::resolve_export_target(path);
    let existing = std::fs::metadata(&target).ok();
    fn write_in_place(
        spool: &mut GcodeSpool,
        target: &std::path::Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(target)?;
        spool.copy_to(&mut file)?;
        Ok(())
    }
    if existing.as_ref().is_some_and(|meta| !meta.is_file()) {
        return write_in_place(spool, &target);
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let mut output = match tempfile::NamedTempFile::new_in(parent) {
        Ok(output) => output,
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied && existing.is_some() =>
        {
            return write_in_place(spool, &target);
        }
        Err(error) => return Err(error.into()),
    };
    spool.copy_to(output.as_file_mut())?;
    crate::persist::persist_export(output, &target)?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct GalvoDryRun {
    pub mode: &'static str,
    pub mark_segments: usize,
    pub sources: Vec<GalvoSourceMarks>,
    pub warnings: Vec<beambench_planner::PlanWarning>,
}

#[derive(Debug, Serialize)]
pub struct GalvoSourceMarks {
    pub id: String,
    pub kind: beambench_core::galvo::GalvoSourceKind,
    pub mark_segments: usize,
}

fn galvo_job_settings<'a>(
    project: &Project,
    profile: &'a MachineProfile,
) -> ServiceResult<&'a beambench_core::galvo::GalvoProfileSettings> {
    let settings = profile.galvo.as_ref().ok_or_else(|| {
        ServiceError::invalid_input("The supplied machine profile has no galvo settings")
    })?;
    super::machine::require_absolute_coordinates_for_galvo(project)?;
    Ok(settings)
}

fn offline_galvo_plan<'a>(
    project: &mut Project,
    profile: &'a MachineProfile,
) -> ServiceResult<(
    &'a beambench_core::galvo::GalvoProfileSettings,
    ExecutionPlan,
)> {
    let settings = galvo_job_settings(project, profile)?;
    project::refresh_project_text_caches(project);
    let input = PlannerInput::new(
        project.optimization.clone(),
        Default::default(),
        output::build_planner_calibration(profile),
    )
    .with_depth_map_output(DepthMapOutput::Galvo);
    let plan = beambench_planner::build_plan_with_input(project, &input)
        .map_err(|err| ServiceError::invalid_state(format!("Plan generation failed: {err}")))?;
    Ok((settings, plan))
}

fn lower_galvo_artwork(
    plan: &ExecutionPlan,
    project: &Project,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    grayscale: bool,
    centre: CylinderCentre,
) -> ServiceResult<beambench_planner::GalvoProgram> {
    if !plan.failed_entries.is_empty() {
        return Err(
            ServiceError::invalid_state("One or more operations failed planning")
                .with_details(json!({ "failed_entries": plan.failed_entries })),
        );
    }

    let mut program = if grayscale {
        // A BSL stroke needs at least one jump and one marked segment.
        let limit = beambench_galvo::GalvoCompileConfig::default().max_commands / 2;
        beambench_planner::galvo::lower_plan_to_bsl(plan, project, settings, limit)
    } else {
        beambench_planner::galvo::lower_plan_to_jcz(
            plan,
            project,
            settings,
            crate::jcz_runtime::JCZ_GRAYSCALE_STROKE_LIMIT,
            crate::jcz_runtime::JCZ_GRAYSCALE_BUCKETS,
        )
    }
    .map_err(|err| ServiceError::invalid_state(err.to_string()))?;
    if let Some(cylinder) = cylinder_warp(project, settings, centre)? {
        cylinder
            .apply(&mut program)
            .map_err(|err| ServiceError::invalid_input(err.to_string()))?;
    }
    Ok(program)
}

/// What the Laser panel shows beside cylinder correction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CylinderStatus {
    /// How far each side of the centre line artwork may reach.
    pub reach_limit_mm: f64,
    /// Where the centre line crosses the curving axis, in the drawing's own
    /// coordinates, for the guide on the canvas.
    pub centre_line_mm: f64,
    /// How far the artwork that would be sent reaches. `None` with nothing to send.
    pub reach_mm: Option<f64>,
    /// How far out of focus the surface is at that reach.
    pub focus_drop_mm: Option<f64>,
}

/// The state of the open project's cylinder correction on the active laser,
/// or `None` when it is off or the laser is not a galvo laser.
pub fn cylinder_status(ctx: &ServiceContext) -> ServiceResult<Option<CylinderStatus>> {
    let project = current_project(ctx)?;
    let profile = active_profile(ctx)?;
    let Some(galvo) = profile.galvo.as_ref() else {
        return Ok(None);
    };
    let Some(cylinder) = cylinder_warp(&project, galvo, cylinder_centre(&profile))? else {
        return Ok(None);
    };
    // Object bounds are in drawing coordinates: put them where the plan
    // puts them, or a lens field smaller than the bed measures from the
    // wrong line when an axis is flipped.
    let width = project.workspace.bed_width_mm;
    let height = project.workspace.bed_height_mm;
    // The workspace transform is its own inverse: drawing to plan, and plan back to drawing.
    let flip = |point: Point2D| {
        let (x, y) = project
            .workspace
            .origin
            .transform_xy(point.x, point.y, width, height);
        Point2D::new(x, y)
    };
    let reach_mm = beambench_planner::calculate_job_origin_bounds(&project)
        .map(|bounds| cylinder.reach_of(&[flip(bounds.min), flip(bounds.max)]));
    let centre = flip(cylinder.centre());
    let along_y = project
        .cylinder_correction
        .is_some_and(|set| set.axis == beambench_core::galvo::CylinderAxis::Y);
    Ok(Some(CylinderStatus {
        reach_limit_mm: cylinder.reach_limit_mm(),
        centre_line_mm: if along_y { centre.y } else { centre.x },
        reach_mm,
        focus_drop_mm: reach_mm
            .map(|reach| cylinder.focus_drop_mm(reach.min(cylinder.reach_limit_mm()))),
    }))
}

/// The centre the laser's own driver places a job about.
fn cylinder_centre(profile: &MachineProfile) -> CylinderCentre {
    if profile.firmware_type.eq_ignore_ascii_case("bsl") {
        CylinderCentre::Workspace
    } else {
        CylinderCentre::Field
    }
}

/// Which point the object's centre line passes under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CylinderCentre {
    /// The middle of the project's workspace, where the BSL driver centres a job.
    Workspace,
    /// The middle of the lens field, where the JCZ driver centres a job.
    Field,
}

/// The project's cylinder correction, ready to apply, or `None` when it is
/// off. `settings` must be the laser's current settings, so a mirror distance
/// changed while connected is the one used.
pub(crate) fn cylinder_warp(
    project: &Project,
    settings: &beambench_core::galvo::GalvoProfileSettings,
    centre: CylinderCentre,
) -> ServiceResult<Option<beambench_planner::CylinderWarp>> {
    let Some(cylinder) = project
        .cylinder_correction
        .filter(|cylinder| cylinder.enabled)
    else {
        return Ok(None);
    };
    let field = Point2D::new(settings.field_width_mm, settings.field_height_mm);
    let bed = Point2D::new(
        project.workspace.bed_width_mm,
        project.workspace.bed_height_mm,
    );
    let (size, reach) = match centre {
        CylinderCentre::Workspace => (bed, Point2D::new(bed.x.min(field.x), bed.y.min(field.y))),
        CylinderCentre::Field => (field, field),
    };
    let (along, cross) = match cylinder.axis {
        beambench_core::galvo::CylinderAxis::X => (reach.x, reach.y),
        beambench_core::galvo::CylinderAxis::Y => (reach.y, reach.x),
    };
    beambench_planner::CylinderWarp::new(
        &cylinder,
        settings.mirror_distance_or_estimate_mm(),
        Point2D::new(size.x / 2.0, size.y / 2.0),
        along / 2.0,
    )
    .and_then(|warp| warp.with_cross_field(cross / 2.0))
    .map(Some)
    .map_err(|err| ServiceError::invalid_input(err.to_string()))
}

/// Count marking segments after field quantization without sending output.
pub fn dry_run_galvo(mut project: Project, profile: &MachineProfile) -> ServiceResult<GalvoDryRun> {
    let (settings, plan) = offline_galvo_plan(&mut project, profile)?;
    if has_dot_segments(&plan) {
        if !profile.is_jcz_profile() || profile.rotary_enabled {
            return Err(ServiceError::invalid_input(
                "Galvo Dot Mode requires a non-rotary JCZ profile.",
            ));
        }
        // Validate source settings, list limits and Z moves through the
        // same dry compilation as a live job before reporting mark counts.
        jcz_job_seconds(&plan, &project, profile)?;
    }
    let mut program = lower_galvo_artwork(
        &plan,
        &project,
        settings,
        profile.firmware_type.eq_ignore_ascii_case("bsl"),
        cylinder_centre(profile),
    )?;
    let mut warnings = plan.warnings;
    if profile.firmware_type.eq_ignore_ascii_case("bsl") {
        bsl_artwork::prepare_power(
            &mut program,
            settings,
            profile.max_power_percent,
            &mut warnings,
        )?;
        let center = beambench_common::geometry::Point2D::new(
            project.workspace.bed_width_mm / 2.,
            project.workspace.bed_height_mm / 2.,
        );
        bsl_artwork::compact_strokes(&mut program, settings, center, &mut warnings)?;
    }
    let counts = beambench_galvo::compiler::mark_counts(&program, settings)
        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
    let sources: Vec<_> = settings
        .sources
        .iter()
        .zip(counts)
        .map(|(source, mark_segments)| GalvoSourceMarks {
            id: source.id.clone(),
            kind: source.kind,
            mark_segments,
        })
        .collect();
    Ok(GalvoDryRun {
        mode: "offline_galvo",
        mark_segments: sources.iter().map(|s| s.mark_segments).sum(),
        sources,
        warnings,
    })
}

fn export_driver(profile: &MachineProfile) -> ControllerDriverId {
    if profile.uses_snapmaker_2_preset() {
        return ControllerDriverId::Snapmaker;
    }
    use beambench_core::MachineConnectionPreference::{Network, Serial};
    if let Some(
        Serial {
            controller_selection,
            ..
        }
        | Network {
            controller_selection,
            ..
        },
    ) = &profile.connection_preference
    {
        match controller_selection {
            ControllerSelection::KnownDriver { driver } => return *driver,
            ControllerSelection::GenericGrblCompatible => return ControllerDriverId::Grbl,
            _ => {}
        }
    }
    match profile.firmware_type.trim().to_ascii_lowercase().as_str() {
        "marlin" => ControllerDriverId::Marlin,
        "snapmaker" => ControllerDriverId::Snapmaker,
        "smoothieware" => ControllerDriverId::Smoothieware,
        "aliencell_wifi" => ControllerDriverId::AliencellWifi,
        _ => ControllerDriverId::Unknown,
    }
}

/// A disconnected drawing with no assigned machine has only its page as
/// the export boundary. Never substitute it for a missing or connected device.
fn gcode_export_profile(ctx: &ServiceContext, project: &Project) -> ServiceResult<MachineProfile> {
    let missing =
        || ServiceError::invalid_state("Select a machine profile before exporting G-code.");
    {
        let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        if let Some(id) = settings.active_profile_id {
            return settings
                .machine_profiles
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .ok_or_else(missing);
        }
        if !settings.machine_profiles.is_empty() {
            return Err(missing());
        }
    }
    if project.machine_profile_id.is_some()
        || project.machine_profile_snapshot.is_some()
        || ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .is_some()
    {
        return Err(missing());
    }
    let workspace = &project.workspace;
    if ![workspace.bed_width_mm, workspace.bed_height_mm]
        .iter()
        .all(|n| n.is_finite() && *n > 0.)
    {
        return Err(ServiceError::invalid_state(
            "Set a valid project workspace before exporting G-code.",
        ));
    }
    Ok(MachineProfile {
        bed_width_mm: workspace.bed_width_mm,
        bed_height_mm: workspace.bed_height_mm,
        origin: workspace.origin,
        ..MachineProfile::default()
    })
}

/// Generate checked output for the desktop and standalone CLI. No file is
/// written until the complete plan, machine bounds and runtime requirements pass.
pub fn prepare_gcode_export(
    ctx: &ServiceContext,
    options: &SessionJobOptions,
) -> ServiceResult<(ExecutionPlan, GcodeSpool)> {
    let (plan, project, profile) =
        prepare_job_snapshot_with(ctx, options, |project| gcode_export_profile(ctx, project))?;
    if profile.firmware_type.eq_ignore_ascii_case("xtool_d1") {
        return Err(ServiceError::invalid_state(
            "The xTool D1 Wi-Fi adapter prepares native files through Frame and Start. Generic GRBL G-code export is unavailable for this profile.",
        ));
    }

    // Say why before the general messages below: this one has a clear cause.
    if plan.failed_entries.iter().any(|failure| {
        matches!(
            failure.reason,
            beambench_planner::PlanEntryFailureReason::DepthMapUnsupported
        )
    }) {
        return Err(
            ServiceError::invalid_state(beambench_planner::depth::DEPTH_MAP_UNSUPPORTED)
                .with_details(json!({ "failed_entries": plan.failed_entries })),
        );
    }
    if plan.segments.is_empty() {
        return Err(ServiceError::invalid_state(
            "Cannot export G-code because the job contains no output paths",
        ));
    }
    if !plan.failed_entries.is_empty() {
        return Err(ServiceError::invalid_state(
            "Cannot export G-code: one or more operations failed planning. Correct the reported mask or layer errors first.",
        ).with_details(json!({ "failed_entries": plan.failed_entries })));
    }
    // Check the entire path, including finish travel, in the physical bed
    // frame. Keep the original work coordinates for relative G-code output.
    let offset = trusted_gcode_work_to_machine_offset(ctx)?;
    let machine_plan = plan_in_machine_coordinates(&plan, &project, offset);
    let raster_bounds = beambench_streamer::check_raster_motion_bounds(&machine_plan, &profile);
    if let Some(check) = raster_bounds
        && !check.passed
    {
        // The tag lets the app show this in the user's language and unit.
        return Err(ServiceError::invalid_state(format!(
            "[raster_motion_off_bed] {}",
            check.message
        )));
    }
    let (width, height) = profile.workspace_dimensions_mm();
    beambench_planner::validate::validate_job_bounds(&machine_plan.segments, width, height)
        .map_err(|err| {
            ServiceError::invalid_state(format!(
                "Cannot export G-code outside the machine workspace: {err}"
            ))
        })?;
    let mut gcode_config = output::build_gcode_config(&project.optimization, &profile);
    output::apply_project_gcode_metadata(&mut gcode_config, &project);
    if profile.rotary_enabled {
        let session_guard = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        let session = session_guard.as_ref().ok_or_else(|| {
            ServiceError::invalid_state(
                "Rotary G-code export requires a connected GRBL machine and a current position",
            )
        })?;
        if !session.capabilities().supports_rotary {
            return Err(ServiceError::invalid_state(
                "The connected controller does not support Beam Bench's generic rotary workflow",
            ));
        }
        let MachineSessionHandle::Grbl(session) = session else {
            return Err(ServiceError::invalid_state(
                "Rotary G-code export requires a connected GRBL machine and a current position",
            ));
        };
        super::machine::require_rotary_axis_support(&profile, session.controller_model())?;
        let status = session.last_status();
        output::apply_rotary_runtime(&mut gcode_config, &project, &profile, status)
            .map_err(ServiceError::invalid_state)?;
    }
    output::validate_rotary_feed_limit(&plan, &profile).map_err(ServiceError::invalid_state)?;
    let output_plan = plan_in_grbl_coordinates(&plan, &project, offset);
    let driver = export_driver(&profile);
    let pulses = beambench_grbl::gcode::has_stationary_pulses(&output_plan);
    if pulses
        && matches!(
            driver,
            ControllerDriverId::Smoothieware | ControllerDriverId::AliencellWifi
        )
    {
        return Err(ServiceError::invalid_input(
            "This controller cannot export powered stationary pulses. Disable Dot Mode and Cut Through pauses.",
        ));
    }
    let marlin = matches!(
        driver,
        ControllerDriverId::Marlin | ControllerDriverId::Snapmaker
    );
    gcode_config.dwell_milliseconds = marlin;
    // File output must use the same controller-specific power and motion commands as live output.
    let gcode_lines = if marlin {
        let commands = super::machine::acknowledged_gcode_commands_for_profile(
            driver,
            &output_plan,
            gcode_config,
            &profile,
        )
        .map_err(ServiceError::invalid_state)?;
        GcodeSpool::from_file_commands(commands)
    } else if driver == ControllerDriverId::Smoothieware {
        let scale = match ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .as_ref()
        {
            Some(MachineSessionHandle::Smoothieware(session)) => session.laser_maximum_s_value(),
            _ => Some(beambench_smoothieware::SmoothiewarePowerScale::default().maximum_s_value),
        };
        let commands = super::machine::smoothieware_gcode_commands_for_scale(
            scale,
            &output_plan,
            gcode_config,
        )
        .map_err(ServiceError::invalid_state)?;
        GcodeSpool::from_file_commands(commands)
    } else {
        GcodeSpool::generate_for_file(&output_plan, &gcode_config)
    }
    .map_err(|e| ServiceError::invalid_state(format!("G-code generation failed: {e}")))?;
    Ok((plan, gcode_lines))
}

fn trusted_gcode_work_to_machine_offset(ctx: &ServiceContext) -> ServiceResult<Option<(f64, f64)>> {
    let session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    Ok(session
        .as_ref()
        .and_then(|handle| super::machine::trusted_gcode_work_offset(ctx, handle)))
}

fn translated_plan(plan: &ExecutionPlan, dx: f64, dy: f64) -> ExecutionPlan {
    let mut translated = plan.clone();
    translate_segments(&mut translated.segments, dx, dy);
    translated.bounds = Bounds::new(
        Point2D::new(plan.bounds.min.x + dx, plan.bounds.min.y + dy),
        Point2D::new(plan.bounds.max.x + dx, plan.bounds.max.y + dy),
    );
    translated
}

/// The laser maps the drawing's center onto the center of its physical field.
pub(super) fn bsl_plan_for_bed_checks<'a>(
    plan: &'a ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
) -> Cow<'a, ExecutionPlan> {
    let (width, height) = profile.workspace_dimensions_mm();
    let dx = (width - project.workspace.bed_width_mm) / 2.0;
    let dy = (height - project.workspace.bed_height_mm) / 2.0;
    if dx == 0.0 && dy == 0.0 {
        return Cow::Borrowed(plan);
    }
    let mut bed = plan.clone();
    // Lists generate their own jumps between strokes and return to field center.
    // Cartesian travel endpoints in the drawing are never sent to the scanner.
    bed.segments
        .retain(|segment| !matches!(segment, beambench_planner::PlanSegment::Travel { .. }));
    translate_segments(&mut bed.segments, dx, dy);
    bed.bounds = beambench_planner::calculate_plan_bounds(&bed.segments);
    Cow::Owned(bed)
}

pub(crate) fn plan_in_machine_coordinates<'a>(
    plan: &'a ExecutionPlan,
    project: &Project,
    work_to_machine_offset: Option<(f64, f64)>,
) -> Cow<'a, ExecutionPlan> {
    if project.start_from != StartFromMode::AbsoluteCoords
        && let Some((dx, dy)) = work_to_machine_offset
    {
        return Cow::Owned(translated_plan(plan, dx, dy));
    }
    Cow::Borrowed(plan)
}

/// Whether the job starts at a point the controller keeps to itself: a Ruida
/// or xTool D1 laser head, or the origin set on a Ruida keypad. Such a plan is
/// anchored at zero, which says nothing about where on the bed it lands.
fn only_the_controller_knows_the_start(
    ctx: &ServiceContext,
    project: &Project,
    profile: &MachineProfile,
) -> ServiceResult<bool> {
    Ok(match project.start_from {
        StartFromMode::AbsoluteCoords => false,
        StartFromMode::UserOrigin => is_ruida_active(ctx, profile)?,
        StartFromMode::CurrentPosition => {
            is_ruida_active(ctx, profile)?
                || matches!(
                    ctx.session
                        .lock()
                        .map_err(|e| lock_err("session", e))?
                        .as_ref(),
                    Some(MachineSessionHandle::XToolD1(_))
                )
        }
    })
}

/// Undo the planner's move to a zero start point, for display only.
fn plan_where_drawn<'a>(
    plan: &'a ExecutionPlan,
    project: &Project,
    profile: &MachineProfile,
    options: &SessionJobOptions,
) -> ServiceResult<Cow<'a, ExecutionPlan>> {
    let (project, selection_bounds) = apply_session_job_options(project.clone(), options)?;
    let Some(canvas_bounds) =
        selection_bounds.or_else(|| beambench_planner::calculate_job_origin_bounds(&project))
    else {
        return Ok(Cow::Borrowed(plan));
    };
    let workspace = &project.workspace;
    let anchor = beambench_planner::job_anchor_point_for_origin(
        project.job_origin,
        &beambench_planner::transform_bounds_for_origin(
            &canvas_bounds,
            workspace.origin,
            workspace.bed_width_mm,
            workspace.bed_height_mm,
        ),
        workspace.origin,
    );
    // The planner put this point where the beam lands when the red dot is at
    // zero.
    let beam = profile.active_laser_offset_mm().unwrap_or((0.0, 0.0));
    Ok(Cow::Owned(translated_plan(
        plan,
        anchor.0 - beam.0,
        anchor.1 - beam.1,
    )))
}

pub(crate) fn plan_in_grbl_coordinates<'a>(
    plan: &'a ExecutionPlan,
    project: &Project,
    work_to_machine_offset: Option<(f64, f64)>,
) -> Cow<'a, ExecutionPlan> {
    if project.start_from == StartFromMode::AbsoluteCoords
        && let Some((dx, dy)) = work_to_machine_offset
    {
        return Cow::Owned(translated_plan(plan, -dx, -dy));
    }
    Cow::Borrowed(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::AnchorPoint;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::layer::{Layer, OperationType};
    use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
    use beambench_core::{DirectionOrder, FinishPosition};
    use beambench_planner::PlanSegment;

    use crate::ServiceErrorCode;
    use crate::ops::imports::{ImportSvgInput, import_svg_from_path};

    #[test]
    fn bsl_preflight_checks_the_selected_geometry_in_the_centered_machine_field() {
        let ctx = create_test_ctx_with_project();
        let (mut plan, mut project, mut profile) =
            prepare_job_snapshot(&ctx, &SessionJobOptions::default()).unwrap();
        project.workspace.bed_width_mm = 400.0;
        project.workspace.bed_height_mm = 300.0;
        profile.bed_width_mm = 170.0;
        profile.bed_height_mm = 170.0;
        let corner = Point2D::new(0.0, 0.0);
        let first = Point2D::new(190.0, 145.0);
        let last = Point2D::new(210.0, 155.0);
        plan.segments = vec![
            PlanSegment::Travel {
                start: corner,
                end: first,
            },
            PlanSegment::Frame {
                path: vec![first, last],
                power_percent: 0.0,
                speed_mm_min: 600.0,
            },
        ];
        plan.bounds = beambench_planner::calculate_plan_bounds(&plan.segments);
        {
            let bed = bsl_plan_for_bed_checks(&plan, &project, &profile);
            assert_eq!(bed.bounds.min, Point2D::new(75.0, 80.0));
            assert_eq!(bed.bounds.max, Point2D::new(95.0, 90.0));
            assert!(
                beambench_planner::validate::validate_bounds(&bed.segments, 170.0, 170.0).is_ok()
            );
        }
        assert_eq!(plan.segments.len(), 2);
        assert_eq!(plan.bounds.min, corner);
        assert_eq!(plan.bounds.max, last);

        translate_segments(&mut plan.segments, 100.0, 0.0);
        let bed = bsl_plan_for_bed_checks(&plan, &project, &profile);
        assert!(beambench_planner::validate::validate_bounds(&bed.segments, 170.0, 170.0).is_err());
    }

    #[test]
    fn laserpecker_presets_reject_sliced_depth_without_overriding_saved_lx_drivers() {
        use crate::ops::profiles::{apply_preset_fields, release_presets};

        let mut checked = 0;
        for preset in release_presets()
            .into_iter()
            .filter(|p| p.id.starts_with("laserpecker_"))
        {
            checked += 1;
            let mut profile = MachineProfile::default();
            apply_preset_fields(&mut profile, &preset);
            assert_eq!(
                depth_map_output(&profile),
                DepthMapOutput::Unsupported,
                "{}",
                preset.id
            );
            for controller_selection in [
                ControllerSelection::AutoDetect,
                ControllerSelection::GenericGrblCompatible,
                ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Grbl,
                },
            ] {
                let explicit = !matches!(controller_selection, ControllerSelection::AutoDetect);
                profile.connection_preference =
                    Some(beambench_core::MachineConnectionPreference::Network {
                        host: "test".into(),
                        port: 8888,
                        controller_selection,
                    });
                assert_eq!(
                    depth_map_output(&profile),
                    if explicit && preset.id.starts_with("laserpecker_lx") {
                        DepthMapOutput::Grbl
                    } else {
                        DepthMapOutput::Unsupported
                    },
                    "{}",
                    preset.id
                );
            }
        }
        assert!(checked >= 15);
    }

    #[test]
    fn sliced_depth_follows_the_saved_gantry_driver() {
        let mut profile = MachineProfile::default();
        for name in ["GRBL", "grbl_hal", "FluidNC", "fluid-nc", "grbl-hal"] {
            profile.firmware_type = name.into();
            assert_eq!(depth_map_output(&profile), DepthMapOutput::Grbl);
        }
        profile.connection_preference = Some(beambench_core::MachineConnectionPreference::Serial {
            port_name: "test".into(),
            baud_rate: 115200,
            controller_selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
        });
        assert_eq!(depth_map_output(&profile), DepthMapOutput::Unsupported);
        profile.firmware_type = "unknown".into();
        profile.connection_preference =
            Some(beambench_core::MachineConnectionPreference::Network {
                host: "test".into(),
                port: 23,
                controller_selection: ControllerSelection::GenericGrblCompatible,
            });
        assert_eq!(depth_map_output(&profile), DepthMapOutput::Grbl);
    }

    fn set_active_profile_rotary(ctx: &ServiceContext, rotary: bool, galvo: bool) {
        let mut settings = ctx.settings.lock().unwrap();
        let profile = &mut settings.machine_profiles[0];
        profile.rotary_enabled = rotary;
        profile.galvo = galvo.then(beambench_core::galvo::GalvoProfileSettings::default);
    }

    #[test]
    fn gantry_rotary_jobs_start_from_the_head_and_keep_the_project_choice() {
        let ctx = create_test_ctx_with_project();
        ctx.project.lock().unwrap().as_mut().unwrap().start_from = StartFromMode::UserOrigin;

        set_active_profile_rotary(&ctx, true, false);
        assert_eq!(
            current_project(&ctx).unwrap().start_from,
            StartFromMode::CurrentPosition
        );
        assert_eq!(
            ctx.project.lock().unwrap().as_ref().unwrap().start_from,
            StartFromMode::UserOrigin
        );

        // Switching rotary off brings the project's own choice back.
        set_active_profile_rotary(&ctx, false, false);
        assert_eq!(
            current_project(&ctx).unwrap().start_from,
            StartFromMode::UserOrigin
        );
    }

    #[test]
    fn guide_requires_flat_grbl_even_with_a_saved_driver_override() {
        let ctx = create_test_ctx_with_project();
        let mut profile = MachineProfile {
            firmware_type: "grbl".into(),
            ..Default::default()
        };
        require_guide_support(&ctx, &profile).unwrap();
        profile.rotary_enabled = true;
        assert!(require_guide_support(&ctx, &profile).is_err());
        profile.rotary_enabled = false;
        profile.preset_id = Some("laserpecker_lp5".into());
        assert!(require_guide_support(&ctx, &profile).is_err());
        profile.preset_id = None;
        profile.connection_preference = Some(beambench_core::MachineConnectionPreference::Serial {
            port_name: "test".into(),
            baud_rate: 115200,
            controller_selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Marlin,
            },
        });
        assert!(require_guide_support(&ctx, &profile).is_err());
    }

    #[test]
    fn galvo_rotary_keeps_the_project_start_from() {
        let ctx = create_test_ctx_with_project();
        set_active_profile_rotary(&ctx, true, true);
        assert_eq!(
            current_project(&ctx).unwrap().start_from,
            StartFromMode::AbsoluteCoords
        );
    }

    #[test]
    fn kerf_preview_tracks_enclosing_cuts_and_secondary_entries_from_cache() {
        let ctx = create_test_ctx_with_project();
        {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let layer = &mut project.layers[0];
            let id = layer.id;
            layer.entries.clear();
            for offset in [0.15, -0.25] {
                let mut entry = beambench_core::layer::CutEntry::new(OperationType::Line);
                entry.vector_settings.as_mut().unwrap().kerf_offset_mm = offset;
                layer.entries.push(entry);
            }
            project.add_object(ProjectObject::new(
                "inner",
                id,
                Bounds::new(Point2D::new(15., 15.), Point2D::new(20., 20.)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 5.,
                    height: 5.,
                    corner_radius: 0.,
                },
            ));
        }
        let cached = ensure_shared_plan_with_options(&ctx, &Default::default()).unwrap();
        let preview = generate_preview(&ctx).unwrap();
        assert!(Arc::ptr_eq(
            &cached,
            ctx.plan_cache.lock().unwrap().as_ref().unwrap()
        ));
        let roles: Vec<_> = preview
            .layers
            .iter()
            .flat_map(|layer| &layer.vector_paths)
            .filter_map(|path| path.kerf)
            .collect();
        assert_eq!(roles.len(), 10);
        for expected in [(0.15, false), (-0.15, true), (-0.25, false), (0.25, true)] {
            assert!(roles.contains(&expected), "{roles:?}");
        }
    }

    #[test]
    fn preview_and_stats_share_the_cached_plan_and_borrow_unchanged_coordinates() {
        let ctx = create_test_ctx_with_project();
        let options = SessionJobOptions::default();
        let first = ensure_shared_plan_with_options(&ctx, &options).unwrap();
        let second = ensure_shared_plan_with_options(&ctx, &options).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let project = current_project(&ctx).unwrap();
        assert!(matches!(
            plan_in_machine_coordinates(&first, &project, None),
            Cow::Borrowed(_)
        ));
        let preview = generate_preview(&ctx).unwrap();
        assert_eq!(preview.revision_hash, first.revision_hash);
        get_plan_stats(&ctx).unwrap();
        assert!(Arc::ptr_eq(
            ctx.plan_cache.lock().unwrap().as_ref().unwrap(),
            &first
        ));
    }

    /// The controller holds the origin, so the app cannot say where on the bed
    /// the job will land. The preview shows it where it is drawn.
    #[test]
    fn preview_stays_on_the_artwork_when_only_the_controller_knows_the_origin() {
        let preview_of = |start_from, job_origin, origin, selection_only: bool| {
            let ctx = create_test_ctx_with_project();
            {
                let mut settings = ctx.settings.lock().unwrap();
                let profile = &mut settings.machine_profiles[0];
                profile.firmware_type = "ruida".into();
                profile.enable_laser_offset = true;
                profile.laser_offset_x = 5.0;
                profile.laser_offset_y = 7.0;
            }
            {
                let mut guard = ctx.project.lock().unwrap();
                let project = guard.as_mut().unwrap();
                project.workspace.bed_width_mm = 400.0;
                project.workspace.bed_height_mm = 400.0;
                project.workspace.origin = origin;
                project.start_from = start_from;
                project.job_origin = job_origin;
            }
            let options = selection_options(&ctx, selection_only);
            let preview = generate_preview_with_options(&ctx, &options).unwrap();
            let plan = ensure_shared_plan_with_options(&ctx, &options).unwrap();
            (preview.bounds, plan.bounds)
        };
        for origin in [
            WorkspaceOrigin::TopLeft,
            WorkspaceOrigin::BottomLeft,
            WorkspaceOrigin::TopRight,
        ] {
            for job_origin in [
                AnchorPoint::TopLeft,
                AnchorPoint::Center,
                AnchorPoint::BottomRight,
            ] {
                for selection_only in [false, true] {
                    let (drawn, _) = preview_of(
                        StartFromMode::AbsoluteCoords,
                        job_origin,
                        origin,
                        selection_only,
                    );
                    for start_from in [StartFromMode::UserOrigin, StartFromMode::CurrentPosition] {
                        let (shown, output) =
                            preview_of(start_from, job_origin, origin, selection_only);
                        let context =
                            format!("{origin:?} {job_origin:?} {start_from:?} {selection_only}");
                        assert_bounds_near(&shown, &drawn, &context);
                        // The job itself still starts at the controller's origin.
                        assert!(
                            (output.min.x - drawn.min.x).abs() > 1.0,
                            "{context}: {output:?}"
                        );
                    }
                }
            }
        }
    }

    fn selection_options(ctx: &ServiceContext, selection_only: bool) -> SessionJobOptions {
        let guard = ctx.project.lock().unwrap();
        SessionJobOptions {
            cut_selected_graphics: selection_only,
            use_selection_origin: selection_only,
            selected_object_ids: if selection_only {
                vec![guard.as_ref().unwrap().objects[1].id.to_string()]
            } else {
                Vec::new()
            },
            pause_between_layers: false,
        }
    }

    fn assert_bounds_near(actual: &Bounds, expected: &Bounds, context: &str) {
        for (a, e) in [
            (actual.min.x, expected.min.x),
            (actual.min.y, expected.min.y),
            (actual.max.x, expected.max.x),
            (actual.max.y, expected.max.y),
        ] {
            assert!(
                (a - e).abs() < 0.001,
                "{context}: {actual:?} instead of {expected:?}"
            );
        }
    }

    /// Helper: mutate the currently-open project's `optimization` block
    /// in-place. Persisted optimization state lives on the project, not on
    /// the service context, so tests that want to
    /// exercise plan/preview/export with a non-default optimization go
    /// through the project lock.
    fn mutate_project_optimization<F>(ctx: &ServiceContext, f: F)
    where
        F: FnOnce(&mut beambench_core::ProjectOptimization),
    {
        let mut guard = ctx.project.lock().unwrap();
        let project = guard.as_mut().expect("no project open");
        f(&mut project.optimization);
        drop(guard);
        invalidate_plan_cache(ctx).unwrap();
    }

    fn create_test_ctx_with_project() -> ServiceContext {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let settings = beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        let mut project = Project::new("Test");
        let layer = Layer::new("Lines", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);

        // Add scattered rectangles
        let positions = [(10.0, 10.0), (200.0, 50.0), (50.0, 200.0), (300.0, 250.0)];
        for (i, (x, y)) in positions.iter().enumerate() {
            project.add_object(ProjectObject::new(
                &format!("rect{i}"),
                layer_id,
                Bounds::new(Point2D::new(*x, *y), Point2D::new(x + 30.0, y + 30.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 30.0,
                    height: 30.0,
                    corner_radius: 0.0,
                },
            ));
        }

        *ctx.project.lock().unwrap() = Some(project);
        ctx
    }

    #[test]
    fn named_snapmaker_export_ignores_a_stale_driver() {
        let mut profile = MachineProfile {
            firmware_type: "snapmaker".into(),
            preset_id: Some("snapmaker_2_a350_20w".into()),
            connection_preference: Some(beambench_core::MachineConnectionPreference::Serial {
                port_name: "saved".into(),
                baud_rate: 115200,
                controller_selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Grbl,
                },
            }),
            ..Default::default()
        };
        assert_eq!(export_driver(&profile), ControllerDriverId::Snapmaker);
        profile.preset_id = None;
        assert_eq!(export_driver(&profile), ControllerDriverId::Grbl);
    }

    #[test]
    fn export_honors_stationary_power_and_saved_driver_override() {
        let ctx = create_test_ctx_with_project();
        ctx.project.lock().unwrap().as_mut().unwrap().layers[0]
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .start_pause_ms = 250;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stationary.gcode");
        ctx.settings.lock().unwrap().machine_profiles[0].firmware_type = "smoothieware".into();
        assert!(export_gcode_to_path(&ctx, &path).is_err());
        assert!(!path.exists());
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.connection_preference =
                Some(beambench_core::MachineConnectionPreference::Serial {
                    port_name: "test".into(),
                    baud_rate: 115200,
                    controller_selection: ControllerSelection::KnownDriver {
                        driver: ControllerDriverId::Marlin,
                    },
                });
            profile.marlin_laser_command_mode = beambench_core::MarlinLaserCommandMode::FanPwm;
        }
        export_gcode_to_path(&ctx, &path).unwrap();
        let output = std::fs::read_to_string(path).unwrap();
        assert!(
            output.contains("M106 S") && output.contains("G4 P250\n"),
            "{output}"
        );
    }

    #[test]
    fn ordinary_exports_use_the_selected_power_adapter() {
        for (firmware, expected) in [
            ("marlin", "M106 S"),
            ("snapmaker", "M400"),
            ("smoothieware", "M221"),
        ] {
            let ctx = create_test_ctx_with_project();
            {
                let mut settings = ctx.settings.lock().unwrap();
                let profile = &mut settings.machine_profiles[0];
                profile.firmware_type = firmware.into();
                profile.marlin_laser_command_mode = beambench_core::MarlinLaserCommandMode::FanPwm;
            }
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("adapter.gcode");
            export_gcode_to_path(&ctx, &path).unwrap();
            let output = std::fs::read_to_string(path).unwrap();
            assert!(
                output.contains(expected) && output.trim_end().ends_with("M400"),
                "{firmware}: {output}"
            );
        }
    }

    #[test]
    fn offline_gcode_without_a_profile_uses_the_project_bed() {
        let ctx = create_test_ctx_with_project();
        *ctx.settings.lock().unwrap() = Default::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drawing.gcode");
        export_gcode_to_path(&ctx, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("X330.000"));
        assert!(ctx.settings.lock().unwrap().machine_profiles.is_empty());
        assert!(
            ctx.project
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .machine_profile_id
                .is_none()
        );

        // The project can also be smaller than a generic machine.
        ctx.project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .workspace
            .bed_width_mm = 150.;
        assert!(export_gcode_to_path(&ctx, &path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn offline_gcode_does_not_replace_missing_profiles_or_invalid_dimensions() {
        let ctx = create_test_ctx_with_project();
        let mut project = current_project(&ctx).unwrap();
        let profile = ctx.settings.lock().unwrap().machine_profiles.remove(0);
        assert!(gcode_export_profile(&ctx, &project).is_err());
        ctx.settings.lock().unwrap().active_profile_id = None;
        ctx.settings
            .lock()
            .unwrap()
            .machine_profiles
            .push(profile.clone());
        assert!(gcode_export_profile(&ctx, &project).is_err());
        ctx.settings.lock().unwrap().machine_profiles.clear();
        project.machine_profile_id = Some(profile.id);
        assert!(gcode_export_profile(&ctx, &project).is_err());
        project.machine_profile_id = None;
        project.machine_profile_snapshot = Some(profile.snapshot());
        assert!(gcode_export_profile(&ctx, &project).is_err());
        project.machine_profile_snapshot = None;
        for (width, height) in [
            (0., 200.),
            (200., -1.),
            (f64::INFINITY, 200.),
            (200., f64::NAN),
        ] {
            project.workspace.bed_width_mm = width;
            project.workspace.bed_height_mm = height;
            assert!(gcode_export_profile(&ctx, &project).is_err());
        }
    }

    #[test]
    fn an_open_session_never_uses_the_project_as_a_machine_profile() {
        let ctx = create_test_ctx_with_project();
        *ctx.settings.lock().unwrap() = Default::default();
        let transport = beambench_serial::MockSerialTransport::new("mock");
        let session = beambench_grbl::GrblSession::new(Box::new(transport));
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Grbl(session.into()));
        let project = current_project(&ctx).unwrap();
        assert!(gcode_export_profile(&ctx, &project).is_err());
    }

    #[test]
    fn export_rejects_smaller_machine_without_overwriting_destination() {
        let ctx = create_test_ctx_with_project();
        ctx.settings.lock().unwrap().machine_profiles[0].bed_height_mm = 200.0;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("existing.gcode");
        std::fs::write(&path, "original").unwrap();
        let err = export_gcode_to_path(&ctx, &path).unwrap_err();
        assert!(err.message.contains("outside the machine workspace"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
    }

    #[test]
    fn preview_bounds_failure_includes_actionable_object_details() {
        let ctx = create_test_ctx_with_project();
        let (object_id, object_name) = {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let object = &mut project.objects[0];
            object.bounds = Bounds::new(Point2D::new(-1.35, 10.0), Point2D::new(28.65, 40.0));
            (object.id.to_string(), object.name.clone())
        };

        let error = generate_preview(&ctx).unwrap_err();

        assert_eq!(error.code, ServiceErrorCode::InvalidState);
        assert!(error.message.contains("1.35 mm beyond the left edge"));
        let details = error.details.expect("bounds details");
        assert_eq!(details["kind"], "bounds_exceeded");
        assert_eq!(details["violation"]["axis"], "x");
        assert_eq!(details["violation"]["boundary"], "min");
        assert_eq!(details["violation"]["source_object_id"], object_id);
        assert_eq!(details["object_name"], object_name);
        assert_eq!(details["workspace_origin"], "bottom_left");
    }

    #[test]
    fn bounds_error_fallback_uses_the_configured_display_unit() {
        let project = Project::new("Imperial bounds");
        let violation = BoundsViolation::new(
            BoundsAxis::X,
            BoundsBoundary::Min,
            -25.4,
            0.0,
            0,
            "vector point 0",
            None,
        );

        let error = bounds_exceeded_error(&project, violation, DisplayUnit::Inches);

        assert!(error.message.contains("1.0000 in beyond the left edge"));
        assert!(!error.message.contains("25.40 mm"));
    }

    #[test]
    fn preview_reflects_optimization_segment_count() {
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.reduce_travel = true;
        });

        let plan = generate_plan(&ctx).unwrap();
        let preview = generate_preview(&ctx).unwrap();

        // Preview segment count should match plan segment count
        assert_eq!(
            preview.stats.segment_count,
            plan.segments.len(),
            "Preview segment count should match plan segment count"
        );
    }

    #[test]
    fn preview_fills_imported_svg_text_on_fill_layer() {
        let ctx = ServiceContext::with_settings(beambench_core::AppSettings::default());
        let mut project = Project::new("Imported Text Fill");
        let mut layer = Layer::new("Fill", OperationType::Fill);
        layer.color_tag = beambench_common::ColorTag("#000000".into());
        let layer_id = layer.id;
        project.layers.push(layer);
        *ctx.project.lock().unwrap() = Some(project);

        let dir = tempfile::tempdir().unwrap();
        let svg_path = dir.path().join("text.svg");
        std::fs::write(
            &svg_path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
                <text x="10" y="30" font-family="sans-serif" font-size="16">Fill</text>
            </svg>"#,
        )
        .unwrap();

        let imported = import_svg_from_path(
            &ctx,
            ImportSvgInput {
                file_path: svg_path.to_string_lossy().to_string(),
                layer_id,
            },
        )
        .unwrap();
        assert!(
            !imported.is_empty(),
            "SVG text should import into the fill layer"
        );
        assert!(imported.iter().all(|object| object.layer_id == layer_id));

        let preview = generate_preview(&ctx).unwrap();
        let raster_region_count: usize = preview
            .layers
            .iter()
            .map(|layer| layer.raster_regions.len())
            .sum();
        assert!(
            raster_region_count > 0,
            "Fill-layer SVG text should produce raster preview regions, not only workspace wireframes"
        );
        assert!(
            preview.failed_entries.is_empty(),
            "Fill-layer SVG text preview should not fail entries: {:?}",
            preview.failed_entries
        );
    }

    #[test]
    fn export_with_custom_finish_contains_travel_to_custom_point() {
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.finish_position = FinishPosition::CustomXY;
            opt.finish_x = Some(99.0);
            opt.finish_y = Some(88.0);
        });

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gcode");
        export_gcode_to_path(&ctx, &path).unwrap();

        let gcode = std::fs::read_to_string(&path).unwrap();
        assert!(
            gcode.contains("X99.000") && gcode.contains("Y88.000"),
            "G-code should contain travel to custom finish point (99, 88), got:\n{}",
            gcode.lines().rev().take(10).collect::<Vec<_>>().join("\n")
        );
    }

    #[test]
    fn export_rejects_a_job_with_only_empty_layers() {
        let ctx = create_test_ctx_with_project();
        ctx.project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .objects
            .clear();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.gcode");

        let error = export_gcode_to_path(&ctx, &path).unwrap_err();

        assert_eq!(error.code, ServiceErrorCode::InvalidState);
        assert!(error.message.contains("no output paths"));
        assert!(!path.exists());
    }

    #[test]
    fn export_honors_finish_position_when_optimization_is_disabled() {
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.enabled = false;
            opt.finish_position = FinishPosition::CustomXY;
            opt.finish_x = Some(77.0);
            opt.finish_y = Some(66.0);
        });

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("disabled-finish.gcode");
        export_gcode_to_path(&ctx, &path).unwrap();

        let gcode = std::fs::read_to_string(&path).unwrap();
        assert!(
            gcode.contains("X77.000") && gcode.contains("Y66.000"),
            "Optimization disabled should not suppress finish-position travel, got:\n{}",
            gcode.lines().rev().take(10).collect::<Vec<_>>().join("\n")
        );
    }

    #[test]
    fn export_with_dont_move_omits_return_to_origin() {
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.finish_position = FinishPosition::DontMove;
        });

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gcode");
        export_gcode_to_path(&ctx, &path).unwrap();

        let gcode = std::fs::read_to_string(&path).unwrap();
        let last_lines: Vec<&str> = gcode.lines().rev().take(5).collect();
        // Should NOT have a "G0 X0.000 Y0.000" at the end
        let has_origin_return = last_lines
            .iter()
            .any(|l| l.contains("X0.000") && l.contains("Y0.000") && l.starts_with("G0"));
        assert!(
            !has_origin_return,
            "DontMove should not add return-to-origin, but found it in last lines: {:?}",
            last_lines
        );
    }

    #[test]
    fn export_with_origin_finish_emits_single_return_to_origin() {
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.finish_position = FinishPosition::Origin;
        });

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gcode");
        export_gcode_to_path(&ctx, &path).unwrap();

        let gcode = std::fs::read_to_string(&path).unwrap();
        let origin_returns = gcode
            .lines()
            .filter(|line| {
                line.starts_with("G0")
                    && line.contains("X0")
                    && line.contains("Y0")
                    && !line.contains("X10")
                    && !line.contains("Y10")
            })
            .count();
        assert_eq!(
            origin_returns, 1,
            "Origin finish should be represented by the planner once, not duplicated by the G-code postamble:\n{}",
            gcode
        );
    }

    #[test]
    fn preview_sequence_order_matches_plan_segment_order() {
        // Use a manual-ordering flag (`direction_order: TopDown`) so the
        // plan's per-layer polyline sequence is deterministic and not
        // subject to nearest-neighbor reshuffling. The preview must
        // faithfully mirror that sequence regardless of which flag
        // forced the ordering.
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.direction_order = DirectionOrder::TopDown;
        });

        let plan = generate_plan(&ctx).unwrap();
        let preview = generate_preview(&ctx).unwrap();

        // Collect plan vector segment starting positions in order
        let plan_vector_starts: Vec<(f64, f64)> = plan
            .segments
            .iter()
            .filter_map(|s| {
                if let PlanSegment::Vector { polyline, .. } = s {
                    Some((polyline[0].x, polyline[0].y))
                } else {
                    None
                }
            })
            .collect();

        // Collect preview vector paths sorted by sequence number
        let mut preview_vectors: Vec<(usize, f64, f64)> = preview
            .layers
            .iter()
            .flat_map(|l| &l.vector_paths)
            .map(|v| (v.sequence, v.points[0].x, v.points[0].y))
            .collect();
        preview_vectors.sort_by_key(|(seq, _, _)| *seq);
        let preview_vector_starts: Vec<(f64, f64)> =
            preview_vectors.iter().map(|(_, x, y)| (*x, *y)).collect();

        assert_eq!(
            plan_vector_starts.len(),
            preview_vector_starts.len(),
            "Plan and preview should have same number of vector segments"
        );
        for (i, (plan_pt, preview_pt)) in plan_vector_starts
            .iter()
            .zip(preview_vector_starts.iter())
            .enumerate()
        {
            assert!(
                (plan_pt.0 - preview_pt.0).abs() < 1e-6 && (plan_pt.1 - preview_pt.1).abs() < 1e-6,
                "Segment {i}: plan start ({:.1},{:.1}) != preview start ({:.1},{:.1})",
                plan_pt.0,
                plan_pt.1,
                preview_pt.0,
                preview_pt.1,
            );
        }
    }

    #[test]
    fn selected_only_job_options_filter_generated_plan_without_serializing() {
        let ctx = create_test_ctx_with_project();
        let selected_id = {
            let guard = ctx.project.lock().unwrap();
            guard.as_ref().unwrap().objects[0].id.to_string()
        };

        let all_plan = generate_plan(&ctx).unwrap();
        let selected_plan = generate_plan_with_options(
            &ctx,
            &SessionJobOptions {
                cut_selected_graphics: true,
                use_selection_origin: false,
                selected_object_ids: vec![selected_id],
                pause_between_layers: false,
            },
        )
        .unwrap();

        let vector_count = |plan: &beambench_planner::ExecutionPlan| {
            plan.segments
                .iter()
                .filter(|segment| matches!(segment, PlanSegment::Vector { .. }))
                .count()
        };
        assert!(
            vector_count(&selected_plan) < vector_count(&all_plan),
            "selected-only planning should emit fewer vector segments than the full project"
        );

        let project_after = current_project(&ctx).unwrap();
        assert_eq!(
            project_after.objects.len(),
            4,
            "session job options must not mutate or serialize into the open project"
        );
    }

    #[test]
    fn selected_only_job_includes_nested_group_children_once() {
        let ctx = create_test_ctx_with_project();
        let (group_id, expected_id) = {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let child = project.objects[0].clone();
            let inner = ProjectObject::new(
                "Inner",
                child.layer_id,
                child.bounds,
                ObjectData::Group {
                    children: vec![child.id],
                },
            );
            let inner_id = inner.id;
            project.add_object(inner);
            let outer = ProjectObject::new(
                "Outer",
                child.layer_id,
                child.bounds,
                ObjectData::Group {
                    children: vec![inner_id],
                },
            );
            let outer_id = outer.id;
            project.add_object(outer);
            (outer_id.to_string(), child.id.to_string())
        };
        let plan = generate_plan_with_options(
            &ctx,
            &SessionJobOptions {
                cut_selected_graphics: true,
                use_selection_origin: false,
                selected_object_ids: vec![group_id, expected_id.clone()],
                pause_between_layers: false,
            },
        )
        .expect("selected groups must include their artwork");
        let ids: Vec<_> = plan
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PlanSegment::Vector {
                    source_object_id, ..
                } => source_object_id.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec![expected_id]);
    }

    #[test]
    fn group_selection_skips_hidden_subtrees_and_terminates_cycles() {
        let ctx = create_test_ctx_with_project();
        let mut project = current_project(&ctx).unwrap();
        let child = project.objects[0].clone();
        let hidden_child_id = project.objects[1].id;
        let mut hidden_group = ProjectObject::new(
            "Hidden",
            child.layer_id,
            child.bounds,
            ObjectData::Group {
                children: vec![hidden_child_id],
            },
        );
        hidden_group.visible = false;
        let hidden_group_id = hidden_group.id;
        project.add_object(hidden_group);
        let mut root = ProjectObject::new(
            "Root",
            child.layer_id,
            child.bounds,
            ObjectData::Group { children: vec![] },
        );
        let root_id = root.id;
        root.data = ObjectData::Group {
            children: vec![child.id, hidden_group_id, root_id],
        };
        project.add_object(root);

        let selected =
            selected_objects_with_children(&project, &[root_id.to_string(), child.id.to_string()]);
        let ids: HashSet<_> = selected.iter().map(|object| object.id).collect();
        assert_eq!(ids, HashSet::from([root_id, child.id]));
        assert_eq!(selected.len(), 2);
    }

    #[test]
    fn selected_only_job_options_include_locked_artwork() {
        let ctx = create_test_ctx_with_project();
        let selected_id = {
            let mut guard = ctx.project.lock().unwrap();
            let object = &mut guard.as_mut().unwrap().objects[0];
            object.locked = true;
            object.id.to_string()
        };

        let plan = generate_plan_with_options(
            &ctx,
            &SessionJobOptions {
                cut_selected_graphics: true,
                use_selection_origin: false,
                selected_object_ids: vec![selected_id],
                pause_between_layers: false,
            },
        )
        .expect("locking is edit protection and must not suppress selected output");

        assert!(
            plan.segments
                .iter()
                .any(|segment| matches!(segment, PlanSegment::Vector { .. }))
        );
    }

    #[test]
    fn selected_only_job_options_reject_empty_selection() {
        let ctx = create_test_ctx_with_project();
        let err = generate_plan_with_options(
            &ctx,
            &SessionJobOptions {
                cut_selected_graphics: true,
                use_selection_origin: false,
                selected_object_ids: Vec::new(),
                pause_between_layers: false,
            },
        )
        .unwrap_err();

        assert!(
            err.to_string().contains("Select at least one graphic"),
            "empty selection should produce a clear validation error, got {err}"
        );
    }

    #[test]
    fn selection_origin_requires_cut_selected_graphics() {
        let ctx = create_test_ctx_with_project();
        let selected_id = {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            project.job_origin = AnchorPoint::Center;
            project.objects[0].id.to_string()
        };

        let err = generate_plan_with_options(
            &ctx,
            &SessionJobOptions {
                cut_selected_graphics: false,
                use_selection_origin: true,
                selected_object_ids: vec![selected_id],
                pause_between_layers: false,
            },
        )
        .unwrap_err();

        assert_eq!(err.code, crate::error::ServiceErrorCode::InvalidInput);
        assert_eq!(
            err.message,
            "use_selection_origin requires cut_selected_graphics"
        );
    }

    #[test]
    fn settings_change_propagates_through_plan_preview_export() {
        // Build plan+preview+export with direction_order TopDown (forces
        // AsDrawn inside the planner via `effective_cut_strategy`), then
        // with reduce_travel=true and no manual ordering (runs
        // nearest-neighbor at both the per-layer and cross-layer
        // stages). Plan segment order, preview travel, and G-code
        // content should all differ.
        let ctx = create_test_ctx_with_project();

        // --- "AsDrawn"-equivalent ---
        mutate_project_optimization(&ctx, |opt| {
            opt.direction_order = DirectionOrder::TopDown;
            opt.reduce_travel = false;
        });
        let plan_a = generate_plan(&ctx).unwrap();
        let preview_a = generate_preview(&ctx).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path_a = dir.path().join("a.gcode");
        export_gcode_to_path(&ctx, &path_a).unwrap();
        let gcode_a = std::fs::read_to_string(&path_a).unwrap();

        // --- Full travel optimization ---
        mutate_project_optimization(&ctx, |opt| {
            opt.direction_order = DirectionOrder::None;
            opt.reduce_travel = true;
        });
        let plan_b = generate_plan(&ctx).unwrap();
        let preview_b = generate_preview(&ctx).unwrap();
        let path_b = dir.path().join("b.gcode");
        export_gcode_to_path(&ctx, &path_b).unwrap();
        let gcode_b = std::fs::read_to_string(&path_b).unwrap();

        // Plan segment ordering should differ
        let seg_starts = |plan: &beambench_planner::ExecutionPlan| -> Vec<String> {
            plan.segments
                .iter()
                .filter_map(|s| {
                    if let PlanSegment::Vector { polyline, .. } = s {
                        Some(format!("{:.0},{:.0}", polyline[0].x, polyline[0].y))
                    } else {
                        None
                    }
                })
                .collect()
        };
        assert_ne!(
            seg_starts(&plan_a),
            seg_starts(&plan_b),
            "Plan segment order should differ between manual-ordering and nearest-neighbor modes"
        );

        // Preview travel distances should differ
        assert_ne!(
            format!("{:.2}", preview_a.stats.travel_distance_mm),
            format!("{:.2}", preview_b.stats.travel_distance_mm),
            "Preview travel distance should change with optimization settings"
        );

        // G-code content should differ
        assert_ne!(
            gcode_a, gcode_b,
            "G-code output should change with optimization settings"
        );
    }

    #[test]
    fn plan_and_export_use_same_optimization_settings_source() {
        let ctx = create_test_ctx_with_project();
        mutate_project_optimization(&ctx, |opt| {
            opt.direction_order = DirectionOrder::TopDown;
            opt.reduce_travel = true;
        });

        let plan = generate_plan(&ctx).unwrap();
        assert!(!plan.segments.is_empty(), "Plan should have segments");

        // Export should also work with the same settings
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gcode");
        let result = export_gcode_to_path(&ctx, &path);
        assert!(result.is_ok(), "Export should succeed with same settings");

        let gcode = std::fs::read_to_string(&path).unwrap();
        assert!(!gcode.is_empty(), "G-code should not be empty");
    }

    /// A project with one line layer, and a plan that marks a line round the
    /// object 30 mm from the centre line of a 110 mm field.
    fn cylinder_job() -> (
        Project,
        ExecutionPlan,
        beambench_core::galvo::GalvoProfileSettings,
    ) {
        let mut project = Project::new("Tumbler");
        project.workspace.bed_width_mm = 110.0;
        project.workspace.bed_height_mm = 110.0;
        project.layers.clear();
        let layer = Layer::new("Line", OperationType::Line);
        let segment = PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(30.0, 85.0), Point2D::new(80.0, 85.0)],
            closed: false,
            power_percent: 20.0,
            speed_mm_min: 60_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        project.add_layer(layer);
        let plan = ExecutionPlan {
            id: uuid::Uuid::nil(),
            project_id: uuid::Uuid::nil(),
            revision_hash: "cylinder".to_owned(),
            created_at: chrono::DateTime::UNIX_EPOCH,
            bounds: Bounds::new(Point2D::new(30.0, 85.0), Point2D::new(80.0, 85.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: vec![segment],
            layer_order: Vec::new(),
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };
        let settings = beambench_core::galvo::GalvoProfileSettings {
            sources: vec![beambench_core::galvo::GalvoSource::default()],
            mirror_distance_mm: Some(250.0),
            ..Default::default()
        };
        (project, plan, settings)
    }

    fn centre_of(bsl: bool) -> CylinderCentre {
        if bsl {
            CylinderCentre::Workspace
        } else {
            CylinderCentre::Field
        }
    }

    fn tumbler() -> beambench_core::galvo::CylinderCorrection {
        beambench_core::galvo::CylinderCorrection {
            enabled: true,
            diameter_mm: 75.0,
            axis: beambench_core::galvo::CylinderAxis::X,
            concave: false,
        }
    }

    #[test]
    fn cylinder_correction_off_leaves_both_drivers_programs_exactly_as_before() {
        let (mut project, plan, settings) = cylinder_job();
        for bsl in [true, false] {
            let before = if bsl {
                beambench_planner::lower_plan_to_galvo_with_grayscale(
                    &plan,
                    &project.layers,
                    &settings,
                    1_000,
                )
            } else {
                beambench_planner::lower_plan_to_galvo(&plan, &project.layers, &settings)
            }
            .unwrap();
            // Never used.
            project.cylinder_correction = None;
            assert_eq!(
                lower_galvo_artwork(&plan, &project, &settings, bsl, centre_of(bsl)).unwrap(),
                before
            );
            // Set up, then switched off.
            project.cylinder_correction = Some(beambench_core::galvo::CylinderCorrection {
                enabled: false,
                ..tumbler()
            });
            let off = lower_galvo_artwork(&plan, &project, &settings, bsl, centre_of(bsl)).unwrap();
            assert_eq!(off, before);
            assert!(off.smooth_points.is_empty());
            assert_eq!(off.strokes[0].points.len(), 2);
        }
    }

    #[test]
    fn cylinder_correction_bends_the_job_about_each_drivers_own_centre() {
        let (mut project, plan, settings) = cylinder_job();
        project.cylinder_correction = Some(tumbler());
        for bsl in [true, false] {
            let bent =
                lower_galvo_artwork(&plan, &project, &settings, bsl, centre_of(bsl)).unwrap();
            let points = &bent.strokes[0].points;
            // 25 mm round a 75 mm tumbler with mirrors at 250 mm lands
            // 22.467 mm out, and 30 mm along the object is pulled in to 29.066.
            assert!((points[0].x - (55.0 - 22.467)).abs() < 0.001, "{points:?}");
            assert!((points[0].y - (55.0 + 29.066)).abs() < 0.001, "{points:?}");
            let last = points[points.len() - 1];
            assert!((last.x - (55.0 + 22.467)).abs() < 0.001);
            // The line bows, so it is split, and the added points are marked.
            assert!(points.len() > 2);
            assert_eq!(bent.smooth_points[0].len(), points.len());
            assert_eq!(
                bent.smooth_points[0]
                    .iter()
                    .filter(|added| !**added)
                    .count(),
                2
            );
            assert_eq!(bent.strokes.len(), 1);
        }

        // A project bed larger than the lens field: the BSL driver centres
        // the job on the bed, the JCZ driver on the field.
        project.workspace.bed_width_mm = 150.0;
        project.workspace.bed_height_mm = 150.0;
        let centre_line = |bsl: bool| {
            let warp = cylinder_warp(
                &project,
                &settings,
                if bsl {
                    CylinderCentre::Workspace
                } else {
                    CylinderCentre::Field
                },
            )
            .unwrap()
            .unwrap();
            let x = if bsl { 75.0 } else { 55.0 };
            assert_eq!(warp.map(Point2D::new(x, 40.0)).x, x);
            warp.reach_limit_mm()
        };
        // Both are held to what the 110 mm lens can reach.
        assert_eq!(centre_line(true), centre_line(false));
    }

    #[test]
    fn cylinder_correction_reads_the_mirror_distance_it_is_given_or_estimates_one() {
        let (mut project, _, mut settings) = cylinder_job();
        project.cylinder_correction = Some(tumbler());
        let at = |settings: &beambench_core::galvo::GalvoProfileSettings| {
            cylinder_warp(&project, settings, CylinderCentre::Field)
                .unwrap()
                .unwrap()
                .map(Point2D::new(80.0, 55.0))
                .x
        };
        assert!((at(&settings) - (55.0 + 22.467)).abs() < 0.001);
        // Changed on the laser: the next job uses the new value.
        settings.mirror_distance_mm = Some(500.0);
        let further = at(&settings);
        assert!((further - (55.0 + 23.189 * 500.0 / 508.029)).abs() < 0.001);
        // Never entered: 2.4 times the 110 mm field.
        settings.mirror_distance_mm = None;
        assert!((at(&settings) - (55.0 + 23.189 * 264.0 / 272.029)).abs() < 0.001);
    }

    #[test]
    fn concave_preview_checks_the_expanded_non_curving_axis() {
        let (mut project, mut plan, mut settings) = cylinder_job();
        settings.field_width_mm = 110.0;
        settings.field_height_mm = 80.0;
        project.cylinder_correction = Some(beambench_core::galvo::CylinderCorrection {
            concave: true,
            ..tumbler()
        });
        let warp = cylinder_warp(&project, &settings, CylinderCentre::Workspace)
            .unwrap()
            .unwrap();
        warp.check_plan(&plan).unwrap();
        if let PlanSegment::Vector { polyline, .. } = &mut plan.segments[0] {
            // 39.5 mm fits the 40 mm half field until the inside correction.
            polyline[1] = Point2D::new(80.0, 94.5);
        }
        assert!(matches!(
            warp.check_plan(&plan),
            Err(beambench_planner::CylinderError::OutOfReach { limit_mm: 40.0, .. })
        ));
    }

    #[test]
    fn artwork_too_wide_for_the_object_is_refused_for_the_job_and_the_preview() {
        let (mut project, mut plan, settings) = cylinder_job();
        project.cylinder_correction = Some(beambench_core::galvo::CylinderCorrection {
            diameter_mm: 20.0,
            ..tumbler()
        });
        let error =
            lower_galvo_artwork(&plan, &project, &settings, true, centre_of(true)).unwrap_err();
        assert!(
            error.message.starts_with(
                "[cylinder_out_of_reach] The artwork reaches 25.0 mm from the centre line, but this object can take 13.9 mm each side."
            ),
            "{}",
            error.message
        );
        let warp = cylinder_warp(&project, &settings, CylinderCentre::Workspace)
            .unwrap()
            .unwrap();
        assert!(warp.check_plan(&plan).is_err());
        // Narrow, but far from the centre line: still refused.
        if let PlanSegment::Vector { polyline, .. } = &mut plan.segments[0] {
            *polyline = vec![Point2D::new(75.0, 55.0), Point2D::new(78.0, 55.0)];
        }
        assert!(warp.check_plan(&plan).is_err());
        assert!(lower_galvo_artwork(&plan, &project, &settings, false, centre_of(false)).is_err());
        // The same line by the centre is fine.
        if let PlanSegment::Vector { polyline, .. } = &mut plan.segments[0] {
            *polyline = vec![Point2D::new(53.0, 55.0), Point2D::new(56.0, 55.0)];
        }
        warp.check_plan(&plan).unwrap();
        lower_galvo_artwork(&plan, &project, &settings, false, centre_of(false)).unwrap();
    }

    #[test]
    fn dot_dry_run_and_estimates_use_only_non_rotary_jcz_profiles() {
        let ctx = create_test_ctx_with_project();
        let mut project = current_project(&ctx).unwrap();
        let line = project.layers[0]
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap();
        line.dot_mode_enabled = true;
        line.dot_time_ms = 2.;
        let mut profile = active_profile(&ctx).unwrap();
        profile.galvo = Some(beambench_core::galvo::GalvoProfileSettings {
            field_width_mm: 400.,
            field_height_mm: 400.,
            sources: vec![beambench_core::galvo::GalvoSource::default()],
            ..Default::default()
        });
        for name in ["jcz", "jcz_lmc", "JCZ_GALVO", "ezcad2", "ezcad2_lite"] {
            profile.firmware_type = name.into();
            let (_, plan) = offline_galvo_plan(&mut project, &profile).unwrap();
            assert!(
                galvo_job_seconds(&plan, &project, &profile)
                    .unwrap()
                    .is_some()
            );
            assert!(dry_run_galvo(project.clone(), &profile).unwrap().sources[0].mark_segments > 0);
        }
        let mut invalid = profile.clone();
        invalid
            .galvo
            .as_mut()
            .unwrap()
            .sources
            .push(Default::default());
        assert!(dry_run_galvo(project.clone(), &invalid).is_err());
        let mut stepped = project.clone();
        stepped.layers[0].global_passes = 3;
        stepped.layers[0].focus_step_mm = 6.;
        let mut lift = profile.clone();
        lift.galvo.as_mut().unwrap().z_axis.enabled = true;
        assert!(lift.is_generic_galvo_z_profile());
        let error = dry_run_galvo(stepped, &lift).unwrap_err();
        assert!(error.message.contains("focus_step_invalid"), "{error:?}");
        let mut bad_time = project.clone();
        bad_time.layers[0]
            .primary_entry_mut()
            .vector_settings
            .as_mut()
            .unwrap()
            .dot_time_ms = 0.105;
        let (_, bad_plan) = offline_galvo_plan(&mut bad_time, &profile).unwrap();
        assert!(galvo_job_seconds(&bad_plan, &bad_time, &profile).is_err());
        for (name, rotary) in [("jcz", true), ("bsl", false), ("other", false)] {
            profile.firmware_type = name.into();
            profile.rotary_enabled = rotary;
            assert!(
                dry_run_galvo(project.clone(), &profile)
                    .unwrap_err()
                    .message
                    .contains("Dot Mode")
            );
        }
    }

    #[test]
    fn a_jcz_preview_shows_the_time_the_job_will_count_down_from() {
        use crate::jcz_runtime::{JczJobInputs, build_jcz_mark_job};
        let ctx = create_test_ctx_with_project();
        let general = generate_preview(&ctx)
            .unwrap()
            .stats
            .estimated_duration_secs;
        let galvo = beambench_core::galvo::GalvoProfileSettings {
            field_width_mm: 400.0,
            field_height_mm: 400.0,
            sources: vec![beambench_core::galvo::GalvoSource::default()],
            ..Default::default()
        };
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.firmware_type = "jcz".to_owned();
            profile.galvo = Some(galvo.clone());
        }
        let shown = generate_preview(&ctx)
            .unwrap()
            .stats
            .estimated_duration_secs;
        let plan = generate_plan(&ctx).unwrap();
        let project = current_project(&ctx).unwrap();
        let inputs = JczJobInputs {
            settings: galvo,
            start: beambench_galvo::FieldPoint::CENTRE,
        };
        let job = build_jcz_mark_job(&inputs, &plan, &project, None).unwrap();
        assert!((shown - job.estimated_secs).abs() < 1e-9, "{shown}");
        assert!(shown < general, "{shown} {general}");
        assert_eq!(get_plan_stats(&ctx).unwrap().duration_secs, shown);
    }

    #[test]
    fn a_project_saved_with_cylinder_correction_still_previews_on_a_gantry_laser() {
        let ctx = create_test_ctx_with_project();
        assert!(active_profile(&ctx).unwrap().galvo.is_none());
        let before = generate_preview(&ctx).unwrap();
        {
            let mut guard = ctx.project.lock().unwrap();
            guard.as_mut().unwrap().cylinder_correction =
                Some(beambench_core::galvo::CylinderCorrection {
                    diameter_mm: 3.0,
                    ..tumbler()
                });
        }
        let after = generate_preview(&ctx).unwrap();
        assert_eq!(after.stats.segment_count, before.stats.segment_count);
        assert_eq!(cylinder_status(&ctx).unwrap(), None);
    }

    #[test]
    fn the_panel_measures_reach_where_the_job_will_be_when_y_runs_upward() {
        use beambench_core::galvo::{CylinderAxis, CylinderCorrection, GalvoProfileSettings};
        let ctx = create_test_ctx_with_project();
        // A JCZ laser with a 100 mm lens under a 300 mm tall project bed.
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.firmware_type = "jcz".to_owned();
            profile.galvo = Some(GalvoProfileSettings {
                field_width_mm: 100.0,
                field_height_mm: 100.0,
                mirror_distance_mm: Some(250.0),
                ..Default::default()
            });
        }
        let reach = |origin: WorkspaceOrigin| {
            {
                let mut guard = ctx.project.lock().unwrap();
                let project = guard.as_mut().unwrap();
                project.workspace.bed_width_mm = 100.0;
                project.workspace.bed_height_mm = 300.0;
                project.workspace.origin = origin;
                project.cylinder_correction = Some(CylinderCorrection {
                    enabled: true,
                    diameter_mm: 200.0,
                    axis: CylinderAxis::Y,
                    concave: false,
                });
                // Drawn 40 to 60 mm down from the top of the bed.
                project.objects.truncate(1);
                project.objects[0].bounds =
                    Bounds::new(Point2D::new(40.0, 40.0), Point2D::new(60.0, 60.0));
            }
            let status = cylinder_status(&ctx).unwrap().unwrap();
            (status.reach_mm.unwrap(), status.centre_line_mm)
        };
        // Top-left origin: the job sits across the lens centre line at y 50.
        let (top_reach, top_line) = reach(WorkspaceOrigin::TopLeft);
        assert!((top_reach - 10.0).abs() < 1e-9);
        assert_eq!(top_line, 50.0);
        // Y upward: the same drawing is sent at y 240 to 260, far from it,
        // and the canvas guide sits 250 mm down the drawing, where the lens is.
        let (up_reach, up_line) = reach(WorkspaceOrigin::BottomLeft);
        assert!((up_reach - 210.0).abs() < 1e-9);
        assert_eq!(up_line, 250.0);
    }

    #[test]
    fn bounds_exceeded_error_maps_top_right_x_edges_correctly() {
        let mut project = Project::new("TopRight Bounds");
        project.workspace.origin = WorkspaceOrigin::TopRight;
        project.workspace.bed_width_mm = 900.0;
        project.workspace.bed_height_mm = 600.0;

        let cases = [
            (BoundsAxis::X, BoundsBoundary::Min, "right"),
            (BoundsAxis::X, BoundsBoundary::Max, "left"),
            (BoundsAxis::Y, BoundsBoundary::Min, "top"),
            (BoundsAxis::Y, BoundsBoundary::Max, "bottom"),
        ];
        for (axis, boundary, expected_edge) in cases {
            let err = bounds_exceeded_error(
                &project,
                BoundsViolation::new(axis, boundary, -5.0, 0.0, 0, "test", None),
                DisplayUnit::Mm,
            );
            assert!(
                err.message
                    .contains(&format!("beyond the {expected_edge} edge")),
                "axis={axis:?} boundary={boundary:?}: {}",
                err.message
            );
            assert_eq!(
                err.details
                    .as_ref()
                    .and_then(|d| d.get("workspace_origin"))
                    .and_then(|v| v.as_str()),
                Some("top_right")
            );
        }
    }
}
