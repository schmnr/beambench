use super::{
    Card, CardBool, CardSlot, GetListState, GetPair, GridCorrection, Jump, Library, MIRROR_SLOT,
    MirrorList, checked, stage_interruptible_on_idle_card,
};
use crate::bsl::sdk::{slot_one_busy, windows::confirm_idle};
use std::time::{Duration, Instant};

/// Caller holds the initialized and acquired G3 card until cleanup completes.
pub(in crate::bsl) unsafe fn preview(
    lib: &Library,
    list: &MirrorList,
    grid: &GridCorrection,
    cancelled: &dyn Fn() -> bool,
) -> Result<crate::bsl::sdk::BoardStatus, String> {
    type Mode = unsafe extern "system" fn(u32, u32, bool) -> u32;
    unsafe {
        let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
        let gate = lib
            .get::<CardBool>(b"n_set_laser_control\0")
            .map_err(missing)?;
        let mode = lib.get::<Mode>(b"n_set_laser_mode\0").map_err(missing)?;
        let park = lib.get::<Jump>(b"n_goto_xy\0").map_err(missing)?;
        let execute = lib.get::<CardSlot>(b"n_execute_list\0").map_err(missing)?;
        let stop = lib.get::<Card>(b"n_stop_execution\0").map_err(missing)?;
        let state = lib
            .get::<GetListState>(b"n_read_status\0")
            .map_err(missing)?;
        let status = lib.get::<GetPair>(b"n_get_status\0").map_err(missing)?;
        if cancelled() {
            return confirm_idle(lib);
        }
        confirm_idle(lib)?;
        let inhibit = || checked("n_set_laser_control", gate(0, false));
        inhibit()?;
        let mut dispatched = false;
        let result = (|| {
            // F1 uses the same guide and scanner path for both G3 marking sources.
            checked("n_set_laser_mode (guide)", mode(0, 0, true))?;
            let continuation = list.preview_from_prior_corner();
            let mut correction = Some(grid);
            while !cancelled() {
                let batch = if correction.is_some() {
                    list
                } else {
                    &continuation
                };
                let staged =
                    stage_interruptible_on_idle_card(lib, batch, correction.take(), cancelled);
                let end = match staged {
                    Err(e)
                        if cancelled()
                            && e.starts_with("G3 list staging was interrupted.")
                            && !e.contains("also failed") =>
                    {
                        break;
                    }
                    result => result?,
                };
                if end == 0 {
                    return Err("The controller staged an empty G3 frame.".to_owned());
                }
                inhibit()?;
                if cancelled() {
                    break;
                }
                dispatched = true;
                checked("n_execute_list", execute(0, MIRROR_SLOT))?;
                let started = Instant::now();
                let mut saw_busy = false;
                loop {
                    if cancelled() {
                        return Ok(());
                    }
                    let mut bits = 0;
                    checked("n_read_status", state(0, &mut bits))?;
                    let active = slot_one_busy(bits)?;
                    let (mut word, mut position) = (0, 0);
                    checked("n_get_status", status(0, &mut word, &mut position))?;
                    if word & 2 == 0 {
                        return Err("G3 disconnected during framing.".into());
                    }
                    // In guide mode the execution counter can exceed the staged byte
                    // count. Check this batch's busy-to-idle transition and ready buffer.
                    saw_busy |= active;
                    if !active && saw_busy && word & 1 != 0 {
                        break;
                    }
                    if started.elapsed() > Duration::from_secs(8) {
                        return Err("The G3 frame batch did not finish.".into());
                    }
                    if !saw_busy && started.elapsed() > Duration::from_secs(1) {
                        return Err("The G3 did not acknowledge the frame.".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Ok(())
        })();
        let mut cleanup_errors = Vec::new();
        if let Err(e) = inhibit() {
            cleanup_errors.push(e);
        }
        if dispatched && let Err(e) = checked("n_stop_execution", stop(0)) {
            cleanup_errors.push(e);
        }
        let idle = confirm_idle(lib);
        if let Err(e) = idle {
            cleanup_errors.push(e);
        }
        if cleanup_errors.is_empty()
            && let Err(e) = checked("n_goto_xy (park)", park(0, 0., 0.))
        {
            cleanup_errors.push(e);
        }
        if let Err(e) = checked("n_set_laser_mode (leave guide)", mode(0, 0, false)) {
            cleanup_errors.push(e);
        }
        if let Err(e) = inhibit() {
            cleanup_errors.push(e);
        }
        if cleanup_errors.is_empty() {
            result?;
            return confirm_idle(lib);
        }
        let cause = result.err().unwrap_or_default();
        Err(format!(
            "{cause} G3 frame cleanup failed: {}",
            cleanup_errors.join(". ")
        ))
    }
}
