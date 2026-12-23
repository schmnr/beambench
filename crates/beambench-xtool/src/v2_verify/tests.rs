use super::*;
use crate::{XToolV2Model, v2_compiler::compile_v2_job_with_motion};
use beambench_common::geometry::{Bounds, Point2D};
use beambench_planner::{
    DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
    Scanline,
};
use std::io::Write;
use uuid::Uuid;

fn vector(y: f64) -> PlanSegment {
    PlanSegment::Vector {
        polyline: vec![
            Point2D::new(10., y),
            Point2D::new(20., y),
            Point2D::new(21.3125, y + 1.),
        ],
        closed: false,
        power_percent: 25.,
        speed_mm_min: 6000.,
        layer_id: "layer".into(),
        cut_entry_id: "vector".into(),
        perforation_enabled: false,
        perforation_on_ms: 0.,
        perforation_off_ms: 0.,
        source_object_id: None,
        source_subpath_index: None,
        wait: Default::default(),
    }
}

fn raster() -> PlanSegment {
    let row = |y, direction| Scanline {
        y_mm: y,
        direction,
        runs: vec![ScanRun {
            start_x_mm: 100.,
            end_x_mm: 140.,
            power_values: vec![64, 128, 255, 0, 255],
        }]
        .into(),
    };
    PlanSegment::Raster {
        scanlines: vec![
            row(50., ScanDirection::LeftToRight),
            row(50.1, ScanDirection::RightToLeft),
        ],
        line_interval_mm: 0.1,
        direction_mode: DirectionMode::Bidirectional,
        power_mode: PowerMode::Grayscale,
        speed_mm_min: 18000.,
        layer_id: "image".into(),
        cut_entry_id: "raster".into(),
        scan_angle_deg: 0.,
        scan_origin: Point2D::zero(),
        overscan_mm: 40.,
        outlines: Vec::new(),
        scan_axis: ScanAxis::Horizontal,
        power_max_percent: 50.,
        power_min_percent: 0.,
        dot_width_correction_mm: 0.,
        ramp_length_mm: 0.,
        x_pixel_mm: 8.,
        depth_pass: None,
        wait: Default::default(),
    }
}

fn job(
    cfg: &XToolV2CompileConfig,
    segments: Vec<PlanSegment>,
) -> (XToolV2CompiledJob, Vec<Vec<V2Move>>) {
    let plan = ExecutionPlan {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        revision_hash: "verify".into(),
        created_at: chrono::Utc::now(),
        bounds: Bounds::new(Point2D::zero(), Point2D::new(180., 70.)),
        total_distance_mm: 0.,
        estimated_duration_secs: 0.,
        segments,
        layer_order: vec![],
        warnings: vec![],
        failed_entries: vec![],
    };
    let mut expected = Vec::new();
    let job = compile_v2_job_with_motion(&plan, cfg, |section, _| expected.push(section.to_vec()))
        .unwrap();
    verify_file(&job, cfg, &expected).unwrap();
    (job, expected)
}

// Repackage modified motion with valid archive checksums and updated lengths.
// Verifying the container alone must not pass these cases.
fn edit(job: &mut XToolV2CompiledJob, change: impl Fn(&str) -> String) {
    if job.format == XToolV2JobFormat::XfTar {
        let mut tar = tar::Archive::new(&job.bytes[..]);
        let mut builder = tar::Builder::new(Vec::new());
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            let mut header = entry.header().clone();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            if entry.path_bytes().as_ref() == b"motion.bgcode" {
                let text = decode_bgcode(&data);
                let modified = change(&text);
                assert_ne!(modified, text);
                data = encode_bgcode(&modified);
            }
            header.set_size(data.len() as u64);
            header.set_cksum();
            builder.append(&header, &data[..]).unwrap();
        }
        job.bytes = builder.into_inner().unwrap();
    } else {
        let text = read_x1(job).unwrap();
        let changed = change(&text);
        assert_ne!(changed, text);
        let mut archive = zip::ZipArchive::new(Cursor::new(&job.bytes)).unwrap();
        let mut task: Value =
            serde_json::from_reader(archive.by_name("task_multi.json").unwrap()).unwrap();
        task["seg-0"]["motor_file_size"] = Value::from(changed.len());
        let mut builder = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            ("galvo_0.gc", String::new()),
            ("motor_0.gc", changed),
            ("task_multi.json", task.to_string()),
        ] {
            builder
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            builder.write_all(data.as_bytes()).unwrap();
        }
        job.bytes = builder.finish().unwrap().into_inner();
    }
}

#[test]
fn rejects_repacked_coordinate_power_feed_and_order_corruption() {
    for model in [
        XToolV2Model::F1,
        XToolV2Model::F1Ultra,
        XToolV2Model::F2Ultra,
        XToolV2Model::F2UltraUv,
        XToolV2Model::X1,
    ] {
        let cfg = XToolV2CompileConfig::for_model(model);
        let (good, expected) = job(&cfg, vec![vector(10.), vector(15.)]);
        for (original, changed) in [("X20Y", "X21Y"), ("250F", "251F"), ("F6000", "F6001")] {
            let mut bad = good.clone();
            edit(&mut bad, |text| text.replacen(original, changed, 1));
            assert!(
                verify_file(&bad, &cfg, &expected).is_err(),
                "{model:?} {original}"
            );
        }
        let mut dropped = good.clone();
        edit(&mut dropped, |text| {
            text.lines()
                .filter(|line| !line.contains("X20Y"))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n"
        });
        assert!(verify_file(&dropped, &cfg, &expected).is_err());
        let mut extra = good.clone();
        edit(&mut extra, |text| {
            text.replace("# END\n", "G1X20Y20S250F6000\n# END\n")
        });
        assert!(verify_file(&extra, &cfg, &expected).is_err());
        let mut truncated = good;
        truncated.bytes.truncate(truncated.bytes.len() / 2);
        assert!(verify_file(&truncated, &cfg, &expected).is_err());
    }
}

#[test]
fn x1_replays_modal_raster_after_vectors_with_scaled_and_backlash_corrected_positions() {
    let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
    cfg.position_offset_mm = (1.25, 2.);
    cfg.scale_pct = (2., 0.);
    cfg.material_thickness_mm = 3.;
    let (mut file, expected) = job(&cfg, vec![vector(15.), vector(25.), raster(), vector(30.)]);
    edit(&mut file, |text| text.replacen("Y52.1", "Y52.2", 1));
    assert!(verify_file(&file, &cfg, &expected).is_err());
}

#[test]
fn rejects_an_unexpected_focus_move_or_offset_in_x1_block() {
    let cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
    let (good, expected) = job(&cfg, vec![vector(15.)]);
    for (original, changed) in [
        ("# END", "G0 V5 F2400\n# END"),
        (r#""useOffset":false"#, r#""useOffset":true"#),
        (r#""x":0"#, r#""x":1"#),
        ("# END", "G1 S500\n# END"),
    ] {
        let mut bad = good.clone();
        edit(&mut bad, |text| text.replace(original, changed));
        assert!(verify_file(&bad, &cfg, &expected).is_err(), "{changed}");
    }
}
