use super::*;
use UnsupportedReason::*;
use beambench_common::{ControllerDriverId, ControllerSelection};
use beambench_core::MachineConnectionPreference;

fn target<'a>(data: &'a Catalog, id: &str) -> &'a Target {
    data.targets
        .iter()
        .find(|t| t.matches_id(id))
        .unwrap_or_else(|| panic!("Missing {id}"))
}

fn rejected(t: &Target, id: &str, reason: UnsupportedReason) {
    let fixture = FIXTURES.iter().find(|f| f.id == id).unwrap();
    let (row, trace) = check_with_trace(t, fixture);
    assert_eq!(row.status, Status::Unsupported, "{row:?}");
    assert_eq!(row.reason, Some(reason), "{row:?}");
    assert!(
        trace.is_none() && row.motions == 0 && !row.detail.is_empty(),
        "{row:?}"
    );
}

#[test]
fn controller_aliases_share_coverage_but_saved_profiles_are_independent() {
    let _guard = crate::test_support::PersistTestGuard::new();
    let data = release_catalog();
    for t in data.targets.iter().filter(|t| t.driver == "xtool_v2") {
        assert_eq!(t.kind, "controller");
        let id = t.id.strip_prefix("controller:").unwrap();
        assert_eq!(t.preset_id.as_deref(), Some(id));
        assert!(t.matches_id(&format!("preset:{id}")));
    }
    let alias = "preset:xtool_d1_5w_10w_usb";
    let controller = target(&data, alias);
    assert_eq!(controller.id, "controller:xtool_d1");
    let profile = controller.profile.clone();
    let saved_id = format!("profile:{}", profile.id);
    let ctx = ServiceContext::with_settings(AppSettings {
        machine_profiles: vec![profile],
        ..Default::default()
    });
    let rows = matrix(
        &ctx,
        &[alias.into(), controller.id.clone(), saved_id.clone()],
    )
    .unwrap();
    assert_eq!(rows.len(), FIXTURES.len() * 2);
    assert!(
        rows[..FIXTURES.len()]
            .iter()
            .all(|r| r.target_id == controller.id)
    );
    assert!(
        rows[FIXTURES.len()..]
            .iter()
            .all(|r| r.target_id == saved_id)
    );
    assert!(trace(&ctx, "preset:xtool_v2_f1", "vector").is_ok());
}

#[test]
fn laserpecker_presets_never_inherit_generic_accessory_passes() {
    let data = release_catalog();
    let mut count = 0;
    for t in &data.targets {
        let Some(id) = t
            .preset_id
            .as_deref()
            .filter(|p| p.starts_with("laserpecker_"))
        else {
            continue;
        };
        count += 1;
        assert_eq!(t.driver, "laserpecker", "{id}");
        assert!(!t.z && !t.rotary);
        rejected(t, "focus", Unverified);
        if matches!(
            id,
            "laserpecker_lx1"
                | "laserpecker_lp2_plus"
                | "laserpecker_lp4"
                | "laserpecker_lp4_450nm"
                | "laserpecker_lp4_1064nm"
        ) {
            let trace = compile(t, "rotary", None).unwrap();
            assert!(trace.fidelity.contains("chuck"));
            continue;
        }
        rejected(
            t,
            "rotary",
            if id.contains("_slide") {
                ModeRestriction
            } else {
                DriverUnsupported
            },
        );
    }
    assert!(count >= 15);
    let lx = target(&data, "preset:laserpecker_lx2");
    assert!(
        compile(lx, "vector", None)
            .unwrap()
            .warnings
            .iter()
            .any(|s| s.contains("START_PRINT"))
    );

    // A normal LP preset overrides a stale serial preference, just as in
    // the desktop. LX can still use an explicitly selected saved driver.
    for (id, expected) in [
        ("preset:laserpecker_lp4_450nm", "laserpecker"),
        ("preset:laserpecker_lx1", "grbl"),
    ] {
        let mut profile = target(&data, id).profile.clone();
        profile.connection_preference = Some(MachineConnectionPreference::Serial {
            controller_selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            port_name: "unused".into(),
            baud_rate: 115200,
        });
        assert_eq!(
            catalog::targets(vec![], vec![profile])
                .last()
                .unwrap()
                .driver,
            expected
        );
    }
}

#[test]
fn saved_lx_depth_map_selection_survives_endpoint_removal() {
    use beambench_planner::DepthMapOutput;
    let data = release_catalog();
    for id in ["laserpecker_lx1", "laserpecker_lx1_max", "laserpecker_lx2"] {
        let stock = target(&data, &format!("preset:{id}"));
        assert_eq!(stock.depth_map_output, DepthMapOutput::Unsupported);
        let mut job = fixtures::build(stock, &mut stock.profile.clone(), "grayscale").unwrap();
        let raster = job.layers[0]
            .primary_entry_mut()
            .raster_settings
            .as_mut()
            .unwrap();
        raster.mode = beambench_common::RasterMode::DepthMap;
        raster.depth_layers = 4;
        assert!(compile(stock, "current", Some(job.clone())).is_err());
        for selection in [
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::FluidNc,
            },
            ControllerSelection::KnownDriver {
                driver: ControllerDriverId::GrblHal,
            },
            ControllerSelection::GenericGrblCompatible,
        ] {
            let mut profile = stock.profile.clone();
            profile.connection_preference = Some(MachineConnectionPreference::Network {
                controller_selection: selection,
                host: "ignored".into(),
                port: 8888,
            });
            let t = catalog::targets(vec![], vec![profile]).pop().unwrap();
            assert!(t.profile.connection_preference.is_none());
            assert_eq!(t.depth_map_output, DepthMapOutput::Grbl);
            let trace = compile(&t, "current", Some(job.clone())).unwrap();
            assert!(trace.motions.iter().any(|m| m.power > 0.));
        }
    }
}

#[test]
fn rejected_operations_keep_their_specific_reasons() {
    let data = release_catalog();
    for (id, fixture, reason) in [
        ("controller:xtool_d1", "focus", HardwareLimit),
        ("controller:lihuiyu", "grayscale", HardwareLimit),
        ("controller:lihuiyu", "rotary", Unverified),
        ("controller:xtool_m1", "dots", Unverified),
        ("controller:xtool_v2_x1", "rotary", DriverUnsupported),
        ("preset:aliencell_x1_lite_wifi", "rotary", DriverUnsupported),
        ("controller:bsl", "dots", DriverUnsupported),
        ("controller:smoothieware", "dots", ModeRestriction),
        ("export:hpgl", "rotary", ModeRestriction),
    ] {
        rejected(target(&data, id), fixture, reason);
    }
}

#[test]
fn bsl_uv_and_co2_presets_supply_a_marking_trace() {
    let data = release_catalog();
    for id in [
        "cloudray_tr_uv",
        "commarker_cox",
        "commarker_omni_x",
        "commarker_omni_xe",
        "commarker_omni_xe_150mm",
        "monport_gm_pro_uv",
        "monport_gm_uv",
        "sculpfun_v12",
        "sculpfun_v5",
        "sculpfun_v5_70mm",
        "xlaserlab_e3",
        "xlaserlab_e3_7w_150mm",
        "xlaserlab_e3_10w_150mm",
        "xlaserlab_e3_10w_70mm",
    ] {
        let t = target(&data, &format!("preset:{id}"));
        assert!(!t.status_only, "{id}");
        assert_eq!(check(t, &FIXTURES[0]).status, Status::Passed, "{id}");
    }
}

#[test]
fn a_saved_jcz_galvo_keeps_its_board_after_replacing_a_serial_profile() {
    let data = release_catalog();
    for firmware in ["jcz", "jcz_lmc", "jcz_galvo", "ezcad2", "ezcad2_lite"] {
        let mut profile = target(&data, "controller:jcz").profile.clone();
        profile.firmware_type = firmware.into();
        profile.connection_preference = Some(MachineConnectionPreference::Serial {
            controller_selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Grbl,
            },
            port_name: "unused".into(),
            baud_rate: 115200,
        });
        let t = catalog::targets(vec![], vec![profile]).pop().unwrap();
        assert_eq!(t.driver, "jcz");
        assert_eq!(check(&t, &FIXTURES[0]).status, Status::Passed);
        let trace = compile(&t, "dots", None).unwrap();
        let marks: Vec<_> = trace.motions.iter().filter(|m| m.power > 0.).collect();
        assert!(marks.len() > 1);
        assert!(
            marks
                .iter()
                .all(|m| m.command == "LMC LaserOnPoint" && m.ms == 20.)
        );
        assert!(!trace.motions.iter().any(|m| m.command == "LMC MarkTo"));
    }
}

#[test]
fn a_saved_bsl_preset_with_stale_grbl_and_fiber_settings_stays_status_only() {
    let data = release_catalog();
    let mut profile = target(&data, "preset:commarker_cox").profile.clone();
    profile.galvo.as_mut().unwrap().sources[0].kind = beambench_core::galvo::GalvoSourceKind::Fiber;
    profile.connection_preference = Some(MachineConnectionPreference::Serial {
        controller_selection: ControllerSelection::KnownDriver {
            driver: ControllerDriverId::Grbl,
        },
        port_name: "unused".into(),
        baud_rate: 115200,
    });
    let t = catalog::targets(vec![], vec![profile]).pop().unwrap();
    assert_eq!(t.driver, "bsl");
    rejected(&t, "vector", DriverUnsupported);
    assert!(
        generate(&t, "vector", None)
            .unwrap_err()
            .contains(crate::bsl_runtime::NEEDS_OWN_SETTINGS)
    );
    assert_eq!(
        check(&t, &FIXTURES[0]).detail,
        crate::bsl_runtime::NEEDS_OWN_SETTINGS
    );
    let job = fixtures::build(
        target(&data, "controller:bsl"),
        &mut t.profile.clone(),
        "vector",
    )
    .unwrap();
    let err = compile(&t, "current", Some(job)).unwrap_err();
    assert!(
        err.contains(crate::bsl_runtime::NEEDS_OWN_SETTINGS),
        "{err}"
    );
}

#[test]
fn saved_d1_wrong_origin_is_a_mode_restriction() {
    let data = release_catalog();
    let mut profile = target(&data, "controller:xtool_d1").profile.clone();
    profile.firmware_type = "xtool_d1".into();
    profile.origin = beambench_core::WorkspaceOrigin::BottomLeft;
    let t = catalog::targets(vec![], vec![profile]).pop().unwrap();
    assert_eq!(t.driver, "xtool_d1");
    rejected(&t, "vector", ModeRestriction);
}

#[test]
fn unknown_user_macro_is_a_replay_gap_but_a_bundled_regression_fails() {
    let profile = MachineProfile {
        firmware_type: "grbl".into(),
        job_header_gcode: "M9999".into(),
        ..Default::default()
    };
    let mut targets = catalog::targets(vec![], vec![profile]);
    let mut t = targets.pop().unwrap();
    rejected(&t, "vector", SimulatorGap);
    t.kind = "preset";
    let (row, trace) = check_with_trace(&t, &FIXTURES[0]);
    assert_eq!(row.status, Status::Failed, "{row:?}");
    assert!(row.reason.is_none() && trace.is_none());
}

#[test]
fn an_unrelated_failure_or_silent_omission_cannot_verify_a_limitation() {
    let data = release_catalog();
    let d1 = target(&data, "controller:xtool_d1");
    assert!(limitations::check(d1, "focus", Err("Invalid workspace.".into())).is_err());
    assert!(limitations::check(d1, "focus", generate(d1, "passes", None)).is_err());

    let lp = target(&data, "preset:laserpecker_lx2");
    assert!(!lp.z);
    assert!(limitations::check(lp, "focus", generate(lp, "passes", None)).is_err());
    let m1 = target(&data, "controller:xtool_m1");
    let job = fixtures::build(m1, &mut m1.profile.clone(), "dots").unwrap();
    assert!(
        compile(m1, "current", Some(job))
            .unwrap_err()
            .starts_with("unsupported: ")
    );
    let mut trace = generate(m1, "dots", None).unwrap();
    trace.motions.retain(|m| !m.command.starts_with("G4 "));
    assert!(limitations::check(m1, "dots", Ok(trace)).is_err());
    let hpgl = target(&data, "export:hpgl");
    let mut trace = generate(hpgl, "grayscale", None).unwrap();
    trace.warnings.clear();
    assert!(limitations::check(hpgl, "grayscale", Ok(trace)).is_err());
    let mut missing = data
        .targets
        .into_iter()
        .find(|t| t.id == "controller:bsl")
        .unwrap();
    missing.status_only = true;
    assert_eq!(check(&missing, &FIXTURES[0]).status, Status::Failed);
}

#[test]
fn native_chucks_rotate_the_marked_surface_and_leave_flat_profiles_intact() {
    let data = release_catalog();
    let mut d1 = 0;
    let mut lp = 0;
    for t in &data.targets {
        let pitch = match (t.driver, t.preset_id.as_deref()) {
            ("xtool_d1", _) => {
                d1 += 1;
                128.
            }
            ("laserpecker", Some("laserpecker_lx1")) => {
                lp += 1;
                32.
            }
            (
                "laserpecker",
                Some(
                    "laserpecker_lp2_plus"
                    | "laserpecker_lp4"
                    | "laserpecker_lp4_450nm"
                    | "laserpecker_lp4_1064nm",
                ),
            ) => {
                lp += 1;
                256.
            }
            _ => continue,
        };
        let trace = compile(t, "rotary", None).unwrap();
        let side = (t.width.min(t.height) * 0.12).min(16.);
        let sign = if t.driver == "xtool_d1" { -1. } else { 1. };
        let angle = side * 3.6 * sign;
        let start = trace.motions.first().unwrap();
        assert_eq!(start.a, 0.);
        let marks: Vec<_> = trace.motions.iter().filter(|m| m.power > 0.).collect();
        assert_eq!(marks.len(), 4, "{}", t.id);
        assert!(
            marks
                .iter()
                .all(|m| (m.power - 45.).abs() < 0.3 && m.z == 0.)
        );
        for (m, a) in marks.iter().zip([0., angle, angle, 0.]) {
            assert!((m.a - a).abs() < 0.001, "{} {m:?}", t.id);
        }
        assert!(trace.motions.last().unwrap().a.abs() < 1e-6);
        let mut profile = t.profile.clone();
        let mut job = fixtures::build(t, &mut profile, "rotary").unwrap();
        assert_eq!(profile.rotary_mm_per_rotation, pitch);
        profile.rotary_reverse_direction = true;
        profile.rotary_object_diameter_mm *= 2.;
        let mut altered = t.clone();
        altered.profile = profile;
        job.start_from = beambench_common::StartFromMode::CurrentPosition;
        let altered_trace = compile(&altered, "current", Some(job.clone())).unwrap();
        assert_eq!(altered_trace.motions[0].a, 0.);
        assert!(altered_trace.motions.last().unwrap().a.abs() < 0.001);
        if t.driver == "xtool_d1" {
            altered.profile.rotary_object_diameter_mm = 135.;
            job.job_origin = beambench_common::AnchorPoint::Center;
            let centered = compile(&altered, "current", Some(job)).unwrap();
            let head = &centered.motions[0];
            assert_eq!(head.a, 0.);
            assert!((head.y - 67.5 * std::f64::consts::PI).abs() < 1e-6);
            for m in centered.motions.iter().filter(|m| m.power > 0.) {
                assert!(((m.y - head.y).abs() - side / 2.).abs() < 0.001);
                assert!(((m.x - head.x).abs() - side / 2.).abs() < 0.001);
                assert!((m.a - (m.y - head.y) * 360. / (135. * std::f64::consts::PI)).abs() < 1e-6);
            }
        } else {
            let settings = job.layers[0]
                .primary_entry_mut()
                .vector_settings
                .as_mut()
                .unwrap();
            settings.dot_mode_enabled = true;
            settings.dot_time_ms = 20.;
            settings.dot_spacing_mm = 2.;
            let dots = compile(&altered, "current", Some(job)).unwrap();
            assert!(dots.motions.iter().any(|m| m.power > 0. && m.ms == 20.));
        }
        assert!(
            altered_trace
                .motions
                .iter()
                .any(|m| m.power > 0. && (m.a + angle / 2.).abs() < 0.01),
            "{}",
            t.id
        );
        assert!(
            compile(t, "vector", None)
                .unwrap()
                .motions
                .iter()
                .all(|m| m.a == 0.)
        );
    }
    assert_eq!((d1, lp), (10, 5));
}

#[test]
fn native_focus_marks_both_complete_squares_then_restores_height_without_power() {
    let data = release_catalog();
    for model in ["f2_ultra", "f2_ultra_uv", "p3"] {
        let t = target(&data, &format!("controller:xtool_v2_{model}"));
        let tr = compile(t, "focus", None).unwrap();
        let heights: Vec<_> = tr
            .motions
            .iter()
            .filter(|m| m.power > 0.)
            .map(|m| m.z)
            .collect();
        assert_eq!(heights, [0., 0., 0., 0., -0.5, -0.5, -0.5, -0.5], "{model}");
        let lifts: Vec<_> = tr.motions.windows(2).filter(|p| p[0].z != p[1].z).collect();
        assert_eq!(lifts.len(), 2);
        for p in lifts {
            assert_eq!((p[1].x, p[1].y, p[1].power), (p[0].x, p[0].y, 0.));
            assert_eq!(p[1].ms, if model == "p3" { 12.5 } else { 50. });
        }
        assert_eq!(tr.motions.last().unwrap().z, 0.);
        let mut profile = t.profile.clone();
        let mut job = fixtures::build(t, &mut profile, "focus").unwrap();
        let mut edited = t.clone();
        edited.profile = profile;
        job.layers[0].primary_entry_mut().z_step_per_pass_mm = -0.25;
        let current = compile(&edited, "current", Some(job.clone())).unwrap();
        assert!(
            current
                .motions
                .iter()
                .any(|m| m.power > 0. && (m.z + 0.25).abs() < 1e-6)
        );
        let entry = job.layers[0].primary_entry_mut();
        entry.z_step_per_pass_mm = -0.1234;
        entry.vector_settings.as_mut().unwrap().passes = 3;
        let tr = compile(&edited, "current", Some(job.clone())).unwrap();
        let z: Vec<_> = tr
            .motions
            .iter()
            .filter(|m| m.power > 0.)
            .map(|m| (1000. * m.z).round() as i32)
            .collect();
        assert_eq!(
            z,
            [0, 0, 0, 0, -123, -123, -123, -123, -247, -247, -247, -247]
        );
        assert_eq!(tr.motions.last().unwrap().z, 0.);
        job.layers[0].primary_entry_mut().z_step_per_pass_mm = -4.;
        assert!(compile(&edited, "current", Some(job)).is_err());
    }
    for model in ["p2", "p2s", "f1", "f1_ultra", "x1"] {
        rejected(
            target(&data, &format!("controller:xtool_v2_{model}")),
            "focus",
            Unverified,
        );
    }
}

#[test]
fn x1_accessories_are_model_specific() {
    let data = release_catalog();
    for id in ["preset:aliencell_e1_wifi", "preset:aliencell_x1_lite_wifi"] {
        rejected(target(&data, id), "rotary", DriverUnsupported);
        rejected(target(&data, id), "focus", Unverified);
    }
    let t = target(&data, "controller:aliencell_wifi");
    let focus = compile(t, "focus", None).unwrap();
    let heights: Vec<_> = focus
        .motions
        .iter()
        .filter(|m| m.power > 0.)
        .map(|m| m.z)
        .collect();
    assert_eq!(heights, [0., 0., 0., 0., -0.5, -0.5, -0.5, -0.5]);
    let lifts: Vec<_> = focus
        .motions
        .windows(2)
        .filter(|p| p[0].z != p[1].z)
        .collect();
    assert_eq!(lifts.len(), 2);
    assert_eq!(lifts[0][1].command, "G0Z0.500");
    assert_eq!(lifts[1][1].command, "G0Z0");
    for p in lifts {
        assert_eq!((p[1].x, p[1].y, p[1].power), (p[0].x, p[0].y, 0.));
    }
    let mut saved = t.clone();
    let mut job = fixtures::build(t, &mut saved.profile, "focus").unwrap();
    job.layers[0].primary_entry_mut().z_step_per_pass_mm = -0.25;
    let changed = compile(&saved, "current", Some(job.clone())).unwrap();
    assert_eq!(
        changed
            .motions
            .iter()
            .filter(|m| m.power > 0. && m.z == -0.25)
            .count(),
        4
    );
    job.layers[0].primary_entry_mut().z_step_per_pass_mm = -6.;
    assert!(compile(&saved, "current", Some(job)).is_err());
    let rotary = compile(t, "rotary", None).unwrap();
    let start = rotary.motions.first().unwrap();
    let end = rotary.motions.last().unwrap();
    assert_eq!((start.x, start.y), (2., 2.));
    assert_eq!((end.x, end.y, end.a, end.power), (start.x, start.y, 0., 0.));
    let marks: Vec<_> = rotary.motions.iter().filter(|m| m.power > 0.).collect();
    assert_eq!(marks.len(), 4);
    for (m, angle) in marks.iter().zip([0., 57.6, 57.6, 0.]) {
        assert!((m.a - angle).abs() < 0.001);
        assert_eq!(m.power, 45.);
        assert!((m.ms - 800.).abs() < 0.01);
    }
    let job = fixtures::build(t, &mut saved.profile, "rotary").unwrap();
    saved.profile.rotary_object_diameter_mm *= 2.;
    saved.profile.rotary_reverse_direction = true;
    let reverse = compile(&saved, "current", Some(job)).unwrap();
    assert!(
        reverse
            .motions
            .iter()
            .any(|m| m.power > 0. && (m.a + 28.8).abs() < 0.001)
    );
    assert_eq!(reverse.motions.last().unwrap().a, 0.);
}
