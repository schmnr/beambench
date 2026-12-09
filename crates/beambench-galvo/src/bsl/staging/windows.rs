//! Stage one compiled G3 group on an already acquired card.
pub(in crate::bsl) mod oscillator;
mod sequence;
use super::CalibratedList;
use crate::bsl::{
    calibration::windows::prepare_grid,
    mark_list::windows::{ListBoundary, bind_writer},
    mirror::MIRROR_SLOT,
    sdk::{ports::bind_outputs, success},
    source::windows::{SourceReadback, ready, select_with_output_disabled},
};
use libloading::os::windows::Library;
pub use sequence::run_marking_with_progress;
pub use sequence::{
    CompletedGroup, SequenceOutcome, run_diode_marking_groups, run_groups_with_output_disabled,
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct StagedList {
    pub slot: u32,
    pub last_write_position: u32,
    pub instructions: usize,
    pub selector: SourceReadback,
}

/// Stages one calibrated group with output disabled and verifies the sealed
/// slot, its write pointer, the selector and the controller's idle state.
/// A failure invalidates the slot, even if its partial contents were sealed.
///
/// # Safety
/// The caller must own initialized and acquired LCS2 Windows x64 card zero
/// exclusively through cleanup, ensure no external job start, and have checked
/// all machine-specific parameters for this controller. This function leaves a
/// marking-capable list on the board. Its receipt does not authorize execution.
pub unsafe fn stage_on_idle_card(
    lib: &Library,
    list: &CalibratedList<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<StagedList, String> {
    unsafe { stage_list(lib, list, cancelled, None, None) }
}

unsafe fn stage_list(
    lib: &Library,
    list: &CalibratedList<'_>,
    cancelled: &dyn Fn() -> bool,
    oscillator: Option<&oscillator::FiberOscillator>,
    end_marker: Option<unsafe extern "system" fn(u32) -> u32>,
) -> Result<StagedList, String> {
    type Delay = unsafe extern "system" fn(u32, bool, i32, i32, f64) -> u32;
    type Pointer = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> u32;
    type Gate = unsafe extern "system" fn(u32, bool) -> u32;
    let check = || {
        if cancelled() {
            Err("G3 marking list staging was interrupted.".to_owned())
        } else {
            Ok(())
        }
    };
    check()?;
    unsafe {
        let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
        let delay = lib.get::<Delay>(b"n_set_delay_mode\0").map_err(missing)?;
        let pointer = lib
            .get::<Pointer>(b"n_get_list_pointer\0")
            .map_err(missing)?;
        let gate = lib.get::<Gate>(b"n_set_laser_control\0").map_err(missing)?;
        let outputs = bind_outputs(lib)?;
        let apply_grid = prepare_grid(lib, list.grid)?;
        let write = bind_writer(lib, 0, list.calls)?;
        let selector = select_with_output_disabled(lib, list.source, cancelled)?;
        let inhibit = || success("n_set_laser_control", gate(0, false));
        let result = (|| {
            apply_grid(&check)?;
            check()?;
            let mode = list.delay;
            success(
                "n_set_delay_mode",
                delay(
                    0,
                    mode.variable_polygon_delay,
                    mode.min_jump_delay_us.into(),
                    mode.max_jump_delay_us.into(),
                    mode.jump_length_limit_mm,
                ),
            )?;
            inhibit()?;
            ready(lib)?;
            let verify_outputs = || {
                let actual = outputs()?;
                if actual != selector.output_after {
                    return Err(format!(
                        "G3 outputs changed after source selection: expected {:#010x}, read {actual:#010x}.",
                        selector.output_after
                    ));
                }
                Ok(())
            };
            verify_outputs()?;
            let mut position_before_seal = 0;
            write(cancelled, &mut |at| {
                if let (ListBoundary::BeforeSeal, Some(append)) = (at, end_marker) {
                    success("n_inc_mark_count", append(0))?;
                }
                let (mut slot, mut position) = (0, 0);
                success("n_get_list_pointer", pointer(0, &mut slot, &mut position))?;
                if slot != MIRROR_SLOT {
                    return Err(format!(
                        "The controller reported unexpected list {slot} during G3 staging."
                    ));
                }
                match at {
                    ListBoundary::Opened if position != 0 => {
                        return Err("The G3 list did not open at position zero.".into());
                    }
                    ListBoundary::Opened => {
                        if let Some(oscillator) = oscillator {
                            oscillator.queue_start()?;
                        }
                    }
                    ListBoundary::BeforeSeal if position == 0 => {
                        return Err("The G3 list write pointer did not advance.".into());
                    }
                    ListBoundary::BeforeSeal => position_before_seal = position,
                    ListBoundary::Sealed if position != position_before_seal => {
                        return Err(
                            "The sealed G3 list position differs from the final write.".into()
                        );
                    }
                    _ => {}
                }
                Ok(())
            })?;
            ready(lib)?;
            verify_outputs()?;
            check()?;
            Ok(StagedList {
                slot: MIRROR_SLOT,
                last_write_position: position_before_seal,
                instructions: list.calls.len(),
                selector,
            })
        })();
        match result {
            Ok(receipt) => Ok(receipt),
            Err(error) => match inhibit() {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!(
                    "{error} Disabling output during cleanup also failed: {cleanup}"
                )),
            },
        }
    }
}
