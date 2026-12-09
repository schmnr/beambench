use super::{Ordering, SessionState, WaitOwner, sdk};
use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::{camera::g3_height, machine::active_profile};
use crate::runtime::MachineSessionHandle;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

// Each reference row is captured on this machine after factory autofocus for that source.
// Working in differences cancels the offset between raw camera rows and the factory software's height readout.
#[derive(Deserialize)]
struct Calibration {
    controller_port: String,
    table_sha256: String,
    height_increases_up: bool,
    source_rows_px: BTreeMap<String, f64>,
    #[serde(default)]
    compact_pilots: BTreeMap<String, g3_height::compact::CompactReference>,
}

#[derive(Debug, Serialize)]
pub struct FocusResult {
    pub moves: u32,
    pub travel_mm: f64,
    pub residual_mm: f64,
}

fn converge(
    target: f64,
    max_step_mm: f64,
    mut measure: impl FnMut() -> Result<f64, String>,
    mut adjust: impl FnMut(f64) -> Result<(), String>,
) -> Result<FocusResult, String> {
    const TOLERANCE_MM: f64 = 0.25;
    let mut error = target - measure()?;
    let initial = error;
    let mut travel = 0.;
    let mut moves = 0;
    loop {
        if !error.is_finite() {
            return Err("Invalid G3 focus measurement.".into());
        }
        if error.abs() <= TOLERANCE_MM {
            let check = target - measure()?;
            if check.abs() <= TOLERANCE_MM {
                return Ok(FocusResult {
                    moves,
                    travel_mm: travel,
                    residual_mm: check,
                });
            }
            return Err("The G3 focus reading changed during final verification.".into());
        }
        let limit = if moves == 0 { 0.5 } else { max_step_mm };
        let delta = error.clamp(-limit, limit);
        if travel + delta.abs() > initial.abs() + 1.0 || moves >= 150 {
            return Err("The lift did not converge within the measured focus correction.".into());
        }
        adjust(delta)?;
        travel += delta.abs();
        moves += 1;
        let next = target - measure()?;
        let projected = |residual: f64| (error - residual) * delta.signum();
        let minimum = delta.abs() * 0.2;
        let maximum = delta.abs() * 1.8 + 0.2;
        let observed = projected(next);
        // Near focus, a fraction of a camera pixel can mask a small lift step.
        // Verify at rest before deciding. Never issue another move on weak feedback.
        if (0.0..minimum).contains(&observed) && next.abs() <= TOLERANCE_MM {
            let check = target - measure()?;
            if check.abs() <= TOLERANCE_MM && (0.0..=maximum).contains(&projected(check)) {
                return Ok(FocusResult {
                    moves,
                    travel_mm: travel,
                    residual_mm: check,
                });
            }
            return Err("The G3 focus reading changed during final verification.".into());
        }
        if !(minimum..=maximum).contains(&observed) {
            return Err(format!(
                "Camera feedback did not confirm a {delta:.2} mm lift step (focus error {error:.2} to {next:.2} mm)."
            ));
        }
        error = next;
    }
}

pub fn autofocus_g3(
    ctx: &ServiceContext,
    source: &str,
    generation: u64,
) -> ServiceResult<FocusResult> {
    let profile = active_profile(ctx)?;
    let galvo = profile
        .galvo
        .as_ref()
        .filter(|g| {
            profile.firmware_type == "bsl"
                && !profile.rotary_enabled
                && g.sources.iter().any(|s| s.id == source)
        })
        .ok_or_else(|| {
            ServiceError::invalid_state("Select a flat G3 profile and its focus source.")
        })?;
    let (axis, half_mm) = galvo
        .g3_z_axis_index
        .zip(galvo.g3_lift_half_mm_pulses)
        .filter(|(i, p)| *i <= 1 && (1..=6400).contains(&p.unsigned_abs()))
        .ok_or_else(|| ServiceError::invalid_state("This profile has no calibrated G3 lift."))?;
    let camera = profile.selected_camera_id.as_deref().unwrap_or("");
    let index = camera
        .strip_prefix("camera-native:")
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or_else(|| ServiceError::invalid_state("Select the G3 camera before autofocus."))?;
    let dir = crate::persist::config_dir()
        .ok_or_else(|| ServiceError::invalid_state("Missing configuration directory."))?
        .join("camera-calibrations")
        .join(profile.id.to_string());
    let read_error = |e| {
        ServiceError::invalid_state(format!("Cannot load this G3's autofocus calibration: {e}"))
    };
    let config: Calibration = serde_json::from_slice(
        &std::fs::read(dir.join(format!("g3-{index}-focus.json"))).map_err(read_error)?,
    )
    .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    let table_path = dir.join(format!("g3-{index}-height.cfg"));
    let bytes = std::fs::read(&table_path).map_err(read_error)?;
    if format!("{:x}", Sha256::digest(&bytes)) != config.table_sha256 {
        return Err(ServiceError::invalid_state(
            "The G3 height table differs from its focus reference.",
        ));
    }
    let table = String::from_utf8(bytes).map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    let row = config.source_rows_px.get(source).ok_or_else(|| {
        ServiceError::invalid_state("No verified focus reference for this source.")
    })?;
    let target = g3_height::lookup_height(&table, *row).map_err(ServiceError::invalid_input)?;
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    {
        let mut guard = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The G3 is busy."))?;
        let Some(MachineSessionHandle::Bsl(board)) = guard.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect the G3 before autofocus.",
            ));
        };
        board.reap_wait();
        if board.state().0 != SessionState::Ready
            || board.marking_started
            || board.port_path != config.controller_port
        {
            return Err(ServiceError::invalid_state(
                "Autofocus requires the idle G3 associated with this calibration.",
            ));
        }
        board.cover_trial = None;
        board.previous_inputs = None;
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: None,
            busy: Arc::new(AtomicBool::new(true)),
        });
    }
    let stopped = std::cell::Cell::new(false);
    let cancelled = || {
        if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            stopped.set(true);
        }
        stopped.get()
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.shutting_down.load(Ordering::Acquire)
    };
    let check = || -> Result<(), String> {
        if cancelled() {
            return Err("G3 autofocus stopped.".into());
        }
        let current = active_profile(ctx).map_err(String::from)?;
        if current.id != profile.id
            || current.selected_camera_id != profile.selected_camera_id
            || current.galvo != profile.galvo
            || current.rotary_enabled
        {
            return Err("The G3 profile changed during autofocus.".into());
        }
        Ok(())
    };
    let sample_axes = || -> Result<[u32; 2], String> {
        let reading = sdk::read_axis_counters(Some(&config.controller_port), Some(axis))?;
        if reading.axes.iter().any(|a| !a.stopped) {
            return Err("G3 axis movement during focus measurement.".into());
        }
        Ok([reading.axes[0].position_word, reading.axes[1].position_word])
    };
    let sampled = std::cell::Cell::new(None);
    let compact_locked = std::cell::Cell::new(false);
    let measure = || {
        check()?;
        let before =
            sample_axes().map_err(|e| format!("Reading axes before the focus image: {e}"))?;
        // Camera access can block in Windows. This thread owns no controller and
        // cannot move it if Stop or disconnect occurs while waiting for a frame.
        let (tx, rx) = mpsc::sync_channel(1);
        let id = camera.to_owned();
        std::thread::spawn(move || {
            let _ = tx.send(beambench_camera::capture_g3_focus_image(&id));
        });
        let deadline = Instant::now() + Duration::from_secs(25);
        let frame = loop {
            if cancelled() {
                return Err("G3 autofocus stopped.".into());
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(frame) => break frame?,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
                _ => return Err("Timed out reading the G3 focus camera.".into()),
            }
        };
        let compact_error = match config.compact_pilots.get(source) {
            Some(reference) => reference.height_error(&table, &frame)?,
            None => None,
        };
        let height = match compact_error {
            Some(error) => {
                compact_locked.set(true);
                target - error
            }
            None if compact_locked.get() => {
                return Err(
                    "Lost the calibrated red and blue focus spots on the workpiece.".into(),
                );
            }
            None => {
                g3_height::spot::locate_spot(&table, &frame)?
                    .calibration
                    .table_height_mm
            }
        };
        check()?;
        if sample_axes().map_err(|e| format!("Checking the axes after the focus image: {e}"))?
            != before
        {
            return Err("The lift moved while capturing the G3 focus image.".into());
        }
        sampled.set(Some(before));
        Ok(height)
    };
    let adjust = |delta: f64| {
        check()?;
        if sampled.take() != Some(sample_axes()?) {
            return Err("The lift changed after the G3 focus measurement.".into());
        }
        let signed = if config.height_increases_up {
            delta
        } else {
            -delta
        };
        let pulses = (signed * 2. * f64::from(half_mm)).round() as i32;
        sdk::step_lift_at(&config.controller_port, axis, pulses, &cancelled)
            .map_err(|e| format!("G3 focus lift step ({pulses} pulses): {e}"))?;
        Ok(())
    };
    let max_step_mm = (3200. / f64::from(half_mm.unsigned_abs())).min(2.);
    let result = converge(target, max_step_mm, measure, adjust);
    drop(release);
    result.map_err(ServiceError::machine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn checks_direction_then_closes_the_loop_in_both_directions() {
        for start in [53.0, 131.5] {
            let height = Cell::new(start);
            let mut steps = Vec::new();
            let report = converge(
                92.04,
                2.,
                || Ok(height.get()),
                |delta| {
                    steps.push(delta);
                    height.set(height.get() + delta);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(steps[0].abs(), 0.5);
            assert!(steps.iter().all(|s| s.abs() <= 2.0));
            assert!(report.residual_mm.abs() <= 0.25);
            assert_eq!(report.moves as usize, steps.len());
        }
    }

    #[test]
    fn never_retries_a_stalled_reversed_or_unobserved_move() {
        for next in [130., 130.5, f64::NAN] {
            let mut frames = [130., next].into_iter();
            let mut moves = 0;
            assert!(
                converge(
                    100.,
                    2.,
                    || Ok(frames.next().unwrap()),
                    |_| {
                        moves += 1;
                        Ok(())
                    }
                )
                .is_err()
            );
            assert_eq!(moves, 1);
        }
        let mut frames = [Ok(130.), Err("Spot lost.".into())].into_iter();
        assert_eq!(
            converge(100., 2., || frames.next().unwrap(), |_| Ok(())).unwrap_err(),
            "Spot lost."
        );
    }

    #[test]
    fn verifies_small_final_corrections_at_rest() {
        let mut readings = [0.26, 0.23, 0.21].into_iter();
        let result = converge(0., 1., || Ok(readings.next().unwrap()), |_| Ok(())).unwrap();
        assert_eq!(result.moves, 1);
        assert_eq!(result.residual_mm, -0.21);

        let mut readings = [0.26, 0.23, 0.28].into_iter();
        let mut moves = 0;
        let failed = converge(
            0.,
            1.,
            || Ok(readings.next().unwrap()),
            |_| {
                moves += 1;
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert_eq!(moves, 1);
    }

    #[test]
    fn requires_two_final_readings_and_handles_stop() {
        let mut frames = [91.95, 92.08].into_iter();
        assert_eq!(
            converge(92., 2., || Ok(frames.next().unwrap()), |_| panic!())
                .unwrap()
                .moves,
            0
        );
        let mut frames = [92., 93.].into_iter();
        assert!(converge(92., 2., || Ok(frames.next().unwrap()), |_| panic!()).is_err());
        assert!(converge(92., 2., || Ok(97.), |_| Err("Stopped".into())).is_err());
    }
}
