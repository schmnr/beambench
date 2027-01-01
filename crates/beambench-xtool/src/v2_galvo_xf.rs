//! xTool V2 Galvo `.xf` job and `tmpFrame.gcode` compiler (F1, F1 Ultra, F2 Ultra, F2 Ultra UV).
//!
//! Copyright (c) 2026 PiLight Developers (MIT License).
//! Adapted from PiLight `crates/core/src/xtool_gs.rs` (commit `1aed62f`).
//!
//! A galvo job is `tmp.xf`, a POSIX ustar tar archive containing:
//! - `preview.jpg` (minimal valid 64x64 white baseline JPEG thumbnail)
//! - `border.gcode` (plain-text frame outline trace)
//! - `motion.bgcode` (packed `.bgcode` motion stream)
//! - `description.json` (per-layer settings and estimated duration)
//!
//! Standalone framing uses `tmpFrame.gcode` in plain text.
//! Coordinates are top-left field mm (`0..bed_w`, `0..bed_h`), `S` is power in tenths of a
//! percent (`0..=1000`), and `F` is feed rate in mm/min.

use md5::{Digest, Md5};
use std::fmt::Write as _;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};

use crate::v2_bgcode::{encode_bgcode, format_gcode_num as num};
use crate::v2_compiler::{
    LoweredJob, XTOOL_V2_S_MAX, XToolV2CompileConfig, XToolV2CompileError, XToolV2CompiledJob,
    XToolV2JobFormat, XToolV2LaserSource,
};

/// Default diode framing power (`S64` = 6.4%) on F1 / F1 Ultra / F2 Ultra.
pub const FRAME_S: i64 = 64;
/// Default galvo framing speed (`1_440_000` mm/min = 24 m/s).
pub const FRAME_F: f64 = 1_440_000.0;

/// Maximum downward focus step allowed in a single galvo job when experimental Z stepping is opted in.
pub const GALVO_MAX_DOWN_MM: f64 = 20.0;
/// Minimum safe lift height for galvo Z stepping (mm).
pub const GALVO_LOWEST_Z_MM: f64 = 1.0;

/// Minimal valid 64x64 white RGB JFIF baseline JPEG thumbnail for `preview.jpg`.
const MINIMAL_PREVIEW_JPG: &[u8] = &[
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x06, 0x04, 0x05, 0x06, 0x05, 0x04, 0x06,
    0x06, 0x05, 0x06, 0x07, 0x07, 0x06, 0x08, 0x0a, 0x10, 0x0a, 0x0a, 0x09, 0x09, 0x0a, 0x14, 0x0e,
    0x0f, 0x0c, 0x10, 0x17, 0x14, 0x18, 0x18, 0x17, 0x14, 0x16, 0x16, 0x1a, 0x1d, 0x25, 0x1f, 0x1a,
    0x1b, 0x23, 0x1c, 0x16, 0x16, 0x20, 0x2c, 0x20, 0x23, 0x26, 0x27, 0x29, 0x2a, 0x29, 0x19, 0x1f,
    0x2d, 0x30, 0x2d, 0x28, 0x30, 0x25, 0x28, 0x29, 0x28, 0xff, 0xdb, 0x00, 0x43, 0x01, 0x07, 0x07,
    0x07, 0x0a, 0x08, 0x0a, 0x13, 0x0a, 0x0a, 0x13, 0x28, 0x1a, 0x16, 0x1a, 0x28, 0x28, 0x28, 0x28,
    0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28,
    0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28,
    0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0xff, 0xc0,
    0x00, 0x11, 0x08, 0x00, 0x40, 0x00, 0x40, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11,
    0x01, 0xff, 0xc4, 0x00, 0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09,
    0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05,
    0x05, 0x04, 0x04, 0x00, 0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21,
    0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23,
    0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17,
    0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a,
    0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a,
    0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
    0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
    0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7,
    0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5,
    0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1,
    0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xc4, 0x00, 0x1f, 0x01, 0x00, 0x03,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x11, 0x00,
    0x02, 0x01, 0x02, 0x04, 0x04, 0x03, 0x04, 0x07, 0x05, 0x04, 0x04, 0x00, 0x01, 0x02, 0x77, 0x00,
    0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13,
    0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15,
    0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27,
    0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88,
    0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6,
    0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4,
    0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9,
    0xfa, 0xff, 0xda, 0x00, 0x0c, 0x03, 0x01, 0x00, 0x02, 0x11, 0x03, 0x11, 0x00, 0x3f, 0x00, 0xfa,
    0xa6, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0,
    0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0,
    0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0,
    0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0, 0x02, 0x8a, 0x28, 0xa0,
    0x0f, 0xff, 0xd9,
];

/// Return the minimal valid JPEG preview embedded in `.xf` archives.
pub fn minimal_preview_jpg() -> &'static [u8] {
    MINIMAL_PREVIEW_JPG
}

fn uv_khz(freq: f64) -> f64 {
    if freq.is_finite() && freq > 0.0 {
        freq.round()
    } else {
        40.0
    }
}

fn mopa_khz(freq: f64) -> f64 {
    if freq.is_finite() && freq > 0.0 {
        freq.round()
    } else {
        65.0
    }
}

fn mopa_pulse_ns(pulse_ns: f64) -> f64 {
    if pulse_ns.is_finite() && pulse_ns > 0.0 {
        pulse_ns.round()
    } else {
        200.0
    }
}

fn z_line(g: &mut String, focus_z: f64, depth: f64) {
    let _ = writeln!(g, "G90");
    let _ = writeln!(g, "G0 S0");
    let _ = writeln!(g, "G0 Z{} F600", num(focus_z - depth));
    let _ = writeln!(g, "G0 F180000");
}

fn validate_galvo_z(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
) -> Result<Option<f64>, XToolV2CompileError> {
    let wants_z = job
        .sections
        .iter()
        .any(|s| s.settings.z_depth_mm.abs() > 1e-9);
    if !wants_z {
        return Ok(None);
    }
    if !config.allow_experimental_galvo_z {
        return Err(XToolV2CompileError::GalvoZSteppingDisabled);
    }
    let focus_z = config.focus_v_mm.ok_or_else(|| {
        XToolV2CompileError::FocusOutOfRange(
            "galvo Z-stepping requires a measured focus height (focus_v_mm)".into(),
        )
    })?;
    if !focus_z.is_finite() || focus_z < GALVO_LOWEST_Z_MM {
        return Err(XToolV2CompileError::FocusOutOfRange(format!(
            "measured focus Z ({focus_z:.3} mm) must be at least {GALVO_LOWEST_Z_MM:.1} mm"
        )));
    }
    for s in &job.sections {
        let depth = s.settings.z_depth_mm;
        if !depth.is_finite() {
            return Err(XToolV2CompileError::FocusOutOfRange(
                "layer Z step depth must be finite".into(),
            ));
        }
        if depth.abs() > GALVO_MAX_DOWN_MM {
            return Err(XToolV2CompileError::FocusOutOfRange(format!(
                "layer \"{}\" Z depth {:.1} mm exceeds the {:.0} mm galvo limit",
                s.layer_id,
                depth.abs(),
                GALVO_MAX_DOWN_MM
            )));
        }
        if focus_z - depth < GALVO_LOWEST_Z_MM {
            return Err(XToolV2CompileError::FocusOutOfRange(format!(
                "layer \"{}\" target Z ({:.3} mm) is below the {:.1} mm minimum",
                s.layer_id,
                focus_z - depth,
                GALVO_LOWEST_Z_MM
            )));
        }
    }
    Ok(Some(focus_z))
}

// Studio uses a synchronized relative lift between F2 vector passes.
// Keep the framing program planar, and restore both absolute mode and the
// jump feed after the lift. The preview decoder verifies the packed words.
fn relative_step(g: &mut String, delta: f64) {
    let _ = writeln!(
        g,
        "G0 S0\nG102\nG91\nG0Z{}F600\nG90\nG103\nG0F180000",
        num(delta)
    );
}

// Flush only after a complete line. A decimal run or a comment cannot be
// split across two independent calls to the binary encoder.
fn flush_motion(
    g: &mut String,
    output: &mut impl Write,
    digest: &mut Md5,
    cancelled: &impl Fn() -> bool,
) -> Result<(), XToolV2CompileError> {
    if cancelled() {
        return Err(archive_error("Job cancelled"));
    }
    let packed = encode_bgcode(g);
    output.write_all(&packed).map_err(archive_error)?;
    digest.update(&packed);
    g.clear();
    Ok(())
}

fn galvo_motion_gcode(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
    relative: bool,
    output: &mut impl Write,
    cancelled: &impl Fn() -> bool,
) -> Result<[u8; 16], XToolV2CompileError> {
    let mut digest = Md5::new();
    let focus_z = validate_galvo_z(job, config)?;
    let mark = config.model.galvo_marker();
    let is_uv = config.model.is_uv();
    let mut g = String::new();

    g.push_str("# date=\n# version=1.10.15\n# algorithmVersion=\n");
    let _ = writeln!(
        g,
        "# gc={{\"size\":{{\"w\":{},\"h\":{}}}}}",
        num(config.bed_width_mm),
        num(config.bed_height_mm)
    );
    g.push_str("# gc={\"offset\":{\"x\":0,\"y\":0}}\n# gc={\"start\":{\"x\":0,\"y\":0.0000}}\n");
    g.push_str("# gc={\"keys\":[\"x\",\"y\"],\"rm\":1,\"is3DMode\":false}\n# timeConfig=\n");

    for line in [
        "G90",
        "G0 F3000",
        "G4P5",
        "G198 P85 \"M9401 D2 V500\"",
        "M9064 B3",
        "G198 P70 \"M9064 B3\"",
        "G198 P78 \"M9064 B3\"",
        "M9039 C2",
        "G198 P69 \"M9039 C2\"",
        "G198 P76 \"M9039 V50\"",
        "G198 P76 \"M9043 H1 I1 J1 K194 L1 M1\"",
        "G4P5",
    ] {
        g.push_str(line);
        g.push('\n');
    }
    let _ = write!(
        g,
        "# {mark} HEAD\nG0 F180000\nM4 S0\nG1 F180000\nG0 X0 Y0\n"
    );

    let mut real = (0.0_f64, 0.0_f64);
    let mut planned = job.start;
    let mut depth = 0.0_f64;
    if let Some(fz) = focus_z
        && !relative
    {
        z_line(&mut g, fz, depth);
    }

    for s in &job.sections {
        let layer_max = s.max_power();
        if layer_max <= 0.0 {
            if let Some(mv) = s.moves.last() {
                planned = (mv.x, mv.y);
            }
            continue;
        }
        // Aim each relative move at the rounded absolute target so the
        // three-decimal file precision cannot accumulate drift.
        let target = if relative {
            (s.settings.z_depth_mm * 1000.).round() / 1000.
        } else {
            s.settings.z_depth_mm
        };
        if let Some(fz) = focus_z
            && (target - depth).abs() > 1e-9
        {
            if relative {
                relative_step(&mut g, depth - target);
            } else {
                z_line(&mut g, fz, s.settings.z_depth_mm);
            }
            depth = target;
        }
        let _ = write!(g, "# {mark} VECTOR HEAD\n# motion_start\nG4P1\n");
        if is_uv || s.settings.laser_source == XToolV2LaserSource::Uv {
            let _ = write!(
                g,
                "G22\nG90\nG0Q{}\n",
                num(uv_khz(s.settings.frequency_khz))
            );
        } else if s.settings.laser_source == XToolV2LaserSource::Diode {
            g.push_str("G21\nG90\n");
        } else if config.model == crate::XToolV2Model::F1 {
            // The original F1's infrared source has no adjustable pulse width.
            let _ = writeln!(
                g,
                "G22\nG90\nG0Q{}",
                num(mopa_khz(s.settings.frequency_khz))
            );
        } else {
            let _ = write!(
                g,
                "G22\nG90\nG0H{}\nG0Q{}\n",
                num(mopa_pulse_ns(s.settings.pulse_width_ns)),
                num(mopa_khz(s.settings.frequency_khz))
            );
        }
        g.push_str("G4P1\nM523P40\n");
        let _ = writeln!(
            g,
            "# blockConfig={{\"powerFactor\":{},\"isVector\":true,\"crossDot\":false}}",
            num(layer_max)
        );

        for mv in &s.moves {
            if g.len() >= 32 * 1024 {
                flush_motion(&mut g, output, &mut digest, cancelled)?;
            }
            let (x, y) = (mv.x, mv.y);
            if mv.rapid || mv.power <= 0.0 {
                let _ = writeln!(g, "G0X{}Y{}", num(x), num(y));
            } else {
                if (real.0 - planned.0).abs() > 1e-6 || (real.1 - planned.1).abs() > 1e-6 {
                    let _ = writeln!(g, "G0X{}Y{}", num(planned.0), num(planned.1));
                }
                let sv = (mv.power * XTOOL_V2_S_MAX).round().clamp(1.0, 1000.0) as i64;
                let _ = writeln!(g, "G1X{}Y{}S{}F{}", num(x), num(y), sv, num(mv.feed));
            }
            real = (x, y);
            planned = (x, y);
        }
        let _ = write!(g, "# {mark} VECTOR TAIL\n# motion_end\n");
    }

    if let Some(fz) = focus_z
        && depth.abs() > 1e-9
    {
        if relative {
            relative_step(&mut g, depth);
        } else {
            z_line(&mut g, fz, 0.0);
        }
    }
    let _ = write!(
        g,
        "# END\n# {mark} TAIL\nG90\nG0 S0\nG1 F180000\nM536 U0\nM6 P1\n"
    );
    flush_motion(&mut g, output, &mut digest, cancelled)?;
    Ok(digest.finalize().into())
}

/// Build plain-text `tmpFrame.gcode` / `border.gcode` tracing `path` (top-left field mm).
pub fn galvo_frame_gcode(path: &[(f64, f64)], config: &XToolV2CompileConfig) -> String {
    let mark = config.model.galvo_marker();
    // Keep the XF member, but never supply a powered border or motion
    // to a UV head, including when a saved frame power is nonzero.
    if config.model.is_uv() {
        return String::new();
    }
    let frame_s = if config.frame_power_s > 0 {
        i64::from(config.frame_power_s.min(1000))
    } else {
        FRAME_S
    };
    let frame_f = config.frame_speed_mm_min;

    let mut g = format!(
        "\n# {mark} HEAD\nG0 F180000\nM4 S0\nG1 F180000\nM114 S1\n\n\n# {mark} VECTOR HEAD\n# motion_start\n\nG21\nG90\n\n"
    );
    let _ = writeln!(
        g,
        "# blockConfig={{\"powerFactor\":{},\"isVector\":true,\"crossDot\":false}}",
        num(frame_s as f64 / 1000.0)
    );
    for (i, &(px, py)) in path.iter().enumerate() {
        let (x, y) = config.corrected(px, py);
        if i == 0 {
            let _ = writeln!(g, "G0X{}Y{}", num(x), num(y));
        } else if i == 1 {
            let _ = writeln!(g, "G1X{}Y{}S{}F{}", num(x), num(y), frame_s, num(frame_f));
        } else {
            let _ = writeln!(g, "G1X{}Y{}", num(x), num(y));
        }
    }
    let _ = write!(
        g,
        "\n# {mark} VECTOR TAIL\n# motion_end\n# END\n# {mark} TAIL\nG90\nG0 S0\nG1 F180000\nM536 U0\nM6 P1\n\n"
    );
    g
}

fn galvo_description_json(job: &LoweredJob, config: &XToolV2CompileConfig) -> String {
    let is_uv = config.model.is_uv();
    let mut params = Vec::new();
    let (mut red, mut blue) = (false, false);

    for (i, s) in job.sections.iter().enumerate() {
        let max = s.max_power();
        if max <= 0.0 {
            continue;
        }
        let power_pct = (max * 100.0 * 10.0).round() / 10.0;
        let repeat = s.settings.repeat.max(1);
        let layer_id = i + 1;
        let priority_id = (i + 1) * 10 + 1;

        if is_uv || s.settings.laser_source == XToolV2LaserSource::Uv {
            params.push(format!(
                "{{\"isFill\":{},\"processingType\":\"VECTOR_ENGRAVING\",\"processIgnore\":false,\"speed\":{},\"power\":{},\"repeat\":{},\"frequency\":{},\"materialType\":\"customize\",\"isCompoundPath\":false,\"mergeIdKey\":null,\"layer_id\":{},\"priority_id\":{}}}",
                s.is_fill,
                num(s.speed_mm_s),
                num(power_pct),
                repeat,
                num(uv_khz(s.settings.frequency_khz)),
                layer_id,
                priority_id
            ));
            continue;
        }

        let src = if s.settings.laser_source == XToolV2LaserSource::Diode {
            blue = true;
            "blue"
        } else {
            red = true;
            "red"
        };
        let pulse = if config.model == crate::XToolV2Model::F1 {
            String::new()
        } else {
            format!(
                "\"pulseWidth\":{},",
                num(mopa_pulse_ns(s.settings.pulse_width_ns))
            )
        };
        params.push(format!(
            "{{\"isFill\":{},\"processingType\":\"VECTOR_ENGRAVING\",\"processIgnore\":false,\"speed\":{},\"processingLightSource\":\"{src}\",\"power\":{},\"repeat\":{},{pulse}\"mopaFrequency\":{},\"materialType\":\"customize\",\"isCompoundPath\":false,\"mergeIdKey\":null,\"layer_id\":{},\"priority_id\":{}}}",
            s.is_fill,
            num(s.speed_mm_s),
            num(power_pct),
            repeat,
            num(mopa_khz(s.settings.frequency_khz)),
            layer_id,
            priority_id
        ));
    }

    let light = if is_uv {
        "uv"
    } else {
        match (red, blue) {
            (true, true) => "mixed",
            (false, true) => "blue",
            _ => "red",
        }
    };
    let time_secs = job.estimate_motion_secs().round() as i64;
    format!(
        "{{\"mode\":\"LASER_PLANE\",\"light\":\"{light}\",\"create_time\":\"\",\"axis\":\"\",\"processingParams\":[{}],\"material\":0,\"time\":\"{time_secs}\"}}",
        params.join(",")
    )
}

fn archive_error(e: impl ToString) -> XToolV2CompileError {
    XToolV2CompileError::ArchiveError(e.to_string())
}

fn header() -> tar::Header {
    let mut header = tar::Header::new_ustar();
    header.set_mode(0o644);
    header.set_uid(0o765);
    header.set_gid(0o24);
    header.set_mtime(0);
    header.set_entry_type(tar::EntryType::Regular);
    header
}

fn append_tar_entry(
    builder: &mut tar::Builder<impl Write>,
    name: &str,
    data: &[u8],
) -> Result<(), XToolV2CompileError> {
    let mut header = header();
    header.set_size(data.len() as u64);
    builder
        .append_data(&mut header, name, data)
        .map_err(archive_error)
}

type EntryChecksums = [[u8; 16]; 4];

fn write_xf(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
    relative: bool,
    output: &mut (impl Write + Seek),
    cancelled: &impl Fn() -> bool,
) -> Result<(String, EntryChecksums), XToolV2CompileError> {
    let outline = job.bounding_outline();
    if outline.is_empty() {
        return Err(XToolV2CompileError::EmptyPlan);
    }
    let border = galvo_frame_gcode(&outline, config);
    let mut builder = tar::Builder::new(output);
    append_tar_entry(&mut builder, "preview.jpg", MINIMAL_PREVIEW_JPG)?;
    append_tar_entry(&mut builder, "border.gcode", border.as_bytes())?;
    let mut motion = header();
    let mut writer = builder
        .append_writer(&mut motion, "motion.bgcode")
        .map_err(archive_error)?;
    let digest = galvo_motion_gcode(job, config, relative, &mut writer, cancelled)?;
    writer.finish().map_err(archive_error)?;
    let description = galvo_description_json(job, config);
    append_tar_entry(&mut builder, "description.json", description.as_bytes())?;
    builder.finish().map_err(archive_error)?;
    let checksums = [
        Md5::digest(MINIMAL_PREVIEW_JPG).into(),
        Md5::digest(border.as_bytes()).into(),
        digest,
        Md5::digest(description.as_bytes()).into(),
    ];
    Ok((border, checksums))
}

pub(crate) fn compile_galvo_xf(
    job: &LoweredJob,
    config: &XToolV2CompileConfig,
    bounds_mm: (f64, f64, f64, f64),
    relative: bool,
) -> Result<XToolV2CompiledJob, XToolV2CompileError> {
    let mut bytes = Cursor::new(Vec::new());
    let (border, _) = write_xf(job, config, relative, &mut bytes, &|| false)?;
    Ok(XToolV2CompiledJob {
        format: XToolV2JobFormat::XfTar,
        filename: config.model.job_filename().to_string(),
        bytes: bytes.into_inner(),
        frame_gcode: border,
        estimated_secs: job.estimate_motion_secs(),
        bounds_mm,
    })
}

// Check the complete staged file before any request can arm the machine.
// Compare every payload with the bytes the encoder wrote.
fn verify_staged(
    file: &mut (impl Read + Seek),
    expected: EntryChecksums,
    cancelled: &impl Fn() -> bool,
) -> io::Result<()> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "Incomplete XF archive");
    let size = file.seek(SeekFrom::End(0))?;
    if size < 1024 || !size.is_multiple_of(512) {
        return Err(bad());
    }
    file.seek(SeekFrom::End(-1024))?;
    let mut end = [0; 1024];
    file.read_exact(&mut end)?;
    if end != [0; 1024] {
        return Err(bad());
    }
    file.rewind()?;
    let mut archive = tar::Archive::new(&mut *file);
    let mut entries = archive.entries()?;
    let mut buf = [0u8; 32768];
    for (name, checksum) in [
        "preview.jpg",
        "border.gcode",
        "motion.bgcode",
        "description.json",
    ]
    .into_iter()
    .zip(expected)
    {
        let mut entry = entries.next().ok_or_else(bad)??;
        if entry.path_bytes().as_ref() != name.as_bytes() || !entry.header().entry_type().is_file()
        {
            return Err(bad());
        }
        let mut digest = Md5::new();
        let mut read = 0;
        loop {
            if cancelled() {
                return Err(io::Error::other("Job cancelled"));
            }
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            read += n as u64;
            digest.update(&buf[..n]);
        }
        if read != entry.size()
            || (read == 0 && name != "border.gcode")
            || <[u8; 16]>::from(digest.finalize()) != checksum
        {
            return Err(bad());
        }
        if name == "description.json"
            && entry.raw_file_position() + read.next_multiple_of(512) + 1024 != size
        {
            return Err(bad());
        }
    }
    file.rewind()
}

/// Prepare an F-series job in an empty, caller-owned scratch stream.
/// Callers must discard the stream on error. Success rewinds it for upload.
pub fn stage_galvo_xf(
    plan: &beambench_planner::ExecutionPlan,
    config: &XToolV2CompileConfig,
    output: &mut (impl Read + Write + Seek),
    cancelled: impl Fn() -> bool,
) -> Result<f64, XToolV2CompileError> {
    if !config.model.is_galvo() || output.seek(SeekFrom::End(0)).map_err(archive_error)? != 0 {
        return Err(archive_error("Expected an empty stream for a galvo job"));
    }
    crate::v2_compiler::validate_common_config(config)?;
    if cancelled() {
        return Err(archive_error("Job cancelled"));
    }
    let job = crate::v2_compiler::lower_cancellable(plan, config, None, &cancelled)?;
    job.bounds_mm.ok_or(XToolV2CompileError::EmptyPlan)?;
    let (_, digest) = write_xf(&job, config, false, output, &cancelled)?;
    output.flush().map_err(archive_error)?;
    let seconds = job.estimate_motion_secs();
    drop(job);
    verify_staged(output, digest, &cancelled).map_err(archive_error)?;
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::{Cursor, Read};

    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::{ExecutionPlan, PlanSegment};
    use chrono::Utc;
    use uuid::Uuid;

    use crate::v2_bgcode::decode_bgcode;
    use crate::v2_compiler::{
        XToolV2CompileConfig, XToolV2CompileError, XToolV2JobFormat, XToolV2LaserSource,
        XToolV2LayerSettings, XToolV2Model, compile_v2_frame, compile_v2_job,
    };

    fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "galvo-test".into(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(200.0, 200.0)),
            total_distance_mm: 20.0,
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
        power: f64,
        feed: f64,
    ) -> PlanSegment {
        PlanSegment::Vector {
            polyline: pts.iter().map(|&(x, y)| Point2D::new(x, y)).collect(),
            closed: false,
            power_percent: power,
            speed_mm_min: feed,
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

    fn unpack_tar(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut archive = tar::Archive::new(Cursor::new(bytes));
        let mut out = BTreeMap::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            out.insert(path, data);
        }
        out
    }

    fn dense_plan() -> ExecutionPlan {
        let pts: Vec<_> = (0..10000)
            .map(|i| {
                (
                    40.0 + f64::from(i % 2000) * 0.03,
                    40.0 + f64::from(i / 2000) * 0.1,
                )
            })
            .collect();
        make_plan(vec![vector_seg("line", "cut", &pts, 50., 3000.)])
    }

    #[test]
    fn staged_multi_block_xf_matches_export_and_rejects_damage() {
        use super::{Digest, Md5, stage_galvo_xf, verify_staged};
        let plan = dense_plan();
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
        let export = compile_v2_job(&plan, &cfg).unwrap();
        let mut stream = Cursor::new(Vec::new());
        let secs = stage_galvo_xf(&plan, &cfg, &mut stream, || false).unwrap();
        assert_eq!(stream.position(), 0);
        assert_eq!(secs, export.estimated_secs);
        assert_eq!(stream.get_ref(), &export.bytes);
        let mut checksums = [[0; 16]; 4];
        let mut starts = [0; 4];
        {
            let mut archive = tar::Archive::new(&mut stream);
            for (i, item) in archive.entries().unwrap().enumerate() {
                let mut entry = item.unwrap();
                starts[i] = entry.raw_file_position() as usize;
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if i == 2 {
                    assert!(bytes.len() > 65536);
                }
                checksums[i] = Md5::digest(bytes).into();
            }
        }
        for start in starts {
            stream.get_mut()[start] ^= 1;
            assert!(verify_staged(&mut stream, checksums, &|| false).is_err());
            stream.get_mut()[start] ^= 1;
        }
        stream.get_mut().pop();
        assert!(verify_staged(&mut stream, checksums, &|| false).is_err());
        assert!(stage_galvo_xf(&plan, &cfg, &mut stream, || false).is_err());
    }

    #[test]
    fn staged_xf_stops_on_cancellation_and_short_writes() {
        let plan = dense_plan();
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F1);
        let polls = std::cell::Cell::new(0);
        let mut stream = Cursor::new(Vec::new());
        let err = super::stage_galvo_xf(&plan, &cfg, &mut stream, || {
            polls.set(polls.get() + 1);
            polls.get() >= 4
        })
        .unwrap_err();
        assert!(err.to_string().contains("cancelled"));
        assert_eq!(stream.position(), 0);

        struct Limited(Cursor<Vec<u8>>);
        impl std::io::Seek for Limited {
            fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
                self.0.seek(pos)
            }
        }
        impl Read for Limited {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(buf)
            }
        }
        impl std::io::Write for Limited {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.0.position() >= 32768 {
                    return Err(std::io::Error::other("storage full"));
                }
                self.0.write(&buf[..buf.len().min(1024)])
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let err =
            super::stage_galvo_xf(&plan, &cfg, &mut Limited(Cursor::new(Vec::new())), || false)
                .unwrap_err();
        assert!(err.to_string().contains("storage full"));
    }

    #[test]
    fn f2_ultra_dual_source_mopa_and_diode_tar_structure() {
        let plan = make_plan(vec![
            vector_seg(
                "mopa",
                "cut-mopa",
                &[(80.0, 94.0), (90.0, 94.0)],
                1.0,
                1200.0,
            ),
            vector_seg(
                "diode",
                "cut-diode",
                &[(100.0, 94.0), (110.0, 94.0)],
                50.0,
                3000.0,
            ),
        ]);
        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
        cfg.layer_settings.insert(
            "cut-mopa".into(),
            XToolV2LayerSettings {
                laser_source: XToolV2LaserSource::Mopa,
                frequency_khz: 65.0,
                pulse_width_ns: 200.0,
                repeat: 3,
                ..XToolV2LayerSettings::default_for_model(XToolV2Model::F2Ultra)
            },
        );
        cfg.layer_settings.insert(
            "cut-diode".into(),
            XToolV2LayerSettings {
                laser_source: XToolV2LaserSource::Diode,
                repeat: 1,
                ..XToolV2LayerSettings::default_for_model(XToolV2Model::F2Ultra)
            },
        );

        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        assert_eq!(compiled.format, XToolV2JobFormat::XfTar);
        assert_eq!(compiled.filename, "tmp.xf");
        assert_eq!(&compiled.bytes[257..262], b"ustar");

        let entries = unpack_tar(&compiled.bytes);
        assert_eq!(
            entries.keys().cloned().collect::<Vec<_>>(),
            vec![
                "border.gcode",
                "description.json",
                "motion.bgcode",
                "preview.jpg"
            ]
        );

        // Verify preview.jpg has valid JPEG SOI + JFIF + EOI markers.
        let jpg = &entries["preview.jpg"];
        assert!(jpg.starts_with(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(jpg.ends_with(&[0xFF, 0xD9]));

        // Verify motion.bgcode decodes cleanly with MOPA (G22+G0H+G0Q) and Diode (G21).
        let motion = decode_bgcode(&entries["motion.bgcode"]);
        assert!(motion.contains("# GS004-4 HEAD"), "{motion}");
        assert!(motion.contains("G22\nG90\nG00H0200\nG00Q65\n"), "{motion}");
        assert!(motion.contains("G21\nG90\n"), "{motion}");
        assert!(motion.contains("G01X90Y94S10F1200"), "{motion}");
        assert!(motion.contains("G01X0110Y94S0500F3000"), "{motion}");

        // Verify description.json reports mixed light, both sources, and repeat count.
        let desc: serde_json::Value = serde_json::from_slice(&entries["description.json"]).unwrap();
        assert_eq!(desc["light"], "mixed");
        assert_eq!(desc["mode"], "LASER_PLANE");
        let params = desc["processingParams"].as_array().unwrap();
        assert_eq!(params.len(), 2);
        assert_eq!(params[0]["processingLightSource"], "red");
        assert_eq!(params[0]["pulseWidth"], 200);
        assert_eq!(params[0]["mopaFrequency"], 65);
        assert_eq!(params[0]["repeat"], 3);
        assert_eq!(params[1]["processingLightSource"], "blue");

        // Verify border.gcode / frame_gcode.
        assert_eq!(
            String::from_utf8(entries["border.gcode"].clone()).unwrap(),
            compiled.frame_gcode
        );
        assert!(compiled.frame_gcode.contains("S64F1440000"));
    }

    #[test]
    fn f2_ultra_uv_uses_gs009_without_pulse_width_or_a_powered_border() {
        let plan = make_plan(vec![vector_seg(
            "uv",
            "cut-uv",
            &[(99.379, 79.577), (106.586, 79.577)],
            17.0,
            6000.0,
        )]);
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2UltraUv);
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        let entries = unpack_tar(&compiled.bytes);

        let motion = decode_bgcode(&entries["motion.bgcode"]);
        assert!(
            motion.contains("# gc={\"size\":{\"w\":200,\"h\":200}}"),
            "{motion}"
        );
        assert!(motion.contains("# GS009-4 HEAD"), "{motion}");
        assert!(!motion.contains("GS004"), "{motion}");
        assert!(motion.contains("G22\nG90\nG00Q40\n"), "{motion}");
        assert!(!motion.contains("G00H"), "{motion}");
        assert!(
            motion.contains("G01X0106.5860Y79.5770S0170F6000"),
            "{motion}"
        );

        let desc: serde_json::Value = serde_json::from_slice(&entries["description.json"]).unwrap();
        assert_eq!(desc["light"], "uv");
        assert_eq!(desc["processingParams"][0]["frequency"], 40);
        assert!(
            desc["processingParams"][0]
                .get("processingLightSource")
                .is_none()
        );

        assert!(entries["border.gcode"].is_empty());
        assert!(compiled.frame_gcode.is_empty());
        let mut saved = cfg;
        saved.frame_power_s = 117;
        assert!(compile_v2_frame(&plan, &saved).is_err());
        assert!(
            compile_v2_job(&plan, &saved)
                .unwrap()
                .frame_gcode
                .is_empty()
        );
    }

    #[test]
    fn f1_and_f1_ultra_compile_valid_xf_archives() {
        for model in [XToolV2Model::F1, XToolV2Model::F1Ultra] {
            let plan = make_plan(vec![vector_seg(
                "l1",
                "c1",
                &[(10.0, 10.0), (50.0, 50.0)],
                40.0,
                6000.0,
            )]);
            let cfg = XToolV2CompileConfig::for_model(model);
            let compiled = compile_v2_job(&plan, &cfg).unwrap();
            assert_eq!(compiled.format, XToolV2JobFormat::XfTar);
            assert_eq!(compiled.filename, "tmp.xf");
            let entries = unpack_tar(&compiled.bytes);
            assert_eq!(entries.len(), 4);
            let motion = decode_bgcode(&entries["motion.bgcode"]);
            assert!(motion.contains("# GS004-4 HEAD"));
        }
    }

    #[test]
    fn galvo_z_stepping_is_refused_by_default_and_validated_when_opted_in() {
        let plan = make_plan(vec![vector_seg(
            "deep",
            "cut-deep",
            &[(20.0, 20.0), (40.0, 20.0)],
            50.0,
            6000.0,
        )]);
        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
        cfg.layer_settings.insert(
            "cut-deep".into(),
            XToolV2LayerSettings {
                z_depth_mm: 0.5,
                ..XToolV2LayerSettings::default_for_model(XToolV2Model::F2Ultra)
            },
        );
        // Refused by default.
        assert!(matches!(
            compile_v2_job(&plan, &cfg),
            Err(XToolV2CompileError::GalvoZSteppingDisabled)
        ));

        // Opting in without focus_v_mm still refuses.
        cfg.allow_experimental_galvo_z = true;
        assert!(matches!(
            compile_v2_job(&plan, &cfg),
            Err(XToolV2CompileError::FocusOutOfRange(_))
        ));

        // Opting in with safe focus_v_mm succeeds and emits G0 Z moves between blocks.
        cfg.focus_v_mm = Some(9.6);
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        let entries = unpack_tar(&compiled.bytes);
        let motion = decode_bgcode(&entries["motion.bgcode"]);
        assert!(motion.contains("G00 Z09.60 F0600"), "{motion}");
        assert!(motion.contains("G00 Z09.10 F0600"), "{motion}");

        // Exceeding max down depth (20 mm) is refused.
        cfg.layer_settings.get_mut("cut-deep").unwrap().z_depth_mm = 25.0;
        cfg.focus_v_mm = Some(40.0);
        assert!(matches!(
            compile_v2_job(&plan, &cfg),
            Err(XToolV2CompileError::FocusOutOfRange(_))
        ));
    }

    #[test]
    fn galvo_path_segment_compiles_cleanly_into_xf_archive() {
        let motion: beambench_planner::wobble::MotionPath =
            serde_json::from_value(serde_json::json!({
                "geometry": {
                    "centre": [
                        { "x": 40.0, "y": 40.0 },
                        { "x": 60.0, "y": 40.0 },
                        { "x": 60.0, "y": 60.0 }
                    ],
                    "length": 40.0,
                    "radius": 0.0,
                    "per_loop": 0,
                    "count": 3,
                    "distance": 40.0,
                    "bounds": {
                        "min": { "x": 40.0, "y": 40.0 },
                        "max": { "x": 60.0, "y": 60.0 }
                    },
                    "ends": [
                        { "x": 40.0, "y": 40.0 },
                        { "x": 60.0, "y": 40.0 },
                        { "x": 60.0, "y": 40.0 },
                        { "x": 60.0, "y": 60.0 }
                    ]
                },
                "flip_y": null,
                "offset": { "x": 0.0, "y": 0.0 }
            }))
            .unwrap();
        let plan = make_plan(vec![PlanSegment::GalvoPath {
            path: motion,
            power_percent: 35.0,
            speed_mm_min: 12_000.0,
            layer_id: "galvo-layer".into(),
            cut_entry_id: "galvo-cut".into(),
            source_object_id: None,
            source_subpath_index: None,
            depth_pass: None,
            wait: Default::default(),
        }]);
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
        let compiled = compile_v2_job(&plan, &cfg).unwrap();
        assert_eq!(compiled.bounds_mm, (40.0, 40.0, 60.0, 60.0));
        let entries = unpack_tar(&compiled.bytes);
        let motion_text = decode_bgcode(&entries["motion.bgcode"]);
        assert!(motion_text.contains("G00X40Y40"), "{motion_text}");
        assert!(
            motion_text.contains("G01X60Y40S0350F012000"),
            "{motion_text}"
        );
        assert!(
            motion_text.contains("G01X60Y60S0350F012000"),
            "{motion_text}"
        );
    }
}
