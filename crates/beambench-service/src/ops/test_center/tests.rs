mod coverage;
use super::*;
use beambench_core::AppSettings;
use std::collections::HashSet;

#[test]
fn every_bundled_target_runs_every_applicable_fixture() {
    let presets = profiles::release_presets();
    let ids: HashSet<_> = presets.iter().map(|p| format!("preset:{}", p.id)).collect();
    let targets = catalog::targets(presets, Vec::new());
    let actual: HashSet<_> = targets.iter().map(|t| t.id.clone()).collect();
    assert_eq!(actual.len(), targets.len(), "duplicate virtual machine ID");
    let represented: Vec<_> = targets
        .iter()
        .filter_map(|t| t.preset_id.as_ref().map(|p| format!("preset:{p}")))
        .collect();
    assert_eq!(
        represented.len(),
        ids.len(),
        "a stock preset was counted twice"
    );
    assert_eq!(ids, represented.into_iter().collect());
    for driver in [
        "grbl",
        "generic_grbl",
        "grbl_hal",
        "fluid_nc",
        "laserpecker",
        "marlin",
        "snapmaker",
        "smoothieware",
        "xtool_d1",
        "xtool_m1",
        "xtool_v2",
        "aliencell_wifi",
        "jcz",
        "bsl",
        "ruida",
        "lihuiyu",
        "trocen",
        "topwisdom",
        "hpgl",
    ] {
        assert!(
            targets
                .iter()
                .any(|t| t.driver == driver && t.kind != "preset"),
            "{driver}"
        );
    }
    assert_eq!(
        targets
            .iter()
            .filter(|t| t.driver == "xtool_v2" && t.kind == "controller")
            .count(),
        8
    );
    let rows: Vec<_> = release_catalog().targets.iter().flat_map(rows).collect();
    assert_eq!(rows.len(), targets.len() * FIXTURES.len());
    let mut failures = Vec::new();
    for (target, batch) in targets.iter().zip(rows.as_chunks::<{ FIXTURES.len() }>().0) {
        for (row, job) in batch.iter().zip(FIXTURES) {
            assert_eq!(row.target_id, target.id);
            assert_eq!(row.fixture_id, job.id);
            let accessory = matches!(job.id, "focus" | "rotary");
            assert_eq!(row.scope == Scope::SyntheticAccessory, accessory, "{row:?}");
            assert_eq!(
                row.reason.is_some(),
                row.status == Status::Unsupported,
                "{row:?}"
            );
            match row.status {
                Status::Passed => {
                    assert_eq!(
                        row.detail.contains("adds a virtual accessory"),
                        accessory,
                        "{row:?}"
                    );
                    assert!(
                        !row.fidelity.is_empty()
                            && row.motions > 0
                            && row.ms.is_finite()
                            && row.ms > 0.,
                        "{row:?}"
                    );
                }
                Status::Unsupported => {
                    assert!(!row.detail.is_empty());
                    if matches!(job.id, "vector" | "passes" | "raster") {
                        assert!(
                            target.driver == "bsl"
                                && target.kind == "preset"
                                && row.detail.contains("fiber or diode"),
                            "{row:?}"
                        );
                    }
                }
                Status::Failed | Status::Untested => failures.push(row),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{:?}",
        &failures[..failures.len().min(10)]
    );
}

#[test]
fn current_job_and_batch_are_isolated_from_service_and_profile_secrets() {
    use beambench_common::{ControllerDriverId, ControllerSelection};
    use beambench_core::MachineConnectionPreference;
    let _guard = crate::test_support::PersistTestGuard::new();
    let profile = MachineProfile {
        notes: "PRIVATE_NOTES".into(),
        network_camera_url: Some("http://PRIVATE_CAMERA".into()),
        connection_preference: Some(MachineConnectionPreference::Serial {
            controller_selection: ControllerSelection::KnownDriver {
                driver: ControllerDriverId::Snapmaker,
            },
            port_name: "PRIVATE_PORT".into(),
            baud_rate: 115200,
        }),
        ..Default::default()
    };
    let id = format!("profile:{}", profile.id);
    let ctx = ServiceContext::with_settings(AppSettings {
        machine_profiles: vec![profile.clone()],
        ..Default::default()
    });
    let data = catalog(&ctx).unwrap();
    assert!(!data.has_project);
    assert!(trace(&ctx, &id, "current").is_err());
    let serialized = serde_json::to_string(&data).unwrap();
    assert!(!serialized.contains("PRIVATE_"));
    let saved = data.targets.iter().find(|t| t.id == id).unwrap();
    assert_eq!(saved.driver, "snapmaker");
    assert!(saved.profile.connection_preference.is_none());
    let job = fixtures::build(saved, &mut profile.clone(), "vector").unwrap();
    *ctx.project.lock().unwrap() = Some(job.clone());
    let output = trace(&ctx, &id, "current").unwrap();
    assert!(output.motions.iter().any(|m| m.power > 0.));
    assert!(matrix(&ctx, &[]).is_err());
    assert!(matrix(&ctx, &vec![id.clone(); 13]).is_err());
    assert!(matrix(&ctx, &["missing".into()]).is_err());
    let batch = matrix(&ctx, &[id]).unwrap();
    assert_eq!(batch.len(), FIXTURES.len());
    assert!(
        batch.iter().all(|r| r.status == Status::Passed),
        "{batch:?}"
    );
    assert_eq!(ctx.project.lock().unwrap().as_ref(), Some(&job));
    assert_eq!(ctx.settings.lock().unwrap().machine_profiles, [profile]);
    assert!(ctx.session.lock().unwrap().is_none());
    assert!(ctx.job.lock().unwrap().is_none());
    assert!(ctx.plan_cache.lock().unwrap().is_none());
    assert!(!ctx.history.lock().unwrap().state().can_undo);
}

#[test]
fn unsupported_untested_and_failed_results_stay_distinct() {
    let mut targets = catalog::targets(
        Vec::new(),
        vec![MachineProfile {
            firmware_type: "future_driver".into(),
            ..Default::default()
        }],
    );
    let unknown = targets.pop().unwrap();
    assert_eq!(check(&unknown, &FIXTURES[0]).status, Status::Untested);
    let hpgl = targets.iter().find(|t| t.driver == "hpgl").unwrap();
    assert_eq!(
        check(hpgl, FIXTURES.iter().find(|f| f.id == "dots").unwrap()).status,
        Status::Unsupported
    );
    let mut target = targets.remove(0);
    assert!(compile(&target, "invalid", None).is_err());
    target.width = 0.;
    assert_eq!(check(&target, &FIXTURES[0]).status, Status::Failed);
}

#[test]
fn incomplete_or_invalid_output_cannot_pass() {
    let targets = catalog::targets(Vec::new(), Vec::new());
    let target = &targets[0];
    let mut trace = Trace::new("test");
    for m in [
        Motion {
            x: f64::NAN,
            ..Default::default()
        },
        Motion {
            power: 101.,
            ..Default::default()
        },
        Motion {
            ms: -1.,
            ..Default::default()
        },
    ] {
        assert!(trace.push(m).is_err());
    }
    trace.push(Motion::default()).unwrap();
    assert!(validate(target, "current", &trace).is_err());
    trace
        .push(Motion {
            ms: 10.,
            x: target.width + 1.,
            power: 20.,
            ..Default::default()
        })
        .unwrap();
    assert!(validate(target, "current", &trace).is_err());
    let trace = compile(target, "vector", None).unwrap();
    for fixture in ["passes", "focus", "rotary", "dots"] {
        assert!(validate(target, fixture, &trace).is_err(), "{fixture}");
    }
    let mut raster = compile(target, "raster", None).unwrap();
    raster.motions.retain(|m| m.x <= target.width / 2. + 2.);
    assert!(
        validate(target, "raster", &raster)
            .unwrap_err()
            .contains("overscan")
    );
    let mut dots = compile(target, "dots", None).unwrap();
    for m in &mut dots.motions {
        if m.power > 0. {
            m.ms = 20000.;
        }
    }
    assert!(validate(target, "dots", &dots).is_err());
    let mut missing = trace;
    missing.motions.truncate(5);
    assert!(validate(target, "vector", &missing).is_err());
}

#[test]
fn virtual_limits_and_d1_start_mode_are_checked_before_encoding() {
    let registry = catalog::targets(profiles::release_presets(), Vec::new());
    let target = registry
        .iter()
        .find(|t| t.id == "controller:xtool_d1")
        .unwrap();
    let mut job = fixtures::build(target, &mut target.profile.clone(), "vector").unwrap();
    job.start_from = beambench_common::StartFromMode::AbsoluteCoords;
    let mut plan = beambench_planner::build_plan(&job).unwrap();
    let e = compile(target, "current", Some(job)).unwrap_err();
    assert!(e.contains("Current Position"), "{e}");
    limit_plan(&plan).unwrap();
    let PlanSegment::Vector { polyline, .. } = plan
        .segments
        .iter_mut()
        .find(|s| matches!(s, PlanSegment::Vector { .. }))
        .unwrap()
    else {
        unreachable!()
    };
    polyline.resize(MAX_MOTIONS + 1, polyline[0]);
    assert!(limit_plan(&plan).is_err());
}

#[test]
fn native_save_requires_a_simulation_report_and_json_destination() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    let report = r#"{"simulation_only":true,"rows":[],"fault_suites":[]}"#;
    assert!(save_report(&path.with_extension("lzrproj"), report).is_err());
    save_report(&path, report).unwrap();
    assert!(save_report(&path, r#"{"rows":[],"fault_suites":[]}"#).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), report);
}

#[test]
fn rotary_validation_requires_rotation_during_a_complete_burn() {
    let targets = catalog::targets(Vec::new(), Vec::new());
    let grbl = targets.iter().find(|t| t.driver == "grbl").unwrap();
    let mut rotary = compile(grbl, "rotary", None).unwrap();
    assert_eq!(rotary.motions[0].a, 0.);
    let good_moves = rotary.motions.clone();
    for m in &mut rotary.motions {
        m.a = 10.;
    }
    // The head can already be at an angle without turning while marking.
    assert!(validate(grbl, "rotary", &rotary).is_err());
    rotary.motions = good_moves;
    let last_burn = rotary.motions.iter().rposition(|m| m.power > 0.).unwrap();
    rotary.motions.truncate(last_burn);
    assert!(
        rotary
            .motions
            .windows(2)
            .any(|w| w[1].power > 0. && w[0].a != w[1].a)
    );
    assert!(validate(grbl, "rotary", &rotary).is_err());
}

#[test]
fn rotary_fixture_is_independent_of_saved_x_roller_but_current_job_uses_it() {
    let profile = MachineProfile {
        bed_width_mm: 300.,
        bed_height_mm: 200.,
        max_speed_mm_min: 3000.,
        rotary_enabled: true,
        rotary_axis: beambench_core::RotaryAxis::X,
        rotary_reverse_direction: true,
        rotary_roller_diameter_mm: 10.,
        rotary_object_diameter_mm: 100.,
        rotary_mm_per_rotation: 200.,
        ..Default::default()
    };
    let target = catalog::targets(Vec::new(), vec![profile.clone()])
        .pop()
        .unwrap();
    assert_eq!((target.width, target.height), (300., 200.));
    // Fixture feed at the saved roller ratio would exceed the controller limit.
    let rotary = compile(&target, "rotary", None).unwrap();
    assert_eq!((rotary.width, rotary.height), (Some(300.), Some(200.)));
    assert!(
        rotary
            .motions
            .windows(2)
            .any(|w| w[1].power > 0. && w[1].a != w[0].a && w[1].y != w[0].y)
    );
    let flat = compile(&target, "vector", None).unwrap();
    assert!(flat.motions.iter().all(|m| m.a == 0.));

    let mut job = fixtures::build(&target, &mut profile.clone(), "vector").unwrap();
    job.job_origin = beambench_common::AnchorPoint::Center;
    for layer in &mut job.layers {
        layer.primary_entry_mut().speed_mm_min = 300.;
    }
    let current = compile(&target, "current", Some(job)).unwrap();
    let width = profile.rotary_object_circumference_mm();
    assert_eq!((current.width, current.height), (Some(width), Some(200.)));
    let start = &current.motions[0];
    assert_eq!(
        (start.x, start.y, start.a, start.power),
        (width / 2., 100., 0., 0.)
    );
    assert!(
        current
            .motions
            .windows(2)
            .any(|w| { w[1].power > 0. && (w[1].a - w[0].a) * (w[1].x - w[0].x) < 0. })
    );
    assert_eq!(target.profile, profile);
}

#[test]
fn saved_galvo_overlap_does_not_repeat_flat_fixture_marks() {
    let controllers = catalog::targets(Vec::new(), Vec::new());
    for driver in ["jcz", "bsl"] {
        let flat = controllers.iter().find(|t| t.driver == driver).unwrap();
        let mut profile = flat.profile.clone();
        profile.rotary_enabled = true;
        profile.galvo_rotary_overlap_mm = 0.5;
        profile.galvo_rotary_strip_width_mm = Some(3.);
        let saved = catalog::targets(Vec::new(), vec![profile.clone()])
            .pop()
            .unwrap();
        for fixture in ["vector", "passes"] {
            let reference = compile(flat, fixture, None).unwrap();
            let actual = compile(&saved, fixture, None).unwrap();
            assert!(
                actual.motions.iter().all(|m| m.a == 0.),
                "{driver} {fixture}"
            );
            assert_eq!(
                actual.motions.len(),
                reference.motions.len(),
                "{driver} {fixture}"
            );
        }
        assert_eq!(saved.profile, profile);
    }
}

#[test]
fn lihuiyu_current_job_rounds_an_encoded_edge_step_back_to_the_bed() {
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::{
        Layer, OperationType,
        object::{ObjectData, ProjectObject, ShapeKind},
    };
    let profile = MachineProfile {
        firmware_type: "lihuiyu".into(),
        bed_width_mm: 200.02,
        ..Default::default()
    };
    let target = catalog::targets(Vec::new(), vec![profile]).pop().unwrap();
    let mut job = Project::new("M2 edge");
    job.start_from = beambench_common::StartFromMode::AbsoluteCoords;
    let layer = Layer::new("Edge", OperationType::Line);
    job.add_object(ProjectObject::new(
        "Edge",
        layer.id,
        Bounds::new(Point2D::new(190.02, 10.), Point2D::new(200.02, 20.)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 10.,
            height: 10.,
            corner_radius: 0.,
        },
    ));
    job.add_layer(layer);
    let mut trace = compile(&target, "current", Some(job)).unwrap();
    let edge = trace
        .motions
        .iter_mut()
        .find(|m| m.power > 0. && m.x == target.width)
        .unwrap();
    assert!(edge.command.starts_with("EGV"));
    assert!(trace.warnings.iter().any(|s| s.contains("boundary")));
    // An extra motor step must never be hidden by the rounding allowance.
    edge.x += beambench_lihuiyu::M2_MILLIMETRES_PER_STEP;
    normalize_edges(&target, &mut trace);
    assert!(
        validate(&target, "current", &trace)
            .unwrap_err()
            .contains("Outside")
    );
}

#[test]
fn edge_rounding_respects_each_controllers_output_precision() {
    let targets = catalog::targets(profiles::release_presets(), Vec::new());
    for (driver, epsilon) in [
        ("lihuiyu", 0.0127),
        ("hpgl", 0.0125),
        ("trocen", 0.01),
        ("topwisdom", 0.01),
        ("xtool_v2", 0.001),
        ("grbl", 0.),
    ] {
        let target = targets.iter().find(|t| t.driver == driver).unwrap();
        let mut trace = Trace::new("edge");
        trace
            .push(Motion {
                x: target.width + epsilon,
                y: -epsilon,
                power: 10.,
                ms: 1.,
                ..Default::default()
            })
            .unwrap();
        normalize_edges(target, &mut trace);
        assert_eq!(
            (trace.motions[0].x, trace.motions[0].y),
            (target.width, 0.),
            "{driver}"
        );
        validate(target, "current", &trace).unwrap();
        trace.motions[0].y = target.height + epsilon + 0.0001;
        normalize_edges(target, &mut trace);
        assert!(validate(target, "current", &trace).is_err(), "{driver}");
    }
}
