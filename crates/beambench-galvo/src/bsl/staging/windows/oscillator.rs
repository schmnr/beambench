//! Job-level MOPA startup and output-inhibited shutdown for the G3.
use crate::bsl::{
    mirror::MIRROR_SLOT,
    sdk::{
        ListState,
        ports::bind_mark_count,
        success,
        windows::{confirm_idle, read},
    },
    source::windows::ready,
};
use libloading::os::windows::Library;
use std::time::{Duration, Instant};

type Card = unsafe extern "system" fn(u32) -> u32;
type Pair = unsafe extern "system" fn(u32, u32) -> u32;
type Pointer = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> u32;

pub(super) struct FiberOscillator {
    delay_us: u16,
    on: Pair,
    off: Pair,
    gate: unsafe extern "system" fn(u32, bool) -> u32,
    open: Pair,
    seal: Card,
    append_marker: Card,
    execute: Pair,
    stop: Card,
    pointer: Pointer,
}

impl FiberOscillator {
    pub(super) unsafe fn bind(lib: &Library, delay_us: u16) -> Result<Self, String> {
        let missing = |e| format!("Incompatible G3 fiber SDK: {e}");
        unsafe {
            Ok(Self {
                delay_us,
                on: *lib.get(b"n_enable_laser\0").map_err(missing)?,
                off: *lib.get(b"n_disable_laser\0").map_err(missing)?,
                gate: *lib.get(b"n_set_laser_control\0").map_err(missing)?,
                open: *lib.get(b"n_set_start_list\0").map_err(missing)?,
                seal: *lib.get(b"n_set_end_of_list\0").map_err(missing)?,
                append_marker: *lib.get(b"n_inc_mark_count\0").map_err(missing)?,
                execute: *lib.get(b"n_execute_list\0").map_err(missing)?,
                stop: *lib.get(b"n_stop_execution\0").map_err(missing)?,
                pointer: *lib.get(b"n_get_list_pointer\0").map_err(missing)?,
            })
        }
    }

    pub(super) fn queue_start(&self) -> Result<(), String> {
        unsafe {
            success(
                "queue fiber oscillator startup",
                (self.on)(0, self.delay_us.into()),
            )
        }
    }

    fn position(&self) -> Result<u32, String> {
        let (mut slot, mut pos) = (0, 0);
        unsafe {
            success(
                "read shutdown list pointer",
                (self.pointer)(0, &mut slot, &mut pos),
            )?;
        }
        if slot != MIRROR_SLOT {
            return Err("Unexpected shutdown list slot.".into());
        }
        Ok(pos)
    }

    pub(super) fn shutdown(&self, lib: &Library) -> Result<(), String> {
        unsafe {
            let inhibit = || success("inhibit fiber output", (self.gate)(0, false));
            let run: Result<(), String> = (|| {
                inhibit()?;
                ready(lib)?;
                let count = bind_mark_count(lib)?;
                let expected = count()?.wrapping_add(1);
                success("open fiber shutdown list", (self.open)(0, MIRROR_SLOT))?;
                let queued = (|| {
                    if self.position()? != 0 {
                        return Err("Fiber shutdown list did not open empty.".to_owned());
                    }
                    success("queue fiber oscillator shutdown", (self.off)(0, 0))?;
                    success(
                        "append fiber shutdown acknowledgement",
                        (self.append_marker)(0),
                    )?;
                    self.position()
                })();
                let sealed = success("seal fiber shutdown list", (self.seal)(0));
                let end = queued?;
                sealed?;
                if end == 0 || self.position()? != end {
                    return Err("Fiber shutdown list could not be verified.".into());
                }
                ready(lib)?;
                success(
                    "execute fiber shutdown list",
                    (self.execute)(0, MIRROR_SLOT),
                )?;
                // This list can finish between polls. Its trailing counter increment
                // distinguishes it from the preceding artwork even in that case.
                let deadline = Instant::now() + Duration::from_secs(1);
                loop {
                    let board = read(lib)?;
                    if !board.connected {
                        return Err("G3 disconnected during fiber shutdown.".into());
                    }
                    if board.cache_ready
                        && board.list_state == Some(ListState::Idle)
                        && count()? == expected
                    {
                        return Ok(());
                    }
                    if Instant::now() >= deadline {
                        return Err("Missing fiber shutdown acknowledgement.".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })();
            if let Err(mut error) = run {
                let inhibited = inhibit();
                let stopped = success("stop fiber shutdown list", (self.stop)(0))
                    .and_then(|()| confirm_idle(lib));
                if let Err(e) = inhibited {
                    error.push_str(&format!(" Output inhibit unconfirmed: {e}."));
                }
                if let Err(e) = stopped {
                    error.push_str(&format!(" Stop unconfirmed: {e}."));
                }
                return Err(error);
            }
            Ok(())
        }
    }
}

/// Retry only the inhibited off list after the owning worker has released the card.
pub(in crate::bsl) unsafe fn recover(lib: &Library) -> Result<(), String> {
    unsafe { FiberOscillator::bind(lib, 0)? }.shutdown(lib)
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires an idle physical G3 and the installed Windows SDK"]
    fn physical_g3_acknowledges_an_output_inhibited_off_only_list() {
        use crate::bsl::{sdk::windows, source::windows::ready};
        assert_eq!(
            std::env::var("BEAMBENCH_G3_OFF_ONLY_TEST").as_deref(),
            Ok("1")
        );
        windows::try_with_board_at(None, |lib| {
            windows::with_acquired_card(lib, || {
                ready(lib)?;
                unsafe {
                    super::recover(lib)?;
                }
                ready(lib)
            })
        })
        .unwrap()
        .expect("the G3 SDK is busy");
    }
}
