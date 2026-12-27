//! Universal Pin-Point Positioning service operations.
//!
//! Captures 2 opposite corners (Rectangle) or 3–24 vertices (Polygon) from the
//! connected laser head or manual X/Y entry, validates coordinates fail-closed
//! against the active workspace bed bounds, and places a non-burning material
//! guide outline on a dedicated Tool layer (`is_tool_layer == true`,
//! `OperationType::Tool`, `output_enabled == false`) through the undoable
//! project mutation path.

use std::sync::atomic::Ordering;
use std::time::Duration;

use beambench_common::ColorTag;
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::path::{PathCommand, SubPath, VecPath};
use beambench_core::{
    Layer, LayerId, ObjectData, ObjectId, OperationType, Project, ProjectObject, WorkspaceOrigin,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;
use crate::runtime::MachineSessionHandle;

/// Minimum width and height for a 2-point rectangle boundary.
pub const MIN_RECT_EXTENT_MM: f64 = 1.0;
/// Minimum vertices for a polygon boundary.
pub const MIN_POLYGON_VERTICES: usize = 3;
/// Maximum vertices for a polygon boundary.
pub const MAX_POLYGON_VERTICES: usize = 24;
/// Minimum non-degenerate area for a polygon boundary (mm²).
pub const MIN_POLYGON_AREA_MM2: f64 = 1.0;
/// Tolerance for floating-point edge rounding on workspace boundaries.
const BED_BOUND_EPSILON_MM: f64 = 1e-6;
/// Canonical Tool 2 cyan palette color for material guide outlines.
const MATERIAL_GUIDE_TOOL_COLOR: &str = "#00D4FF";

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

/// Geometry mode for Pin-Point Positioning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinPointMode {
    Rectangle,
    Polygon,
}

/// Origin of a captured Pin-Point coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinPointSource {
    Live,
    Manual,
}

/// A validated canvas-space coordinate returned by [`capture_pin_point_position`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PinPointCoord {
    pub x_mm: f64,
    pub y_mm: f64,
    pub source: PinPointSource,
}

/// Bounding box of the placed material boundary outline in canvas coordinates (mm).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PinPointBoundaryBounds {
    pub x_mm: f64,
    pub y_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
}

/// Result returned after placing a Pin-Point material outline on the canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinPointBoundaryResult {
    pub object_id: ObjectId,
    pub layer_id: LayerId,
    pub created_layer: bool,
    pub mode: PinPointMode,
    pub point_count: usize,
    pub locked: bool,
    pub bounds: PinPointBoundaryBounds,
}

fn validate_bed_dimensions(bed_width_mm: f64, bed_height_mm: f64) -> ServiceResult<()> {
    if !bed_width_mm.is_finite()
        || !bed_height_mm.is_finite()
        || bed_width_mm <= 0.0
        || bed_height_mm <= 0.0
    {
        return Err(ServiceError::invalid_state(
            "Workspace bed dimensions must be positive finite numbers",
        ));
    }
    Ok(())
}

/// Validate a canvas-space point against `[0, bed_width_mm] x [0, bed_height_mm]`.
/// Clamps values within [`BED_BOUND_EPSILON_MM`] of an edge and fails closed on
/// non-finite or out-of-bounds coordinates.
pub fn validate_canvas_point_in_bed(
    x_mm: f64,
    y_mm: f64,
    bed_width_mm: f64,
    bed_height_mm: f64,
) -> ServiceResult<Point2D> {
    validate_bed_dimensions(bed_width_mm, bed_height_mm)?;
    if !x_mm.is_finite() || !y_mm.is_finite() {
        return Err(ServiceError::invalid_input(
            "Pin-Point coordinates must be finite numbers",
        ));
    }
    if x_mm < -BED_BOUND_EPSILON_MM
        || x_mm > bed_width_mm + BED_BOUND_EPSILON_MM
        || y_mm < -BED_BOUND_EPSILON_MM
        || y_mm > bed_height_mm + BED_BOUND_EPSILON_MM
    {
        return Err(ServiceError::invalid_input(format!(
            "Pin-Point coordinate ({x_mm:.2}, {y_mm:.2}) mm is outside the workspace bed (0..{bed_width_mm:.1} × 0..{bed_height_mm:.1} mm)"
        )));
    }
    Ok(Point2D::new(
        x_mm.clamp(0.0, bed_width_mm),
        y_mm.clamp(0.0, bed_height_mm),
    ))
}

/// Map a machine-space `(x, y)` head position into canvas-space coordinates
/// respecting `origin` (`BottomLeft`, `TopLeft`, `TopRight`) and validate it
/// against the workspace bed bounds.
pub fn map_machine_to_canvas(
    machine_x_mm: f64,
    machine_y_mm: f64,
    bed_width_mm: f64,
    bed_height_mm: f64,
    origin: WorkspaceOrigin,
) -> ServiceResult<Point2D> {
    validate_bed_dimensions(bed_width_mm, bed_height_mm)?;
    if !machine_x_mm.is_finite() || !machine_y_mm.is_finite() {
        return Err(ServiceError::machine(
            "Controller reported non-finite head position",
        ));
    }
    let (cx, cy) = origin.transform_xy(machine_x_mm, machine_y_mm, bed_width_mm, bed_height_mm);
    validate_canvas_point_in_bed(cx, cy, bed_width_mm, bed_height_mm)
}

/// Capture a single Pin-Point position from the connected laser head (mapping
/// machine coordinates to canvas coordinates using the active workspace origin
/// and bed size) OR validate explicit manual canvas `(x, y)` coordinates in mm.
pub fn capture_pin_point_position(
    ctx: &ServiceContext,
    manual_x_mm: Option<f64>,
    manual_y_mm: Option<f64>,
) -> ServiceResult<PinPointCoord> {
    let workspace = {
        let guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        guard
            .as_ref()
            .ok_or_else(|| {
                ServiceError::not_found("Open a project before capturing Pin-Point positions")
            })?
            .workspace
            .clone()
    };

    match (manual_x_mm, manual_y_mm) {
        (Some(x), Some(y)) => {
            let pt = validate_canvas_point_in_bed(
                x,
                y,
                workspace.bed_width_mm,
                workspace.bed_height_mm,
            )?;
            Ok(PinPointCoord {
                x_mm: pt.x,
                y_mm: pt.y,
                source: PinPointSource::Manual,
            })
        }
        (Some(_), None) | (None, Some(_)) => Err(ServiceError::invalid_input(
            "Both X and Y coordinates are required for manual position entry",
        )),
        (None, None) => {
            let machine_xy = read_live_machine_position(ctx)?;
            let pt = map_machine_to_canvas(
                machine_xy.0,
                machine_xy.1,
                workspace.bed_width_mm,
                workspace.bed_height_mm,
                workspace.origin,
            )?;
            Ok(PinPointCoord {
                x_mm: pt.x,
                y_mm: pt.y,
                source: PinPointSource::Live,
            })
        }
    }
}

fn read_live_machine_position(ctx: &ServiceContext) -> ServiceResult<(f64, f64)> {
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock.as_mut().ok_or_else(|| {
        ServiceError::invalid_state(
            "No laser connected. Connect a machine or enter X/Y coordinates manually.",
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

    Ok(machine_xy)
}

/// Compute unsigned area of a simple polygon using the shoelace formula (mm²).
fn polygon_area_mm2(points: &[Point2D]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum.abs()
}

fn closed_local_polygon_svg_d(points: &[Point2D], min_x: f64, min_y: f64) -> String {
    let mut commands = Vec::with_capacity(points.len() + 1);
    for (idx, pt) in points.iter().enumerate() {
        let lx = pt.x - min_x;
        let ly = pt.y - min_y;
        if idx == 0 {
            commands.push(PathCommand::MoveTo { x: lx, y: ly });
        } else {
            commands.push(PathCommand::LineTo { x: lx, y: ly });
        }
    }
    commands.push(PathCommand::Close);
    VecPath {
        subpaths: vec![SubPath {
            commands,
            closed: true,
        }],
    }
    .to_svg_d()
}

fn is_non_output_tool_layer(layer: &Layer) -> bool {
    layer.is_tool_layer
        && layer.primary_entry().operation == OperationType::Tool
        && !layer.primary_entry().output_enabled
}

fn find_or_create_material_guide_layer(project: &mut Project) -> (LayerId, Option<Layer>) {
    // Prefer an existing visible Tool 2 (cyan) non-output tool layer.
    if let Some(layer) = project.layers.iter().find(|layer| {
        is_non_output_tool_layer(layer)
            && layer.visible
            && layer
                .color_tag
                .0
                .eq_ignore_ascii_case(MATERIAL_GUIDE_TOOL_COLOR)
    }) {
        return (layer.id, None);
    }

    // Otherwise reuse any existing visible non-output tool layer.
    if let Some(layer) = project
        .layers
        .iter()
        .find(|layer| is_non_output_tool_layer(layer) && layer.visible)
    {
        return (layer.id, None);
    }

    // Create a dedicated non-output Tool layer guaranteed never to fire the laser.
    let mut layer = Layer::new_single_entry("Material Guide", OperationType::Tool);
    layer.color_tag = ColorTag(MATERIAL_GUIDE_TOOL_COLOR.to_string());
    layer.visible = true;
    layer.enabled = true;
    layer.canonicalize_tool_layer();
    let created = project.add_layer(layer).clone();
    (created.id, Some(created))
}

/// Validate captured points fail-closed, ensure a dedicated non-output Tool
/// guide layer exists, and insert the locked/unlocked material boundary outline
/// onto the canvas through the undoable project mutation path.
pub fn apply_pin_point_boundary(
    ctx: &ServiceContext,
    mode: PinPointMode,
    points: Vec<[f64; 2]>,
    label: Option<String>,
    lock_object: bool,
) -> ServiceResult<PinPointBoundaryResult> {
    ctx.atomic_edit(|| {
        let mut project_guard = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        let project = project_guard
            .as_mut()
            .ok_or_else(|| ServiceError::not_found("No project open"))?;

        let bed_w = project.workspace.bed_width_mm;
        let bed_h = project.workspace.bed_height_mm;
        validate_bed_dimensions(bed_w, bed_h)?;

        // Fail-closed count check before coordinate processing.
        match mode {
            PinPointMode::Rectangle => {
                if points.len() != 2 {
                    return Err(ServiceError::invalid_input(format!(
                        "Rectangle mode requires exactly 2 opposite corner points, got {}",
                        points.len()
                    )));
                }
            }
            PinPointMode::Polygon => {
                if !(MIN_POLYGON_VERTICES..=MAX_POLYGON_VERTICES).contains(&points.len()) {
                    return Err(ServiceError::invalid_input(format!(
                        "Polygon mode requires between {MIN_POLYGON_VERTICES} and {MAX_POLYGON_VERTICES} points, got {}",
                        points.len()
                    )));
                }
            }
        }

        let mut validated = Vec::with_capacity(points.len());
        for [x, y] in points {
            validated.push(validate_canvas_point_in_bed(x, y, bed_w, bed_h)?);
        }

        let (min_x, min_y, max_x, max_y, path_data, default_label) = match mode {
            PinPointMode::Rectangle => {
                let p0 = validated[0];
                let p1 = validated[1];
                let dx = (p1.x - p0.x).abs();
                let dy = (p1.y - p0.y).abs();
                if dx < MIN_RECT_EXTENT_MM || dy < MIN_RECT_EXTENT_MM {
                    return Err(ServiceError::invalid_input(format!(
                        "Rectangle width ({dx:.2} mm) and height ({dy:.2} mm) must each be at least {MIN_RECT_EXTENT_MM:.1} mm"
                    )));
                }
                let min_x = p0.x.min(p1.x);
                let max_x = p0.x.max(p1.x);
                let min_y = p0.y.min(p1.y);
                let max_y = p0.y.max(p1.y);
                let rect_corners = [
                    Point2D::new(min_x, min_y),
                    Point2D::new(max_x, min_y),
                    Point2D::new(max_x, max_y),
                    Point2D::new(min_x, max_y),
                ];
                let path_data = closed_local_polygon_svg_d(&rect_corners, min_x, min_y);
                (
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                    path_data,
                    "Material Outline (Rectangle)",
                )
            }
            PinPointMode::Polygon => {
                let area = polygon_area_mm2(&validated);
                if !area.is_finite() || area < MIN_POLYGON_AREA_MM2 {
                    return Err(ServiceError::invalid_input(format!(
                        "Polygon area ({area:.2} mm²) must be at least {MIN_POLYGON_AREA_MM2:.1} mm² (points cannot be collinear or degenerate)"
                    )));
                }
                let min_x = validated.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
                let max_x = validated
                    .iter()
                    .map(|p| p.x)
                    .fold(f64::NEG_INFINITY, f64::max);
                let min_y = validated.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
                let max_y = validated
                    .iter()
                    .map(|p| p.y)
                    .fold(f64::NEG_INFINITY, f64::max);
                let path_data = closed_local_polygon_svg_d(&validated, min_x, min_y);
                (
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                    path_data,
                    "Material Outline (Polygon)",
                )
            }
        };

        let resolved_label = label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_label)
            .to_string();

        // Snapshot once before mutating so Ctrl/Cmd+Z cleanly reverts both
        // object creation and any newly created Material Guide tool layer.
        ctx.push_project_undo_snapshot(project)
            .map_err(ServiceError::internal)?;

        let (layer_id, created_layer) = find_or_create_material_guide_layer(project);
        let bounds = Bounds::new(Point2D::new(min_x, min_y), Point2D::new(max_x, max_y));
        let mut obj = ProjectObject::new(
            resolved_label,
            layer_id,
            bounds,
            ObjectData::VectorPath {
                path_data,
                closed: true,
                ruler_guide_axis: None,
            },
        );
        obj.locked = lock_object;

        let added = project.add_object(obj).clone();
        let point_count = validated.len();
        drop(project_guard);

        crate::ops::planning::invalidate_plan_cache(ctx)?;
        if let Some(layer) = &created_layer {
            ctx.emit_event(
                "project.layer.added",
                json!({
                    "layer": events::layer_summary(layer),
                }),
            );
        }
        ctx.emit_event(
            "project.object.added",
            json!({
                "object": events::object_summary(&added),
            }),
        );
        ctx.emit_event(
            "project.workflow.applied",
            json!({
                "operation": "pin_point_boundary",
                "object_id": added.id.to_string(),
                "layer_id": layer_id.to_string(),
            }),
        );

        Ok(PinPointBoundaryResult {
            object_id: added.id,
            layer_id,
            created_layer: created_layer.is_some(),
            mode,
            point_count,
            locked: added.locked,
            bounds: PinPointBoundaryBounds {
                x_mm: min_x,
                y_mm: min_y,
                width_mm: max_x - min_x,
                height_mm: max_y - min_y,
            },
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::object::ShapeKind;
    use beambench_core::{AppSettings, MachineProfile};

    fn ctx_with_workspace(bed_w: f64, bed_h: f64, origin: WorkspaceOrigin) -> ServiceContext {
        let profile = MachineProfile {
            bed_width_mm: bed_w,
            bed_height_mm: bed_h,
            origin,
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let mut project = Project::new("Pin-Point Test");
        project.workspace.bed_width_mm = bed_w;
        project.workspace.bed_height_mm = bed_h;
        project.workspace.origin = origin;
        *ctx.project.lock().unwrap() = Some(project);
        ctx
    }

    #[test]
    fn rectangle_creation_builds_locked_closed_guide_on_non_output_tool_layer() {
        let ctx = ctx_with_workspace(400.0, 300.0, WorkspaceOrigin::TopLeft);

        let result = apply_pin_point_boundary(
            &ctx,
            PinPointMode::Rectangle,
            vec![[180.0, 120.0], [30.0, 20.0]],
            Some("Plywood Sheet".to_string()),
            true,
        )
        .unwrap();

        assert_eq!(result.mode, PinPointMode::Rectangle);
        assert_eq!(result.point_count, 2);
        assert!(result.locked);
        assert!(result.created_layer);
        assert!((result.bounds.x_mm - 30.0).abs() < 1e-9);
        assert!((result.bounds.y_mm - 20.0).abs() < 1e-9);
        assert!((result.bounds.width_mm - 150.0).abs() < 1e-9);
        assert!((result.bounds.height_mm - 100.0).abs() < 1e-9);

        let project = ctx.project.lock().unwrap().clone().unwrap();
        let layer = project.find_layer(result.layer_id).expect("tool layer");
        assert!(layer.is_tool_layer);
        assert_eq!(layer.primary_entry().operation, OperationType::Tool);
        assert!(!layer.primary_entry().output_enabled);
        assert_eq!(layer.primary_entry().power_percent, 0.0);

        let obj = project
            .find_object(result.object_id)
            .expect("boundary object");
        assert_eq!(obj.name, "Plywood Sheet");
        assert!(obj.locked);
        assert_eq!(obj.bounds.min, Point2D::new(30.0, 20.0));
        assert_eq!(obj.bounds.max, Point2D::new(180.0, 120.0));
        match &obj.data {
            ObjectData::VectorPath {
                path_data, closed, ..
            } => {
                assert!(*closed);
                let parsed = VecPath::parse_svg_d(path_data);
                assert_eq!(parsed.subpaths.len(), 1);
                assert!(parsed.subpaths[0].closed);
                let bbox = parsed.visual_bounds().expect("rect bounds");
                assert!((bbox.width() - 150.0).abs() < 1e-6);
                assert!((bbox.height() - 100.0).abs() < 1e-6);
            }
            other => panic!("expected VectorPath, got {other:?}"),
        }

        // Planner must NEVER emit laser segments for a project with only the guide boundary.
        let plan_err = crate::ops::planning::generate_plan(&ctx).unwrap_err();
        assert!(
            plan_err.message.to_lowercase().contains("empty")
                || plan_err.message.to_lowercase().contains("no enabled")
                || plan_err.message.to_lowercase().contains("nothing"),
            "unexpected planner error: {}",
            plan_err.message
        );
    }

    #[test]
    fn polygon_creation_reuses_tool_layer_and_supports_unlocked_option() {
        let ctx = ctx_with_workspace(400.0, 300.0, WorkspaceOrigin::BottomLeft);

        let first = apply_pin_point_boundary(
            &ctx,
            PinPointMode::Rectangle,
            vec![[10.0, 10.0], [60.0, 60.0]],
            None,
            true,
        )
        .unwrap();
        assert!(first.created_layer);

        let poly = apply_pin_point_boundary(
            &ctx,
            PinPointMode::Polygon,
            vec![
                [100.0, 50.0],
                [220.0, 60.0],
                [240.0, 160.0],
                [140.0, 190.0],
                [90.0, 110.0],
            ],
            None,
            false,
        )
        .unwrap();

        assert!(
            !poly.created_layer,
            "should reuse existing Material Guide tool layer"
        );
        assert_eq!(poly.layer_id, first.layer_id);
        assert_eq!(poly.mode, PinPointMode::Polygon);
        assert_eq!(poly.point_count, 5);
        assert!(!poly.locked);
        assert!((poly.bounds.x_mm - 90.0).abs() < 1e-9);
        assert!((poly.bounds.y_mm - 50.0).abs() < 1e-9);
        assert!((poly.bounds.width_mm - 150.0).abs() < 1e-9);
        assert!((poly.bounds.height_mm - 140.0).abs() < 1e-9);

        // Even with a real burn layer present, the guide layer contributes zero plan segments.
        {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let cut_layer = Layer::new("Cut", OperationType::Line);
            let cut_layer_id = cut_layer.id;
            project.add_layer(cut_layer);
            project.add_object(ProjectObject::new(
                "part",
                cut_layer_id,
                Bounds::new(Point2D::new(120.0, 80.0), Point2D::new(160.0, 120.0)),
                ObjectData::Shape {
                    kind: ShapeKind::Rectangle,
                    width: 40.0,
                    height: 40.0,
                    corner_radius: 0.0,
                },
            ));
        }
        let plan = crate::ops::planning::generate_plan(&ctx).unwrap();
        assert_eq!(plan.layer_order.len(), 1);
        assert_ne!(plan.layer_order[0], first.layer_id.to_string());
    }

    #[test]
    fn fail_closed_validation_rejects_bad_geometry_and_out_of_bounds_without_mutating() {
        let ctx = ctx_with_workspace(300.0, 200.0, WorkspaceOrigin::TopLeft);

        // Rectangle: wrong count
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[10.0, 10.0]],
                None,
                true
            )
            .is_err()
        );
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[10.0, 10.0], [50.0, 50.0], [80.0, 80.0]],
                None,
                true
            )
            .is_err()
        );
        // Rectangle: degenerate width/height (< 1 mm)
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[10.0, 10.0], [10.5, 50.0]],
                None,
                true
            )
            .is_err()
        );
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[10.0, 10.0], [50.0, 10.9]],
                None,
                true
            )
            .is_err()
        );
        // Rectangle: out of bounds / non-finite
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[-1.0, 10.0], [50.0, 50.0]],
                None,
                true
            )
            .is_err()
        );
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[10.0, 10.0], [301.0, 50.0]],
                None,
                true
            )
            .is_err()
        );
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Rectangle,
                vec![[f64::NAN, 10.0], [50.0, 50.0]],
                None,
                true
            )
            .is_err()
        );

        // Polygon: too few (<3) or too many (>24)
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Polygon,
                vec![[10.0, 10.0], [50.0, 50.0]],
                None,
                true
            )
            .is_err()
        );
        let too_many: Vec<[f64; 2]> = (0..25)
            .map(|i| {
                let a = (i as f64) * std::f64::consts::TAU / 25.0;
                [150.0 + 40.0 * a.cos(), 100.0 + 40.0 * a.sin()]
            })
            .collect();
        assert!(
            apply_pin_point_boundary(&ctx, PinPointMode::Polygon, too_many, None, true).is_err()
        );

        // Polygon: collinear points (zero area)
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Polygon,
                vec![[10.0, 10.0], [50.0, 50.0], [90.0, 90.0]],
                None,
                true
            )
            .is_err()
        );
        // Polygon: tiny sliver (< 1.0 mm² area)
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Polygon,
                vec![[10.0, 10.0], [11.0, 10.0], [11.0, 10.5]],
                None,
                true
            )
            .is_err()
        );
        // Polygon: out of bed bounds
        assert!(
            apply_pin_point_boundary(
                &ctx,
                PinPointMode::Polygon,
                vec![[10.0, 10.0], [100.0, 10.0], [50.0, 205.0]],
                None,
                true
            )
            .is_err()
        );

        // Fail-closed guarantee: project remains completely untouched.
        let project = ctx.project.lock().unwrap().clone().unwrap();
        assert!(project.objects.is_empty());
        assert!(project.layers.is_empty());
    }

    #[test]
    fn undo_cleanly_removes_boundary_object_and_created_tool_layer() {
        let ctx = ctx_with_workspace(400.0, 300.0, WorkspaceOrigin::TopLeft);

        let result = apply_pin_point_boundary(
            &ctx,
            PinPointMode::Polygon,
            vec![[20.0, 20.0], [120.0, 20.0], [70.0, 100.0]],
            None,
            true,
        )
        .unwrap();

        {
            let project = ctx.project.lock().unwrap().clone().unwrap();
            assert_eq!(project.objects.len(), 1);
            assert_eq!(project.layers.len(), 1);
            assert_eq!(project.objects[0].id, result.object_id);
        }

        // Undo removes both the placed boundary object and the auto-created tool layer.
        crate::ops::project::undo_project(&ctx).unwrap();
        {
            let project = ctx.project.lock().unwrap().clone().unwrap();
            assert!(project.objects.is_empty());
            assert!(project.layers.is_empty());
        }

        // Redo brings them back cleanly.
        crate::ops::project::redo_project(&ctx).unwrap();
        {
            let project = ctx.project.lock().unwrap().clone().unwrap();
            assert_eq!(project.objects.len(), 1);
            assert_eq!(project.layers.len(), 1);
            assert_eq!(project.objects[0].id, result.object_id);
            assert!(project.objects[0].locked);
        }
    }

    #[test]
    fn coordinate_mapping_respects_bottom_left_top_left_and_top_right_origins() {
        // Bed: 400 x 300 mm; machine reports (100, 60)
        let tl =
            map_machine_to_canvas(100.0, 60.0, 400.0, 300.0, WorkspaceOrigin::TopLeft).unwrap();
        assert!((tl.x - 100.0).abs() < 1e-9);
        assert!((tl.y - 60.0).abs() < 1e-9);

        // BottomLeft flips Y: canvas_y = 300 - 60 = 240
        let bl =
            map_machine_to_canvas(100.0, 60.0, 400.0, 300.0, WorkspaceOrigin::BottomLeft).unwrap();
        assert!((bl.x - 100.0).abs() < 1e-9);
        assert!((bl.y - 240.0).abs() < 1e-9);

        // TopRight flips X: canvas_x = 400 - 100 = 300
        let tr =
            map_machine_to_canvas(100.0, 60.0, 400.0, 300.0, WorkspaceOrigin::TopRight).unwrap();
        assert!((tr.x - 300.0).abs() < 1e-9);
        assert!((tr.y - 60.0).abs() < 1e-9);

        // Out-of-bounds or non-finite machine positions fail closed
        assert!(map_machine_to_canvas(-5.0, 60.0, 400.0, 300.0, WorkspaceOrigin::TopLeft).is_err());
        assert!(
            map_machine_to_canvas(410.0, 60.0, 400.0, 300.0, WorkspaceOrigin::TopRight).is_err()
        );
        assert!(
            map_machine_to_canvas(100.0, 310.0, 400.0, 300.0, WorkspaceOrigin::BottomLeft).is_err()
        );
        assert!(
            map_machine_to_canvas(f64::INFINITY, 60.0, 400.0, 300.0, WorkspaceOrigin::TopLeft)
                .is_err()
        );
    }

    #[test]
    fn manual_capture_validates_bounds_and_live_capture_rejects_disconnected() {
        let ctx = ctx_with_workspace(400.0, 300.0, WorkspaceOrigin::BottomLeft);

        let pt = capture_pin_point_position(&ctx, Some(125.5), Some(80.25)).unwrap();
        assert_eq!(pt.source, PinPointSource::Manual);
        assert!((pt.x_mm - 125.5).abs() < 1e-9);
        assert!((pt.y_mm - 80.25).abs() < 1e-9);

        // Partial manual input rejected
        assert!(capture_pin_point_position(&ctx, Some(10.0), None).is_err());
        assert!(capture_pin_point_position(&ctx, None, Some(10.0)).is_err());

        // Out-of-bounds manual input rejected
        assert!(capture_pin_point_position(&ctx, Some(-0.5), Some(10.0)).is_err());
        assert!(capture_pin_point_position(&ctx, Some(401.0), Some(10.0)).is_err());
        assert!(capture_pin_point_position(&ctx, Some(10.0), Some(301.0)).is_err());
        assert!(capture_pin_point_position(&ctx, Some(f64::NAN), Some(10.0)).is_err());

        // Disconnected live capture rejected
        let err = capture_pin_point_position(&ctx, None, None).unwrap_err();
        assert!(err.message.contains("No laser connected"));
    }
}
