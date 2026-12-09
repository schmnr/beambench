//! Submit calibrated lists in order under a single card acquisition.
use super::{StagedList, oscillator::FiberOscillator, stage_list};
use crate::bsl::{
    cover::DoorInput,
    sdk::{
        execution::{Completion, MarkingOutput, SlotExecutor},
        ports::{bind_inputs, bind_mark_count, bind_outputs},
        windows::{bind_controller_fingerprint, with_acquired_card},
    },
    source::windows::ready,
    staging::CalibratedList,
};
use libloading::os::windows::Library;
use serde::Serialize;
use std::time::Duration;

#[derive(Debug, Serialize)]
pub struct CompletedGroup {
    pub staged: StagedList,
    pub executed_through: u32,
    pub first_busy_ms: u128,
    pub elapsed_ms: u128,
}

pub enum SequenceOutcome {
    Completed(Vec<CompletedGroup>),
    Stopped(String),
}

impl SequenceOutcome {
    pub(crate) fn completed(self) -> Result<Vec<CompletedGroup>, String> {
        match self {
            Self::Completed(groups) => Ok(groups),
            Self::Stopped(message) => Err(message),
        }
    }
}

/// Stage each group afresh with the gate disabled, execute it once, and wait
/// for its confirmed completion before changing the source or reusing slot 1.
/// Check the door input before setup and again on each execution poll.
/// A cancellation or error ends the sequence without staging subsequent groups.
///
/// # Safety
/// The caller must provide an initialized x64 LCS2 runtime for the intended
/// card, a prevalidated single-focus job and exclusive control of external
/// starts. These are marking instructions and this operation commands motion.
/// Only the recording SDK has been commissioned for this path. Any hardware
/// test requires independent prevention of optical emission.
pub unsafe fn run_groups_with_output_disabled(
    lib: &Library,
    groups: &[CalibratedList<'_>],
    cover: &DoorInput,
    group_timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<CompletedGroup>, String> {
    unsafe {
        run_groups(
            lib,
            groups,
            cover,
            group_timeout,
            cancelled,
            None,
            None,
            &|| {},
            &|_| {},
        )
    }?
    .completed()
}

/// Execute prepared PWM diode marking lists. The output gate opens only for
/// execution of a sealed list and is inhibited before the next group.
///
/// # Safety
/// This can emit optical power on hardware. The caller must own the intended
/// initialized card exclusively, validate job settings, focus and calibration,
/// prevent external starts, and have operator authorization for emission.
/// This backend has been exercised only on a recording SDK.
pub unsafe fn run_diode_marking_groups(
    lib: &Library,
    groups: &[CalibratedList<'_>],
    cover: &DoorInput,
    group_timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<CompletedGroup>, String> {
    unsafe {
        run_marking_with_progress(
            lib,
            groups,
            None,
            cover,
            group_timeout,
            cancelled,
            &|| {},
            &|_| {},
        )
    }?
    .completed()
}

/// Run a commissioned source sequence while retaining exclusive card ownership.
/// # Safety
/// The card, profile, work area and operator authorization requirements of
/// [run_diode_marking_groups] also apply to fiber jobs.
#[expect(
    clippy::too_many_arguments,
    reason = "Keep the controller settings and execution callbacks explicit at the SDK boundary."
)]
pub unsafe fn run_marking_with_progress(
    lib: &Library,
    groups: &[CalibratedList<'_>],
    fiber_start_us: Option<u16>,
    cover: &DoorInput,
    group_timeout: Duration,
    cancelled: &dyn Fn() -> bool,
    on_busy: &dyn Fn(),
    on_group: &dyn Fn(usize),
) -> Result<SequenceOutcome, String> {
    crate::bsl::staging::validate_marking_job(groups, fiber_start_us)?;
    unsafe {
        let gate = *lib
            .get(b"n_set_laser_control\0")
            .map_err(|e| format!("Incompatible LCS2 SDK: {e}"))?;
        run_groups(
            lib,
            groups,
            cover,
            group_timeout,
            cancelled,
            Some(gate),
            fiber_start_us,
            on_busy,
            on_group,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Keep the controller settings and execution callbacks explicit at the SDK boundary."
)]
unsafe fn run_groups(
    lib: &Library,
    groups: &[CalibratedList<'_>],
    cover: &DoorInput,
    group_timeout: Duration,
    cancelled: &dyn Fn() -> bool,
    marking_gate: Option<crate::bsl::sdk::execution::OutputGate>,
    fiber_start_us: Option<u16>,
    on_busy: &dyn Fn(),
    on_group: &dyn Fn(usize),
) -> Result<SequenceOutcome, String> {
    if groups.is_empty() || group_timeout.is_zero() {
        return Err("A G3 sequence requires a group and a positive timeout.".into());
    }
    if cancelled() {
        return Ok(SequenceOutcome::Stopped(
            "G3 job cancelled before acquiring the card.".into(),
        ));
    }
    unsafe {
        let executor = SlotExecutor::bind(lib)?;
        let marker = if let Some(gate) = marking_gate {
            let append = *lib
                .get::<unsafe extern "system" fn(u32) -> u32>(b"n_inc_mark_count\0")
                .map_err(|e| format!("Incompatible LCS2 SDK: {e}"))?;
            Some((gate, append, bind_mark_count(lib)?))
        } else {
            None
        };
        let oscillator = fiber_start_us
            .map(|delay| FiberOscillator::bind(lib, delay))
            .transpose()?;
        let outputs = bind_outputs(lib)?;
        let inputs = bind_inputs(lib)?;
        let identify = bind_controller_fingerprint(lib)?;
        let check_board = || {
            if identify()? != cover.controller_sha256 {
                return Err("The G3 controller differs from preflight.".to_owned());
            }
            Ok(())
        };
        let check_cover = || {
            if !cover.matches_input(inputs()?) {
                return Err(format!(
                    "G3 cover input IN{} is at its blocking level.",
                    cover.input_bit + 1
                ));
            }
            Ok(())
        };
        let mut completed = Vec::with_capacity(groups.len());
        let mut stopped = None;
        let result = with_acquired_card(lib, || {
            for (index, group) in groups.iter().enumerate() {
                let run = (|| {
                    check_board()?;
                    check_cover()?;
                    let staged = stage_list(
                        lib,
                        group,
                        cancelled,
                        oscillator.as_ref(),
                        marker.as_ref().map(|m| m.1),
                    )?;
                    // The write pointer counts staged records. The final list command
                    // provides a separate acknowledgement that execution reached the end.
                    let completion = marker.as_ref().map(|(gate, _, read_count)| {
                        let expected = read_count()?.wrapping_add(1);
                        let confirm = move || {
                            let actual = read_count()?;
                            if actual != expected {
                                return Err(format!("G3 end-of-list acknowledgement missing (mark count {actual}, expected {expected})."));
                            }
                            Ok(true)
                        };
                        Ok::<_, String>((*gate, confirm))
                    }).transpose()?;
                    check_board()?;
                    let port = group.source.output();
                    let verify_selector = || {
                        let actual = outputs()?;
                        if actual & port.mask != port.value {
                            return Err(format!(
                                "G3 source selector OUT{} expected {}, read {}.",
                                port.output_bit + 1,
                                if port.value == 0 { "low" } else { "high" },
                                if actual & port.mask == 0 {
                                    "low"
                                } else {
                                    "high"
                                },
                            ));
                        }
                        Ok(())
                    };
                    let outcome = executor.run(
                        staged.last_write_position,
                        Duration::ZERO,
                        group_timeout,
                        cancelled,
                        on_busy,
                        &[&check_cover, &verify_selector],
                        completion.as_ref().map(|(gate, confirm)| MarkingOutput {
                            gate: *gate,
                            confirm_end: confirm,
                        }),
                    );
                    // Even an unacknowledged execute can have started the oscillator.
                    // Keep the card until a separate, output-inhibited off list finishes.
                    if let Some(oscillator) = &oscillator {
                        let cleanup = check_board().and_then(|()| oscillator.shutdown(lib));
                        if let Err(off) = cleanup {
                            let cause = outcome.err().map(|e| format!("{e} ")).unwrap_or_default();
                            return Err(format!(
                                "{cause}Fiber oscillator shutdown unconfirmed: {off}"
                            ));
                        }
                    }
                    let (position, first_busy_ms, elapsed_ms) = match outcome? {
                        Completion::Finished {
                            position,
                            first_busy_ms,
                            elapsed_ms,
                        } => (position, first_busy_ms, elapsed_ms),
                        Completion::Stopped {
                            stop_to_idle_ms, ..
                        } => {
                            stopped = Some(format!(
                                "Execution stopped. The controller confirmed idle {stop_to_idle_ms} ms after the stop command."
                            ));
                            return Ok(None);
                        }
                    };
                    ready(lib)?;
                    check_board()?;
                    check_cover()?;
                    let actual = outputs()?;
                    if actual != staged.selector.output_after {
                        return Err(format!(
                            "Outputs changed during G3 list execution: expected {:#010x}, read {actual:#010x}.",
                            staged.selector.output_after
                        ));
                    }
                    Ok(Some(CompletedGroup {
                        staged,
                        executed_through: position,
                        first_busy_ms,
                        elapsed_ms,
                    }))
                })();
                let Some(group) =
                    run.map_err(|error: String| format!("G3 group {}: {error}", index + 1))?
                else {
                    break;
                };
                on_group(group.staged.instructions);
                completed.push(group);
                if cancelled() && completed.len() < groups.len() {
                    stopped = Some("G3 job cancelled after list completion.".into());
                    break;
                }
            }
            Ok(())
        });
        match result {
            Ok(()) => Ok(match stopped {
                Some(reason) => SequenceOutcome::Stopped(format!(
                    "{reason} Completion confirmed for {} of {} G3 groups.",
                    completed.len(),
                    groups.len()
                )),
                None => SequenceOutcome::Completed(completed),
            }),
            Err(error) => Err(format!(
                "{error} Completion confirmed for {} of {} G3 groups.",
                completed.len(),
                groups.len()
            )),
        }
    }
}
