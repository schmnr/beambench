//! Ruida DSP rotary configuration (EEPROM apply & readback verification) and
//! laser-off 360° test turn operations.

use beambench_common::{MachineRunState, SessionState};
use beambench_core::{RotaryType, RuidaRotaryAxis};
use beambench_ruida::{RuidaRotaryAxisChannel, RuidaRotarySettings};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::runtime::MachineSessionHandle;

fn lock_err<T>(name: &str, err: std::sync::PoisonError<T>) -> ServiceError {
    ServiceError::internal(format!("Failed to acquire {name} lock: {err}"))
}

fn active_profile(ctx: &ServiceContext) -> ServiceResult<beambench_core::MachineProfile> {
    let settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let active_id = settings
        .active_profile_id
        .ok_or_else(|| ServiceError::invalid_state("No active machine profile selected"))?;
    settings
        .machine_profiles
        .iter()
        .find(|p| p.id == active_id)
        .cloned()
        .ok_or_else(|| ServiceError::not_found("Active machine profile not found"))
}

fn to_ruida_axis(axis: RuidaRotaryAxis) -> RuidaRotaryAxisChannel {
    match axis {
        RuidaRotaryAxis::Y => RuidaRotaryAxisChannel::Y,
        RuidaRotaryAxis::U => RuidaRotaryAxisChannel::U,
    }
}

fn from_ruida_axis(axis: RuidaRotaryAxisChannel) -> RuidaRotaryAxis {
    match axis {
        RuidaRotaryAxisChannel::Y => RuidaRotaryAxis::Y,
        RuidaRotaryAxisChannel::U => RuidaRotaryAxis::U,
    }
}

/// Optional overrides when applying Ruida rotary settings to controller EEPROM.
/// Any omitted field falls back to the active machine profile.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct RuidaRotaryApplyInput {
    pub enabled: Option<bool>,
    pub axis: Option<RuidaRotaryAxis>,
    pub rotary_type: Option<RotaryType>,
    pub steps_per_rotation: Option<u32>,
    pub roller_diameter_mm: Option<f64>,
    pub object_diameter_mm: Option<f64>,
}

/// Verified controller EEPROM state returned after applying Ruida rotary settings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuidaRotaryApplyResult {
    pub verified: bool,
    pub enabled: bool,
    pub axis: RuidaRotaryAxis,
    pub steps_per_rotation: u32,
    pub diameter_mm: f64,
    pub system_settings_raw: u64,
    pub u_axis_control_raw: Option<u64>,
    pub requires_power_cycle: bool,
    pub requires_esc_homing_skip: bool,
}

/// Optional overrides for a laser-off 360° Ruida rotary test turn (+360° and return).
#[derive(Debug, Default, Clone, Deserialize)]
pub struct RuidaRotaryTestTurnInput {
    pub steps_per_rotation: Option<u32>,
    pub axis: Option<RuidaRotaryAxis>,
    pub rotary_type: Option<RotaryType>,
    pub roller_diameter_mm: Option<f64>,
    pub object_diameter_mm: Option<f64>,
    pub reverse_direction: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuidaRotaryTestTurnResult {
    pub axis: RuidaRotaryAxis,
    pub diameter_mm: f64,
    pub circumference_mm: f64,
    pub reverse_direction: bool,
    pub speed_mm_min: f64,
}

fn resolve_effective_diameter_mm(
    rotary_type: RotaryType,
    roller_diameter_mm: f64,
    object_diameter_mm: f64,
) -> ServiceResult<f64> {
    let diameter = match rotary_type {
        RotaryType::Roller => roller_diameter_mm,
        RotaryType::Chuck => object_diameter_mm,
    };
    if !diameter.is_finite() || diameter <= 0.0 || diameter > 1_000.0 {
        return Err(ServiceError::invalid_input(
            "Ruida rotary diameter must be a finite value between 0 and 1,000 mm.",
        ));
    }
    Ok(diameter)
}

/// Write Ruida rotary parameters to controller EEPROM (`0x021F` Rotate Pulse,
/// `0x0221` Rotate D, `0x0200` System Settings, and `0x0050` U-axis control
/// when using the U axis) and verify every written register via readback.
pub fn ruida_apply_rotary_settings(
    ctx: &ServiceContext,
    input: RuidaRotaryApplyInput,
) -> ServiceResult<RuidaRotaryApplyResult> {
    ruida_apply_rotary_checked(ctx, input, None, false)
}
pub fn ruida_apply_rotary_checked(
    ctx: &ServiceContext,
    input: RuidaRotaryApplyInput,
    backup: Option<&dyn Fn(serde_json::Value) -> ServiceResult<()>>,
    restore: bool,
) -> ServiceResult<RuidaRotaryApplyResult> {
    let profile = active_profile(ctx)?;
    let enabled = input.enabled.unwrap_or(profile.rotary_enabled);
    let axis = input.axis.unwrap_or(profile.ruida_rotary_axis);
    let rotary_type = input.rotary_type.unwrap_or(profile.rotary_type);
    let steps_per_rotation = input
        .steps_per_rotation
        .unwrap_or(profile.ruida_rotary_steps_per_rotation);
    if enabled && (steps_per_rotation == 0 || steps_per_rotation > 1_000_000) {
        return Err(ServiceError::invalid_input(
            "Ruida rotary steps per rotation must be between 1 and 1,000,000.",
        ));
    }
    let roller_diameter_mm = input
        .roller_diameter_mm
        .unwrap_or(profile.rotary_roller_diameter_mm);
    let object_diameter_mm = input
        .object_diameter_mm
        .unwrap_or(profile.rotary_object_diameter_mm);
    let diameter_mm = if enabled {
        resolve_effective_diameter_mm(rotary_type, roller_diameter_mm, object_diameter_mm)?
    } else {
        if restore {
            input
                .object_diameter_mm
                .ok_or_else(|| ServiceError::invalid_input("Missing rotary diameter"))?
        } else {
            0.0
        }
    };

    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    if job_lock.is_some() {
        return Err(ServiceError::busy(
            "Cannot apply Ruida rotary settings while a job is active.",
        ));
    }
    drop(job_lock);

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Ruida(ruida) = session else {
        return Err(ServiceError::invalid_state(
            "Ruida rotary setup requires a connected Ruida controller.",
        ));
    };
    if ruida.session_state() != SessionState::Ready
        || ruida.machine_status().run_state != MachineRunState::Idle
    {
        return Err(ServiceError::busy(
            "The Ruida controller must be idle before applying rotary settings.",
        ));
    }

    if let Some(save) = backup {
        let previous = ruida
            .read_rotary_settings()
            .map_err(ServiceError::machine)?;
        save(
            json!({"enabled":previous.enabled, "axis":from_ruida_axis(previous.axis),
            "steps_per_rotation":previous.steps_per_rotation, "object_diameter_mm":previous.diameter_mm,
            "roller_diameter_mm":previous.diameter_mm}),
        )?;
    }
    let settings = RuidaRotarySettings {
        enabled,
        axis: to_ruida_axis(axis),
        steps_per_rotation,
        diameter_mm,
    };
    let readback = if restore {
        ruida.restore_rotary_settings(settings)
    } else {
        ruida.apply_rotary_settings(settings)
    }
    .map_err(ServiceError::machine)?;

    let result = RuidaRotaryApplyResult {
        verified: true,
        enabled: readback.enabled,
        axis: from_ruida_axis(readback.axis),
        steps_per_rotation: readback.steps_per_rotation,
        diameter_mm: readback.diameter_mm,
        system_settings_raw: readback.system_settings_raw,
        u_axis_control_raw: readback.u_axis_control_raw,
        requires_power_cycle: true,
        requires_esc_homing_skip: enabled && axis == RuidaRotaryAxis::Y,
    };
    ctx.emit_event(
        "machine.ruida.rotary_applied",
        json!({
            "enabled": result.enabled,
            "axis": result.axis,
            "steps_per_rotation": result.steps_per_rotation,
            "diameter_mm": result.diameter_mm,
            "verified": result.verified,
        }),
    );
    Ok(result)
}

/// Run a laser-off 360° rotary test turn (+1 full circumference then return to
/// start) using `0xD9` relative rapid moves on the selected Ruida `Y` or `U` axis.
pub fn ruida_rotary_test_turn(
    ctx: &ServiceContext,
    input: RuidaRotaryTestTurnInput,
) -> ServiceResult<RuidaRotaryTestTurnResult> {
    let profile = active_profile(ctx)?;
    let axis = input.axis.unwrap_or(profile.ruida_rotary_axis);
    let rotary_type = input.rotary_type.unwrap_or(profile.rotary_type);
    let roller_diameter_mm = input
        .roller_diameter_mm
        .unwrap_or(profile.rotary_roller_diameter_mm);
    let object_diameter_mm = input
        .object_diameter_mm
        .unwrap_or(profile.rotary_object_diameter_mm);
    let diameter_mm =
        resolve_effective_diameter_mm(rotary_type, roller_diameter_mm, object_diameter_mm)?;
    let reverse_direction = input
        .reverse_direction
        .unwrap_or(profile.rotary_reverse_direction);
    let speed_mm_min = profile.max_speed_mm_min.clamp(60.0, 1200.0);

    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    if job_lock.is_some() {
        return Err(ServiceError::busy(
            "Cannot run Ruida rotary test turn while a job is active.",
        ));
    }
    drop(job_lock);

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Ruida(ruida) = session else {
        return Err(ServiceError::invalid_state(
            "Ruida rotary test turn requires a connected Ruida controller.",
        ));
    };
    if ruida.session_state() != SessionState::Ready
        || ruida.machine_status().run_state != MachineRunState::Idle
    {
        return Err(ServiceError::busy(
            "The Ruida controller must be idle before running a rotary test turn.",
        ));
    }

    let live = ruida
        .read_rotary_settings()
        .map_err(ServiceError::machine)?;
    if !live.enabled
        || live.axis != to_ruida_axis(axis)
        || live.steps_per_rotation
            != input
                .steps_per_rotation
                .unwrap_or(profile.ruida_rotary_steps_per_rotation)
        || (live.diameter_mm - diameter_mm).abs() > 0.000501
    {
        return Err(ServiceError::invalid_state(
            "Apply and verify the current rotary settings before testing a turn.",
        ));
    }
    ruida
        .rotary_test_turn_360(
            to_ruida_axis(axis),
            diameter_mm,
            reverse_direction,
            speed_mm_min,
        )
        .map_err(ServiceError::machine)?;

    let circumference_mm = std::f64::consts::PI * diameter_mm;
    let result = RuidaRotaryTestTurnResult {
        axis,
        diameter_mm,
        circumference_mm,
        reverse_direction,
        speed_mm_min,
    };
    ctx.emit_event(
        "machine.ruida.rotary_test_turn",
        json!({
            "axis": result.axis,
            "diameter_mm": result.diameter_mm,
            "circumference_mm": result.circumference_mm,
            "reverse_direction": result.reverse_direction,
            "speed_mm_min": result.speed_mm_min,
        }),
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ruida_runtime::RuidaRuntimeSession;
    use beambench_core::MachineProfile;
    use beambench_ruida::{
        MEMORY_ROTATE_DIAMETER, MEMORY_ROTATE_PULSE, MEMORY_SYSTEM_SETTINGS, MEMORY_U_AXIS_CONTROL,
        RDC6442S_USB_TARGET, RuidaJogAxis, RuidaUsbTransport, RuidaVirtualController,
        RuidaVirtualUsbPort, SYSTEM_SETTINGS_ROTARY_ENABLE_BIT, U_AXIS_CONTROL_ENABLE_BIT,
    };

    fn ruida_ctx(magic: u8) -> ServiceContext {
        let ctx = ServiceContext::new();
        let mut profile = MachineProfile::default();
        profile.name = "Ruida CO2".to_string();
        profile.firmware_type = "ruida".to_string();
        profile.bed_width_mm = 700.0;
        profile.bed_height_mm = 500.0;
        profile.ruida_magic_key = Some(magic);
        profile.ruida_rotary_axis = RuidaRotaryAxis::Y;
        profile.ruida_rotary_steps_per_rotation = 10_000;
        profile.rotary_type = RotaryType::Roller;
        profile.rotary_roller_diameter_mm = 20.0;
        profile.rotary_object_diameter_mm = 80.0;
        let id = profile.id;
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles = vec![profile];
            settings.active_profile_id = Some(id);
        }
        let target = RDC6442S_USB_TARGET.with_magic(magic);
        let mut controller = RuidaVirtualController::for_target(target, "RDC6445G-V15.01.30");
        // Set Return Position = Absolute Origin (0x8000) to verify read-modify-write preserves it.
        controller.set_eeprom_register(MEMORY_SYSTEM_SETTINGS, 0x8000);
        let port = RuidaVirtualUsbPort::from_controller(controller);
        let transport = RuidaUsbTransport::with_magic(port, magic);
        let session =
            RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string()).unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Ruida(session));
        ctx
    }

    #[test]
    fn apply_rotary_settings_writes_and_verifies_y_and_u_axes_with_alt_magic_key() {
        let ctx = ruida_ctx(0x11);

        let y_result = ruida_apply_rotary_settings(
            &ctx,
            RuidaRotaryApplyInput {
                enabled: Some(true),
                axis: Some(RuidaRotaryAxis::Y),
                rotary_type: Some(RotaryType::Roller),
                steps_per_rotation: Some(12_800),
                roller_diameter_mm: Some(25.5),
                object_diameter_mm: Some(80.0),
            },
        )
        .expect("apply Y rotary over 0x11 magic key");

        assert!(y_result.verified);
        assert!(y_result.enabled);
        assert_eq!(y_result.axis, RuidaRotaryAxis::Y);
        assert_eq!(y_result.steps_per_rotation, 12_800);
        assert!((y_result.diameter_mm - 25.5).abs() < 1e-6);
        // Preserves existing 0x8000 return-position bit while setting rotary-enable bit.
        assert_eq!(
            y_result.system_settings_raw,
            0x8000 | SYSTEM_SETTINGS_ROTARY_ENABLE_BIT
        );
        assert_eq!(y_result.u_axis_control_raw, Some(0));
        assert!(y_result.requires_power_cycle);
        assert!(y_result.requires_esc_homing_skip);

        let u_result = ruida_apply_rotary_settings(
            &ctx,
            RuidaRotaryApplyInput {
                enabled: Some(true),
                axis: Some(RuidaRotaryAxis::U),
                rotary_type: Some(RotaryType::Chuck),
                steps_per_rotation: Some(10_000),
                roller_diameter_mm: Some(25.5),
                object_diameter_mm: Some(72.0),
            },
        )
        .expect("apply U rotary chuck");

        assert!(u_result.verified);
        assert_eq!(u_result.axis, RuidaRotaryAxis::U);
        assert_eq!(u_result.steps_per_rotation, 10_000);
        assert!((u_result.diameter_mm - 72.0).abs() < 1e-6);
        assert_eq!(u_result.u_axis_control_raw, Some(U_AXIS_CONTROL_ENABLE_BIT));
        assert!(u_result.requires_power_cycle);
        assert!(!u_result.requires_esc_homing_skip);

        // Verify registers on the session via readback.
        let mut session_lock = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Ruida(ruida)) = session_lock.as_mut() else {
            panic!("expected ruida session");
        };
        let readback = ruida.read_rotary_settings().expect("read back rotary");
        assert!(readback.enabled);
        assert_eq!(readback.axis, RuidaRotaryAxisChannel::U);
        assert_eq!(readback.steps_per_rotation, 10_000);
        assert!((readback.diameter_mm - 72.0).abs() < 1e-6);
        assert_eq!(
            ruida
                .controller_info()
                .get("Protocol key")
                .map(String::as_str),
            Some("0x11")
        );
    }

    #[test]
    fn apply_rotary_settings_fails_closed_on_eeprom_readback_mismatch() {
        let ctx = ServiceContext::new();
        let mut profile = MachineProfile::default();
        profile.firmware_type = "ruida".to_string();
        let id = profile.id;
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles = vec![profile];
            settings.active_profile_id = Some(id);
        }
        let mut controller = RuidaVirtualController::for_target(RDC6442S_USB_TARGET, "RDC6442S");
        controller.set_corrupt_next_eeprom_write(true);
        let port = RuidaVirtualUsbPort::from_controller(controller);
        let transport = RuidaUsbTransport::new(port);
        let session =
            RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string()).unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Ruida(session));

        let err = ruida_apply_rotary_settings(
            &ctx,
            RuidaRotaryApplyInput {
                enabled: Some(true),
                steps_per_rotation: Some(8_000),
                ..Default::default()
            },
        )
        .expect_err("must fail closed when EEPROM readback does not match written value");
        assert!(
            err.to_string().contains("readback mismatch"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn rotary_test_turn_sends_laser_off_360_forward_and_return_on_y_or_u() {
        let ctx = ruida_ctx(0x88);
        assert!(ruida_rotary_test_turn(&ctx, Default::default()).is_err());
        let input = RuidaRotaryApplyInput {
            enabled: Some(true),
            axis: Some(RuidaRotaryAxis::U),
            rotary_type: Some(RotaryType::Chuck),
            object_diameter_mm: Some(50.),
            ..Default::default()
        };
        ruida_apply_rotary_settings(&ctx, input.clone()).unwrap();
        assert!(
            ruida_rotary_test_turn(
                &ctx,
                RuidaRotaryTestTurnInput {
                    axis: Some(RuidaRotaryAxis::Y),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let disabled = ruida_apply_rotary_settings(
            &ctx,
            RuidaRotaryApplyInput {
                enabled: Some(false),
                steps_per_rotation: Some(0),
                object_diameter_mm: Some(0.),
                ..input.clone()
            },
        )
        .unwrap();
        assert!(!disabled.enabled && disabled.verified);
        assert_eq!(disabled.diameter_mm, 50.);
        assert!(disabled.steps_per_rotation > 0);
        let switched = ruida_apply_rotary_settings(
            &ctx,
            RuidaRotaryApplyInput {
                axis: Some(RuidaRotaryAxis::Y),
                ..input.clone()
            },
        )
        .unwrap();
        assert_eq!(switched.u_axis_control_raw, Some(0));
        assert_eq!(switched.axis, RuidaRotaryAxis::Y);
        ruida_apply_rotary_settings(&ctx, input).unwrap();
        let result = ruida_rotary_test_turn(
            &ctx,
            RuidaRotaryTestTurnInput {
                axis: Some(RuidaRotaryAxis::U),
                rotary_type: Some(RotaryType::Chuck),
                object_diameter_mm: Some(50.0),
                reverse_direction: Some(false),
                ..Default::default()
            },
        )
        .expect("run 360 test turn on U axis");

        assert_eq!(result.axis, RuidaRotaryAxis::U);
        assert!((result.diameter_mm - 50.0).abs() < 1e-6);
        assert!((result.circumference_mm - std::f64::consts::PI * 50.0).abs() < 1e-6);
        let _ = (
            MEMORY_ROTATE_PULSE,
            MEMORY_ROTATE_DIAMETER,
            MEMORY_U_AXIS_CONTROL,
            RuidaJogAxis::U,
        );
    }

    #[test]
    fn magic_key_allowlist_stays_in_sync_between_core_and_ruida_crates() {
        assert_eq!(
            beambench_core::RUIDA_KNOWN_MAGIC_KEYS,
            beambench_ruida::KNOWN_RUIDA_MAGIC_KEYS
        );
    }

    #[test]
    fn rd_export_threads_configured_magic_key_and_rejects_unlisted_keys() {
        use crate::ops::{machine, planning};
        use beambench_common::{Bounds, Point2D};
        use beambench_core::{ObjectData, Project, ProjectObject, ShapeKind};
        use beambench_ruida::RuidaCodec;

        let ctx = ruida_ctx(0x11);
        let mut project = Project::new("Ruida Magic Export");
        project.workspace.bed_width_mm = 700.0;
        project.workspace.bed_height_mm = 500.0;
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(60.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let dir = tempfile::tempdir().unwrap();
        let out_11 = dir.path().join("job_11.rd");
        let res_11 =
            machine::export_ruida_rd(&ctx, &out_11, &planning::SessionJobOptions::default())
                .expect("export .rd with magic key 0x11");
        assert!(res_11.bytes > 0);
        let bytes_11 = std::fs::read(&out_11).unwrap();
        // Unswizzling with 0x11 yields a valid Ruida EOF marker (0xD7); 0x88 does not.
        let clear_11 = RuidaCodec::new(0x11).unswizzle(&bytes_11);
        assert_eq!(clear_11.last(), Some(&0xD7));
        let wrong_clear = RuidaCodec::new(0x88).unswizzle(&bytes_11);
        assert_ne!(wrong_clear.last(), Some(&0xD7));

        // Reject an unlisted magic key cleanly.
        ctx.settings.lock().unwrap().machine_profiles[0].ruida_magic_key = Some(0xFE);
        let out_bad = dir.path().join("job_bad.rd");
        let err = machine::export_ruida_rd(&ctx, &out_bad, &planning::SessionJobOptions::default())
            .expect_err("unlisted magic key must be rejected");
        assert!(err.to_string().contains("allowlist"), "unexpected: {err}");
    }

    fn tall_ruida_wrap() -> ServiceContext {
        use beambench_common::{Bounds, Point2D, StartFromMode};
        use beambench_core::{ObjectData, Project, ProjectObject, ShapeKind};

        let ctx = ruida_ctx(0x88);
        let mut project = Project::new("Tall roller wrap");
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.bed_height_mm = 300.;
            profile.rotary_enabled = true;
            profile.rotary_object_diameter_mm = 120.;
            profile.rotary_roller_diameter_mm = 20.;
            project.workspace.bed_width_mm = profile.bed_width_mm;
            project.workspace.bed_height_mm = profile.rotary_object_circumference_mm();
        }
        project.start_from = StartFromMode::AbsoluteCoords;
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "Wrap",
            layer_id,
            Bounds::new(Point2D::new(10., 10.), Point2D::new(50., 330.)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.,
                height: 320.,
                corner_radius: 0.,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);
        ctx
    }

    #[test]
    fn tall_ruida_wrap_uses_object_circumference_for_preflight_export_and_replay() {
        use crate::ops::{machine, planning, test_center};
        use beambench_common::StartFromMode;

        let ctx = tall_ruida_wrap();
        let options = planning::SessionJobOptions::default();
        let (plan, project, profile) = planning::prepare_job_snapshot(&ctx, &options).unwrap();
        assert_eq!(project.start_from, StartFromMode::CurrentPosition);
        let report = machine::run_preflight_check(&ctx).unwrap();
        for category in ["bounds", "controller", "rotary"] {
            assert!(
                report
                    .checks
                    .iter()
                    .any(|c| c.category == category && c.passed),
                "{:?}",
                report.checks
            );
        }
        // Fitting the wrap does not authorize a start at an unframed position.
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.category == "positioning" && !c.passed)
        );

        let job = machine::compile_ruida_execution_plan(&plan, &project, &profile).unwrap();
        assert_eq!(
            job.bounds_micrometres[3] - job.bounds_micrometres[1],
            320_000
        );
        assert_eq!(&job.clear_bytes[..2], &[0xd8, 0x12]);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wrap.rd");
        machine::export_ruida_rd(&ctx, &file, &options).unwrap();
        assert_eq!(std::fs::read(file).unwrap(), job.rd_file_bytes);

        let trace =
            test_center::trace(&ctx, &format!("profile:{}", profile.id), "current").unwrap();
        assert_eq!(trace.height, Some(profile.rotary_object_circumference_mm()));
        assert!(
            trace
                .motions
                .windows(2)
                .any(|w| { w[1].power > 0. && ((w[1].y - w[0].y).abs() - 320.).abs() < 0.001 })
        );
    }

    #[test]
    fn ruida_rotary_uses_surface_y_with_a_stale_or_explicit_driver() {
        use crate::ops::{machine, planning, test_center};
        use beambench_common::{ControllerDriverId, ControllerSelection};
        use beambench_core::{MachineConnectionPreference, RotaryAxis};
        for (firmware, preference) in [
            (
                "ruida",
                MachineConnectionPreference::Serial {
                    port_name: "unused".into(),
                    baud_rate: 115200,
                    controller_selection: ControllerSelection::GenericGrblCompatible,
                },
            ),
            (
                "grbl",
                MachineConnectionPreference::Network {
                    host: "unused".into(),
                    port: 50200,
                    controller_selection: ControllerSelection::KnownDriver {
                        driver: ControllerDriverId::Ruida,
                    },
                },
            ),
        ] {
            let ctx = tall_ruida_wrap();
            {
                let mut settings = ctx.settings.lock().unwrap();
                let profile = &mut settings.machine_profiles[0];
                profile.firmware_type = firmware.into();
                profile.connection_preference = Some(preference);
                profile.rotary_axis = RotaryAxis::X;
                assert_eq!(
                    profile.workspace_dimensions_mm(),
                    (
                        profile.bed_width_mm,
                        profile.rotary_object_circumference_mm()
                    )
                );
            }
            let (plan, project, mut profile) =
                planning::prepare_job_snapshot(&ctx, &Default::default()).unwrap();
            let trace =
                test_center::trace(&ctx, &format!("profile:{}", profile.id), "current").unwrap();
            assert_eq!(trace.height, Some(profile.rotary_object_circumference_mm()));
            assert!(trace.fidelity.contains("Y rotary"));
            machine::compile_ruida_execution_plan(&plan, &project, &profile).unwrap();
            profile.ruida_rotary_steps_per_rotation = 0;
            assert!(
                machine::compile_ruida_execution_plan(&plan, &project, &profile)
                    .unwrap_err()
                    .contains("steps per rotation")
            );
        }
    }

    #[test]
    fn ruida_wrap_keeps_linear_limits_and_requires_valid_rotary_calibration() {
        use crate::ops::{machine, planning};
        let (plan, project, profile) =
            planning::prepare_job_snapshot(&tall_ruida_wrap(), &Default::default()).unwrap();
        let rejected = |change: fn(&mut MachineProfile), reason: &str| {
            let mut modified = profile.clone();
            change(&mut modified);
            let error =
                machine::compile_ruida_execution_plan(&plan, &project, &modified).unwrap_err();
            assert!(error.contains(reason), "{error}");
        };
        let outside = "outside the machine bed";
        rejected(|p| p.rotary_enabled = false, outside);
        rejected(|p| p.firmware_type = "grbl".into(), outside);
        rejected(|p| p.bed_width_mm = 39., outside);
        rejected(|p| p.bed_height_mm = f64::NAN, "bed dimensions");
        // A larger flat bed must not allow more than one object circumference.
        rejected(
            |p| {
                p.bed_height_mm = 500.;
                p.rotary_object_diameter_mm = 100.;
            },
            outside,
        );
        rejected(
            |p| p.ruida_rotary_steps_per_rotation = 0,
            "steps per rotation",
        );
        rejected(|p| p.rotary_roller_diameter_mm = 0., "diameter");
        rejected(|p| p.rotary_object_diameter_mm = f64::NAN, "diameter");
    }

    #[test]
    fn ruida_rotary_locks_start_from_current_position_and_passes_preflight_and_frame() {
        use crate::ops::machine;
        use beambench_common::{Bounds, Point2D, PreflightOutcome, StartFromMode};
        use beambench_core::{ObjectData, Project, ProjectObject, ShapeKind};

        let ctx = ruida_ctx(0x88);
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.rotary_enabled = true;
            profile.ruida_rotary_axis = RuidaRotaryAxis::U;
            profile.ruida_rotary_steps_per_rotation = 10_000;
            profile.rotary_object_diameter_mm = 75.0;
        }

        let mut project = Project::new("Ruida Rotary");
        project.workspace.bed_width_mm = 700.0;
        project.workspace.bed_height_mm = std::f64::consts::PI * 75.0;
        // Even if the project had AbsoluteCoords stored, rotary locks Start From to CurrentPosition.
        project.start_from = StartFromMode::AbsoluteCoords;
        let layer_id = project.ensure_default_layer();
        project.add_object(ProjectObject::new(
            "WrapBox",
            layer_id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 40.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        // Framing while rotary is enabled on Ruida must succeed instead of being blocked.
        let frame_progress = machine::frame_job(&ctx, "rectangular", &[], false, Some(600.0))
            .expect("Ruida rotary framing must be unblocked");
        assert!(matches!(
            frame_progress.state,
            beambench_common::JobState::Preparing | beambench_common::JobState::Running
        ));

        // Cancel frame and verify rotary + compilation preflight checks pass on active Ruida rotary.
        machine::cancel_job(&ctx).expect("cancel rotary frame");
        let report = machine::run_preflight_check(&ctx).expect("preflight check on Ruida rotary");
        let rotary_check = report
            .checks
            .iter()
            .find(|check| check.category == "rotary")
            .expect("rotary preflight check must be present");
        assert!(
            rotary_check.passed,
            "rotary check failed: {:?}",
            rotary_check
        );
        assert!(rotary_check.message.contains("U axis"));
        // Active Ruida rotary locks Start From to CurrentPosition, so an unhomed controller
        // requires framing at the current position (not AbsoluteCoords bed bounds).
        let positioning_check = report
            .checks
            .iter()
            .find(|check| check.category == "positioning")
            .expect("positioning preflight check must be present");
        assert!(
            positioning_check.description.contains("current position"),
            "expected CurrentPosition preflight check, got: {:?}",
            positioning_check
        );
        // Every check other than unhomed current-position framing must pass.
        let unexpected_failures: Vec<_> = report
            .checks
            .iter()
            .filter(|check| {
                !check.passed && check.category != "homing" && check.category != "positioning"
            })
            .collect();
        assert!(
            unexpected_failures.is_empty(),
            "unexpected preflight failures: {unexpected_failures:?}"
        );
        let _ = PreflightOutcome::Pass;
    }
}
