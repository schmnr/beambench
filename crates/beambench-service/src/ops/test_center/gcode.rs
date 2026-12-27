//! Replay the commands the selected driver emits, including profile snippets.
//! This module never opens a session or changes the project's settings.

use super::{Motion, Trace};
use crate::ops::{machine, output};
use beambench_common::{
    ControllerDriverId,
    machine::{ControllerModel, MachineStatus},
};
use beambench_core::{
    CustomGcodeBaseFlavor as Flavor, MachineProfile, MarlinLaserCommandMode, Project, RotaryAxis,
};
use beambench_grbl::RotaryGcodeConfig;
use beambench_planner::{ExecutionPlan, PlanSegment};
use beambench_smoothieware::SmoothiewarePowerScale;
use beambench_xtool::{
    D1CompileConfig, M1_POWER_MAXIMUM, M1CompileConfig, compile_d1_job, compile_m1_job,
};

mod chuck;
mod preset;
pub(super) use chuck::chuck_pitch;
#[cfg(test)]
mod tests;

pub(super) fn compile(
    driver: &str,
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
    virtual_head: Option<(f64, f64)>,
) -> Result<Trace, String> {
    let model = match driver {
        "grbl" | "generic_grbl" => ControllerModel::Grbl,
        "grbl_hal" => ControllerModel::GrblHal,
        "fluid_nc" => ControllerModel::FluidNc,
        "laserpecker" => ControllerModel::LaserPecker,
        "xtool_d1" => ControllerModel::XToolD1,
        "xtool_m1" => ControllerModel::XToolM1,
        "marlin" => ControllerModel::Marlin,
        "snapmaker" => ControllerModel::Snapmaker,
        "smoothieware" => ControllerModel::Smoothieware,
        _ => return Err("unsupported: Unknown G-code driver.".into()),
    };
    if !plan.failed_entries.is_empty() {
        return Err("Cannot simulate an incomplete plan.".into());
    }
    if plan.segments.iter().any(|s| {
        matches!(
            s,
            PlanSegment::OffsetFill { .. } | PlanSegment::GalvoPath { .. }
        )
    }) {
        return Err(
            "unsupported: The plan contains a path without a G-code representation.".into(),
        );
    }
    let flavor = match model {
        ControllerModel::Marlin | ControllerModel::Snapmaker => Flavor::Marlin,
        ControllerModel::Smoothieware => Flavor::Smoothieware,
        _ => Flavor::Grbl,
    };
    let chuck = chuck::Chuck::for_profile(model, profile)?;
    if profile.rotary_enabled && chuck.is_none() {
        let caps = match model {
            ControllerModel::LaserPecker => Some(crate::runtime::laserpecker_capabilities()),
            ControllerModel::XToolD1 => Some(crate::xtool_d1_runtime::d1_capabilities()),
            ControllerModel::XToolM1 => Some(crate::xtool_runtime::m1_capabilities()),
            _ => None,
        };
        if let Some(caps) = caps {
            if caps.supports_rotary {
                return Err("Rotary capabilities changed. Review virtual axis mapping.".into());
            }
            return Err("unsupported: This controller requires its own rotary mode. Generic axis substitution is unavailable.".into());
        }
    }
    let is_xtool = matches!(model, ControllerModel::XToolD1 | ControllerModel::XToolM1);
    if is_xtool {
        output::require_planar_output(plan, &project.layers, "xTool")
            .map_err(|e| format!("unsupported: {e}"))?;
        if plan.requires_z_or_depth_passes()
            || profile
                .custom_gcode_dialect
                .as_ref()
                .is_some_and(|d| d.enabled)
        {
            return Err(
                "unsupported: Native xTool files require a flat job without custom dialects."
                    .into(),
            );
        }
    }
    let mut config = output::build_gcode_config(&project.optimization, profile);
    config.dwell_milliseconds = flavor == Flavor::Marlin;
    if config
        .custom_dialect
        .as_ref()
        .is_some_and(|dialect| dialect.base_flavor != flavor)
    {
        return Err(
            "unsupported: The custom dialect and selected controller family differ.".into(),
        );
    }
    output::apply_project_gcode_metadata(&mut config, project);
    machine::require_rotary_axis_support(profile, model)
        .map_err(|e| format!("unsupported: {e}"))?;
    output::validate_rotary_feed_limit(plan, profile)?;
    let mut status = MachineStatus::default();
    if let Some((x, y)) = virtual_head {
        status.work_position.x = x;
        status.work_position.y = y;
    }
    output::apply_rotary_runtime(&mut config, project, profile, &status)?;
    if let Some(mode) = chuck {
        mode.prepare(&mut config)?;
    }
    if plan
        .segments
        .iter()
        .any(|s| matches!(s, PlanSegment::Frame { .. }))
    {
        output::apply_frame_gcode_source(&mut config, profile, project, true);
    }

    let custom = config.custom_dialect.as_ref();
    let fan = custom.map_or(
        model == ControllerModel::Marlin
            && profile.marlin_laser_command_mode == MarlinLaserCommandMode::FanPwm,
        |d| d.laser_off.trim().eq_ignore_ascii_case("M107"),
    );
    // Smoothieware reads this value from firmware on connection. Use the
    // driver's documented default for both encoding and replay offline.
    let smoothie_max = SmoothiewarePowerScale::default().maximum_s_value;
    let max_s = match model {
        ControllerModel::Smoothieware if custom.is_none() => smoothie_max,
        ControllerModel::Snapmaker if custom.is_none() => 255.,
        ControllerModel::XToolM1 => f64::from(M1_POWER_MAXIMUM),
        _ if fan => 255.,
        _ => f64::from(config.s_value_max),
    };
    let mut trace = Trace::new(if custom.is_some() {
        "Custom G-code replay"
    } else {
        "Emitted G-code replay"
    });
    if model == ControllerModel::Smoothieware && custom.is_none() {
        trace.warnings.push(format!(
            "Offline Smoothieware power uses S{smoothie_max} for 100%."
        ));
    }
    if custom.is_some_and(|d| !d.allow_live_streaming) {
        trace
            .warnings
            .push("This custom dialect is configured for export only.".into());
    }
    let mut replay = Replay::new(profile, model, flavor, max_s, fan, config.rotary);
    if config.nano_duo_job_boundaries && model != ControllerModel::Grbl {
        return Err("Nano Duo jobs require the serial GRBL driver.".into());
    }
    if config.is_nano_duo_job(plan) {
        replay.nano_duo = Some(NanoDuoState::Setup);
    }
    replay.chuck = chuck.map(chuck::Decoder::new);
    if let Some(mode) = chuck {
        trace.fidelity = mode.description().to_owned();
        let max_rotary_feed = match mode {
            chuck::Chuck::Lx1 => Some(2400.),
            chuck::Chuck::Lp if profile.preset_id.as_deref() == Some("laserpecker_lp2_plus") => {
                Some(4200.)
            }
            chuck::Chuck::Lp => Some(4500.),
            chuck::Chuck::D1 => None,
        };
        if let Some(limit) = max_rotary_feed
            && output::maximum_rotary_command_feed(plan, profile).is_some_and(|feed| feed > limit)
        {
            trace.warnings.push(format!("Commanded feed exceeds the rotary profile recommendation of {limit:.0} mm/min. Timing assumes the commanded speed."));
        }
    }
    if chuck == Some(chuck::Chuck::D1) {
        let (x, y) = virtual_head.unwrap_or_default();
        replay.pos[0] = x;
        replay.pos[1] = y;
        replay.d1_start_y = y;
    }
    if virtual_head.is_some() && (config.rotary.is_some() || chuck == Some(chuck::Chuck::D1)) {
        // Keep the starting point even if the first rapid has zero length.
        // Every burn is measured from the preceding decoded endpoint.
        replay.push(&mut trace, "Current Position", 0., false)?;
    }
    match model {
        ControllerModel::XToolD1 => {
            let (width_mm, height_mm) = profile.workspace_dimensions_mm();
            let frame = plan
                .segments
                .iter()
                .any(|s| matches!(s, PlanSegment::Frame { .. }));
            let native = D1CompileConfig {
                width_mm,
                height_mm,
                frame,
            };
            let file = if chuck.is_some() {
                beambench_xtool::compile_d1_chuck_job(
                    plan,
                    &config,
                    native,
                    profile.rotary_object_diameter_mm,
                    profile.rotary_reverse_direction,
                    virtual_head.unwrap_or_default(),
                )?
            } else {
                compile_d1_job(plan, &config, native)?
            };
            trace
                .warnings
                .push("D1 coordinates are relative to the starting laser spot.".into());
            for line in file.gcode.lines() {
                replay.line(line, &mut trace)?;
            }
        }
        ControllerModel::XToolM1 => {
            let material_thickness_mm = project
                .material_height_mm
                .ok_or("unsupported: Set material thickness for xTool M1 focus.")?;
            let file = compile_m1_job(
                plan,
                &config,
                M1CompileConfig {
                    material_thickness_mm,
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
            for line in file.gcode.lines() {
                replay.line(line, &mut trace)?;
            }
        }
        ControllerModel::Marlin | ControllerModel::Snapmaker => {
            let id = if model == ControllerModel::Marlin {
                ControllerDriverId::Marlin
            } else {
                ControllerDriverId::Snapmaker
            };
            for line in machine::acknowledged_gcode_commands_for_profile(id, plan, config, profile)?
            {
                replay.line(&line, &mut trace)?;
            }
        }
        ControllerModel::Smoothieware => {
            for line in
                machine::smoothieware_gcode_commands_for_scale(Some(smoothie_max), plan, config)
                    .map_err(|e| {
                        if beambench_grbl::gcode::has_stationary_pulses(plan) {
                            format!("unsupported: {e}")
                        } else {
                            e
                        }
                    })?
            {
                replay.line(&line, &mut trace)?;
            }
        }
        _ => {
            // Stream large rasters directly to the bounded trace.
            let mut replay_error = None;
            let emitted = beambench_grbl::gcode::generate_gcode_to(plan, &config, &mut |line| {
                replay.line(&line, &mut trace).map_err(|e| {
                    replay_error = Some(e.clone());
                    beambench_grbl::GrblError::GcodeError(e)
                })
            });
            emitted.map_err(|e| replay_error.unwrap_or_else(|| e.to_string()))?;
        }
    }
    replay.finish()?;
    Ok(trace)
}

#[derive(Clone, Copy, PartialEq)]
enum Gate {
    Off,
    Constant,
    Dynamic,
}

#[derive(Clone, Copy, PartialEq)]
enum NanoDuoState {
    Setup,
    AwaitingStart,
    AwaitingSource,
    Running,
    Finished,
}

fn rotary_index(axis: RotaryAxis) -> usize {
    match axis {
        RotaryAxis::X => 0,
        RotaryAxis::Y => 1,
        RotaryAxis::Z => 2,
        RotaryAxis::A => 3,
    }
}

struct Replay<'a> {
    profile: &'a MachineProfile,
    model: ControllerModel,
    rapid_speed: f64,
    flavor: Flavor,
    fan: bool,
    default_s: f64,
    max_s: f64,
    rotary: Option<RotaryGcodeConfig>,
    pos: [f64; 4],
    offset: [f64; 4],
    relative: bool,
    units: f64,
    rapid: bool,
    feed: f64,
    gate: Gate,
    nano_duo: Option<NanoDuoState>,
    power_word: f64,
    barrier: bool,
    chuck: Option<chuck::Decoder>,
    d1_start_y: f64,
}

impl<'a> Replay<'a> {
    fn new(
        profile: &'a MachineProfile,
        model: ControllerModel,
        flavor: Flavor,
        max_s: f64,
        fan: bool,
        rotary: Option<RotaryGcodeConfig>,
    ) -> Self {
        Self {
            profile,
            model,
            rapid_speed: profile.max_speed_mm_min,
            flavor,
            fan,
            default_s: max_s,
            max_s,
            rotary,
            pos: rotary.map_or([0.; 4], |r| {
                // X/Y substitutions retain their work coordinates. Dedicated
                // rotary Z and A axes start at their own controller origins.
                let mut start = [r.surface_origin_x_mm, r.surface_origin_y_mm, 0., 0.];
                start[rotary_index(r.axis)] = r.axis_origin_mm;
                start
            }),
            offset: [0.; 4],
            relative: false,
            units: 1.,
            rapid: true,
            feed: 0.,
            gate: Gate::Off,
            nano_duo: None,
            power_word: 0.,
            barrier: false,
            chuck: None,
            d1_start_y: 0.,
        }
    }

    fn finish(&self) -> Result<(), String> {
        if self
            .nano_duo
            .is_some_and(|state| state != NanoDuoState::Finished)
        {
            return Err("Incomplete Nano Duo job.".into());
        }
        if let Some(decoder) = &self.chuck {
            decoder.finish()?;
        }
        if self.gate != Gate::Off
            || matches!(
                self.model,
                ControllerModel::XToolD1 | ControllerModel::XToolM1
            ) && self.power_word != 0.
        {
            return Err("G-code ends with the laser still enabled.".into());
        }
        if self.flavor != Flavor::Grbl && !self.barrier {
            return Err("G-code is missing its final M400 motion barrier.".into());
        }
        Ok(())
    }

    fn push(&self, trace: &mut Trace, line: &str, ms: f64, powered: bool) -> Result<(), String> {
        // Positions and feed distances in the decoder stay in controller units.
        // The bed view needs the unwrapped surface and the driven axis angle.
        let [mut x, mut y, mut z, mut a] = self.pos;
        if let Some(r) = self.rotary {
            let travel = self.pos[rotary_index(r.axis)] - r.axis_origin_mm;
            if r.axis == RotaryAxis::X {
                x = r.surface_origin_x_mm + travel / r.command_scale;
            } else {
                y = r.surface_origin_y_mm + travel / r.command_scale;
            }
            if r.axis == RotaryAxis::Z {
                z = 0.;
            }
            a = travel * 360. / self.profile.rotary_mm_per_rotation;
        }
        if let Some(scale) = self.chuck.as_ref().and_then(|d| d.d1_scale()) {
            a = (y - self.d1_start_y) * scale * 360. / 128.;
        }
        if !ms.is_finite() || ms < 0. || self.pos.iter().any(|x| !x.is_finite()) {
            return Err("Invalid position or duration in emitted G-code.".into());
        }
        let power = if powered {
            if !(self.max_s > 0. && self.power_word >= 0. && self.power_word <= self.max_s) {
                return Err("Laser power exceeds the selected G-code scale.".into());
            }
            self.power_word / self.max_s * 100.
        } else {
            0.
        };
        trace.push(Motion {
            x,
            y,
            z,
            a,
            ms,
            power,
            command: line.chars().take(96).collect(),
        })
    }

    fn line(&mut self, line: &str, trace: &mut Trace) -> Result<(), String> {
        let line = line.trim();
        if let Some(state) = &mut self.nano_duo {
            use NanoDuoState::*;
            match (*state, line) {
                (Setup, "G90" | "G21" | "M5") => {}
                (Setup, "$nano/work/mode=1") => *state = AwaitingStart,
                (AwaitingStart, "M98") if self.gate == Gate::Off => {
                    *state = AwaitingSource;
                    return Ok(());
                }
                (AwaitingSource, "T0M6" | "T1M6") => *state = Running,
                (Running, "M99") if self.gate == Gate::Off => {
                    *state = Finished;
                    return Ok(());
                }
                (Running, "M98" | "M99" | "T0M6" | "T1M6" | "$nano/work/mode=1") => {
                    return Err(format!(
                        "Unexpected Nano Duo command during engraving: {line}"
                    ));
                }
                (Running, _) => {}
                _ => return Err(format!("Invalid Nano Duo job sequence at {line}")),
            }
        }
        if let Some(decoder) = &mut self.chuck
            && decoder.consume(
                line,
                self.gate == Gate::Off
                    && (self.model != ControllerModel::XToolD1 || self.power_word == 0.),
            )?
        {
            return Ok(());
        }
        if self.preset_command(line, trace)? {
            return Ok(());
        }
        let block = Block::parse(line)?;
        if block.empty {
            return Ok(());
        }
        // These file-only setup commands contain X/Y/S parameters that
        // describe the machine. Keep those separate from motion and power.
        match (self.model, line) {
            (ControllerModel::XToolD1, "M17 S1" | "M106 S0" | "M101" | "M18")
            | (ControllerModel::XToolM1, "M19 S1" | "M18 S0" | "M104 X0") => return Ok(()),
            (ControllerModel::XToolD1, _) if block.m == Some(205.) => return Ok(()),
            (ControllerModel::XToolM1, "M6 P1") => {
                self.gate = Gate::Off;
                return Ok(());
            }
            _ => {}
        }
        self.barrier = block.m == Some(400.);
        if let Some(relative) = block.relative {
            self.relative = relative;
        }
        if let Some(units) = block.units {
            self.units = units;
        }
        if let Some(feed) = block.feed {
            self.feed = feed * self.units;
            if !self.feed.is_finite() || self.feed <= 0. {
                return Err("Invalid G-code feed rate.".into());
            }
        }
        if matches!(
            self.model,
            ControllerModel::XToolD1 | ControllerModel::XToolM1
        ) && block.action == Some(0.)
            && block.feed.is_some()
        {
            self.rapid_speed = self.feed;
        }
        let moved = block.axes.iter().any(Option::is_some);
        let mut s = block.s;
        match block.m {
            Some(3. | 4.) if !self.fan => {
                self.gate = if block.m == Some(3.) {
                    Gate::Constant
                } else {
                    Gate::Dynamic
                };
            }
            Some(5.) if !self.fan => self.gate = Gate::Off,
            Some(106.) if self.fan => {
                self.gate = Gate::Constant;
                s = Some(s.unwrap_or(255.));
            }
            Some(107.) if self.fan => self.gate = Gate::Off,
            Some(7. | 8. | 9. | 42. | 400.) => s = None,
            Some(221.) if self.flavor == Flavor::Smoothieware && s == Some(100.) => s = None,
            Some(_) if !moved && block.action.is_none() => {
                if self.gate != Gate::Off {
                    return Err("Laser source changed while enabled.".into());
                }
                if let Some(source) = self
                    .profile
                    .gcode_sources
                    .iter()
                    .find(|source| source.select_gcode.trim() == line)
                {
                    self.max_s = source.power_scale_max.map_or(self.default_s, f64::from);
                } else {
                    return Err(unsupported(line));
                }
                return Ok(());
            }
            Some(_) => return Err(unsupported(line)),
            None => {}
        }
        if block.action == Some(4.) {
            if moved {
                return Err(unsupported(line));
            }
            let ms = match (block.p, s, self.flavor) {
                (Some(p), None, Flavor::Marlin) => p,
                (Some(p), None, _) => 1000. * p,
                (None, Some(sec), Flavor::Marlin) => 1000. * sec,
                _ => return Err(unsupported(line)),
            };
            // GRBL laser mode suppresses M3 in G0 and M4 at zero speed.
            let powered = self.gate == Gate::Constant
                && (self.flavor == Flavor::Marlin || self.flavor == Flavor::Grbl && !self.rapid);
            return self.push(trace, line, ms, powered);
        }
        if let Some(word) = s {
            self.power_word = word;
        }
        let set_origin = block.action == Some(92.);
        if let Some(action @ (0. | 1.)) = block.action {
            self.rapid = action == 0.;
        }
        if !moved {
            return Ok(());
        }
        let mut distance = 0_f64;
        for (i, axis) in block.axes.into_iter().enumerate() {
            let Some(axis) = axis else { continue };
            let value = if i == 3 { axis } else { axis * self.units };
            if set_origin {
                self.offset[i] = self.pos[i] - value;
                continue;
            }
            let next = value
                + if self.relative {
                    self.pos[i]
                } else {
                    self.offset[i]
                };
            distance = distance.hypot(next - self.pos[i]);
            self.pos[i] = next;
        }
        if set_origin || distance == 0. {
            return Ok(());
        }
        if self.flavor == Flavor::Smoothieware && !self.rapid && s.is_none() {
            return Err("Smoothieware motion requires explicit power.".into());
        }
        if self.rapid
            && self.flavor == Flavor::Marlin
            && self.gate == Gate::Constant
            && self.power_word > 0.
        {
            return Err("Rapid travel with Marlin laser power enabled.".into());
        }
        let speed = if self.rapid {
            self.rapid_speed
        } else {
            self.feed
        };
        if speed <= 0. || !speed.is_finite() {
            return Err("Motion has no positive feed rate.".into());
        }
        let powered = !self.rapid
            && (self.gate != Gate::Off
                || self.flavor == Flavor::Smoothieware
                || self.model == ControllerModel::XToolD1);
        self.push(trace, line, distance * 60_000. / speed, powered)
    }
}

pub(super) const REPLAY_GAP: &str = "Cannot replay G-code";

fn unsupported(line: &str) -> String {
    format!(
        "unsupported: {REPLAY_GAP} ‘{}’.",
        line.chars().take(80).collect::<String>()
    )
}

// A G-code block can combine a distance mode, motion and power. A strict
// scanner keeps malformed numbers and unmodelled commands out of the trace.
#[derive(Default)]
pub(super) struct Block {
    empty: bool,
    pub(super) relative: Option<bool>,
    pub(super) units: Option<f64>,
    pub(super) action: Option<f64>,
    pub(super) axes: [Option<f64>; 4],
    pub(super) m: Option<f64>,
    pub(super) p: Option<f64>,
    pub(super) s: Option<f64>,
    pub(super) feed: Option<f64>,
}

impl Block {
    pub(super) fn parse(line: &str) -> Result<Self, String> {
        let mut block = Block {
            empty: true,
            ..Default::default()
        };
        let mut rest = line;
        while !rest.is_empty() {
            let letter = rest.as_bytes()[0].to_ascii_uppercase();
            if letter == b';' {
                break;
            }
            if letter == b'(' {
                rest = rest
                    .split_once(')')
                    .ok_or_else(|| unsupported(line))?
                    .1
                    .trim_start();
                continue;
            }
            if !letter.is_ascii_alphabetic() {
                return Err(unsupported(line));
            }
            rest = rest[1..].trim_start();
            let len = rest
                .bytes()
                .take_while(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
                .count();
            if letter == b'I' && len == 0 && matches!(block.m, Some(3. | 4. | 5.)) {
                continue;
            }
            let value = rest[..len]
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| unsupported(line))?;
            rest = rest[len..].trim_start();
            block.empty = false;
            let destination = match letter {
                b'G' if matches!(value, 90. | 91.) => {
                    block.relative = Some(value == 91.);
                    continue;
                }
                b'G' if matches!(value, 20. | 21.) => {
                    block.units = Some(if value == 20. { 25.4 } else { 1. });
                    continue;
                }
                b'G' if matches!(value, 0. | 1. | 4. | 92.) => &mut block.action,
                b'X' => &mut block.axes[0],
                b'Y' => &mut block.axes[1],
                b'Z' => &mut block.axes[2],
                b'A' => &mut block.axes[3],
                b'F' => &mut block.feed,
                b'M' => &mut block.m,
                b'S' => &mut block.s,
                b'P' => &mut block.p,
                b'D' if block.m == Some(500.) => continue,
                _ => return Err(unsupported(line)),
            };
            if destination.replace(value).is_some() {
                return Err(unsupported(line));
            }
        }
        Ok(block)
    }
}
