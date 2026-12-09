//! Execute a freshly sealed slot 1 while the caller retains the acquired G3 card.
use super::{success, windows::confirm_idle};
use crate::bsl::{
    mirror::MIRROR_SLOT,
    progress::{ListProgress, StatusHistory},
};
use libloading::os::windows::Library;
use std::time::{Duration, Instant};

pub(in crate::bsl) type OutputGate = unsafe extern "system" fn(u32, bool) -> u32;

pub(in crate::bsl) struct MarkingOutput<'a> {
    pub gate: OutputGate,
    pub confirm_end: &'a dyn Fn() -> Result<bool, String>,
}

type Card = unsafe extern "system" fn(u32) -> u32;
type Execute = unsafe extern "system" fn(u32, u32) -> u32;
type ReadList = unsafe extern "system" fn(u32, *mut u32) -> u32;
type GetStatus = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> u32;

pub(in crate::bsl) enum Completion {
    Finished {
        first_busy_ms: u128,
        elapsed_ms: u128,
        position: u32,
    },
    Stopped {
        first_busy_ms: Option<u128>,
        elapsed_ms: u128,
        stop_to_idle_ms: u128,
    },
}

pub(in crate::bsl) struct SlotExecutor<'a> {
    lib: &'a Library,
    execute: Execute,
    stop: Card,
    list_status: ReadList,
    board_status: GetStatus,
}

impl<'a> SlotExecutor<'a> {
    /// Resolve execution and recovery before any controller setup.
    /// The caller supplies the initialized LCS2 x64 library for the acquired card.
    pub(in crate::bsl) unsafe fn bind(lib: &'a Library) -> Result<Self, String> {
        let missing = |e: libloading::Error| format!("Incompatible LCS2 SDK: {e}");
        unsafe {
            Ok(Self {
                lib,
                execute: *lib.get(b"n_execute_list\0").map_err(missing)?,
                stop: *lib.get(b"n_stop_execution\0").map_err(missing)?,
                list_status: *lib.get(b"n_read_status\0").map_err(missing)?,
                board_status: *lib.get(b"n_get_status\0").map_err(missing)?,
            })
        }
    }

    fn sample(&self, cancelled: &dyn Fn() -> bool) -> Result<Option<(u32, bool, u32)>, String> {
        let (mut bits, mut word, mut position) = (0, 0, 0);
        unsafe {
            success("n_read_status", (self.list_status)(0, &mut bits))?;
            if cancelled() {
                return Ok(None);
            }
            success(
                "n_get_status",
                (self.board_status)(0, &mut word, &mut position),
            )?;
        }
        if word & 2 == 0 {
            return Err("The G3 disconnected during list execution.".into());
        }
        Ok(Some((bits, word & 1 != 0, position)))
    }

    fn stop_and_confirm(&self) -> Result<Duration, String> {
        let requested = Instant::now();
        unsafe { success("n_stop_execution", (self.stop)(0))? };
        confirm_idle(self.lib)?;
        Ok(requested.elapsed())
    }

    /// The caller must have written this exact list, verified its sealed position
    /// and checked idle under uninterrupted ownership. A failed execute may have
    /// reached the controller. Stop and check idle before returning that error.
    /// Verify group-specific conditions before dispatch and on every status poll.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the controller settings and execution callbacks explicit at the SDK boundary."
    )]
    pub(in crate::bsl) fn run(
        &self,
        end: u32,
        minimum: Duration,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        on_busy: &dyn Fn(),
        checks: &[&dyn Fn() -> Result<(), String>],
        marking: Option<MarkingOutput<'_>>,
    ) -> Result<Completion, String> {
        if end == 0 || timeout.is_zero() || minimum > timeout {
            return Err("Invalid G3 list position or execution time bounds.".into());
        }
        // A cancellation may be a one-shot notification. Return its result
        // directly and never consume it just to skip one peripheral read.
        let permitted = || -> Result<bool, String> {
            for check in checks {
                if cancelled() {
                    return Ok(false);
                }
                check()?;
            }
            Ok(!cancelled())
        };
        if !permitted()? {
            return Err("G3 list cancelled before execution.".into());
        }
        let started = Instant::now();
        let mut progress = ListProgress::new(end);
        let mut history = StatusHistory::default();
        let mut first_busy = None;
        let set_output = |enabled| match &marking {
            Some(output) => unsafe { success("n_set_laser_control", (output.gate)(0, enabled)) },
            None => Ok(()),
        };
        let mut execute = || {
            if marking.is_some() {
                set_output(true)?;
                if !permitted()? {
                    return Ok(None);
                }
            }
            unsafe { success("n_execute_list", (self.execute)(0, MIRROR_SLOT))? };
            loop {
                if cancelled() {
                    return Ok(None);
                }
                let Some((bits, ready, position)) = self.sample(cancelled)? else {
                    return Ok(None);
                };
                let sampled = started.elapsed();
                history.record(sampled, (bits, ready, position));
                let finished = match &marking {
                    Some(output) => {
                        progress.finished_with(bits, ready, position, |_| (output.confirm_end)())?
                    }
                    None => progress.finished(bits, ready, position)?,
                };
                if progress.buffer_was_busy() && first_busy.is_none() {
                    first_busy = Some(sampled.as_millis());
                    on_busy();
                }
                if !permitted()? {
                    return Ok(None);
                }
                let elapsed = started.elapsed();
                if elapsed >= timeout {
                    return Err(format!(
                        "G3 busy-to-idle completion was unconfirmed (first busy in ms: {first_busy:?})."
                    ));
                }
                if finished && let Some(first_busy_ms) = first_busy {
                    if sampled < minimum {
                        return Err(format!(
                            "Unconfirmed G3 execution: the list finished in {} ms, below the {} ms minimum.",
                            sampled.as_millis(),
                            minimum.as_millis()
                        ));
                    }
                    return Ok(Some(Completion::Finished {
                        first_busy_ms,
                        elapsed_ms: elapsed.as_millis(),
                        position,
                    }));
                }
                let poll_ms = if first_busy.is_none() { 3 } else { 10 };
                std::thread::sleep(Duration::from_millis(poll_ms));
            }
        };
        let run = if marking.is_some() {
            // A caller-supplied cancellation or monitoring callback can unwind.
            // Keep card ownership long enough to inhibit and stop the list.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(execute))
                .unwrap_or_else(|_| Err("G3 marking monitor panicked.".into()))
        } else {
            execute()
        };
        // An enable or execute call can take effect even if its acknowledgement
        // is lost. Inhibit before waiting for a stop or releasing the card.
        let run = match (run, set_output(false)) {
            (result, Ok(())) => result,
            (result, Err(inhibit)) => {
                let cause = result.err().map(|e| format!("{e} ")).unwrap_or_default();
                Err(format!("{cause}Output shutdown unconfirmed: {inhibit}"))
            }
        };
        match run {
            Ok(Some(completion)) => Ok(completion),
            Ok(None) => {
                let stop_to_idle = self
                    .stop_and_confirm()
                    .map_err(|error| format!("G3 stop unconfirmed: {error}"))?;
                Ok(Completion::Stopped {
                    first_busy_ms: first_busy,
                    elapsed_ms: started.elapsed().as_millis(),
                    stop_to_idle_ms: stop_to_idle.as_millis(),
                })
            }
            Err(mut error) => {
                let stopped = self.stop_and_confirm();
                if let Err(inhibit) = set_output(false) {
                    error.push_str(&format!(
                        " Output shutdown after Stop unconfirmed: {inhibit}."
                    ));
                }
                if !history.is_empty() {
                    error.push_str(&format!(" G3 status readings: {}.", history.describe()));
                }
                match stopped {
                    Ok(_) => Err(format!(
                        "{error} The stop request was accepted and the G3 reported idle."
                    )),
                    Err(stop_error) => Err(format!("{error} Stop unconfirmed: {stop_error}")),
                }
            }
        }
    }
}
