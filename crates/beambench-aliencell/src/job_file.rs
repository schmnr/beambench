//! Aliencell `.al` job archive builder.
//!
//! Provenance: adapted from MIT-licensed PiLight (`crates/core/src/aliencell.rs`, commit
//! `1aed62f`), which recorded the files Aliencell's own software writes. A job is an `.al`
//! file: a ZIP of `al_info.json` (where the work is and its size), `work.gcode` (the job's
//! moves, relative to its start corner), `border.gcode` (its frame) and three pictures. The
//! laser moves to the start corner itself after `ExecFile`.
//!
//! Beam Bench builds the move list from its own generated absolute G-code (see
//! [`instructions_from_absolute_gcode`]) so rasters, overscan and power scaling stay
//! identical to the G-code generator. Anything that cannot be expressed in the recorded
//! `.al` format (arcs, Z moves, inches, homing, custom commands) is refused rather than
//! guessed.
//!
//! Coordinates are machine millimetres with a rear-left origin and Y growing toward the
//! front, as the laser homes.

use std::io::{Cursor, Write};

use image::{Rgba, RgbaImage};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::protocol::border_gcode;

/// Setup Aliencell's software writes before the moves (only `M4` / `S` are understood for sure).
const WORK_START: &[&str] = &[
    "G00 G17 G40 G21 G54 G90",
    "G91",
    "M888S1",
    "M4L15",
    "M106S500",
    "M108S300",
    "M8S130",
    "G4P800",
    "M4S0",
];
/// ...and after them: beam off, back to absolute, air and fans off after 30 s, park and home.
const WORK_END: &[&str] = &[
    "M4S0",
    "M888S0",
    "G90",
    "M5",
    "M400",
    "DISABLE_LID_DETECTION",
    "M9",
    "M107T30",
    "M109T30",
    "G0Z0",
    "G0X0Y0",
    "G28",
    "M2",
];
/// Frame trace speed in mm/min, as Aliencell's software uses.
pub const FRAME_FEED_MM_PER_MIN: f64 = 9000.0;
/// Aliencell's software draws its pictures at this many pixels per mm (1729 px for the 610 mm bed).
const PX_PER_MM: f64 = 1729.0 / 610.0;
/// Machine model written into `al_info.json`. Only `X1` has been recorded from the vendor
/// software; the X1 Lite and E1 share its protocol.
const AL_MACHINE_MODEL: &str = "X1";
/// Feed assumed for rapid moves when estimating duration, mm/min.
const DEFAULT_RAPID_FEED_MM_PER_MIN: f64 = 6000.0;
/// Tolerance for work slightly outside the bed edge, mm.
const BED_TOLERANCE_MM: f64 = 0.5;

/// Where a job (or frame) sits on the bed, machine mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlBounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl AlBounds {
    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    fn of(points: impl Iterator<Item = (f64, f64)>) -> Option<Self> {
        let mut bounds: Option<Self> = None;
        for (x, y) in points {
            bounds = Some(match bounds {
                None => Self {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                },
                Some(b) => Self {
                    x0: b.x0.min(x),
                    y0: b.y0.min(y),
                    x1: b.x1.max(x),
                    y1: b.y1.max(y),
                },
            });
        }
        bounds
    }
}

/// One straight move to an absolute machine position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlMove {
    pub x: f64,
    pub y: f64,
    /// Beam power as a fraction of maximum (`0.0..=1.0`). Always `0.0` for rapids.
    pub power: f64,
    /// Feed in mm/min (`0.0` when the move did not carry one, e.g. rapids).
    pub feed: f64,
    pub rapid: bool,
}

/// A step of an Aliencell job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlInstruction {
    Move(AlMove),
    /// Hold still, beam off, for this many milliseconds.
    Dwell {
        millis: u64,
    },
}

/// Metadata written into `al_info.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct AlJobMeta {
    /// Laser module model as reported by `GetAllInfo` (e.g. `X1-PW20-01`).
    pub laser_model: String,
    /// Laser module optical power in watts (`0.0` if unknown).
    pub laser_watts: f64,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    /// Local date, `YYYY-MM-DD`.
    pub date: String,
    /// Local time, `HH:MM:SS`.
    pub time: String,
    pub software_version: String,
}

impl AlJobMeta {
    /// Reads the laser module's power from a model string such as `X1-PW20-01` (20 W).
    pub fn watts_from_laser_model(laser_model: &str) -> f64 {
        let upper = laser_model.to_ascii_uppercase();
        let Some(start) = upper.find("PW") else {
            return 0.0;
        };
        let digits: String = upper[start + 2..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse::<f64>().unwrap_or(0.0)
    }
}

/// Formats a number with at most three decimals and no trailing zeros.
fn num(value: f64) -> String {
    let mut text = format!("{value:.3}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        text = "0".into();
    }
    text
}

/// Rounded to the 0.001 mm the file is written in, so steps add up to exactly where the head should be.
fn milli(value: f64) -> i64 {
    (value * 1000.0).round() as i64
}

fn mm(value: i64) -> String {
    num(value as f64 / 1000.0)
}

fn moves(instructions: &[AlInstruction]) -> impl Iterator<Item = &AlMove> {
    instructions
        .iter()
        .filter_map(|instruction| match instruction {
            AlInstruction::Move(mv) => Some(mv),
            AlInstruction::Dwell { .. } => None,
        })
}

/// The box a job's moves stay in.
pub fn job_bounds(instructions: &[AlInstruction]) -> Option<AlBounds> {
    AlBounds::of(moves(instructions).map(|mv| (mv.x, mv.y)))
}

/// Splits one G-code line into upper-case `(letter, value)` words, skipping comments.
fn gcode_words(line: &str) -> Result<Vec<(char, f64)>, String> {
    let mut cleaned = String::with_capacity(line.len());
    let mut in_paren = false;
    for ch in line.chars() {
        match ch {
            ';' if !in_paren => break,
            '(' => in_paren = true,
            ')' => in_paren = false,
            _ if !in_paren => cleaned.push(ch),
            _ => {}
        }
    }
    let mut words = Vec::new();
    let mut chars = cleaned.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_whitespace() {
            continue;
        }
        if !ch.is_ascii_alphabetic() {
            return Err(format!(
                "unexpected character '{ch}' in G-code line '{line}'"
            ));
        }
        let letter = ch.to_ascii_uppercase();
        let mut value = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_ascii_digit() || matches!(next, '.' | '-' | '+') {
                value.push(next);
                chars.next();
            } else if next.is_whitespace() && value.is_empty() {
                chars.next();
            } else {
                break;
            }
        }
        let parsed = value
            .parse::<f64>()
            .map_err(|_| format!("G-code word '{letter}{value}' in line '{line}' has no number"))?;
        if !parsed.is_finite() {
            return Err(format!("G-code line '{line}' has a non-finite value"));
        }
        words.push((letter, parsed));
    }
    Ok(words)
}

/// Converts Beam Bench's generated absolute-millimetre G-code into Aliencell job steps.
///
/// `s_value_max` is the S value that means 100 % power in the input. Air-assist and
/// program-end commands are dropped (the `.al` start and end blocks handle air and
/// parking). Arcs, Z moves, inches, homing, offsets and unknown commands are refused so
/// a job is never silently changed.
pub fn instructions_from_absolute_gcode<S: AsRef<str>>(
    lines: &[S],
    s_value_max: u32,
) -> Result<Vec<AlInstruction>, String> {
    if s_value_max == 0 {
        return Err("S value maximum must be greater than zero".to_string());
    }
    let s_max = f64::from(s_value_max);
    let mut out = Vec::new();
    let mut absolute = true;
    let mut motion: Option<u8> = None;
    let mut position: Option<(f64, f64)> = None;
    let mut s_value = 0.0_f64;
    let mut feed = 0.0_f64;
    let mut laser_on = false;

    for raw in lines {
        let line = raw.as_ref();
        let words = gcode_words(line)?;
        if words.is_empty() {
            continue;
        }
        let mut dwell = false;
        let mut dwell_p: Option<f64> = None;
        let mut x: Option<f64> = None;
        let mut y: Option<f64> = None;
        for &(letter, value) in &words {
            match letter {
                'G' => {
                    let code = (value * 10.0).round() as i64;
                    match code {
                        0 => motion = Some(0),
                        10 => motion = Some(1),
                        40 => dwell = true,
                        170 | 210 | 400 | 540 => {}
                        900 => absolute = true,
                        910 => absolute = false,
                        20 | 30 => {
                            return Err(format!(
                                "Aliencell jobs cannot contain arc moves ('{line}')"
                            ));
                        }
                        200 => {
                            return Err(format!("Aliencell jobs must use millimetres ('{line}')"));
                        }
                        _ => {
                            return Err(format!(
                                "Aliencell jobs cannot contain the G-code command '{line}'"
                            ));
                        }
                    }
                }
                'M' => match value.round() as i64 {
                    3 | 4 => laser_on = true,
                    5 => laser_on = false,
                    2 | 7 | 8 | 9 | 30 => {}
                    _ => {
                        return Err(format!(
                            "Aliencell jobs cannot contain the command '{line}'"
                        ));
                    }
                },
                'X' => x = Some(value),
                'Y' => y = Some(value),
                'S' => s_value = value.max(0.0),
                'F' => feed = value.max(0.0),
                'P' => dwell_p = Some(value),
                'Z' => {
                    return Err(format!(
                        "Aliencell Wi-Fi jobs cannot move the Z axis ('{line}')"
                    ));
                }
                other => {
                    return Err(format!(
                        "Aliencell jobs cannot contain the G-code word '{other}' ('{line}')"
                    ));
                }
            }
        }
        if dwell {
            // Generated G-code dwells in seconds (GRBL); the `.al` start block's `G4P800`
            // shows the Aliencell firmware takes milliseconds.
            let seconds = dwell_p.unwrap_or(0.0).max(0.0);
            out.push(AlInstruction::Dwell {
                millis: (seconds * 1000.0).round() as u64,
            });
        }
        if x.is_none() && y.is_none() {
            continue;
        }
        let Some(mode) = motion else {
            return Err(format!(
                "G-code line '{line}' has coordinates but no G0/G1 motion mode"
            ));
        };
        let (cx, cy) = match position {
            Some(pos) => pos,
            None if absolute && x.is_some() && y.is_some() => (0.0, 0.0),
            None => {
                return Err(format!(
                    "G-code line '{line}' moves before the head position is known"
                ));
            }
        };
        let (nx, ny) = if absolute {
            (x.unwrap_or(cx), y.unwrap_or(cy))
        } else {
            (cx + x.unwrap_or(0.0), cy + y.unwrap_or(0.0))
        };
        position = Some((nx, ny));
        let rapid = mode == 0;
        let power = if !rapid && laser_on {
            (s_value / s_max).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(AlInstruction::Move(AlMove {
            x: nx,
            y: ny,
            power,
            feed: if rapid { 0.0 } else { feed },
            rapid,
        }));
    }
    Ok(out)
}

/// `work.gcode`: the job's moves relative to `bounds`' corner (where the laser puts the head
/// first), power in tenths of a percent in `S` (S273 is 27.3 %), feed in mm/min, written only
/// when they change.
pub fn work_gcode(instructions: &[AlInstruction], bounds: &AlBounds) -> String {
    let mut out: Vec<String> = WORK_START.iter().map(|line| (*line).to_string()).collect();
    let (mut px, mut py) = (milli(bounds.x0), milli(bounds.y0));
    let (mut feed, mut power) = (-1.0_f64, -1.0_f64);
    for instruction in instructions {
        let mv = match instruction {
            AlInstruction::Move(mv) => mv,
            AlInstruction::Dwell { millis } => {
                if *millis > 0 {
                    if power > 0.0 {
                        out.push("M4S0".into());
                        power = 0.0;
                    }
                    out.push(format!("G4P{millis}"));
                }
                continue;
            }
        };
        let (nx, ny) = (milli(mv.x), milli(mv.y));
        let (dx, dy) = (nx - px, ny - py);
        if dx == 0 && dy == 0 {
            continue;
        }
        let mut line = String::from(if mv.rapid { "G0" } else { "G1" });
        if dx != 0 {
            line.push_str(&format!("X{}", mm(dx)));
        }
        if dy != 0 {
            line.push_str(&format!("Y{}", mm(dy)));
        }
        if !mv.rapid {
            let s_val = (mv.power.clamp(0.0, 1.0) * 1000.0).round();
            if s_val != power {
                line.push_str(&format!("S{}", s_val as i64));
                power = s_val;
            }
            if mv.feed != feed && mv.feed > 0.0 {
                line.push_str(&format!("F{}", num(mv.feed)));
                feed = mv.feed;
            }
        }
        out.push(line);
        (px, py) = (nx, ny);
    }
    out.extend(WORK_END.iter().map(|line| (*line).to_string()));
    out.join("\n") + "\n"
}

/// How long the moves take at their feeds, milliseconds (no acceleration).
fn duration_ms(instructions: &[AlInstruction], bounds: &AlBounds) -> u64 {
    let (mut x, mut y) = (bounds.x0, bounds.y0);
    let mut seconds = 0.0;
    for instruction in instructions {
        match instruction {
            AlInstruction::Move(mv) => {
                let feed = if mv.feed > 0.0 {
                    mv.feed
                } else {
                    DEFAULT_RAPID_FEED_MM_PER_MIN
                };
                seconds += (mv.x - x).hypot(mv.y - y) / feed * 60.0;
                (x, y) = (mv.x, mv.y);
            }
            AlInstruction::Dwell { millis } => seconds += *millis as f64 / 1000.0,
        }
    }
    (seconds * 1000.0).round() as u64
}

/// `al_info.json`: the fields Aliencell's software writes, filled in for this job.
pub fn al_info(instructions: &[AlInstruction], meta: &AlJobMeta, bounds: &AlBounds) -> String {
    let (mut pmin, mut pmax, mut smin, mut smax) = (f64::MAX, 0.0_f64, f64::MAX, 0.0_f64);
    for mv in moves(instructions).filter(|mv| !mv.rapid && mv.power > 0.0) {
        let p = (mv.power * 1000.0).round();
        pmin = pmin.min(p);
        pmax = pmax.max(p);
        smin = smin.min(mv.feed / 60.0);
        smax = smax.max(mv.feed / 60.0);
    }
    if pmax == 0.0 {
        (pmin, smin) = (0.0, 0.0);
    }
    let info = serde_json::json!({
        "header": {
            "date": meta.date, "format": "tar", "software_product": "Beam Bench",
            "software_version": meta.software_version, "time": meta.time, "version": 3,
        },
        "laser": { "model": meta.laser_model, "power": meta.laser_watts },
        "machine": { "height": meta.bed_height_mm, "model": AL_MACHINE_MODEL, "width": meta.bed_width_mm },
        "material": { "angle": 0, "category": "", "diameter": 0, "name": "Unknown Material", "thickness": 0 },
        "work": {
            "cross_laser_offset_with_start_x": 0, "cross_laser_offset_with_start_y": 0,
            "duration_time": duration_ms(instructions, bounds),
            "has_cutting": false, "has_engraving": true,
            "height": bounds.height(), "width": bounds.width(),
            "left_overscan_distance": 0, "right_overscan_distance": 0,
            "legal_start_x": 0, "legal_start_y": 0,
            "legal_end_x": (meta.bed_width_mm - bounds.width()).max(0.0),
            "legal_end_y": (meta.bed_height_mm - bounds.height()).max(0.0),
            "location_x": bounds.x1, "location_y": bounds.y1,
            "max_cutting_power": 0, "max_cutting_speed": 0, "min_cutting_power": 0, "min_cutting_speed": 0,
            "max_engraving_power": pmax, "min_engraving_power": pmin,
            "max_engraving_speed": smax, "min_engraving_speed": smin,
            "mode": 1, "origin_type": 1, "start_a": 0,
            "start_x": bounds.x0, "start_y": bounds.y0,
        },
    });
    serde_json::to_string_pretty(&info).unwrap_or_default()
}

/// The job's burned lines drawn in black on a transparent `width` x `height` picture, machine
/// point (x, y) at `((x - ox) * k, (y - oy) * k)`.
fn draw(
    instructions: &[AlInstruction],
    width: u32,
    height: u32,
    ox: f64,
    oy: f64,
    k: f64,
) -> Result<Vec<u8>, String> {
    let mut img = RgbaImage::new(width.max(1), height.max(1));
    let ink = Rgba([0, 0, 0, 255]);
    let mut prev: Option<(f64, f64)> = None;
    for mv in moves(instructions) {
        let p = ((mv.x - ox) * k, (mv.y - oy) * k);
        if let (Some(a), false, true) = (prev, mv.rapid, mv.power > 0.0) {
            let steps = ((p.0 - a.0).abs().max((p.1 - a.1).abs()).ceil() as usize).max(1);
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let (px, py) = (a.0 + (p.0 - a.0) * t, a.1 + (p.1 - a.1) * t);
                if px >= 0.0 && py >= 0.0 && (px as u32) < img.width() && (py as u32) < img.height()
                {
                    img.put_pixel(px as u32, py as u32, ink);
                }
            }
        }
        prev = Some(p);
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| format!("could not draw the Aliencell job preview: {e}"))?;
    Ok(out)
}

fn zip_members(members: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in members {
            zip.start_file(*name, options)
                .map_err(|e| format!("could not write {name} into the Aliencell job: {e}"))?;
            zip.write_all(data)
                .map_err(|e| format!("could not write {name} into the Aliencell job: {e}"))?;
        }
        zip.finish()
            .map_err(|e| format!("could not finish the Aliencell job file: {e}"))?;
    }
    Ok(cursor.into_inner())
}

/// Builds the `.al` job file the laser runs after `/ALFile/upload` + `ExecFile`.
pub fn build_al(instructions: &[AlInstruction], meta: &AlJobMeta) -> Result<Vec<u8>, String> {
    let bounds = job_bounds(instructions).ok_or("The Aliencell job has nothing to burn.")?;
    if !(bounds.x0.is_finite()
        && bounds.y0.is_finite()
        && bounds.x1.is_finite()
        && bounds.y1.is_finite())
    {
        return Err("The Aliencell job bounds are not finite.".to_string());
    }
    if bounds.x0 < -BED_TOLERANCE_MM
        || bounds.y0 < -BED_TOLERANCE_MM
        || bounds.x1 > meta.bed_width_mm + BED_TOLERANCE_MM
        || bounds.y1 > meta.bed_height_mm + BED_TOLERANCE_MM
    {
        return Err(format!(
            "The Aliencell job ({}–{} × {}–{} mm) runs off the {} × {} mm work area. Move it in or reduce overscan.",
            num(bounds.x0),
            num(bounds.x1),
            num(bounds.y0),
            num(bounds.y1),
            num(meta.bed_width_mm),
            num(meta.bed_height_mm)
        ));
    }
    let k = PX_PER_MM;
    let platform = draw(
        instructions,
        (meta.bed_width_mm * k).round() as u32,
        (meta.bed_height_mm * k).round() as u32,
        0.0,
        0.0,
        k,
    )?;
    let border = draw(
        instructions,
        (bounds.width() * k).ceil() as u32 + 1,
        (bounds.height() * k).ceil() as u32 + 1,
        bounds.x0,
        bounds.y0,
        k,
    )?;
    let fit = (333.0 / bounds.width().max(0.1)).min(222.0 / bounds.height().max(0.1));
    let (ox, oy) = (
        bounds.x0 - (333.0 / fit - bounds.width()) / 2.0,
        bounds.y0 - (222.0 / fit - bounds.height()) / 2.0,
    );
    let preview = draw(instructions, 333, 222, ox, oy, fit)?;
    let info = al_info(instructions, meta, &bounds);
    let work = work_gcode(instructions, &bounds);
    let frame = border_gcode(bounds.width(), bounds.height(), FRAME_FEED_MM_PER_MIN);
    zip_members(&[
        ("al_info.json", info.as_bytes()),
        ("platform.png", &platform),
        ("border.png", &border),
        ("preview_333x222.png", &preview),
        ("work.gcode", work.as_bytes()),
        ("border.gcode", frame.as_bytes()),
    ])
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn meta() -> AlJobMeta {
        AlJobMeta {
            laser_model: "X1-PW20-01".into(),
            laser_watts: 20.0,
            bed_width_mm: 610.0,
            bed_height_mm: 465.0,
            date: "2026-12-08".into(),
            time: "09:52:28".into(),
            software_version: "test".into(),
        }
    }

    /// The vendor software's square (recorded by PiLight): 47.033 x 36.771 mm at
    /// (251.981, 239.341), 27.3 %, 400 mm/s.
    fn square() -> Vec<AlInstruction> {
        let (x, y, w, h) = (251.981293, 239.34111, 47.032715, 36.771011);
        let mv = |x, y, rapid: bool| {
            AlInstruction::Move(AlMove {
                x,
                y,
                power: if rapid { 0.0 } else { 0.273 },
                feed: if rapid { 0.0 } else { 24000.0 },
                rapid,
            })
        };
        vec![
            mv(x, y, true),
            mv(x + w, y, false),
            mv(x + w, y + h, false),
            mv(x, y + h, false),
            mv(x, y, false),
        ]
    }

    #[test]
    fn writes_the_square_as_the_vendor_software_did() {
        let job = square();
        let b = job_bounds(&job).unwrap();
        assert!((b.x0 - 251.981293).abs() < 1e-9 && (b.y1 - 276.112121).abs() < 1e-5);
        let g = work_gcode(&job, &b);
        let recorded = "G00 G17 G40 G21 G54 G90\nG91\nM888S1\nM4L15\nM106S500\nM108S300\nM8S130\nG4P800\nM4S0\n\
            G1X47.033S273F24000\nY36.771\nX-47.033\nY-36.771\n\
            M4S0\nM888S0\nG90\nM5\nM400\nDISABLE_LID_DETECTION\nM9\nM107T30\nM109T30\nG0Z0\nG0X0Y0\nG28\nM2\n";
        let ours = g
            .replace("G1Y36.771", "Y36.771")
            .replace("G1X-47.033", "X-47.033")
            .replace("G1Y-36.771", "Y-36.771");
        assert_eq!(ours, recorded);
        let recorded_border = "G00 G17 G40 G21 G54 G90\nG91\nG1X47.033F9000\nG1Y36.771F9000\nG1X-47.033F9000\nG1Y-36.771F9000\nG90\nM2\n";
        assert_eq!(
            border_gcode(b.width(), b.height(), FRAME_FEED_MM_PER_MIN),
            recorded_border
        );
    }

    #[test]
    fn relative_steps_add_up_to_where_the_head_should_be() {
        let mut job = vec![AlInstruction::Move(AlMove {
            x: 10.0,
            y: 10.0,
            power: 0.0,
            feed: 0.0,
            rapid: true,
        })];
        for i in 1..=1000 {
            job.push(AlInstruction::Move(AlMove {
                x: 10.0 + f64::from(i) * 0.1234567,
                y: 10.0 + f64::from(i % 7) * 0.3333333,
                power: 0.5,
                feed: 3000.0,
                rapid: false,
            }));
        }
        let AlInstruction::Move(last) = *job.last().unwrap() else {
            unreachable!()
        };
        let b = job_bounds(&job).unwrap();
        let g = work_gcode(&job, &b);
        let (mut x, mut y) = (b.x0, b.y0);
        for line in g.lines().filter(|l| {
            l.starts_with("G0X")
                || l.starts_with("G0Y")
                || l.starts_with("G1X")
                || l.starts_with("G1Y")
        }) {
            let val = |c: char| -> f64 {
                line.find(c)
                    .map(|i| {
                        line[i + 1..]
                            .split(|ch: char| ch.is_ascii_alphabetic())
                            .next()
                            .unwrap()
                            .parse()
                            .unwrap()
                    })
                    .unwrap_or(0.0)
            };
            x += val('X');
            y += val('Y');
        }
        assert!(
            (x - last.x).abs() < 0.0006 && (y - last.y).abs() < 0.0006,
            "{x} {y} vs {} {}",
            last.x,
            last.y
        );
    }

    #[test]
    fn the_job_file_holds_what_the_laser_reads() {
        let job = square();
        let zip = build_al(&job, &meta()).unwrap();
        assert_eq!(&zip[..4], b"PK\x03\x04");
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        for name in [
            "al_info.json",
            "platform.png",
            "border.png",
            "preview_333x222.png",
            "work.gcode",
            "border.gcode",
        ] {
            assert!(archive.by_name(name).is_ok(), "{name}");
        }
        let mut info_text = String::new();
        archive
            .by_name("al_info.json")
            .unwrap()
            .read_to_string(&mut info_text)
            .unwrap();
        let info: serde_json::Value = serde_json::from_str(&info_text).unwrap();
        assert_eq!(info["work"]["max_engraving_power"], 273.0);
        assert_eq!(info["work"]["max_engraving_speed"], 400.0);
        assert_eq!(info["header"]["software_product"], "Beam Bench");
        assert!((info["work"]["legal_end_x"].as_f64().unwrap() - 562.967285).abs() < 1e-5);
        assert!((info["work"]["location_y"].as_f64().unwrap() - 276.112121).abs() < 1e-5);
    }

    #[test]
    fn refuses_a_job_off_the_bed() {
        let mut job = square();
        job[2] = AlInstruction::Move(AlMove {
            x: 700.0,
            y: 260.0,
            power: 0.273,
            feed: 24000.0,
            rapid: false,
        });
        assert!(
            build_al(&job, &meta())
                .unwrap_err()
                .contains("runs off the 610 × 465 mm work area")
        );
    }

    #[test]
    fn refuses_an_empty_job() {
        assert!(build_al(&[], &meta()).is_err());
    }

    #[test]
    fn converts_generated_absolute_gcode() {
        let lines = [
            "G90",
            "G21",
            "M5",
            "G0 X10.000 Y20.000",
            "M4 S0",
            "F1200",
            "G1 X30.000 Y20.000 S500",
            "G1 Y40 ; comment",
            "M5",
            "G1 X10 Y40 F600 S0",
            "M7",
            "G4 P0.300",
            "M9",
            "M5",
        ];
        let out = instructions_from_absolute_gcode(&lines, 1000).unwrap();
        assert_eq!(
            out,
            vec![
                AlInstruction::Move(AlMove {
                    x: 10.0,
                    y: 20.0,
                    power: 0.0,
                    feed: 0.0,
                    rapid: true
                }),
                AlInstruction::Move(AlMove {
                    x: 30.0,
                    y: 20.0,
                    power: 0.5,
                    feed: 1200.0,
                    rapid: false
                }),
                AlInstruction::Move(AlMove {
                    x: 30.0,
                    y: 40.0,
                    power: 0.5,
                    feed: 1200.0,
                    rapid: false
                }),
                AlInstruction::Move(AlMove {
                    x: 10.0,
                    y: 40.0,
                    power: 0.0,
                    feed: 600.0,
                    rapid: false
                }),
                AlInstruction::Dwell { millis: 300 },
            ]
        );
        let b = job_bounds(&out).unwrap();
        assert_eq!(
            b,
            AlBounds {
                x0: 10.0,
                y0: 20.0,
                x1: 30.0,
                y1: 40.0
            }
        );
        let g = work_gcode(&out, &b);
        assert!(
            g.contains("\nG1X20S500F1200\nG1Y20\nG1X-20S0F600\nG4P300\n"),
            "{g}"
        );
    }

    #[test]
    fn work_dwell_explicitly_disables_and_restores_modal_power() {
        let mut job = square();
        job.insert(2, AlInstruction::Dwell { millis: 271 });
        let lines = work_gcode(&job, &job_bounds(&job).unwrap());
        let (_, following) = lines.split_once("\nM4S0\nG4P271\n").unwrap();
        assert!(following.lines().next().unwrap().contains("S273"));
    }

    #[test]
    fn scales_s_values_to_tenths_of_a_percent() {
        let lines = ["G0 X0 Y0", "M3 S0", "G1 X5 Y0 S255 F1000"];
        let out = instructions_from_absolute_gcode(&lines, 255).unwrap();
        let AlInstruction::Move(mv) = out[1] else {
            panic!("expected move")
        };
        assert!((mv.power - 1.0).abs() < 1e-9);
    }

    #[test]
    fn refuses_what_the_al_format_cannot_express() {
        for line in [
            "G2 X1 Y1 I1 J0",
            "G1 Z5",
            "G20",
            "G28",
            "G92 X0 Y0",
            "M106 S255",
            "$H",
        ] {
            assert!(
                instructions_from_absolute_gcode(&["G0 X0 Y0", line], 1000).is_err(),
                "{line} should be refused"
            );
        }
    }

    #[test]
    fn reads_watts_from_the_laser_model() {
        assert_eq!(AlJobMeta::watts_from_laser_model("X1-PW20-01"), 20.0);
        assert_eq!(AlJobMeta::watts_from_laser_model("x1-pw40"), 40.0);
        assert_eq!(AlJobMeta::watts_from_laser_model("unknown"), 0.0);
    }
}
