//! Offline replay of the commands produced by the installed machine compilers.
//! No connection or machine state is acquired, even when the app is connected.

use super::{Motion, Trace};
use crate::ops::machine;
use beambench_core::{MachineProfile, Project};
use beambench_planner::ExecutionPlan;

mod dsp;
mod galvo;
mod lihuiyu;
mod ruida_focus;
mod ruida_rotary;

/// These values are only applied to the fixture-owned copies. A rotary shaft
/// and a motorized focus lift share the same auxiliary output.
pub(super) fn configure_galvo_fixture(
    profile: &mut MachineProfile,
    project: &mut Project,
    id: &str,
) -> Result<(), String> {
    if id == "focus" && profile.relative_lift_blocked() {
        return Err("unsupported: Relative Z is blocked for this lift.".into());
    }
    let generic_z = profile.is_generic_galvo_z_profile();
    let calibrated_lift = profile.focus_step_pulses_per_mm().is_some();
    let settings = profile
        .galvo
        .as_mut()
        .ok_or("unsupported: No galvo field configured.")?;
    match id {
        "focus" => {
            if !generic_z && !calibrated_lift {
                return Err("unsupported: This lift requires a calibrated pulse scale.".into());
            }
            profile.rotary_enabled = false;
            settings.z_axis.enabled = generic_z;
            let layer = project.layers.first_mut().ok_or("Missing fixture layer.")?;
            layer.global_passes = 2;
            layer.focus_step_mm = 0.5;
            let entry = layer.primary_entry_mut();
            entry.z_step_per_pass_mm = 0.;
            entry
                .vector_settings
                .as_mut()
                .ok_or("Missing fixture vector settings.")?
                .passes = 1;
        }
        "rotary" => {
            settings.z_axis.enabled = false;
            profile.rotary_enabled = true;
            profile.rotary_type = beambench_core::RotaryType::Chuck;
            profile.rotary_object_diameter_mm = 100. / std::f64::consts::PI;
            profile.galvo_rotary_steps_per_rotation = Some(3200.);
            profile.galvo_rotary_strip_width_mm =
                Some((settings.field_width_mm.min(settings.field_height_mm) * 0.04).min(5.));
            profile.galvo_rotary_run_whole_shapes = false;
            profile.galvo_rotary_overlap_mm = 0.;
        }
        _ => return Err("Unknown virtual galvo axis fixture.".into()),
    }
    Ok(())
}

pub(super) fn compile(
    driver: &str,
    profile: &MachineProfile,
    project: &Project,
    plan: &ExecutionPlan,
    virtual_head: Option<(f64, f64)>,
) -> Result<Trace, String> {
    if !plan.failed_entries.is_empty() {
        return Err("The plan contains failed operations.".into());
    }
    match driver {
        "jcz" => galvo::jcz(profile, project, plan),
        "bsl" => galvo::bsl(profile, project, plan),
        "ruida" => dsp::ruida(profile, project, plan, virtual_head),
        "lihuiyu" => lihuiyu::compile(profile, project, plan),
        "trocen" | "topwisdom" | "hpgl" => dsp::offline(driver, profile, project, plan),
        _ => Err(format!("unsupported: No virtual board for {driver}.")),
    }
}

/// Position is always the previous *decoded* endpoint, including axis-only
/// steps. Durations use commanded feed and exclude acceleration.
#[derive(Default)]
struct Head {
    x: f64,
    y: f64,
    z: f64,
    a: f64,
}

impl Head {
    fn line(
        &mut self,
        trace: &mut Trace,
        point: (f64, f64),
        power: f64,
        speed: f64,
        command: &str,
    ) -> Result<(), String> {
        let length = (point.0 - self.x).hypot(point.1 - self.y);
        (self.x, self.y) = point;
        let ms = if speed > 0.0 {
            length * 1000.0 / speed
        } else {
            0.0
        };
        self.emit(trace, power, ms, command)
    }

    fn emit(&self, trace: &mut Trace, power: f64, ms: f64, command: &str) -> Result<(), String> {
        trace.push(Motion {
            x: self.x,
            y: self.y,
            z: self.z,
            a: self.a,
            ms,
            power,
            command: command.into(),
        })
    }
}

#[cfg(test)]
mod tests;
