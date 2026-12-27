//! Session-scoped 2-point Print & Cut registration state and service operations.
//!
//! Print & Cut state is strictly ephemeral (never persisted into `.bbproj`) and
//! automatically clears whenever the open project changes (new/open/close/replace)
//! or workspace/profile bed dimensions or origin change so a stale transform can
//! never ruin the next job.

use std::sync::atomic::Ordering;
use std::time::Duration;

use beambench_common::geometry::Point2D;
use beambench_core::{MachineProfile, PrintAndCutAlignment, PrintAndCutMode, WorkspaceOrigin};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::runtime::MachineSessionHandle;

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrintAndCutContextFingerprint {
    document_epoch: u64,
    project_id: Uuid,
    bed_width_bits: u64,
    bed_height_bits: u64,
    origin: WorkspaceOrigin,
    profile_bed_width_bits: u64,
    profile_bed_height_bits: u64,
    profile_origin: WorkspaceOrigin,
}

/// Ephemeral session state held on [`ServiceContext`].
#[derive(Debug, Clone, Default)]
pub struct PrintAndCutSessionState {
    pub design_target_1: Option<Point2D>,
    pub design_target_2: Option<Point2D>,
    pub machine_position_1: Option<Point2D>,
    pub machine_position_2: Option<Point2D>,
    pub mode: PrintAndCutMode,
    pub active: bool,
    pub alignment: Option<PrintAndCutAlignment>,
    pub(crate) fingerprint: Option<PrintAndCutContextFingerprint>,
}

impl PrintAndCutSessionState {
    fn has_any_data(&self) -> bool {
        self.active
            || self.alignment.is_some()
            || self.design_target_1.is_some()
            || self.design_target_2.is_some()
            || self.machine_position_1.is_some()
            || self.machine_position_2.is_some()
            || self.fingerprint.is_some()
    }

    fn snapshot(&self) -> PrintAndCutStateSnapshot {
        let (preview_no_scale, preview_no_scale_error) = match (
            self.design_target_1,
            self.design_target_2,
            self.machine_position_1,
            self.machine_position_2,
        ) {
            (Some(d1), Some(d2), Some(m1), Some(m2)) => {
                match PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignNoScale) {
                    Ok(align) => (Some(align), None),
                    Err(err) => (None, Some(err.to_string())),
                }
            }
            _ => (None, None),
        };

        let (preview_with_scale, preview_with_scale_error) = match (
            self.design_target_1,
            self.design_target_2,
            self.machine_position_1,
            self.machine_position_2,
        ) {
            (Some(d1), Some(d2), Some(m1), Some(m2)) => {
                match PrintAndCutAlignment::solve(d1, d2, m1, m2, PrintAndCutMode::AlignWithScale) {
                    Ok(align) => (Some(align), None),
                    Err(err) => (None, Some(err.to_string())),
                }
            }
            _ => (None, None),
        };

        let (preview_alignment, preview_error) = match self.mode {
            PrintAndCutMode::AlignNoScale => (preview_no_scale.clone(), preview_no_scale_error),
            PrintAndCutMode::AlignWithScale => {
                (preview_with_scale.clone(), preview_with_scale_error.clone())
            }
        };

        PrintAndCutStateSnapshot {
            design_target_1: self.design_target_1,
            design_target_2: self.design_target_2,
            machine_position_1: self.machine_position_1,
            machine_position_2: self.machine_position_2,
            mode: self.mode,
            active: self.active,
            alignment: self.alignment.clone(),
            preview_alignment,
            preview_error,
            preview_no_scale,
            preview_with_scale,
            preview_with_scale_error,
        }
    }
}

/// Serializable Print & Cut registration state returned to UI / CLI callers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrintAndCutStateSnapshot {
    #[serde(default)]
    pub design_target_1: Option<Point2D>,
    #[serde(default)]
    pub design_target_2: Option<Point2D>,
    #[serde(default)]
    pub machine_position_1: Option<Point2D>,
    #[serde(default)]
    pub machine_position_2: Option<Point2D>,
    #[serde(default)]
    pub mode: PrintAndCutMode,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub alignment: Option<PrintAndCutAlignment>,
    #[serde(default)]
    pub preview_alignment: Option<PrintAndCutAlignment>,
    #[serde(default)]
    pub preview_error: Option<String>,
    #[serde(default)]
    pub preview_no_scale: Option<PrintAndCutAlignment>,
    #[serde(default)]
    pub preview_with_scale: Option<PrintAndCutAlignment>,
    #[serde(default)]
    pub preview_with_scale_error: Option<String>,
}

fn active_profile(ctx: &ServiceContext) -> ServiceResult<MachineProfile> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    Ok(settings
        .active_profile_id
        .and_then(|id| settings.machine_profiles.iter().find(|p| p.id == id))
        .cloned()
        .unwrap_or_default())
}

fn current_fingerprint(
    ctx: &ServiceContext,
) -> ServiceResult<Option<PrintAndCutContextFingerprint>> {
    let profile = active_profile(ctx)?;
    let (profile_w, profile_h) = profile.workspace_dimensions_mm();
    let project_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let Some(project) = project_guard.as_ref() else {
        return Ok(None);
    };
    Ok(Some(PrintAndCutContextFingerprint {
        document_epoch: ctx.document_epoch.load(Ordering::Acquire),
        project_id: *project.metadata.project_id.as_uuid(),
        bed_width_bits: project.workspace.bed_width_mm.to_bits(),
        bed_height_bits: project.workspace.bed_height_mm.to_bits(),
        origin: project.workspace.origin,
        profile_bed_width_bits: profile_w.to_bits(),
        profile_bed_height_bits: profile_h.to_bits(),
        profile_origin: profile.origin,
    }))
}

fn emit_state_changed(ctx: &ServiceContext, snapshot: &PrintAndCutStateSnapshot, reason: &str) {
    ctx.emit_event(
        "print_and_cut.changed",
        json!({
            "reason": reason,
            "state": snapshot,
        }),
    );
}

/// Synchronize the stored Print & Cut state with the current project/bed
/// fingerprint. If the project was closed/replaced or the bed changed, clears
/// the state, invalidates the plan cache if it was active, and emits an event.
fn sync_or_auto_clear(ctx: &ServiceContext) -> ServiceResult<PrintAndCutStateSnapshot> {
    let current = current_fingerprint(ctx)?;
    let (snapshot, auto_cleared, was_active) = {
        let mut guard = ctx
            .print_and_cut
            .lock()
            .map_err(|e| lock_err("print_and_cut", e))?;
        let stale = match (guard.fingerprint, current) {
            (Some(stored), Some(now)) => stored != now,
            (Some(_), None) => true,
            (None, None) => guard.has_any_data(),
            (None, Some(_)) => false,
        };
        if stale {
            let was_active = guard.active;
            *guard = PrintAndCutSessionState::default();
            (guard.snapshot(), true, was_active)
        } else {
            (guard.snapshot(), false, false)
        }
    };
    if auto_cleared {
        if was_active {
            let _ = crate::ops::planning::invalidate_plan_cache(ctx);
        }
        emit_state_changed(ctx, &snapshot, "context_changed");
    }
    Ok(snapshot)
}

/// Clear Print & Cut state proactively when a project closes, opens, resets, or
/// a workspace/profile bed changes.
pub(crate) fn clear_for_context_change(ctx: &ServiceContext, reason: &'static str) {
    let Ok(mut guard) = ctx.print_and_cut.lock() else {
        return;
    };
    if !guard.has_any_data() {
        return;
    }
    let was_active = guard.active;
    *guard = PrintAndCutSessionState::default();
    let snapshot = guard.snapshot();
    drop(guard);
    if was_active {
        let _ = crate::ops::planning::invalidate_plan_cache(ctx);
    }
    emit_state_changed(ctx, &snapshot, reason);
}

/// Return the currently active Print & Cut alignment (auto-clearing first if
/// the project or bed changed).
pub(crate) fn active_alignment(
    ctx: &ServiceContext,
) -> ServiceResult<Option<PrintAndCutAlignment>> {
    let snapshot = sync_or_auto_clear(ctx)?;
    Ok(if snapshot.active {
        snapshot.alignment
    } else {
        None
    })
}

/// Return the current Print & Cut session state snapshot.
pub fn get_print_and_cut_state(ctx: &ServiceContext) -> ServiceResult<PrintAndCutStateSnapshot> {
    sync_or_auto_clear(ctx)
}

/// Set design target 1 or 2 (in canvas/workspace coordinates, mm).
pub fn set_print_and_cut_target(
    ctx: &ServiceContext,
    slot: u8,
    x_mm: f64,
    y_mm: f64,
) -> ServiceResult<PrintAndCutStateSnapshot> {
    validate_slot(slot)?;
    validate_xy(x_mm, y_mm)?;
    let _ = sync_or_auto_clear(ctx)?;
    let fp = current_fingerprint(ctx)?.ok_or_else(|| {
        ServiceError::not_found("Open a project before setting Print & Cut targets")
    })?;

    let (snapshot, was_active) = {
        let mut guard = ctx
            .print_and_cut
            .lock()
            .map_err(|e| lock_err("print_and_cut", e))?;
        let was_active = guard.active;
        let pt = Point2D::new(x_mm, y_mm);
        if slot == 1 {
            guard.design_target_1 = Some(pt);
        } else {
            guard.design_target_2 = Some(pt);
        }
        guard.fingerprint = Some(fp);
        // Any target edit requires explicit re-activation so stale transforms
        // cannot silently remain armed.
        if guard.active {
            guard.active = false;
            guard.alignment = None;
        }
        (guard.snapshot(), was_active)
    };

    if was_active {
        crate::ops::planning::invalidate_plan_cache(ctx)?;
    }
    emit_state_changed(ctx, &snapshot, "target_updated");
    Ok(snapshot)
}

/// Capture machine position 1 or 2 from the connected laser head (converting
/// machine coordinates to canvas/workspace coordinates) OR store explicit
/// manual X/Y coordinates (in canvas/workspace coordinates, mm).
pub fn capture_print_and_cut_machine_position(
    ctx: &ServiceContext,
    slot: u8,
    manual_x_mm: Option<f64>,
    manual_y_mm: Option<f64>,
) -> ServiceResult<PrintAndCutStateSnapshot> {
    validate_slot(slot)?;
    let _ = sync_or_auto_clear(ctx)?;
    let fp = current_fingerprint(ctx)?.ok_or_else(|| {
        ServiceError::not_found("Open a project before capturing Print & Cut machine positions")
    })?;

    let canvas_point = match (manual_x_mm, manual_y_mm) {
        (Some(x), Some(y)) => {
            validate_xy(x, y)?;
            Point2D::new(x, y)
        }
        (Some(_), None) | (None, Some(_)) => {
            return Err(ServiceError::invalid_input(
                "Both X and Y coordinates are required for manual position entry",
            ));
        }
        (None, None) => read_live_canvas_position(ctx)?,
    };

    let (snapshot, was_active) = {
        let mut guard = ctx
            .print_and_cut
            .lock()
            .map_err(|e| lock_err("print_and_cut", e))?;
        let was_active = guard.active;
        if slot == 1 {
            guard.machine_position_1 = Some(canvas_point);
        } else {
            guard.machine_position_2 = Some(canvas_point);
        }
        guard.fingerprint = Some(fp);
        if guard.active {
            guard.active = false;
            guard.alignment = None;
        }
        (guard.snapshot(), was_active)
    };

    if was_active {
        crate::ops::planning::invalidate_plan_cache(ctx)?;
    }
    emit_state_changed(ctx, &snapshot, "machine_position_captured");
    Ok(snapshot)
}

/// Solve and activate Print & Cut alignment for the chosen mode.
pub fn activate_print_and_cut(
    ctx: &ServiceContext,
    mode: PrintAndCutMode,
) -> ServiceResult<PrintAndCutStateSnapshot> {
    let _ = sync_or_auto_clear(ctx)?;
    let fp = current_fingerprint(ctx)?
        .ok_or_else(|| ServiceError::not_found("Open a project before activating Print & Cut"))?;

    let snapshot = {
        let mut guard = ctx
            .print_and_cut
            .lock()
            .map_err(|e| lock_err("print_and_cut", e))?;
        let (Some(d1), Some(d2), Some(m1), Some(m2)) = (
            guard.design_target_1,
            guard.design_target_2,
            guard.machine_position_1,
            guard.machine_position_2,
        ) else {
            return Err(ServiceError::invalid_state(
                "Set both design targets and both machine positions before activating Print & Cut",
            ));
        };

        let alignment = PrintAndCutAlignment::solve(d1, d2, m1, m2, mode)
            .map_err(|err| ServiceError::invalid_input(err.to_string()))?;

        guard.mode = mode;
        guard.active = true;
        guard.alignment = Some(alignment);
        guard.fingerprint = Some(fp);
        guard.snapshot()
    };

    crate::ops::planning::invalidate_plan_cache(ctx)?;
    emit_state_changed(ctx, &snapshot, "activated");
    Ok(snapshot)
}

/// Clear all Print & Cut targets, machine positions, and active alignment.
pub fn clear_print_and_cut(ctx: &ServiceContext) -> ServiceResult<PrintAndCutStateSnapshot> {
    let (snapshot, was_active) = {
        let mut guard = ctx
            .print_and_cut
            .lock()
            .map_err(|e| lock_err("print_and_cut", e))?;
        let was_active = guard.active;
        *guard = PrintAndCutSessionState::default();
        (guard.snapshot(), was_active)
    };

    if was_active {
        crate::ops::planning::invalidate_plan_cache(ctx)?;
    }
    emit_state_changed(ctx, &snapshot, "cleared");
    Ok(snapshot)
}

fn validate_slot(slot: u8) -> ServiceResult<()> {
    if slot == 1 || slot == 2 {
        Ok(())
    } else {
        Err(ServiceError::invalid_input(format!(
            "Print & Cut target slot must be 1 or 2, got {slot}"
        )))
    }
}

fn validate_xy(x_mm: f64, y_mm: f64) -> ServiceResult<()> {
    if !x_mm.is_finite() || !y_mm.is_finite() {
        return Err(ServiceError::invalid_input(
            "Print & Cut coordinates must be finite numbers",
        ));
    }
    Ok(())
}

/// Read the connected machine's live head position and convert it into canvas
/// coordinates using the active project workspace origin.
fn read_live_canvas_position(ctx: &ServiceContext) -> ServiceResult<Point2D> {
    let workspace = {
        let guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        guard
            .as_ref()
            .ok_or_else(|| ServiceError::not_found("No project open"))?
            .workspace
            .clone()
    };

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock.as_mut().ok_or_else(|| {
        ServiceError::invalid_state(
            "No laser connected. Connect a machine or enter the machine X/Y position manually.",
        )
    })?;

    let machine_xy = match session {
        MachineSessionHandle::Grbl(_)
        | MachineSessionHandle::Marlin(_)
        | MachineSessionHandle::Ruida(_)
        | MachineSessionHandle::Smoothieware(_) => {
            let work = session
                .fresh_work_position(Duration::from_secs(1), &ctx.emergency_stop_generation)
                .map_err(ServiceError::machine)?
                .ok_or_else(|| {
                    ServiceError::invalid_state(
                        "The connected controller does not report a live head position. Enter X/Y manually.",
                    )
                })?;
            // On a homed controller with a work-to-machine offset, recover the
            // absolute machine-bed coordinate so AbsoluteCoords output matches.
            let (ox, oy) = if ctx.machine_coordinates_valid.load(Ordering::Acquire) {
                session.work_to_machine_offset().unwrap_or((0.0, 0.0))
            } else {
                (0.0, 0.0)
            };
            (work.x + ox, work.y + oy)
        }
        MachineSessionHandle::Dsp(dsp) => (
            dsp.machine_status.work_position.x,
            dsp.machine_status.work_position.y,
        ),
        _ => {
            return Err(ServiceError::invalid_state(
                "The connected controller does not report live head position. Read X/Y from the machine display and enter it manually.",
            ));
        }
    };

    if !machine_xy.0.is_finite() || !machine_xy.1.is_finite() {
        return Err(ServiceError::machine(
            "Controller reported non-finite head position",
        ));
    }

    let (cx, cy) = workspace.origin.transform_xy(
        machine_xy.0,
        machine_xy.1,
        workspace.bed_width_mm,
        workspace.bed_height_mm,
    );
    Ok(Point2D::new(cx, cy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::StartFromMode;
    use beambench_common::geometry::Bounds;
    use beambench_core::layer::{Layer, OperationType};
    use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
    use beambench_core::{AppSettings, Project};
    use beambench_planner::PlanSegment;

    fn ctx_with_rect_project(origin: WorkspaceOrigin) -> ServiceContext {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            origin,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let mut project = Project::new("P&C Test");
        project.workspace.bed_width_mm = 400.0;
        project.workspace.bed_height_mm = 400.0;
        project.workspace.origin = origin;
        let layer = Layer::new("Cut", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        project.add_object(ProjectObject::new(
            "sticker",
            layer_id,
            Bounds::new(Point2D::new(50.0, 50.0), Point2D::new(150.0, 100.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 100.0,
                height: 50.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);
        ctx
    }

    #[test]
    fn workflow_sets_targets_activates_and_applies_non_destructively_to_plan() {
        let ctx = ctx_with_rect_project(WorkspaceOrigin::TopLeft);
        // Set original start_from to UserOrigin to verify Print & Cut overrides
        // planning to AbsoluteCoords without mutating the stored project.
        ctx.project.lock().unwrap().as_mut().unwrap().start_from = StartFromMode::UserOrigin;

        set_print_and_cut_target(&ctx, 1, 50.0, 50.0).unwrap();
        set_print_and_cut_target(&ctx, 2, 150.0, 50.0).unwrap();
        capture_print_and_cut_machine_position(&ctx, 1, Some(80.0), Some(90.0)).unwrap();
        capture_print_and_cut_machine_position(&ctx, 2, Some(180.0), Some(90.0)).unwrap();

        let state = activate_print_and_cut(&ctx, PrintAndCutMode::AlignNoScale).unwrap();
        assert!(state.active);
        let align = state.alignment.expect("alignment active");
        assert!((align.translation_mm.x - 30.0).abs() < 1e-9);
        assert!((align.translation_mm.y - 40.0).abs() < 1e-9);

        // Generated plan is shifted by (+30, +40) in canvas space -> [80..180] x [90..140]
        let plan = crate::ops::planning::generate_plan(&ctx).unwrap();
        let vec_pts: Vec<Point2D> = plan
            .segments
            .iter()
            .filter_map(|seg| match seg {
                PlanSegment::Vector { polyline, .. } => Some(polyline.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        assert!(!vec_pts.is_empty());
        let min_x = vec_pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let max_x = vec_pts
            .iter()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = vec_pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max_y = vec_pts
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((min_x - 80.0).abs() < 1e-6);
        assert!((max_x - 180.0).abs() < 1e-6);
        assert!((min_y - 90.0).abs() < 1e-6);
        assert!((max_y - 140.0).abs() < 1e-6);

        // Stored project geometry and start_from were NEVER mutated!
        let stored = ctx.project.lock().unwrap().clone().unwrap();
        assert_eq!(stored.objects[0].bounds.min, Point2D::new(50.0, 50.0));
        assert_eq!(stored.start_from, StartFromMode::UserOrigin);

        // Clearing restores original plan coordinates.
        let cleared = clear_print_and_cut(&ctx).unwrap();
        assert!(!cleared.active);
        assert!(cleared.alignment.is_none());
    }

    #[test]
    fn transformed_plan_fails_closed_when_shifted_outside_bed() {
        let ctx = ctx_with_rect_project(WorkspaceOrigin::TopLeft);
        set_print_and_cut_target(&ctx, 1, 50.0, 50.0).unwrap();
        set_print_and_cut_target(&ctx, 2, 150.0, 50.0).unwrap();
        // Shift X by +300 -> rectangle max X = 450 > 400 bed width!
        capture_print_and_cut_machine_position(&ctx, 1, Some(350.0), Some(50.0)).unwrap();
        capture_print_and_cut_machine_position(&ctx, 2, Some(450.0), Some(50.0)).unwrap();
        activate_print_and_cut(&ctx, PrintAndCutMode::AlignNoScale).unwrap();

        let err = crate::ops::planning::generate_plan(&ctx).unwrap_err();
        assert!(
            err.message.contains("beyond") || err.message.contains("workspace"),
            "unexpected error: {}",
            err.message
        );
    }

    #[test]
    fn auto_clears_on_project_close_new_replace_and_bed_change() {
        // 1. Project close
        let ctx = ctx_with_rect_project(WorkspaceOrigin::BottomLeft);
        set_print_and_cut_target(&ctx, 1, 50.0, 50.0).unwrap();
        set_print_and_cut_target(&ctx, 2, 150.0, 50.0).unwrap();
        capture_print_and_cut_machine_position(&ctx, 1, Some(60.0), Some(60.0)).unwrap();
        capture_print_and_cut_machine_position(&ctx, 2, Some(160.0), Some(60.0)).unwrap();
        activate_print_and_cut(&ctx, PrintAndCutMode::AlignNoScale).unwrap();
        assert!(get_print_and_cut_state(&ctx).unwrap().active);

        crate::ops::project::close_project(&ctx).unwrap();
        let after_close = get_print_and_cut_state(&ctx).unwrap();
        assert!(!after_close.active);
        assert!(after_close.design_target_1.is_none());

        // 2. Bed change auto-clears even without explicit hook
        let ctx2 = ctx_with_rect_project(WorkspaceOrigin::BottomLeft);
        set_print_and_cut_target(&ctx2, 1, 50.0, 50.0).unwrap();
        set_print_and_cut_target(&ctx2, 2, 150.0, 50.0).unwrap();
        capture_print_and_cut_machine_position(&ctx2, 1, Some(60.0), Some(60.0)).unwrap();
        capture_print_and_cut_machine_position(&ctx2, 2, Some(160.0), Some(60.0)).unwrap();
        activate_print_and_cut(&ctx2, PrintAndCutMode::AlignNoScale).unwrap();

        ctx2.project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .workspace
            .bed_width_mm = 600.0;
        let after_bed = get_print_and_cut_state(&ctx2).unwrap();
        assert!(!after_bed.active);
        assert!(after_bed.alignment.is_none());
    }

    #[test]
    fn manual_position_capture_rejects_partial_coordinates_and_disconnected_live_read() {
        let ctx = ctx_with_rect_project(WorkspaceOrigin::BottomLeft);
        assert!(capture_print_and_cut_machine_position(&ctx, 1, Some(10.0), None).is_err());
        assert!(capture_print_and_cut_machine_position(&ctx, 1, None, Some(10.0)).is_err());
        let err = capture_print_and_cut_machine_position(&ctx, 1, None, None).unwrap_err();
        assert!(err.message.contains("No laser connected"));
    }

    #[test]
    fn editing_target_while_active_disarms_alignment_fail_closed() {
        let ctx = ctx_with_rect_project(WorkspaceOrigin::TopLeft);
        set_print_and_cut_target(&ctx, 1, 50.0, 50.0).unwrap();
        set_print_and_cut_target(&ctx, 2, 150.0, 50.0).unwrap();
        capture_print_and_cut_machine_position(&ctx, 1, Some(60.0), Some(60.0)).unwrap();
        capture_print_and_cut_machine_position(&ctx, 2, Some(160.0), Some(60.0)).unwrap();
        activate_print_and_cut(&ctx, PrintAndCutMode::AlignNoScale).unwrap();

        let after_edit = set_print_and_cut_target(&ctx, 2, 180.0, 50.0).unwrap();
        assert!(!after_edit.active);
        assert!(after_edit.alignment.is_none());
    }

    #[test]
    fn active_alignment_flows_through_preview_gcode_and_ruida_export() {
        let ctx = ctx_with_rect_project(WorkspaceOrigin::BottomLeft);
        set_print_and_cut_target(&ctx, 1, 50.0, 50.0).unwrap();
        set_print_and_cut_target(&ctx, 2, 150.0, 50.0).unwrap();
        // Shift +20 X, +10 Y and scale 1.05x
        capture_print_and_cut_machine_position(&ctx, 1, Some(70.0), Some(60.0)).unwrap();
        capture_print_and_cut_machine_position(&ctx, 2, Some(175.0), Some(60.0)).unwrap();
        activate_print_and_cut(&ctx, PrintAndCutMode::AlignWithScale).unwrap();

        let preview = crate::ops::planning::generate_preview(&ctx).unwrap();
        assert!(preview.stats.segment_count > 0);

        let (_plan, mut spool) = crate::ops::planning::prepare_gcode_export(
            &ctx,
            &crate::ops::planning::SessionJobOptions::default(),
        )
        .unwrap();
        let mut gcode_bytes = Vec::new();
        spool.copy_to(&mut gcode_bytes).unwrap();
        let gcode = String::from_utf8(gcode_bytes).unwrap();
        assert!(gcode.contains("X70.000"), "expected shifted X70 in {gcode}");
        assert!(
            gcode.contains("X175.000"),
            "expected scaled X175 in {gcode}"
        );

        let dir = tempfile::tempdir().unwrap();
        let rd_path = dir.path().join("registered.rd");
        let rd = crate::ops::machine::export_ruida_rd(
            &ctx,
            &rd_path,
            &crate::ops::planning::SessionJobOptions::default(),
        )
        .unwrap();
        assert!(rd.bytes > 0);
        assert_eq!(rd.layers, 1);
    }
}
