//! xTool V2 X1 `PROCESSING.zip` job and `border.zip` / `motor.gc` frame compiler.
//!
//! Copyright (c) 2026 PiLight Developers (MIT License).
//! Adapted from PiLight `crates/core/src/xtool_v2.rs` (commit `1aed62f`).
//!
//! `PROCESSING.zip` contains three members:
//! - `galvo_0.gc` (empty for X1 gantry CO2 head)
//! - `motor_0.gc` (gantry G-code with `# JS001 <W>W` markers, WorkingInfo, and V-axis focus)
//! - `task_multi.json` (segment list with exact uncompressed `motor_file_size`)

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use beambench_planner::{ExecutionPlan, PlanSegment, ScanAxis};
use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::v2_bgcode::format_gcode_num as num;
use crate::v2_compiler::{
    LoweredJob, V2RasterKind, V2Section, XTOOL_V2_S_MAX, XToolV2CompileConfig, XToolV2CompileError,
    XToolV2CompiledJob, XToolV2JobFormat,
};

/// Default V-axis position focusing on the bare X1 bed, mm.
pub const DEFAULT_BED_FOCUS_V: f64 = 151.157;
/// Maximum allowed X1 material thickness, mm.
pub const X1_MAX_THICKNESS_MM: f64 = 80.0;
/// X1 travel speed, mm/min (`G0 F30000`).
pub const X1_TRAVEL_FEED: f64 = 30_000.0;
/// Maximum X1 raster scan speed, mm/s (`F36000`).
pub const X1_MAX_RASTER_SPEED: f64 = 600.0;
/// Fixed X1 job start/end overhead, seconds.
pub const X1_JOB_OVERHEAD_S: f64 = 15.0;

/// X1 V-axis focus parameters with strict safety bounds validation (`0..=80` mm thickness).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct X1Focus {
    /// V position focusing on the bare bed (mm, downward from top).
    pub bed_v: f64,
    /// Material thickness (mm, `0.0..=80.0`).
    pub thickness_mm: f64,
}

impl Default for X1Focus {
    fn default() -> Self {
        Self {
            bed_v: DEFAULT_BED_FOCUS_V,
            thickness_mm: 0.0,
        }
    }
}

impl X1Focus {
    pub fn from_config(config: &XToolV2CompileConfig) -> Self {
        Self {
            bed_v: config.focus_v_mm.unwrap_or(DEFAULT_BED_FOCUS_V),
            thickness_mm: config.material_thickness_mm,
        }
    }

    /// Compute the target V-axis position for the job, refusing out-of-range thickness or travel.
    pub fn v(&self) -> Result<f64, XToolV2CompileError> {
        if !self.bed_v.is_finite() || self.bed_v < 0.0 {
            return Err(XToolV2CompileError::FocusOutOfRange(format!(
                "X1 bed focus V ({:.3} mm) must be finite and non-negative",
                self.bed_v
            )));
        }
        if !self.thickness_mm.is_finite()
            || !(0.0..=X1_MAX_THICKNESS_MM).contains(&self.thickness_mm)
        {
            return Err(XToolV2CompileError::FocusOutOfRange(format!(
                "X1 material thickness {:.1} mm is out of range (0–{:.0} mm)",
                self.thickness_mm, X1_MAX_THICKNESS_MM
            )));
        }
        let v = self.bed_v - self.thickness_mm;
        if v < 0.0 {
            return Err(XToolV2CompileError::FocusOutOfRange(format!(
                "X1 material thickness {:.1} mm exceeds available V travel (bed_v={:.3} mm)",
                self.thickness_mm, self.bed_v
            )));
        }
        Ok(v)
    }
}

/// X1 raster run-up per side, mm (`v² / 2727 + 7`, speed capped at `X1_MAX_RASTER_SPEED`).
pub fn x1_raster_overscan(speed_mm_s: f64) -> f64 {
    let v = speed_mm_s.clamp(0.0, X1_MAX_RASTER_SPEED);
    v * v / 2727.0 + 7.0
}

/// X1 right-to-left raster backlash shift, mm, interpolated from xTool Studio recordings.
pub fn x1_backlash(speed_mm_s: f64) -> f64 {
    let pts = [(300.0, 0.32), (484.0, 0.3536), (600.0, 0.465)];
    let v = speed_mm_s.min(X1_MAX_RASTER_SPEED);
    let ((v0, b0), (v1, b1)) = if v <= pts[1].0 {
        (pts[0], pts[1])
    } else {
        (pts[1], pts[2])
    };
    (b0 + (b1 - b0) * (v - v0) / (v1 - v0)).max(0.0)
}

/// Classify an `ExecutionPlan` for the X1 task id suffix.
pub fn x1_job_kind(plan: &ExecutionPlan) -> &'static str {
    let mut has_image = false;
    let mut has_fill = false;
    for seg in &plan.segments {
        if let PlanSegment::Raster {
            scan_axis,
            scan_angle_deg,
            outlines,
            ..
        } = seg
            && *scan_axis == ScanAxis::Horizontal
            && scan_angle_deg.rem_euclid(180.0).abs() < 1e-6
        {
            if outlines.is_empty() {
                has_image = true;
            } else {
                has_fill = true;
            }
        }
    }
    if has_image {
        "BITMAP_ENGRAVING"
    } else if has_fill {
        "FILL_VECTOR_ENGRAVING"
    } else {
        "VECTOR_CUTTING"
    }
}

/// Whether the X1 red dot can reach every point of `path` given `dot_offset`.
pub fn x1_frame_reach(
    path: &[(f64, f64)],
    config: &XToolV2CompileConfig,
    dot_offset: (f64, f64),
) -> bool {
    path.iter().all(|&(px, py)| {
        let (x, y) = config.corrected(px, py);
        let (hx, hy) = (x + dot_offset.0, y + dot_offset.1);
        (-0.01..=config.bed_width_mm + 0.01).contains(&hx)
            && (-0.01..=config.bed_height_mm + 0.01).contains(&hy)
    })
}

fn air_s_value(s: &V2Section) -> i64 {
    if s.settings.air_assist {
        (s.settings.air_level_percent.clamp(0.0, 100.0) * 10.0).round() as i64
    } else {
        0
    }
}

fn write_raster_block(
    g: &mut String,
    s: &V2Section,
    config: &XToolV2CompileConfig,
    watt_label: &str,
    kind: u8,
    layer_max: f64,
    air: i64,
) -> Result<(), XToolV2CompileError> {
    let speed = s.speed_mm_s.max(1.0);
    let backlash = if s.bidir { x1_backlash(speed) } else { 0.0 };
    let mode = if kind == 2 || s.is_grayscale {
        "grayscale"
    } else {
        "Jarvis"
    };
    let _ = writeln!(g, "# {watt_label} BITMAP START");
    let _ = writeln!(
        g,
        "# blockConfig={{\"powerFactor\":{},\"isVector\":false,\"useOffset\":false,\"offset\":{{\"x\":0,\"y\":0}},\"bitmapMode\":\"{mode}\",\"density\":\"{:.4}\",\"power\":[0,100],\"backlashValue\":{}}}",
        num(layer_max),
        1.0 / s.interval_mm.max(0.01),
        num((backlash * 10_000.0).round() / 10_000.0)
    );
    let _ = write!(g, "# motion_start\nM1002 P{kind}\nM15 S{air}\nM4707 S0\n");
    let feed = s
        .moves
        .iter()
        .find(|mv| !mv.rapid)
        .map(|mv| mv.feed)
        .unwrap_or(speed * 60.0);
    let _ = writeln!(g, "G1F{}S0", num(feed));

    let (mut cx, mut cy, mut cs, mut cf) = (f64::NAN, f64::NAN, 0_i64, feed);
    let mut prev: Option<(f64, f64)> = None;
    for mv in &s.moves {
        let (x, y) = config.corrected(mv.x, mv.y);
        if mv.rapid {
            let _ = writeln!(g, "G0X{}Y{}", num(x), num(y));
            (cx, cy) = (x, y);
            prev = Some((x, y));
            continue;
        }
        let leftward = prev.is_some_and(|(px, py)| (py - y).abs() < 1e-6 && x < px - 1e-6);
        prev = Some((x, y));
        let x = if leftward { x - backlash } else { x };
        config.check_output_point(x, y)?;
        let sv = (mv.power * XTOOL_V2_S_MAX).round().clamp(0.0, 1000.0) as i64;
        let mut line = String::from("G1");
        if (x - cx).abs() >= 5e-4 || cx.is_nan() {
            let _ = write!(line, "X{}", num(x));
        }
        if (y - cy).abs() >= 5e-4 || cy.is_nan() {
            let _ = write!(line, "Y{}", num(y));
        }
        if line.len() == 2 {
            continue;
        }
        if sv != cs {
            let _ = write!(line, "S{sv}");
        }
        if (mv.feed - cf).abs() > 1e-6 {
            let _ = write!(line, "F{}", num(mv.feed));
        }
        g.push_str(&line);
        g.push('\n');
        (cx, cy, cs, cf) = (x, y, sv, mv.feed);
    }
    let _ = write!(g, "# {watt_label} BITMAP TAIL\nG1 S0\n# motion_end\n");
    Ok(())
}

pub(crate) fn x1_motor_gcode(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
    focus: X1Focus,
    bounds_mm: (f64, f64, f64, f64),
) -> Result<String, XToolV2CompileError> {
    let focus_v = focus.v()?;
    let watt_label = format!("JS001 {}W", config.watts.round() as i64);
    let (bx0, by0, bx1, by1) = bounds_mm;
    let max_power = job
        .sections
        .iter()
        .map(V2Section::max_power)
        .fold(0.0_f64, f64::max);

    let mut modes: Vec<u8> = job
        .sections
        .iter()
        .map(|s| match s.raster_kind {
            Some(V2RasterKind::Fill) => 2,
            Some(V2RasterKind::Image) => 3,
            None => 1,
        })
        .collect();
    modes.sort_unstable();
    modes.dedup();
    if modes.is_empty() {
        modes.push(1);
    }
    let mode_list: Vec<String> = modes.iter().map(u8::to_string).collect();

    let min_speed = job
        .sections
        .iter()
        .flat_map(|s| s.moves.iter())
        .filter(|mv| !mv.rapid && mv.power > 0.0)
        .map(|mv| mv.feed / 60.0)
        .fold(f64::INFINITY, f64::min);
    let min_speed = if min_speed.is_finite() {
        min_speed.round().max(1.0) as i64
    } else {
        100
    };

    let mut g = String::new();
    let _ = writeln!(g, "# {watt_label} HEAD");
    g.push_str("# WorkingInfo={\"head\":4}\n");
    let _ = writeln!(
        g,
        "# WorkingInfo={{\"proc_mode\":[{}]}}",
        mode_list.join(",")
    );
    let _ = writeln!(
        g,
        "# WorkingInfo={{\"thickness\":{}}}",
        num(focus.thickness_mm)
    );
    let _ = writeln!(
        g,
        "# WorkingInfo={{\"process_bbox\":[{},{},{},{}]}}",
        num(bx0),
        num(by0),
        num(bx1),
        num(by1)
    );
    let _ = writeln!(
        g,
        "# WorkingInfo={{\"max_power\":{}}}",
        (max_power * 100.0).round() as i64
    );
    let _ = writeln!(g, "# WorkingInfo={{\"min_speed\":{min_speed}}}");
    let _ = writeln!(
        g,
        "# gc={{\"skipVAxis\":true,\"keys\":[\"x\",\"y\"],\"maxZ\":{},\"cameraYDir\":-1}}",
        num(focus.bed_v)
    );

    for line in [
        "G90",
        "G1 F30000",
        "G0 F30000",
        "G20",
        "M4711 S2000",
        "M32 X1500 Y1500 U200",
        "M4708 A1",
        "M541 S0",
        "G0 X0 Y0 F30000",
        "M4710 S1",
        "M4642 S3300",
        "G4 P100",
        "M4641 S1",
        "G4 P2000",
    ] {
        g.push_str(line);
        g.push('\n');
    }
    let _ = writeln!(g, "G0 V{} F2400", num(focus_v));
    for line in [
        "G0 F30000",
        "M4706 S0",
        "M15 S1000",
        "M4685 S1",
        "G4 P2000",
        "M4685 S0",
        "M15 S0",
    ] {
        g.push_str(line);
        g.push('\n');
    }

    let mut vector_open = false;
    let close_vector = |g: &mut String, open: &mut bool| {
        if *open {
            let _ = write!(
                g,
                "G0X0Y0\n# {watt_label} VECTOR TAIL\nG1 S0\n# motion_end\n"
            );
            *open = false;
        }
    };

    for s in &job.sections {
        let layer_max = s.max_power();
        if layer_max <= 0.0 {
            continue;
        }
        let air = air_s_value(s);
        if let Some(kind) = s.raster_kind {
            close_vector(&mut g, &mut vector_open);
            let p_code = match kind {
                V2RasterKind::Fill => 2,
                V2RasterKind::Image => 3,
            };
            write_raster_block(&mut g, s, config, &watt_label, p_code, layer_max, air)?;
            continue;
        }

        let _ = writeln!(g, "# {watt_label} VECTOR START");
        let _ = writeln!(
            g,
            "# blockConfig={{\"powerFactor\":{},\"isVector\":true,\"useOffset\":false,\"offset\":{{\"x\":0,\"y\":0}}}}",
            num(layer_max)
        );
        let _ = write!(g, "# motion_start\nM1002 P1\nM15 S{air}\nM4707 S0.5\n");
        vector_open = true;

        for mv in &s.moves {
            let (x, y) = config.corrected(mv.x, mv.y);
            if mv.rapid || mv.power <= 0.0 {
                let _ = writeln!(g, "G0X{}Y{}", num(x), num(y));
            } else {
                let sv = (mv.power * XTOOL_V2_S_MAX).round().clamp(1.0, 1000.0) as i64;
                let _ = writeln!(g, "G1X{}Y{}S{}F{}", num(x), num(y), sv, num(mv.feed));
            }
        }
    }
    close_vector(&mut g, &mut vector_open);

    g.push_str("# END\n");
    for line in [
        "G0 V0 F2400",
        "G0 F30000",
        "G0 X0 Y0 F30000",
        "G0 U0 F30000",
        "G1 S0",
        "M6",
        "M4641 S0",
    ] {
        g.push_str(line);
        g.push('\n');
    }
    let _ = writeln!(g, "# {watt_label} TAIL");
    Ok(g)
}

fn task_multi_json(motor_len: usize) -> String {
    format!(
        "{{\n  \"seg-0\": {{\n    \"cycle_num\": 1,\n    \"galvo_file_name\": \"galvo_0.gc\",\n    \"galvo_file_size\": 0,\n    \"mode\": \"MOTOR\",\n    \"motor_file_name\": \"motor_0.gc\",\n    \"motor_file_size\": {motor_len},\n    \"workhead\": \"CO2\"\n  }},\n  \"task_list\": [\n    \"seg-0\"\n  ],\n  \"task_total\": 1\n}}"
    )
}

fn build_zip_archive(
    members: &[(&str, &[u8])],
    deflate: bool,
) -> Result<Vec<u8>, XToolV2CompileError> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        for &(name, data) in members {
            let method = if deflate && !data.is_empty() {
                CompressionMethod::Deflated
            } else {
                CompressionMethod::Stored
            };
            let options = SimpleFileOptions::default().compression_method(method);
            zip.start_file(name, options)
                .map_err(|e| XToolV2CompileError::ArchiveError(e.to_string()))?;
            zip.write_all(data)
                .map_err(|e| XToolV2CompileError::ArchiveError(e.to_string()))?;
        }
        zip.finish()
            .map_err(|e| XToolV2CompileError::ArchiveError(e.to_string()))?;
    }
    Ok(cursor.into_inner())
}

/// Build the X1 red-dot frame G-code (`motor.gc` inside `border.zip`).
pub fn x1_frame_gcode(
    path: &[(f64, f64)],
    config: &XToolV2CompileConfig,
    focus: X1Focus,
) -> Result<String, XToolV2CompileError> {
    if path.len() < 2 {
        return Err(XToolV2CompileError::EmptyPlan);
    }
    let v = focus.v()?;
    let watt = config.watts.round() as i64;
    let dot_offset = config.x1_dot_offset_mm;

    let mut g = String::new();
    let _ = write!(g, "# JS001 {watt}W HEAD\n\n");
    let _ = writeln!(
        g,
        "# gc={{\"skipVAxis\":true,\"keys\":[\"x\",\"y\"],\"maxZ\":{},\"cameraYDir\":-1}}",
        num(focus.bed_v)
    );
    for line in [
        "G90",
        "G1 F30000 ",
        "G0 F30000",
        "M4711 S2500",
        "M32 X2500 Y2500 U200",
        "M4708 A1",
        "M541 S0",
    ] {
        g.push_str(line);
        g.push('\n');
    }
    let _ = write!(g, "G0 V{} F2400\nG0 F30000\nG0 U0 F30000\n\n", num(v));
    g.push_str("# JS001 WALKBORDER VECTOR START\n");
    g.push_str("# blockConfig={\"powerFactor\":0,\"isVector\":true,\"useOffset\":false,\"offset\":{\"x\":0,\"y\":0}}\n");
    g.push_str("# motion_start\n");

    let head = |px: f64, py: f64| {
        let (x, y) = config.corrected(px, py);
        let (hx, hy) = (x + dot_offset.0, y + dot_offset.1);
        if !hx.is_finite() || !hy.is_finite() {
            return Err(XToolV2CompileError::UnsupportedFeature(
                "frame outline contains a non-finite coordinate".into(),
            ));
        }
        Ok((
            hx.clamp(0.0, config.bed_width_mm),
            hy.clamp(0.0, config.bed_height_mm),
        ))
    };
    let (x0, y0) = head(path[0].0, path[0].1)?;
    let _ = writeln!(g, "G0X{}Y{}", num(x0), num(y0));
    let frame_f = num(config.frame_speed_mm_min);
    for (i, &(px, py)) in path.iter().enumerate().skip(1) {
        let (x, y) = head(px, py)?;
        if i == 1 {
            let _ = writeln!(g, "G1X{}Y{}S0F{}", num(x), num(y), frame_f);
        } else {
            let _ = writeln!(g, "G1X{}Y{}", num(x), num(y));
        }
    }
    let _ = write!(
        g,
        "# JS001 {watt}W VECTOR TAIL\nG1 S0\n# motion_end\nG0 U0 F30000\nG1 S0\nM6\n# JS001 {watt}W TAIL\n"
    );
    Ok(g)
}

/// Package an X1 red-dot frame trace into `border.zip` (`galvo.gc` + `motor.gc`, stored).
pub fn build_x1_frame_zip(
    path: &[(f64, f64)],
    config: &XToolV2CompileConfig,
    focus: X1Focus,
) -> Result<Vec<u8>, XToolV2CompileError> {
    let motor = x1_frame_gcode(path, config, focus)?;
    build_zip_archive(&[("galvo.gc", b""), ("motor.gc", motor.as_bytes())], false)
}

pub(crate) fn compile_x1_zip(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
    bounds_mm: (f64, f64, f64, f64),
) -> Result<XToolV2CompiledJob, XToolV2CompileError> {
    let focus = X1Focus::from_config(config);
    let motor = x1_motor_gcode(job, config, focus, bounds_mm)?;
    let task = task_multi_json(motor.len());
    let bytes = build_zip_archive(
        &[
            ("galvo_0.gc", b""),
            ("motor_0.gc", motor.as_bytes()),
            ("task_multi.json", task.as_bytes()),
        ],
        true,
    )?;
    let outline = job.bounding_outline();
    let frame_gcode = x1_frame_gcode(&outline, config, focus)?;

    Ok(XToolV2CompiledJob {
        format: XToolV2JobFormat::X1Zip,
        filename: config.model.job_filename().to_string(),
        bytes,
        frame_gcode,
        estimated_secs: job.estimate_motion_secs() + X1_JOB_OVERHEAD_S,
        bounds_mm,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::*;
    use crate::v2_compiler::{
        XToolV2CompileConfig, XToolV2CompileError, XToolV2JobFormat, XToolV2LayerSettings,
        XToolV2Model, compile_v2_job,
    };
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::{
        DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
        Scanline,
    };
    use chrono::Utc;
    use uuid::Uuid;

    fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "x1-test".into(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::zero(), Point2D::new(615.0, 320.0)),
            total_distance_mm: 50.0,
            estimated_duration_secs: 1.0,
            segments,
            layer_order: vec!["l1".into()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    fn vector_seg(
        layer_id: &str,
        cut_entry_id: &str,
        pts: &[(f64, f64)],
        power_pct: f64,
    ) -> PlanSegment {
        PlanSegment::Vector {
            polyline: pts.iter().map(|&(x, y)| Point2D::new(x, y)).collect(),
            closed: false,
            power_percent: power_pct,
            speed_mm_min: 6000.0,
            layer_id: layer_id.into(),
            cut_entry_id: cut_entry_id.into(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        }
    }

    #[test]
    fn processing_zip_structure_headers_and_multi_layer_air() {
        let plan = make_plan(vec![
            vector_seg("low", "cut-low", &[(10.0, 10.0), (20.0, 10.0)], 10.0),
            vector_seg("high", "cut-high", &[(40.0, 10.0), (50.0, 10.0)], 30.0),
        ]);
        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        cfg.material_thickness_mm = 3.0;
        cfg.layer_settings.insert(
            "cut-low".into(),
            XToolV2LayerSettings {
                air_assist: true,
                air_level_percent: 10.0,
                ..XToolV2LayerSettings::default_for_model(XToolV2Model::X1)
            },
        );
        cfg.layer_settings.insert(
            "cut-high".into(),
            XToolV2LayerSettings {
                air_assist: false,
                air_level_percent: 0.0,
                ..XToolV2LayerSettings::default_for_model(XToolV2Model::X1)
            },
        );

        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        assert_eq!(compiled.format, XToolV2JobFormat::X1Zip);
        assert_eq!(compiled.filename, "PROCESSING.zip");

        let mut archive = zip::ZipArchive::new(Cursor::new(&compiled.bytes)).unwrap();
        assert_eq!(archive.len(), 3);
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert_eq!(names, ["galvo_0.gc", "motor_0.gc", "task_multi.json"]);

        let mut galvo = Vec::new();
        archive
            .by_name("galvo_0.gc")
            .unwrap()
            .read_to_end(&mut galvo)
            .unwrap();
        assert!(galvo.is_empty());

        let mut motor = String::new();
        archive
            .by_name("motor_0.gc")
            .unwrap()
            .read_to_string(&mut motor)
            .unwrap();
        assert!(motor.contains("# JS001 55W HEAD"), "{motor}");
        assert!(motor.contains("G0 V148.157 F2400"), "{motor}");
        assert!(motor.contains("\"thickness\":3"), "{motor}");
        assert!(motor.contains("\"max_power\":30"), "{motor}");
        assert!(motor.contains("\"process_bbox\":[10,10,50,10]"), "{motor}");
        assert_eq!(motor.matches("VECTOR START").count(), 2, "{motor}");
        assert_eq!(motor.matches("VECTOR TAIL").count(), 1, "{motor}");
        assert!(motor.contains("M15 S100\n"), "{motor}");
        assert!(motor.contains("G1X20Y10S100F6000"), "{motor}");
        assert!(motor.contains("G1X50Y10S300F6000"), "{motor}");

        let mut task_text = String::new();
        archive
            .by_name("task_multi.json")
            .unwrap()
            .read_to_string(&mut task_text)
            .unwrap();
        let task: serde_json::Value = serde_json::from_str(&task_text).unwrap();
        assert_eq!(task["seg-0"]["motor_file_size"], motor.len());
        assert_eq!(task["seg-0"]["galvo_file_size"], 0);
        assert_eq!(task["seg-0"]["workhead"], "CO2");
    }

    #[test]
    fn x1_focus_refuses_out_of_range_thickness() {
        assert_eq!(X1Focus::default().v().unwrap(), DEFAULT_BED_FOCUS_V);
        assert!(
            X1Focus {
                bed_v: 151.0,
                thickness_mm: -1.0
            }
            .v()
            .is_err()
        );
        assert!(
            X1Focus {
                bed_v: 151.0,
                thickness_mm: 80.1
            }
            .v()
            .is_err()
        );
        assert!(
            X1Focus {
                bed_v: 40.0,
                thickness_mm: 50.0
            }
            .v()
            .is_err()
        );

        let plan = make_plan(vec![vector_seg(
            "l1",
            "c1",
            &[(10.0, 10.0), (20.0, 10.0)],
            20.0,
        )]);
        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        cfg.material_thickness_mm = 85.0;
        assert!(matches!(
            compile_v2_job(&plan, &cfg),
            Err(XToolV2CompileError::FocusOutOfRange(_))
        ));
    }

    #[test]
    fn x1_raster_block_backlash_and_frame_zip() {
        let plan = make_plan(vec![PlanSegment::Raster {
            scanlines: vec![
                Scanline {
                    y_mm: 50.0,
                    runs: vec![ScanRun {
                        start_x_mm: 100.0,
                        end_x_mm: 140.0,
                        power_values: Vec::new(),
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 50.1,
                    runs: vec![ScanRun {
                        start_x_mm: 100.0,
                        end_x_mm: 140.0,
                        power_values: Vec::new(),
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 18_000.0,
            layer_id: "img".into(),
            cut_entry_id: "c-img".into(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::zero(),
            overscan_mm: 40.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 50.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
            wait: Default::default(),
        }]);
        assert_eq!(x1_job_kind(&plan), "BITMAP_ENGRAVING");
        // Raw run-up fits. The right-to-left return would pass x=0 after backlash.
        let mut shifted = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        shifted.position_offset_mm = (-59.9, 0.);
        assert!(
            matches!(compile_v2_job(&plan, &shifted), Err(XToolV2CompileError::OutOfBounds {x, ..}) if x < 0. && x > -0.33)
        );

        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&compiled.bytes)).unwrap();
        let mut motor = String::new();
        archive
            .by_name("motor_0.gc")
            .unwrap()
            .read_to_string(&mut motor)
            .unwrap();
        assert!(motor.contains("# JS001 55W BITMAP START"), "{motor}");
        assert!(motor.contains("M1002 P3"), "{motor}");
        assert!(motor.contains("\"backlashValue\":0.32"), "{motor}");

        for (v, runup, back) in [
            (300.0, 40.0, 0.32),
            (484.0, 93.0, 0.3536),
            (600.0, 139.0, 0.465),
        ] {
            assert!((x1_raster_overscan(v) - runup).abs() < 0.2);
            assert!((x1_backlash(v) - back).abs() < 1e-6);
        }

        let mut frame_cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        frame_cfg.x1_dot_offset_mm = (76.599, 50.003);
        let path = [
            (214.931, 188.761),
            (267.477, 188.761),
            (267.477, 198.705),
            (214.931, 198.705),
            (214.931, 188.761),
        ];
        assert!(x1_frame_reach(
            &path,
            &frame_cfg,
            frame_cfg.x1_dot_offset_mm
        ));
        assert!(!x1_frame_reach(
            &[(580.0, 10.0), (590.0, 10.0)],
            &frame_cfg,
            frame_cfg.x1_dot_offset_mm
        ));
        let border_zip = build_x1_frame_zip(&path, &frame_cfg, X1Focus::default()).unwrap();
        let mut b_arc = zip::ZipArchive::new(Cursor::new(border_zip)).unwrap();
        let mut b_motor = String::new();
        b_arc
            .by_name("motor.gc")
            .unwrap()
            .read_to_string(&mut b_motor)
            .unwrap();
        assert!(b_motor.contains("# JS001 WALKBORDER VECTOR START"));
        assert!(b_motor.contains("G0X291.53Y238.764\nG1X344.076Y238.764S0F6000\n"));
    }

    #[test]
    fn x1_raster_caps_speed_at_600_mm_s_enforces_runup_and_smooth_row_hops() {
        let plan = make_plan(vec![PlanSegment::Raster {
            scanlines: vec![
                Scanline {
                    y_mm: 100.0,
                    runs: vec![ScanRun {
                        start_x_mm: 200.0,
                        end_x_mm: 240.0,
                        power_values: Vec::new(),
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 100.1,
                    runs: vec![ScanRun {
                        start_x_mm: 200.0,
                        end_x_mm: 240.0,
                        power_values: Vec::new(),
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            // 1000 mm/s exceeds X1's 600 mm/s raster cap (36000 mm/min).
            speed_mm_min: 60_000.0,
            layer_id: "img".into(),
            cut_entry_id: "c-img".into(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::zero(),
            overscan_mm: 0.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 50.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
            wait: Default::default(),
        }]);
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&compiled.bytes)).unwrap();
        let mut motor = String::new();
        archive
            .by_name("motor_0.gc")
            .unwrap()
            .read_to_string(&mut motor)
            .unwrap();
        assert!(
            motor.contains("G1F36000S0\n"),
            "capped to 600 mm/s:\n{motor}"
        );
        assert!(motor.contains("\"backlashValue\":0.465}"), "{motor}");
        assert!(
            motor.contains("G1Y100.1\n"),
            "adjacent row hop must stay modal G1:\n{motor}"
        );
        assert!(
            !motor.contains("G0X379.013Y100.1"),
            "no stop-and-go G0 between rows:\n{motor}"
        );
    }
}
