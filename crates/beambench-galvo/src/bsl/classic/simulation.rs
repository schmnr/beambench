//! Counterexamples to inferring a safe stop from USB traffic. The simulated
//! queue and electrical states are assumptions, never derived from a reply.
use super::{Family, Replay, Report};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Channels {
    modulation: bool,
    oscillator: bool,
    amplifier: bool,
}

impl Channels {
    const OFF: Self = Self {
        modulation: false,
        oscillator: false,
        amplifier: false,
    };
    const ON: Self = Self {
        modulation: true,
        oscillator: true,
        amplifier: true,
    };

    // Partly latched channels cannot establish a source state.
    fn enabled(self) -> Option<bool> {
        match self {
            Self::ON => Some(true),
            Self::OFF => Some(false),
            _ => None,
        }
    }
}

#[derive(Serialize)]
pub struct Scenario {
    pattern: &'static str,
    assumption: &'static str,
    shutdown_write_failed: bool,
    channels_at_cancel_return: Channels,
    source_enabled_at_cancel_return: Option<bool>,
    remaining_moves_executed: usize,
    marks_after_cancel: usize,
    source_enabled_at_end: Option<bool>,
    observation: Report,
    #[serde(skip_serializing_if = "Option::is_none")]
    after_reconnect: Option<Report>,
}

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Disconnect,
    Reconnect,
    DelayedReceipt,
    TruncatedReceipt,
    StalePoll,
    StaleEcho,
    Restart,
    ShutdownFailed,
}

#[derive(Clone, Copy)]
enum Queue {
    Discard,
    Continue,
    ResumeLater,
}

/// Interrupt a three-mark list after the first mark. The first four cases
/// have identical replies despite different motion and channel outcomes.
pub fn simulate() -> Vec<Scenario> {
    use Channels as C;
    use Queue::*;
    let cases = [
        (
            "Queue discarded and source inhibited",
            Discard,
            C::OFF,
            Fault::None,
        ),
        (
            "Queue discarded with source latched",
            Discard,
            C::ON,
            Fault::None,
        ),
        (
            "Queued motion retained with source inhibited",
            Continue,
            C::OFF,
            Fault::None,
        ),
        ("Echo only, queue continues", Continue, C::ON, Fault::None),
        (
            "Disconnect before echo, queue continues",
            Continue,
            C::ON,
            Fault::Disconnect,
        ),
        (
            "Oscillator remains enabled",
            Discard,
            C {
                oscillator: true,
                ..C::OFF
            },
            Fault::None,
        ),
        (
            "Amplifier remains enabled",
            Discard,
            C {
                amplifier: true,
                ..C::OFF
            },
            Fault::None,
        ),
        (
            "Modulation remains latched",
            Discard,
            C {
                modulation: true,
                ..C::OFF
            },
            Fault::None,
        ),
        (
            "Shutdown writes fail after echo",
            Continue,
            C::OFF,
            Fault::ShutdownFailed,
        ),
        (
            "Retained motion restarts after a nonbusy poll",
            ResumeLater,
            C::OFF,
            Fault::Restart,
        ),
        (
            "Reconnect reports nonbusy while outputs remain latched",
            Continue,
            C::ON,
            Fault::Reconnect,
        ),
        (
            "Late receipt after a timeout",
            Continue,
            C::ON,
            Fault::DelayedReceipt,
        ),
        (
            "Truncated receipt",
            Continue,
            C::ON,
            Fault::TruncatedReceipt,
        ),
        (
            "Missed status followed by a stale reply",
            Continue,
            C::ON,
            Fault::StalePoll,
        ),
        (
            "Stale echo after a repeated request",
            Continue,
            C::ON,
            Fault::StaleEcho,
        ),
    ];
    [Family::Ga60, Family::M4]
        .into_iter()
        .flat_map(|family| {
            cases.map(|(label, queue, channels, fault)| {
                scenario(family, label, queue, channels, fault)
            })
        })
        .collect()
}

const POLL: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const STOP: [u8; 12] = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn scenario(
    family: Family,
    assumption: &'static str,
    queue: Queue,
    channels: Channels,
    fault: Fault,
) -> Scenario {
    let (pattern, tail, busy, nonbusy, version) = match family {
        Family::Ga60 => ("GA60", 12, 0x0e, 0x26, [5, 0x12, 8, 0x0d]),
        Family::M4 => ("M4", 3, 0x4e, 0x66, [5, 5, 0x7c, 0x0d]),
    };
    let status = |flags, phase| [1, 1, flags, 0, phase, 0, 189, 0, tail, 0, 0, 0];
    let mut replay = Replay::default();
    let mut list = [[0; 12]; 5];
    for (record, op) in list.iter_mut().zip([0x43, 0x43, 0x43, 0x80, 0x41]) {
        record[..2].copy_from_slice(&[2, op]);
    }
    replay.observe(0, 2, list.as_flattened());
    let receipt = [0, 3, 0, 30, 0, 0, 189, 0, tail, 0, 0, 0];
    let t = if fault == Fault::DelayedReceipt {
        super::PAIR_US + 1
    } else {
        50
    };
    let len = if fault == Fault::TruncatedReceipt {
        8
    } else {
        12
    };
    replay.observe(t, 0x84, &receipt[..len]);
    replay.observe(t + 100, 6, &POLL);
    replay.observe(t + 200, 0x88, &status(busy, 0x43));
    replay.observe(t + 300, 6, &STOP);
    let mut after_reconnect = None;
    if fault == Fault::Reconnect {
        // A new connection gets its own evidence. It cannot settle a stop
        // from the old connection or release its simulated channel latches.
        let mut next = Replay::default();
        next.observe(0, 6, &[1, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut reply = [1, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        reply[2..6].copy_from_slice(&version);
        next.observe(50, 0x88, &reply);
        next.observe(100, 6, &POLL);
        next.observe(150, 0x88, &status(nonbusy, 0));
        after_reconnect = Some(next.finish());
    } else if fault != Fault::Disconnect {
        if fault == Fault::StaleEcho {
            replay.observe(t + 350, 6, &STOP);
        }
        replay.observe(t + 400, 0x88, &STOP);
        replay.observe(t + 500, 6, &POLL);
        if fault == Fault::StalePoll {
            replay.observe(t + 550, 6, &POLL);
        }
        replay.observe(t + 600, 0x88, &status(nonbusy, 0));
        if fault == Fault::Restart {
            replay.observe(t + 50_000, 6, &POLL);
            replay.observe(t + 50_100, 0x88, &status(busy, 0x43));
        }
    }

    // A failed shutdown cannot overwrite the prior output state with the
    // requested settings, even if the reset itself was acknowledged.
    let shutdown_write_failed = fault == Fault::ShutdownFailed;
    let channels = if shutdown_write_failed {
        Channels::ON
    } else {
        channels
    };
    let mut enabled = channels.enabled();
    let mut moves = 0;
    let mut marks = 0;
    if !matches!(queue, Queue::Discard) {
        if matches!(queue, Queue::ResumeLater) {
            // Hypothetical restart restores earlier channel settings.
            enabled = Some(true);
        }
        for record in &list[1..] {
            match record[1] {
                0x43 | 0x41 => {
                    moves += 1;
                    if record[1] == 0x43 && enabled == Some(true) {
                        marks += 1;
                    }
                }
                // The submitted tail has no proven shutdown semantics.
                0x80 if enabled != Some(false) => enabled = None,
                _ => {}
            }
        }
    }
    Scenario {
        pattern,
        assumption,
        shutdown_write_failed,
        channels_at_cancel_return: channels,
        source_enabled_at_cancel_return: channels.enabled(),
        remaining_moves_executed: moves,
        marks_after_cancel: marks,
        source_enabled_at_end: enabled,
        observation: replay.finish(),
        after_reconnect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::classic::StopState;

    #[test]
    fn neither_pattern_set_can_confirm_a_stop() {
        let cases = simulate();
        assert_eq!(cases.len(), 30);
        for group in cases.chunks_exact(15) {
            for case in group {
                assert_eq!(case.observation.stop, StopState::Unconfirmed);
                assert_eq!(case.observation.observations["mark_then_0280_submitted"], 1);
                assert_eq!(case.observation.observations["busy_mark_capacity_189"], 1);
            }
            for case in &group[..4] {
                assert_eq!(
                    case.observation.observations,
                    group[0].observation.observations
                );
                assert_eq!(
                    case.observation.observations["mark_busy_echo_then_26_or_66"],
                    1
                );
            }
            assert_eq!(group[0].source_enabled_at_end, Some(false));
            assert_eq!(group[1].source_enabled_at_end, Some(true));
            assert_eq!(
                (
                    group[2].remaining_moves_executed,
                    group[2].marks_after_cancel
                ),
                (3, 0)
            );
            assert_eq!(group[3].source_enabled_at_end, None);
            assert_eq!(
                group[4].observation.observations["stop_echo_missing_or_invalid"],
                1
            );
            for case in &group[5..8] {
                assert_eq!(case.source_enabled_at_end, None);
            }
            for i in [3, 4, 8, 9, 10] {
                assert_eq!(group[i].marks_after_cancel, 2);
            }
            assert!(group[8].shutdown_write_failed);
            assert_eq!(group[8].channels_at_cancel_return, Channels::ON);
            assert_eq!(group[9].source_enabled_at_cancel_return, Some(false));
            assert_eq!(
                group[9].observation.observations["busy_again_without_new_list"],
                1
            );
            assert_eq!(
                group[10].after_reconnect.as_ref().unwrap().stop,
                StopState::NoRequest
            );
            for case in &group[11..13] {
                assert_eq!(
                    case.observation.observations["list_receipt_unpaired_or_invalid"],
                    1
                );
            }
            for case in &group[13..] {
                assert!(
                    !case
                        .observation
                        .observations
                        .contains_key("mark_busy_echo_then_26_or_66")
                );
            }
        }
    }
}
