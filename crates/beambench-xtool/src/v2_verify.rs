//! Verify the contents of freshly packaged XF and X1 jobs. Never extracts files
//! to disk. The expected sections come from the lowering pass before encoding.

use crate::{
    X1Focus, XToolV2CompileConfig, XToolV2CompiledJob, XToolV2JobFormat, decode_bgcode,
    encode_bgcode, v2_compiler::V2Move, v2_x1_zip::x1_backlash,
};
use serde_json::Value;
use std::io::{Cursor, Read};

#[cfg(test)]
mod tests;

/// Compare each section once. Planner-expanded repeats are already distinct
/// sections. A separate XF repeat setting is stored in description.json.
pub fn verify_file(
    job: &XToolV2CompiledJob,
    config: &XToolV2CompileConfig,
    expected: &[Vec<V2Move>],
) -> Result<(), String> {
    if expected.is_empty()
        || job.format != config.model.job_format()
        || job.filename != config.model.job_filename()
    {
        return Err("Unexpected xTool V2 job type or missing motion sections.".into());
    }
    let text = match job.format {
        XToolV2JobFormat::XfTar => read_xf(job, config, expected)?,
        XToolV2JobFormat::X1Zip => read_x1(job)?,
        _ => return Err("Expected an XF or X1 job.".into()),
    };
    verify_motion(&text, config, expected)
}

pub(crate) fn verify_motion(
    text: &str,
    config: &XToolV2CompileConfig,
    expected: &[Vec<V2Move>],
) -> Result<(), String> {
    let (body, tail) = text
        .split_once("# END\n")
        .ok_or("Missing job end marker.")?;
    let mut blocks = body.split("# blockConfig=");
    let header = blocks.next().unwrap_or_default();
    let galvo = config.model.is_galvo();
    let mut state = State::default();
    let start = state.moves(header, config)?;
    if !matches!(start.as_slice(), [m] if home(m)) {
        return Err("Unexpected initial motion.".into());
    }
    if !galvo {
        let v = X1Focus::from_config(config)
            .v()
            .map_err(|e| e.to_string())?;
        if !state.focus.take().is_some_and(|f| near(v, f)) {
            return Err("Unexpected X1 focus position.".into());
        }
    }
    for (i, section) in expected.iter().enumerate() {
        let block = blocks.next().ok_or("Missing xTool motion section.")?;
        let (metadata, code) = block.split_once('\n').ok_or("Missing motion block data.")?;
        let meta: Value = serde_json::from_str(metadata).map_err(|e| e.to_string())?;
        let raster = !meta["isVector"].as_bool().ok_or("Missing block type.")?;
        if !galvo
            && (meta["useOffset"] != false || meta["offset"]["x"] != 0 || meta["offset"]["y"] != 0)
        {
            return Err(format!(
                "Unexpected X1 coordinate offset in section {}.",
                i + 1
            ));
        }
        if (galvo && raster)
            || !meta["powerFactor"]
                .as_f64()
                .is_some_and(|value| near(value, max_power(section)))
        {
            return Err(format!(
                "Unexpected type or power factor in section {}.",
                i + 1
            ));
        }
        let mut moves = state.moves(code, config)?;
        if state.focus.is_some() {
            return Err(format!("Unexpected X1 focus move in section {}.", i + 1));
        }
        // X1 closes consecutive vector blocks as one group and parks at the
        // origin before the next raster group or the end of the job.
        let closing_vector =
            !galvo && !raster && code.lines().any(|line| line.ends_with(" VECTOR TAIL"));
        if closing_vector && !moves.pop().is_some_and(|m| home(&m)) {
            return Err(format!("Missing X1 park after section {}.", i + 1));
        }
        compare(section, &moves, config, raster, &meta)
            .map_err(|e| format!("Section {}: {e}", i + 1))?;
    }
    if blocks.next().is_some() {
        return Err("Unexpected extra xTool motion section.".into());
    }
    let finish = state.moves(tail, config)?;
    if state.power != 0.
        || if galvo {
            !finish.is_empty()
        } else {
            !matches!(finish.as_slice(), [m] if home(m)) || state.focus != Some(0.)
        }
    {
        return Err("Unexpected xTool final position or power.".into());
    }
    Ok(())
}

fn home(m: &V2Move) -> bool {
    m.rapid && m.x == 0. && m.y == 0. && m.power == 0.
}

fn max_power(section: &[V2Move]) -> f64 {
    section
        .iter()
        .filter(|m| !m.rapid)
        .map(|m| m.power)
        .fold(0., f64::max)
}

pub(crate) fn read_xf(
    job: &XToolV2CompiledJob,
    config: &XToolV2CompileConfig,
    expected: &[Vec<V2Move>],
) -> Result<String, String> {
    if !job.bytes.len().is_multiple_of(512) || !job.bytes.ends_with(&[0; 1024]) {
        return Err("Missing XF archive terminator.".into());
    }
    let mut archive = tar::Archive::new(&job.bytes[..]);
    let mut names = std::collections::BTreeSet::new();
    let mut motion = Vec::new();
    let mut description = Vec::new();
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path_bytes().into_owned();
        if !entry.header().entry_type().is_file()
            || !names.insert(path.clone())
            || entry.size() > job.bytes.len() as u64
        {
            return Err("Invalid or duplicate XF member.".into());
        }
        match path.as_slice() {
            b"motion.bgcode" => {
                entry.read_to_end(&mut motion).map_err(|e| e.to_string())?;
            }
            b"description.json" => {
                entry
                    .read_to_end(&mut description)
                    .map_err(|e| e.to_string())?;
            }
            b"preview.jpg" if entry.size() > 0 => {}
            b"border.gcode" => {
                let mut border = Vec::new();
                entry.read_to_end(&mut border).map_err(|e| e.to_string())?;
                if config.model.is_uv() && !border.is_empty() {
                    return Err("A UV job must have an empty border.".into());
                }
                if border != job.frame_gcode.as_bytes() {
                    return Err("XF frame does not match the job.".into());
                }
            }
            _ => return Err("Unexpected XF member.".into()),
        }
    }
    if names.len() != 4 || motion.is_empty() {
        return Err("Incomplete XF archive.".into());
    }
    let meta: Value = serde_json::from_slice(&description).map_err(|e| e.to_string())?;
    let params = meta["processingParams"]
        .as_array()
        .ok_or("Missing XF processing parameters.")?;
    if params.len() != expected.len() {
        return Err("Unexpected XF layer count.".into());
    }
    for (i, (section, param)) in expected.iter().zip(params).enumerate() {
        let repeat = param["repeat"].as_u64().ok_or("Missing XF repeat count.")?;
        if param["layer_id"] != i + 1
            || param["processIgnore"] != false
            || param["power"].as_f64() != Some((max_power(section) * 100. * 10.).round() / 10.)
            || !std::iter::once(&config.default_layer)
                .chain(config.layer_settings.values())
                .any(|s| u64::from(s.repeat.max(1)) == repeat)
        {
            return Err(format!("Incorrect XF parameters for layer {}.", i + 1));
        }
    }
    let text = decode_bgcode(&motion);
    if encode_bgcode(&text) != motion {
        return Err("Invalid XF packed G-code.".into());
    }
    Ok(text)
}

fn read_x1(job: &XToolV2CompiledJob) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(&job.bytes)).map_err(|e| e.to_string())?;
    if zip.len() != 3 {
        return Err("Unexpected X1 ZIP contents.".into());
    }
    let mut member = |name: &str, limit: u64| -> Result<String, String> {
        let mut file = zip.by_name(name).map_err(|e| e.to_string())?;
        let mut text = String::new();
        if file.size() > limit {
            return Err(format!("Unexpected size for {name}."));
        }
        file.by_ref()
            .take(limit + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        if text.len() as u64 != file.size() {
            return Err(format!("Size mismatch for {name}."));
        }
        Ok(text)
    };
    member("galvo_0.gc", 0)?;
    let motor = member("motor_0.gc", 64 * 1024 * 1024)?;
    let task: Value =
        serde_json::from_str(&member("task_multi.json", 65536)?).map_err(|e| e.to_string())?;
    let seg = &task["seg-0"];
    if task["task_total"] != 1
        || task["task_list"] != serde_json::json!(["seg-0"])
        || seg["motor_file_name"] != "motor_0.gc"
        || seg["motor_file_size"] != motor.len()
        || seg["mode"] != "MOTOR"
        || seg["workhead"] != "CO2"
        || seg["cycle_num"] != 1
        || seg["galvo_file_name"] != "galvo_0.gc"
        || seg["galvo_file_size"] != 0
    {
        return Err("X1 task metadata does not match the motor file.".into());
    }
    Ok(motor)
}

// Both encoders round motion words to three decimals.
fn near(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 0.0005000001
}

fn compare(
    section: &[V2Move],
    actual: &[V2Move],
    config: &XToolV2CompileConfig,
    raster: bool,
    meta: &Value,
) -> Result<(), String> {
    let mut backlash = 0.;
    if raster {
        let recorded = meta["backlashValue"]
            .as_f64()
            .ok_or("Missing X1 raster backlash.")?;
        if recorded != 0. {
            let feed = section
                .iter()
                .find(|m| !m.rapid)
                .ok_or("Empty X1 raster.")?
                .feed;
            backlash = x1_backlash((feed / 60.).max(1.));
            if (backlash - recorded).abs() > 0.000551 {
                return Err("Invalid X1 backlash value.".into());
            }
        }
    }
    let mut moves = actual.iter();
    let mut prev = None;
    let mut last_written = None;
    for (i, m) in section.iter().enumerate() {
        let (mut x, mut y) = if config.model.is_galvo() {
            (m.x, m.y)
        } else {
            config.corrected(m.x, m.y)
        };
        let left = prev
            .replace((x, y))
            .is_some_and(|(px, py): (f64, f64)| (py - y).abs() < 1e-6 && x < px - 1e-6);
        if raster && !m.rapid {
            if left {
                x -= backlash;
            }
            // The X1 omits unchanged axis words, and skips a sub-resolution
            // segment entirely when neither axis would produce a word.
            if let Some((cx, cy)) = last_written {
                let same_x = f64::abs(x - cx) < 0.0005;
                let same_y = f64::abs(y - cy) < 0.0005;
                if same_x && same_y {
                    continue;
                }
                last_written = Some((x, y));
                if same_x {
                    x = cx;
                }
                if same_y {
                    y = cy;
                }
            }
        } else {
            last_written = Some((x, y));
        }
        let a = moves
            .next()
            .ok_or_else(|| format!("Missing move {}.", i + 1))?;
        let rapid = m.rapid || (!raster && m.power <= 0.);
        let power = if rapid {
            0.
        } else {
            (m.power * 1000.)
                .round()
                .clamp(if raster { 0. } else { 1. }, 1000.)
        };
        let feed = if !rapid {
            m.feed
        } else if config.model.is_galvo() {
            180000.
        } else {
            30000.
        };
        if a.rapid != rapid
            || !near(a.x, x)
            || !near(a.y, y)
            || a.power != power / 1000.
            || !near(a.feed, feed)
        {
            return Err(format!("Packaged move {} differs from its input.", i + 1));
        }
    }
    if moves.next().is_some() {
        return Err("Unexpected extra motion.".into());
    }
    Ok(())
}

/// Read modal coordinates, power and per-motion feeds. XF decoding can add a
/// leading zero digit to a command or a trailing zero on fractional values.
#[derive(Default)]
struct State {
    position: (f64, f64),
    power: f64,
    rapid_feed: f64,
    mark_feed: f64,
    focus: Option<f64>,
}

impl State {
    fn moves(&mut self, text: &str, config: &XToolV2CompileConfig) -> Result<Vec<V2Move>, String> {
        let mut moves = Vec::new();
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') || line.starts_with('M') {
                continue;
            }
            let command = line
                .strip_prefix('G')
                .ok_or("Invalid xTool motion command.")?;
            let (opcode, mut rest) = command.split_at(
                command
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(command.len()),
            );
            let rapid = match opcode.parse::<u32>().map_err(|e| e.to_string())? {
                0 => true,
                1 => false,
                4 | 90 => continue,
                20 if !config.model.is_galvo() => continue,
                21 | 22 | 198 if config.model.is_galvo() => continue,
                _ => return Err(format!("Unexpected xTool motion command G{opcode}.")),
            };
            let mut xy = false;
            let mut seen = 0u32;
            while !rest.trim_start().is_empty() {
                rest = rest.trim_start();
                let letter = rest.as_bytes()[0];
                if !letter.is_ascii_uppercase() || seen & (1 << (letter - b'A')) != 0 {
                    return Err("Invalid or duplicate motion word.".into());
                }
                seen |= 1 << (letter - b'A');
                rest = &rest[1..];
                let n = rest
                    .find(|c: char| !matches!(c, '0'..='9' | '-' | '.'))
                    .unwrap_or(rest.len());
                let value = rest[..n].parse::<f64>().map_err(|e| e.to_string())?;
                rest = &rest[n..];
                match letter {
                    b'X' => {
                        self.position.0 = value;
                        xy = true;
                    }
                    b'Y' => {
                        self.position.1 = value;
                        xy = true;
                    }
                    b'S' if (0.0..=1000.).contains(&value) && (!rapid || value == 0.) => {
                        self.power = value
                    }
                    b'F' if rapid => self.rapid_feed = value,
                    b'F' => self.mark_feed = value,
                    b'V' if rapid && !config.model.is_galvo() && self.focus.is_none() => {
                        self.focus = Some(value)
                    }
                    b'U' if rapid && value == 0. && !config.model.is_galvo() => {}
                    b'H' | b'Q' if rapid && config.model.is_galvo() => {}
                    b'Z' if rapid
                        && config.model.is_galvo()
                        && config.allow_experimental_galvo_z => {}
                    _ => return Err("Unsupported xTool motion word.".into()),
                }
            }
            if !xy && seen & (1 << (b'S' - b'A')) != 0 && self.power > 0. {
                return Err("Unexpected power command without XY motion.".into());
            }
            if xy {
                moves.push(V2Move {
                    x: self.position.0,
                    y: self.position.1,
                    power: if rapid { 0. } else { self.power / 1000. },
                    feed: if rapid {
                        self.rapid_feed
                    } else {
                        self.mark_feed
                    },
                    rapid,
                });
            }
        }
        Ok(moves)
    }
}
