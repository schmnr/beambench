//! Compare the native file's decoded XY, power, feed and dwell sequence with
//! the compiler input. The renderer receives the decoded moves, including
//! coordinate correction, modal words and the file's numeric quantization.
mod p3;
use super::super::gcode::Block;
use super::{AlInstruction, Motion, Trace, line};
use beambench_xtool::{XToolV2CompileConfig, decode_bgcode, encode_bgcode, v2_compiler::V2Move};
use std::io::{Cursor, Read};

#[derive(Clone, Copy, Debug, Default)]
struct Step {
    x: f64,
    y: f64,
    s: f64,
    feed: f64,
    dwell: f64,
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.000501
}

fn replay(
    trace: &mut Trace,
    code: &str,
    expected: impl Iterator<Item = Step>,
    relative: bool,
    travel: f64,
) -> Result<(), String> {
    let start = trace.motions.last().map(|m| (m.x, m.y)).unwrap_or_default();
    // Compare consecutive positions at the file's resolution. Two nearby
    // coordinates can straddle a rounding boundary and encode distinct moves.
    let mut previous = start;
    let mut expected = expected.filter(|step| {
        let same = near(step.x, previous.0) && near(step.y, previous.1);
        if !same {
            previous = (step.x, step.y);
        }
        !same || step.dwell > 0.
    });
    let (mut x, mut y) = start;
    let (mut s, mut feed) = (0., 0.);
    for cmd in code.lines().map(str::trim) {
        if cmd.is_empty() || cmd.starts_with('#') {
            continue;
        }
        if relative && cmd == "M4S0" {
            s = 0.;
            continue;
        }
        // P-series setup, air assist and lift commands aren't XY toolpath.
        if !relative && (cmd.starts_with('M') || cmd.starts_with("G00 V")) {
            continue;
        }
        let b = Block::parse(cmd)?;
        if b.relative.is_some() || b.units.is_some() || b.m.is_some() || b.axes[3].is_some() {
            return Err(format!("Unexpected file command {cmd}"));
        }
        let decoded = if relative && b.action == Some(4.) && s == 0. {
            let ms = b.p.ok_or("Missing .al dwell duration")?;
            let last = trace.motions.last().cloned().unwrap_or_default();
            trace.push(Motion {
                ms,
                power: 0.,
                command: cmd.into(),
                ..last
            })?;
            Step {
                x,
                y,
                dwell: ms,
                ..Default::default()
            }
        } else {
            let rapid = match b.action {
                Some(0.) => true,
                Some(1.) => false,
                _ => return Err(format!("Unexpected file motion {cmd}")),
            };
            if !rapid {
                s = b.s.unwrap_or(s);
                feed = b.feed.unwrap_or(feed);
            }
            let axis = |old: f64, v: Option<f64>| {
                if relative {
                    old + v.unwrap_or(0.)
                } else {
                    v.unwrap_or(old)
                }
            };
            let next = (axis(x, b.axes[0]), axis(y, b.axes[1]));
            if next == (x, y) {
                continue;
            }
            (x, y) = next;
            let power = if rapid { 0. } else { s };
            let speed = if rapid { travel } else { feed };
            line(trace, x, y, power / 1000., speed, cmd)?;
            Step {
                x,
                y,
                s: power,
                feed: speed,
                dwell: 0.,
            }
        };
        let step = expected
            .next()
            .ok_or_else(|| format!("Extra motion in file: {cmd}"))?;
        if !near(step.x, x)
            || !near(step.y, y)
            || step.s != decoded.s
            || step.dwell != decoded.dwell
            || (step.feed > 0. && !near(step.feed, decoded.feed))
        {
            return Err(format!(
                "File disagrees with compiler at {cmd}: expected {step:?}, decoded {decoded:?}"
            ));
        }
    }
    if expected.next().is_some() {
        return Err("File omitted motion.".into());
    }
    Ok(())
}

pub(super) fn p_series(
    bytes: &[u8],
    config: &XToolV2CompileConfig,
    expected: &[Vec<V2Move>],
    travel: f64,
) -> Result<Trace, String> {
    replay_series(bytes, config, expected, travel, None)
}

pub(super) fn p3_focus(
    program: &beambench_xtool::v2_focus::P3Preview,
    config: &XToolV2CompileConfig,
    travel: f64,
) -> Result<Trace, String> {
    replay_series(
        &program.bytes,
        config,
        &program.moves,
        travel,
        Some((program.start_v, &program.depths)),
    )
}

fn lift_trace(trace: &mut Trace, z: f64, absolute: f64) -> Result<(), String> {
    let (x, y, prior) = trace
        .motions
        .last()
        .map(|m| (m.x, m.y, m.z))
        .unwrap_or_default();
    if !near(z, prior) {
        trace.push(Motion {
            x,
            y,
            z,
            ms: (z - prior).abs() * 60000. / 2400.,
            command: format!("P3 G0 V{absolute:.3} F2400"),
            ..Default::default()
        })?;
    }
    Ok(())
}

fn replay_series(
    bytes: &[u8],
    config: &XToolV2CompileConfig,
    expected: &[Vec<V2Move>],
    travel: f64,
    focus: Option<(f64, &[f64])>,
) -> Result<Trace, String> {
    let text = decode_bgcode(bytes);
    if encode_bgcode(&text) != bytes {
        return Err("Invalid packed G-code.".into());
    }
    let (body, tail) = text.split_once("# END\n").ok_or("Missing BGCode footer")?;
    if !tail.contains("\nM03 S00\n") || !tail.trim_end().ends_with("M06 P01") {
        return Err("Incomplete BGCode shutdown.".into());
    }
    let mut trace = Trace::new("xTool P-series · decoded BGCode");
    let mut blocks = body.split("# motion_start\n");
    let header = blocks.next().ok_or("Missing BGCode header.")?;
    let mut base = 0.;
    if let Some((v, depths)) = focus {
        if depths.len() != expected.len() || !header.contains("# P100 VECTOR HEAD") {
            return Err("Invalid P3 focus sections.".into());
        }
        base = p3::header(header, v)?;
    }
    let mut z = 0.;
    for (idx, section) in expected.iter().enumerate() {
        let (code, gap) = blocks
            .next()
            .and_then(|b| b.split_once("# motion_end\n"))
            .ok_or("Missing BGCode motion section")?;
        if let Some((v, depths)) = focus {
            let pos = p3::pass(
                code,
                gap,
                v + depths[idx],
                base - z,
                idx + 1 == expected.len(),
            )?;
            z = base - pos;
            lift_trace(&mut trace, z, pos)?;
        }
        let steps = section.iter().map(|m| {
            let (x, y) = config.corrected(m.x, m.y);
            // Decimal formatting rounds the original f64. Multiplying
            // first can move a value onto a half-step and round it twice.
            let mm = |v: f64| format!("{v:.3}").parse::<f64>().unwrap_or(f64::NAN);
            let s = if m.rapid || m.power <= 0. {
                0.
            } else {
                (m.power * 1000.).round().clamp(1., 1000.)
            };
            Step {
                x: mm(x),
                y: mm(y),
                s,
                feed: if s > 0. { m.feed } else { 0. },
                dwell: 0.,
            }
        });
        replay(&mut trace, code, steps, false, travel)?;
    }
    if blocks.next().is_some() {
        return Err("Extra BGCode section.".into());
    }
    if focus.is_some() {
        p3::shutdown(tail, base, !near(z, 0.))?;
        lift_trace(&mut trace, 0., base)?;
        trace.fidelity = "xTool P3 · decoded lifting platform and vector passes".into();
        trace.warnings.push("Z shows focus relative to the work surface. Initial positioning, settling and parking times are excluded.".into());
    } else {
        trace
            .warnings
            .push("Showing decoded XY moves. Lift, focus, air and parking are excluded.".into());
    }
    Ok(trace)
}

pub(super) fn aliencell(
    bytes: &[u8],
    instructions: &[AlInstruction],
    travel: f64,
) -> Result<Trace, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut read = |name: &str| -> Result<String, String> {
        let mut text = String::new();
        archive
            .by_name(name)
            .map_err(|e| e.to_string())?
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Ok(text)
    };
    let meta: serde_json::Value =
        serde_json::from_str(&read("al_info.json")?).map_err(|e| e.to_string())?;
    let bounds = beambench_aliencell::job_bounds(instructions).ok_or("Missing Aliencell bounds")?;
    for (key, value) in [
        ("start_x", bounds.x0),
        ("start_y", bounds.y0),
        ("width", bounds.width()),
        ("height", bounds.height()),
    ] {
        if !meta["work"][key].as_f64().is_some_and(|v| near(v, value)) {
            return Err(format!("Incorrect Aliencell work {key}"));
        }
    }
    let text = read("work.gcode")?;
    let (head, body) = text
        .split_once("\nM4S0\n")
        .ok_or("Missing Aliencell setup")?;
    let (code, tail) = body
        .rsplit_once("M4S0\nM888S0\nG90\nM5\nM400\n")
        .ok_or("Missing Aliencell shutdown")?;
    if !head.contains("\nG91\n") || !tail.ends_with("G0Z0\nG0X0Y0\nG28\nM2\n") {
        return Err("Incomplete Aliencell setup or park sequence.".into());
    }
    let mut trace = Trace::new("Aliencell .al · decoded work.gcode");
    let mm = |n: f64| (n * 1000.).round() / 1000.;
    let (mut x, mut y) = (mm(bounds.x0), mm(bounds.y0));
    line(&mut trace, x, y, 0., travel, "AL START")?;
    let expected = instructions.iter().map(|i| match i {
        AlInstruction::Move(m) => {
            (x, y) = (mm(m.x), mm(m.y));
            Step {
                x,
                y,
                s: (m.power * 1000.).round(),
                feed: m.feed,
                dwell: 0.,
            }
        }
        AlInstruction::Dwell { millis } => Step {
            x,
            y,
            dwell: *millis as f64,
            ..Default::default()
        },
    });
    replay(&mut trace, code, expected, true, travel)?;
    trace.warnings.push("Simulated 20 W metadata. The archive's park and home sequence is excluded. Running jobs require a physical stop on Aliencell Wi-Fi.".into());
    Ok(trace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_aliencell::{AlJobMeta, AlMove, build_al};

    #[test]
    fn p3_decodes_native_focus_and_rejects_damaged_motion_or_shutdown() {
        use crate::ops::test_center::{fixtures, release_catalog};
        use beambench_xtool::{XToolV2Model, v2_focus::p3_preview};
        let data = release_catalog();
        let target = data
            .targets
            .iter()
            .find(|t| t.id == "controller:xtool_v2_p3")
            .unwrap();
        let mut profile = target.profile.clone();
        let project = fixtures::build(target, &mut profile, "focus").unwrap();
        let plan = beambench_planner::build_plan(&project).unwrap();
        let mut config = XToolV2CompileConfig::for_model(XToolV2Model::P3);
        config.material_thickness_mm = 3.;
        let entry = &project.layers[0].entries[0];
        let mut program =
            p3_preview(&plan, &config, &[(entry.id.to_string(), -0.5)].into()).unwrap();
        let text = decode_bgcode(&program.bytes);
        p3_focus(&program, &config, 30000.).unwrap();
        for (good, bad) in [
            ("G00 F3000\n", "G00 F3000\nG01 X01 Y01 S10\n"),
            ("F2400", "F6000"),
            ("G00 S00\nG00 V", "G00 S10\nG00 V"),
            ("G00 S00\nG00 V", "G00 S00\nG00 V01"),
            ("G00 F030000\nM32", "G00 F0300\nM32"),
            ("M2509 B01\n", "M2509 B01\nG01X01Y01S10\n"),
            ("G00Z40", "G00Z41"),
            ("G00Z40", "G00Z40\nG00Z40"),
            ("# motion_end\n", "# motion_end\nG01X02Y02S10\n"),
            ("# motion_end\n", "# motion_end\nG91\n"),
            ("M03 S00", "M03 S10"),
            ("M03 S00\nG00 V", "M03 S00\nG01 V"),
            ("G00 Z00\n", ""),
            ("G00 X00 Y00 F030000", "G00 X10 Y00 F030000"),
            ("M06 P01", "G01X01Y01S10\nM06 P01"),
        ] {
            assert!(text.contains(good), "{good}");
            program.bytes = encode_bgcode(&text.replacen(good, bad, 1));
            assert!(
                p3_focus(&program, &config, 30000.).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn p_series_deduplicates_only_after_rounding_to_file_precision() {
        use beambench_xtool::XToolV2Model::{P2, P2S, P3};
        let job = encode_bgcode(
            "# motion_start\nG0X10Y20\nG1X10Y20S250F1200\nG1X10.001Y20\nG1X10.001Y20\nG1X20Y20\n# motion_end\n# END\nG0 S0\nM3 S0\nM6 P1",
        );
        // 0.0003 mm can cross a rounding boundary, while 0.0008 mm
        // between vertices can disappear within the same encoded step.
        let expected = [[10., 10.0003, 10.0006, 10.0014, 20.]
            .into_iter()
            .enumerate()
            .map(|(i, x)| V2Move {
                x,
                y: 20.,
                rapid: i == 0,
                feed: 1200.,
                power: if i == 0 { 0. } else { 0.25 },
            })
            .collect()];
        for model in [P2, P2S, P3] {
            let config = XToolV2CompileConfig::for_model(model);
            let trace = p_series(&job, &config, &expected, 3000.).unwrap();
            assert_eq!(
                trace.motions.iter().map(|m| m.x).collect::<Vec<_>>(),
                [10., 10.001, 20.]
            );
            assert_eq!(trace.motions[1].power, 25.);
        }
    }

    #[test]
    fn damaged_or_incomplete_packed_motion_fails_verification() {
        let config = XToolV2CompileConfig::for_model(beambench_xtool::XToolV2Model::P2);
        let moves = [vec![
            V2Move {
                x: 1.,
                y: 2.,
                rapid: true,
                feed: 0.,
                power: 0.,
            },
            V2Move {
                x: 3.,
                y: 2.,
                rapid: false,
                feed: 1200.,
                power: 0.25,
            },
            V2Move {
                x: 3.,
                y: 5.,
                rapid: false,
                feed: 1200.,
                power: 0.25,
            },
        ]];
        let job = "# motion_start\nG0X1Y2\nG0Z22\nG0X1Y2\nG1X3Y2S250F1200\nG1X3Y5\n# motion_end\n# END\nG0 S0\nM3 S0\nM6 P1";
        let verify = |text: &str| p_series(&encode_bgcode(text), &config, &moves, 3000.);
        let trace = verify(job).unwrap();
        assert_eq!(trace.motions.len(), 3);
        assert_eq!(trace.motions[2].power, 25.);
        for (a, b) in [
            ("X1", "X2"),
            ("S250", "S500"),
            ("F1200", "F200"),
            ("G1X3Y5\n", ""),
            ("M3 S0", "M3 S1"),
        ] {
            assert!(verify(&job.replace(a, b)).is_err(), "{a}");
        }
    }

    #[test]
    fn relative_file_must_match_power_feed_and_dwell_after_unpacking() {
        let meta = AlJobMeta {
            laser_model: "X1-PW20-01".into(),
            laser_watts: 20.,
            bed_width_mm: 10.,
            bed_height_mm: 10.,
            date: String::new(),
            time: String::new(),
            software_version: String::new(),
        };
        let fixture = |x, power, feed, millis| {
            [
                AlInstruction::Move(AlMove {
                    x: 2.,
                    y: 3.,
                    rapid: true,
                    power: 0.,
                    feed: 0.,
                }),
                AlInstruction::Move(AlMove {
                    x,
                    y: 4.,
                    rapid: false,
                    power,
                    feed,
                }),
                AlInstruction::Dwell { millis },
                AlInstruction::Move(AlMove {
                    x: 9.,
                    y: 7.,
                    rapid: false,
                    power: 0.4,
                    feed: 1500.,
                }),
            ]
        };
        let expected = fixture(4., 0.2, 1200., 50);
        let verify =
            |job: &[AlInstruction]| aliencell(&build_al(job, &meta).unwrap(), &expected, 3000.);
        let t = verify(&expected).unwrap();
        assert_eq!(
            (t.motions[1].x, t.motions[1].y, t.motions[1].power),
            (4., 4., 20.)
        );
        assert_eq!((t.motions[2].ms, t.motions[2].power), (50., 0.));
        for bad in [
            fixture(5., 0.2, 1200., 50),
            fixture(4., 0.3, 1200., 50),
            fixture(4., 0.2, 1100., 50),
            fixture(4., 0.2, 1200., 0),
        ] {
            assert!(verify(&bad).is_err());
        }
        assert!(aliencell(b"invalid", &expected, 3000.).is_err());
    }
}
