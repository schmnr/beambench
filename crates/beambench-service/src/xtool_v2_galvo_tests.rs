use std::collections::BTreeMap;

use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::galvo::{GalvoEntrySettings, GalvoSourceKind};
use beambench_core::{AppSettings, CutEntry, Layer, MachineProfile, OperationType};
use beambench_planner::{ExecutionPlan, PlanSegment};
use beambench_xtool::v2_bgcode::decode_bgcode;
use beambench_xtool::{XToolV2JobFormat, XToolV2LaserSource, XToolV2Model};
use chrono::Utc;
use uuid::Uuid;

use crate::ServiceContext;
use crate::ops::profiles::apply_profile_preset;
use crate::xtool_v2_runtime::{
    build_v2_compile_config, compile_v2_job_for_profile, default_v2_galvo_profile,
};

fn test_ctx_with_profile() -> (ServiceContext, beambench_core::MachineProfileId) {
    let profile = MachineProfile::default();
    let profile_id = profile.id;
    let mut settings = AppSettings::default();
    settings.active_profile_id = Some(profile_id);
    settings.machine_profiles = vec![profile];
    (ServiceContext::with_settings(settings), profile_id)
}

fn unpack_xf_tar(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    assert_eq!(
        bytes.len() % 512,
        0,
        "ustar archive must be 512-byte aligned"
    );
    let mut files = BTreeMap::new();
    let mut offset = 0;
    while offset + 512 <= bytes.len() {
        let header = &bytes[offset..offset + 512];
        if header.iter().all(|&b| b == 0) {
            break;
        }
        assert_eq!(&header[257..262], b"ustar", "expected POSIX ustar magic");
        let name_end = header[..100].iter().position(|&b| b == 0).unwrap_or(100);
        let name = std::str::from_utf8(&header[..name_end])
            .expect("utf-8 tar path")
            .to_string();
        let size_field = std::str::from_utf8(&header[124..136])
            .expect("ascii tar size")
            .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
        let size = usize::from_str_radix(size_field, 8).expect("octal tar size");
        let data_start = offset + 512;
        let data_end = data_start + size;
        files.insert(name, bytes[data_start..data_end].to_vec());
        offset = data_start + size.div_ceil(512) * 512;
    }
    files
}

fn vector_segment(
    layer_id: &str,
    cut_entry_id: &str,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    power_percent: f64,
    speed_mm_min: f64,
) -> PlanSegment {
    PlanSegment::Vector {
        wait: Default::default(),
        polyline: vec![Point2D::new(x0, y0), Point2D::new(x1, y1)],
        closed: false,
        power_percent,
        speed_mm_min,
        layer_id: layer_id.to_string(),
        cut_entry_id: cut_entry_id.to_string(),
        perforation_enabled: false,
        perforation_on_ms: 0.0,
        perforation_off_ms: 0.0,
        source_object_id: None,
        source_subpath_index: None,
    }
}

fn plan_from_segments(segments: Vec<PlanSegment>, layer_order: Vec<String>) -> ExecutionPlan {
    ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        revision_hash: "xtool-v2-galvo-test".to_string(),
        created_at: Utc::now(),
        bounds: Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(50.0, 40.0)),
        total_distance_mm: 80.0,
        estimated_duration_secs: 1.0,
        segments,
        layer_order,
        failed_entries: Vec::new(),
        warnings: Vec::new(),
    }
}

#[test]
fn galvo_presets_populate_valid_sources_and_gantry_presets_clear_them() {
    let galvo_cases = [
        (
            "xtool_v2_f1",
            XToolV2Model::F1,
            vec![GalvoSourceKind::Diode, GalvoSourceKind::Fiber],
        ),
        (
            "xtool_v2_f1_ultra",
            XToolV2Model::F1Ultra,
            vec![GalvoSourceKind::Fiber, GalvoSourceKind::Diode],
        ),
        (
            "xtool_v2_f2_ultra",
            XToolV2Model::F2Ultra,
            vec![GalvoSourceKind::Fiber, GalvoSourceKind::Diode],
        ),
        (
            "xtool_v2_f2_ultra_uv",
            XToolV2Model::F2UltraUv,
            vec![GalvoSourceKind::Uv],
        ),
    ];

    for (preset_id, model, expected_kinds) in galvo_cases {
        let (ctx, profile_id) = test_ctx_with_profile();
        let applied = apply_profile_preset(&ctx, profile_id, preset_id).unwrap();
        let galvo = applied
            .profile
            .galvo
            .as_ref()
            .unwrap_or_else(|| panic!("{preset_id} must populate profile.galvo"));
        galvo
            .validate()
            .unwrap_or_else(|err| panic!("{preset_id} galvo settings invalid: {err}"));
        let (expected_w, expected_h) = model.default_bed_mm();
        assert_eq!(galvo.field_width_mm, expected_w);
        assert_eq!(galvo.field_height_mm, expected_h);
        let kinds: Vec<GalvoSourceKind> = galvo.sources.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds, expected_kinds,
            "source kinds mismatch for {preset_id}"
        );
        if model == XToolV2Model::F2Ultra {
            assert_eq!(galvo.sources[0].pulse_widths_ns.first(), Some(&200));
            assert!(galvo.sources[0].pulse_widths_ns.len() > 1);
            assert!(galvo.sources[1].pulse_widths_ns.is_empty());
        } else {
            assert!(galvo.sources.iter().all(|s| s.pulse_widths_ns.is_empty()));
        }

        // Switching to a gantry xTool V2 preset clears profile.galvo.
        let gantry = apply_profile_preset(&ctx, profile_id, "xtool_v2_p3").unwrap();
        assert!(gantry.profile.galvo.is_none());
    }

    for gantry_preset in ["xtool_v2_p2", "xtool_v2_p2s", "xtool_v2_p3", "xtool_v2_x1"] {
        let (ctx, profile_id) = test_ctx_with_profile();
        let applied = apply_profile_preset(&ctx, profile_id, gantry_preset).unwrap();
        assert!(
            applied.profile.galvo.is_none(),
            "{gantry_preset} must not populate profile.galvo"
        );
    }
}

#[test]
fn build_v2_compile_config_forwards_per_layer_galvo_settings_and_keeps_repeat_one() {
    let mut profile = MachineProfile::default();
    profile.firmware_type = "xtool_v2".to_string();
    profile.xtool_v2_model = Some("f2_ultra".to_string());
    profile.bed_width_mm = 220.0;
    profile.bed_height_mm = 220.0;
    profile.galvo = default_v2_galvo_profile(XToolV2Model::F2Ultra);

    let mut layer = Layer::new("Dual-source", OperationType::Line);
    let mut mopa_entry = CutEntry::new(OperationType::Line);
    mopa_entry.vector_settings.as_mut().unwrap().passes = 4;
    mopa_entry.galvo = Some(GalvoEntrySettings {
        source_id: Some("fiber".to_string()),
        frequency_khz: Some(80.0),
        pulse_width_ns: Some(150),
        ..GalvoEntrySettings::default()
    });

    let mut diode_entry = CutEntry::new(OperationType::Line);
    diode_entry.galvo = Some(GalvoEntrySettings {
        source_id: Some("diode".to_string()),
        frequency_khz: Some(45.0),
        ..GalvoEntrySettings::default()
    });

    let mopa_id = mopa_entry.id.to_string();
    let diode_id = diode_entry.id.to_string();
    layer.entries = vec![mopa_entry, diode_entry];

    let config =
        build_v2_compile_config(&profile, XToolV2Model::F2Ultra, 0.0, Some(&[layer])).unwrap();

    let mopa = config.resolve_layer(&mopa_id, "");
    assert_eq!(mopa.laser_source, XToolV2LaserSource::Mopa);
    assert_eq!(mopa.frequency_khz, 80.0);
    assert_eq!(mopa.pulse_width_ns, 150.0);
    // Planner already expands entry passes into ExecutionPlan segments.
    assert_eq!(mopa.repeat, 1);

    let diode = config.resolve_layer(&diode_id, "");
    assert_eq!(diode.laser_source, XToolV2LaserSource::Diode);
    assert_eq!(diode.frequency_khz, 45.0);
    assert_eq!(diode.repeat, 1);
}

#[test]
fn x_tool_rejects_stale_explicit_sources_in_both_directions() {
    for (model, id) in [
        (XToolV2Model::F2Ultra, "uv"),
        (XToolV2Model::F2UltraUv, "fiber"),
        (XToolV2Model::F2Ultra, "missing"),
    ] {
        let mut layer = Layer::new("source", OperationType::Line);
        layer.primary_entry_mut().galvo = Some(GalvoEntrySettings {
            source_id: Some(id.into()),
            ..Default::default()
        });
        let profile = MachineProfile {
            galvo: default_v2_galvo_profile(model),
            ..Default::default()
        };
        assert!(
            build_v2_compile_config(&profile, model, 0., Some(std::slice::from_ref(&layer)))
                .is_err()
        );
        layer.enabled = false;
        assert!(
            build_v2_compile_config(&profile, model, 0., Some(std::slice::from_ref(&layer)))
                .is_ok()
        );
        layer.enabled = true;
        layer.is_tool_layer = true;
        assert!(build_v2_compile_config(&profile, model, 0., Some(&[layer])).is_ok());
    }
}
#[test]
fn profile_cannot_expand_xtool_source_limits() {
    let model = XToolV2Model::F2Ultra;
    let mut galvo = default_v2_galvo_profile(model).unwrap();
    galvo.sources[0].frequency_khz_max = 5000.;
    galvo.sources[0].pulse_widths_ns.push(999);
    let profile = MachineProfile {
        galvo: Some(galvo),
        ..Default::default()
    };
    for (frequency, width) in [(4500., 200), (80., 999), (4000., 500)] {
        let mut layer = Layer::new("source", OperationType::Line);
        layer.primary_entry_mut().galvo = Some(GalvoEntrySettings {
            source_id: Some("fiber".into()),
            frequency_khz: Some(frequency),
            pulse_width_ns: Some(width),
            ..Default::default()
        });
        assert!(build_v2_compile_config(&profile, model, 0., Some(&[layer])).is_err());
    }
}

#[test]
fn golden_xf_tar_structure_f2_ultra_mixed_mopa_and_diode() {
    let (ctx, profile_id) = test_ctx_with_profile();
    let applied = apply_profile_preset(&ctx, profile_id, "xtool_v2_f2_ultra").unwrap();

    let mut layer = Layer::new("Mixed", OperationType::Line);
    let mut mopa_entry = CutEntry::new(OperationType::Line);
    mopa_entry.galvo = Some(GalvoEntrySettings {
        source_id: Some("fiber".to_string()),
        frequency_khz: Some(80.0),
        pulse_width_ns: Some(100),
        ..GalvoEntrySettings::default()
    });
    let mut diode_entry = CutEntry::new(OperationType::Line);
    diode_entry.galvo = Some(GalvoEntrySettings {
        source_id: Some("diode".to_string()),
        ..GalvoEntrySettings::default()
    });

    let layer_id = layer.id.to_string();
    let mopa_id = mopa_entry.id.to_string();
    let diode_id = diode_entry.id.to_string();
    layer.entries = vec![mopa_entry, diode_entry];

    let plan = plan_from_segments(
        vec![
            vector_segment(&layer_id, &mopa_id, 10.0, 10.0, 50.0, 10.0, 75.0, 60_000.0),
            vector_segment(&layer_id, &diode_id, 10.0, 30.0, 50.0, 30.0, 40.0, 24_000.0),
        ],
        vec![layer_id],
    );

    let (compiled, is_engraving) = compile_v2_job_for_profile(
        &plan,
        &applied.profile,
        XToolV2Model::F2Ultra,
        0.0,
        Some(&[layer]),
    )
    .expect("compile mixed F2 Ultra job");
    assert_eq!(compiled.format, XToolV2JobFormat::XfTar);
    assert_eq!(compiled.filename, "tmp.xf");
    assert!(!is_engraving);

    let files = unpack_xf_tar(&compiled.bytes);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        vec![
            "border.gcode",
            "description.json",
            "motion.bgcode",
            "preview.jpg"
        ]
    );
    // preview.jpg starts with JPEG SOI marker.
    assert_eq!(&files["preview.jpg"][..2], &[0xff, 0xd8]);

    let motion = decode_bgcode(&files["motion.bgcode"]);
    assert!(motion.contains("# GS004-4 HEAD\n"), "motion:\n{motion}");
    assert!(
        motion.contains("G22\nG90\nG00H0100\nG00Q80\nG04P01\nM0523P40\n"),
        "expected MOPA header with 100ns/80kHz in motion:\n{motion}"
    );
    assert!(
        motion.contains("G21\nG90\nG04P01\nM0523P40\n"),
        "expected Diode G21 header in motion:\n{motion}"
    );

    let desc: serde_json::Value =
        serde_json::from_slice(&files["description.json"]).expect("valid description.json");
    assert_eq!(desc["mode"], "LASER_PLANE");
    assert_eq!(desc["light"], "mixed");
    let params = desc["processingParams"]
        .as_array()
        .expect("processingParams");
    assert_eq!(params.len(), 2);

    assert_eq!(params[0]["processingLightSource"], "red");
    assert_eq!(params[0]["pulseWidth"], 100);
    assert_eq!(params[0]["mopaFrequency"], 80);
    assert_eq!(params[0]["repeat"], 1);
    assert_eq!(params[0]["power"], 75);
    assert_eq!(params[0]["speed"], 1000);
    assert_eq!(params[0]["layer_id"], 1);
    assert_eq!(params[0]["priority_id"], 11);

    assert_eq!(params[1]["processingLightSource"], "blue");
    assert_eq!(params[1]["repeat"], 1);
    assert_eq!(params[1]["power"], 40);
    assert_eq!(params[1]["speed"], 400);
    assert_eq!(params[1]["layer_id"], 2);
    assert_eq!(params[1]["priority_id"], 21);
}

#[test]
fn golden_xf_tar_structure_f2_ultra_uv_and_f1_ir() {
    // 1. F2 Ultra UV: GS009-4 marker, G22 + G0Q<freq>, no G0H, light="uv", no processingLightSource.
    let (ctx, profile_id) = test_ctx_with_profile();
    let uv_profile = apply_profile_preset(&ctx, profile_id, "xtool_v2_f2_ultra_uv")
        .unwrap()
        .profile;
    let mut uv_layer = Layer::new("UV", OperationType::Line);
    let mut uv_entry = CutEntry::new(OperationType::Line);
    uv_entry.galvo = Some(GalvoEntrySettings {
        source_id: Some("uv".to_string()),
        frequency_khz: Some(55.0),
        pulse_width_ns: Some(200), // must be ignored on UV
        ..GalvoEntrySettings::default()
    });
    let uv_layer_id = uv_layer.id.to_string();
    let uv_entry_id = uv_entry.id.to_string();
    uv_layer.entries = vec![uv_entry];
    let uv_plan = plan_from_segments(
        vec![vector_segment(
            &uv_layer_id,
            &uv_entry_id,
            20.0,
            20.0,
            40.0,
            20.0,
            50.0,
            30_000.0,
        )],
        vec![uv_layer_id],
    );
    let (uv_job, _) = compile_v2_job_for_profile(
        &uv_plan,
        &uv_profile,
        XToolV2Model::F2UltraUv,
        0.0,
        Some(&[uv_layer]),
    )
    .expect("compile UV job");
    let uv_files = unpack_xf_tar(&uv_job.bytes);
    let uv_motion = decode_bgcode(&uv_files["motion.bgcode"]);
    assert!(uv_motion.contains("# GS009-4 HEAD\n"));
    assert!(
        uv_motion.contains("G22\nG90\nG00Q55\nG04P01\nM0523P40\n"),
        "uv motion:\n{uv_motion}"
    );
    assert!(
        !uv_motion.contains("G00H") && !uv_motion.contains("G0H"),
        "UV motion must not emit G0H"
    );
    let uv_desc: serde_json::Value = serde_json::from_slice(&uv_files["description.json"]).unwrap();
    assert_eq!(uv_desc["light"], "uv");
    assert_eq!(uv_desc["processingParams"][0]["frequency"], 55);
    assert!(
        uv_desc["processingParams"][0]
            .get("processingLightSource")
            .is_none()
    );

    // 2. F1 selecting its secondary 1064 nm IR source ("ir") emits G22 / light="red".
    let f1_profile = apply_profile_preset(&ctx, profile_id, "xtool_v2_f1")
        .unwrap()
        .profile;
    let mut f1_layer = Layer::new("F1 IR", OperationType::Line);
    let mut f1_entry = CutEntry::new(OperationType::Line);
    f1_entry.galvo = Some(GalvoEntrySettings {
        source_id: Some("ir".to_string()),
        frequency_khz: Some(50.0),
        ..GalvoEntrySettings::default()
    });
    let f1_layer_id = f1_layer.id.to_string();
    let f1_entry_id = f1_entry.id.to_string();
    f1_layer.entries = vec![f1_entry];
    let f1_plan = plan_from_segments(
        vec![vector_segment(
            &f1_layer_id,
            &f1_entry_id,
            10.0,
            10.0,
            30.0,
            10.0,
            60.0,
            18_000.0,
        )],
        vec![f1_layer_id],
    );
    let (f1_job, _) = compile_v2_job_for_profile(
        &f1_plan,
        &f1_profile,
        XToolV2Model::F1,
        0.0,
        Some(&[f1_layer]),
    )
    .expect("compile F1 IR job");
    let f1_files = unpack_xf_tar(&f1_job.bytes);
    let f1_motion = decode_bgcode(&f1_files["motion.bgcode"]);
    assert!(
        f1_motion.contains("G22\nG90\nG00Q50\n")
            && !f1_motion.contains("G00H")
            && !f1_motion.contains("G0H"),
        "f1 motion:\n{f1_motion}"
    );
    let f1_desc: serde_json::Value = serde_json::from_slice(&f1_files["description.json"]).unwrap();
    assert!(f1_desc["processingParams"][0].get("pulseWidth").is_none());
    assert_eq!(f1_desc["light"], "red");
    assert_eq!(
        f1_desc["processingParams"][0]["processingLightSource"],
        "red"
    );
    assert_eq!(f1_desc["processingParams"][0]["mopaFrequency"], 50);
}
