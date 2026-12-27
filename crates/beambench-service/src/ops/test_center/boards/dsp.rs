use super::*;
use crate::ops::offline_exporters::{
    OfflineExportMetadata, OfflineMachineFileFormat, compile_offline_machine_file_with_metadata,
};
use beambench_ruida::{RuidaCodec, decode_i32, decode_power_percent, decode_u35};

/// RD, OUT and UD5 all separate opcodes from 7-bit data with the high bit.
/// Only bytes produced by our compilers enter this decoder.
fn commands(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let data = rest.get(1..)?;
        let n = data
            .iter()
            .position(|&byte| byte >= 0x80)
            .map_or(rest.len(), |i| i + 1);
        let (cmd, tail) = rest.split_at(n);
        rest = tail;
        Some(cmd)
    })
}

pub(super) fn ruida(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
    virtual_head: Option<(f64, f64)>,
) -> Result<Trace, String> {
    let mut program = crate::ruida_runtime::focus::compile(plan, project, profile)?;
    if program.lift.is_some() {
        return super::ruida_focus::run(profile, program);
    }
    let (_, job) = program.stages.pop_front().ok_or("Empty Ruida job.")?;
    let bytes = RuidaCodec::new(profile.effective_ruida_magic_key()).unswizzle(&job.rd_file_bytes);
    if bytes != job.clear_bytes {
        return Err("Ruida RD file did not round-trip through the codec.".into());
    }
    let mut trace = Trace::new("Ruida RD file replay");
    trace.warnings.push("Uses RD reference coordinates, maximum channel-one power and nominal cut speed. Travel speed, corner modulation and the machine origin depend on the controller.".into());
    let mut head = Head::default();
    let rotary = if profile.rotary_enabled {
        if !bytes.starts_with(&[0xd8, 0x12]) {
            return Err("Ruida rotary RD must use Current Position.".into());
        }
        let anchor = virtual_head.ok_or("Missing Ruida rotary Current Position.")?;
        let rotary = ruida_rotary::prepare(profile, anchor, &job, &mut trace)?;
        (head.x, head.y) = rotary.anchor;
        head.emit(&mut trace, 0., 0., "RD D8 12 Current Position")?;
        Some(rotary)
    } else {
        None
    };
    replay_rd(&bytes, &mut head, &mut trace, rotary.as_ref())?;
    Ok(trace)
}

pub(super) fn replay_rd(
    bytes: &[u8],
    head: &mut Head,
    trace: &mut Trace,
    rotary: Option<&ruida_rotary::Rotary>,
) -> Result<(), String> {
    let (mut feed, mut power, mut delay) = (0., 0., 0.);
    for command in commands(bytes) {
        match command {
            [0xc9, 2, data @ ..] => {
                feed = decode_u35(data).map_err(|e| e.to_string())? as f64 / 1000.
            }
            [0xc6, 2, data @ ..] => {
                power = decode_power_percent(data).map_err(|e| e.to_string())?
            }
            [0xc6, 0x12, data @ ..] => {
                delay = f64::from(decode_i32(data).map_err(|e| e.to_string())?) / 1000.
            }
            [op @ (0x88 | 0xa8), data @ ..] if data.len() == 10 => {
                let mm = |b| {
                    decode_i32(b)
                        .map(|v| f64::from(v) / 1000.)
                        .map_err(|e| e.to_string())
                };
                let point = (mm(&data[..5])?, mm(&data[5..])?);
                if let Some(rotary) = rotary {
                    head.a = rotary.shaft_degrees(point.1);
                }
                if *op == 0x88 {
                    head.line(trace, point, 0., 0., "RD 88 MOVE")?;
                } else if point == (head.x, head.y) && delay > 0. {
                    head.emit(trace, power, delay, "RD A8 DOT")?;
                } else {
                    head.line(trace, point, power, feed, "RD A8 CUT")?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn offline(
    driver: &str,
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
) -> Result<Trace, String> {
    use OfflineMachineFileFormat::*;
    let format = match driver {
        "trocen" => TrocenUd5,
        "topwisdom" => TopwisdomOut,
        _ => HpglPlt,
    };
    let metadata = OfflineExportMetadata::from_project(project);
    if format == TrocenUd5
        && let Some(motion) = crate::ops::offline_exporters::preview::trocen(
            plan,
            profile,
            &metadata,
            super::super::MAX_MOTIONS,
        )?
    {
        let mut trace = replay_dsp(&motion, true)?;
        trace.fidelity = "Trocen UD5 · decoded virtual motion blocks".into();
        trace.warnings = vec!["Motion simulation only. Uses nominal travel speed and linear shading between the layer power limits. No controller file is produced.".into()];
        return Ok(trace);
    }
    let mut file = compile_offline_machine_file_with_metadata(plan, profile, format, &metadata)
        .map_err(|e| e.message)?;
    let mut trace = match format {
        HpglPlt => hpgl(&file.bytes)?,
        _ => {
            let trocen = format == TrocenUd5;
            let key = if trocen { 0x7d } else { 0x63 };
            for byte in &mut file.bytes {
                *byte ^= key;
            }
            replay_dsp(&file.bytes, trocen)?
        }
    };
    trace.warnings.append(&mut file.warnings);
    Ok(trace)
}

/// The compiler uses signed, big-endian 7-bit digits for both absolute
/// micrometres (35 bits) and relative offsets (14 bits).
fn number(data: &[u8]) -> i64 {
    let value = data.iter().fold(0i64, |v, &b| (v << 7) | i64::from(b));
    let shift = 64 - 7 * data.len();
    (value << shift) >> shift
}

fn replay_dsp(bytes: &[u8], trocen: bool) -> Result<Trace, String> {
    let mut trace = Trace::new(if trocen {
        "Trocen UD5 file replay"
    } else {
        "TopWisdom OUT file replay"
    });
    trace.warnings.push("Uses layer maximum power and nominal speeds. Controller acceleration and corner power are excluded.".into());
    if !trocen {
        trace.warnings.push("OUT coordinates are relative to the artwork bounding box. The machine sets the work origin.".into());
    }
    let mut head = Head::default();
    let (mut ox, mut oy) = (0, 0);
    let (mut x, mut y) = (0, 0);
    let (mut speed, mut rapid, mut power) = (0., 0., 0.);
    let (mut floor, mut shade) = (0., 1.);
    let mut positioned_for_hole = false;
    let level = |hi: u8, lo: u8| f64::from(u16::from(hi) * 128 + u16::from(lo)) / 16384.;
    for command in commands(bytes) {
        match command {
            [0xd9] if trocen => break, // palette and panel preview follow
            [0xe8, 9, data @ ..] if trocen && data.len() == 10 => {
                (ox, oy) = (number(&data[..5]), number(&data[5..]));
            }
            [0xe8, 0x61, data @ ..] | [0xc5, 4, data @ ..] if data.len() == 5 => {
                rapid = number(data) as f64 / 1000.
            }
            [0xc8 | 0xc5, 2, data @ ..] if data.len() == 5 => speed = number(data) as f64 / 1000.,
            [0xc9 | 0xc0, 2, hi, lo] => {
                power = level(*hi, *lo) * 100.;
                shade = 1.;
            }
            [0xcb, 1, _] if trocen => {
                shade = 1.;
                positioned_for_hole = false;
            }
            [0xc9, 1, hi, lo] if trocen => floor = level(*hi, *lo) * 100.,
            [0xc7, hi, lo] if trocen => shade = level(*hi, *lo),
            [0xc9, 0x10, data @ ..] if trocen => {
                if data.len() != 5 || number(data) <= 0 || power <= 0. || !positioned_for_hole {
                    return Err("Invalid Trocen hole time or position.".into());
                }
                positioned_for_hole = false;
                head.emit(&mut trace, power, number(data) as f64 / 1000., "C9 10 HOLE")?;
            }
            [op @ (0x80..=0x83 | 0xa0..=0xa3), data @ ..] => {
                let burn = *op >= 0xa0;
                positioned_for_hole = *op == 0x80;
                let (prior_x, prior_y) = (x, y);
                match (op & 3, data.len()) {
                    (0, 10) => (x, y) = (number(&data[..5]), number(&data[5..])),
                    (1, 4) => {
                        x += number(&data[..2]);
                        y += number(&data[2..]);
                    }
                    (2, 2) => x += number(data),
                    (3, 2) => y += number(data),
                    _ => return Err("Unexpected DSP coordinate encoding.".into()),
                }
                // A zero-relative 82 follows the absolute move in OUT.
                if op & 3 != 0 && !burn && (x, y) == (prior_x, prior_y) {
                    continue;
                }
                let point = ((x + ox) as f64 / 1000., (y + oy) as f64 / 1000.);
                let (output, feed, name) = if burn {
                    (
                        if shade == 1. {
                            power
                        } else {
                            floor + shade * (power - floor)
                        },
                        speed,
                        "CUT",
                    )
                } else {
                    (0., rapid, "MOVE")
                };
                head.line(&mut trace, point, output, feed, &format!("{op:02X} {name}"))?;
            }
            _ => {}
        }
    }
    Ok(trace)
}

fn hpgl(bytes: &[u8]) -> Result<Trace, String> {
    let mut trace = Trace::new("HPGL pen replay");
    trace.warnings.push("Coordinates use the plotter origin and 40 units/mm. 100% indicates pen down, independent of optical power.".into());
    let mut head = Head::default();
    let mut speed = 0.;
    for command in std::str::from_utf8(bytes)
        .map_err(|e| e.to_string())?
        .trim()
        .split(';')
    {
        if let Some(feed) = command.strip_prefix("VS") {
            speed = feed.parse::<f64>().map_err(|e| e.to_string())? * 10.;
        } else if command.starts_with("PD") || command.starts_with("PU") {
            let (x, y) = command[2..]
                .split_once(',')
                .ok_or("Malformed HPGL coordinate.")?;
            let units = |v: &str| v.parse::<f64>().map(|n| n / 40.).map_err(|e| e.to_string());
            head.line(
                &mut trace,
                (units(x)?, units(y)?),
                if command.starts_with("PD") { 100. } else { 0. },
                speed,
                command,
            )?;
        }
    }
    Ok(trace)
}

#[cfg(test)]
#[test]
fn ud5_holes_require_positioning_even_at_the_origin() {
    let mut block = vec![0xc9, 2, 64, 0];
    let pulse = [0xc9, 0x10, 0, 0, 1, 28, 32];
    assert!(replay_dsp(&[&block[..], &pulse].concat(), true).is_err());
    for _ in 0..2 {
        block.push(0x80);
        block.extend([0; 10]);
        block.extend(pulse);
    }
    let trace = replay_dsp(&block, true).unwrap();
    let marks: Vec<_> = trace.motions.iter().map(|m| (m.power, m.ms)).collect();
    assert_eq!(marks, [(0., 0.), (50., 20.), (0., 0.), (50., 20.)]);
    block.extend(pulse);
    assert!(replay_dsp(&block, true).is_err());
}
