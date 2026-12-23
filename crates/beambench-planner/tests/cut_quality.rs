//! End-to-end planner integration tests for the Cut Quality Pack:
//! - Overcut on closed loops (final pass only)
//! - Lead-in / lead-out (line and arc) with outer-contour vs. inner-hole scrap parity
//! - Fail-closed bounds validation when lead-in extends outside workspace
//! - Start/end cut-through pierce pause propagation and duration accounting
//! - Zero-default digest invariance

use beambench_common::StartFromMode;
use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::layer::{Layer, OperationType};
use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
use beambench_core::project::Project;
use beambench_planner::{PlanSegment, PlannerError, build_plan};

fn make_rect_object(
    name: &str,
    layer_id: beambench_core::LayerId,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> ProjectObject {
    ProjectObject::new(
        name,
        layer_id,
        Bounds::new(Point2D::new(x, y), Point2D::new(x + w, y + h)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: w,
            height: h,
            corner_radius: 0.0,
        },
    )
}

fn polyline_length(points: &[Point2D], closed: bool) -> f64 {
    let mut len: f64 = points.windows(2).map(|w| w[0].distance_to(&w[1])).sum();
    if closed && points.len() >= 2 {
        len += points.last().unwrap().distance_to(&points[0]);
    }
    len
}

fn point_in_rect(pt: Point2D, x: f64, y: f64, w: f64, h: f64) -> bool {
    pt.x > x && pt.x < x + w && pt.y > y && pt.y < y + h
}

#[test]
fn overcut_applies_only_on_final_pass_and_extends_closed_loop() {
    let mut project = Project::new("Overcut");
    project.workspace.bed_width_mm = 200.0;
    project.workspace.bed_height_mm = 200.0;
    let mut layer = Layer::new("Cut", OperationType::Line);
    let vs = layer.primary_entry_mut().vector_settings.as_mut().unwrap();
    vs.passes = 2;
    vs.overcut_mm = 2.5;
    let layer_id = layer.id;
    project.layers.push(layer);
    project
        .objects
        .push(make_rect_object("Box", layer_id, 20.0, 20.0, 30.0, 20.0));

    let plan = build_plan(&project).expect("plan should build");
    let vectors: Vec<(&[Point2D], bool)> = plan
        .segments
        .iter()
        .filter_map(|s| match s {
            PlanSegment::Vector {
                polyline, closed, ..
            } => Some((polyline.as_slice(), *closed)),
            _ => None,
        })
        .collect();
    assert_eq!(vectors.len(), 2, "expected 2 passes");

    // Pass 1: closed loop, exact perimeter = 100 mm.
    assert!(vectors[0].1, "first pass must remain closed");
    assert!((polyline_length(vectors[0].0, vectors[0].1) - 100.0).abs() < 1e-6);

    // Pass 2 (final pass): explicit open polyline extended by 2.5 mm overcut -> 102.5 mm.
    assert!(
        !vectors[1].1,
        "final pass with overcut expands to explicit open loop"
    );
    assert!((polyline_length(vectors[1].0, vectors[1].1) - 102.5).abs() < 1e-6);
}

#[test]
fn lead_in_and_lead_out_pick_scrap_side_for_outer_and_inner_hole() {
    let mut project = Project::new("LeadInOut");
    project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
    project.workspace.bed_width_mm = 200.0;
    project.workspace.bed_height_mm = 200.0;
    let mut layer = Layer::new("Cut", OperationType::Line);
    let vs = layer.primary_entry_mut().vector_settings.as_mut().unwrap();
    vs.lead_in_enabled = true;
    vs.lead_in_length_mm = 4.0;
    vs.lead_in_angle_deg = 45.0;
    vs.lead_out_enabled = true;
    vs.lead_out_length_mm = 3.0;
    vs.lead_out_angle_deg = 45.0;
    let layer_id = layer.id;
    project.layers.push(layer);

    let outer = make_rect_object("Outer", layer_id, 20.0, 20.0, 100.0, 100.0);
    let hole = make_rect_object("Hole", layer_id, 50.0, 50.0, 40.0, 40.0);
    let outer_id = outer.id.to_string();
    let hole_id = hole.id.to_string();
    project.objects.push(outer);
    project.objects.push(hole);

    let plan = build_plan(&project).expect("plan should build");
    let mut saw_outer = false;
    let mut saw_hole = false;
    for seg in &plan.segments {
        if let PlanSegment::Vector {
            polyline,
            closed,
            source_object_id: Some(oid),
            ..
        } = seg
        {
            assert!(
                !closed,
                "lead-in/out contours must be explicit open polylines"
            );
            let first = polyline[0];
            let last = *polyline.last().unwrap();
            if oid == &outer_id {
                saw_outer = true;
                assert!(
                    !point_in_rect(first, 20.0, 20.0, 100.0, 100.0),
                    "outer lead-in must start outside outer rect: {first:?}"
                );
                assert!(
                    !point_in_rect(last, 20.0, 20.0, 100.0, 100.0),
                    "outer lead-out must end outside outer rect: {last:?}"
                );
            } else if oid == &hole_id {
                saw_hole = true;
                assert!(
                    point_in_rect(first, 50.0, 50.0, 40.0, 40.0),
                    "inner hole lead-in must start inside hole rect: {first:?}"
                );
                assert!(
                    point_in_rect(last, 50.0, 50.0, 40.0, 40.0),
                    "inner hole lead-out must end inside hole rect: {last:?}"
                );
            }
        }
    }
    assert!(saw_outer && saw_hole);
}

#[test]
fn lead_in_exceeding_bed_bounds_fails_closed_in_absolute_coords() {
    let mut project = Project::new("EdgeLeadIn");
    project.workspace.bed_width_mm = 100.0;
    project.workspace.bed_height_mm = 100.0;
    project.start_from = StartFromMode::AbsoluteCoords;
    let mut layer = Layer::new("Cut", OperationType::Line);
    let vs = layer.primary_entry_mut().vector_settings.as_mut().unwrap();
    vs.lead_in_enabled = true;
    vs.lead_in_length_mm = 6.0;
    vs.lead_in_angle_deg = 45.0;
    let layer_id = layer.id;
    project.layers.push(layer);
    // Placed 1 mm from the bed origin so a 6 mm outward lead-in crosses x < 0 or y < 0.
    project
        .objects
        .push(make_rect_object("NearEdge", layer_id, 1.0, 1.0, 20.0, 20.0));

    let err = build_plan(&project).expect_err("out-of-bed lead-in must fail closed");
    assert!(
        matches!(err, PlannerError::BoundsExceeded(_)),
        "expected BoundsExceeded, got {err:?}"
    );
}

#[test]
fn start_and_end_pause_propagate_to_plan_wait_and_duration() {
    let mut base_project = Project::new("Pause");
    base_project.workspace.bed_width_mm = 200.0;
    base_project.workspace.bed_height_mm = 200.0;
    let layer = Layer::new("Cut", OperationType::Line);
    let layer_id = layer.id;
    base_project.layers.push(layer);
    base_project
        .objects
        .push(make_rect_object("Box", layer_id, 20.0, 20.0, 30.0, 20.0));

    let baseline = build_plan(&base_project).unwrap();
    assert!(
        baseline
            .segments
            .iter()
            .all(|seg| seg.wait().start_pause_ms == 0 && seg.wait().end_pause_ms == 0)
    );

    let mut paused_project = base_project.clone();
    let vs = paused_project.layers[0]
        .primary_entry_mut()
        .vector_settings
        .as_mut()
        .unwrap();
    vs.start_pause_ms = 300;
    vs.end_pause_ms = 200;

    let paused = build_plan(&paused_project).unwrap();
    let vector_waits: Vec<(u32, u32)> = paused
        .segments
        .iter()
        .filter_map(|seg| match seg {
            PlanSegment::Vector { wait, .. } => Some((wait.start_pause_ms, wait.end_pause_ms)),
            _ => None,
        })
        .collect();
    assert_eq!(vector_waits, vec![(300, 200)]);
    assert!(
        (paused.estimated_duration_secs - baseline.estimated_duration_secs - 0.5).abs() < 1e-6,
        "expected +0.5 s from 300 ms + 200 ms pause"
    );
}

#[test]
fn dot_mode_resamples_after_kerf_accounts_duration_and_supports_print_and_cut() {
    use beambench_core::{PrintAndCutAlignment, PrintAndCutMode};
    use beambench_planner::{RasterRotationPolicy, apply_transform_to_segments};

    let mut project = Project::new("DotMode");
    project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
    project.workspace.bed_width_mm = 200.0;
    project.workspace.bed_height_mm = 200.0;
    let mut layer = Layer::new("Dots", OperationType::Line);
    let vs = layer.primary_entry_mut().vector_settings.as_mut().unwrap();
    vs.dot_mode_enabled = true;
    vs.dot_time_ms = 5.0;
    vs.dot_spacing_mm = 2.0;
    vs.kerf_offset_mm = 1.0; // expands 20x20 rect to 22x22 (perimeter 88 mm -> 44 dots)
    let layer_id = layer.id;
    project.layers.push(layer);
    project
        .objects
        .push(make_rect_object("Box", layer_id, 20.0, 20.0, 20.0, 20.0));

    let mut plan = build_plan(&project).expect("dot mode plan should build");
    let dot_segments: Vec<(&[Point2D], f64)> = plan
        .segments
        .iter()
        .filter_map(|seg| match seg {
            PlanSegment::Dot {
                points,
                dot_time_ms,
                ..
            } => Some((points.as_slice(), *dot_time_ms)),
            _ => None,
        })
        .collect();
    assert_eq!(dot_segments.len(), 1);
    assert_eq!(dot_segments[0].1, 5.0);
    // Kerf expanded perimeter = 88 mm at 2.0 mm spacing -> 44 dots (no duplicate closing dot).
    assert_eq!(dot_segments[0].0.len(), 44);
    // Duration includes at least 44 * 5 ms = 0.22 s of stationary dwell time.
    assert!(plan.estimated_duration_secs >= 0.22);

    // Print & Cut transform translates all dot positions cleanly.
    let first_before = dot_segments[0].0[0];
    let alignment = PrintAndCutAlignment::solve(
        Point2D::new(0.0, 0.0),
        Point2D::new(20.0, 0.0),
        Point2D::new(10.0, 5.0),
        Point2D::new(30.0, 5.0),
        PrintAndCutMode::AlignNoScale,
    )
    .expect("translation alignment should solve");
    apply_transform_to_segments(
        &mut plan.segments,
        &alignment,
        RasterRotationPolicy::RotateScanAngle,
    )
    .expect("Print & Cut transform should apply to Dot segments");
    let first_after = plan
        .segments
        .iter()
        .find_map(|seg| match seg {
            PlanSegment::Dot { points, .. } => points.first().copied(),
            _ => None,
        })
        .unwrap();
    assert!((first_after.x - (first_before.x + 10.0)).abs() < 1e-6);
    assert!((first_after.y - (first_before.y + 5.0)).abs() < 1e-6);
}

#[test]
fn dot_mode_fails_closed_with_perforation_or_excessive_dot_count_or_galvo() {
    use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
    use beambench_planner::{GalvoPlanError, lower_plan_to_galvo};

    let mut project = Project::new("DotConflict");
    project.workspace.bed_width_mm = 200.0;
    project.workspace.bed_height_mm = 200.0;
    let mut layer = Layer::new("Dots", OperationType::Line);
    let vs = layer.primary_entry_mut().vector_settings.as_mut().unwrap();
    vs.dot_mode_enabled = true;
    vs.perforation_enabled = true;
    let layer_id = layer.id;
    project.layers.push(layer);
    project
        .objects
        .push(make_rect_object("Box", layer_id, 20.0, 20.0, 20.0, 20.0));

    let err = build_plan(&project).expect_err("dot mode + perforation must fail closed");
    assert!(matches!(err, PlannerError::InvalidSettings(_)));

    // Turning perforation off and requesting > 250_000 dots fails closed cleanly.
    let mut huge = project.clone();
    let vs = huge.layers[0]
        .primary_entry_mut()
        .vector_settings
        .as_mut()
        .unwrap();
    vs.perforation_enabled = false;
    vs.dot_spacing_mm = 0.05;
    vs.passes = 40; // 40 passes * 8000 mm / 0.05 = 6.4M dots -> hits 250k cap
    huge.workspace.bed_width_mm = 5000.0;
    huge.workspace.bed_height_mm = 5000.0;
    huge.objects[0] = make_rect_object("Huge", layer_id, 10.0, 10.0, 2000.0, 2000.0);
    let cap_err = build_plan(&huge).expect_err("excessive dot count must fail closed");
    assert!(matches!(cap_err, PlannerError::InvalidSettings(_)));

    // Valid dot mode plan fails closed on galvo lowering.
    let mut valid = project;
    valid.layers[0]
        .primary_entry_mut()
        .vector_settings
        .as_mut()
        .unwrap()
        .perforation_enabled = false;
    let plan = build_plan(&valid).unwrap();
    let galvo_settings = GalvoProfileSettings {
        field_width_mm: 200.0,
        field_height_mm: 200.0,
        sources: vec![GalvoSource::default()],
        ..Default::default()
    };
    let galvo_err =
        lower_plan_to_galvo(&plan, &valid.layers, &galvo_settings).expect_err("galvo must reject");
    assert!(matches!(
        galvo_err,
        GalvoPlanError::DotModeUnsupported { .. }
    ));
}
