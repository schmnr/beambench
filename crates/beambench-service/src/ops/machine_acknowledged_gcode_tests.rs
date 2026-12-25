use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use beambench_common::StartFromMode;
use beambench_common::controller_choice::{
    ControllerChoiceSource, ControllerDriverId, ExplicitControllerSelection,
    ResolvedControllerChoice,
};
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{JobState, MachineRunState, PreflightOutcome, SessionState};
use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
use beambench_core::{
    MachineProfile, MarlinLaserCommandMode, Project, RotaryAxis, RotaryType, Workspace,
};
use beambench_marlin::{MARLIN_CANCEL_COMMAND, MarlinSerialSession, MarlinSerialSessionConfig};
use beambench_serial::{SerialError, SerialTransport};
use beambench_smoothieware::{
    SMOOTHIEWARE_CANCEL_COMMAND, SMOOTHIEWARE_LASER_ENABLE_QUERY, SMOOTHIEWARE_MAXIMUM_S_QUERY,
    SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY, SmoothiewareSerialSession,
    SmoothiewareSerialSessionConfig,
};

use crate::context::ServiceContext;
use crate::ops::machine::{
    JogMachineInput, MoveLaserInput, disconnect_machine, frame_job, home, jog, jog_cancel,
    laser_fire_start, laser_fire_stop, machine_coordinates_valid, machine_status, move_laser_to,
    pause_job, reset_work_origin, resume_job, return_to_homed_xy, run_preflight_check,
    set_work_origin, start_job, tick_job,
};
use crate::runtime::{MachineSessionHandle, MarlinRuntimeSession, SmoothiewareRuntimeSession};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VirtualKind {
    Marlin,
    Snapmaker,
    Smoothieware,
}

#[derive(Debug)]
struct VirtualControllerState {
    kind: VirtualKind,
    x: f64,
    y: f64,
    z: f64,
    relative: bool,
    manual_ack: bool,
    fail_fire_off: bool,
    rx: VecDeque<String>,
    tx: Vec<String>,
}

impl VirtualControllerState {
    fn new(kind: VirtualKind) -> Self {
        Self {
            kind,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            relative: false,
            manual_ack: false,
            fail_fire_off: false,
            rx: VecDeque::new(),
            tx: Vec::new(),
        }
    }
}

struct VirtualSerialTransport {
    open: bool,
    state: Arc<Mutex<VirtualControllerState>>,
}

impl VirtualSerialTransport {
    fn new(kind: VirtualKind) -> (Self, Arc<Mutex<VirtualControllerState>>) {
        let state = Arc::new(Mutex::new(VirtualControllerState::new(kind)));
        (
            Self {
                open: false,
                state: Arc::clone(&state),
            },
            state,
        )
    }
}

impl SerialTransport for VirtualSerialTransport {
    fn open(&mut self) -> Result<(), SerialError> {
        self.open = true;
        Ok(())
    }

    fn close(&mut self) -> Result<(), SerialError> {
        self.open = false;
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.open
    }

    fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
        Ok(data.len())
    }

    fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
        if !self.open {
            return Err(SerialError::NotOpen);
        }
        let mut state = self.state.lock().unwrap();
        state.tx.push(line.to_string());
        if line == "M115" {
            match state.kind {
                VirtualKind::Marlin => state.rx.extend([
                    "FIRMWARE_NAME:Marlin 2.1.3 SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Laser Cutter".to_string(),
                    "Cap:EMERGENCY_PARSER:1".to_string(),
                    "ok".to_string(),
                ]),
                VirtualKind::Snapmaker => state.rx.extend([
                    "FIRMWARE_NAME:Marlin SM2-4.7.2 SOURCE_CODE_URL:https://github.com/whimsycwd/SnapmakerMarlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:GD32F305VGT6".to_string(),
                    "Cap:EMERGENCY_PARSER:0".to_string(),
                    "ok".to_string(),
                ]),
                VirtualKind::Smoothieware => state.rx.extend([
                    "FIRMWARE_NAME:Smoothieware, FIRMWARE_VERSION:edge-6ce309b, PROTOCOL_VERSION:1.0, X-GRBL_MODE:0, X-ARCS:1".to_string(),
                    "ok".to_string(),
                ]),
            }
            return Ok(());
        }
        if state.kind == VirtualKind::Smoothieware {
            match line {
                SMOOTHIEWARE_LASER_ENABLE_QUERY => {
                    state.rx.extend([
                        "cached: laser_module_enable is set to true".to_string(),
                        "ok".to_string(),
                    ]);
                    return Ok(());
                }
                SMOOTHIEWARE_MAXIMUM_S_QUERY => {
                    state.rx.extend([
                        "cached: laser_module_maximum_s_value is set to 1.0".to_string(),
                        "ok".to_string(),
                    ]);
                    return Ok(());
                }
                SMOOTHIEWARE_PROPORTIONAL_POWER_QUERY => {
                    state.rx.extend([
                        "cached: laser_module_proportional_power is set to true".to_string(),
                        "ok".to_string(),
                    ]);
                    return Ok(());
                }
                _ => {}
            }
        }
        if line == MARLIN_CANCEL_COMMAND || line == SMOOTHIEWARE_CANCEL_COMMAND {
            return Ok(());
        }
        if state.fail_fire_off && (line == "M5" || line == "fire off" || line == "M107") {
            return Err(SerialError::WriteFailed(
                "injected laser-off failure".into(),
            ));
        }
        if state.manual_ack {
            return Ok(());
        }

        match line {
            "G91" => {
                state.relative = true;
                state.rx.push_back("ok".to_string());
            }
            "G90" => {
                state.relative = false;
                state.rx.push_back("ok".to_string());
            }
            "G28" => {
                state.x = 0.0;
                state.y = 0.0;
                state.z = 0.0;
                state.rx.push_back("ok".to_string());
            }
            "G28 X Y" => {
                state.x = 0.0;
                state.y = 0.0;
                state.rx.push_back("ok".to_string());
            }
            "G92 X0 Y0" => {
                state.x = 0.0;
                state.y = 0.0;
                state.rx.push_back("ok".to_string());
            }
            "G92.1" => state.rx.push_back("ok".to_string()),
            "M114" => {
                let (x, y, z) = (state.x, state.y, state.z);
                if state.kind == VirtualKind::Smoothieware {
                    state
                        .rx
                        .push_back(format!("ok C: X:{x:.4} Y:{y:.4} Z:{z:.4} E:0.0000"));
                } else {
                    state.rx.push_back(format!(
                        "X:{x:.2} Y:{y:.2} Z:{z:.2} E:0.00 Count X:0 Y:0 Z:0"
                    ));
                    state.rx.push_back("ok".to_string());
                }
            }
            other if other.starts_with("G0 ") => {
                for token in other.split_ascii_whitespace().skip(1) {
                    if let Some(v) = token.strip_prefix('X').and_then(|s| s.parse::<f64>().ok()) {
                        if state.relative {
                            state.x += v;
                        } else {
                            state.x = v;
                        }
                    } else if let Some(v) =
                        token.strip_prefix('Y').and_then(|s| s.parse::<f64>().ok())
                    {
                        if state.relative {
                            state.y += v;
                        } else {
                            state.y = v;
                        }
                    } else if let Some(v) =
                        token.strip_prefix('Z').and_then(|s| s.parse::<f64>().ok())
                    {
                        if state.relative {
                            state.z += v;
                        } else {
                            state.z = v;
                        }
                    }
                }
                state.rx.push_back("ok".to_string());
            }
            _ => state.rx.push_back("ok".to_string()),
        }
        Ok(())
    }

    fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
        Ok(Vec::new())
    }

    fn read_line(&mut self) -> Result<Option<String>, SerialError> {
        Ok(self.state.lock().unwrap().rx.pop_front())
    }

    fn flush(&mut self) -> Result<(), SerialError> {
        Ok(())
    }

    fn port_name(&self) -> &str {
        "virtual-acknowledged-gcode"
    }
}

fn setup_context(
    kind: VirtualKind,
    profile: MachineProfile,
) -> (Arc<ServiceContext>, Arc<Mutex<VirtualControllerState>>) {
    let ctx = Arc::new(ServiceContext::new());
    {
        let mut settings = ctx.settings.lock().unwrap();
        let id = profile.id;
        settings.machine_profiles = vec![profile];
        settings.active_profile_id = Some(id);
    }

    let mut project = Project::new("Acknowledged G-code Test");
    project.workspace = Workspace {
        bed_width_mm: 200.0,
        bed_height_mm: 200.0,
        ..Workspace::default()
    };
    let layer_id = project.ensure_default_layer();
    project.add_object(ProjectObject::new(
        "Test Square",
        layer_id,
        Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(30.0, 30.0)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 20.0,
            height: 20.0,
            corner_radius: 0.0,
        },
    ));
    *ctx.project.lock().unwrap() = Some(project);

    let (transport, state) = VirtualSerialTransport::new(kind);
    let handle = match kind {
        VirtualKind::Marlin | VirtualKind::Snapmaker => {
            let mut serial = MarlinSerialSession::new(
                Box::new(transport),
                MarlinSerialSessionConfig {
                    poll_interval: Duration::ZERO,
                    ..MarlinSerialSessionConfig::default()
                },
            );
            serial.connect().unwrap();
            let probe = serial.probe_identity().unwrap();
            let driver = if kind == VirtualKind::Snapmaker {
                serial.activate_snapmaker().unwrap();
                ControllerDriverId::Snapmaker
            } else {
                serial.activate().unwrap();
                ControllerDriverId::Marlin
            };
            let choice = ResolvedControllerChoice {
                selection: ExplicitControllerSelection::KnownDriver { driver },
                driver,
                source: ControllerChoiceSource::KnownDriverSelection,
                detected_identity: probe.identity.positive_identity(),
                requires_experimental_mode: false,
                mismatch: false,
                override_scope: None,
                requires_experimental_compatibility_handshake: false,
            };
            MachineSessionHandle::Marlin(MarlinRuntimeSession::from_choice(serial, &choice))
        }
        VirtualKind::Smoothieware => {
            let mut serial = SmoothiewareSerialSession::new(
                Box::new(transport),
                SmoothiewareSerialSessionConfig {
                    poll_interval: Duration::ZERO,
                    ..SmoothiewareSerialSessionConfig::default()
                },
            );
            serial.connect().unwrap();
            let probe = serial.probe_identity().unwrap();
            serial.activate().unwrap();
            let choice = ResolvedControllerChoice {
                selection: ExplicitControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Smoothieware,
                },
                driver: ControllerDriverId::Smoothieware,
                source: ControllerChoiceSource::KnownDriverSelection,
                detected_identity: probe.identity.positive_identity(),
                requires_experimental_mode: false,
                mismatch: false,
                override_scope: None,
                requires_experimental_compatibility_handshake: false,
            };
            MachineSessionHandle::Smoothieware(SmoothiewareRuntimeSession::from_choice(
                serial, &choice,
            ))
        }
    };
    *ctx.session.lock().unwrap() = Some(handle);
    (ctx, state)
}

fn live_profile(firmware_type: &str) -> MachineProfile {
    MachineProfile {
        firmware_type: firmware_type.to_string(),
        homing_enabled: true,
        supports_z_moves: false,
        enable_laser_fire_button: true,
        default_fire_power_percent: 2.0,
        s_value_max: 255,
        max_speed_mm_min: 3000.0,
        ..MachineProfile::default()
    }
}

#[test]
fn all_unlocked_live_controls_route_cleanly_for_marlin_snapmaker_and_smoothieware() {
    for (kind, fw) in [
        (VirtualKind::Marlin, "marlin"),
        (VirtualKind::Snapmaker, "snapmaker"),
        (VirtualKind::Smoothieware, "smoothieware"),
    ] {
        let (ctx, state) = setup_context(kind, live_profile(fw));

        // 1. Continuous jog and jog_cancel are cleanly rejected.
        assert!(
            jog(
                &ctx,
                JogMachineInput {
                    x_mm: 5.0,
                    y_mm: 0.0,
                    z_mm: None,
                    feed_rate: 1000.0,
                    continuous: true,
                }
            )
            .is_err()
        );
        assert!(jog_cancel(&ctx).is_err());

        // 2. Finite relative jog moves the virtual head and updates M114 position.
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 20.0,
                y_mm: 15.0,
                z_mm: None,
                feed_rate: 5000.0, // clamped to max_speed_mm_min (3000)
                continuous: false,
            },
        )
        .unwrap();
        let status = machine_status(&ctx).unwrap();
        assert_eq!(status.work_position.x, 20.0);
        assert_eq!(status.work_position.y, 15.0);
        assert!(
            state
                .lock()
                .unwrap()
                .tx
                .contains(&"G0 X20.000 Y15.000 F3000".to_string())
        );

        // 3. Homing sets machine_coordinates_valid and homes XY (or XYZ for Snapmaker).
        assert!(!machine_coordinates_valid(&ctx));
        home(&ctx).unwrap();
        assert!(machine_coordinates_valid(&ctx));
        let homed = machine_status(&ctx).unwrap();
        assert_eq!(homed.work_position.x, 0.0);
        assert_eq!(homed.work_position.y, 0.0);

        // 4. Absolute move_to + set_work_origin (G92 X0 Y0) + return_to_homed_xy + reset_work_origin.
        move_laser_to(
            &ctx,
            MoveLaserInput {
                x: 30.0,
                y: 40.0,
                z: None,
                feed_rate: 1500.0,
            },
        )
        .unwrap();
        assert_eq!(machine_status(&ctx).unwrap().work_position.x, 30.0);

        let origin = set_work_origin(&ctx).unwrap();
        assert_eq!(origin, (0.0, 0.0));
        assert_eq!(
            ctx.project.lock().unwrap().as_ref().unwrap().user_origin,
            Some((0.0, 0.0))
        );
        return_to_homed_xy(&ctx, 1200.0).unwrap();
        reset_work_origin(&ctx).unwrap();
        assert_eq!(
            ctx.project.lock().unwrap().as_ref().unwrap().user_origin,
            None
        );

        // 5. Deadman manual fire blocks jog while active and sends laser off on release.
        let fire = laser_fire_start(Arc::clone(&ctx), Some(2.0)).unwrap();
        assert!(
            jog(
                &ctx,
                JogMachineInput {
                    x_mm: 1.0,
                    y_mm: 0.0,
                    z_mm: None,
                    feed_rate: 1000.0,
                    continuous: false,
                }
            )
            .is_err()
        );
        laser_fire_stop(&ctx, &fire.token).unwrap();
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(tx.last().map(String::as_str), Some("M5"));
        if kind == VirtualKind::Smoothieware {
            assert!(tx.contains(&"fire 2".to_string()));
            assert!(tx.contains(&"fire off".to_string()));
        } else {
            assert!(tx.contains(&"M3 S5".to_string()));
        }
    }
}

#[test]
fn homing_is_gated_on_profile_homing_enabled() {
    for (kind, fw) in [
        (VirtualKind::Marlin, "marlin"),
        (VirtualKind::Smoothieware, "smoothieware"),
    ] {
        let mut profile = live_profile(fw);
        profile.homing_enabled = false;
        let (ctx, _) = setup_context(kind, profile);
        let err = home(&ctx).unwrap_err();
        assert!(
            err.message.contains("Homing is disabled"),
            "{}",
            err.message
        );
    }
}

#[test]
fn host_boundary_pause_and_resume_work_through_service_layer() {
    for (kind, fw) in [
        (VirtualKind::Marlin, "marlin"),
        (VirtualKind::Snapmaker, "snapmaker"),
        (VirtualKind::Smoothieware, "smoothieware"),
    ] {
        let (ctx, state) = setup_context(kind, live_profile(fw));
        home(&ctx).unwrap();
        state.lock().unwrap().manual_ack = true;

        let started = start_job(&ctx).unwrap();
        assert_eq!(started.state, JobState::Running);

        // Send first line and leave it in flight.
        tick_job(&ctx).unwrap();
        pause_job(&ctx).unwrap();

        // Acknowledge in-flight line, then M5, then M400 -> Paused.
        for _ in 0..3 {
            state.lock().unwrap().rx.push_back("ok".to_string());
            let _ = tick_job(&ctx).unwrap();
        }
        assert_eq!(
            ctx.session
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .session_state(),
            SessionState::Paused
        );
        assert_eq!(
            ctx.session
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .machine_status()
                .run_state,
            MachineRunState::Hold
        );

        // Resume and let remaining lines complete.
        resume_job(&ctx).unwrap();
        state.lock().unwrap().manual_ack = false;
        let mut final_state = JobState::Running;
        for _ in 0..10 {
            if let Some(progress) = tick_job(&ctx).unwrap() {
                final_state = progress.state;
                if final_state == JobState::Completed {
                    break;
                }
            } else {
                break;
            }
        }
        assert_eq!(final_state, JobState::Completed);

        let tx = state.lock().unwrap().tx.clone();
        assert!(tx.windows(2).any(|pair| pair == ["M5", "M400"]));
    }
}

#[test]
fn rotary_preflight_jog_and_job_emission_work_on_marlin_snapmaker_and_smoothieware() {
    for (kind, fw) in [
        (VirtualKind::Marlin, "marlin"),
        (VirtualKind::Snapmaker, "snapmaker"),
        (VirtualKind::Smoothieware, "smoothieware"),
    ] {
        let mut profile = live_profile(fw);
        profile.rotary_enabled = true;
        profile.rotary_type = RotaryType::Chuck;
        profile.rotary_axis = RotaryAxis::Y;
        profile.rotary_mm_per_rotation = 100.0;
        profile.rotary_object_diameter_mm = 100.0 / std::f64::consts::PI; // circumference = 100 -> scale = 1.0
        let (ctx, state) = setup_context(kind, profile);
        ctx.project.lock().unwrap().as_mut().unwrap().start_from = StartFromMode::CurrentPosition;

        // Homing is blocked in rotary mode.
        assert!(home(&ctx).is_err());

        // Rotary jog succeeds without Z.
        jog(
            &ctx,
            JogMachineInput {
                x_mm: 5.0,
                y_mm: 10.0,
                z_mm: None,
                feed_rate: 1000.0,
                continuous: false,
            },
        )
        .unwrap();
        assert!(
            jog(
                &ctx,
                JogMachineInput {
                    x_mm: 0.0,
                    y_mm: 0.0,
                    z_mm: Some(1.0),
                    feed_rate: 300.0,
                    continuous: false,
                }
            )
            .is_err()
        );

        // Unhomed rotary jobs require framing before start; frame and tick to completion.
        frame_job(&ctx, "rect", &[], false, Some(1000.0)).unwrap();
        for _ in 0..10 {
            if tick_job(&ctx).unwrap().is_none() {
                break;
            }
        }

        // Preflight passes both rotary and framed relative-placement checks.
        let report = run_preflight_check(&ctx).unwrap();
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.category == "rotary" && c.passed),
            "{report:?}"
        );
        assert_ne!(report.outcome, PreflightOutcome::Fail, "{report:?}");

        // Job starts and runs without any EEPROM mutation commands.
        start_job(&ctx).unwrap();
        for _ in 0..10 {
            if tick_job(&ctx).unwrap().is_none() {
                break;
            }
        }
        let tx = state.lock().unwrap().tx.clone();
        assert!(!tx.iter().any(|line| line.starts_with("M92")));
        assert!(!tx.iter().any(|line| line.starts_with("M500")));
    }
}

#[test]
fn marlin_fan_pwm_profile_emits_m106_m107_for_jobs_and_manual_fire() {
    let mut profile = live_profile("marlin");
    profile.marlin_laser_command_mode = MarlinLaserCommandMode::FanPwm;
    let (ctx, state) = setup_context(VirtualKind::Marlin, profile);
    home(&ctx).unwrap();

    // Manual fire uses M106 and turns off with M107, never with M5.
    let fire = laser_fire_start(Arc::clone(&ctx), Some(4.0)).unwrap();
    laser_fire_stop(&ctx, &fire.token).unwrap();
    let tx = state.lock().unwrap().tx.clone();
    assert!(tx.contains(&"M106 S10".to_string()));
    assert!(tx.windows(2).any(|pair| pair == ["M106 S10", "M107"]));
    assert!(!tx.contains(&"M5".to_string()));

    // Job emits M106 / M107 instead of M3 / M5.
    state.lock().unwrap().tx.clear();
    start_job(&ctx).unwrap();
    for _ in 0..10 {
        if tick_job(&ctx).unwrap().is_none() {
            break;
        }
    }
    let job_tx = state.lock().unwrap().tx.clone();
    assert!(job_tx.iter().any(|line| line.starts_with("M106 S")));
    assert!(job_tx.iter().any(|line| line == "M107"));
    assert!(!job_tx.iter().any(|line| line.starts_with("M3")));
    assert!(!job_tx.iter().any(|line| line == "M5"));
}

#[test]
fn disconnect_escalates_to_m112_if_manual_fire_stop_fails() {
    for (kind, fw) in [
        (VirtualKind::Marlin, "marlin"),
        (VirtualKind::Smoothieware, "smoothieware"),
    ] {
        let (ctx, state) = setup_context(kind, live_profile(fw));
        let _fire = laser_fire_start(Arc::clone(&ctx), Some(2.0)).unwrap();
        state.lock().unwrap().fail_fire_off = true;

        disconnect_machine(&ctx).unwrap();
        let tx = state.lock().unwrap().tx.clone();
        assert_eq!(
            tx.last().map(String::as_str),
            Some("M112"),
            "disconnect must escalate to M112 if laser-off fails"
        );
    }
}
