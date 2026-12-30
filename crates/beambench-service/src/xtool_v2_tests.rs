use std::io::{Cursor, Read as _};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use beambench_common::StartFromMode;
use beambench_common::controller_choice::{
    ControllerChoiceOutcome, ControllerDriverId, ControllerSelection, ExplicitControllerSelection,
    PositiveControllerIdentity,
};
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{
    ControllerFamily, ControllerModel, ControllerProductTier, JobState, TransportKind,
};
use beambench_core::{
    AppSettings, MachineProfile, ObjectData, Project, ProjectObject, WorkspaceOrigin,
    XToolV2StoredCredentials, object::ShapeKind,
};
use beambench_planner::{ExecutionPlan, PlanSegment};
use beambench_xtool::XToolV2Model;
use beambench_xtool::v2::{
    P3_BED_FOCUS_V, V2CameraKind, V2WorkMode, VirtualPairingMode, VirtualXToolV2,
    VirtualXToolV2Config, VirtualXToolV2Model, X1_DEFAULT_BED_FOCUS_V,
};
use beambench_xtool::v2_bgcode::decode_bgcode;
use chrono::Utc;
use uuid::Uuid;

use crate::ServiceContext;
use crate::error::ServiceErrorCode;
use crate::ops::controller_choice::{ResolveControllerChoiceInput, resolve_controller_choice};
use crate::ops::machine::{
    BeginNetworkControllerConnectionInput, begin_network_controller_connection, cancel_job,
    capture_xtool_v2_camera, disconnect_machine, emergency_stop, frame_job, start_job,
    xtool_v2_measure,
};
use crate::ops::profiles::{
    apply_profile_preset, export_machine_profile_to_path, import_machine_profile_from_path,
    profile_presets,
};
use crate::xtool_v2_runtime::{
    XTOOL_V2_PAIRING_REQUIRED_TAG, XToolV2RuntimeJob, XToolV2RuntimeSession,
    compile_v2_job_for_profile, parse_v2_model, prepare_v2_frame_for_profile,
    resolve_v2_material_thickness_mm, v2_camera_id, v2_model_key,
};

fn test_ctx_with_profile() -> (ServiceContext, beambench_core::MachineProfileId) {
    let profile = MachineProfile::default();
    let profile_id = profile.id;
    let mut settings = AppSettings::default();
    settings.active_profile_id = Some(profile_id);
    settings.machine_profiles = vec![profile];
    (ServiceContext::with_settings(settings), profile_id)
}

fn sample_vector_plan() -> ExecutionPlan {
    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        revision_hash: "xtool-v2-test".to_string(),
        created_at: Utc::now(),
        bounds: Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(40.0, 30.0)),
        total_distance_mm: 100.0,
        estimated_duration_secs: 2.5,
        segments: vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(10.0, 10.0),
                Point2D::new(40.0, 10.0),
                Point2D::new(40.0, 30.0),
                Point2D::new(10.0, 30.0),
                Point2D::new(10.0, 10.0),
            ],
            closed: true,
            power_percent: 45.0,
            speed_mm_min: 1800.0,
            layer_id: "layer-1".to_string(),
            cut_entry_id: "entry-1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }],
        layer_order: vec!["layer-1".to_string()],
        failed_entries: Vec::new(),
        warnings: Vec::new(),
    }
}

#[test]
fn xtool_v2_presets_exist_and_compile_jobs_and_frames() {
    let expected = [
        ("xtool_v2_f1", XToolV2Model::F1, 115.0, 115.0),
        ("xtool_v2_f1_ultra", XToolV2Model::F1Ultra, 220.0, 220.0),
        ("xtool_v2_f2_ultra", XToolV2Model::F2Ultra, 220.0, 220.0),
        (
            "xtool_v2_f2_ultra_uv",
            XToolV2Model::F2UltraUv,
            200.0,
            200.0,
        ),
        ("xtool_v2_p2", XToolV2Model::P2, 600.0, 305.0),
        ("xtool_v2_p2s", XToolV2Model::P2S, 600.0, 305.0),
        ("xtool_v2_p3", XToolV2Model::P3, 915.0, 458.0),
        ("xtool_v2_x1", XToolV2Model::X1, 615.0, 320.0),
    ];
    let presets = profile_presets();
    let plan = sample_vector_plan();

    for (preset_id, model, w, h) in expected {
        let preset = presets
            .iter()
            .find(|p| p.id == preset_id)
            .unwrap_or_else(|| panic!("missing preset {preset_id}"));
        assert_eq!(preset.firmware_type, "xtool_v2");
        assert_eq!(preset.bed_width_mm, w);
        assert_eq!(preset.bed_height_mm, h);
        assert!(
            !preset.description.contains("Experimental"),
            "{preset_id} must not be labeled Experimental after Beta graduation"
        );
        assert!(
            preset
                .description
                .contains("Physical Beam Bench testing pending"),
            "{preset_id} must keep honest physical-testing-pending notice"
        );
        assert_eq!(parse_v2_model(preset_id), Some(model));

        let (ctx, profile_id) = test_ctx_with_profile();
        let applied = apply_profile_preset(&ctx, profile_id, preset_id).unwrap();
        assert_eq!(
            applied.profile.xtool_v2_model.as_deref(),
            Some(v2_model_key(model))
        );
        assert!(!applied.profile.rotary_enabled);

        let (compiled_job, is_engraving) =
            compile_v2_job_for_profile(&plan, &applied.profile, model, 3.0, None)
                .unwrap_or_else(|e| panic!("job compile failed for {preset_id}: {e}"));
        assert!(!compiled_job.bytes.is_empty(), "{preset_id} job empty");
        assert!(!is_engraving);

        let prepared_frame = prepare_v2_frame_for_profile(&plan, &applied.profile, model, 3.0);
        if matches!(
            model,
            XToolV2Model::P2 | XToolV2Model::P2S | XToolV2Model::F2UltraUv
        ) {
            assert!(
                prepared_frame.is_err(),
                "{preset_id} must refuse framing fail-closed"
            );
        } else if let Err(error) = prepared_frame {
            panic!("frame compile failed for {preset_id}: {error}");
        }

        // Rotary must always be refused on xTool V2.
        let mut rotary_profile = applied.profile.clone();
        rotary_profile.rotary_enabled = true;
        assert!(compile_v2_job_for_profile(&plan, &rotary_profile, model, 3.0, None).is_err());
    }
}

#[test]
fn xtool_v2_credentials_are_stripped_from_portable_profile_export_and_import() {
    let (ctx, profile_id) = test_ctx_with_profile();
    {
        let mut settings = ctx.settings.lock().unwrap();
        let profile = settings
            .machine_profiles
            .iter_mut()
            .find(|p| p.id == profile_id)
            .unwrap();
        profile.firmware_type = "xtool_v2".to_string();
        profile.xtool_v2_model = Some("p3".to_string());
        profile.xtool_v2_focus_v_mm = Some(176.85);
        profile.xtool_v2_credentials = Some(XToolV2StoredCredentials {
            client_id: "client-uuid-1234".to_string(),
            token: "super-secret-pairing-token".to_string(),
            device_sn: Some("SN-P3-0001".to_string()),
            device_model: Some("P3".to_string()),
        });
    }

    // Debug output must redact the pairing token.
    let stored = ctx
        .settings
        .lock()
        .unwrap()
        .machine_profiles
        .iter()
        .find(|p| p.id == profile_id)
        .unwrap()
        .xtool_v2_credentials
        .clone()
        .unwrap();
    let debug_text = format!("{stored:?}");
    assert!(!debug_text.contains("super-secret-pairing-token"));
    assert!(debug_text.contains("[redacted]"));

    // Exported `.bbprofile` JSON must NEVER contain the pairing token or focus reference.
    let dir = tempfile::tempdir().unwrap();
    let export_path = dir.path().join("xtool-v2-p3.bbprofile");
    export_machine_profile_to_path(&ctx, profile_id, &export_path).unwrap();
    let exported = std::fs::read_to_string(&export_path).unwrap();
    assert!(
        !exported.contains("super-secret-pairing-token"),
        "pairing token leaked into exported profile: {exported}"
    );
    assert!(
        !exported.contains("xtool_v2_credentials"),
        "credentials key leaked into exported profile: {exported}"
    );
    assert!(
        !exported.contains("xtool_v2_focus_v_mm"),
        "focus reference leaked into exported profile: {exported}"
    );
    assert!(
        exported.contains("\"xtool_v2_model\": \"p3\""),
        "model key should remain portable: {exported}"
    );

    // Importing a hand-edited `.bbprofile` that injects credentials must strip them too.
    let mut injected: serde_json::Value = serde_json::from_str(&exported).unwrap();
    injected["profile"]["xtool_v2_credentials"] = serde_json::json!({
        "client_id": "injected-client",
        "token": "injected-secret",
    });
    injected["profile"]["xtool_v2_focus_v_mm"] = serde_json::json!(150.0);
    let injected_path = dir.path().join("injected.bbprofile");
    std::fs::write(
        &injected_path,
        serde_json::to_string_pretty(&injected).unwrap(),
    )
    .unwrap();
    let imported = import_machine_profile_from_path(&ctx, &injected_path).unwrap();
    assert!(imported.xtool_v2_credentials.is_none());
    assert!(imported.xtool_v2_focus_v_mm.is_none());
    assert_eq!(imported.xtool_v2_model.as_deref(), Some("p3"));
}

#[test]
fn controller_choice_routes_xtool_v2_on_tcp_only_as_beta() {
    for family in [ControllerFamily::Gcode, ControllerFamily::Galvo] {
        let identity = PositiveControllerIdentity {
            family,
            model: ControllerModel::XToolV2,
            firmware_identity: Some("xTool V2".to_string()),
            firmware_version: Some("1.0".to_string()),
            evidence: vec!["xTool V2 machineInfo".to_string()],
        };
        for selection in [
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::XToolV2,
            },
            ControllerSelection::AutoDetect,
        ] {
            let tcp_res = resolve_controller_choice(&ResolveControllerChoiceInput {
                selection,
                detected_identity: Some(identity.clone()),
                protocol_compatible: false,
                transport_kind: TransportKind::Tcp,
                fingerprint: None,
                remembered_override: None,
                decision: None,
            });
            match tcp_res.outcome {
                ControllerChoiceOutcome::Resolved { choice } => {
                    assert_eq!(choice.driver, ControllerDriverId::XToolV2);
                    assert!(!choice.requires_experimental_mode);
                    assert_eq!(
                        choice.selection,
                        ExplicitControllerSelection::KnownDriver {
                            driver: ControllerDriverId::XToolV2,
                        }
                    );
                }
                other => panic!("expected Resolved for TCP xtool_v2 ({family:?}), got {other:?}"),
            }
        }
    }

    for disallowed in [
        TransportKind::Serial,
        TransportKind::Udp,
        TransportKind::UsbPacket,
    ] {
        let res = resolve_controller_choice(&ResolveControllerChoiceInput {
            selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::XToolV2,
            },
            detected_identity: None,
            protocol_compatible: false,
            transport_kind: disallowed,
            fingerprint: None,
            remembered_override: None,
            decision: None,
        });
        assert!(
            matches!(res.outcome, ControllerChoiceOutcome::Blocked { .. }),
            "expected Blocked for {disallowed:?}, got {:?}",
            res.outcome
        );
    }
}

#[test]
fn xtool_v2_model_parsing_covers_all_models_and_codes() {
    assert_eq!(parse_v2_model("f1"), Some(XToolV2Model::F1));
    assert_eq!(parse_v2_model("F1 Ultra"), Some(XToolV2Model::F1Ultra));
    assert_eq!(parse_v2_model("F2 Ultra"), Some(XToolV2Model::F2Ultra));
    assert_eq!(parse_v2_model("GS008"), Some(XToolV2Model::F2Ultra));
    assert_eq!(parse_v2_model("F2 Ultra UV"), Some(XToolV2Model::F2UltraUv));
    assert_eq!(parse_v2_model("GS009-4"), Some(XToolV2Model::F2UltraUv));
    assert_eq!(parse_v2_model("P2"), Some(XToolV2Model::P2));
    assert_eq!(parse_v2_model("P2S"), Some(XToolV2Model::P2S));
    assert_eq!(parse_v2_model("ZY013"), Some(XToolV2Model::P2S));
    assert_eq!(parse_v2_model("P3"), Some(XToolV2Model::P3));
    assert_eq!(parse_v2_model("P3-001"), Some(XToolV2Model::P3));
    assert_eq!(parse_v2_model("X1"), Some(XToolV2Model::X1));
    assert_eq!(parse_v2_model("JS001"), Some(XToolV2Model::X1));
}

#[test]
fn xtool_v2_loopback_end_to_end_pair_connect_measure_camera_frame_job_stop() {
    let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    cfg.pairing_mode = VirtualPairingMode::RequireButtonPress {
        delay: Duration::from_millis(40),
    };
    let server = VirtualXToolV2::start(cfg).expect("start virtual P3");
    let port = server.port();

    // 1. Unpaired connect must return the tagged pairing-required error.
    let err = XToolV2RuntimeSession::connect("127.0.0.1", port, Some("p3"), None)
        .err()
        .expect("unpaired connect must request pairing");
    assert!(
        err.contains(XTOOL_V2_PAIRING_REQUIRED_TAG),
        "expected {XTOOL_V2_PAIRING_REQUIRED_TAG} tag, got: {err}"
    );

    // 2. Pair via physical button simulation.
    let cancel = AtomicBool::new(false);
    let (mut paired_session, creds) = XToolV2RuntimeSession::pair(
        "127.0.0.1",
        port,
        Some("p3"),
        Duration::from_secs(5),
        &cancel,
    )
    .expect("pair with virtual P3");
    assert!(!creds.token.is_empty());
    assert_eq!(paired_session.model(), XToolV2Model::P3);
    assert_eq!(paired_session.controller_model(), ControllerModel::XToolV2);
    assert_eq!(paired_session.product_tier(), ControllerProductTier::Beta);
    paired_session.disconnect().expect("disconnect after pair");
    let handle = crate::runtime::MachineSessionHandle::XToolV2(Box::new(paired_session));
    assert!(!handle.experimental_mode());
    assert_eq!(
        handle.controller_product_tier(),
        Some(ControllerProductTier::Beta)
    );

    // 3. Reconnect with saved credentials cleanly without another button press.
    let mut session = XToolV2RuntimeSession::connect("127.0.0.1", port, Some("p3"), Some(&creds))
        .expect("reconnect with paired token");

    let mut profile = MachineProfile::default();
    profile.firmware_type = "xtool_v2".to_string();
    profile.bed_width_mm = 915.0;
    profile.bed_height_mm = 458.0;
    profile.xtool_v2_model = Some("p3".to_string());

    // 4. Distance measurement updates material height and focus axis.
    let measured = session
        .measure(&profile, Some(150.0), Some(120.0))
        .expect("measure P3 distance");
    assert!(measured.material_height_mm >= 0.0);
    assert!(measured.focus_axis_mm.is_some());

    // 5. Camera snapshot returns valid JPEG and stores into Beam Bench camera cache.
    let snapshot = session
        .capture_camera(None, measured.material_height_mm)
        .expect("capture P3 camera");
    assert!(snapshot.jpeg_bytes.starts_with(&[0xFF, 0xD8]));
    let (ctx, _) = test_ctx_with_profile();
    let frame_handle =
        crate::ops::camera::store_xtool_v2_camera_jpeg(&ctx, "xtool_v2:p3", snapshot.jpeg_bytes)
            .expect("store xTool V2 camera JPEG");
    assert_eq!(frame_handle.media_type, "image/jpeg");
    assert!(frame_handle.width_px > 0 && frame_handle.height_px > 0);
    let _ = std::fs::remove_file(&frame_handle.file_path);

    // 6. Frame upload + confirmed stop.
    let plan = sample_vector_plan();
    let mut frame_job = session
        .frame_job(&plan, &profile, measured.material_height_mm)
        .expect("upload P3 frame");
    assert_eq!(frame_job.progress().state, JobState::ReadyToRun);
    let cancelled = frame_job.cancel(&mut session).expect("stop P3 frame");
    assert_eq!(cancelled.state, JobState::Cancelled);

    // 7. Job compile + upload + stop confirmation.
    let (compiled, is_engraving) =
        compile_v2_job_for_profile(&plan, &profile, XToolV2Model::P3, 3.0, None)
            .expect("compile P3 job");
    let mut active_job = XToolV2RuntimeJob::start(&compiled, is_engraving, &mut session, Some(2.5))
        .expect("upload P3 job");
    assert_eq!(active_job.progress().state, JobState::ReadyToRun);
    session.emergency_stop().expect("confirmed emergency stop");
    let _ = active_job.tick(&mut session);
    session.disconnect().expect("clean disconnect");
}

fn make_v2_service_ctx(
    model: XToolV2Model,
    token: Option<&str>,
    material_height_mm: Option<f64>,
) -> Arc<ServiceContext> {
    let (bed_w, bed_h) = model.default_bed_mm();
    let mut profile = MachineProfile::default();
    profile.firmware_type = "xtool_v2".to_string();
    profile.bed_width_mm = bed_w;
    profile.bed_height_mm = bed_h;
    profile.origin = WorkspaceOrigin::TopLeft;
    profile.xtool_v2_model = Some(v2_model_key(model).to_string());
    if let Some(tok) = token {
        profile.xtool_v2_credentials = Some(XToolV2StoredCredentials {
            client_id: format!("test-client-{}", Uuid::new_v4()),
            token: tok.to_string(),
            device_sn: None,
            device_model: None,
        });
    }
    let profile_id = profile.id;
    let mut settings = AppSettings::default();
    settings.active_profile_id = Some(profile_id);
    settings.machine_profiles = vec![profile];
    let ctx = Arc::new(ServiceContext::with_settings(settings));

    let mut project = Project::new("xTool V2 test project");
    project.start_from = StartFromMode::AbsoluteCoords;
    project.workspace.origin = WorkspaceOrigin::TopLeft;
    project.workspace.bed_width_mm = bed_w;
    project.workspace.bed_height_mm = bed_h;
    project.material_height_mm = material_height_mm;
    let layer = project.ensure_default_layer();
    project.layers[0].entries[0].power_percent = 30.0;
    project.layers[0].entries[0].speed_mm_min = 1800.0;
    project.add_object(ProjectObject::new(
        "Rect",
        layer,
        Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(50.0, 40.0)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 30.0,
            height: 20.0,
            corner_radius: 0.0,
        },
    ));
    *ctx.project.lock().unwrap() = Some(project);
    ctx
}

fn connect_v2_ctx(ctx: &ServiceContext, port: u16) {
    let result = begin_network_controller_connection(
        ctx,
        BeginNetworkControllerConnectionInput {
            host: "127.0.0.1".to_string(),
            port,
            selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::XToolV2,
            },
        },
    )
    .expect("connect xTool V2 over loopback");
    match result {
        beambench_common::controller_choice::ControllerConnectionResult::Connected {
            choice,
            ..
        } => {
            assert_eq!(choice.driver, ControllerDriverId::XToolV2);
            assert!(!choice.requires_experimental_mode);
        }
        other => panic!("expected Connected for xTool V2, got {other:?}"),
    }
    let state = crate::ops::machine::runtime_state(ctx).expect("runtime state after connect");
    assert_eq!(state.product_tier, Some(ControllerProductTier::Beta));
    assert!(!state.experimental_mode);
}

#[test]
fn xtool_v2_emergency_stop_aborts_slow_p3_measure_and_turns_off_ir_quickly() {
    let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    cfg.p3_move_delay = Duration::from_secs(15);
    let server = VirtualXToolV2::start(cfg).expect("start slow-move virtual P3");
    let ctx = make_v2_service_ctx(XToolV2Model::P3, Some("test-pair-token"), Some(5.0));
    connect_v2_ctx(&ctx, server.port());

    let ctx_bg = Arc::clone(&ctx);
    let measure_thread =
        std::thread::spawn(move || xtool_v2_measure(&ctx_bg, Some(150.0), Some(120.0)));

    // Wait until P3 IR is turned on and the head move is in flight.
    let wait_deadline = Instant::now() + Duration::from_secs(2);
    while !server.p3_ir_on() && Instant::now() < wait_deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        server.p3_ir_on(),
        "expected P3 IR to be enabled during measure"
    );

    let started = Instant::now();
    emergency_stop(&ctx).expect("emergency stop must confirm idle");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(2500),
        "emergency_stop took {elapsed:?} while P3 measure was in flight (must be < 2.5s)"
    );
    assert!(
        server.stop_requests_received() >= 1,
        "controller must receive confirmed stop request"
    );
    assert!(
        !server.p3_ir_on(),
        "P3 IR laser must be turned off when measure is aborted by emergency stop"
    );

    let measure_res = measure_thread.join().expect("measure thread did not panic");
    assert!(
        measure_res.is_err(),
        "in-flight measure must fail with cancellation error"
    );

    disconnect_machine(&ctx).expect("clean disconnect");
}

#[test]
fn xtool_v2_emergency_stop_aborts_slow_gs_autofocus_and_slow_upload_quickly() {
    // 1. Slow GS autofocus (30s focus delay) must abort in < 2.5s.
    let mut gs_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2UltraUv);
    gs_cfg.gs_focus_delay = Duration::from_secs(30);
    let gs_server = VirtualXToolV2::start(gs_cfg).expect("start slow-focus virtual F2U-UV");
    let gs_ctx = make_v2_service_ctx(XToolV2Model::F2UltraUv, None, Some(2.0));
    connect_v2_ctx(&gs_ctx, gs_server.port());

    let gs_bg = Arc::clone(&gs_ctx);
    let focus_thread = std::thread::spawn(move || xtool_v2_measure(&gs_bg, None, None));
    std::thread::sleep(Duration::from_millis(200));

    let started = Instant::now();
    emergency_stop(&gs_ctx).expect("emergency stop during GS autofocus");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(2500),
        "emergency_stop took {elapsed:?} during slow GS autofocus (must be < 2.5s)"
    );
    assert!(gs_server.stop_requests_received() >= 1);
    assert!(focus_thread.join().unwrap().is_err());
    disconnect_machine(&gs_ctx).expect("disconnect F2U-UV");

    // 2. Slow P3 job upload (15s pull delay) must abort in < 2.5s.
    let mut p3_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    p3_cfg.upload_pull_delay = Duration::from_secs(15);
    let p3_server = VirtualXToolV2::start(p3_cfg).expect("start slow-upload virtual P3");
    let p3_ctx = make_v2_service_ctx(XToolV2Model::P3, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&p3_ctx, p3_server.port());

    let p3_bg = Arc::clone(&p3_ctx);
    let upload_thread = std::thread::spawn(move || start_job(&p3_bg));
    std::thread::sleep(Duration::from_millis(250));

    let started = Instant::now();
    emergency_stop(&p3_ctx).expect("emergency stop during slow upload");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(2500),
        "emergency_stop took {elapsed:?} during slow upload (must be < 2.5s)"
    );
    assert!(p3_server.stop_requests_received() >= 1);
    assert!(upload_thread.join().unwrap().is_err());
    disconnect_machine(&p3_ctx).expect("disconnect P3");
}

/// Cancel or disconnect after the arm request was sent but before it was
/// answered. The machine has already acted on it, so it must be stopped.
#[test]
fn xtool_v2_cancel_while_arming_leaves_nothing_armed() {
    for (model, server_model) in [
        (XToolV2Model::P3, VirtualXToolV2Model::P3),
        (XToolV2Model::X1, VirtualXToolV2Model::X1),
    ] {
        for disconnect in [false, true] {
            let mut cfg = VirtualXToolV2Config::for_model(server_model);
            cfg.arm_reply_delay = Duration::from_secs(8);
            let server = VirtualXToolV2::start(cfg).expect("start slow-arming laser");
            let ctx = make_v2_service_ctx(model, Some("test-pair-token"), Some(3.0));
            connect_v2_ctx(&ctx, server.port());

            let bg = Arc::clone(&ctx);
            let upload = std::thread::spawn(move || start_job(&bg));
            let deadline = Instant::now() + Duration::from_secs(6);
            while server.current_state().mode != V2WorkMode::WorkReady {
                assert!(Instant::now() < deadline, "{model:?} never armed");
                std::thread::sleep(Duration::from_millis(10));
            }

            if disconnect {
                disconnect_machine(&ctx).expect("disconnect while arming");
            } else {
                let _ = cancel_job(&ctx);
            }
            assert!(upload.join().unwrap().is_err());
            assert!(server.stop_requests_received() >= 1, "{model:?}");
            assert_eq!(server.current_state().mode, V2WorkMode::Idle, "{model:?}");
        }
    }
}

/// If that stop is not confirmed, Cancel says so and keeps trying.
#[test]
fn xtool_v2_cancel_while_arming_reports_an_unconfirmed_stop() {
    let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    cfg.arm_reply_delay = Duration::from_secs(8);
    cfg.refuse_idle_on_stop = true;
    let server = VirtualXToolV2::start(cfg).expect("start slow-arming P3");
    let ctx = make_v2_service_ctx(XToolV2Model::P3, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());

    let bg = Arc::clone(&ctx);
    let upload = std::thread::spawn(move || start_job(&bg));
    let deadline = Instant::now() + Duration::from_secs(6);
    while server.current_state().mode != V2WorkMode::WorkReady {
        assert!(Instant::now() < deadline, "P3 never armed");
        std::thread::sleep(Duration::from_millis(10));
    }
    let error = cancel_job(&ctx).expect_err("stop was never confirmed");
    assert!(error.to_string().contains("could not confirm"), "{error}");
    let start_error = upload.join().unwrap().expect_err("upload was cancelled");
    assert!(
        start_error
            .to_string()
            .starts_with("[emergency_stop_unconfirmed]"),
        "{start_error}"
    );
}

/// Cancelling a frame while it starts stops it and keeps the connection.
#[test]
fn xtool_v2_cancel_while_starting_a_frame_stops_it_and_stays_connected() {
    let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2Ultra);
    cfg.arm_reply_delay = Duration::from_secs(8);
    let server = VirtualXToolV2::start(cfg).expect("start slow-framing laser");
    let ctx = make_v2_service_ctx(XToolV2Model::F2Ultra, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());

    let bg = Arc::clone(&ctx);
    let frame = std::thread::spawn(move || frame_job(&bg, "rectangular", &[], false, None));
    let deadline = Instant::now() + Duration::from_secs(6);
    while server.current_state().mode != V2WorkMode::WorkPlay {
        assert!(Instant::now() < deadline, "frame never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = cancel_job(&ctx);
    assert!(frame.join().unwrap().is_err());
    assert_eq!(server.current_state().mode, V2WorkMode::Idle);
    assert!(
        ctx.session.lock().unwrap().is_some(),
        "connection was dropped"
    );
}

#[test]
fn xtool_v2_measure_saves_bare_bed_focus_reference_without_double_subtraction() {
    let plan = sample_vector_plan();

    // --- P3: 5.0 mm workpiece ---
    // P3 mock computes target_lift_v = 168.0 + simulated_p3_surface_distance_mm - 142.3.
    // For 5.0 mm material: target_lift_v = P3_BED_FOCUS_V - 5.0 = 174.85 => dist = 149.15.
    let mut p3_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
    p3_cfg.simulated_p3_surface_distance_mm = 149.15;
    let p3_server = VirtualXToolV2::start(p3_cfg).expect("start virtual P3");
    let p3_ctx = make_v2_service_ctx(XToolV2Model::P3, Some("test-pair-token"), None);
    connect_v2_ctx(&p3_ctx, p3_server.port());

    let p3_measured = xtool_v2_measure(&p3_ctx, Some(150.0), Some(120.0)).expect("P3 measure");
    assert!(
        (p3_measured.material_height_mm - 5.0).abs() < 1e-6,
        "expected 5.0 mm material height, got {}",
        p3_measured.material_height_mm
    );
    assert_eq!(p3_measured.bed_focus_reference_mm, Some(P3_BED_FOCUS_V));

    let p3_profile = p3_ctx
        .settings
        .lock()
        .unwrap()
        .machine_profiles
        .first()
        .cloned()
        .unwrap();
    let p3_project_height = p3_ctx
        .project
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .material_height_mm
        .expect("project material_height_mm updated by Measure");
    assert_eq!(
        p3_profile.xtool_v2_focus_v_mm,
        Some(P3_BED_FOCUS_V),
        "profile.xtool_v2_focus_v_mm must store bare-bed reference, not material focus_axis_mm"
    );
    assert!((p3_project_height - 5.0).abs() < 1e-6);

    let (p3_compiled, _) = compile_v2_job_for_profile(
        &plan,
        &p3_profile,
        XToolV2Model::P3,
        p3_project_height,
        None,
    )
    .expect("compile P3 job after measure");
    let p3_gcode = decode_bgcode(&p3_compiled.bytes);
    let expected_p3_lift = P3_BED_FOCUS_V - 5.0; // 174.85, NOT 169.85
    assert!(
        p3_gcode.contains("G00 V0174.85 F2400"),
        "expected P3 lift V = {expected_p3_lift:.2} (single subtraction), got:\n{p3_gcode}"
    );
    assert!(
        !p3_gcode.contains("V0169.85"),
        "P3 lift double-subtracted material thickness:\n{p3_gcode}"
    );
    assert!(
        p3_compiled.frame_gcode.contains("G0 V174.85 F2400"),
        "expected P3 frame lift V = 174.85, got:\n{}",
        p3_compiled.frame_gcode
    );
    disconnect_machine(&p3_ctx).expect("disconnect P3");

    // --- X1: 5.0 mm workpiece ---
    // X1 material_height = (bed_focus_v - (-2.08)) - surface = (151.157 + 2.08) - surface.
    // For 5.0 mm material: surface = 153.237 - 5.0 = 148.237.
    let mut x1_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::X1);
    x1_cfg.simulated_x1_bed_focus_v_mm = X1_DEFAULT_BED_FOCUS_V;
    x1_cfg.simulated_x1_surface_v_mm = 148.237;
    let x1_server = VirtualXToolV2::start(x1_cfg).expect("start virtual X1");
    let x1_ctx = make_v2_service_ctx(XToolV2Model::X1, Some("test-pair-token"), None);
    connect_v2_ctx(&x1_ctx, x1_server.port());

    let x1_measured = xtool_v2_measure(&x1_ctx, Some(150.0), Some(120.0)).expect("X1 measure");
    assert!(
        (x1_measured.material_height_mm - 5.0).abs() < 1e-6,
        "expected 5.0 mm material height on X1, got {}",
        x1_measured.material_height_mm
    );
    assert_eq!(
        x1_measured.bed_focus_reference_mm,
        Some(X1_DEFAULT_BED_FOCUS_V)
    );

    let x1_profile = x1_ctx
        .settings
        .lock()
        .unwrap()
        .machine_profiles
        .first()
        .cloned()
        .unwrap();
    let x1_project_height = x1_ctx
        .project
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .material_height_mm
        .expect("project material_height_mm updated by X1 Measure");
    assert_eq!(
        x1_profile.xtool_v2_focus_v_mm,
        Some(X1_DEFAULT_BED_FOCUS_V),
        "X1 profile must save bare-bed focus reference, not measured surface V"
    );

    let (x1_compiled, _) = compile_v2_job_for_profile(
        &plan,
        &x1_profile,
        XToolV2Model::X1,
        x1_project_height,
        None,
    )
    .expect("compile X1 job after measure");
    let mut archive = zip::ZipArchive::new(Cursor::new(&x1_compiled.bytes)).unwrap();
    let mut motor = String::new();
    archive
        .by_name("motor_0.gc")
        .unwrap()
        .read_to_string(&mut motor)
        .unwrap();
    assert!(
        motor.contains("G0 V146.157 F2400"),
        "expected X1 focus V = 151.157 - 5.0 = 146.157, got:\n{motor}"
    );
    disconnect_machine(&x1_ctx).expect("disconnect X1");
}

#[test]
fn xtool_v2_p3_and_x1_refuse_unset_material_height_and_allow_explicit_zero() {
    // Unit-level helper verification across models.
    assert!(resolve_v2_material_thickness_mm(XToolV2Model::P3, None).is_err());
    assert!(resolve_v2_material_thickness_mm(XToolV2Model::X1, None).is_err());
    assert_eq!(
        resolve_v2_material_thickness_mm(XToolV2Model::P3, Some(0.0)).unwrap(),
        0.0
    );
    assert_eq!(
        resolve_v2_material_thickness_mm(XToolV2Model::X1, Some(0.0)).unwrap(),
        0.0
    );
    assert_eq!(
        resolve_v2_material_thickness_mm(XToolV2Model::F2Ultra, None).unwrap(),
        0.0
    );

    for (model, vmodel) in [
        (XToolV2Model::P3, VirtualXToolV2Model::P3),
        (XToolV2Model::X1, VirtualXToolV2Model::X1),
    ] {
        let server =
            VirtualXToolV2::start(VirtualXToolV2Config::for_model(vmodel)).expect("start server");
        let ctx = make_v2_service_ctx(model, Some("test-pair-token"), None);
        connect_v2_ctx(&ctx, server.port());

        // Start job with material_height_mm: None MUST be refused with InvalidState.
        let job_err = start_job(&ctx).expect_err("start_job must refuse None material height");
        assert_eq!(job_err.code, ServiceErrorCode::InvalidState);
        assert!(
            job_err.message.contains("Material thickness is not set"),
            "unexpected error for {model:?}: {}",
            job_err.message
        );

        // Frame job with material_height_mm: None MUST be refused with InvalidState.
        let frame_err = frame_job(&ctx, "rectangular", &[], false, None)
            .expect_err("frame_job must refuse None material height");
        assert_eq!(frame_err.code, ServiceErrorCode::InvalidState);
        assert!(
            frame_err.message.contains("Material thickness is not set"),
            "unexpected frame error for {model:?}: {}",
            frame_err.message
        );

        // Explicit Some(0.0) MUST be allowed for both framing and starting a job.
        ctx.project
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .material_height_mm = Some(0.0);

        let frame_progress =
            frame_job(&ctx, "rectangular", &[], false, None).expect("frame_job allows Some(0.0)");
        assert_eq!(frame_progress.state, JobState::ReadyToRun);
        emergency_stop(&ctx).expect("stop frame");

        let job_progress = start_job(&ctx).expect("start_job allows Some(0.0)");
        assert_eq!(job_progress.state, JobState::ReadyToRun);
        emergency_stop(&ctx).expect("stop job");

        disconnect_machine(&ctx).expect("disconnect");
    }
}

fn last_upload(server: &VirtualXToolV2, name: &str) -> Vec<u8> {
    server
        .uploaded_files()
        .into_iter()
        .rfind(|(file, _)| file == name)
        .unwrap_or_else(|| panic!("no {name} was sent"))
        .1
}

/// The heights a P3 frame sends the bed to.
fn p3_frame_bed_heights(server: &VirtualXToolV2) -> Vec<String> {
    String::from_utf8(last_upload(server, "tmpFrame.gcode"))
        .unwrap()
        .lines()
        .flat_map(str::split_ascii_whitespace)
        .filter_map(|word| word.strip_prefix('V'))
        .filter(|height| height.parse::<f64>().is_ok())
        .map(str::to_string)
        .collect()
}

#[test]
fn xtool_p3_frame_leaves_the_bed_where_it_is() {
    let server = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3))
        .expect("start virtual P3");
    // Focus for this thickness is far above where the bed is, so a frame that
    // went by the typed number would lift the material toward the head.
    let ctx = make_v2_service_ctx(XToolV2Model::P3, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());

    for lift in [120.5, 30.0] {
        server.set_p3_bed_lift(lift);
        frame_job(&ctx, "rectangular", &[], false, None).expect("frame on P3");
        let heights = p3_frame_bed_heights(&server);
        assert!(!heights.is_empty());
        assert!(
            heights.iter().all(|v| v.parse::<f64>().unwrap() == lift),
            "bed at {lift}, frame sent it to {heights:?}"
        );
        emergency_stop(&ctx).expect("stop frame");
    }
}

#[test]
fn xtool_p3_frame_is_refused_when_the_bed_height_makes_no_sense() {
    let server = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3))
        .expect("start virtual P3");
    let ctx = make_v2_service_ctx(XToolV2Model::P3, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());
    for lift in [-50.0, 900.0] {
        server.set_p3_bed_lift(lift);
        frame_job(&ctx, "rectangular", &[], false, None).expect_err("height out of range");
    }
    assert!(server.uploaded_files().is_empty());
}

#[test]
fn xtool_x1_frame_is_not_sent_without_the_red_dot_offset() {
    let server = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::X1))
        .expect("start virtual X1");
    let ctx = make_v2_service_ctx(XToolV2Model::X1, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());
    server.hide_x1_red_dot_offset();
    frame_job(&ctx, "rectangular", &[], false, None).expect_err("no offset, no frame");
    assert!(server.uploaded_files().is_empty());
}

#[test]
fn xtool_x1_frame_puts_the_red_dot_on_the_artwork() {
    let server = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::X1))
        .expect("start virtual X1");
    let ctx = make_v2_service_ctx(XToolV2Model::X1, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());
    frame_job(&ctx, "rectangular", &[], false, None).expect("frame on X1");

    let border = last_upload(&server, "border.zip");
    let mut archive = zip::ZipArchive::new(Cursor::new(border)).unwrap();
    let mut motor = String::new();
    archive
        .by_name("motor.gc")
        .unwrap()
        .read_to_string(&mut motor)
        .unwrap();
    let corners: Vec<(f64, f64)> = motor
        .lines()
        .filter_map(|line| {
            let line = line
                .strip_prefix("G0X")
                .or_else(|| line.strip_prefix("G1X"))?;
            let (x, y) = line.split_once('Y')?;
            let y = y.split('S').next()?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect();
    // The artwork spans 20..50 by 20..40, and this laser says its red dot sits
    // 10 mm to one side of the beam and 5 mm behind it.
    let min = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min);
    let max = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    assert_eq!((min(|c| c.0), max(|c| c.0)), (30.0, 60.0), "{motor}");
    assert_eq!((min(|c| c.1), max(|c| c.1)), (15.0, 35.0), "{motor}");
}

#[test]
fn xtool_v2_camera_id_is_scoped_by_device_and_camera_kind() {
    // Distinct camera kinds on the same device must produce distinct camera_ids.
    let x1_lid = v2_camera_id(
        XToolV2Model::X1,
        "192.168.1.50",
        28900,
        None,
        V2CameraKind::x1_lid(),
    );
    let x1_head = v2_camera_id(
        XToolV2Model::X1,
        "192.168.1.50",
        28900,
        None,
        V2CameraKind::x1_head(),
    );
    let x1_other_device_lid = v2_camera_id(
        XToolV2Model::X1,
        "192.168.1.51",
        28900,
        None,
        V2CameraKind::x1_lid(),
    );
    assert_ne!(x1_lid, x1_head);
    assert_ne!(x1_lid, x1_other_device_lid);
    assert!(x1_lid.ends_with(":lid"), "{x1_lid}");
    assert!(x1_head.ends_with(":head"), "{x1_head}");

    // Same physical GS field camera keeps the same alignment ID regardless of IR light toggle.
    let gs_no_ir = v2_camera_id(
        XToolV2Model::F2Ultra,
        "192.168.1.60",
        28900,
        Some("SN-F2U-1"),
        V2CameraKind::GsField { ir_light: false },
    );
    let gs_with_ir = v2_camera_id(
        XToolV2Model::F2Ultra,
        "192.168.1.60",
        28900,
        Some("SN-F2U-1"),
        V2CameraKind::GsField { ir_light: true },
    );
    assert_eq!(gs_no_ir, gs_with_ir);
    assert!(gs_no_ir.ends_with(":field"), "{gs_no_ir}");

    // End-to-end capture_xtool_v2_camera emits distinct camera_ids for X1 lid vs head and across devices.
    let server_a = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::X1))
        .expect("start X1 A");
    let server_b = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::X1))
        .expect("start X1 B");

    let capture_event_camera_id = |ctx: &ServiceContext, kind: V2CameraKind| -> String {
        let mut rx = ctx.events.subscribe();
        let frame = capture_xtool_v2_camera(ctx, Some(kind)).expect("capture camera");
        let _ = std::fs::remove_file(&frame.file_path);
        while let Ok(raw) = rx.try_recv() {
            let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
            if v.get("type").and_then(serde_json::Value::as_str) == Some("camera.frame.captured") {
                return v
                    .pointer("/payload/camera_id")
                    .and_then(serde_json::Value::as_str)
                    .expect("camera_id in event payload")
                    .to_string();
            }
        }
        panic!("missing camera.frame.captured event");
    };

    let ctx_a = make_v2_service_ctx(XToolV2Model::X1, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx_a, server_a.port());
    if let Some(crate::runtime::MachineSessionHandle::XToolV2(s)) =
        ctx_a.session.lock().unwrap().as_mut()
    {
        s.set_camera_settle_delay(Duration::ZERO);
    }
    let id_a_lid = capture_event_camera_id(&ctx_a, V2CameraKind::X1Lid { home_first: false });
    let id_a_head = capture_event_camera_id(&ctx_a, V2CameraKind::X1Head { home_first: false });
    disconnect_machine(&ctx_a).expect("disconnect A");

    let ctx_b = make_v2_service_ctx(XToolV2Model::X1, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx_b, server_b.port());
    if let Some(crate::runtime::MachineSessionHandle::XToolV2(s)) =
        ctx_b.session.lock().unwrap().as_mut()
    {
        s.set_camera_settle_delay(Duration::ZERO);
    }
    let id_b_lid = capture_event_camera_id(&ctx_b, V2CameraKind::X1Lid { home_first: false });
    disconnect_machine(&ctx_b).expect("disconnect B");

    assert_ne!(id_a_lid, id_a_head, "lid and head cameras must not collide");
    assert_ne!(
        id_a_lid, id_b_lid,
        "different xTool devices must not share a camera alignment ID"
    );
    assert!(id_a_lid.ends_with(":lid"), "{id_a_lid}");
    assert!(id_a_head.ends_with(":head"), "{id_a_head}");
    assert!(
        id_b_lid.contains(&server_b.port().to_string()),
        "{id_b_lid}"
    );
}

fn make_quadrant_test_jpeg(width: u32, height: u32) -> Vec<u8> {
    let mut img = image::RgbImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let px = match (x < width / 2, y < height / 2) {
                (true, true) => [240, 20, 20],    // top-left: red
                (false, true) => [20, 240, 20],   // top-right: green
                (true, false) => [20, 20, 240],   // bottom-left: blue
                (false, false) => [240, 240, 20], // bottom-right: yellow
            };
            img.put_pixel(x, y, image::Rgb(px));
        }
    }
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 95)
        .encode_image(&img)
        .expect("encode test jpeg");
    buf
}

fn make_linear_grid_data0(gw: usize, gh: usize, x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let mut out = String::new();
    for j in 0..gh {
        let ty = j as f64 / (gh - 1) as f64;
        for i in 0..gw {
            let tx = i as f64 / (gw - 1) as f64;
            let x = x0 + (x1 - x0) * tx;
            let y = y0 + (y1 - y0) * ty;
            out.push_str(&format!("[{x:.2},{y:.2}]"));
        }
    }
    out
}

#[test]
fn xtool_uv_framing_is_refused_before_upload() {
    let server = VirtualXToolV2::start(VirtualXToolV2Config::for_model(
        VirtualXToolV2Model::F2UltraUv,
    ))
    .unwrap();
    let ctx = make_v2_service_ctx(XToolV2Model::F2UltraUv, None, Some(3.0));
    connect_v2_ctx(&ctx, server.port());
    let err = frame_job(&ctx, "rectangular", &[], false, None).unwrap_err();
    assert_eq!(err.message, crate::ops::galvo_io::UV_FRAME_DISABLED);
    assert!(server.uploaded_files().is_empty());
    assert_eq!(server.current_state().mode, V2WorkMode::Idle);
}

#[test]
fn xtool_v2_p2_and_p2s_disable_and_refuse_framing() {
    use crate::xtool_v2_runtime::{XToolV2CompiledFrame, v2_model_can_frame};
    use beambench_xtool::v2::V2FrameTarget;

    assert!(!v2_model_can_frame(XToolV2Model::P2));
    assert!(!v2_model_can_frame(XToolV2Model::P2S));
    for model in [
        XToolV2Model::P3,
        XToolV2Model::X1,
        XToolV2Model::F1,
        XToolV2Model::F1Ultra,
        XToolV2Model::F2Ultra,
    ] {
        assert!(v2_model_can_frame(model), "{model:?} should allow framing");
    }

    let server = VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::P2S))
        .expect("start virtual P2S");
    let ctx = make_v2_service_ctx(XToolV2Model::P2S, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&ctx, server.port());

    {
        let mut guard = ctx.session.lock().unwrap();
        let Some(crate::runtime::MachineSessionHandle::XToolV2(session)) = guard.as_mut() else {
            panic!("expected XToolV2 session");
        };
        assert!(
            !session.capabilities().can_frame,
            "P2S capabilities must report can_frame=false"
        );
        let err = session
            .measure(&beambench_core::MachineProfile::default(), None, None)
            .unwrap_err();
        assert!(err.contains("P2 / P2S"));
        // Even a direct upload_frame call must refuse fail-closed on P2S.
        let dummy_frame = XToolV2CompiledFrame {
            target: V2FrameTarget::P3Gcode,
            payload: b"G0 X0 Y0\n".to_vec(),
            is_auto_started: false,
        };
        assert!(session.upload_frame(&dummy_frame).is_err());
    }

    let err = frame_job(&ctx, "rectangular", &[], false, None)
        .expect_err("frame_job must refuse P2S fail-closed");
    assert_eq!(err.code, ServiceErrorCode::InvalidState);
    assert!(
        err.message.contains("P2 / P2S"),
        "unexpected P2S frame refusal message: {}",
        err.message
    );

    disconnect_machine(&ctx).expect("disconnect P2S");
}

#[test]
fn xtool_v2_camera_straightens_p2s_and_gs_grids_and_turns_f1_ultra_180() {
    let quadrant_jpg = make_quadrant_test_jpeg(160, 160);

    // 1. P2S overview camera: 62x32 grid at 10 mm pitch -> straightened 2400x1220 (600x305 mm @ 4 px/mm).
    let p2s_grid_json = serde_json::json!({
        "version": 1,
        "calib_mech": "P2S",
        "image_src_w": 160,
        "image_src_h": 160,
        "image_dst_w": 2440,
        "image_dst_h": 1220,
        "grid_num_w": 62,
        "grid_num_h": 32,
        "data0": make_linear_grid_data0(62, 32, 8.0, 8.0, 152.0, 152.0),
    })
    .to_string()
    .into_bytes();
    let mut p2s_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P2S);
    p2s_cfg.camera_jpeg_bytes = quadrant_jpg.clone();
    p2s_cfg.camera_grid_json = Some(p2s_grid_json);
    let p2s_server = VirtualXToolV2::start(p2s_cfg).expect("start virtual P2S");
    let p2s_ctx = make_v2_service_ctx(XToolV2Model::P2S, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&p2s_ctx, p2s_server.port());

    let p2s_frame = capture_xtool_v2_camera(&p2s_ctx, None).expect("capture P2S overview");
    assert_eq!((p2s_frame.width_px, p2s_frame.height_px), (2400, 1220));
    let overlay_state =
        crate::ops::camera::get_camera_state(&p2s_ctx).expect("camera overlay state");
    let transform = overlay_state
        .display
        .effective_transform
        .expect("effective overlay transform");
    assert!((transform.scale - 0.25).abs() < 1e-6, "{transform:?}");
    assert!(transform.translation_x.abs() < 1e-6, "{transform:?}");
    assert!(transform.translation_y.abs() < 1e-6, "{transform:?}");
    let p2s_img = image::open(&p2s_frame.file_path)
        .expect("open P2S warped frame")
        .to_rgb8();
    let p2s_tl = p2s_img.get_pixel(100, 100).0;
    assert!(
        p2s_tl[0] > 200 && p2s_tl[1] < 50 && p2s_tl[2] < 50,
        "P2S top-left should be red, got {p2s_tl:?}"
    );
    let _ = std::fs::remove_file(&p2s_frame.file_path);
    disconnect_machine(&p2s_ctx).expect("disconnect P2S");

    // 2. GS field camera: F2 Ultra (upright) vs F1 Ultra (180-degree turn).
    let gs_grid_json = serde_json::json!({
        "version": 1,
        "grid_num_w": 3,
        "grid_num_h": 3,
        "data0": make_linear_grid_data0(3, 3, 10.0, 10.0, 150.0, 150.0),
    })
    .to_string()
    .into_bytes();

    let mut f2u_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2Ultra);
    f2u_cfg.camera_jpeg_bytes = quadrant_jpg.clone();
    f2u_cfg.camera_grid_json = Some(gs_grid_json.clone());
    let f2u_server = VirtualXToolV2::start(f2u_cfg).expect("start virtual F2 Ultra");
    let f2u_ctx = make_v2_service_ctx(XToolV2Model::F2Ultra, Some("test-pair-token"), None);
    connect_v2_ctx(&f2u_ctx, f2u_server.port());
    let f2u_frame = capture_xtool_v2_camera(&f2u_ctx, None).expect("capture F2U field");
    assert_eq!((f2u_frame.width_px, f2u_frame.height_px), (1760, 1760));
    let f2u_img = image::open(&f2u_frame.file_path)
        .expect("open F2U warped frame")
        .to_rgb8();
    let f2u_tl = f2u_img.get_pixel(150, 150).0;
    assert!(
        f2u_tl[0] > 200 && f2u_tl[1] < 50 && f2u_tl[2] < 50,
        "F2 Ultra top-left must remain red (upright), got {f2u_tl:?}"
    );
    let _ = std::fs::remove_file(&f2u_frame.file_path);
    disconnect_machine(&f2u_ctx).expect("disconnect F2U");

    let mut f1u_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F1Ultra);
    f1u_cfg.camera_jpeg_bytes = quadrant_jpg;
    f1u_cfg.camera_grid_json = Some(gs_grid_json);
    let f1u_server = VirtualXToolV2::start(f1u_cfg).expect("start virtual F1 Ultra");
    let f1u_ctx = make_v2_service_ctx(XToolV2Model::F1Ultra, Some("test-pair-token"), None);
    connect_v2_ctx(&f1u_ctx, f1u_server.port());
    let f1u_frame = capture_xtool_v2_camera(&f1u_ctx, None).expect("capture F1U field");
    assert_eq!((f1u_frame.width_px, f1u_frame.height_px), (1760, 1760));
    let f1u_img = image::open(&f1u_frame.file_path)
        .expect("open F1U warped frame")
        .to_rgb8();
    let f1u_tl = f1u_img.get_pixel(150, 150).0;
    let f1u_br = f1u_img.get_pixel(1610, 1610).0;
    assert!(
        f1u_tl[0] > 200 && f1u_tl[1] > 200 && f1u_tl[2] < 50,
        "F1 Ultra top-left must be yellow after 180-degree turn, got {f1u_tl:?}"
    );
    assert!(
        f1u_br[0] > 200 && f1u_br[1] < 50 && f1u_br[2] < 50,
        "F1 Ultra bottom-right must be red after 180-degree turn, got {f1u_br:?}"
    );
    let _ = std::fs::remove_file(&f1u_frame.file_path);
    disconnect_machine(&f1u_ctx).expect("disconnect F1U");
}

#[test]
fn xtool_v2_camera_fails_soft_to_raw_photo_when_grid_is_missing_or_invalid() {
    let raw_jpg = make_quadrant_test_jpeg(64, 48);

    // P2S with invalid calibration JSON: capture succeeds with raw 64x48 photo and emits fallback event.
    let mut p2s_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P2S);
    p2s_cfg.camera_jpeg_bytes = raw_jpg.clone();
    p2s_cfg.camera_grid_json = Some(b"{}".to_vec());
    let p2s_server = VirtualXToolV2::start(p2s_cfg).expect("start virtual P2S");
    let p2s_ctx = make_v2_service_ctx(XToolV2Model::P2S, Some("test-pair-token"), Some(3.0));
    connect_v2_ctx(&p2s_ctx, p2s_server.port());

    let mut rx = p2s_ctx.events.subscribe();
    let frame = capture_xtool_v2_camera(&p2s_ctx, None).expect("fail-soft capture must succeed");
    assert_eq!((frame.width_px, frame.height_px), (64, 48));
    let _ = std::fs::remove_file(&frame.file_path);

    let mut saw_fallback = false;
    while let Ok(raw) = rx.try_recv() {
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        if v.get("type").and_then(serde_json::Value::as_str)
            == Some("machine.xtool_v2.camera_warp_fallback")
        {
            saw_fallback = true;
            assert_eq!(
                v.pointer("/payload/model")
                    .and_then(serde_json::Value::as_str),
                Some("p2s")
            );
            assert!(
                v.pointer("/payload/reason")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|r| !r.is_empty())
            );
        }
    }
    assert!(
        saw_fallback,
        "expected machine.xtool_v2.camera_warp_fallback event"
    );
    disconnect_machine(&p2s_ctx).expect("disconnect P2S");

    // F1 Ultra with invalid calibration JSON: fails soft to raw dimensions and still applies 180-degree turn.
    let mut f1u_cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F1Ultra);
    f1u_cfg.camera_jpeg_bytes = raw_jpg;
    f1u_cfg.camera_grid_json = Some(b"{}".to_vec());
    let f1u_server = VirtualXToolV2::start(f1u_cfg).expect("start virtual F1U");
    let f1u_ctx = make_v2_service_ctx(XToolV2Model::F1Ultra, Some("test-pair-token"), None);
    connect_v2_ctx(&f1u_ctx, f1u_server.port());

    let mut rx = f1u_ctx.events.subscribe();
    let frame = capture_xtool_v2_camera(&f1u_ctx, None).expect("F1U fail-soft capture");
    assert_eq!((frame.width_px, frame.height_px), (64, 48));
    let img = image::open(&frame.file_path)
        .expect("open F1U raw fallback")
        .to_rgb8();
    let tl = img.get_pixel(8, 8).0;
    assert!(
        tl[0] > 200 && tl[1] > 200 && tl[2] < 50,
        "F1 Ultra raw fallback must still be turned 180 degrees (yellow at top-left), got {tl:?}"
    );
    let _ = std::fs::remove_file(&frame.file_path);

    let mut saw_f1u_fallback = false;
    while let Ok(raw) = rx.try_recv() {
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        if v.get("type").and_then(serde_json::Value::as_str)
            == Some("machine.xtool_v2.camera_warp_fallback")
        {
            saw_f1u_fallback = true;
            assert_eq!(
                v.pointer("/payload/turned_180")
                    .and_then(serde_json::Value::as_bool),
                Some(true)
            );
        }
    }
    assert!(saw_f1u_fallback, "expected F1U camera_warp_fallback event");
    disconnect_machine(&f1u_ctx).expect("disconnect F1U");
}

#[test]
fn xtool_v2_f2_ultra_measure_uses_7_62_bare_bed_reference_and_honors_override() {
    use beambench_xtool::v2::F2_ULTRA_DEFAULT_BED_Z_MM;

    // 1. Default bare-bed reference (7.62 mm): lift 13.56 mm -> 5.9 mm material (PiLight 5.94 mm jig plate).
    let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2Ultra);
    cfg.simulated_gs_focus_z_mm = 13.56;
    let server = VirtualXToolV2::start(cfg).expect("start virtual F2 Ultra");
    let ctx = make_v2_service_ctx(XToolV2Model::F2Ultra, Some("test-pair-token"), None);
    connect_v2_ctx(&ctx, server.port());

    let measured = xtool_v2_measure(&ctx, None, None).expect("measure F2 Ultra");
    assert_eq!(
        measured.bed_focus_reference_mm,
        Some(F2_ULTRA_DEFAULT_BED_Z_MM)
    );
    assert_eq!(measured.focus_axis_mm, Some(13.56));
    assert!(
        (measured.material_height_mm - 5.9).abs() < 1e-6,
        "expected 5.9 mm material height (13.56 - 7.62 rounded to 0.1 mm), got {}",
        measured.material_height_mm
    );

    // 2. Explicit profile override takes precedence over the 7.62 mm default.
    {
        let mut settings = ctx.settings.lock().unwrap();
        settings.machine_profiles[0].xtool_v2_focus_v_mm = Some(8.56);
    }
    let custom = xtool_v2_measure(&ctx, None, None).expect("measure F2 Ultra with override");
    assert_eq!(custom.bed_focus_reference_mm, Some(8.56));
    assert!(
        (custom.material_height_mm - 5.0).abs() < 1e-6,
        "expected 5.0 mm material height with 8.56 mm override, got {}",
        custom.material_height_mm
    );
    disconnect_machine(&ctx).expect("disconnect F2 Ultra");
}
