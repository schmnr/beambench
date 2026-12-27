//! xTool V2 P-series `.bgcode` job and frame compiler (P2, P2S, P3).
//!
//! Copyright (c) 2026 PiLight Developers (MIT License).
//! Adapted from PiLight `crates/core/src/xtool_p3.rs` (commit `1aed62f`).
//!
//! - P3 uses `# P100` markers, mode `LIFTING_PLATFORM_PROCESS`, bed lift `G0 V<lift> F2400`,
//!   and `G0Z40` head lens positioning, with both `VECTOR` and `BITMAP` blocks.
//! - P2 / P2S use `# P2s` markers, mode `LASER_PLANE`, and head focus `G0Z22` with no bed lift.
//! - Both upload as packed `tmp.bgcode` via [`encode_bgcode`].

use std::fmt::Write as _;

use crate::v2_bgcode::{encode_bgcode, format_gcode_num as num};
use crate::v2_compiler::{
    LoweredJob, V2Move, V2RasterKind, V2Section, XTOOL_V2_S_MAX, XToolV2CompileConfig,
    XToolV2CompileError, XToolV2CompiledJob, XToolV2JobFormat,
};

/// IR distance sensor reading to material surface when in focus (40 mm lens), mm.
pub const FOCUS_DISTANCE: f64 = 142.3;
/// Lift position `V` that focuses on a 0 mm surface, mm.
pub const BED_FOCUS_V: f64 = 179.85;
/// Coarse approach margin before fine sensor reading, mm.
pub const APPROACH_MARGIN: f64 = 1.5;
/// Maximum lift distance past `BED_FOCUS_V` allowed for thin sheets on slats, mm.
pub const MOST_BELOW: f64 = 2.0;

/// Fixed start/end overhead for P-series jobs, seconds.
pub const JOB_OVERHEAD_S: f64 = 30.0;
/// P3 vector acceleration estimate, mm/s².
pub const VECTOR_ACCEL: f64 = 420.0;
/// P3 bitmap/fill row acceleration estimate, mm/s².
pub const BITMAP_ACCEL: f64 = 2700.0;
/// P-series raster run-up acceleration constant, mm/s².
pub const RASTER_RUNUP_ACCEL: f64 = 5115.0;
/// P-series raster run-up speed share (8.798 mm at 300 mm/s), %.
pub const RASTER_RUNUP_PCT: f64 = 8.798 / 300.0 * 100.0;

/// P2 / P2S head focus lens Z position, mm.
pub const P2S_FOCAL_Z: f64 = 22.0;

/// Lift position `V` that focuses on material `height` mm thick.
pub fn lift_for_height(height: f64) -> f64 {
    BED_FOCUS_V - height.max(-MOST_BELOW)
}

/// Effective material height written into a job when Measure found a thin sheet below `BED_FOCUS_V`.
pub fn job_height(shown: f64, measured_lift: Option<f64>) -> f64 {
    match measured_lift {
        Some(v) if shown < 0.05 && v > BED_FOCUS_V => BED_FOCUS_V - v,
        _ => shown.max(0.0),
    }
}

/// Material height corresponding to a focused lift position `v` (0 for bare bed).
pub fn height_for_lift(v: f64) -> f64 {
    (BED_FOCUS_V - v).max(0.0)
}

/// Target focused lift position from current `v_now` and IR sensor `distance`.
pub fn focus_lift(v_now: f64, distance: f64) -> f64 {
    v_now + distance - FOCUS_DISTANCE
}

/// P-series raster run-up overscan per side at `speed_mm_s`, mm (at least 1 mm).
pub fn raster_overscan(speed_mm_s: f64) -> f64 {
    let v = speed_mm_s.max(0.0);
    (v * v / (2.0 * RASTER_RUNUP_ACCEL))
        .max(v * RASTER_RUNUP_PCT / 100.0)
        .max(1.0)
}

const BLOCK_SETUP: &[&str] = &["M2519S1T0", "M2627 S1"];

const FRAME_HEAD: &str = "\r\n# P100 HEAD\r\n\r\n#co2 laser\nM2518S2\n  \r\n# WorkingInfo={\"mode\":\"LIFTING_PLATFORM_PROCESS\"}\r\n# WorkingInfo={\"material\":0}\r\n# WorkingInfo={\"focalLen\":40}\r\n# WorkingInfo={\"speed\":100}\r\n# WorkingInfo={\"power\":3}\r\n\r\n\r\n\r\nM32X19600Y500\r\n\r\n";
const FRAME_SETUP: &str = "\r\nG4 P1\r\nG0 F30000\r\nG0 X0 Y0\r\nG0 U0\r\n\r\nM4 S0\r\nG1 F1000\r\nM19 S1\r\nM18 S0\r\nM541 S1\r\n\r\n\r\n\n\n\r\n# P100 VECTOR HEAD\r\n\r\nG4 P0.1\r\nG90\r\nM32X19600Y500\r\nM540X350000Y200000\r\n# motion_start\r\n\n# blockConfig={\"powerFactor\":0,\"isVector\":true,\"useOffset\":true,\"offset\":{}}\nM2519S1T0\nM2627 S1.0\n";
const FRAME_START: &str =
    "\nG0 F30000\n\nM32X19600Y1000\nM540X200000Y200000\n\n\nM15 S0\nM2509 B0\n  \n";
const FRAME_END: &str = "# P100 VECTOR TAIL\r\n# motion_end\r\n# END\r\n# P100 TAIL\r\nG4 P0.1\r\nG90\r\n\r\nG0 S0\r\nM3 S0\r\n\r\nG0 Z0\r\nG0 X0 Y0 F30000\r\n\r\nG0 U0 F12000\r\n\r\nG0 F10000\r\nG1 F10000\r\nM109 S0\r\n\r\nM6 P1\r\n\n";

fn s_value(mv: &V2Move) -> i64 {
    if mv.rapid || mv.power <= 0.0 {
        0
    } else {
        (mv.power * XTOOL_V2_S_MAX).round().clamp(1.0, 1000.0) as i64
    }
}

fn air_s_value(s: &V2Section) -> i64 {
    if s.settings.air_assist {
        (s.settings.air_level_percent.clamp(0.0, 100.0) * 10.0).round() as i64
    } else {
        0
    }
}

pub(crate) fn resolve_p3_lift(config: &XToolV2CompileConfig) -> Result<f64, XToolV2CompileError> {
    let bed_v = config.focus_v_mm.unwrap_or(BED_FOCUS_V);
    if !bed_v.is_finite() || bed_v < 0.0 || bed_v > BED_FOCUS_V + MOST_BELOW {
        return Err(XToolV2CompileError::FocusOutOfRange(format!(
            "P3 bare-bed focus V ({bed_v:.3} mm) is outside 0..={:.2} mm",
            BED_FOCUS_V + MOST_BELOW
        )));
    }
    let h = config.material_thickness_mm;
    if !h.is_finite() || h < -MOST_BELOW || h > bed_v {
        return Err(XToolV2CompileError::FocusOutOfRange(format!(
            "P3 material thickness ({h:.3} mm) is outside {:.1}..={bed_v:.2} mm",
            -MOST_BELOW
        )));
    }
    let lift = bed_v - h;
    if !lift.is_finite() || lift < 0.0 || lift > BED_FOCUS_V + MOST_BELOW {
        return Err(XToolV2CompileError::FocusOutOfRange(format!(
            "P3 bed lift V ({lift:.3} mm) is outside 0..={:.2} mm",
            BED_FOCUS_V + MOST_BELOW
        )));
    }
    Ok(lift)
}

fn write_bitmap_block(
    g: &mut String,
    s: &V2Section,
    config: &XToolV2CompileConfig,
    lift: f64,
    layer_max: f64,
    air: i64,
) {
    let mode = if s.raster_kind == Some(V2RasterKind::Fill) || s.is_grayscale {
        "grayscale"
    } else {
        "Jarvis"
    };
    g.push_str("# P100 BITMAP HEAD\nG4 P0.1\nM32X1960Y500\nM540X350000Y200000\n# motion_start\n");
    let _ = writeln!(
        g,
        "# blockConfig={{\"powerFactor\":{},\"density\":\"{:.2}\",\"power\":[0,100],\"bitmapMode\":\"{mode}\",\"useOffset\":true,\"offset\":{{}},\"isVector\":false}}",
        num((layer_max * 1000.0).round() / 1000.0),
        1.0 / s.interval_mm.max(0.01)
    );
    let _ = write!(
        g,
        "M2519S2T0\nM2627 S1\nG0 V{} F2400\nG0 F30000\nM32X1960Y1000\nM540X200000Y200000\nM15 S{air}\nM2509 B1\n",
        num(lift)
    );
    let feed = s
        .moves
        .iter()
        .find(|mv| !mv.rapid)
        .map(|mv| mv.feed)
        .unwrap_or(s.speed_mm_s * 60.0);
    let _ = writeln!(g, "G1F{}S0", num(feed));

    let mut moves = s.moves.iter();
    let Some(first) = moves.next() else {
        g.push_str("# P100 BITMAP TAIL\n# motion_end\n");
        return;
    };
    let (mut x, mut y) = config.corrected(first.x, first.y);
    let mut sv = 0i64;
    let _ = write!(g, "G0X{}Y{}\nG0Z40\n", num(x), num(y));
    for mv in moves {
        let (nx, ny) = config.corrected(mv.x, mv.y);
        let mut line = String::from("G1");
        if (nx - x).abs() > 1e-6 {
            let _ = write!(line, "X{}", num(nx));
        }
        if (ny - y).abs() > 1e-6 {
            let _ = write!(line, "Y{}", num(ny));
        }
        let s_now = s_value(mv);
        if line.len() == 2 {
            continue;
        }
        if s_now != sv {
            let _ = write!(line, "S{s_now}");
            sv = s_now;
        }
        g.push_str(&line);
        g.push('\n');
        (x, y) = (nx, ny);
    }
    g.push_str("# P100 BITMAP TAIL\n# motion_end\n");
}

pub(crate) fn p3_gcode(job: &LoweredJob, config: &XToolV2CompileConfig, lift: f64) -> String {
    let first = job.sections.first();
    let speed = first.map(|s| s.speed_mm_s).unwrap_or(100.0);
    let power = first.map(|s| s.max_power() * 100.0).unwrap_or(0.0);

    let mut g = String::new();
    g.push_str("# date=\n# version=1.10.15\n# algorithmVersion=\n");
    let _ = writeln!(
        g,
        "# gc={{\"size\":{{\"w\":{},\"h\":{}}}}}",
        num(config.bed_width_mm),
        num(config.bed_height_mm)
    );
    g.push_str("# gc={\"offset\":{\"x\":0,\"y\":0}}\n# gc={\"start\":{\"x\":0,\"y\":0.0000}}\n");
    g.push_str("# gc={\"keys\":[\"x\",\"y\"],\"rm\":1,\"is3DMode\":false}\n");
    g.push_str("# timeConfig={\"vectorAccel\":420,\"bitmapAccel\":3200,\"thresholdAngle\":174}\n");
    g.push_str("G90\nG0 F3000\n# P100 HEAD\n#co2 laser\nM2518S2\n");
    g.push_str(
        "# WorkingInfo={\"mode\":\"LIFTING_PLATFORM_PROCESS\"}\n# WorkingInfo={\"material\":0}\n",
    );
    g.push_str("# WorkingInfo={\"focalLen\":40}\n");
    let _ = write!(
        g,
        "# WorkingInfo={{\"speed\":{}}}\n# WorkingInfo={{\"power\":{}}}\n",
        num(speed.round()),
        num(power.round())
    );
    for line in [
        "M9064 B4",
        "G198 P70 \"M9064 B4\"",
        "G198 P78 \"M9064 B4\"",
        "M9039 C2",
        "G198 P69 \"M9039 C2\"",
        "G198 P76 \"M9039 V50\"",
        "G198 P76 \"M9043 H5 I5 J5 K194 L5 M5\"",
        "M32X1960Y500",
    ] {
        g.push_str(line);
        g.push('\n');
    }
    let _ = writeln!(g, "G0 V{} F2400", num(lift));
    for line in [
        "G4 P1",
        "G0 F30000",
        "G0 X0 Y0",
        "G0 U0",
        "M4 S0",
        "G1 F1000",
        "M19 S1",
        "M18 S0",
        "M541 S1",
    ] {
        g.push_str(line);
        g.push('\n');
    }

    // Compare the actual absolute positions in the file.
    let mut current_lift = num(lift);
    for s in &job.sections {
        let layer_max = s.max_power();
        let air = air_s_value(s);
        if s.raster_kind.is_some() {
            write_bitmap_block(&mut g, s, config, lift, layer_max, air);
            continue;
        }
        g.push_str(
            "# P100 VECTOR HEAD\nG4 P0.1\nG90\nM32X1960Y500\nM540X350000Y200000\n# motion_start\n",
        );
        let _ = writeln!(
            g,
            "# blockConfig={{\"powerFactor\":{},\"isVector\":true,\"useOffset\":true,\"offset\":{{}}}}",
            num((layer_max * 1000.0).round() / 1000.0)
        );
        for l in BLOCK_SETUP {
            g.push_str(l);
            g.push('\n');
        }
        // In lifting-platform mode the lens stays at Z40. Raising the
        // bed by the requested depth lowers focus relative to the surface.
        let target = num(lift + s.settings.z_depth_mm);
        if target != current_lift {
            g.push_str("G0 S0\n");
            current_lift = target;
        }
        let _ = write!(
            g,
            "G0 V{} F2400\nG0 F30000\nM32X1960Y1000\nM540X200000Y200000\nM15 S{air}\nM2509 B1\n",
            current_lift
        );
        let mut z_set = false;
        let mut sf: Option<(i64, f64)> = None;
        for mv in &s.moves {
            let (x, y) = config.corrected(mv.x, mv.y);
            if mv.rapid || mv.power <= 0.0 {
                let _ = writeln!(g, "G0X{}Y{}", num(x), num(y));
                if !z_set {
                    let _ = write!(g, "G0Z40\nG0X{}Y{}\n", num(x), num(y));
                    z_set = true;
                }
            } else {
                let sv = s_value(mv);
                let mut line = format!("G1X{}Y{}", num(x), num(y));
                if sf != Some((sv, mv.feed)) {
                    let _ = write!(line, "S{}F{}", sv, num(mv.feed));
                    sf = Some((sv, mv.feed));
                }
                g.push_str(&line);
                g.push('\n');
            }
        }
        g.push_str("# P100 VECTOR TAIL\n# motion_end\n");
    }

    g.push_str("# END\n# P100 TAIL\nG4 P0.1\nG90\nG0 S0\nM3 S0\n");
    if current_lift != num(lift) {
        let _ = writeln!(g, "G0 V{} F2400\nG0 F30000", num(lift));
    }
    g.push_str("G0 Z0\nG0 X0 Y0 F30000\nG0 U0 F12000\nG0 F10000\nG1 F10000\nM109 S0\nM6 P1");
    g
}

pub(crate) fn p2s_gcode(job: &LoweredJob, config: &XToolV2CompileConfig) -> String {
    let first = job.sections.first();
    let speed = first.map(|s| s.speed_mm_s).unwrap_or(100.0);
    let power = first.map(|s| s.max_power() * 100.0).unwrap_or(0.0);
    let z = num(P2S_FOCAL_Z);

    let mut g = String::new();
    g.push_str("# date=\n# version=1.11.13\n# algorithmVersion=\n");
    let _ = writeln!(
        g,
        "# gc={{\"size\":{{\"w\":{},\"h\":{}}}}}",
        num(config.bed_width_mm),
        num(config.bed_height_mm)
    );
    g.push_str("# gc={\"offset\":{\"x\":0,\"y\":0}}\n# gc={\"start\":{\"x\":0,\"y\":0.0000}}\n");
    g.push_str("# gc={\"keys\":[\"x\",\"y\"],\"rm\":1,\"is3DMode\":false}\n");
    g.push_str("# timeConfig={\"vectorAccel\":420,\"bitmapAccel\":3200,\"thresholdAngle\":174}\n");
    g.push_str("G90\nG0 F3000\n# P2s HEAD\n");
    g.push_str("# WorkingInfo={\"mode\":\"LASER_PLANE\"}\n# WorkingInfo={\"material\":0}\n");
    let _ = writeln!(g, "# WorkingInfo={{\"focalLen\":{z}}}");
    let _ = write!(
        g,
        "# WorkingInfo={{\"speed\":{}}}\n# WorkingInfo={{\"power\":{}}}\n",
        num(speed.round()),
        num(power.round())
    );
    for line in [
        "M9064 B3",
        "G198 P70 \"M9064 B3\"",
        "G198 P78 \"M9064 B3\"",
        "M9039 C2",
        "G198 P69 \"M9039 C2\"",
        "G198 P76 \"M9039 V50\"",
        "G198 P76 \"M9043 H4 I4 J4 K194 L4 M4\"",
        "M32X3200",
        "G0 F9600",
        "G0 X0 Y0",
        "M4 S0",
        "G1 F1000",
        "M19 S1",
        "M18 S0",
    ] {
        g.push_str(line);
        g.push('\n');
    }

    for s in &job.sections {
        let layer_max = s.max_power();
        let air = air_s_value(s);
        g.push_str("# P2s VECTOR HEAD\nG4 P0.1\nG90\n# motion_start\n");
        let _ = writeln!(
            g,
            "# blockConfig={{\"powerFactor\": {}, \"isVector\": true}} ",
            num((layer_max * 1000.0).round() / 1000.0)
        );
        let _ = write!(g, "M117S1\nM2519S1T0\nM15 S{air}\n");
        let mut z_set = false;
        let mut sf: Option<(i64, f64)> = None;
        for mv in &s.moves {
            let (x, y) = config.corrected(mv.x, mv.y);
            if mv.rapid || mv.power <= 0.0 {
                let _ = writeln!(g, "G0X{}Y{}", num(x), num(y));
                if !z_set {
                    let _ = write!(g, "G0Z{z}\nG0X{}Y{}\n", num(x), num(y));
                    z_set = true;
                }
            } else {
                let sv = s_value(mv);
                let mut line = format!("G1X{}Y{}", num(x), num(y));
                if sf != Some((sv, mv.feed)) {
                    let _ = write!(line, "S{}F{}", sv, num(mv.feed));
                    sf = Some((sv, mv.feed));
                }
                g.push_str(&line);
                g.push('\n');
            }
        }
        g.push_str("# P2s VECTOR TAIL\n# motion_end\n");
    }

    g.push_str("# END\n# P2s TAIL\nG90\nG0 S0\nM3 S0\nG0 Z0\nG0 X0 Y0\nG0 U0\nG0 F10000\nG1 F10000\nG4 P0.1\nM109 S0\nM6 P1\n");
    g
}

/// Build a P3 frame trace with the laser and air assist off (`S0`, `M15 S0`, `M2509 B0`).
///
/// Points outside the bed are clamped to `[0..bed_w, 0..bed_h]`; the boolean reports whether any
/// point was clamped.
pub fn p3_frame_gcode(
    path: &[(f64, f64)],
    config: &XToolV2CompileConfig,
    lift: f64,
) -> Result<(String, bool), XToolV2CompileError> {
    let mut held = false;
    let mut pts = Vec::with_capacity(path.len());
    for &(px, py) in path {
        let (x, y) = config.corrected(px, py);
        if !x.is_finite() || !y.is_finite() {
            return Err(XToolV2CompileError::UnsupportedFeature(
                "frame outline contains a non-finite coordinate".into(),
            ));
        }
        let clamped = (
            x.clamp(0.0, config.bed_width_mm),
            y.clamp(0.0, config.bed_height_mm),
        );
        held |= (clamped.0 - x).abs() > 0.01 || (clamped.1 - y).abs() > 0.01;
        pts.push(clamped);
    }
    if pts.len() < 2 {
        return Err(XToolV2CompileError::EmptyPlan);
    }
    if !lift.is_finite() {
        return Err(XToolV2CompileError::FocusOutOfRange(
            "P3 frame lift position must be finite".into(),
        ));
    }

    let v = num(lift);
    let mut g = format!("{FRAME_HEAD}G0 V{v} F2400{FRAME_SETUP}G0 V{v} F2400{FRAME_START}");
    let (x0, y0) = pts[0];
    let _ = write!(
        g,
        "G0X{x}Y{y}\nG0Z0.000\nG0X{x}Y{y}\n",
        x = num(x0),
        y = num(y0)
    );
    let frame_f = num(config.frame_speed_mm_min);
    for (i, &(x, y)) in pts[1..].iter().enumerate() {
        let suffix = if i == 0 {
            format!("S0F{frame_f}")
        } else {
            String::new()
        };
        let _ = writeln!(g, "G1X{}Y{}{}", num(x), num(y), suffix);
    }
    g.push_str(FRAME_END);
    Ok((g, held))
}

fn p2s_frame_gcode(
    path: &[(f64, f64)],
    config: &XToolV2CompileConfig,
) -> Result<String, XToolV2CompileError> {
    if path.len() < 2 {
        return Err(XToolV2CompileError::EmptyPlan);
    }
    let mut pts = Vec::with_capacity(path.len());
    for &(px, py) in path {
        let (x, y) = config.corrected(px, py);
        if !x.is_finite() || !y.is_finite() {
            return Err(XToolV2CompileError::UnsupportedFeature(
                "frame outline contains a non-finite coordinate".into(),
            ));
        }
        pts.push((
            x.clamp(0.0, config.bed_width_mm),
            y.clamp(0.0, config.bed_height_mm),
        ));
    }
    let frame_f = num(config.frame_speed_mm_min);
    let mut g = String::new();
    g.push_str("G90\nG0 F3000\n# P2s HEAD\n# WorkingInfo={\"mode\":\"LASER_PLANE\"}\n");
    g.push_str("G0 F9600\nG0 X0 Y0\nM4 S0\nG1 F1000\nM19 S1\nM18 S0\n");
    g.push_str("# P2s VECTOR HEAD\nG4 P0.1\nG90\n# motion_start\n");
    g.push_str("# blockConfig={\"powerFactor\": 0, \"isVector\": true} \n");
    g.push_str("M117S1\nM2519S1T0\nM15 S0\n");
    let (x0, y0) = pts[0];
    let _ = write!(
        g,
        "G0X{x}Y{y}\nG0Z0\nG0X{x}Y{y}\n",
        x = num(x0),
        y = num(y0)
    );
    for (i, &(x, y)) in pts[1..].iter().enumerate() {
        if i == 0 {
            let _ = writeln!(g, "G1X{}Y{}S0F{}", num(x), num(y), frame_f);
        } else {
            let _ = writeln!(g, "G1X{}Y{}", num(x), num(y));
        }
    }
    g.push_str("# P2s VECTOR TAIL\n# motion_end\n# END\n# P2s TAIL\nG90\nG0 S0\nM3 S0\nG0 Z0\nG0 X0 Y0\nG0 U0\nG0 F10000\nG1 F10000\nG4 P0.1\nM109 S0\nM6 P1\n");
    Ok(g)
}

pub(crate) fn compile_pseries_frame(
    outline: &[(f64, f64)],
    config: &XToolV2CompileConfig,
) -> Result<String, XToolV2CompileError> {
    if config.model.is_p2_style() {
        p2s_frame_gcode(outline, config)
    } else {
        let lift = match config.p3_frame_bed_v_mm {
            // The frame sends the bed to this height, so a reading that cannot
            // be right must not get that far. At rest it can be just below zero.
            Some(v) if !(-1.0..=BED_FOCUS_V + MOST_BELOW).contains(&v) => {
                return Err(XToolV2CompileError::FocusOutOfRange(format!(
                    "P3 bed lift V ({v:.3} mm) is outside 0..={:.2} mm",
                    BED_FOCUS_V + MOST_BELOW
                )));
            }
            Some(v) => v,
            None => resolve_p3_lift(config)?,
        };
        let (gcode, _) = p3_frame_gcode(outline, config, lift)?;
        Ok(gcode)
    }
}

pub(crate) fn compile_pseries_bgcode(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
    bounds_mm: (f64, f64, f64, f64),
) -> Result<XToolV2CompiledJob, XToolV2CompileError> {
    let outline = job.bounding_outline();
    if outline.is_empty() {
        return Err(XToolV2CompileError::EmptyPlan);
    }

    let (text, frame_gcode) = if config.model.is_p2_style() {
        let text = p2s_gcode(job, config);
        let frame = p2s_frame_gcode(&outline, config)?;
        (text, frame)
    } else {
        let lift = resolve_p3_lift(config)?;
        let text = p3_gcode(job, config, lift);
        let (frame, _) = p3_frame_gcode(&outline, config, lift)?;
        (text, frame)
    };

    Ok(XToolV2CompiledJob {
        format: XToolV2JobFormat::PSeriesBgcode,
        filename: config.model.job_filename().to_string(),
        bytes: encode_bgcode(&text),
        frame_gcode,
        estimated_secs: job.estimate_motion_secs() + JOB_OVERHEAD_S,
        bounds_mm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2_bgcode::decode_bgcode;
    use crate::v2_compiler::{
        XToolV2CompileConfig, XToolV2JobFormat, XToolV2LayerSettings, XToolV2Model, compile_v2_job,
    };
    use crate::v2_x1_zip::x1_raster_overscan;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::{
        DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
        Scanline,
    };
    use chrono::Utc;
    use uuid::Uuid;

    fn square_plan(pts: &[(f64, f64)], power_pct: f64, feed: f64) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "pseries-test".into(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::zero(), Point2D::new(600.0, 305.0)),
            total_distance_mm: 50.0,
            estimated_duration_secs: 1.0,
            segments: vec![PlanSegment::Vector {
                polyline: pts.iter().map(|&(x, y)| Point2D::new(x, y)).collect(),
                closed: true,
                power_percent: power_pct,
                speed_mm_min: feed,
                layer_id: "l1".into(),
                cut_entry_id: "c1".into(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
                wait: Default::default(),
            }],
            layer_order: vec!["l1".into()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    #[test]
    fn focus_math_and_overscan_match_studio_recordings() {
        let v = focus_lift(173.400_009_155_273_4, 143.699_996_948_242_2);
        assert!((v - 174.800_005_948_242_2).abs() < 1e-6, "{v}");
        assert!((focus_lift(30.0, 287.2) - APPROACH_MARGIN - 173.4).abs() < 0.01);
        assert!((lift_for_height(height_for_lift(v)) - v).abs() < 1e-9);
        assert_eq!(lift_for_height(-3.0), BED_FOCUS_V + MOST_BELOW);

        let thin_v = focus_lift(179.7, 143.6);
        assert!(
            (lift_for_height(job_height(height_for_lift(thin_v), Some(thin_v))) - 181.0).abs()
                < 1e-6
        );
        assert_eq!(job_height(3.0, Some(thin_v)), 3.0);
        assert_eq!(job_height(0.0, Some(173.9)), 0.0);

        assert!((raster_overscan(300.0) - 8.798).abs() < 0.001);
        assert!((raster_overscan(100.0) - 2.933).abs() < 0.001);
        assert!((raster_overscan(500.0) - 24.438).abs() < 0.01);
        assert!(raster_overscan(300.0) < x1_raster_overscan(300.0) / 2.0);
    }

    #[test]
    fn p3_vector_and_bitmap_bgcode_headers_and_lift() {
        let mut plan = square_plan(
            &[
                (494.92, 204.95),
                (506.383, 204.95),
                (506.383, 214.236),
                (494.92, 214.236),
            ],
            10.0,
            6000.0,
        );
        plan.segments.push(PlanSegment::Raster {
            scanlines: vec![Scanline {
                y_mm: 220.0,
                runs: vec![ScanRun {
                    start_x_mm: 500.0,
                    end_x_mm: 520.0,
                    power_values: Vec::new(),
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 18_000.0,
            layer_id: "l2".into(),
            cut_entry_id: "c2".into(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::zero(),
            overscan_mm: 5.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 40.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
            wait: Default::default(),
        });

        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::P3);
        cfg.material_thickness_mm = 5.05;
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        assert_eq!(compiled.format, XToolV2JobFormat::PSeriesBgcode);
        assert_eq!(compiled.filename, "tmp.bgcode");

        let text = decode_bgcode(&compiled.bytes);
        assert!(text.contains("# P100 HEAD"), "{text}");
        assert!(
            text.contains("# WorkingInfo={\"mode\":\"LIFTING_PLATFORM_PROCESS\"}"),
            "{text}"
        );
        assert!(text.contains("# WorkingInfo={\"power\":10}"), "{text}");
        assert!(text.contains("G00 V0174.80 F2400"), "{text}");
        assert!(text.contains("# P100 VECTOR HEAD"), "{text}");
        assert!(text.contains("# P100 BITMAP HEAD"), "{text}");
        assert!(text.contains("bitmapMode\":\"Jarvis"), "{text}");
        assert!(compiled.frame_gcode.contains("# P100 HEAD"));
        assert!(compiled.frame_gcode.contains("M2509 B0"));
        assert!(compiled.frame_gcode.contains("G0 V174.8 F2400"));
    }

    #[test]
    fn p2_and_p2s_emit_p2s_style_without_bed_lift() {
        let plan = square_plan(
            &[
                (224.108, 85.307),
                (249.004, 85.307),
                (249.004, 118.324),
                (224.108, 118.324),
            ],
            5.0,
            6000.0,
        );
        for model in [XToolV2Model::P2, XToolV2Model::P2S] {
            let mut cfg = XToolV2CompileConfig::for_model(model);
            cfg.default_layer = XToolV2LayerSettings {
                air_assist: true,
                air_level_percent: 6.4,
                ..XToolV2LayerSettings::default_for_model(model)
            };
            let compiled = compile_v2_job(&plan, &cfg).unwrap();
            let text = decode_bgcode(&compiled.bytes);
            assert!(text.starts_with("# date=\n# version=1.11.13\n"), "{text}");
            assert!(text.contains("# P2s HEAD"), "{text}");
            assert!(
                text.contains("# WorkingInfo={\"mode\":\"LASER_PLANE\"}"),
                "{text}"
            );
            assert!(text.contains("# WorkingInfo={\"focalLen\":22}"), "{text}");
            assert!(text.contains("M15 S64"), "{text}");
            assert!(text.contains("G00Z22"), "{text}");
            assert!(!text.contains("G00 V"), "{text}");
        }
    }

    #[test]
    fn p3_frame_clamps_out_of_bed_points_and_keeps_laser_off() {
        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::P3);
        cfg.position_offset_mm = (-30.0, 0.0);
        cfg.scale_pct = (0.0, 5.0);
        let (frame, held) =
            p3_frame_gcode(&[(-5.0, 10.0), (2000.0, 10.0), (50.0, 900.0)], &cfg, 181.0).unwrap();
        assert!(held);
        assert!(frame.contains("M2509 B0"));
        assert!(frame.contains("G0 V181 F2400"));
        assert!(frame.contains("S0F6000"));
        assert!(frame.contains("G1X915Y10.5"));
    }

    #[test]
    fn p3_refuses_out_of_range_focus_v_and_compiles_grayscale_raster() {
        let plan = ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "p3-gray".into(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::zero(), Point2D::new(915.0, 458.0)),
            total_distance_mm: 20.0,
            estimated_duration_secs: 1.0,
            segments: vec![PlanSegment::Raster {
                scanlines: vec![Scanline {
                    y_mm: 100.0,
                    runs: vec![ScanRun {
                        start_x_mm: 100.0,
                        end_x_mm: 110.0,
                        power_values: vec![128, 255],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                power_mode: PowerMode::Grayscale,
                speed_mm_min: 18_000.0,
                layer_id: "gray".into(),
                cut_entry_id: "c-gray".into(),
                scan_angle_deg: 0.0,
                scan_origin: Point2D::zero(),
                overscan_mm: 5.0,
                outlines: Vec::new(),
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 80.0,
                power_min_percent: 10.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 0.0,
                depth_pass: None,
                wait: Default::default(),
            }],
            layer_order: vec!["gray".into()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };

        let mut bad = XToolV2CompileConfig::for_model(XToolV2Model::P3);
        bad.focus_v_mm = Some(250.0);
        assert!(matches!(
            compile_v2_job(&plan, &bad),
            Err(crate::v2_compiler::XToolV2CompileError::FocusOutOfRange(_))
        ));

        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::P3);
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        let text = decode_bgcode(&compiled.bytes);
        assert!(text.contains("\"bitmapMode\":\"grayscale\""), "{text}");
        assert!(text.contains("S0800"), "{text}");
    }
}
