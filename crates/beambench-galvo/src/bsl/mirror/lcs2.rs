//! Windows x64 binding for staging a mirror list in an already-owned LCS2 session.
use super::{MIRROR_SLOT, MirrorCall, MirrorList};
use crate::bsl::calibration::GridCorrection;
use crate::bsl::sdk::{ListState, success as checked};
use libloading::os::windows::Library;

mod preview;
pub(in crate::bsl) use preview::preview;
mod run;
pub use run::run_calibrated_once;

type Card = unsafe extern "system" fn(u32) -> u32;
type CardBool = unsafe extern "system" fn(u32, bool) -> u32;
type CardSlot = unsafe extern "system" fn(u32, u32) -> u32;
type Speed = unsafe extern "system" fn(u32, f64) -> u32;
type Jump = unsafe extern "system" fn(u32, f64, f64) -> u32;
type GetListState = unsafe extern "system" fn(u32, *mut u32) -> u32;
type GetPair = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> u32;

/// Prepare temporary list 1 and return its last confirmed write position. On failure
/// the slot may contain a partial list. Only a successful result can be used by a
/// subsequent executor, within the same exclusively owned board session.
///
/// # Safety
/// `lib` must implement the Windows x64 LCS2 ABI in lcsApi.h, be initialized,
/// and exclusively own the intended board at index 0 for this entire operation.
/// This function can change board state. It has no execute or optical-enable binding.
pub unsafe fn stage_on_idle_card(lib: &Library, list: &MirrorList) -> Result<u32, String> {
    unsafe { stage_interruptible_on_idle_card(lib, list, None, &|| false) }
}

/// Stage the list with the selected source's verified grid correction.
/// The SDK accepts a UTF-8 path, so retain a private copy of the verified bytes
/// for the duration of setup and staging.
///
/// # Safety
/// The exclusive session and ABI requirements of `stage_on_idle_card` apply.
pub unsafe fn stage_calibrated_on_idle_card(
    lib: &Library,
    list: &MirrorList,
    correction: &GridCorrection,
) -> Result<u32, String> {
    unsafe { stage_interruptible_on_idle_card(lib, list, Some(correction), &|| false) }
}

/// If interrupted after opening the list, close it and return an error. A
/// partial list never becomes an execution receipt.
///
/// # Safety
/// The caller must satisfy the exclusive session and ABI requirements of
/// `stage_on_idle_card` throughout staging and cleanup.
pub unsafe fn stage_interruptible_on_idle_card(
    lib: &Library,
    list: &MirrorList,
    correction: Option<&GridCorrection>,
    cancelled: &dyn Fn() -> bool,
) -> Result<u32, String> {
    const CARD: u32 = 0;
    let check_cancelled = |confirmed_moves: usize, position: u32| {
        if cancelled() {
            let mut message = "G3 list staging was interrupted.".to_owned();
            if confirmed_moves > 0 {
                message.push_str(&format!(
                    " Confirmed {confirmed_moves} mirror moves through write position {position}."
                ));
            }
            Err(message)
        } else {
            Ok(())
        }
    };
    check_cancelled(0, 0)?;
    if let Some(grid) = correction {
        grid.for_list(list)?;
    }
    // Resolve every symbol before the first SDK call. Types follow lcsApi.h at
    // flux3dp/swiftray dbe1054fdce0e4382218e6fab29d2b36b25f5770.
    unsafe {
        let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
        let status = lib.get::<GetPair>(b"n_get_status\0").map_err(missing)?;
        let state = lib
            .get::<GetListState>(b"n_read_status\0")
            .map_err(missing)?;
        let pointer = lib
            .get::<GetPair>(b"n_get_list_pointer\0")
            .map_err(missing)?;
        let control = lib
            .get::<CardBool>(b"n_set_laser_control\0")
            .map_err(missing)?;
        let begin = lib
            .get::<CardSlot>(b"n_set_start_list\0")
            .map_err(missing)?;
        let speed = lib.get::<Speed>(b"n_set_jump_speed\0").map_err(missing)?;
        let jump = lib.get::<Jump>(b"n_jump_abs\0").map_err(missing)?;
        let end = lib.get::<Card>(b"n_set_end_of_list\0").map_err(missing)?;
        let grid = correction
            .map(|grid| crate::bsl::calibration::windows::prepare_grid(lib, grid))
            .transpose()?;
        let check_idle = || -> Result<(), String> {
            let (mut word, mut pos, mut activity) = (0, 0, 0);
            checked("n_get_status", status(CARD, &mut word, &mut pos))?;
            checked("n_read_status", state(CARD, &mut activity))?;
            if word & 3 != 3 || ListState::from_word(activity) != ListState::Idle {
                return Err(
                    "The controller must be connected with a ready buffer and idle lists.".into(),
                );
            }
            Ok(())
        };
        let write_position = || {
            let (mut slot, mut pos) = (0, 0);
            checked("n_get_list_pointer", pointer(CARD, &mut slot, &mut pos))?;
            if slot != MIRROR_SLOT {
                return Err(format!("The SDK selected unexpected list {slot}."));
            }
            Ok(pos)
        };
        check_idle()?;
        let mut last_pos = 0;
        let mut confirmed_moves = 0;
        list.stage(|op| {
            // MirrorList always closes an opened list, including on interruption.
            if !matches!(op, MirrorCall::EndList) {
                check_cancelled(confirmed_moves, last_pos)?;
            }
            match op {
                MirrorCall::DisableOutput => {
                    checked("n_set_laser_control", control(CARD, false))?;
                    if let Some(apply_grid) = &grid {
                        apply_grid(&|| check_cancelled(0, 0))?;
                        check_idle()?;
                    }
                    return Ok(());
                }
                MirrorCall::BeginList => return checked("n_set_start_list", begin(CARD, MIRROR_SLOT)),
                MirrorCall::SetJumpSpeed { mm_per_second } => {
                    if write_position()? != 0 {
                        return Err("The mirror list did not start at position zero.".into());
                    }
                    checked("n_set_jump_speed", speed(CARD, mm_per_second))?;
                    // The G3 accepts speed settings without advancing the list write
                    // position. Use the reported position as the first jump's baseline.
                    last_pos = write_position()?;
                    return Ok(());
                }
                MirrorCall::JumpAbsolute { x_mm, y_mm } => {
                    checked("n_jump_abs", jump(CARD, x_mm, y_mm))?
                }
                MirrorCall::EndList => return checked("n_set_end_of_list", end(CARD)),
            }
            let pos = write_position()?;
            // The G3 stages an explicit initial (0,0) without advancing from
            // zero. Keep the command because the physical starting point is
            // unknown. All subsequent distinct destinations must advance.
            let initial_center = confirmed_moves == 0 && pos == 0 && last_pos == 0
                && matches!(op, MirrorCall::JumpAbsolute { x_mm: 0.0, y_mm: 0.0 });
            if pos <= last_pos && !initial_center {
                return Err(format!("The mirror list write pointer did not advance after {op:?}: {last_pos} to {pos}."));
            }
            last_pos = pos;
            confirmed_moves += 1;
            Ok(())
        })?;
        // The pinned G3 runtime keeps its write position readable after sealing.
        // A different slot or endpoint cannot confirm the list we just staged.
        let sealed_pos = write_position()?;
        if sealed_pos != last_pos {
            return Err(format!(
                "The sealed G3 mirror list ends at {sealed_pos}, but its last confirmed write was {last_pos}."
            ));
        }
        check_idle()?;
        check_cancelled(confirmed_moves, sealed_pos)?;
        Ok(sealed_pos)
    }
}
