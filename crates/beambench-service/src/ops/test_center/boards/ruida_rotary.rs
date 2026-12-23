//! Exercise the real Ruida runtime against an isolated, in-memory controller.
use super::{MachineProfile, Trace};
use beambench_core::{RotaryType, RuidaRotaryAxis};
use beambench_ruida::{
    RDC6442S_ETHERNET_TARGET, RuidaCompiledJob, RuidaRotaryAxisChannel, RuidaRotaryReadback,
    RuidaRotarySettings, RuidaRuntime, RuidaRuntimeError, RuidaRuntimePhase,
    RuidaVirtualController, RuidaVirtualIo,
};
use std::f64::consts::PI;

pub(super) struct Rotary {
    pub anchor: (f64, f64),
    settings: RuidaRotaryReadback,
}

impl Rotary {
    // RD retains the surface Y coordinate even with the U port selected.
    // Estimate cumulative steps from the anchor to avoid rounding each segment.
    pub fn shaft_degrees(&self, y: f64) -> f64 {
        let steps = f64::from(self.settings.steps_per_rotation);
        let turns = (y - self.anchor.1) / (PI * self.settings.diameter_mm);
        (turns * steps).round() * 360. / steps
    }
}

fn failure(error: RuidaRuntimeError) -> String {
    format!("Virtual Ruida rotary: {error}")
}

fn requested_settings(profile: &MachineProfile) -> RuidaRotarySettings {
    RuidaRotarySettings {
        enabled: true,
        axis: match profile.ruida_rotary_axis {
            RuidaRotaryAxis::Y => RuidaRotaryAxisChannel::Y,
            RuidaRotaryAxis::U => RuidaRotaryAxisChannel::U,
        },
        steps_per_rotation: profile.ruida_rotary_steps_per_rotation,
        diameter_mm: match profile.rotary_type {
            RotaryType::Chuck => profile.rotary_object_diameter_mm,
            RotaryType::Roller => profile.rotary_roller_diameter_mm,
        },
    }
}

fn verify_settings(
    runtime: &mut RuidaRuntime<RuidaVirtualIo>,
    requested: RuidaRotarySettings,
) -> Result<RuidaRotaryReadback, String> {
    let applied = runtime.apply_rotary_settings(requested).map_err(failure)?;
    let settings = runtime.read_rotary_settings().map_err(failure)?;
    if applied != settings
        || !settings.enabled
        || settings.axis != requested.axis
        || settings.steps_per_rotation != requested.steps_per_rotation
        || (settings.diameter_mm - requested.diameter_mm).abs() > 0.000501
    {
        return Err("Virtual Ruida rotary EEPROM readback mismatch.".into());
    }
    Ok(settings)
}

pub(super) fn prepare(
    profile: &MachineProfile,
    (x, y): (f64, f64),
    job: &RuidaCompiledJob,
    trace: &mut Trace,
) -> Result<Rotary, String> {
    let target = RDC6442S_ETHERNET_TARGET.with_magic(profile.effective_ruida_magic_key());
    let mut board = RuidaVirtualController::for_target(target, "RDC6442S");
    let um = |mm: f64| (mm * 1000.).round() as i32;
    if ![x, y]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= f64::from(i32::MAX) / 1000.)
    {
        return Err("Invalid virtual Ruida head position.".into());
    }
    board.set_position_micrometres(um(x), um(y));
    let mut runtime = RuidaRuntime::new(
        RuidaVirtualIo::from_controller(board),
        Default::default(),
        Default::default(),
    )
    .map_err(failure)?;
    let start = runtime
        .connect()
        .map_err(failure)?
        .position_micrometres
        .ok_or("Could not read the virtual Ruida head position.")?;
    if (start.x, start.y) != (um(x), um(y)) {
        return Err("Virtual Ruida head position readback mismatch.".into());
    }
    let requested = requested_settings(profile);
    let settings = verify_settings(&mut runtime, requested)?;
    // The profile's reverse flag controls the manual test turn only.
    let reverse = profile.rotary_reverse_direction;
    let turn = runtime
        .rotary_test_turn_360(
            settings.axis,
            requested.diameter_mm,
            reverse,
            profile.max_speed_mm_min.clamp(60., 1200.),
        )
        .map_err(failure)?;
    let axis = settings.axis.jog_axis();
    let distance = um(PI * requested.diameter_mm) * if reverse { -1 } else { 1 };
    let board = runtime.io_mut().controller_mut();
    if turn.output_may_be_active
        || board.recorded_manual_moves() != [(axis, distance), (axis, -distance)]
        || !board.settle_manual_motion()
    {
        return Err("Virtual Ruida laser-off test turn failed.".into());
    }
    let idle = runtime.poll().map_err(failure)?;
    if idle.phase != RuidaRuntimePhase::Ready
        || idle.output_may_be_active
        || idle.position_micrometres != Some(start)
    {
        return Err("Virtual Ruida did not return to the initial position.".into());
    }
    let receipt = runtime.upload_job(job).map_err(failure)?;
    let file = runtime
        .io()
        .controller()
        .file(&receipt.file().name)
        .ok_or("Missing virtual Ruida upload.")?;
    if file.clear_bytes != job.clear_bytes {
        return Err("Virtual Ruida upload differs from the compiled RD job.".into());
    }

    trace.fidelity = format!("Ruida RD file replay · virtual {:?} rotary", settings.axis);
    trace.warnings.push(format!(
        "Virtual EEPROM readback: {:.3} mm, {} steps/rev. A estimates driven shaft angle from RD Y travel. Laser-off test turn {:+} µm and return. Reverse applies only to that turn.",
        settings.diameter_mm, settings.steps_per_rotation, distance
    ));
    Ok(Rotary {
        anchor: (f64::from(start.x) / 1000., f64::from(start.y) / 1000.),
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_ruida::{MEMORY_ROTATE_DIAMETER, MEMORY_ROTATE_PULSE, U_AXIS_CONTROL_ENABLE_BIT};

    #[test]
    fn switching_between_u_and_y_uses_verified_eeprom_values() {
        let mut runtime = RuidaRuntime::new(
            RuidaVirtualIo::default(),
            Default::default(),
            Default::default(),
        )
        .unwrap();
        runtime.connect().unwrap();
        for (axis, on_u) in [
            (RuidaRotaryAxisChannel::U, true),
            (RuidaRotaryAxisChannel::Y, false),
        ] {
            let requested = RuidaRotarySettings {
                enabled: true,
                axis,
                steps_per_rotation: 3_200,
                diameter_mm: 40.0004,
            };
            let settings = verify_settings(&mut runtime, requested).unwrap();
            let board = runtime.io().controller();
            assert_eq!(board.eeprom_register(MEMORY_ROTATE_DIAMETER), Some(40_000));
            assert_eq!(board.eeprom_register(MEMORY_ROTATE_PULSE), Some(3_200));
            assert_eq!(
                settings.u_axis_control_raw.unwrap() & U_AXIS_CONTROL_ENABLE_BIT != 0,
                on_u
            );
            // A 40 mm shaft advances one pulse every ~0.03927 mm.
            let rotary = Rotary {
                anchor: (0., 2.),
                settings,
            };
            assert_eq!(rotary.shaft_degrees(2.019), 0.);
            assert_eq!(rotary.shaft_degrees(2.020), 0.1125);
            runtime
                .io_mut()
                .controller_mut()
                .set_corrupt_next_eeprom_write(true);
            assert!(verify_settings(&mut runtime, requested).is_err());
        }
    }
}
