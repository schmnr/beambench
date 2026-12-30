//! Guided Galvo Red-Dot Alignment Wizard operations for connected, idle BSL
//! and JCZ galvo controllers.
//!
//! Two fail-closed primitives power the 4-step workflow:
//! 1. [`galvo_burn_red_dot_test_square`]: burns a centered reference square
//!    (`[-half, +half] × [-half, +half]`) with a small center crosshair through
//!    the existing BSL or JCZ marking pipeline.
//! 2. [`galvo_frame_red_dot_test_square`]: starts or live-updates a laser-off
//!    continuous red-dot framing loop tracing the exact same centered square
//!    with candidate `(offset_mm, scale_pct)` pointer parameters applied.

use std::sync::atomic::Ordering;

use beambench_common::StartFromMode;
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{JobProgress, SessionState};
use beambench_common::{AnchorPoint, ColorTag};
use beambench_core::galvo::{
    GalvoEntrySettings, GalvoProfileSettings, GalvoSource, POINTER_OFFSET_MAX_MM,
    POINTER_SCALE_PCT_RANGE,
};
use beambench_core::{
    CutEntry, Layer, LayerRef, MachineProfile, ObjectData, OperationType, Project, ProjectObject,
    ProjectOptimization, ShapeKind, VectorSettings, Workspace,
};
use beambench_galvo::bsl::mirror::MirrorList;
use beambench_planner::{
    ExecutionPlan, OptimizationRuntime, PlannerInput, build_frame_plan, build_plan_with_input,
};

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::jcz_runtime::{JczBuiltJob, JczJobInputs, build_jcz_frame_job};
use crate::ops::quality_test::QualityTestLaunch;
use crate::ops::{machine, output, planning};
use crate::runtime::MachineSessionHandle;

/// Minimum allowed test square size in millimetres.
pub const RED_DOT_SQUARE_MIN_MM: f64 = 10.0;
/// Maximum allowed test square size in millimetres.
pub const RED_DOT_SQUARE_MAX_MM: f64 = 80.0;
/// Maximum fraction of the active galvo field allowed for the test square.
pub const RED_DOT_SQUARE_FIELD_FRACTION: f64 = 0.9;
/// Minimum allowed burn speed in mm/s.
pub const RED_DOT_BURN_MIN_SPEED_MM_S: f64 = 1.0;
/// Maximum allowed burn speed in mm/s.
pub const RED_DOT_BURN_MAX_SPEED_MM_S: f64 = 10_000.0;
/// Framing speed used for the laser-off red-dot square trace.
const RED_DOT_FRAME_SPEED_MM_MIN: f64 = 6000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnectedGalvoKind {
    Bsl,
    Jcz,
}

/// Validate `size_mm`: finite, in `10.0..=80.0`, and strictly within 90% of
/// both axes of the active galvo field.
pub fn validate_red_dot_square_size(
    size_mm: f64,
    settings: &GalvoProfileSettings,
) -> ServiceResult<()> {
    if !size_mm.is_finite() || !(RED_DOT_SQUARE_MIN_MM..=RED_DOT_SQUARE_MAX_MM).contains(&size_mm) {
        return Err(ServiceError::invalid_input(
            "Test square size must be between 10 mm and 80 mm.",
        ));
    }
    let max_width = settings.field_width_mm * RED_DOT_SQUARE_FIELD_FRACTION;
    let max_height = settings.field_height_mm * RED_DOT_SQUARE_FIELD_FRACTION;
    if size_mm > max_width || size_mm > max_height {
        return Err(ServiceError::invalid_input(format!(
            "Test square size ({size_mm:.1} mm) exceeds 90% of the active galvo field ({:.1} × {:.1} mm).",
            settings.field_width_mm, settings.field_height_mm
        )));
    }
    Ok(())
}

/// Validate candidate pointer offset (`±25 mm`) and scale (`50..=150%`).
pub fn validate_red_dot_pointer(offset_mm: [f64; 2], scale_pct: [f64; 2]) -> ServiceResult<()> {
    if !offset_mm
        .iter()
        .all(|n| n.is_finite() && (-POINTER_OFFSET_MAX_MM..=POINTER_OFFSET_MAX_MM).contains(n))
    {
        return Err(ServiceError::invalid_input(
            "The framing pointer offset must be within ±25 mm on each axis.",
        ));
    }
    if !scale_pct
        .iter()
        .all(|n| n.is_finite() && POINTER_SCALE_PCT_RANGE.contains(n))
    {
        return Err(ServiceError::invalid_input(
            "The framing pointer scale must be between 50% and 150%.",
        ));
    }
    Ok(())
}

pub(crate) fn resolve_burn_source<'a>(
    settings: &'a GalvoProfileSettings,
    source_id: Option<&str>,
) -> ServiceResult<&'a GalvoSource> {
    if let Some(id) = source_id.filter(|s| !s.trim().is_empty()) {
        settings
            .sources
            .iter()
            .find(|source| source.id == id)
            .ok_or_else(|| {
                ServiceError::invalid_input(format!(
                    "Laser source '{id}' was not found on the active galvo profile."
                ))
            })
    } else {
        settings.sources.first().ok_or_else(|| {
            ServiceError::invalid_state("The active galvo profile has no configured laser sources.")
        })
    }
}

pub(crate) fn validate_burn_params(
    profile: &MachineProfile,
    source: &GalvoSource,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: Option<f64>,
    pulse_width_ns: Option<u32>,
) -> ServiceResult<(f64, Option<u32>)> {
    if !speed_mm_s.is_finite()
        || !(RED_DOT_BURN_MIN_SPEED_MM_S..=RED_DOT_BURN_MAX_SPEED_MM_S).contains(&speed_mm_s)
    {
        return Err(ServiceError::invalid_input(
            "Test square burn speed must be between 1 and 10,000 mm/s.",
        ));
    }
    let max_power = profile
        .max_power_percent
        .min(source.max_power_percent)
        .min(100.0);
    if !power_pct.is_finite() || power_pct <= 0.0 || power_pct > max_power {
        return Err(ServiceError::invalid_input(format!(
            "Test square power must be greater than 0% and at most {max_power:.1}%."
        )));
    }
    let freq = frequency_khz.unwrap_or(source.default_frequency_khz);
    if !freq.is_finite() || freq < source.frequency_khz_min || freq > source.frequency_khz_max {
        return Err(ServiceError::invalid_input(format!(
            "Frequency must be between {:.1} and {:.1} kHz for source '{}'.",
            source.frequency_khz_min, source.frequency_khz_max, source.name
        )));
    }
    let supports_pulse_width = source.adjustable_pulse_width || !source.pulse_widths_ns.is_empty();
    let validated_pw = match pulse_width_ns {
        Some(pw) => {
            if !supports_pulse_width {
                return Err(ServiceError::invalid_input(format!(
                    "Source '{}' does not support adjustable pulse width.",
                    source.name
                )));
            }
            if pw == 0 {
                return Err(ServiceError::invalid_input(
                    "Pulse width must be a positive number of nanoseconds.",
                ));
            }
            let period_ns = 1_000_000.0 / freq;
            if f64::from(pw) >= period_ns {
                return Err(ServiceError::invalid_input(format!(
                    "Pulse width ({pw} ns) must be shorter than the pulse period ({period_ns:.0} ns at {freq:.1} kHz)."
                )));
            }
            if !source.adjustable_pulse_width
                && !source.pulse_widths_ns.is_empty()
                && !source.pulse_widths_ns.contains(&pw)
            {
                return Err(ServiceError::invalid_input(format!(
                    "Pulse width {pw} ns is not in the supported preset list for source '{}'.",
                    source.name
                )));
            }
            Some(pw)
        }
        None => None,
    };
    Ok((freq, validated_pw))
}

fn require_flat_galvo_profile(
    ctx: &ServiceContext,
) -> ServiceResult<(MachineProfile, GalvoProfileSettings)> {
    super::galvo_io::require_done_inactive(ctx)?;
    let profile = machine::active_profile(ctx)?;
    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(
            "Turn off rotary mode before running red-dot alignment.",
        ));
    }
    let settings = profile.galvo.clone().ok_or_else(|| {
        ServiceError::invalid_state("Select a BSL or JCZ galvo machine profile first.")
    })?;
    settings
        .validate()
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    if profile.firmware_type.eq_ignore_ascii_case("bsl") {
        super::profiles::validate_bsl_inputs(&settings.io)?;
    }
    Ok((profile, settings))
}

/// Build the centered square (`[-half, +half] × [-half, +half]`) plus a clean
/// interior center crosshair as a transient in-memory `Project`.
#[allow(clippy::too_many_arguments)]
pub fn build_red_dot_test_project(
    profile: &MachineProfile,
    settings: &GalvoProfileSettings,
    size_mm: f64,
    speed_mm_s: f64,
    power_pct: f64,
    frequency_khz: f64,
    pulse_width_ns: Option<u32>,
    source_id: &str,
) -> Project {
    let mut project = Project::new("__galvo_red_dot_test_square__");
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
        name: "Red-Dot Test Square".to_string(),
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
    let cross = (size_mm * 0.1).clamp(1.5, 4.0);

    project.add_object(ProjectObject::new(
        "Red-Dot Reference Square",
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
    project.add_object(ProjectObject::new(
        "Red-Dot Center Crosshair X",
        layer_id,
        Bounds::new(Point2D::new(cx - cross, cy), Point2D::new(cx + cross, cy)),
        ObjectData::VectorPath {
            path_data: format!(
                "M {:.4} {:.4} L {:.4} {:.4}",
                cx - cross,
                cy,
                cx + cross,
                cy
            ),
            closed: false,
            ruler_guide_axis: None,
        },
    ));
    project.add_object(ProjectObject::new(
        "Red-Dot Center Crosshair Y",
        layer_id,
        Bounds::new(Point2D::new(cx, cy - cross), Point2D::new(cx, cy + cross)),
        ObjectData::VectorPath {
            path_data: format!(
                "M {:.4} {:.4} L {:.4} {:.4}",
                cx,
                cy - cross,
                cx,
                cy + cross
            ),
            closed: false,
            ruler_guide_axis: None,
        },
    ));

    project
}

/// Build the centered square laser-off `ExecutionPlan` in galvo field
/// coordinates (`[cx - half, cx + half] × [cy - half, cy + half]`).
pub fn build_red_dot_square_frame_plan(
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
    build_frame_plan(&bounds, 0.0, RED_DOT_FRAME_SPEED_MM_MIN)
}

/// Build the BSL `MirrorList` tracing the centered square of `size_mm` with
/// candidate `(offset_mm, scale_pct)` applied in field coordinates.
pub fn build_bsl_red_dot_square_mirror_list(
    settings: &GalvoProfileSettings,
    size_mm: f64,
    offset_mm: [f64; 2],
    scale_pct: [f64; 2],
) -> ServiceResult<MirrorList> {
    validate_red_dot_square_size(size_mm, settings)?;
    validate_red_dot_pointer(offset_mm, scale_pct)?;
    let mut candidate = settings.clone();
    candidate.pointer_offset_x_mm = offset_mm[0];
    candidate.pointer_offset_y_mm = offset_mm[1];
    candidate.pointer_scale_x_pct = scale_pct[0];
    candidate.pointer_scale_y_pct = scale_pct[1];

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
            let oriented = beambench_galvo::compiler::oriented_centered_mm(p, &candidate);
            planning::aim_pointer(&candidate, oriented)
        })
        .collect();
    MirrorList::preview_outline(
        candidate.field_width_mm,
        candidate.field_height_mm,
        &outline,
    )
    .map(|list| list.with_pointer_light(candidate.is_other_bsl_laser()))
    .map_err(ServiceError::invalid_input)
}

/// Build a zero-output JCZ frame job tracing the centered square of `size_mm`
/// with candidate `(offset_mm, scale_pct)` applied.
pub fn build_jcz_red_dot_square_frame_job(
    inputs: &JczJobInputs,
    size_mm: f64,
    offset_mm: [f64; 2],
    scale_pct: [f64; 2],
) -> ServiceResult<(JczBuiltJob, Bounds)> {
    validate_red_dot_square_size(size_mm, &inputs.settings)?;
    validate_red_dot_pointer(offset_mm, scale_pct)?;
    let mut candidate = inputs.clone();
    candidate.settings.pointer_offset_x_mm = offset_mm[0];
    candidate.settings.pointer_offset_y_mm = offset_mm[1];
    candidate.settings.pointer_scale_x_pct = scale_pct[0];
    candidate.settings.pointer_scale_y_pct = scale_pct[1];

    let frame_plan = build_red_dot_square_frame_plan(&candidate.settings, size_mm);
    let bounds = frame_plan.bounds;
    let built =
        build_jcz_frame_job(&candidate, &frame_plan, None).map_err(ServiceError::invalid_input)?;
    Ok((built, bounds))
}

fn check_connected_galvo_for_burn(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    settings: &GalvoProfileSettings,
) -> ServiceResult<ConnectedGalvoKind> {
    if ctx.job.try_lock().map(|job| job.is_some()).unwrap_or(true) {
        return Err(ServiceError::conflict(
            "A job or framing loop is already active. Stop it before burning the test square.",
        ));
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
                return Err(ServiceError::invalid_state(
                    "Load this BSL galvo laser's lens settings before burning a test square.",
                ));
            }
            board.reap_wait();
            if board.state().0 != SessionState::Ready || board.has_active_operation() {
                return Err(ServiceError::invalid_state(
                    "The galvo laser must be idle before burning the test square.",
                ));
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
                return Err(ServiceError::invalid_state(
                    "The galvo laser must be idle before burning the test square.",
                ));
            }
            Ok(ConnectedGalvoKind::Jcz)
        }
        Some(_) => Err(ServiceError::invalid_state(
            "Red-dot alignment requires a connected BSL or JCZ galvo laser.",
        )),
        None => Err(ServiceError::invalid_state(
            "Connect a BSL or JCZ galvo laser before burning the test square.",
        )),
    }
}

/// Burn a centered reference square (`[-half, +half] × [-half, +half]`) on a
/// connected, idle BSL or JCZ galvo laser using the existing marking pipeline.
pub fn galvo_burn_red_dot_test_square(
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
    let (profile, settings) = require_flat_galvo_profile(ctx)?;
    validate_red_dot_square_size(size_mm, &settings)?;
    let source = resolve_burn_source(&settings, source_id.as_deref())?;
    let (freq_khz, validated_pw) = validate_burn_params(
        &profile,
        source,
        speed_mm_s,
        power_pct,
        frequency_khz,
        pulse_width_ns,
    )?;
    let _board = check_connected_galvo_for_burn(ctx, &profile, &settings)?;

    let project = build_red_dot_test_project(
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
        ServiceError::invalid_state(format!("Failed to plan red-dot test square: {e}"))
    })?;

    machine::start_prepared_job(ctx, (plan, project, profile), &launch)
}

/// Start (or live-update) a laser-off continuous red-dot framing loop tracing
/// the centered square of `size_mm` with candidate `(offset_mm, scale_pct)`
/// applied on a connected BSL or JCZ galvo laser.
pub fn galvo_frame_red_dot_test_square(
    ctx: &ServiceContext,
    size_mm: f64,
    offset_mm: [f64; 2],
    scale_pct: [f64; 2],
    estop_generation: u64,
) -> ServiceResult<Option<JobProgress>> {
    if ctx.emergency_stop_generation.load(Ordering::Acquire) != estop_generation {
        return Err(ServiceError::invalid_state(
            "Emergency stop was triggered before framing started.",
        ));
    }
    let (profile, settings) = require_flat_galvo_profile(ctx)?;
    super::galvo_io::require_frame_profile(&profile)?;
    validate_red_dot_square_size(size_mm, &settings)?;
    validate_red_dot_pointer(offset_mm, scale_pct)?;

    enum SessionTarget {
        Bsl,
        Jcz(Box<JczJobInputs>),
    }

    let target = {
        let session = ctx.session.try_lock().map_err(|_| {
            ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
        })?;
        match session.as_ref() {
            Some(MachineSessionHandle::Bsl(board)) => {
                if !profile.firmware_type.eq_ignore_ascii_case("bsl") {
                    return Err(ServiceError::invalid_state(
                        "Choose the machine profile of the connected BSL galvo laser.",
                    ));
                }
                if !board.can_run_job() {
                    return Err(ServiceError::invalid_state(
                        "Load this BSL galvo laser's lens settings before framing.",
                    ));
                }
                SessionTarget::Bsl
            }
            Some(MachineSessionHandle::Jcz(jcz)) => {
                if profile.firmware_type.eq_ignore_ascii_case("bsl")
                    || jcz.job_inputs().settings != settings
                {
                    return Err(ServiceError::invalid_state(
                        "Choose the machine profile of the connected JCZ galvo laser.",
                    ));
                }
                SessionTarget::Jcz(Box::new(jcz.job_inputs()))
            }
            Some(_) => {
                return Err(ServiceError::invalid_state(
                    "Red-dot alignment framing requires a connected BSL or JCZ galvo laser.",
                ));
            }
            None => {
                return Err(ServiceError::invalid_state(
                    "Connect a BSL or JCZ galvo laser before framing.",
                ));
            }
        }
    };

    match target {
        SessionTarget::Bsl => {
            let batch =
                build_bsl_red_dot_square_mirror_list(&settings, size_mm, offset_mm, scale_pct)?;
            planning::start_or_update_bsl_red_dot_frame(ctx, &profile, batch, estop_generation)?;
            Ok(None)
        }
        SessionTarget::Jcz(inputs) => {
            let (built, bounds) =
                build_jcz_red_dot_square_frame_job(&inputs, size_mm, offset_mm, scale_pct)?;
            let progress =
                machine::start_or_update_jcz_red_dot_frame(ctx, built, bounds, estop_generation)?;
            Ok(Some(progress))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jcz_runtime::test_support::{SharedBoard, virtual_device};
    use crate::ops::machine::{
        GalvoConnectionOptions, cancel_job_if_frame, job_progress, tick_job,
    };
    use crate::ops::profiles::set_galvo_pointer;
    use crate::test_support::PersistTestGuard;
    use beambench_common::JobState;
    use beambench_core::AppSettings;
    use beambench_core::galvo::{GalvoSourceKind, GalvoTiming};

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

    #[test]
    fn validates_square_size_and_field_bounds_fail_closed() {
        let settings = jcz_settings(110.0, 110.0);
        assert!(validate_red_dot_square_size(10.0, &settings).is_ok());
        assert!(validate_red_dot_square_size(25.0, &settings).is_ok());
        assert!(validate_red_dot_square_size(80.0, &settings).is_ok());

        for bad in [f64::NAN, f64::INFINITY, -10.0, 0.0, 9.99, 80.01] {
            assert!(
                validate_red_dot_square_size(bad, &settings).is_err(),
                "expected size {bad} to fail"
            );
        }

        // Narrow 50x100 field: 90% of 50 mm is 45 mm.
        let narrow = jcz_settings(50.0, 100.0);
        assert!(validate_red_dot_square_size(45.0, &narrow).is_ok());
        assert!(validate_red_dot_square_size(45.1, &narrow).is_err());
    }

    #[test]
    fn validates_pointer_offset_and_scale_bounds_and_bsl_mirror_math() {
        let mut settings = jcz_settings(110.0, 110.0);
        assert!(validate_red_dot_pointer([0.0, 0.0], [100.0, 100.0]).is_ok());
        assert!(validate_red_dot_pointer([25.0, -25.0], [50.0, 150.0]).is_ok());
        assert!(validate_red_dot_pointer([25.1, 0.0], [100.0, 100.0]).is_err());
        assert!(validate_red_dot_pointer([0.0, f64::NAN], [100.0, 100.0]).is_err());
        assert!(validate_red_dot_pointer([0.0, 0.0], [49.9, 100.0]).is_err());
        assert!(validate_red_dot_pointer([0.0, 0.0], [100.0, 150.1]).is_err());

        // Base 20 mm square: corners at ±10 mm.
        let base =
            build_bsl_red_dot_square_mirror_list(&settings, 20.0, [0.0, 0.0], [100.0, 100.0])
                .unwrap();
        let shifted =
            build_bsl_red_dot_square_mirror_list(&settings, 20.0, [2.0, -3.0], [110.0, 90.0])
                .unwrap();
        // With scale (110%, 90%) and offset (+2, -3):
        // (-10, -10) -> (-11 - 2, -9 - (-3)) = (-13, -6)
        // (+10, +10) -> (+11 - 2, +9 - (-3)) = (+9, +12)
        let base_pts = base.destinations();
        let shifted_pts = shifted.destinations();
        assert_ne!(base_pts, shifted_pts);
        let min_x = shifted_pts
            .iter()
            .map(|p| p.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = shifted_pts
            .iter()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = shifted_pts
            .iter()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        let max_y = shifted_pts
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((min_x - (-13.0)).abs() < 1e-6, "min_x={min_x}");
        assert!((max_x - 9.0).abs() < 1e-6, "max_x={max_x}");
        assert!((min_y - (-6.0)).abs() < 1e-6, "min_y={min_y}");
        assert!((max_y - 12.0).abs() < 1e-6, "max_y={max_y}");

        // Swapped X/Y axes map drawing X scale/offset into scanner Y cleanly.
        settings.swap_xy = true;
        let swapped =
            build_bsl_red_dot_square_mirror_list(&settings, 20.0, [2.0, 0.0], [110.0, 100.0])
                .unwrap();
        let sw_pts = swapped.destinations();
        let sw_min_y = sw_pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let sw_max_y = sw_pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((sw_min_y - (-13.0)).abs() < 1e-6, "sw_min_y={sw_min_y}");
        assert!((sw_max_y - 9.0).abs() < 1e-6, "sw_max_y={sw_max_y}");

        // Offset + scale that overflows the physical field fails closed.
        assert!(
            build_bsl_red_dot_square_mirror_list(&settings, 80.0, [20.0, 0.0], [150.0, 100.0])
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
        assert!(galvo_burn_red_dot_test_square(&ctx, 25.0, 500.0, 20.0, None, None, None).is_err());
        assert!(
            galvo_frame_red_dot_test_square(&ctx, 25.0, [0.0, 0.0], [100.0, 100.0], estop).is_err()
        );

        // Connected JCZ with rotary enabled fails closed.
        let (ctx, _board) = jcz_ctx(110.0, 110.0);
        ctx.settings.lock().unwrap().machine_profiles[0].rotary_enabled = true;
        let estop = ctx.emergency_stop_generation.load(Ordering::Acquire);
        assert!(galvo_burn_red_dot_test_square(&ctx, 25.0, 500.0, 20.0, None, None, None).is_err());
        assert!(
            galvo_frame_red_dot_test_square(&ctx, 25.0, [0.0, 0.0], [100.0, 100.0], estop).is_err()
        );
    }

    #[test]
    fn jcz_burns_centered_square_frames_live_updates_and_saves_pointer_while_connected() {
        let _guard = PersistTestGuard::new();
        let (ctx, board) = jcz_ctx(110.0, 110.0);
        let profile_id = ctx.settings.lock().unwrap().active_profile_id.unwrap();

        // Reject invalid burn parameters fail-closed.
        assert!(
            galvo_burn_red_dot_test_square(&ctx, 25.0, 0.0, 20.0, Some(40.0), None, None).is_err()
        );
        assert!(
            galvo_burn_red_dot_test_square(&ctx, 25.0, 500.0, 120.0, Some(40.0), None, None)
                .is_err()
        );
        assert!(
            galvo_burn_red_dot_test_square(&ctx, 25.0, 500.0, 20.0, Some(5.0), None, None).is_err()
        );
        assert!(
            galvo_burn_red_dot_test_square(&ctx, 25.0, 500.0, 20.0, Some(40.0), Some(30_000), None)
                .is_err()
        );
        assert!(
            galvo_burn_red_dot_test_square(
                &ctx,
                25.0,
                500.0,
                20.0,
                Some(40.0),
                None,
                Some("nonexistent".into())
            )
            .is_err()
        );

        // Step 2: Burn centered 25 mm reference square with crosshair.
        let burn_progress = galvo_burn_red_dot_test_square(
            &ctx,
            25.0,
            1000.0,
            25.0,
            Some(40.0),
            Some(60),
            Some("fiber-1".into()),
        )
        .unwrap();
        assert_ne!(burn_progress.state, JobState::Failed);
        // While burning, starting framing or saving pointer is rejected fail-closed.
        let estop = ctx.emergency_stop_generation.load(Ordering::Acquire);
        assert!(
            galvo_frame_red_dot_test_square(&ctx, 25.0, [0.0, 0.0], [100.0, 100.0], estop).is_err()
        );
        assert!(set_galvo_pointer(&ctx, profile_id, [1.0, 0.0], Some([100.0, 100.0])).is_err());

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
            "test square must actually emit marks"
        );

        // Step 3: Start laser-off red-dot framing loop, then live-update candidate offset & scale.
        let frame_start =
            galvo_frame_red_dot_test_square(&ctx, 25.0, [0.0, 0.0], [100.0, 100.0], estop)
                .unwrap()
                .expect("JCZ returns JobProgress for red-dot framing");
        let frame_id = frame_start
            .continuous_frame
            .as_ref()
            .expect("red-dot frame runs continuously")
            .id;

        // Live nudge updates the repeating job in place without changing frame_id.
        let updated =
            galvo_frame_red_dot_test_square(&ctx, 25.0, [1.5, -2.0], [102.0, 98.5], estop)
                .unwrap()
                .expect("live update returns active progress");
        assert_eq!(updated.continuous_frame.as_ref().unwrap().id, frame_id);

        // A stale dialog cannot cancel this frame or unlock calibration.
        cancel_job_if_frame(&ctx, uuid::Uuid::new_v4()).unwrap();
        assert_eq!(
            job_progress(&ctx)
                .unwrap()
                .unwrap()
                .continuous_frame
                .unwrap()
                .id,
            frame_id
        );
        assert!(set_galvo_pointer(&ctx, profile_id, [1.5, -2.0], Some([102.0, 98.5])).is_err());

        // Step a few ticks, verify laser stayed off during framing, then stop cleanly.
        let marks_before = board.with(|b| b.marks().len());
        for _ in 0..30 {
            let _ = job_progress(&ctx).unwrap();
        }
        assert_eq!(
            board.with(|b| b.marks().len()),
            marks_before,
            "red-dot framing must never emit marks"
        );
        cancel_job_if_frame(&ctx, frame_id).unwrap();

        // Step 4: Save pointer calibration while connected and idle -> succeeds & syncs live JCZ session.
        let saved = set_galvo_pointer(&ctx, profile_id, [1.5, -2.0], Some([102.0, 98.5])).unwrap();
        let saved_galvo = saved.galvo.as_ref().unwrap();
        assert_eq!(saved_galvo.pointer_offset_x_mm, 1.5);
        assert_eq!(saved_galvo.pointer_offset_y_mm, -2.0);
        assert_eq!(saved_galvo.pointer_scale_x_pct, 102.0);
        assert_eq!(saved_galvo.pointer_scale_y_pct, 98.5);
        let session = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Jcz(jcz)) = session.as_ref() else {
            panic!("expected JCZ session");
        };
        assert_eq!(jcz.settings().pointer_offset_x_mm, 1.5);
        assert_eq!(jcz.settings().pointer_offset_y_mm, -2.0);
        assert_eq!(jcz.settings().pointer_scale_x_pct, 102.0);
        assert_eq!(jcz.settings().pointer_scale_y_pct, 98.5);
    }

    #[test]
    fn newly_created_galvo_profiles_default_to_frame_continuously() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());
        let bsl = crate::ops::bsl_setup::add_basic_bsl(&ctx, "New BSL".into(), false).unwrap();
        assert!(
            bsl.frame_continuously,
            "brand-new BSL profiles should default to continuous framing"
        );

        // First-time galvo config import sets frame_continuously = true,
        // while preserving an explicit false on an existing galvo profile.
        let mut fresh = MachineProfile::default();
        let cfg = beambench_core::import_galvo_cfg::parse_galvo_config_bytes(
            b"[LMC_CFG]\r\nFIELDSIZE=110\r\n",
            Some("markcfg7"),
        )
        .unwrap()
        .config;
        beambench_core::import_galvo_cfg::apply_imported_galvo_config_to_profile(&mut fresh, &cfg)
            .unwrap();
        assert!(fresh.frame_continuously);

        fresh.frame_continuously = false;
        beambench_core::import_galvo_cfg::apply_imported_galvo_config_to_profile(&mut fresh, &cfg)
            .unwrap();
        assert!(
            !fresh.frame_continuously,
            "existing saved galvo profile preference must be preserved"
        );
    }
}
