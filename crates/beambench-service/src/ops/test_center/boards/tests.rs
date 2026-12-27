use super::Trace;
use crate::ops::test_center::{self, Target, catalog};

fn target(driver: &str) -> Target {
    catalog::targets(vec![], vec![])
        .into_iter()
        .find(|t| t.driver == driver)
        .unwrap()
}

fn run(target: &Target, id: &str) -> Trace {
    test_center::compile(target, id, None)
        .unwrap_or_else(|error| panic!("{} {id}: {error}", target.driver))
}

#[test]
fn virtual_boards_decode_marking_power_and_unpowered_travel() {
    for driver in [
        "jcz",
        "bsl",
        "ruida",
        "trocen",
        "topwisdom",
        "hpgl",
        "lihuiyu",
    ] {
        let trace = run(&target(driver), "vector");
        assert!(trace.motions.iter().any(|m| m.power == 0.), "{driver}");
        assert!(
            trace.motions.iter().any(|m| m.power > 0. && m.ms > 0.),
            "{driver}"
        );
        if matches!(driver, "lihuiyu" | "hpgl") {
            assert!(
                trace
                    .motions
                    .iter()
                    .all(|m| m.power == 0. || m.power == 100.)
            );
        } else {
            for expected in [45., 22.5] {
                assert!(
                    trace
                        .motions
                        .iter()
                        .any(|m| (m.power - expected).abs() < 0.6),
                    "{driver}: {:?}",
                    trace.motions
                );
            }
        }
    }
}

#[test]
fn rd_file_replay_retains_powered_stationary_dwell() {
    let trace = run(&target("ruida"), "dots");
    assert!(
        trace
            .motions
            .windows(2)
            .any(|w| w[1].power > 0. && w[1].ms == 20. && w[0].x == w[1].x && w[0].y == w[1].y)
    );
}

#[test]
fn raster_motion_is_read_from_the_output_stream() {
    for driver in ["jcz", "bsl", "ruida", "trocen", "topwisdom", "lihuiyu"] {
        let trace = run(&target(driver), "raster");
        assert!(
            trace.motions.iter().filter(|m| m.power > 0.).count() > 8,
            "{driver}"
        );
    }
}

#[test]
fn galvo_rotary_steps_between_lists_and_returns_to_zero() {
    for driver in ["jcz", "bsl"] {
        let target = target(driver);
        let trace = run(&target, "rotary");
        assert!(
            trace.motions.iter().any(|m| m.a.abs() > 0. && m.power > 0.),
            "{driver}"
        );
        assert!(trace.motions.last().unwrap().a.abs() < 1e-6);
    }
}

#[test]
fn galvo_motor_focus_follows_the_second_round() {
    for driver in ["jcz", "bsl"] {
        let trace = run(&target(driver), "focus");
        assert!(
            trace.motions.iter().any(|m| m.power > 0. && m.z == -0.5),
            "{driver}"
        );
        let final_z = if driver == "jcz" { 0. } else { -0.5 };
        assert_eq!(trace.motions.last().unwrap().z, final_z);
    }
}

#[test]
fn bsl_virtual_lists_never_read_a_saved_area_or_produce_a_staged_job() {
    use crate::ops::{planning::PreparedBslRun, test_center::fixtures};
    let target = target("bsl");
    let mut profile = target.profile.clone();
    let project = fixtures::build(&target, &mut profile, "vector").unwrap();
    let input = beambench_planner::PlannerInput::new(
        project.optimization.clone(),
        Default::default(),
        crate::ops::output::build_planner_calibration(&profile),
    );
    let plan = beambench_planner::build_plan_with_input(&project, &input).unwrap();
    let mut lists = PreparedBslRun::virtual_lists(&plan, &project, &profile).unwrap();
    let (_, _, list) = lists.pop().unwrap();
    assert!(list.groups.iter().all(|g| g.calibration.is_none()));
    assert!(
        list.into_sdk_calls()
            .unwrap_err()
            .message
            .contains("Uncalibrated")
    );
}

#[test]
fn bsl_uv_and_co2_sources_give_the_same_trace_as_a_diode() {
    use beambench_core::galvo::GalvoSourceKind;
    for kind in [GalvoSourceKind::Uv, GalvoSourceKind::Co2] {
        let mut target = target("bsl");
        target.profile.galvo.as_mut().unwrap().sources[0].kind = kind;
        assert!(test_center::compile(&target, "vector", None).is_ok());
    }
}

#[test]
fn ruida_rotary_fixture_marks_with_decoded_surface_motion() {
    let trace = run(&target("ruida"), "rotary");
    assert!(trace.fidelity.contains("Y rotary"));
    assert!(trace.motions.windows(2).any(|pair| {
        let [start, end] = pair else { unreachable!() };
        end.command == "RD A8 CUT"
            && end.power > 0.
            && end.ms > 0.
            && ((end.y - start.y).abs() - 16.).abs() < 0.001
            && ((end.a - start.a).abs() - 57.6).abs() < 0.001
    }));
}

#[test]
fn ruida_rotary_current_position_uses_driven_diameter_and_reverses_only_the_test_turn() {
    use beambench_core::{RotaryType, RuidaRotaryAxis};
    use std::f64::consts::PI;
    let mut target = target("ruida");
    let mut job =
        test_center::fixtures::build(&target, &mut target.profile.clone(), "rotary").unwrap();
    job.start_from = beambench_common::StartFromMode::AbsoluteCoords;
    job.job_origin = beambench_common::AnchorPoint::Center;
    target.profile.rotary_enabled = true;
    target.profile.ruida_magic_key = Some(0x11);
    target.profile.rotary_object_diameter_mm = 80. / PI;
    target.profile.rotary_roller_diameter_mm = 40. / PI;
    target.profile.ruida_rotary_steps_per_rotation = 1_000;
    for (axis, kind, um, degrees) in [
        (RuidaRotaryAxis::Y, RotaryType::Chuck, 80_000, 36.),
        (RuidaRotaryAxis::U, RotaryType::Roller, 40_000, 72.),
    ] {
        target.profile.ruida_rotary_axis = axis;
        target.profile.rotary_type = kind;
        for reverse in [false, true] {
            target.profile.rotary_reverse_direction = reverse;
            let trace = test_center::compile(&target, "current", Some(job.clone())).unwrap();
            assert!(trace.fidelity.contains(&format!("{axis:?} rotary")));
            let travel = if reverse { -um } else { um };
            assert!(
                trace
                    .warnings
                    .iter()
                    .any(|w| w.contains(&format!("{travel:+} µm")))
            );
            let anchor = &trace.motions[0];
            assert_eq!(anchor.command, "RD D8 12 Current Position");
            assert_eq!((anchor.y, anchor.a, anchor.power), (40., 0., 0.));
            for sign in [-1., 1.] {
                assert!(
                    trace.motions.iter().any(|m| {
                        m.power > 0.
                            && (m.y - anchor.y - sign * 8.).abs() < 0.001
                            && (m.a - sign * degrees).abs() < 0.001
                    }),
                    "{:?}",
                    trace.motions
                );
            }
        }
    }
}

#[test]
fn ruida_replay_rejects_invalid_rotary_calibration() {
    let mut target = target("ruida");
    let job = test_center::fixtures::build(&target, &mut target.profile.clone(), "rotary").unwrap();
    target.profile.rotary_enabled = true;
    target.profile.ruida_rotary_steps_per_rotation = 0;
    let error = test_center::compile(&target, "current", Some(job)).unwrap_err();
    assert!(error.contains("steps per rotation"), "{error}");
}

#[test]
fn trocen_holes_are_stationary_and_shades_follow_travel_direction() {
    let machine = target("trocen");
    let dots = run(&machine, "dots");
    assert_eq!(dots.motions[0].power, 0.);
    let mut count = 0;
    for w in dots.motions.windows(2).filter(|w| w[1].power > 0.) {
        assert_eq!(w[0].power, 0.);
        assert_eq!((w[1].x, w[1].y, w[1].ms), (w[0].x, w[0].y, 20.));
        assert!((w[1].power - 45.).abs() < 0.01);
        count += 1;
    }
    assert_eq!(count, 32);
    let gray = run(&machine, "grayscale");
    let mut rows = std::collections::BTreeMap::new();
    for m in gray.motions.iter().filter(|m| m.power > 0.) {
        rows.entry((m.y * 1000.).round() as i64)
            .or_insert_with(Vec::new)
            .push(m);
    }
    assert!(rows.len() >= 39);
    let mut directions = [false; 2];
    for row in rows.values() {
        assert!(row.len() >= 8);
        let last = row.last().unwrap();
        directions[usize::from(row[0].x < last.x)] = true;
        assert!((row[0].power - last.power).abs() > 20.);
        assert!(
            row.windows(2)
                .all(|w| (w[1].x - w[0].x) * (w[1].power - w[0].power) <= 0.)
        );
    }
    assert_eq!(directions, [true, true]);
}
