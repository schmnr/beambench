//! Bind the list-writing subset of the Windows x64 LCS2 ABI. There is no
//! board discovery, output gate, source selection or execution entry point here.
use super::ListCall;
use crate::bsl::sdk::success;
use libloading::os::windows::Library;

/// Write one prepared list. A rejected instruction, cancellation, or failed
/// seal invalidates the list. The caller must replace the slot before reuse.
///
/// # Safety
/// The library must implement the pinned LCS2 x64 ABI. The caller owns an
/// initialized, idle card, has disabled marking output, and has validated all
/// list arguments for that card. Ownership must extend through cleanup.
pub unsafe fn write_list(
    library: &Library,
    card: u32,
    calls: &[ListCall],
    cancelled: impl Fn() -> bool,
) -> Result<(), String> {
    unsafe { bind_writer(library, card, calls)?(&cancelled, &mut |_| Ok(())) }
}

#[derive(Debug, Copy, Clone)]
pub(in crate::bsl) enum ListBoundary {
    Opened,
    BeforeSeal,
    Sealed,
}

/// Bind and validate the entire writer before any controller setup is applied.
/// Safety requirements are the same as for write_list.
#[expect(
    clippy::type_complexity,
    reason = "The bound callbacks retain the lifetime of the loaded SDK."
)]
pub(in crate::bsl) unsafe fn bind_writer<'a>(
    library: &'a Library,
    card: u32,
    calls: &'a [ListCall],
) -> Result<
    impl FnOnce(
        &dyn Fn() -> bool,
        &mut dyn FnMut(ListBoundary) -> Result<(), String>,
    ) -> Result<(), String>
    + 'a,
    String,
> {
    use ListCall::*;
    let [NSetStartList { slot }, body @ .., NSetEndOfList] = calls else {
        return Err("A G3 marking list requires an opening slot and a final seal.".into());
    };
    if body
        .iter()
        .any(|call| matches!(call, NSetStartList { .. } | NSetEndOfList))
    {
        return Err("A G3 marking list contains an unexpected slot boundary.".into());
    }
    type Word = unsafe extern "system" fn(u32, u32) -> u32;
    type Speed = unsafe extern "system" fn(u32, f64) -> u32;
    type Point = unsafe extern "system" fn(u32, f64, f64) -> u32;
    type Delays = unsafe extern "system" fn(u32, i32, i32) -> u32;
    type Pulses = unsafe extern "system" fn(u32, f64, f64, u16) -> u32;
    type Power = unsafe extern "system" fn(u32, u8) -> u32;
    type Seal = unsafe extern "system" fn(u32) -> u32;
    let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
    unsafe {
        // Bind every export before touching the slot. A missing symbol must
        // never leave a partially initialized list behind.
        let begin = library
            .get::<Word>(b"n_set_start_list\0")
            .map_err(missing)?;
        let pulses = library
            .get::<Pulses>(b"n_set_laser_pulses\0")
            .map_err(missing)?;
        let power = library
            .get::<Power>(b"n_set_laser_power\0")
            .map_err(missing)?;
        let jump_speed = library
            .get::<Speed>(b"n_set_jump_speed\0")
            .map_err(missing)?;
        let mark_speed = library
            .get::<Speed>(b"n_set_mark_speed\0")
            .map_err(missing)?;
        let laser_delays = library
            .get::<Delays>(b"n_set_laser_delays\0")
            .map_err(missing)?;
        let scanner_delays = library
            .get::<Delays>(b"n_set_scanner_delays\0")
            .map_err(missing)?;
        let jump = library.get::<Point>(b"n_jump_abs\0").map_err(missing)?;
        let wait = library.get::<Word>(b"n_long_delay\0").map_err(missing)?;
        let mark = library.get::<Point>(b"n_mark_abs\0").map_err(missing)?;
        let seal = library
            .get::<Seal>(b"n_set_end_of_list\0")
            .map_err(missing)?;
        Ok(
            move |cancelled: &dyn Fn() -> bool,
                  observe: &mut dyn FnMut(ListBoundary) -> Result<(), String>| {
                let check = || {
                    if cancelled() {
                        Err("G3 marking list writing was interrupted.".to_owned())
                    } else {
                        Ok(())
                    }
                };
                check()?;
                success("n_set_start_list", begin(card, *slot))?;
                let result = observe(ListBoundary::Opened).and_then(|()| {
                    body.iter()
                        .try_for_each(|call| {
                            check()?;
                            let (name, code) = match *call {
                                NSetLaserPulses {
                                    period_us,
                                    pulse_length_us,
                                    mopa_width_ns,
                                } => (
                                    "n_set_laser_pulses",
                                    pulses(card, period_us, pulse_length_us, mopa_width_ns),
                                ),
                                NSetLaserPower { percent } => {
                                    ("n_set_laser_power", power(card, percent))
                                }
                                NSetJumpSpeed { mm_per_second } => {
                                    ("n_set_jump_speed", jump_speed(card, mm_per_second))
                                }
                                NSetMarkSpeed { mm_per_second } => {
                                    ("n_set_mark_speed", mark_speed(card, mm_per_second))
                                }
                                NSetLaserDelays { on_us, off_us } => {
                                    ("n_set_laser_delays", laser_delays(card, on_us, off_us))
                                }
                                NSetScannerDelays {
                                    mark_us,
                                    polygon_us,
                                } => (
                                    "n_set_scanner_delays",
                                    scanner_delays(card, mark_us, polygon_us),
                                ),
                                NJumpAbs { x_mm, y_mm } => ("n_jump_abs", jump(card, x_mm, y_mm)),
                                NLongDelay { microseconds } => {
                                    ("n_long_delay", wait(card, microseconds))
                                }
                                NMarkAbs { x_mm, y_mm } => ("n_mark_abs", mark(card, x_mm, y_mm)),
                                NSetStartList { .. } | NSetEndOfList => {
                                    unreachable!("validated list boundaries")
                                }
                            };
                            success(name, code)
                        })
                        .and_then(|()| check())
                        .and_then(|()| observe(ListBoundary::BeforeSeal))
                });
                let closed = success("n_set_end_of_list", seal(card));
                match (result, closed) {
                    (Err(write), Err(close)) => Err(format!(
                        "{write} Closing the partial list also failed: {close}"
                    )),
                    (Err(write), _) => Err(write),
                    (Ok(()), close) => close
                        .and_then(|()| observe(ListBoundary::Sealed))
                        .and_then(|()| check()),
                }
            },
        )
    }
}
