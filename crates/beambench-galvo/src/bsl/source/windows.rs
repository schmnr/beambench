//! Output-inhibited G3 source setup on an exclusively owned LCS2 card.
use super::SourceSetup;
use crate::bsl::sdk::{ListState, ports::bind_outputs, success, windows::read};
use libloading::os::windows::Library;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct SourceReadback {
    pub output_before: u32,
    pub output_after: u32,
}

pub(in crate::bsl) fn ready(lib: &Library) -> Result<(), String> {
    let board = read(lib)?;
    if board.connected && board.cache_ready && board.list_state == Some(ListState::Idle) {
        Ok(())
    } else {
        Err("G3 setup requires a connected, ready and idle board.".into())
    }
}

/// Apply the saved mode and selector, then read the electrical port levels.
/// The caller must abandon setup on failure. The previous mode is unknown.
///
/// # Safety
/// The library must implement the Windows x64 LCS2 ABI. The caller exclusively
/// owns initialized and acquired card 0 throughout setup and cleanup, and has
/// verified that the profile and selector belong to that machine.
pub unsafe fn select_with_output_disabled(
    library: &Library,
    setup: SourceSetup,
    cancelled: impl Fn() -> bool,
) -> Result<SourceReadback, String> {
    type Gate = unsafe extern "system" fn(u32, bool) -> u32;
    type Mode = unsafe extern "system" fn(u32, u32, bool) -> u32;
    type MaskedWrite = unsafe extern "system" fn(u32, u32, u32) -> u32;
    let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
    let check_ready = || {
        if cancelled() {
            return Err("G3 source selection was interrupted.".to_owned());
        }
        ready(library)
    };
    unsafe {
        let gate = library
            .get::<Gate>(b"n_set_laser_control\0")
            .map_err(missing)?;
        let mode = library
            .get::<Mode>(b"n_set_laser_mode\0")
            .map_err(missing)?;
        let write = library
            .get::<MaskedWrite>(b"n_write_io_port_mask\0")
            .map_err(missing)?;
        let outputs = bind_outputs(library)?;
        let inhibit = || success("n_set_laser_control", gate(0, false));
        check_ready()?;
        let output_before = outputs()?;
        let result = (|| {
            inhibit()?;
            check_ready()?;
            success("n_set_laser_mode", mode(0, setup.mode, false))?;
            inhibit()?;
            check_ready()?;
            let port = setup.output;
            if port.is_switched() {
                success("n_write_io_port_mask", write(0, port.value, port.mask))?;
            }
            let output_after = outputs()?;
            let expected = (output_before & !port.mask) | port.value;
            if output_after != expected {
                return Err(format!(
                    "G3 selector readback was {output_after:#010x}, expected {expected:#010x}."
                ));
            }
            check_ready()?;
            Ok(SourceReadback {
                output_before,
                output_after,
            })
        })();
        match result {
            Ok(readback) => Ok(readback),
            Err(error) => match inhibit() {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!(
                    "{error} Disabling output during cleanup also failed: {cleanup}"
                )),
            },
        }
    }
}
