//! From a project file to a JCZ LMC board, with the virtual board standing
//! in for the hardware: plan, lower, compile, build list packets, run the
//! session.

use beambench_common::geometry::Point2D;
use beambench_core::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind};
use beambench_galvo::jcz::virtual_board::marking_bit_set;
use beambench_galvo::jcz::{
    JczJob, JczJobKind, JczListConfig, JczPhase, JczSession, JczSessionConfig, JczSourceMode,
    JczStopOutcome, VirtualLmcBoard, build_jcz_job,
};
use beambench_galvo::{
    FieldPoint, GalvoCommandList, GalvoCompileConfig, VirtualGalvoBoard, compile_galvo_program,
};
use beambench_planner::{
    GalvoProgram, GalvoStroke, GalvoStrokeKind, build_plan, lower_plan_to_galvo,
};

const FIXTURES: [(&str, &[u8]); 3] = [
    (
        "binary raster with overscan",
        include_bytes!(
            "../../beambench-planner/tests/fixtures/benchmarks/binary-raster-overscan.lzrproj"
        ),
    ),
    (
        "scan angle fill",
        include_bytes!("../../beambench-planner/tests/fixtures/benchmarks/scan-angle-fill.lzrproj"),
    ),
    (
        "dense vector",
        include_bytes!(
            "../../beambench-planner/tests/fixtures/benchmarks/dense-short-segment-vector.lzrproj"
        ),
    ),
];

fn fiber_profile(width_mm: f64, height_mm: f64) -> GalvoProfileSettings {
    GalvoProfileSettings {
        field_width_mm: width_mm,
        field_height_mm: height_mm,
        sources: vec![GalvoSource {
            id: "fiber".to_owned(),
            name: "Fiber".to_owned(),
            kind: GalvoSourceKind::Fiber,
            ..GalvoSource::default()
        }],
        ..GalvoProfileSettings::default()
    }
}

/// Compile a project the way the product would for a galvo machine.
fn compile_fixture(bytes: &[u8]) -> (GalvoCommandList, GalvoProfileSettings) {
    let project = beambench_project::persistence::load_project_from_bytes(bytes).unwrap();
    let plan = build_plan(&project).unwrap();
    // The JCZ field has one scale, so use a square field that holds the bed.
    let side = project
        .workspace
        .bed_width_mm
        .max(project.workspace.bed_height_mm);
    let settings = fiber_profile(side, side);
    let program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
    let list = compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap();
    (list, settings)
}

fn jcz_job(list: &GalvoCommandList, settings: &GalvoProfileSettings) -> JczJob {
    let config = JczListConfig::from_profile(settings, FieldPoint::CENTRE).unwrap();
    build_jcz_job(list, &config).unwrap()
}

fn ready_session() -> JczSession<VirtualLmcBoard> {
    let mut session = JczSession::connect(
        VirtualLmcBoard::new(),
        JczSessionConfig::new(JczSourceMode::Fiber),
    )
    .unwrap();
    session.initialize(None).unwrap();
    session
}

#[test]
fn existing_projects_run_to_a_dark_board_and_mark_what_the_neutral_list_says() {
    for (name, bytes) in FIXTURES {
        let (list, settings) = compile_fixture(bytes);

        // What the board-neutral virtual board says the list marks.
        let mut neutral = VirtualGalvoBoard::new(settings.sources.len());
        neutral.load(list.clone());
        neutral.run_to_end().unwrap();

        let job = jcz_job(&list, &settings);
        assert_eq!(job.kind, JczJobKind::Mark, "{name}");
        let mut session = ready_session();
        session.start(job).unwrap();
        let mut ticks = 0;
        while !session.advance().unwrap().completed {
            ticks += 1;
            assert!(ticks < 1_000_000, "{name}: job did not finish");
        }
        assert_eq!(session.phase(), JczPhase::Ready, "{name}");

        let board = session.io();
        assert!(board.is_dark(), "{name}: the laser must be off at the end");
        // The JCZ board marked exactly the lines the neutral list describes.
        let expected = neutral
            .marks()
            .iter()
            .map(|mark| (mark.from, mark.to))
            .collect::<Vec<_>>();
        let actual = board
            .marks()
            .iter()
            .map(|mark| (mark.from, mark.to))
            .collect::<Vec<_>>();
        assert!(!actual.is_empty(), "{name}");
        assert_eq!(actual, expected, "{name}");
        // Every mark was made with the source open and the marking bit up.
        assert!(
            board
                .marks()
                .iter()
                .all(|mark| mark.mo_open && marking_bit_set(mark.port_bits)),
            "{name}"
        );
        assert_eq!(session.position(), neutral.state().position, "{name}");
    }
}

#[test]
fn stopping_a_real_job_part_way_leaves_the_board_dark() {
    let (list, settings) = compile_fixture(FIXTURES[1].1);
    let job = jcz_job(&list, &settings);
    let mut session = ready_session();
    session.io_mut().set_commands_per_poll(25);
    session.start(job).unwrap();
    while session.io().marks().len() < 5 {
        assert!(!session.advance().unwrap().completed);
    }
    let marks = session.io().marks().len();
    assert_eq!(session.stop(), JczStopOutcome::Stopped);
    assert!(session.io().is_dark());
    assert_eq!(session.io().marks().len(), marks);
    assert_eq!(session.phase(), JczPhase::Ready);
}

#[test]
fn framing_a_job_outline_never_fires() {
    let settings = fiber_profile(110.0, 110.0);
    let outline = GalvoProgram {
        waits: Vec::new(),
        focus_step_problem: None,
        smooth_points: Vec::new(),
        grayscale_ranges: Vec::new(),
        params: Vec::new(),
        strokes: vec![GalvoStroke {
            motion: None,
            kind: GalvoStrokeKind::Trace,
            z_offset_mm: 0.0,
            focus_drop_mm: 0.0,
            points: [
                (20.0, 20.0),
                (90.0, 20.0),
                (90.0, 90.0),
                (20.0, 90.0),
                (20.0, 20.0),
            ]
            .map(|(x, y)| Point2D::new(x, y))
            .to_vec(),
        }],
        pass_markers: Vec::new(),
    };
    let list = compile_galvo_program(&outline, &settings, &GalvoCompileConfig::default()).unwrap();
    assert!(list.is_zero_output());
    let job = jcz_job(&list, &settings);
    assert_eq!(job.kind, JczJobKind::Frame);

    let mut session = ready_session();
    session.start(job).unwrap();
    loop {
        let progress = session.advance().unwrap();
        let board = session.io();
        assert!(!board.mo_open());
        assert!(!marking_bit_set(board.port_bits()));
        if progress.completed {
            break;
        }
    }
    let board = session.io();
    assert!(board.marks().is_empty());
    assert_eq!(board.jumps(), 5);
    assert!(board.is_dark());

    // Slow the board down so the pointer can be seen while the outline is
    // being traced.
    let mut slow = ready_session();
    slow.io_mut().set_commands_per_poll(3);
    slow.start(jcz_job(&list, &settings)).unwrap();
    let mut pointer_seen = false;
    while !slow.advance().unwrap().completed {
        pointer_seen |= slow.io().port_bits() & (1 << 8) != 0;
        assert!(!slow.io().mo_open());
    }
    assert!(
        pointer_seen,
        "the pointer was on while the outline was traced"
    );
    assert!(slow.io().is_dark());
}

#[test]
fn a_profile_this_backend_cannot_drive_is_refused_before_anything_is_built() {
    let (_, mut settings) = compile_fixture(FIXTURES[2].1);
    settings.sources.push(GalvoSource {
        id: "diode".to_owned(),
        kind: GalvoSourceKind::Diode,
        ..GalvoSource::default()
    });
    assert!(JczListConfig::from_profile(&settings, FieldPoint::CENTRE).is_err());
    settings.sources.remove(0);
    assert!(JczListConfig::from_profile(&settings, FieldPoint::CENTRE).is_err());
}

/// The dense vector project with wobble switched on for every entry, planned
/// the way the product plans for a galvo machine.
fn wobble_plan(
    diameter_mm: Option<f64>,
) -> (beambench_core::Project, beambench_planner::ExecutionPlan) {
    let mut project =
        beambench_project::persistence::load_project_from_bytes(FIXTURES[2].1).unwrap();
    for layer in &mut project.layers {
        for entry in &mut layer.entries {
            entry.galvo = Some(beambench_core::galvo::GalvoEntrySettings {
                wobble: diameter_mm.map(|diameter_mm| beambench_core::galvo::GalvoWobble {
                    enabled: true,
                    diameter_mm,
                    step_mm: diameter_mm / 4.0,
                }),
                ..Default::default()
            });
        }
    }
    let input = beambench_planner::PlannerInput::with_defaults()
        .with_depth_map_output(beambench_planner::DepthMapOutput::Galvo);
    let plan = beambench_planner::build_plan_with_input(&project, &input).unwrap();
    (project, plan)
}

#[test]
fn a_wobble_job_runs_to_a_dark_board_and_marks_more_than_the_plain_job() {
    let marks = |diameter_mm| {
        let (project, mut plan) = wobble_plan(diameter_mm);
        // The artwork touches the bed edges. Move it one millimetre in and
        // use a field with room to spare, so the wobble stays inside.
        beambench_planner::translate_segments(&mut plan.segments, 1.0, 1.0);
        let side = project
            .workspace
            .bed_width_mm
            .max(project.workspace.bed_height_mm)
            + 2.0;
        let settings = fiber_profile(side, side);
        let program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
        let list =
            compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap();
        let mut session = ready_session();
        session.start(jcz_job(&list, &settings)).unwrap();
        let mut ticks = 0;
        while !session.advance().unwrap().completed {
            ticks += 1;
            assert!(ticks < 10_000_000, "job did not finish");
        }
        assert!(session.io().is_dark());
        session.io().marks().len()
    };
    let plain = marks(None);
    let wobbled = marks(Some(0.2));
    assert!(wobbled > plain * 2, "{wobbled} marks against {plain}");
}

#[test]
fn a_wobble_that_leaves_the_field_is_refused_not_clipped() {
    let (project, plain) = wobble_plan(None);
    // A field that holds the artwork with a hair to spare, but not a wobble
    // half a millimetre wide on each side.
    let side = plain.bounds.max.x.max(plain.bounds.max.y) + 0.01;
    let settings = fiber_profile(side, side);
    let compile = |plan| {
        let program = lower_plan_to_galvo(plan, &project.layers, &settings).unwrap();
        compile_galvo_program(&program, &settings, &GalvoCompileConfig::default())
    };
    compile(&plain).unwrap();
    let (_, wobbled) = wobble_plan(Some(1.0));
    assert!(wobbled.bounds.max.x > plain.bounds.max.x + 0.4);
    assert!(matches!(
        compile(&wobbled),
        Err(beambench_galvo::GalvoCompileError::OutsideField { .. })
    ));
}

#[test]
fn global_passes_mark_the_whole_job_once_per_round() {
    let marks = |global_passes: u32| {
        let mut project =
            beambench_project::persistence::load_project_from_bytes(FIXTURES[2].1).unwrap();
        for layer in &mut project.layers {
            layer.global_passes = global_passes;
        }
        let input = beambench_planner::PlannerInput::with_defaults()
            .with_depth_map_output(beambench_planner::DepthMapOutput::Galvo);
        let plan = beambench_planner::build_plan_with_input(&project, &input).unwrap();
        let settings = fiber_profile(
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        );
        let program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
        let list =
            compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap();
        let mut session = ready_session();
        session.start(jcz_job(&list, &settings)).unwrap();
        let mut ticks = 0;
        while !session.advance().unwrap().completed {
            ticks += 1;
            assert!(ticks < 10_000_000, "job did not finish");
        }
        assert!(session.io().is_dark());
        session.io().marks().len()
    };
    let once = marks(1);
    assert!(once > 0);
    assert_eq!(marks(3), once * 3);
}

#[test]
fn a_focus_step_changes_nothing_a_jcz_laser_is_sent() {
    // These lasers have no focus axis: the step travels with the project and
    // the packets stay the ones they always were.
    let job = |focus_step_mm: f64| {
        let mut project =
            beambench_project::persistence::load_project_from_bytes(FIXTURES[2].1).unwrap();
        for layer in &mut project.layers {
            layer.global_passes = 3;
            layer.focus_step_mm = focus_step_mm;
            for entry in &mut layer.entries {
                if let Some(settings) = &mut entry.raster_settings {
                    settings.depth_focus_step_mm = focus_step_mm;
                }
            }
        }
        let input = beambench_planner::PlannerInput::with_defaults()
            .with_depth_map_output(beambench_planner::DepthMapOutput::Galvo);
        let plan = beambench_planner::build_plan_with_input(&project, &input).unwrap();
        let settings = fiber_profile(
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        );
        let program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
        let list =
            compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap();
        (jcz_job(&list, &settings), list)
    };
    let (plain, plain_list) = job(0.0);
    let (stepped, stepped_list) = job(0.1);
    assert!(!plain.packets.is_empty());
    assert_eq!(stepped_list, plain_list);
    assert_eq!(stepped, plain);
}

#[test]
fn a_fill_that_turns_each_round_runs_to_the_end_on_a_jcz_laser() {
    let run = |step_deg: f64| {
        let mut project =
            beambench_project::persistence::load_project_from_bytes(FIXTURES[1].1).unwrap();
        for layer in &mut project.layers {
            layer.global_passes = 4;
            for entry in &mut layer.entries {
                if let Some(settings) = &mut entry.raster_settings {
                    settings.round_angle_step_deg = step_deg;
                }
            }
        }
        let input = beambench_planner::PlannerInput::with_defaults()
            .with_depth_map_output(beambench_planner::DepthMapOutput::Galvo);
        let plan = beambench_planner::build_plan_with_input(&project, &input).unwrap();
        let settings = fiber_profile(
            project.workspace.bed_width_mm,
            project.workspace.bed_height_mm,
        );
        let program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
        let list =
            compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap();
        let mut session = ready_session();
        session.start(jcz_job(&list, &settings)).unwrap();
        let mut ticks = 0;
        while !session.advance().unwrap().completed {
            ticks += 1;
            assert!(ticks < 10_000_000, "job did not finish");
        }
        assert!(session.io().is_dark());
        (session.io().marks().len(), list)
    };
    let (still_marks, still) = run(0.0);
    let (turned_marks, turned) = run(90.0);
    assert!(still_marks > 0 && turned_marks > 0);
    // The rounds are no longer four copies of the first.
    assert_ne!(turned, still);
}

#[test]
fn uv_project_runs_end_to_end_without_fiber_mo_and_matches_neutral_marks() {
    use beambench_galvo::jcz::protocol::{
        SingleCommand, uv_first_pulse_killer, uv_frequency, uv_power_ratio,
    };

    let project = beambench_project::persistence::load_project_from_bytes(FIXTURES[2].1).unwrap();
    let plan = build_plan(&project).unwrap();
    let side = project
        .workspace
        .bed_width_mm
        .max(project.workspace.bed_height_mm);
    let settings = GalvoProfileSettings {
        field_width_mm: side,
        field_height_mm: side,
        sources: vec![GalvoSource {
            id: "uv".to_owned(),
            name: "UV".to_owned(),
            kind: GalvoSourceKind::Uv,
            frequency_khz_min: 1.0,
            frequency_khz_max: 200.0,
            default_frequency_khz: 30.0,
            ..GalvoSource::default()
        }],
        ..GalvoProfileSettings::default()
    };
    let program = lower_plan_to_galvo(&plan, &project.layers, &settings).unwrap();
    let list = compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap();

    let mut neutral = VirtualGalvoBoard::new(settings.sources.len());
    neutral.load(list.clone());
    neutral.run_to_end().unwrap();

    let job = jcz_job(&list, &settings);
    assert_eq!(job.kind, JczJobKind::Mark);
    assert_eq!(job.source, JczSourceMode::Uv);

    let mut session = JczSession::connect(
        VirtualLmcBoard::new(),
        JczSessionConfig::new(JczSourceMode::Uv),
    )
    .unwrap();
    session.initialize(None).unwrap();
    session.start(job).unwrap();
    let mut ticks = 0;
    while !session.advance().unwrap().completed {
        ticks += 1;
        assert!(ticks < 1_000_000, "UV job did not finish");
    }
    assert_eq!(session.phase(), JczPhase::Ready);

    let board = session.io();
    assert!(board.is_dark());
    assert_eq!(board.single_count(SingleCommand::FiberSetMo), 0);
    let expected = neutral
        .marks()
        .iter()
        .map(|mark| (mark.from, mark.to))
        .collect::<Vec<_>>();
    let actual = board
        .marks()
        .iter()
        .map(|mark| (mark.from, mark.to))
        .collect::<Vec<_>>();
    assert!(!actual.is_empty());
    assert_eq!(actual, expected);
    let expected_freq = uv_frequency(30.0);
    let expected_fpk = uv_first_pulse_killer(expected_freq);
    assert!(board.marks().iter().zip(neutral.marks()).all(|(mark, n)| {
        let expected_ratio = uv_power_ratio(n.power_percent, n.frequency_khz);
        !mark.mo_open
            && marking_bit_set(mark.port_bits)
            && mark.current.is_none()
            && mark.qswitch_period.is_none()
            && mark.mark_frequency == Some(expected_freq)
            && mark.co2_fpk == Some([expected_fpk, expected_fpk])
            && mark.power_ratio == Some(expected_ratio)
    }));
}
