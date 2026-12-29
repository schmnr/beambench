use super::*;
use beambench_common::{
    StartFromMode,
    geometry::{Bounds, Point2D},
};
use beambench_core::{CustomGcodeDialect, Layer, OperationType};
use beambench_planner::{
    DirectionMode, PowerMode, ScanDirection, ScanRun, Scanline, build_frame_plan,
};

fn line_job() -> (Project, ExecutionPlan) {
    let mut project = Project::new("Virtual G-code");
    let layer = Layer::new("Line", OperationType::Line);
    let bounds = Bounds::new(Point2D::new(3., 4.), Point2D::new(9., 12.));
    let mut plan = build_frame_plan(&bounds, 0., 600.);
    plan.segments = vec![PlanSegment::Vector {
        wait: Default::default(),
        polyline: vec![bounds.min, bounds.max],
        closed: false,
        speed_mm_min: 600.,
        power_percent: 50.,
        cut_entry_id: layer.primary_entry().id.to_string(),
        layer_id: layer.id.to_string(),
        perforation_enabled: false,
        perforation_on_ms: 0.,
        perforation_off_ms: 0.,
        source_object_id: None,
        source_subpath_index: None,
    }];
    project.layers = vec![layer];
    (project, plan)
}

#[test]
fn laserpecker_rejects_rotary_even_outside_the_fixture_matrix() {
    let (project, plan) = line_job();
    let profile = MachineProfile {
        rotary_enabled: true,
        ..Default::default()
    };
    let error = compile("laserpecker", &profile, &project, &plan, None).unwrap_err();
    assert!(error.contains("own rotary mode"), "{error}");
}

#[test]
fn replays_dispatched_power_scale_rapid_and_feed_for_each_driver() {
    let (project, plan) = line_job();
    for driver in [
        "grbl",
        "generic_grbl",
        "fluid_nc",
        "grbl_hal",
        "laserpecker",
        "marlin",
        "snapmaker",
        "smoothieware",
    ] {
        let mut profile = MachineProfile {
            max_speed_mm_min: 3000.,
            ..Default::default()
        };
        if driver == "laserpecker" {
            profile.s_value_max = 255;
            profile.preset_id = Some("laserpecker_lp4_450nm".into());
            profile.job_header_gcode = "M3030\nM3010".into();
        }
        let trace = compile(driver, &profile, &project, &plan, None).unwrap();
        assert_eq!(trace.motions.len(), 2, "{driver}");
        let rapid = &trace.motions[0];
        let feed = &trace.motions[1];
        assert_eq!(
            (rapid.x, rapid.y, rapid.power, rapid.ms),
            (3., 4., 0., 100.)
        );
        assert_eq!((feed.x, feed.y, feed.ms), (9., 12., 1000.));
        let power = if matches!(driver, "snapmaker" | "laserpecker") {
            128. / 255. * 100.
        } else {
            50.
        };
        assert_eq!(feed.power, power, "{driver}");
    }
}

#[test]
fn commanded_pierce_dwells_match_across_firmware_and_fan_pwm() {
    let (project, mut plan) = line_job();
    let wait = plan.segments[0].wait_mut().unwrap();
    wait.start_pause_ms = 250;
    wait.end_pause_ms = 75;
    // Deliberately mismatched firmware label to check the selected driver's units.
    let profile = MachineProfile {
        firmware_type: "marlin".into(),
        marlin_laser_command_mode: MarlinLaserCommandMode::FanPwm,
        ..Default::default()
    };
    for driver in ["grbl", "marlin", "snapmaker"] {
        let trace = compile(driver, &profile, &project, &plan, None).unwrap();
        let [_, start, burn, end] = &trace.motions[..] else {
            panic!("{driver}: {trace:?}")
        };
        assert_eq!((start.x, start.y, start.ms), (3., 4., 250.));
        assert_eq!((end.x, end.y, end.ms), (9., 12., 75.));
        assert_eq!(start.power, burn.power);
        assert_eq!(end.power, burn.power);
        assert_eq!(
            burn.power,
            if driver == "grbl" {
                50.
            } else {
                128. / 255. * 100.
            }
        );
    }
    assert!(
        compile("smoothieware", &profile, &project, &plan, None)
            .unwrap_err()
            .starts_with("unsupported: ")
    );
}

#[test]
fn raster_replay_keeps_leading_and_trailing_laser_off_overscan() {
    let (project, mut plan) = line_job();
    plan.segments = vec![PlanSegment::Raster {
        wait: Default::default(),
        scanlines: vec![Scanline {
            y_mm: 10.,
            runs: vec![ScanRun {
                start_x_mm: 5.,
                end_x_mm: 25.,
                power_values: vec![],
            }]
            .into(),
            direction: ScanDirection::LeftToRight,
        }],
        line_interval_mm: 0.1,
        direction_mode: DirectionMode::Bidirectional,
        power_mode: PowerMode::Binary,
        speed_mm_min: 2000.,
        layer_id: "l1".into(),
        cut_entry_id: String::new(),
        scan_angle_deg: 0.,
        scan_origin: Point2D::zero(),
        overscan_mm: 2.,
        outlines: vec![],
        scan_axis: Default::default(),
        power_max_percent: 100.,
        power_min_percent: 0.,
        dot_width_correction_mm: 0.,
        ramp_length_mm: 0.,
        x_pixel_mm: 0.,
        depth_pass: None,
    }];
    for driver in ["grbl", "marlin", "smoothieware", "snapmaker"] {
        let trace = compile(driver, &MachineProfile::default(), &project, &plan, None).unwrap();
        let moves: Vec<_> = trace.motions.iter().map(|m| (m.x, m.power)).collect();
        assert_eq!(
            moves,
            vec![(3., 0.), (5., 0.), (25., 100.), (27., 0.)],
            "{driver}"
        );
        assert_eq!(trace.motions[2].ms, 600.);
    }
}

#[test]
fn follows_relative_focus_retracts_and_mapped_rotary_commands() {
    let (mut project, mut plan) = line_job();
    project.start_from = StartFromMode::CurrentPosition;
    project.layers[0].primary_entry_mut().z_offset_mm = -1.;
    project.layers[0].primary_entry_mut().z_step_per_pass_mm = -0.5;
    plan.segments[0].wait_mut().unwrap().pass = 1;
    let profile = MachineProfile {
        supports_z_moves: true,
        rotary_enabled: true,
        rotary_axis: RotaryAxis::A,
        rotary_roller_diameter_mm: 10.,
        rotary_mm_per_rotation: 20. * std::f64::consts::PI,
        rotary_reverse_direction: true,
        ..Default::default()
    };
    let trace = compile("fluid_nc", &profile, &project, &plan, None).unwrap();
    let [focus, rapid, burn, retract] = &trace.motions[..] else {
        panic!("{trace:?}")
    };
    assert_eq!((focus.z, focus.power), (-1.5, 0.));
    assert_eq!((rapid.x, rapid.y), (3., 4.));
    assert_eq!((burn.x, burn.y, burn.z), (9., 12., -1.5));
    assert_eq!(burn.a, -24. * 360. / profile.rotary_mm_per_rotation);
    assert!(burn.command.contains("A-24."));
    assert!((burn.ms - 1000.).abs() < 1.);
    assert_eq!((retract.z, retract.power), (0., 0.));
    assert!(
        compile("grbl", &profile, &project, &plan, None)
            .unwrap_err()
            .starts_with("unsupported: ")
    );
}

#[test]
fn custom_export_replays_packed_words_inch_mode_and_comments() {
    let (project, plan) = line_job();
    let dialect = CustomGcodeDialect {
        enabled: true,
        job_header: "G90\nG21\nM5\nG20G91G01X1F60 (M3 S999)\nG90\nG21".into(),
        ..CustomGcodeDialect::default()
    };
    let profile = MachineProfile {
        custom_gcode_dialect: Some(dialect),
        ..Default::default()
    };
    let trace = compile("grbl", &profile, &project, &plan, None).unwrap();
    let start = &trace.motions[0];
    assert_eq!((start.x, start.power, start.ms), (25.4, 0., 1000.));
    assert_eq!(trace.motions.last().unwrap().power, 50.);
    assert!(trace.warnings.iter().any(|w| w.contains("export only")));
    assert!(
        compile("marlin", &profile, &project, &plan, None)
            .unwrap_err()
            .starts_with("unsupported: ")
    );
}

#[test]
fn refuses_unsupported_motion_bad_numbers_and_an_unclosed_gate() {
    let profile = MachineProfile::default();
    let mut replay = Replay::new(
        &profile,
        ControllerModel::Grbl,
        Flavor::Grbl,
        1000.,
        false,
        None,
    );
    let mut trace = Trace::new("test");
    for line in [
        "G1 XNaN",
        "G28",
        "G01X10X1F60",
        "G2 X3 Y1 I1 J2",
        "G1 X1 F0",
    ] {
        assert!(replay.line(line, &mut trace).is_err(), "{line}");
    }
    replay.line("G1 F600 M03 S500 ; M5", &mut trace).unwrap();
    assert!(replay.finish().is_err());
    replay.line("M05", &mut trace).unwrap();
    replay.finish().unwrap();
}

#[test]
fn native_xtool_replay_respects_d1_origin_and_m1_focus_and_delays() {
    let (mut project, mut plan) = line_job();
    let profile = MachineProfile {
        bed_width_mm: 400.,
        bed_height_mm: 300.,
        s_value_max: 1000,
        ..Default::default()
    };
    assert!(
        compile("xtool_m1", &profile, &project, &plan, None)
            .unwrap_err()
            .starts_with("unsupported: ")
    );
    project.material_height_mm = Some(3.);
    let m1 = compile("xtool_m1", &profile, &project, &plan, None).unwrap();
    assert_eq!(m1.motions[0].z, 14.);
    assert_eq!(
        m1.motions
            .iter()
            .filter(|m| m.command.starts_with("G4") && m.ms == 100. && m.power == 0.)
            .count(),
        2
    );
    assert_eq!(m1.motions.iter().find(|m| m.power > 0.).unwrap().power, 50.);

    project.start_from = StartFromMode::CurrentPosition;
    if let PlanSegment::Vector { polyline, .. } = &mut plan.segments[0] {
        polyline[0].x = -3.;
    }
    let d1 = compile("xtool_d1", &profile, &project, &plan, None).unwrap();
    let [rapid, burn] = &d1.motions[..] else {
        panic!("{d1:?}")
    };
    assert_eq!((rapid.x, rapid.y, rapid.power), (-3., 4., 0.));
    assert_eq!((burn.x, burn.y, burn.power), (9., 12., 50.));
    assert!(burn.command.contains("X12.000"));
}

#[test]
fn rotary_substitution_reports_unwrapped_surface_and_motor_angle() {
    let (mut project, plan) = line_job();
    project.start_from = StartFromMode::CurrentPosition;
    for axis in [RotaryAxis::X, RotaryAxis::Y, RotaryAxis::Z] {
        let profile = MachineProfile {
            rotary_enabled: true,
            rotary_axis: axis,
            rotary_roller_diameter_mm: 10.,
            rotary_mm_per_rotation: 20. * std::f64::consts::PI,
            ..Default::default()
        };
        let trace = compile("grbl", &profile, &project, &plan, None).unwrap();
        let burn = trace.motions.last().unwrap();
        assert_eq!((burn.x, burn.y, burn.z), (9., 12., 0.));
        let motor = if axis == RotaryAxis::X { 18. } else { 24. };
        assert_eq!(burn.a, motor * 360. / profile.rotary_mm_per_rotation);
        assert!((burn.ms - 1000.).abs() < 1.);
    }
}

#[test]
fn laser_selection_rescales_power_and_dots_burn_in_place() {
    use beambench_core::{GcodeLaserSource, GcodeSourceKind};
    let (project, mut plan) = line_job();
    let profile = MachineProfile {
        gcode_sources: vec![GcodeLaserSource {
            id: "infrared".into(),
            name: "Infrared".into(),
            wavelength_nm: 1030,
            kind: GcodeSourceKind::Infrared,
            select_gcode: "M500 D11".into(),
            visible_for_framing: false,
            power_scale_max: Some(200),
        }],
        ..Default::default()
    };
    plan.segments = vec![PlanSegment::Dot {
        points: vec![Point2D::new(3., 4.), Point2D::new(9., 12.)],
        dot_time_ms: 12.5,
        speed_mm_min: 600.,
        power_percent: 50.,
        layer_id: project.layers[0].id.to_string(),
        cut_entry_id: project.layers[0].primary_entry().id.to_string(),
        source_object_id: None,
        source_subpath_index: None,
        wait: Default::default(),
    }];
    let trace = compile("grbl", &profile, &project, &plan, None).unwrap();
    assert_eq!(trace.motions.len(), 4);
    for pair in trace.motions.as_chunks::<2>().0 {
        assert_eq!(pair[0].power, 0.);
        assert_eq!((pair[0].x, pair[0].y), (pair[1].x, pair[1].y));
        assert_eq!((pair[1].power, pair[1].ms), (50., 12.5));
    }
}

#[test]
fn nano_duo_job_markers_surround_all_passes_and_finish_travel_only_on_stock_profiles() {
    use crate::ops::profiles::{apply_preset_fields, release_presets};
    use beambench_common::ControllerSelection;
    use beambench_core::{
        FinishPosition, GcodeLaserSource, GcodeSourceKind, MachineConnectionPreference,
    };
    use beambench_grbl::generate_gcode;
    let presets = release_presets();
    let (project, mut plan) = line_job();
    plan.segments.extend_from_within(..);
    let mut profile = MachineProfile::default();
    apply_preset_fields(
        &mut profile,
        presets
            .iter()
            .find(|p| p.id == "longer_nano_duo_450nm")
            .unwrap(),
    );
    let emit = |p: &MachineProfile| {
        let mut cfg = output::build_gcode_config(&project.optimization, p);
        cfg.finish_position = FinishPosition::Origin;
        generate_gcode(&plan, &cfg).unwrap()
    };
    let lines = emit(&profile);
    assert_eq!(&lines[3..6], ["$nano/work/mode=1", "M98", "T0M6"]);
    assert_eq!(&lines[lines.len() - 3..], ["M5", "G0 X0 Y0", "M99"]);
    assert_eq!(
        lines.iter().filter(|l| *l == "M98" || *l == "M99").count(),
        2
    );
    compile("grbl", &profile, &project, &plan, None).unwrap();
    let frame = build_frame_plan(&plan.bounds, 1., 600.);
    compile("grbl", &profile, &project, &frame, None).unwrap();
    for motion in [&frame, &plan] {
        assert!(compile("marlin", &profile, &project, motion, None).is_err());
    }
    let mut empty = plan.clone();
    empty.segments.clear();
    let config = output::build_gcode_config(&project.optimization, &profile);
    assert!(!config.is_nano_duo_job(&empty));
    empty.segments.extend_from_slice(&frame.segments);
    empty.segments.extend_from_slice(&plan.segments);
    assert!(!config.is_nano_duo_job(&empty));
    for changed in [
        MachineProfile {
            preset_version: Some(1),
            ..profile.clone()
        },
        MachineProfile {
            connection_preference: Some(MachineConnectionPreference::Network {
                host: "localhost".into(),
                port: 23,
                controller_selection: ControllerSelection::AutoDetect,
            }),
            ..profile.clone()
        },
        MachineProfile {
            connection_preference: Some(MachineConnectionPreference::Serial {
                port_name: "mock".into(),
                baud_rate: 921600,
                controller_selection: ControllerSelection::KnownDriver {
                    driver: ControllerDriverId::Marlin,
                },
            }),
            ..profile.clone()
        },
        MachineProfile {
            custom_gcode_dialect: Some(CustomGcodeDialect::default()),
            ..profile.clone()
        },
        MachineProfile {
            gcode_sources: vec![GcodeLaserSource {
                id: "blue".into(),
                name: "Blue".into(),
                wavelength_nm: 450,
                kind: GcodeSourceKind::Diode,
                select_gcode: "T0M6".into(),
                visible_for_framing: true,
                power_scale_max: None,
            }],
            ..profile.clone()
        },
        MachineProfile {
            preset_id: None,
            ..profile.clone()
        },
        MachineProfile {
            preset_id: Some("longer_nano_duo_1064nm".into()),
            ..profile.clone()
        },
        MachineProfile {
            firmware_type: "marlin".into(),
            ..profile.clone()
        },
        MachineProfile {
            rotary_enabled: true,
            ..profile.clone()
        },
        MachineProfile {
            job_header_gcode: "T0M6".into(),
            ..profile.clone()
        },
        MachineProfile {
            job_footer_gcode: "M5".into(),
            ..profile.clone()
        },
    ] {
        assert!(
            !output::build_gcode_config(&project.optimization, &changed).nano_duo_job_boundaries
        );
    }
    profile.job_header_gcode.push_str("\nM98");
    profile.job_footer_gcode = "M99".into();
    let custom = emit(&profile);
    assert_eq!(
        custom.iter().filter(|l| *l == "M98" || *l == "M99").count(),
        2
    );
}

#[test]
fn nano_duo_replay_requires_one_complete_job_with_the_beam_off_at_the_end() {
    let profile = MachineProfile {
        preset_id: Some("longer_nano_duo_450nm".into()),
        job_header_gcode: beambench_core::machine_profile::LONGER_NANO_DUO_BLUE_HEADER.into(),
        ..Default::default()
    };
    for bad_tail in [
        &["T0M6"][..],
        &["M98", "M98"],
        &["M98", "T0M6"],
        &["M98", "T0M6", "M3 S50", "M99"],
        &["M98", "T0M6", "M5", "M99", "M99"],
    ] {
        let mut replay = Replay::new(
            &profile,
            ControllerModel::Grbl,
            Flavor::Grbl,
            1000.,
            false,
            None,
        );
        let mut trace = Trace::new("Nano Duo");
        replay.nano_duo = Some(NanoDuoState::Setup);
        replay.line("$nano/work/mode=1", &mut trace).unwrap();
        let result = bad_tail
            .iter()
            .try_for_each(|line| replay.line(line, &mut trace));
        assert!(
            result.and_then(|_| replay.finish()).is_err(),
            "{bad_tail:?}"
        );
    }
}

#[test]
fn nano_duo_replay_rejects_the_other_source_and_unrelated_tool_changes() {
    use crate::ops::profiles::{apply_preset_fields, release_presets};
    let presets = release_presets();
    let (project, plan) = line_job();
    for (id, command) in [
        ("longer_nano_duo_450nm", "T1M6"),
        ("longer_nano_duo_1064nm", "T0M6"),
        ("longer_nano_6w", "T0M6"),
        ("longer_nano_duo_450nm", "T2M6"),
    ] {
        let mut profile = MachineProfile::default();
        apply_preset_fields(&mut profile, presets.iter().find(|p| p.id == id).unwrap());
        profile.job_header_gcode = format!("$nano/work/mode=1\n{command}");
        assert!(
            compile("grbl", &profile, &project, &plan, None).is_err(),
            "{id}: {command}"
        );
    }
}

#[test]
fn aliencell_saved_v1_usb_profiles_replay_the_original_home_sequence() {
    let (project, plan) = line_job();
    for id in ["aliencell_e1_usb", "aliencell_x1_lite_usb"] {
        let mut profile = crate::ops::profiles::profile_from_preset_for_test(id);
        profile.job_header_gcode.clear();
        profile.job_footer_gcode = "G90\r\nG28 Z0\r\nG0 Z1\r\nG28\r\nM84".into();
        let trace = compile("grbl", &profile, &project, &plan, None).unwrap();
        assert_eq!(trace.motions.last().unwrap().command, "G28");
        profile.preset_id = None;
        assert!(crate::ops::profiles::is_aliencell_usb(&profile));
    }
}

#[test]
fn bundled_vendor_macros_only_apply_on_matching_profiles() {
    use crate::ops::profiles::{apply_preset_fields, release_presets};
    let presets = release_presets();
    let (project, plan) = line_job();
    for id in [
        "laserpecker_lx2",
        "longer_nano_6w",
        "longer_nano_duo_450nm",
        "longer_nano_duo_1064nm",
        "wecreat_lumos",
        "wecreat_lumos_455nm",
        "wecreat_lumos_flex",
        "wecreat_lumos_fiber_50w",
        "wecreat_vision",
        "wecreat_vision_pro",
        "wecreat_vista",
        "xtool_f1_455nm",
        "xtool_f1_ultra_1064nm",
        "aliencell_x1_usb",
        "aliencell_x1_60w_usb",
        "aliencell_x1_lite_usb",
        "aliencell_x1_lite_60w_usb",
        "aliencell_x1_20_40w_usb_1074",
        "aliencell_x1_60w_usb_1074",
    ] {
        let mut profile = MachineProfile::default();
        let preset = presets.iter().find(|p| p.id == id).unwrap();
        apply_preset_fields(&mut profile, preset);
        let trace =
            compile("grbl", &profile, &project, &plan, None).unwrap_or_else(|e| panic!("{id} {e}"));
        assert!(!trace.warnings.is_empty(), "{id}");
        let burns: Vec<_> = trace.motions.iter().filter(|p| p.power > 0.).collect();
        assert_eq!(burns.len(), 1, "{id}");
        assert_eq!((burns[0].x, burns[0].y), (9., 12.));
        if matches!(id, "aliencell_x1_usb" | "aliencell_x1_60w_usb") {
            let [z_home, clearance, home] = &trace.motions[2..] else {
                panic!("{trace:?}")
            };
            assert_eq!((z_home.command.as_str(), z_home.z), ("G28 Z0", 0.));
            assert_eq!((clearance.x, clearance.y, clearance.z), (9., 12., 1.));
            assert_eq!((home.x, home.y, home.z, home.power), (0., 0., 0., 0.));
            assert!(home.ms > 0.);
        } else if id.ends_with("_usb_1074") {
            assert!(profile.job_footer_gcode.ends_with("G0Z0F1800"));
            assert!(
                trace
                    .motions
                    .iter()
                    .all(|motion| !motion.command.starts_with("G28"))
            );
        } else if id.starts_with("aliencell_x1_lite_") {
            assert!(
                trace
                    .motions
                    .iter()
                    .all(|motion| !motion.command.contains('Z')
                        && !motion.command.starts_with("G28"))
            );
        } else if id == "xtool_f1_ultra_1064nm" {
            assert_eq!((trace.motions[0].power, trace.motions[0].ms), (0., 1000.));
        }
        profile.preset_id = None;
        assert!(
            compile("grbl", &profile, &project, &plan, None)
                .unwrap_err()
                .starts_with("unsupported: "),
            "{id}"
        );
    }
}

#[test]
fn rotary_burn_starts_at_the_current_head_without_an_initial_spin() {
    let (mut project, mut plan) = line_job();
    project.start_from = StartFromMode::CurrentPosition;
    beambench_planner::translate_segments(&mut plan.segments, 197., 146.);
    let head = (200., 150.);
    for axis in [RotaryAxis::X, RotaryAxis::Y, RotaryAxis::Z, RotaryAxis::A] {
        for reverse in [false, true] {
            let profile = MachineProfile {
                rotary_enabled: true,
                rotary_axis: axis,
                rotary_roller_diameter_mm: 10.,
                rotary_mm_per_rotation: 20. * std::f64::consts::PI,
                rotary_reverse_direction: reverse,
                ..Default::default()
            };
            let trace = compile("fluid_nc", &profile, &project, &plan, Some(head)).unwrap();
            let [start, burn] = &trace.motions[..] else {
                panic!("{axis:?} {reverse}: {trace:?}")
            };
            assert_eq!((start.x, start.y), head);
            assert_eq!((start.z, start.a, start.ms, start.power), (0., 0., 0., 0.));
            assert_eq!((burn.x, burn.y, burn.z, burn.power), (206., 158., 0., 50.));
            let travel = if axis == RotaryAxis::X { 12. } else { 16. };
            let delta = if reverse { -travel } else { travel };
            let emitted = match axis {
                RotaryAxis::X => format!("X{:.3}", head.0 + delta),
                RotaryAxis::Y => format!("Y{:.3}", head.1 + delta),
                RotaryAxis::Z => format!("Z{delta:.3}"),
                RotaryAxis::A => format!("A{delta:.3}"),
            };
            assert!(
                burn.command.contains(&emitted),
                "{burn:?} expected {emitted}"
            );
            assert_eq!(burn.a, delta * 360. / profile.rotary_mm_per_rotation);
            assert!((burn.ms - 1000.).abs() < 1.);
        }
    }
}

#[test]
fn reverse_rotary_approach_is_timed_from_the_head_and_preserves_focus() {
    let (mut project, mut plan) = line_job();
    project.start_from = StartFromMode::CurrentPosition;
    project.layers[0].primary_entry_mut().z_offset_mm = -1.;
    beambench_planner::translate_segments(&mut plan.segments, 191., 138.);
    let profile = MachineProfile {
        supports_z_moves: true,
        rotary_enabled: true,
        rotary_axis: RotaryAxis::A,
        rotary_roller_diameter_mm: 10.,
        rotary_mm_per_rotation: 20. * std::f64::consts::PI,
        rotary_reverse_direction: true,
        ..Default::default()
    };
    let trace = compile("grbl_hal", &profile, &project, &plan, Some((200., 150.))).unwrap();
    let [_, focus, rapid, burn, retract] = &trace.motions[..] else {
        panic!("{trace:?}")
    };
    assert_eq!((focus.x, focus.y, focus.z, focus.a), (200., 150., -1., 0.));
    assert_eq!(
        (rapid.x, rapid.y, rapid.z, rapid.power),
        (194., 142., -1., 0.)
    );
    assert_eq!(rapid.a, 16. * 360. / profile.rotary_mm_per_rotation);
    assert_eq!(
        rapid.ms,
        6_f64.hypot(16.) * 60_000. / profile.max_speed_mm_min
    );
    assert_eq!((burn.x, burn.y, burn.z, burn.a), (200., 150., -1., 0.));
    assert_eq!(
        (retract.x, retract.y, retract.z, retract.a),
        (200., 150., 0., 0.)
    );
}
