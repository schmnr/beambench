//! Direct field-calibration framing/burning and center-crosshair framing for
//! connected, idle, flat BSL and JCZ galvo controllers.
//!
//! Three fail-closed primitives:
//! 1. [`galvo_burn_field_cal_pattern`]: burns a centered field-calibration test
//!    grid (outer boundary square + center axes + nominal grid ticks + top-left
//!    orientation marker) through the existing BSL or JCZ marking pipeline.
//! 2. [`galvo_frame_field_cal_pattern`]: starts laser-off continuous red-dot
//!    framing tracing the exact outer boundary square of `size_mm` centered at
//!    `(0, 0)` so the user can align their test card before burning.
//! 3. [`galvo_frame_center_crosshair`]: starts laser-off continuous red-dot
//!    framing tracing a `+` crosshair centered on either the galvo field `(0, 0)`
//!    or the active project artwork's bounding-box center, clamped cleanly within
//!    the active field bounds.

use std::sync::atomic::Ordering;

use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{JobProgress, SessionState};
use beambench_common::{AnchorPoint, ColorTag, StartFromMode};
use beambench_core::galvo::{GalvoEntrySettings, GalvoProfileSettings};
use beambench_core::{
    CutEntry, Layer, LayerRef, MachineProfile, ObjectData, OperationType, Project, ProjectObject,
    ProjectOptimization, ShapeKind, VectorSettings, Workspace,
};
use beambench_galvo::bsl::mirror::MirrorList;
use beambench_planner::{
    ExecutionPlan, OptimizationRuntime, PlanSegment, PlannerInput, build_frame_plan,
    build_plan_with_input, calculate_job_origin_bounds,
};
use serde::{Deserialize, Serialize};

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::jcz_runtime::{JczBuiltJob, JczJobInputs, build_jcz_frame_job};
use crate::ops::galvo_red_dot::{resolve_burn_source, validate_burn_params};
use crate::ops::quality_test::QualityTestLaunch;
use crate::ops::{machine, output, planning};
use crate::runtime::MachineSessionHandle;

/// Minimum allowed field-calibration pattern size in millimetres.
pub const FIELD_CAL_MIN_SIZE_MM: f64 = 20.0;
/// Maximum fraction of the active galvo field's shortest side allowed for the
/// field-calibration pattern (`size_mm <= field_min * 0.95`).
pub const FIELD_CAL_MAX_FIELD_FRACTION: f64 = 0.95;
/// Default total arm length of the center crosshair (`+`), in millimetres.
pub const CROSSHAIR_DEFAULT_ARM_MM: f64 = 20.0;
/// Maximum fraction of each field axis spanned by a center crosshair.
pub const CROSSHAIR_MAX_FIELD_FRACTION: f64 = 0.95;
/// Framing speed used for laser-off red-dot traces.
const GALVO_ALIGN_FRAME_SPEED_MM_MIN: f64 = 6000.0;

/// Target position for [`galvo_frame_center_crosshair`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrosshairTarget {
    /// Center of the active galvo field (`(0, 0)` in field-centered coordinates).
    FieldCenter,
    /// Bounding-box center of the active project's enabled artwork.
    JobCenter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnectedGalvoKind {
    Bsl,
    Jcz,
}

fn require_flat_galvo_profile(
    ctx: &ServiceContext,
    operation: &str,
) -> ServiceResult<(MachineProfile, GalvoProfileSettings)> {
    let profile = machine::active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(format!(
            "Turn off rotary mode before {operation}."
        )));
    }
    let settings = profile.galvo.clone().ok_or_else(|| {
        ServiceError::invalid_state("Select a BSL or JCZ galvo machine profile first.")
    })?;
    settings
        .validate()
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    Ok((profile, settings))
}

/// Validate `size_mm`: finite and within `20.0..=field_min * 0.95`.
pub fn validate_field_cal_size(size_mm: f64, settings: &GalvoProfileSettings) -> ServiceResult<()> {
    let field_min = settings.field_width_mm.min(settings.field_height_mm);
    let max_size = field_min * FIELD_CAL_MAX_FIELD_FRACTION;
    if !field_min.is_finite() || max_size < FIELD_CAL_MIN_SIZE_MM {
        return Err(ServiceError::invalid_input(format!(
            "The active galvo field ({:.1} × {:.1} mm) is too small for field calibration (minimum 20 mm at 95% of field).",
            settings.field_width_mm, settings.field_height_mm
        )));
    }
    if !size_mm.is_finite() || size_mm < FIELD_CAL_MIN_SIZE_MM || size_mm > max_size {
        return Err(ServiceError::invalid_input(format!(
            "Calibration grid size must be between {:.0} mm and {:.1} mm (95% of the {:.1} × {:.1} mm galvo field).",
            FIELD_CAL_MIN_SIZE_MM, max_size, settings.field_width_mm, settings.field_height_mm
        )));
    }
    Ok(())
}

/// Build the centered field-calibration test pattern (`[-half, +half] × [-half, +half]`)
/// with an outer boundary square, center X/Y axes, nominal grid ticks matching
/// `GalvoFieldCalibrationDialog`'s `n × n` grid (`9×9` or `11×11` over `200 mm`),
/// and an interior top-left orientation marker. Every path stays strictly within
/// `[cx - half, cx + half] × [cy - half, cy + half]`.
#[allow(clippy::too_many_arguments)]
pub fn build_field_cal_burn_project(
    profile: &MachineProfile,
    settings: &GalvoProfileSettings,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: f64,
    pulse_width_ns: Option<u32>,
    source_id: &str,
) -> Project {
    let mut project = Project::new("__galvo_field_cal_pattern__");
    project.workspace = Workspace {
        bed_width_mm: settings.field_width_mm,
        bed_height_mm: settings.field_height_mm,
        origin: profile.origin,
    };
    project.job_origin = AnchorPoint::Center;
    project.start_from = StartFromMode::AbsoluteCoords;
    project.optimization = ProjectOptimization::default();
    project.machine_profile_id = Some(profile.id);
    project.machine_profile_snapshot = Some(profile.snapshot());

    let mut entry = CutEntry::new(OperationType::Line);
    entry.speed_mm_min = speed_mm_s * 60.0;
    entry.power_percent = power_pct;
    entry.power_min_percent = power_pct;
    entry.vector_settings = Some(VectorSettings::default());
    entry.galvo = Some(GalvoEntrySettings {
        source_id: Some(source_id.to_owned()),
        frequency_khz: Some(frequency_khz),
        pulse_width_ns,
        ..Default::default()
    });

    let layer_id = LayerRef::new();
    project.layers = vec![Layer {
        id: layer_id,
        name: "Field Calibration Grid".to_string(),
        enabled: true,
        order_index: 0,
        color_tag: ColorTag("#000000".to_string()),
        visible: true,
        is_tool_layer: false,
        fill_opacity: 1.0,
        entries: vec![entry],
        global_passes: 1,
        focus_step_mm: 0.0,
        camera_pattern: None,
    }];

    let cx = settings.field_width_mm * 0.5;
    let cy = settings.field_height_mm * 0.5;
    let half = size_mm * 0.5;

    let add_line = |project: &mut Project, name: &str, x0: f64, y0: f64, x1: f64, y1: f64| {
        project.add_object(ProjectObject::new(
            name,
            layer_id,
            Bounds::new(
                Point2D::new(x0.min(x1), y0.min(y1)),
                Point2D::new(x0.max(x1), y0.max(y1)),
            ),
            ObjectData::VectorPath {
                path_data: format!("M {x0:.4} {y0:.4} L {x1:.4} {y1:.4}"),
                closed: false,
                ruler_guide_axis: None,
            },
        ));
    };

    // 1. Outer boundary square: corners at exact (±half, ±half) matching the
    // nominal top/bottom/left/right (`size_mm`) and diagonal (`size_mm * √2`)
    // measurement points.
    project.add_object(ProjectObject::new(
        "Field Calibration Outer Square",
        layer_id,
        Bounds::new(
            Point2D::new(cx - half, cy - half),
            Point2D::new(cx + half, cy + half),
        ),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: size_mm,
            height: size_mm,
            corner_radius: 0.0,
        },
    ));

    // 2. Center X and Y axes spanning the full outer boundary square.
    add_line(
        &mut project,
        "Field Calibration Center Axis X",
        cx - half,
        cy,
        cx + half,
        cy,
    );
    add_line(
        &mut project,
        "Field Calibration Center Axis Y",
        cx,
        cy - half,
        cx,
        cy + half,
    );

    // 3. Nominal grid division ticks along both center axes and inward along
    // all four boundary edges (9×9 up to 200 mm, 11×11 above 200 mm).
    let n: usize = if size_mm > 200.0 { 11 } else { 9 };
    let step = size_mm / (n - 1) as f64;
    let tick = (size_mm * 0.025).clamp(1.0, 2.5).min(step * 0.35);
    let mid_index = (n - 1) / 2;

    for i in 1..(n - 1) {
        let offset = -half + step * i as f64;
        if i != mid_index {
            add_line(
                &mut project,
                &format!("Field Calibration X Axis Tick {i}"),
                cx + offset,
                cy - tick,
                cx + offset,
                cy + tick,
            );
            add_line(
                &mut project,
                &format!("Field Calibration Y Axis Tick {i}"),
                cx - tick,
                cy + offset,
                cx + tick,
                cy + offset,
            );
        }
        // Inward edge ticks on top, bottom, left, and right borders.
        add_line(
            &mut project,
            &format!("Field Calibration Top Tick {i}"),
            cx + offset,
            cy - half,
            cx + offset,
            cy - half + tick,
        );
        add_line(
            &mut project,
            &format!("Field Calibration Bottom Tick {i}"),
            cx + offset,
            cy + half - tick,
            cx + offset,
            cy + half,
        );
        add_line(
            &mut project,
            &format!("Field Calibration Left Tick {i}"),
            cx - half,
            cy + offset,
            cx - half + tick,
            cy + offset,
        );
        add_line(
            &mut project,
            &format!("Field Calibration Right Tick {i}"),
            cx + half - tick,
            cy + offset,
            cx + half,
            cy + offset,
        );
    }

    // 4. Small top-left orientation marker strictly inside the top-left cell.
    let marker_cx = cx - half + 0.5 * step;
    let marker_cy = cy - half + 0.25 * step;
    let marker_half = (step * 0.1).clamp(0.4, 1.5).min(step * 0.18);
    project.add_object(ProjectObject::new(
        "Field Calibration Orientation Marker",
        layer_id,
        Bounds::new(
            Point2D::new(marker_cx - marker_half, marker_cy - marker_half),
            Point2D::new(marker_cx + marker_half, marker_cy + marker_half),
        ),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: marker_half * 2.0,
            height: marker_half * 2.0,
            corner_radius: 0.0,
        },
    ));

    project
}

/// Build the centered outer boundary square laser-off `ExecutionPlan` for
/// `size_mm` in galvo workspace coordinates.
pub fn build_field_cal_square_frame_plan(
    settings: &GalvoProfileSettings,
    size_mm: f64,
) -> ExecutionPlan {
    let cx = settings.field_width_mm * 0.5;
    let cy = settings.field_height_mm * 0.5;
    let half = size_mm * 0.5;
    let bounds = Bounds::new(
        Point2D::new(cx - half, cy - half),
        Point2D::new(cx + half, cy + half),
    );
    build_frame_plan(&bounds, 0.0, GALVO_ALIGN_FRAME_SPEED_MM_MIN)
}

/// Build a BSL [`MirrorList`] tracing the centered outer boundary square of
/// `size_mm` with the active profile's orientation and saved pointer settings.
pub fn build_bsl_field_cal_square_mirror_list(
    settings: &GalvoProfileSettings,
    size_mm: f64,
) -> ServiceResult<MirrorList> {
    validate_field_cal_size(size_mm, settings)?;
    let half = size_mm * 0.5;
    let corners = [
        Point2D::new(-half, -half),
        Point2D::new(half, -half),
        Point2D::new(half, half),
        Point2D::new(-half, half),
        Point2D::new(-half, -half),
    ];
    let outline: Vec<Point2D> = corners
        .iter()
        .map(|&p| {
            let oriented = beambench_galvo::compiler::oriented_centered_mm(p, settings);
            planning::aim_pointer(settings, oriented)
        })
        .collect();
    MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, &outline)
        .map(|list| list.with_pointer_light(settings.is_other_bsl_laser()))
        .map_err(ServiceError::invalid_input)
}

/// Build a zero-output JCZ frame job tracing the centered outer boundary square
/// of `size_mm`.
pub fn build_jcz_field_cal_square_frame_job(
    inputs: &JczJobInputs,
    size_mm: f64,
) -> ServiceResult<(JczBuiltJob, Bounds)> {
    validate_field_cal_size(size_mm, &inputs.settings)?;
    let frame_plan = build_field_cal_square_frame_plan(&inputs.settings, size_mm);
    let bounds = frame_plan.bounds;
    let built =
        build_jcz_frame_job(inputs, &frame_plan, None).map_err(ServiceError::invalid_input)?;
    Ok((built, bounds))
}

/// Resolve the crosshair center point in galvo workspace coordinates
/// (`[0..field_width_mm] × [0..field_height_mm]`).
pub fn resolve_crosshair_center(
    settings: &GalvoProfileSettings,
    project: Option<&Project>,
    target: CrosshairTarget,
) -> ServiceResult<Point2D> {
    match target {
        CrosshairTarget::FieldCenter => Ok(Point2D::new(
            settings.field_width_mm * 0.5,
            settings.field_height_mm * 0.5,
        )),
        CrosshairTarget::JobCenter => {
            let project = project.ok_or_else(|| {
                ServiceError::invalid_state(
                    "Open a project with artwork before framing the job center crosshair.",
                )
            })?;
            let bounds = calculate_job_origin_bounds(project).ok_or_else(|| {
                ServiceError::invalid_state(
                    "Add enabled artwork to the workspace before framing the job center crosshair.",
                )
            })?;
            let canvas_cx = (bounds.min.x + bounds.max.x) * 0.5;
            let canvas_cy = (bounds.min.y + bounds.max.y) * 0.5;
            let (ws_x, ws_y) = project.workspace.origin.transform_xy(
                canvas_cx,
                canvas_cy,
                project.workspace.bed_width_mm,
                project.workspace.bed_height_mm,
            );
            if !ws_x.is_finite()
                || !ws_y.is_finite()
                || ws_x < 0.0
                || ws_x > settings.field_width_mm
                || ws_y < 0.0
                || ws_y > settings.field_height_mm
            {
                return Err(ServiceError::invalid_input(
                    "The project artwork center lies outside the active galvo field.",
                ));
            }
            Ok(Point2D::new(ws_x, ws_y))
        }
    }
}

/// Compute a closed `+` crosshair tour (`C -> L -> R -> C -> T -> B -> C`,
/// consecutive duplicates removed) in workspace coordinates, clamped cleanly
/// within the active galvo field bounds.
pub fn build_crosshair_workspace_points(
    settings: &GalvoProfileSettings,
    center: Point2D,
    arm_length_mm: Option<f64>,
) -> ServiceResult<(Vec<Point2D>, Bounds)> {
    let requested_arm = arm_length_mm.unwrap_or(CROSSHAIR_DEFAULT_ARM_MM);
    if !requested_arm.is_finite() || requested_arm <= 0.0 {
        return Err(ServiceError::invalid_input(
            "Crosshair arm length must be a positive finite number in millimetres.",
        ));
    }
    if !center.x.is_finite()
        || !center.y.is_finite()
        || center.x < 0.0
        || center.x > settings.field_width_mm
        || center.y < 0.0
        || center.y > settings.field_height_mm
    {
        return Err(ServiceError::invalid_input(
            "Crosshair center lies outside the active galvo field.",
        ));
    }
    let half_x =
        (requested_arm * 0.5).min(settings.field_width_mm * (CROSSHAIR_MAX_FIELD_FRACTION * 0.5));
    let half_y =
        (requested_arm * 0.5).min(settings.field_height_mm * (CROSSHAIR_MAX_FIELD_FRACTION * 0.5));

    let x_min = (center.x - half_x).max(0.0);
    let x_max = (center.x + half_x).min(settings.field_width_mm);
    let y_min = (center.y - half_y).max(0.0);
    let y_max = (center.y + half_y).min(settings.field_height_mm);

    if x_max <= x_min || y_max <= y_min {
        return Err(ServiceError::invalid_input(
            "Crosshair arms collapsed to zero length inside the active galvo field.",
        ));
    }

    let c = center;
    let l = Point2D::new(x_min, center.y);
    let r = Point2D::new(x_max, center.y);
    let t = Point2D::new(center.x, y_min);
    let b = Point2D::new(center.x, y_max);

    let mut tour = vec![c, l, r, c, t, b, c];
    tour.dedup();
    let bounds = Bounds::new(Point2D::new(x_min, y_min), Point2D::new(x_max, y_max));
    Ok((tour, bounds))
}

/// Build a BSL [`MirrorList`] tracing a `+` crosshair centered at `center` in
/// workspace coordinates with `arm_length_mm` clamped cleanly within field bounds.
pub fn build_bsl_crosshair_mirror_list(
    settings: &GalvoProfileSettings,
    center: Point2D,
    arm_length_mm: Option<f64>,
) -> ServiceResult<MirrorList> {
    let (tour, _) = build_crosshair_workspace_points(settings, center, arm_length_mm)?;
    let outline: Vec<Point2D> = tour
        .iter()
        .map(|&p| {
            let centered = Point2D::new(
                p.x - settings.field_width_mm * 0.5,
                p.y - settings.field_height_mm * 0.5,
            );
            let oriented = beambench_galvo::compiler::oriented_centered_mm(centered, settings);
            planning::aim_pointer(settings, oriented)
        })
        .collect();
    MirrorList::preview_outline(settings.field_width_mm, settings.field_height_mm, &outline)
        .map(|list| list.with_pointer_light(settings.is_other_bsl_laser()))
        .map_err(ServiceError::invalid_input)
}

/// Build a zero-output JCZ frame job tracing a `+` crosshair centered at
/// `center` in workspace coordinates with `arm_length_mm` clamped cleanly within
/// field bounds.
pub fn build_jcz_crosshair_frame_job(
    inputs: &JczJobInputs,
    center: Point2D,
    arm_length_mm: Option<f64>,
) -> ServiceResult<(JczBuiltJob, Bounds)> {
    let (tour, bounds) = build_crosshair_workspace_points(&inputs.settings, center, arm_length_mm)?;
    let frame_plan = ExecutionPlan {
        id: uuid::Uuid::new_v4(),
        project_id: uuid::Uuid::nil(),
        revision_hash: "galvo-center-crosshair".to_string(),
        created_at: chrono::Utc::now(),
        bounds,
        total_distance_mm: 0.0,
        estimated_duration_secs: 0.1,
        segments: vec![PlanSegment::Frame {
            path: tour,
            power_percent: 0.0,
            speed_mm_min: GALVO_ALIGN_FRAME_SPEED_MM_MIN,
        }],
        layer_order: Vec::new(),
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    };
    let built =
        build_jcz_frame_job(inputs, &frame_plan, None).map_err(ServiceError::invalid_input)?;
    Ok((built, bounds))
}

fn check_connected_idle_galvo(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    settings: &GalvoProfileSettings,
    action_label: &str,
) -> ServiceResult<ConnectedGalvoKind> {
    super::galvo_io::require_done_inactive(ctx)?;
    if profile.firmware_type.eq_ignore_ascii_case("bsl") {
        super::profiles::validate_bsl_inputs(&settings.io)?;
    }
    if ctx.job.try_lock().map(|job| job.is_some()).unwrap_or(true) {
        return Err(ServiceError::conflict(format!(
            "A job or framing loop is already active. Stop it before {action_label}."
        )));
    }
    let mut session_lock = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    match session_lock.as_mut() {
        Some(MachineSessionHandle::Bsl(board)) => {
            if !profile.firmware_type.eq_ignore_ascii_case("bsl") {
                return Err(ServiceError::invalid_state(
                    "Choose the machine profile of the connected BSL galvo laser.",
                ));
            }
            if !board.can_run_job() {
                return Err(ServiceError::invalid_state(format!(
                    "Load this BSL galvo laser's lens settings before {action_label}."
                )));
            }
            board.reap_wait();
            if board.state().0 != SessionState::Ready || board.has_active_operation() {
                return Err(ServiceError::invalid_state(format!(
                    "The galvo laser must be idle before {action_label}."
                )));
            }
            Ok(ConnectedGalvoKind::Bsl)
        }
        Some(MachineSessionHandle::Jcz(jcz)) => {
            if profile.firmware_type.eq_ignore_ascii_case("bsl")
                || jcz.job_inputs().settings != *settings
            {
                return Err(ServiceError::invalid_state(
                    "Choose the machine profile of the connected JCZ galvo laser.",
                ));
            }
            if jcz.session_state() != SessionState::Ready {
                return Err(ServiceError::invalid_state(format!(
                    "The galvo laser must be idle before {action_label}."
                )));
            }
            Ok(ConnectedGalvoKind::Jcz)
        }
        Some(_) => Err(ServiceError::invalid_state(format!(
            "Connect a BSL or JCZ galvo laser before {action_label}."
        ))),
        None => Err(ServiceError::invalid_state(format!(
            "Connect a BSL or JCZ galvo laser before {action_label}."
        ))),
    }
}

/// Burn a centered field-calibration test pattern (`size_mm × size_mm` outer
/// boundary square + center axes + nominal grid ticks) on a connected, idle,
/// flat BSL or JCZ galvo laser.
pub fn galvo_burn_field_cal_pattern(
    ctx: &ServiceContext,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: Option<f64>,
    pulse_width_ns: Option<u32>,
    source_id: Option<String>,
) -> ServiceResult<JobProgress> {
    let launch = QualityTestLaunch::capture(ctx);
    launch.check(ctx)?;
    let (profile, settings) = require_flat_galvo_profile(ctx, "burning a field calibration grid")?;
    validate_field_cal_size(size_mm, &settings)?;
    let source = resolve_burn_source(&settings, source_id.as_deref())?;
    let (freq_khz, validated_pw) = validate_burn_params(
        &profile,
        source,
        speed_mm_s,
        power_pct,
        frequency_khz,
        pulse_width_ns,
    )?;
    let _kind =
        check_connected_idle_galvo(ctx, &profile, &settings, "burning the calibration grid")?;

    let project = build_field_cal_burn_project(
        &profile,
        &settings,
        size_mm,
        speed_mm_s,
        power_pct,
        freq_khz,
        validated_pw,
        &source.id,
    );
    let calibration = output::build_planner_calibration(&profile);
    let planner_input = PlannerInput::new(
        project.optimization.clone(),
        OptimizationRuntime::default(),
        calibration,
    )
    .with_row_major_ordering();
    let plan = build_plan_with_input(&project, &planner_input).map_err(|e| {
        ServiceError::invalid_state(format!("Failed to plan field calibration grid: {e}"))
    })?;

    machine::start_prepared_job(ctx, (plan, project, profile), &launch)
}

/// Start laser-off continuous red-dot framing of the centered outer boundary
/// square of `size_mm` on a connected, idle, flat BSL or JCZ galvo laser.
pub fn galvo_frame_field_cal_pattern(
    ctx: &ServiceContext,
    size_mm: f64,
    estop_generation: u64,
) -> ServiceResult<Option<JobProgress>> {
    if ctx.emergency_stop_generation.load(Ordering::Acquire) != estop_generation {
        return Err(ServiceError::invalid_state(
            "Emergency stop was triggered before framing started.",
        ));
    }
    let (profile, settings) =
        require_flat_galvo_profile(ctx, "framing the field calibration grid")?;
    super::galvo_io::require_frame_profile(&profile)?;
    validate_field_cal_size(size_mm, &settings)?;
    let kind =
        check_connected_idle_galvo(ctx, &profile, &settings, "framing the calibration grid")?;

    match kind {
        ConnectedGalvoKind::Bsl => {
            let batch = build_bsl_field_cal_square_mirror_list(&settings, size_mm)?;
            planning::start_bsl_static_frame(ctx, &profile, batch, estop_generation)?;
            Ok(None)
        }
        ConnectedGalvoKind::Jcz => {
            let inputs = {
                let session = ctx.session.try_lock().map_err(|_| {
                    ServiceError::busy(
                        "The laser is busy. Wait for the current operation to finish.",
                    )
                })?;
                match session.as_ref() {
                    Some(MachineSessionHandle::Jcz(jcz)) => jcz.job_inputs(),
                    _ => {
                        return Err(ServiceError::invalid_state(
                            "Connect a BSL or JCZ galvo laser before framing the calibration grid.",
                        ));
                    }
                }
            };
            let (built, bounds) = build_jcz_field_cal_square_frame_job(&inputs, size_mm)?;
            let progress = machine::start_jcz_static_frame(ctx, built, bounds, estop_generation)?;
            Ok(Some(progress))
        }
    }
}

/// Start laser-off continuous red-dot framing of a `+` crosshair centered on
/// either the galvo field `(0, 0)` or the active project artwork's bounding-box
/// center, on a connected, idle, flat BSL or JCZ galvo laser.
pub fn galvo_frame_center_crosshair(
    ctx: &ServiceContext,
    arm_length_mm: Option<f64>,
    target: CrosshairTarget,
    estop_generation: u64,
) -> ServiceResult<Option<JobProgress>> {
    if ctx.emergency_stop_generation.load(Ordering::Acquire) != estop_generation {
        return Err(ServiceError::invalid_state(
            "Emergency stop was triggered before framing started.",
        ));
    }
    let (profile, settings) = require_flat_galvo_profile(ctx, "framing a center crosshair")?;
    super::galvo_io::require_frame_profile(&profile)?;
    let project_snapshot = match target {
        CrosshairTarget::FieldCenter => None,
        CrosshairTarget::JobCenter => ctx
            .project
            .lock()
            .map_err(|_| ServiceError::internal("Failed to lock active project"))?
            .clone(),
    };
    let center = resolve_crosshair_center(&settings, project_snapshot.as_ref(), target)?;
    // Validate arm length and geometry before touching the controller session.
    let _ = build_crosshair_workspace_points(&settings, center, arm_length_mm)?;
    let kind = check_connected_idle_galvo(ctx, &profile, &settings, "framing a center crosshair")?;

    match kind {
        ConnectedGalvoKind::Bsl => {
            let batch = build_bsl_crosshair_mirror_list(&settings, center, arm_length_mm)?;
            planning::start_bsl_static_frame(ctx, &profile, batch, estop_generation)?;
            Ok(None)
        }
        ConnectedGalvoKind::Jcz => {
            let inputs = {
                let session = ctx.session.try_lock().map_err(|_| {
                    ServiceError::busy(
                        "The laser is busy. Wait for the current operation to finish.",
                    )
                })?;
                match session.as_ref() {
                    Some(MachineSessionHandle::Jcz(jcz)) => jcz.job_inputs(),
                    _ => {
                        return Err(ServiceError::invalid_state(
                            "Connect a BSL or JCZ galvo laser before framing a center crosshair.",
                        ));
                    }
                }
            };
            let (built, bounds) = build_jcz_crosshair_frame_job(&inputs, center, arm_length_mm)?;
            let progress = machine::start_jcz_static_frame(ctx, built, bounds, estop_generation)?;
            Ok(Some(progress))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jcz_runtime::test_support::{SharedBoard, virtual_device};
    use crate::ops::machine::{
        GalvoConnectionOptions, cancel_job, finish_framing, job_progress, tick_job,
    };
    use crate::test_support::PersistTestGuard;
    use beambench_common::JobState;
    use beambench_core::galvo::{GalvoSource, GalvoSourceKind, GalvoTiming};
    use beambench_core::{AppSettings, WorkspaceOrigin};

    fn jcz_settings(field_w: f64, field_h: f64) -> GalvoProfileSettings {
        GalvoProfileSettings {
            field_width_mm: field_w,
            field_height_mm: field_h,
            sources: vec![GalvoSource {
                id: "fiber-1".into(),
                name: "Fiber".into(),
                kind: GalvoSourceKind::Fiber,
                max_power_percent: 100.0,
                frequency_khz_min: 20.0,
                frequency_khz_max: 200.0,
                default_frequency_khz: 40.0,
                adjustable_pulse_width: true,
                pulse_widths_ns: vec![20, 60, 200],
                pwm_duty_map_percent: None,
                fiber_power_map_percent: None,
                g3_pen_pulses: None,
                g3_laser_mode: None,
                g3_mo_timing: None,
            }],
            timing: GalvoTiming::default(),
            ..GalvoProfileSettings::default()
        }
    }

    fn jcz_ctx(field_w: f64, field_h: f64) -> (ServiceContext, SharedBoard) {
        let mut profile = MachineProfile {
            bed_width_mm: field_w,
            bed_height_mm: field_h,
            firmware_type: "jcz".into(),
            frame_continuously: true,
            galvo: Some(jcz_settings(field_w, field_h)),
            ..MachineProfile::default()
        };
        let settings = AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile.clone()],
            ..AppSettings::default()
        };
        let ctx = ServiceContext::with_settings(settings);
        let board = SharedBoard::new();
        let options = GalvoConnectionOptions {
            source_kind: Some(GalvoSourceKind::Fiber),
            first_use_acknowledged: true,
            ..GalvoConnectionOptions::default()
        };
        let galvo = profile.galvo.take().unwrap();
        machine::connect_jcz_for_test(&ctx, board.clone(), virtual_device(), galvo, &options)
            .unwrap();
        (ctx, board)
    }

    fn project_with_rect(
        bed_w: f64,
        bed_h: f64,
        origin: WorkspaceOrigin,
        min_x: f64,
        min_y: f64,
        w: f64,
        h: f64,
    ) -> Project {
        let mut project = Project::new("test");
        project.workspace = Workspace {
            bed_width_mm: bed_w,
            bed_height_mm: bed_h,
            origin,
        };
        let layer_id = LayerRef::new();
        project.layers.push(Layer {
            id: layer_id,
            name: "Cut".to_string(),
            enabled: true,
            order_index: 0,
            color_tag: ColorTag("#000000".to_string()),
            visible: true,
            is_tool_layer: false,
            fill_opacity: 1.0,
            entries: vec![CutEntry::new(OperationType::Line)],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        });
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(
                Point2D::new(min_x, min_y),
                Point2D::new(min_x + w, min_y + h),
            ),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: w,
                height: h,
                corner_radius: 0.0,
            },
        ));
        project
    }

    #[test]
    fn validates_field_cal_size_bounds_fail_closed() {
        let settings = jcz_settings(110.0, 110.0);
        // 95% of 110 mm = 104.5 mm
        assert!(validate_field_cal_size(20.0, &settings).is_ok());
        assert!(validate_field_cal_size(99.0, &settings).is_ok());
        assert!(validate_field_cal_size(104.5, &settings).is_ok());

        for bad in [f64::NAN, f64::INFINITY, -20.0, 0.0, 19.99, 104.51, 110.0] {
            assert!(
                validate_field_cal_size(bad, &settings).is_err(),
                "expected size {bad} to fail"
            );
        }

        // Rectangular 80 × 150 mm field: 95% of min(80, 150) = 76.0 mm.
        let rect = jcz_settings(80.0, 150.0);
        assert!(validate_field_cal_size(76.0, &rect).is_ok());
        assert!(validate_field_cal_size(76.1, &rect).is_err());
    }

    #[test]
    fn field_cal_burn_project_geometry_stays_strictly_within_size_mm_bounds() {
        let settings = jcz_settings(110.0, 110.0);
        let profile = MachineProfile {
            bed_width_mm: 110.0,
            bed_height_mm: 110.0,
            firmware_type: "jcz".into(),
            galvo: Some(settings.clone()),
            ..MachineProfile::default()
        };
        for size_mm in [20.0, 99.0, 104.5] {
            let project = build_field_cal_burn_project(
                &profile,
                &settings,
                size_mm,
                1000.0,
                20.0,
                40.0,
                Some(60),
                "fiber-1",
            );
            assert!(project.objects.len() > 10);
            let cx = 55.0;
            let cy = 55.0;
            let half = size_mm * 0.5;
            let overall = project
                .objects
                .iter()
                .map(|o| o.bounds)
                .reduce(|a, b| a.union(&b))
                .unwrap();
            assert!((overall.min.x - (cx - half)).abs() < 1e-6);
            assert!((overall.max.x - (cx + half)).abs() < 1e-6);
            assert!((overall.min.y - (cy - half)).abs() < 1e-6);
            assert!((overall.max.y - (cy + half)).abs() < 1e-6);

            // Must plan cleanly without any out-of-bounds failures.
            let calibration = output::build_planner_calibration(&profile);
            let planner_input = PlannerInput::new(
                project.optimization.clone(),
                OptimizationRuntime::default(),
                calibration,
            )
            .with_row_major_ordering();
            let plan = build_plan_with_input(&project, &planner_input).unwrap();
            assert!(!plan.segments.is_empty());
        }
    }

    #[test]
    fn bsl_field_cal_square_and_crosshair_math_and_clamping() {
        let mut settings = jcz_settings(110.0, 110.0);
        // Centered 90 mm square -> corners at ±45 mm.
        let sq = build_bsl_field_cal_square_mirror_list(&settings, 90.0).unwrap();
        let pts = sq.destinations();
        let min_x = pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let max_x = pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max_y = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((min_x - (-45.0)).abs() < 1e-6);
        assert!((max_x - 45.0).abs() < 1e-6);
        assert!((min_y - (-45.0)).abs() < 1e-6);
        assert!((max_y - 45.0).abs() < 1e-6);

        // Crosshair at field center with default 20 mm arms -> ±10 mm along X and Y.
        let center =
            resolve_crosshair_center(&settings, None, CrosshairTarget::FieldCenter).unwrap();
        assert_eq!(center, Point2D::new(55.0, 55.0));
        let (tour, bounds) = build_crosshair_workspace_points(&settings, center, None).unwrap();
        assert_eq!(tour.first(), tour.last());
        assert!(tour.len() >= 4);
        assert!((bounds.min.x - 45.0).abs() < 1e-6);
        assert!((bounds.max.x - 65.0).abs() < 1e-6);
        assert!((bounds.min.y - 45.0).abs() < 1e-6);
        assert!((bounds.max.y - 65.0).abs() < 1e-6);
        // Every segment in the tour is strictly horizontal or strictly vertical (no diagonals).
        for seg in tour.windows(2) {
            let dx = (seg[1].x - seg[0].x).abs();
            let dy = (seg[1].y - seg[0].y).abs();
            assert!(
                dx < 1e-9 || dy < 1e-9,
                "diagonal segment in crosshair: {seg:?}"
            );
        }

        // Crosshair near edge clamps cleanly inside [0, W] × [0, H].
        let near_edge = Point2D::new(3.0, 108.0);
        let (edge_tour, edge_bounds) =
            build_crosshair_workspace_points(&settings, near_edge, Some(20.0)).unwrap();
        assert_eq!(edge_tour.first(), edge_tour.last());
        assert!((edge_bounds.min.x - 0.0).abs() < 1e-6);
        assert!((edge_bounds.max.x - 13.0).abs() < 1e-6);
        assert!((edge_bounds.min.y - 98.0).abs() < 1e-6);
        assert!((edge_bounds.max.y - 110.0).abs() < 1e-6);

        // Oversized arm length clamps cleanly to 95% of active field.
        let (_, big_bounds) =
            build_crosshair_workspace_points(&settings, center, Some(500.0)).unwrap();
        assert!((big_bounds.width() - 110.0 * 0.95).abs() < 1e-6);
        assert!((big_bounds.height() - 110.0 * 0.95).abs() < 1e-6);

        // Invalid arm lengths fail closed.
        for bad in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            assert!(build_crosshair_workspace_points(&settings, center, Some(bad)).is_err());
        }

        // BSL crosshair mirror list respects pointer offset and stays inside field.
        settings.pointer_offset_x_mm = 1.5;
        settings.pointer_offset_y_mm = -2.0;
        let bsl_cross = build_bsl_crosshair_mirror_list(&settings, center, Some(20.0)).unwrap();
        let cpts = bsl_cross.destinations();
        let cmin_x = cpts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let cmax_x = cpts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        assert!((cmin_x - (-11.5)).abs() < 1e-6);
        assert!((cmax_x - 8.5).abs() < 1e-6);
    }

    #[test]
    fn resolves_job_center_and_rejects_empty_or_out_of_field_projects() {
        let settings = jcz_settings(110.0, 110.0);
        // No project -> fail closed.
        assert!(resolve_crosshair_center(&settings, None, CrosshairTarget::JobCenter).is_err());

        // Empty project -> fail closed.
        let empty = Project::new("empty");
        assert!(
            resolve_crosshair_center(&settings, Some(&empty), CrosshairTarget::JobCenter).is_err()
        );

        // Valid artwork centered at (30, 40) with top-left origin.
        let proj = project_with_rect(
            110.0,
            110.0,
            WorkspaceOrigin::TopLeft,
            20.0,
            30.0,
            20.0,
            20.0,
        );
        let center =
            resolve_crosshair_center(&settings, Some(&proj), CrosshairTarget::JobCenter).unwrap();
        assert!((center.x - 30.0).abs() < 1e-6);
        assert!((center.y - 40.0).abs() < 1e-6);

        // Artwork center outside galvo field -> fail closed.
        let outside = project_with_rect(
            200.0,
            200.0,
            WorkspaceOrigin::TopLeft,
            150.0,
            150.0,
            20.0,
            20.0,
        );
        assert!(
            resolve_crosshair_center(&settings, Some(&outside), CrosshairTarget::JobCenter)
                .is_err()
        );
    }

    #[test]
    fn rejects_disconnected_non_galvo_and_rotary_states_fail_closed() {
        let _guard = PersistTestGuard::new();
        // Disconnected GRBL profile.
        let grbl_profile = MachineProfile::default();
        let ctx = ServiceContext::with_settings(AppSettings {
            active_profile_id: Some(grbl_profile.id),
            machine_profiles: vec![grbl_profile],
            ..AppSettings::default()
        });
        let estop = ctx.emergency_stop_generation.load(Ordering::Acquire);
        assert!(galvo_burn_field_cal_pattern(&ctx, 80.0, 1000.0, 20.0, None, None, None).is_err());
        assert!(galvo_frame_field_cal_pattern(&ctx, 80.0, estop).is_err());
        assert!(
            galvo_frame_center_crosshair(&ctx, Some(20.0), CrosshairTarget::FieldCenter, estop)
                .is_err()
        );

        // Connected JCZ with rotary enabled -> all three fail closed.
        let (ctx, _board) = jcz_ctx(110.0, 110.0);
        ctx.settings.lock().unwrap().machine_profiles[0].rotary_enabled = true;
        let estop = ctx.emergency_stop_generation.load(Ordering::Acquire);
        assert!(galvo_burn_field_cal_pattern(&ctx, 80.0, 1000.0, 20.0, None, None, None).is_err());
        assert!(galvo_frame_field_cal_pattern(&ctx, 80.0, estop).is_err());
        assert!(
            galvo_frame_center_crosshair(&ctx, Some(20.0), CrosshairTarget::FieldCenter, estop)
                .is_err()
        );
    }

    #[test]
    fn jcz_frames_and_burns_field_cal_pattern_and_frames_center_crosshair() {
        let _guard = PersistTestGuard::new();
        let (ctx, board) = jcz_ctx(110.0, 110.0);
        let estop = ctx.emergency_stop_generation.load(Ordering::Acquire);

        // 1. Frame field-cal outer boundary square (99 mm).
        let frame_progress = galvo_frame_field_cal_pattern(&ctx, 99.0, estop)
            .unwrap()
            .expect("JCZ frame returns JobProgress");
        let frame_id = frame_progress
            .continuous_frame
            .as_ref()
            .expect("continuous frame active")
            .id;

        // While framing is active, burning or starting another frame fails closed.
        assert!(
            galvo_burn_field_cal_pattern(&ctx, 99.0, 1000.0, 20.0, Some(40.0), None, None).is_err()
        );
        assert!(
            galvo_frame_center_crosshair(&ctx, Some(20.0), CrosshairTarget::FieldCenter, estop)
                .is_err()
        );

        // Step a few ticks, verify laser stayed off during framing, then stop cleanly.
        for _ in 0..30 {
            let _ = job_progress(&ctx).unwrap();
        }
        assert!(
            board.with(|b| b.marks().is_empty()),
            "field-cal framing must never emit marks"
        );
        finish_framing(&ctx, frame_id).unwrap();
        cancel_job(&ctx).unwrap();
        assert!(job_progress(&ctx).unwrap().is_none());

        // 2. Burn field-cal pattern (99 mm) and verify actual marks emitted.
        let burn_progress = galvo_burn_field_cal_pattern(
            &ctx,
            99.0,
            1000.0,
            20.0,
            Some(40.0),
            Some(60),
            Some("fiber-1".into()),
        )
        .unwrap();
        assert_ne!(burn_progress.state, JobState::Failed);
        for _ in 0..20_000 {
            match tick_job(&ctx).unwrap() {
                Some(p) if p.state == JobState::Completed => break,
                Some(p) if matches!(p.state, JobState::Failed | JobState::Cancelled) => {
                    panic!("unexpected burn state: {:?}", p.state);
                }
                _ => {}
            }
        }
        assert!(
            !board.with(|b| b.marks().is_empty()),
            "field-cal burn must emit marks"
        );
        let marks_after_burn = board.with(|b| b.marks().len());

        // 3. Frame center crosshair at job_center with active artwork.
        *ctx.project.lock().unwrap() = Some(project_with_rect(
            110.0,
            110.0,
            WorkspaceOrigin::TopLeft,
            35.0,
            40.0,
            20.0,
            20.0,
        ));
        let cross_progress =
            galvo_frame_center_crosshair(&ctx, Some(24.0), CrosshairTarget::JobCenter, estop)
                .unwrap()
                .expect("JCZ crosshair returns JobProgress");
        let cross_frame_id = cross_progress
            .continuous_frame
            .as_ref()
            .expect("continuous frame active")
            .id;
        for _ in 0..30 {
            let _ = job_progress(&ctx).unwrap();
        }
        assert_eq!(
            board.with(|b| b.marks().len()),
            marks_after_burn,
            "crosshair framing must never emit marks"
        );
        finish_framing(&ctx, cross_frame_id).unwrap();
        cancel_job(&ctx).unwrap();
        assert!(job_progress(&ctx).unwrap().is_none());
    }
}
