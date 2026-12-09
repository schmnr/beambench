use super::{
    Card, CardBool, CardSlot, GetListState, GetPair, GridCorrection, Library, MIRROR_SLOT,
    MirrorList, checked, stage_interruptible_on_idle_card,
};
use crate::bsl::{
    progress::{ListProgress, StatusHistory},
    sdk::{ListState, MirrorRunResult},
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(10);

/// Acquire board zero, prepare a new list with output disabled, and run it exactly once.
///
/// # Safety
/// The library must implement the Windows x64 LCS2 ABI, be initialized, and refer
/// to the intended controller for the entire call. This command moves the mirrors.
pub unsafe fn run_calibrated_once(
    lib: &Library,
    list: &MirrorList,
    correction: &GridCorrection,
    cancelled: &AtomicBool,
) -> Result<MirrorRunResult, String> {
    let setup = correction.for_list(list)?;
    // The scanner's starting point is unknown. Only the distances between commanded
    // destinations contribute to the minimum. Allow a full field diagonal to reach the first.
    let distance: f64 = list
        .points
        .windows(2)
        .map(|p| p[0].distance_to(&p[1]))
        .sum();
    let duration = |mm| {
        Duration::try_from_secs_f64(mm / list.speed_mm_s)
            .map_err(|_| "The mirror path duration is outside the supported range.")
    };
    let minimum = duration(distance)?;
    let timeout = duration(distance + setup.work_area_mm * std::f64::consts::SQRT_2)?
        .checked_add(Duration::from_secs(4))
        .ok_or("The mirror run timeout is out of range.")?;
    let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
    unsafe {
        let acquire = lib.get::<Card>(b"acquire_card\0").map_err(missing)?;
        let release = lib.get::<Card>(b"release_card\0").map_err(missing)?;
        let execute = lib.get::<CardSlot>(b"n_execute_list\0").map_err(missing)?;
        let stop = lib.get::<Card>(b"n_stop_execution\0").map_err(missing)?;
        let control = lib
            .get::<CardBool>(b"n_set_laser_control\0")
            .map_err(missing)?;
        let state = lib
            .get::<GetListState>(b"n_read_status\0")
            .map_err(missing)?;
        let status = lib.get::<GetPair>(b"n_get_status\0").map_err(missing)?;
        let sample = || -> Result<(u32, bool, u32), String> {
            let (mut bits, mut word, mut pos) = (0, 0, 0);
            checked("n_read_status", state(0, &mut bits))?;
            checked("n_get_status", status(0, &mut word, &mut pos))?;
            if word & 2 == 0 {
                return Err("The G3 disconnected during the mirror test.".into());
            }
            Ok((bits, word & 1 != 0, pos))
        };

        checked("acquire_card", acquire(0))?;
        let run = (|| {
            if cancelled.load(Ordering::Relaxed) {
                return Err("Cancelled before staging the G3 frame.".into());
            }
            let end = stage_interruptible_on_idle_card(lib, list, Some(correction), &|| {
                cancelled.load(Ordering::Acquire)
            })?;
            // Reassert output disable after scanner setup. Never execute a slot
            // supplied by a caller or left over from an earlier staging session.
            checked("n_set_laser_control", control(0, false))?;
            let baseline = sample()?;
            if !baseline.1 || ListState::from_word(baseline.0) != ListState::Idle {
                return Err("The G3 left idle before the mirror run.".into());
            }
            let started = Instant::now();
            if cancelled.load(Ordering::Relaxed) {
                return Err("Cancelled before executing the G3 frame.".into());
            }
            let mut history = StatusHistory::default();
            history.record(Duration::ZERO, baseline);
            let result = checked("n_execute_list", execute(0, MIRROR_SLOT)).and_then(|()| {
                let mut progress = ListProgress::new(end);
                loop {
                    if cancelled.load(Ordering::Relaxed) { return Err("G3 mirror run cancelled.".into()); }
                    let (bits, ready, pos) = sample()?;
                    let elapsed = started.elapsed();
                    history.record(elapsed, (bits, ready, pos));
                    if elapsed >= timeout {
                        return Err("The G3 did not confirm mirror-list completion before the timeout.".into());
                    }
                    if progress.finished(bits, ready, pos)? {
                        if progress.intermediate.is_none() {
                            return Err(format!("Unconfirmed G3 mirror execution: position {pos}/{end}, intermediate position None."));
                        }
                        if elapsed < minimum.saturating_sub(POLL * 2) {
                            return Err(format!("The G3 finished the mirror list earlier than the commanded travel allows ({} ms).", elapsed.as_millis()));
                        }
                        return Ok(MirrorRunResult { slot: MIRROR_SLOT, elapsed_ms: elapsed.as_millis(), minimum_travel_ms: minimum.as_millis(), executed_through: pos });
                    }
                    std::thread::sleep(POLL);
                }
            });
            if let Err(error) = result {
                // A transport error on execute can occur after the device accepted it.
                // Stop once and verify idle while the card is still held.
                let mut stop_readings = StatusHistory::default();
                let recovery = checked("n_stop_execution", stop(0)).and_then(|()| {
                    let until = Instant::now() + Duration::from_secs(1);
                    loop {
                        let (bits, ready, position) = sample()?;
                        stop_readings.record(started.elapsed(), (bits, ready, position));
                        if ready && ListState::from_word(bits) == ListState::Idle {
                            return Ok(());
                        }
                        if Instant::now() >= until {
                            return Err("The G3 did not report idle after stop.".into());
                        }
                        std::thread::sleep(POLL);
                    }
                });
                let stopped = match recovery {
                    Ok(()) => "The stop request was accepted and the G3 reported idle.".to_owned(),
                    Err(stop_error) => format!("G3 stop unconfirmed: {stop_error}"),
                };
                let after_stop = if stop_readings.is_empty() {
                    "No status sample returned after the stop request.".to_owned()
                } else {
                    format!(
                        "Readings after the stop request: {}.",
                        stop_readings.describe()
                    )
                };
                return Err(format!(
                    "{error} {stopped} Staged through {end} (slot {MIRROR_SLOT} write position). Travel after the first jump is {distance:.3} mm at {:.3} mm/s (minimum {} ms). Readings before the stop request: {}. {after_stop}",
                    list.speed_mm_s,
                    minimum.as_millis(),
                    history.describe(),
                ));
            }
            result
        })();
        let released = checked("release_card", release(0));
        match (run, released) {
            (result, Ok(())) => result,
            (Ok(_), Err(e)) => Err(format!(
                "Mirror list completed, but card release failed: {e}"
            )),
            (Err(error), Err(e)) => Err(format!("{error} Card release also failed: {e}")),
        }
    }
}
