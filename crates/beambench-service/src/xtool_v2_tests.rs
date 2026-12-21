use std::sync::atomic::AtomicBool;
use std::time::Duration;

use beambench_common::controller_choice::{
    ControllerChoiceOutcome, ControllerDriverId, ControllerSelection, ExplicitControllerSelection,
};
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{ControllerModel, JobState, TransportKind};
use beambench_core::{AppSettings, MachineProfile, XToolV2StoredCredentials};
use beambench_planner::{ExecutionPlan, PlanSegment};
use beambench_xtool::XToolV2Model;
use beambench_xtool::v2::{
    VirtualPairingMode, VirtualXToolV2, VirtualXToolV2Config, VirtualXToolV2Model,
};
use chrono::Utc;
use uuid::Uuid;

use crate::ServiceContext;
use crate::ops::controller_choice::{ResolveControllerChoiceInput, resolve_controller_choice};
use crate::ops::profiles::{
    apply_profile_preset, export_machine_profile_to_path, import_machine_profile_from_path,
    profile_presets,
};
use crate::xtool_v2_runtime::{
    XTOOL_V2_PAIRING_REQUIRED_TAG, XToolV2RuntimeJob, XToolV2RuntimeSession,
    compile_v2_frame_for_profile, compile_v2_job_for_profile, parse_v2_model, v2_model_key,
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
            preset.description.contains("Experimental"),
            "{preset_id} must be labeled Experimental"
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

        let compiled_frame = compile_v2_frame_for_profile(&plan, &applied.profile, model, 3.0)
            .unwrap_or_else(|e| panic!("frame compile failed for {preset_id}: {e}"));
        assert!(
            !compiled_frame.payload.is_empty(),
            "{preset_id} frame empty"
        );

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
fn controller_choice_routes_xtool_v2_on_tcp_only_and_marks_experimental() {
    let tcp_res = resolve_controller_choice(&ResolveControllerChoiceInput {
        selection: ControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolV2,
        },
        detected_identity: None,
        protocol_compatible: false,
        transport_kind: TransportKind::Tcp,
        fingerprint: None,
        remembered_override: None,
        decision: None,
    });
    match tcp_res.outcome {
        ControllerChoiceOutcome::Resolved { choice } => {
            assert_eq!(choice.driver, ControllerDriverId::XToolV2);
            assert!(choice.requires_experimental_mode);
            assert_eq!(
                choice.selection,
                ExplicitControllerSelection::KnownDriver {
                    driver: ControllerDriverId::XToolV2,
                }
            );
        }
        other => panic!("expected Resolved for TCP xtool_v2, got {other:?}"),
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
    paired_session.disconnect().expect("disconnect after pair");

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
