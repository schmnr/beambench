//! End-to-end checks from a plan to a command list to the virtual board.
//!
//! The pinned files under `tests/golden/` are the expected command lists for
//! a few fixed jobs. Regenerate them with `UPDATE_GOLDEN=1` only after
//! reading the difference: a change there is a change in what a galvo head
//! would be told to do.

use std::path::PathBuf;

use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::galvo::{
    GalvoEntrySettings, GalvoProfileSettings, GalvoSource, GalvoSourceKind,
};
use beambench_core::layer::{Layer, OperationType};
use beambench_galvo::{
    GalvoCommandList, GalvoCompileConfig, VirtualGalvoBoard, VirtualStep, compile_galvo_program,
};
use beambench_planner::{
    DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
    Scanline, build_plan, lower_plan_to_galvo,
};

fn settings() -> GalvoProfileSettings {
    GalvoProfileSettings {
        field_width_mm: 100.0,
        field_height_mm: 100.0,
        sources: vec![
            GalvoSource {
                id: "fiber".to_owned(),
                name: "Fiber".to_owned(),
                kind: GalvoSourceKind::Fiber,
                pulse_widths_ns: vec![100, 200],
                ..GalvoSource::default()
            },
            GalvoSource {
                id: "diode".to_owned(),
                name: "Diode".to_owned(),
                kind: GalvoSourceKind::Diode,
                frequency_khz_min: 1.0,
                frequency_khz_max: 20.0,
                default_frequency_khz: 5.0,
                ..GalvoSource::default()
            },
        ],
        ..GalvoProfileSettings::default()
    }
}

fn plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
    ExecutionPlan {
        id: uuid::Uuid::nil(),
        project_id: uuid::Uuid::nil(),
        revision_hash: "golden".to_owned(),
        created_at: chrono::DateTime::UNIX_EPOCH,
        bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
        total_distance_mm: 0.0,
        estimated_duration_secs: 0.0,
        segments,
        layer_order: Vec::new(),
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    }
}

fn vector(layer: &Layer, points: &[(f64, f64)], closed: bool, power_percent: f64) -> PlanSegment {
    PlanSegment::Vector {
        wait: Default::default(),
        polyline: points.iter().map(|(x, y)| Point2D::new(*x, *y)).collect(),
        closed,
        power_percent,
        speed_mm_min: 60_000.0,
        layer_id: layer.id.to_string(),
        cut_entry_id: layer.primary_entry().id.to_string(),
        perforation_enabled: false,
        perforation_on_ms: 0.0,
        perforation_off_ms: 0.0,
        source_object_id: None,
        source_subpath_index: None,
    }
}

fn row(y_mm: f64, runs: &[(f64, f64)], direction: ScanDirection) -> Scanline {
    Scanline {
        y_mm,
        runs: runs
            .iter()
            .map(|(start, end)| ScanRun {
                start_x_mm: *start,
                end_x_mm: *end,
                power_values: Vec::new(),
            })
            .collect::<Vec<_>>()
            .into(),
        direction,
    }
}

fn compile(job: &ExecutionPlan, layers: &[Layer]) -> GalvoCommandList {
    let settings = settings();
    let program = lower_plan_to_galvo(job, layers, &settings).unwrap();
    compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap()
}

fn assert_golden(name: &str, list: &GalvoCommandList) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.txt"));
    let actual = list.to_text();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("missing golden file {}: {error}", path.display()))
        .replace("\r\n", "\n");
    assert_eq!(actual, expected, "command list for `{name}` changed");
}

fn run(list: GalvoCommandList) -> VirtualGalvoBoard {
    let mut board = VirtualGalvoBoard::new(settings().sources.len());
    board.load(list);
    board.run_to_end().unwrap();
    assert!(board.state().finished);
    assert!(board.is_dark(), "the laser must be off when a list ends");
    board
}

#[test]
fn marked_rectangle() {
    let layer = Layer::new("Outline", OperationType::Line);
    let list = compile(
        &plan(vec![vector(
            &layer,
            &[(25.0, 25.0), (75.0, 25.0), (75.0, 75.0), (25.0, 75.0)],
            true,
            40.0,
        )]),
        std::slice::from_ref(&layer),
    );
    assert_golden("marked_rectangle", &list);
    let board = run(list);
    assert_eq!(board.jumps(), 1);
    assert_eq!(board.marks().len(), 4);
    assert!(board.marks().iter().all(|mark| mark.source_index == 0));
    // The outline closes where it started.
    assert_eq!(board.marks()[3].to, board.marks()[0].from);
}

#[test]
fn hatch_fill() {
    let layer = Layer::new("Fill", OperationType::Fill);
    let list = compile(
        &plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                row(
                    50.0,
                    &[(25.0, 40.0), (60.0, 75.0)],
                    ScanDirection::LeftToRight,
                ),
                row(
                    50.5,
                    &[(25.0, 40.0), (60.0, 75.0)],
                    ScanDirection::RightToLeft,
                ),
                row(51.0, &[(25.0, 75.0)], ScanDirection::LeftToRight),
            ],
            line_interval_mm: 0.5,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 120_000.0,
            layer_id: layer.id.to_string(),
            cut_entry_id: layer.primary_entry().id.to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 5.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 30.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 1.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]),
        std::slice::from_ref(&layer),
    );
    assert_golden("hatch_fill", &list);
    let board = run(list);
    assert_eq!(board.marks().len(), 5);
    assert_eq!(board.jumps(), 5);
    // No overscan: every mark stays between 25 mm and 75 mm across.
    let (low, high) = (0x8000 - 16_384, 0x8000 + 16_384);
    for mark in board.marks() {
        for x in [mark.from.x, mark.to.x] {
            assert!((low..=high).contains(&x), "{x:#06x}");
        }
        assert_eq!(mark.from.y, mark.to.y);
    }
}

#[test]
fn framed_rectangle() {
    let list = compile(
        &plan(vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(25.0, 25.0),
                Point2D::new(75.0, 25.0),
                Point2D::new(75.0, 75.0),
                Point2D::new(25.0, 75.0),
                Point2D::new(25.0, 25.0),
            ],
            // A frame segment may carry a power value. Galvo framing must
            // ignore it: the pointer traces the outline with every source off.
            power_percent: 20.0,
            speed_mm_min: 6000.0,
        }]),
        &[],
    );
    assert_golden("framed_rectangle", &list);
    assert!(list.is_zero_output());
    let mut board = VirtualGalvoBoard::new(settings().sources.len());
    board.load(list);
    while let VirtualStep::Executed(_) = board.step().unwrap() {
        assert_eq!(board.state().open_source, None);
        assert!(!board.state().gate_on);
    }
    assert!(board.marks().is_empty());
    assert_eq!(board.jumps(), 5);
    assert!(board.is_dark());
}

#[test]
fn two_source_job() {
    let fiber = Layer::new("Fiber", OperationType::Line);
    let mut diode = Layer::new("Diode", OperationType::Line);
    diode.primary_entry_mut().galvo = Some(GalvoEntrySettings {
        source_id: Some("diode".to_owned()),
        frequency_khz: Some(10.0),
        ..GalvoEntrySettings::default()
    });
    let layers = [fiber.clone(), diode.clone()];
    let list = compile(
        &plan(vec![
            vector(&fiber, &[(25.0, 25.0), (75.0, 25.0)], false, 40.0),
            vector(&diode, &[(25.0, 50.0), (75.0, 50.0)], false, 80.0),
            vector(&fiber, &[(25.0, 75.0), (75.0, 75.0)], false, 40.0),
        ]),
        &layers,
    );
    assert_golden("two_source_job", &list);
    let board = run(list);
    let sources = board
        .marks()
        .iter()
        .map(|mark| (mark.source_index, mark.frequency_khz, mark.pulse_width_ns))
        .collect::<Vec<_>>();
    assert_eq!(
        sources,
        vec![(0, 30.0, Some(100)), (1, 10.0, None), (0, 30.0, Some(100))]
    );
}

#[test]
fn stopping_part_way_leaves_the_board_dark() {
    let layer = Layer::new("Outline", OperationType::Line);
    let list = compile(
        &plan(vec![vector(
            &layer,
            &[(25.0, 25.0), (75.0, 25.0), (75.0, 75.0), (25.0, 75.0)],
            true,
            40.0,
        )]),
        std::slice::from_ref(&layer),
    );
    let total = list.commands.len();
    for stop_after in 0..total {
        let mut board = VirtualGalvoBoard::new(settings().sources.len());
        board.load(list.clone());
        for _ in 0..stop_after {
            board.step().unwrap();
        }
        board.stop();
        assert!(board.is_dark(), "stop after {stop_after} commands");
        let marks = board.marks().len();
        board.run_to_end().unwrap();
        assert_eq!(board.marks().len(), marks, "nothing runs after a stop");
        assert_eq!(board.executed(), stop_after);
    }
}

/// Real plans from the planner, not hand-built segments. These projects were
/// made for gantry machines, so this also shows that a project with no galvo
/// settings at all gets through on source defaults.
#[test]
fn planner_output_for_existing_projects_compiles_and_ends_dark() {
    let fixtures: [(&str, &[u8]); 3] = [
        (
            "binary raster with overscan",
            include_bytes!(
                "../../beambench-planner/tests/fixtures/benchmarks/binary-raster-overscan.lzrproj"
            ),
        ),
        (
            "scan angle fill",
            include_bytes!(
                "../../beambench-planner/tests/fixtures/benchmarks/scan-angle-fill.lzrproj"
            ),
        ),
        (
            "dense vector",
            include_bytes!(
                "../../beambench-planner/tests/fixtures/benchmarks/dense-short-segment-vector.lzrproj"
            ),
        ),
    ];
    for (name, bytes) in fixtures {
        let project = beambench_project::persistence::load_project_from_bytes(bytes).unwrap();
        let job = build_plan(&project).unwrap();
        let mut settings = settings();
        settings.field_width_mm = project.workspace.bed_width_mm;
        settings.field_height_mm = project.workspace.bed_height_mm;

        let program = lower_plan_to_galvo(&job, &project.layers, &settings)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(program.has_marks(), "{name}");
        let list = compile_galvo_program(&program, &settings, &GalvoCompileConfig::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            list,
            compile_galvo_program(&program, &settings, &GalvoCompileConfig::default()).unwrap(),
            "{name}: compiling twice must give the same list"
        );

        let mut board = VirtualGalvoBoard::new(settings.sources.len());
        board.load(list);
        board
            .run_to_end()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(!board.marks().is_empty(), "{name}");
        assert!(board.is_dark(), "{name}");
    }
}
