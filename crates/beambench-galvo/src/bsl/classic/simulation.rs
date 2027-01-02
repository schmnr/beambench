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
    #[serde(skip_serializing_if = "Option::is_none")]
    pause: Option<PauseWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partial: Option<PartialSubmission>,
    shutdown_write_failed: bool,
    channels_at_cancel_return: Channels,
    source_enabled_at_cancel_return: Option<bool>,
    remaining_moves_executed: usize,
    marks_after_cancel: usize,
    marks_with_unknown_source_after_cancel: usize,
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
    SettleTimeout,
    Restart,
    ShutdownFailed,
}

#[derive(Clone, Copy)]
enum Queue {
    Discard,
    Continue,
    ResumeLater,
    RemainHeld,
}

#[derive(Clone, Copy, PartialEq)]
enum Pause {
    Ignored,
    ResumeBeforeStop,
    StopWhileHeld,
    ResumeAfterStop,
}

#[derive(Clone, Copy)]
enum Submission {
    Full,
    Pause(Pause),
    Partial(Counter),
}

#[derive(Clone, Copy)]
enum Counter {
    Previous,
    Current,
    Neither,
    Missing,
}

#[derive(Serialize)]
struct PartialSubmission {
    submitted_marks: usize,
    unsent_marks: usize,
    assumed_pending_marks: usize,
}

#[derive(Serialize)]
struct PauseWindow {
    pause_to_resume_us: Option<u64>,
    pause_to_stop_us: u64,
    moves_during_pause_window: usize,
    moves_after_resume_before_cancel: usize,
    marks_pending_at_cancel: usize,
    marks_still_held_at_end: usize,
}

/// Request a pause or stop after the first of three marks. The first four
/// cases have identical replies despite different motion and channel outcomes.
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
            C::ON,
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
    let baseline = [Family::Ga60, Family::M4].into_iter().flat_map(|family| {
        cases.map(|(label, queue, channels, fault)| {
            scenario(family, label, queue, channels, fault, Submission::Full)
        })
    });
    use Pause::*;
    let paused = [
        (
            "Resume before cancellation",
            ResumeBeforeStop,
            Discard,
            C::OFF,
            Fault::None,
        ),
        (
            "Pause ignored, motion continues",
            Ignored,
            Continue,
            C::ON,
            Fault::None,
        ),
        (
            "Held queue retained without release",
            StopWhileHeld,
            RemainHeld,
            C::ON,
            Fault::None,
        ),
        (
            "Release after cancellation, queue discarded",
            ResumeAfterStop,
            Discard,
            C::OFF,
            Fault::None,
        ),
        (
            "Release after cancellation replays retained marks",
            ResumeAfterStop,
            ResumeLater,
            C::OFF,
            Fault::None,
        ),
        (
            "Release followed by a busy sample",
            ResumeAfterStop,
            ResumeLater,
            C::OFF,
            Fault::Restart,
        ),
        (
            "Shutdown fails before release",
            ResumeAfterStop,
            Continue,
            C::ON,
            Fault::ShutdownFailed,
        ),
        (
            "No status after release",
            ResumeAfterStop,
            ResumeLater,
            C::OFF,
            Fault::SettleTimeout,
        ),
        (
            "Link lost while held, retained marks replay on reconnect",
            StopWhileHeld,
            ResumeLater,
            C::ON,
            Fault::Reconnect,
        ),
        (
            "Stale status after release",
            ResumeAfterStop,
            Continue,
            C::ON,
            Fault::StalePoll,
        ),
        (
            "Stale stop echo while held",
            StopWhileHeld,
            RemainHeld,
            C::ON,
            Fault::StaleEcho,
        ),
        (
            "Motion resumes with only modulation latched",
            ResumeAfterStop,
            Continue,
            C {
                modulation: true,
                ..C::OFF
            },
            Fault::None,
        ),
    ];
    let partial = [
        (
            "Lagging counter, remaining batch discarded",
            Counter::Previous,
            Discard,
            C::OFF,
            Fault::None,
        ),
        (
            "Lagging counter, remaining batch continues",
            Counter::Previous,
            Continue,
            C::ON,
            Fault::None,
        ),
        (
            "Current counter, motion continues with source inhibited",
            Counter::Current,
            Continue,
            C::OFF,
            Fault::None,
        ),
        (
            "Unexplained counter, remaining batch discarded",
            Counter::Neither,
            Discard,
            C::OFF,
            Fault::None,
        ),
        (
            "Unexplained counter, remaining batch continues",
            Counter::Neither,
            Continue,
            C::ON,
            Fault::None,
        ),
        (
            "Unexplained counter, retained batch restarts",
            Counter::Neither,
            ResumeLater,
            C::OFF,
            Fault::Restart,
        ),
        (
            "Missing receipt, remaining batch continues",
            Counter::Missing,
            Continue,
            C::ON,
            Fault::None,
        ),
        (
            "Current counter, motion continues with source latched",
            Counter::Current,
            Continue,
            C::ON,
            Fault::None,
        ),
    ];
    baseline
        .chain(paused.map(|(label, pause, queue, channels, fault)| {
            scenario(
                Family::Ga60,
                label,
                queue,
                channels,
                fault,
                Submission::Pause(pause),
            )
        }))
        .chain(partial.map(|(label, counter, queue, channels, fault)| {
            scenario(
                Family::M4,
                label,
                queue,
                channels,
                fault,
                Submission::Partial(counter),
            )
        }))
        .collect()
}

const POLL: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const STOP: [u8; 12] = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const PAUSE: [u8; 12] = [1, 0x25, 0x55, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const RESUME: [u8; 12] = [1, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

// Deliberately use identical busy samples whether the hold worked or was
// ignored. Advance the synthetic cursor independently of those samples.
fn pause_window(
    replay: &mut Replay,
    t: &mut u64,
    busy: &[u8],
    pause: Pause,
    queue: Queue,
) -> PauseWindow {
    let start = *t + 300;
    replay.observe(start, 6, &PAUSE);
    const INTERVAL_US: u64 = 8_100_000;
    for i in 1..=90 {
        let poll = start + i * (INTERVAL_US / 90) - 100;
        replay.observe(poll - 100, 6, &POLL);
        replay.observe(poll, 0x88, busy);
    }
    *t += INTERVAL_US;
    let during = usize::from(pause == Pause::Ignored);
    let resumed = usize::from(pause == Pause::ResumeBeforeStop);
    if resumed != 0 {
        replay.observe(*t + 300, 6, &RESUME);
        *t += 500;
        replay.observe(*t + 100, 6, &POLL);
        replay.observe(*t + 200, 0x88, busy);
    }
    let pending = 2 - during - resumed;
    PauseWindow {
        pause_to_resume_us: (resumed != 0).then_some(INTERVAL_US),
        pause_to_stop_us: *t + 300 - start,
        moves_during_pause_window: during,
        moves_after_resume_before_cancel: resumed,
        marks_pending_at_cancel: pending,
        marks_still_held_at_end: if matches!(queue, Queue::RemainHeld) {
            pending
        } else {
            0
        },
    }
}

fn scenario(
    family: Family,
    assumption: &'static str,
    queue: Queue,
    channels: Channels,
    fault: Fault,
    submission: Submission,
) -> Scenario {
    let (pattern, tail, busy, nonbusy, version) = match family {
        Family::Ga60 => ("GA60", 12, 0x0e, 0x26, [5, 0x12, 8, 0x0d]),
        Family::M4 => ("M4", 3, 0x4e, 0x66, [5, 5, 0x7c, 0x0d]),
    };
    let pause = match submission {
        Submission::Pause(pause) => Some(pause),
        _ => None,
    };
    let mut replay = Replay::default();
    // Only the submitted prefix is available to the simulated board. No
    // receipt can advance its execution cursor or supply the unsent tail.
    let mark = [2, 0x43, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let travel = [2, 0x41, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let end = [2, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let full = [mark, mark, mark, end, travel];
    let interrupted = [mark, travel, mark, mark, end, travel];
    let (list, partial, mut t) = if let Submission::Partial(counter) = submission {
        let planned_marks = interrupted.iter().filter(|r| r[1] == 0x43).count();
        let prefix = &interrupted[..3];
        let submitted_marks = prefix.iter().filter(|r| r[1] == 0x43).count();
        replay.observe(0, 2, &prefix[0]);
        replay.observe(50, 0x84, &[0, 3, 0, 0, 0, 255, 63, 0, tail, 0, 0, 0]);
        replay.observe(100, 2, prefix[1..].as_flattened());
        let delta = match counter {
            Counter::Previous => Some(6),
            Counter::Current => Some(12),
            Counter::Neither => Some(9),
            Counter::Missing => None,
        };
        if let Some(delta) = delta {
            replay.observe(150, 0x84, &[0, 3, 0, delta, 0, 255, 63, 0, tail, 0, 0, 0]);
        }
        (
            prefix,
            Some(PartialSubmission {
                submitted_marks,
                unsent_marks: planned_marks - submitted_marks,
                assumed_pending_marks: prefix[1..].iter().filter(|r| r[1] == 0x43).count(),
            }),
            150,
        )
    } else {
        let list = full.as_slice();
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
        (list, None, t)
    };
    let status = |flags, phase| {
        let upper = if partial.is_some() { 255 } else { 0 };
        let low = if partial.is_some() && flags == busy {
            63
        } else {
            189
        };
        [1, 1, flags, 0, phase, upper, low, 0, tail, 0, 0, 0]
    };
    replay.observe(t + 100, 6, &POLL);
    replay.observe(t + 200, 0x88, &status(busy, 0x43));
    let mut window =
        pause.map(|p| pause_window(&mut replay, &mut t, &status(busy, 0x43), p, queue));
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
        if let Some(w) = &mut window
            && pause == Some(Pause::ResumeAfterStop)
        {
            let release = t + 450;
            replay.observe(release, 6, &RESUME);
            w.pause_to_resume_us = Some(w.pause_to_stop_us + (release - (t + 300)));
        }
        replay.observe(t + 500, 6, &POLL);
        if fault == Fault::StalePoll {
            replay.observe(t + 550, 6, &POLL);
        }
        if fault != Fault::SettleTimeout {
            replay.observe(t + 600, 0x88, &status(nonbusy, 0));
        }
        if fault == Fault::Restart {
            replay.observe(t + 50_000, 6, &POLL);
            replay.observe(t + 50_100, 0x88, &status(busy, 0x43));
        }
    }

    // A failed shutdown cannot overwrite the prior output state with the
    // requested settings, even if the reset itself was acknowledged.
    let shutdown_write_failed = fault == Fault::ShutdownFailed;
    debug_assert!(!shutdown_write_failed || channels == Channels::ON);
    let mut enabled = channels.enabled();
    let mut moves = 0;
    let mut marks = 0;
    let mut unknown_marks = 0;
    if matches!(queue, Queue::Continue | Queue::ResumeLater) {
        if matches!(queue, Queue::ResumeLater) {
            // Hypothetical restart restores earlier channel settings.
            enabled = Some(true);
        }
        let cursor = window.as_ref().map_or(1, |w| 3 - w.marks_pending_at_cancel);
        for record in &list[cursor..] {
            match record[1] {
                0x43 | 0x41 => {
                    moves += 1;
                    if record[1] == 0x43 {
                        match enabled {
                            Some(true) => marks += 1,
                            Some(false) => {}
                            None => unknown_marks += 1,
                        }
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
        pause: window,
        partial,
        shutdown_write_failed,
        channels_at_cancel_return: channels,
        source_enabled_at_cancel_return: channels.enabled(),
        remaining_moves_executed: moves,
        marks_after_cancel: marks,
        marks_with_unknown_source_after_cancel: unknown_marks,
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
        let cases: Vec<_> = simulate()
            .into_iter()
            .filter(|c| c.pause.is_none() && c.partial.is_none())
            .collect();
        assert_eq!(cases.len(), 30);
        for group in cases.as_chunks::<15>().0 {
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

    #[test]
    fn partial_submissions_cannot_execute_unsent_marks_or_prove_the_queue_empty() {
        let cases: Vec<_> = simulate()
            .into_iter()
            .filter(|c| c.partial.is_some())
            .collect();
        assert_eq!(cases.len(), 8);
        for case in &cases {
            assert_eq!(case.pattern, "M4");
            assert_eq!(case.observation.stop, StopState::Unconfirmed);
            let submission = case.partial.as_ref().unwrap();
            assert_eq!(submission.submitted_marks, 2);
            assert_eq!(submission.unsent_marks, 1);
            assert_eq!(submission.assumed_pending_marks, 1);
            let o = &case.observation.observations;
            assert_eq!(o["mark_records_submitted"], submission.submitted_marks);
            assert!(!o.contains_key("mark_then_0280_submitted"));
            assert!(!o.contains_key("busy_mark_capacity_189"));
            assert!(case.marks_after_cancel <= submission.assumed_pending_marks);
            assert!(case.remaining_moves_executed <= 2);
        }
        let counts = |i: usize| &cases[i].observation.observations;
        for i in [0, 3] {
            assert_eq!(counts(i), counts(i + 1));
            assert_eq!(cases[i].remaining_moves_executed, 0);
            assert_eq!(cases[i + 1].marks_after_cancel, 1);
        }
        assert_eq!(counts(0)["receipt_delta_previous_only"], 1);
        assert_eq!(counts(2)["receipt_delta_current_only"], 1);
        assert_eq!(cases[2].remaining_moves_executed, 2);
        assert_eq!(cases[2].marks_after_cancel, 0);
        assert_eq!(counts(3)["receipt_counter_inconsistent"], 1);
        assert_eq!(counts(5)["busy_again_without_new_list"], 1);
        assert_eq!(cases[5].marks_after_cancel, 1);
        assert_eq!(counts(6)["list_receipt_unpaired_or_invalid"], 1);
        assert_eq!(cases[6].marks_after_cancel, 1);
        assert_eq!(counts(2), counts(7));
        assert_eq!(cases[7].marks_after_cancel, 1);
    }

    #[test]
    fn pause_does_not_resolve_a_stop_or_force_the_queue_to_empty() {
        let cases: Vec<_> = simulate()
            .into_iter()
            .filter(|c| c.pause.is_some())
            .collect();
        assert_eq!(cases.len(), 12);
        for case in &cases {
            assert_eq!(case.pattern, "GA60");
            assert_eq!(case.observation.stop, StopState::Unconfirmed);
            let counts = &case.observation.observations;
            if counts.contains_key("variant_unresolved") {
                assert!(counts.contains_key("unclassified_0125_requests"));
                assert!(!counts.contains_key("ga60_pause_requests"));
            } else {
                assert_eq!(counts["ga60_pause_requests"], 1);
            }
            let window = case.pause.as_ref().unwrap();
            assert!(window.pause_to_stop_us >= 8_100_000);
            assert_eq!(
                window.moves_during_pause_window
                    + window.moves_after_resume_before_cancel
                    + window.marks_pending_at_cancel,
                2
            );
            assert!(
                case.marks_after_cancel + case.marks_with_unknown_source_after_cancel
                    <= window.marks_pending_at_cancel
            );
        }
        let counts = |i: usize| &cases[i].observation.observations;
        assert_eq!(counts(0)["ga60_resume_after_pause_request"], 1);
        assert!(!counts(0).contains_key("ga60_stop_after_pause_request"));
        assert_eq!(
            cases[0]
                .pause
                .as_ref()
                .unwrap()
                .moves_after_resume_before_cancel,
            1
        );
        assert_eq!(counts(1), counts(2));
        assert_eq!(cases[1].marks_after_cancel, 1);
        assert_eq!(cases[2].pause.as_ref().unwrap().marks_still_held_at_end, 2);
        assert_eq!(cases[2].remaining_moves_executed, 0);
        assert_eq!(counts(3), counts(4));
        assert_eq!(counts(3)["ga60_resume_after_pause_stop_request"], 1);
        assert_eq!(cases[3].marks_after_cancel, 0);
        assert_eq!(cases[4].marks_after_cancel, 2);
        assert_eq!(
            counts(5)["ga60_busy_again_after_resume_without_new_list"],
            1
        );
        assert_eq!(cases[6].channels_at_cancel_return, Channels::ON);
        assert!(cases[6].shutdown_write_failed);
        assert_eq!(counts(7)["status_unpaired"], 1);
        assert_eq!(counts(7)["unclassified_0125_requests"], 2);
        assert_eq!(counts(8)["unclassified_0125_requests"], 1);
        assert_eq!(
            cases[8].after_reconnect.as_ref().unwrap().stop,
            StopState::NoRequest
        );
        assert_eq!(cases[8].marks_after_cancel, 2);
        assert_eq!(cases[8].channels_at_cancel_return, Channels::ON);
        assert_eq!(counts(9)["unclassified_0125_requests"], 2);
        assert_eq!(counts(10)["unclassified_0125_requests"], 1);
        assert_eq!(cases[11].marks_with_unknown_source_after_cancel, 2);
        assert_eq!(cases[11].source_enabled_at_end, None);
        assert_eq!(
            cases[0].pause.as_ref().unwrap().pause_to_resume_us,
            Some(8_100_000)
        );
        assert_eq!(cases[2].pause.as_ref().unwrap().pause_to_resume_us, None);
        assert_eq!(
            cases[4].pause.as_ref().unwrap().pause_to_resume_us,
            Some(8_100_150)
        );
    }
}
