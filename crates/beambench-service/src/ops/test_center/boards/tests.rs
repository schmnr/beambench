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
fn bsl_uv_and_co2_sources_are_explicitly_unsupported() {
    use beambench_core::galvo::GalvoSourceKind;
    for kind in [GalvoSourceKind::Uv, GalvoSourceKind::Co2] {
        let mut target = target("bsl");
        target.profile.galvo.as_mut().unwrap().sources[0].kind = kind;
        let error = test_center::compile(&target, "vector", None).unwrap_err();
        assert!(error.starts_with("unsupported: "), "{error}");
    }
}
