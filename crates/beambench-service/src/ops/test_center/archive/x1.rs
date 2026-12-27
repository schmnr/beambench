//! X1 accessory motion is verified against offline exports. Only the motion
//! blocks are reconstructed here. No runnable job or Wi-Fi setup is produced.
use super::super::gcode::Block;
use super::{ExecutionPlan, MachineProfile, Motion, Project, Trace, focus_steps, output};
use beambench_aliencell::{AlInstruction, AlMove, instructions_from_absolute_gcode};
use beambench_core::{RotaryAxis, RotaryType};
use beambench_planner::PlanSegment;
use std::f64::consts::PI;

/// The virtual X1 chuck's A word travels three times the workpiece angle.
/// Space 1.8.7 exported 172.805 A units for 16 mm at diameter 31.83 mm.
/// Keep the unwrapped surface in XY and show the object's rotation in degrees.
#[derive(Clone, Copy)]
struct Chuck {
    start_x: f64,
    start_y: f64,
    units_per_mm: f64,
}

impl Chuck {
    fn new(profile: &MachineProfile, anchor: Option<(f64, f64)>) -> Result<Self, String> {
        let diameter = profile.rotary_object_diameter_mm;
        if profile.rotary_type != RotaryType::Chuck
            || profile.rotary_axis != RotaryAxis::Y
            || !diameter.is_finite()
            || diameter <= 0.
        {
            return Err(
                "unsupported: The virtual X1 uses a Y chuck with a positive diameter.".into(),
            );
        }
        let (start_x, start_y) = anchor
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .ok_or("unsupported: X1 rotary needs a finite Current Position.")?;
        let sign = if profile.rotary_reverse_direction {
            -1.
        } else {
            1.
        };
        let units_per_mm = sign * 1080. / (PI * diameter);
        if !units_per_mm.is_finite() || units_per_mm == 0. {
            return Err("Invalid X1 rotary scale.".into());
        }
        Ok(Self {
            start_x,
            start_y,
            units_per_mm,
        })
    }
}

fn mm(v: f64) -> f64 {
    (v * 1000.).round() / 1000.
}

// Use the normal planar compiler for power, feed, travel and path ordering.
// The index ties each output move to its actual pass, including when several
// objects share a cut entry. Travel alone never selects a new focus.
fn lower(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
) -> Result<Vec<(AlMove, f64)>, String> {
    if plan.has_depth_passes()
        || plan.has_pierce_pauses()
        || profile
            .custom_gcode_dialect
            .as_ref()
            .is_some_and(|d| d.enabled)
    {
        return Err("unsupported: X1 accessory replay needs standard vector output.".into());
    }
    let steps = focus_steps(project);
    let mut depth = 0.;
    let mut depths = Vec::with_capacity(plan.segments.len());
    for segment in &plan.segments {
        match segment {
            PlanSegment::Travel { .. } => {}
            PlanSegment::Vector {
                cut_entry_id,
                wait,
                perforation_enabled: false,
                ..
            } => {
                let step = steps.get(cut_entry_id).ok_or(
                    "unsupported: X1 focus needs a per-pass step without a base or global offset.",
                )?;
                // Beam Bench lowering is negative. X1 relative depth is positive.
                depth = -step * f64::from(wait.pass);
                if !(0.0..=5.0).contains(&depth) || (mm(depth) - depth).abs() > 1e-8 {
                    return Err(
                        "unsupported: X1 focus depth must be within 0–5 mm at file precision."
                            .into(),
                    );
                }
            }
            _ => return Err("unsupported: X1 accessories require plain vector paths.".into()),
        }
        depths.push(depth);
    }
    let mut config = output::build_gcode_config(&project.optimization, profile);
    output::apply_project_gcode_metadata(&mut config, project);
    config.z_step_per_pass_cut_entry_ids.clear();
    config.z_offset_cut_entry_ids.clear();
    let mut lines = Vec::new();
    let index = beambench_grbl::generate_gcode_indexed_to(plan, &config, &mut |s| {
        lines.push(s);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    let moves = instructions_from_absolute_gcode(&lines, config.s_value_max)?;
    let mut levels = Vec::with_capacity(moves.len());
    for (n, line) in lines.iter().enumerate() {
        let b = Block::parse(line)?;
        if b.axes[0].is_some() || b.axes[1].is_some() {
            let next = index
                .segment_first_line
                .partition_point(|&first| first <= n);
            if next == 0 || n >= index.body_end_line {
                return Err("unsupported: X1 accessory motion outside the plan.".into());
            }
            levels.push(depths[next - 1]);
        }
    }
    let moves = moves
        .into_iter()
        .map(|instruction| match instruction {
            AlInstruction::Move(m) => Ok(m),
            _ => Err("unsupported: X1 accessory dwell.".to_string()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if levels.len() != moves.len() {
        return Err("Unexpected X1 accessory instruction count.".into());
    }
    Ok(moves.into_iter().zip(levels).collect())
}

fn second_axis(y: f64, chuck: Option<Chuck>) -> f64 {
    mm(chuck.map_or(y, |c| (y - c.start_y) * c.units_per_mm))
}

// Quantize absolute endpoints before taking differences so small steps do
// not accumulate error. A rotary feed is expressed in X/A units per minute.
fn encode(path: &[(AlMove, f64)], start: (f64, f64), chuck: Option<Chuck>) -> Vec<String> {
    let (mut x, mut y, mut depth) = (mm(start.0), second_axis(start.1, chuck), 0.);
    let mut lines = vec!["G91".into()];
    for &(m, z) in path {
        let z = mm(z);
        if depth != z {
            lines.push("M4S0".into());
            lines.push(format!("G0Z{:.3}", z - depth));
            depth = z;
        }
        let (nx, ny) = (mm(m.x), second_axis(m.y, chuck));
        let (dx, dy) = (nx - x, ny - y);
        (x, y) = (nx, ny);
        if dx == 0. && dy == 0. {
            continue;
        }
        let mut cmd = String::from(if m.rapid { "G0" } else { "G1" });
        if dx != 0. {
            cmd.push_str(&format!("X{dx:.3}"));
        }
        if dy != 0. {
            let axis = if chuck.is_some() { 'A' } else { 'Y' };
            cmd.push_str(&format!("{axis}{dy:.3}"));
        }
        if !m.rapid {
            let feed = chuck.map_or(m.feed, |c| {
                (m.feed * dx.hypot(dy) / dx.hypot(dy / c.units_per_mm)).round()
            });
            cmd.push_str(&format!("S{:.0}F{feed}", (m.power * 1000.).round()));
        }
        lines.push(cmd);
    }
    lines.extend(["M4S0".into(), "G90".into(), "G0Z0".into()]);
    lines
}

fn replay(
    path: &[(AlMove, f64)],
    lines: &[String],
    start: (f64, f64),
    chuck: Option<Chuck>,
    travel: f64,
) -> Result<Trace, String> {
    let [mode, body @ .., off, absolute, reset] = lines else {
        return Err("Truncated X1 motion.".into());
    };
    if mode != "G91" || off != "M4S0" || absolute != "G90" || reset != "G0Z0" {
        return Err("Missing X1 focus return or shutdown.".into());
    }
    let mut trace = Trace::new(if chuck.is_some() {
        "Aliencell X1 · decoded chuck motion"
    } else {
        "Aliencell X1 · decoded focus passes"
    });
    let (mut x, mut y, mut z) = (
        mm(start.0),
        if chuck.is_some() {
            start.1
        } else {
            mm(start.1)
        },
        0.,
    );
    let mut a = 0.;
    trace.push(Motion {
        x,
        y,
        command: "AL START".into(),
        ..Default::default()
    })?;
    let mut commands = body.iter();
    for &(m, depth) in path {
        if (z + depth).abs() > 1e-6 {
            if commands.next().map(String::as_str) != Some("M4S0") {
                return Err("X1 focus change without power off.".into());
            }
            let lift = commands.next().ok_or("Missing X1 lift.")?;
            let delta = lift
                .strip_prefix("G0Z")
                .and_then(|s| s.parse::<f64>().ok())
                .ok_or("Invalid X1 lift.")?;
            z = mm(z - delta);
            if (z + depth).abs() > 1e-6 {
                return Err("Wrong X1 focus height.".into());
            }
            trace.push(Motion {
                x,
                y,
                z,
                command: lift.clone(),
                ..Default::default()
            })?;
        }
        let expected_x = mm(m.x);
        let expected_y = second_axis(m.y, chuck);
        if expected_x == x && expected_y == second_axis(y, chuck) {
            continue;
        }
        let cmd = commands.next().ok_or("Missing X1 motion.")?;
        let b = Block::parse(cmd)?;
        let (axis, unused) = if chuck.is_some() { (3, 1) } else { (1, 3) };
        if b.action != Some(if m.rapid { 0. } else { 1. })
            || b.relative.is_some()
            || b.m.is_some()
            || b.units.is_some()
            || b.p.is_some()
            || b.axes[2].is_some()
            || b.axes[unused].is_some()
            || b.s != (!m.rapid).then(|| (1000. * m.power).round())
            || b.feed.is_some() == m.rapid
        {
            return Err(format!("Unexpected X1 movement {cmd}"));
        }
        let dx = b.axes[0].unwrap_or(0.);
        let dv = b.axes[axis].unwrap_or(0.);
        let dy = if let Some(c) = chuck {
            a = mm(3. * a + dv) / 3.;
            dv / c.units_per_mm
        } else {
            dv
        };
        x = mm(x + dx);
        y = chuck.map_or_else(|| mm(y + dy), |c| c.start_y + 3. * a / c.units_per_mm);
        let length = dx.hypot(dy);
        let feed = b.feed.unwrap_or(travel);
        if x != expected_x
            || second_axis(y, chuck) != expected_y
            || feed <= 0.
            || length == 0.
            || (!m.rapid && (feed - length.recip() * dx.hypot(dv) * m.feed).abs() > 0.501)
        {
            return Err(format!("X1 motion differs from the planned path at {cmd}"));
        }
        let distance = if m.rapid { length } else { dx.hypot(dv) };
        trace.push(Motion {
            x,
            y,
            z,
            a,
            power: b.s.unwrap_or(0.) / 10.,
            ms: distance * 60000. / feed,
            command: cmd.clone(),
        })?;
    }
    if commands.next().is_some() {
        return Err("Extra X1 motion.".into());
    }
    // A closed outline can already end at the chuck origin. The explicit
    // shutdown still matters even if the return move has zero length.
    if z != 0. || trace.motions.last().is_some_and(|m| m.power != 0.) {
        trace.push(Motion {
            x,
            y,
            a,
            command: if z != 0. { reset } else { off }.clone(),
            ..Default::default()
        })?;
    }
    trace.warnings.push(
        "Virtual X1 motion only. Wi-Fi positioning, lift time and parking are excluded.".into(),
    );
    Ok(trace)
}

pub(super) fn preview(
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
    anchor: Option<(f64, f64)>,
) -> Result<Trace, String> {
    let mut path = lower(profile, project, plan)?;
    // The planner's final park is outside the native marking block. On the
    // X1 the absolute focus return precedes parking, never the reverse.
    while path.last().is_some_and(|(m, _)| m.rapid) {
        path.pop();
    }
    if path.is_empty() {
        return Err("Empty X1 accessory path.".into());
    }
    let chuck = profile
        .rotary_enabled
        .then(|| Chuck::new(profile, anchor))
        .transpose()?;
    let start = if let Some(c) = chuck {
        // Chuck jobs return to their starting offset with the beam off.
        path.push((
            AlMove {
                x: c.start_x,
                y: c.start_y,
                power: 0.,
                feed: 0.,
                rapid: true,
            },
            0.,
        ));
        (c.start_x, c.start_y)
    } else {
        path.iter()
            .fold((f64::INFINITY, f64::INFINITY), |(x, y), (m, _)| {
                (x.min(m.x), y.min(m.y))
            })
    };
    let lines = encode(&path, start, chuck);
    replay(&path, &lines, start, chuck, profile.max_speed_mm_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(x: f64, y: f64) -> AlMove {
        AlMove {
            x,
            y,
            rapid: false,
            power: 0.45,
            feed: 1500.,
        }
    }

    #[test]
    fn chuck_words_match_space_at_two_diameters_and_both_orientations() {
        for (diameter, reverse, word) in [
            (40., false, "G1A136.479S450F12892"),
            (80., false, "G1A68.239S450F6446"),
            (80., true, "G1A-68.239S450F6446"),
            (31.83, false, "G1A172.805S450F16201"),
        ] {
            let profile = MachineProfile {
                rotary_type: RotaryType::Chuck,
                rotary_axis: RotaryAxis::Y,
                rotary_object_diameter_mm: diameter,
                rotary_reverse_direction: reverse,
                ..Default::default()
            };
            let start = (0., 10.);
            let chuck = Some(Chuck::new(&profile, Some(start)).unwrap());
            let length = if diameter == 31.83 { 16. } else { 15.88 };
            let path = [(mark(0., 10. + length), 0.)];
            let mut lines = encode(&path, start, chuck);
            assert_eq!(lines[1], word);
            replay(&path, &lines, start, chuck, 6000.).unwrap();
            for invalid in [
                "G1Y16S450F1500",
                "G1A45S450F1500",
                "G1A136.479S450F1500",
                "G1A136.479S451F12892",
            ] {
                lines[1] = invalid.into();
                assert!(replay(&path, &lines, start, chuck, 6000.).is_err());
            }
        }
    }

    #[test]
    fn matches_file_precision_at_power_and_depth_boundaries() {
        let mut first = mark(1., 0.);
        first.power = 0.0025;
        let path = [(first, 0.1 * 3.), (mark(2., 0.), 0.3)];
        let lines = encode(&path, (0., 0.), None);
        assert_eq!(lines.iter().filter(|l| l.starts_with("G0Z0.")).count(), 1);
        let trace = replay(&path, &lines, (0., 0.), None, 6000.).unwrap();
        assert!(trace.motions.iter().any(|m| m.power == 0.3 && m.z == -0.3));
    }

    #[test]
    fn verify_focus_deltas_and_beam_off_before_each_change() {
        let path = [
            (mark(1., 0.), 0.),
            (mark(2., 0.), 0.5),
            (mark(3., 0.), 1.),
            (mark(4., 0.), 0.25),
        ];
        let lines = encode(&path, (0., 0.), None);
        let run = |cmds: &[String]| replay(&path, cmds, (0., 0.), None, 6000.);
        let trace = run(&lines).unwrap();
        let depths: Vec<_> = trace
            .motions
            .iter()
            .filter(|m| m.power > 0.)
            .map(|m| m.z)
            .collect();
        assert_eq!(depths, [0., -0.5, -1., -0.25]);
        assert_eq!(trace.motions.last().unwrap().z, 0.);
        for (before, after) in [
            ("M4S0", "M4S1"),
            ("G0Z0.500", "G0Z-0.500"),
            ("G0Z-0.750", "G0Z0.250"),
            ("G90", "G91"),
            ("G0Z0", "G0X0"),
        ] {
            let mut damaged = lines.clone();
            *damaged.iter_mut().find(|s| s.as_str() == before).unwrap() = after.into();
            assert!(run(&damaged).is_err());
        }
    }
}
