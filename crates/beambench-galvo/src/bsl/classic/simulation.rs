//! Counterexamples to inferring a safe stop from a USB echo. These are
//! hypothetical failure modes, never predictions of a particular board.
use super::{Replay, Report};

#[derive(serde::Serialize)]
pub struct Scenario {
    assumption: &'static str,
    source_enabled_at_cancel_return: bool,
    remaining_moves_executed: usize,
    marks_after_cancel: usize,
    source_enabled_at_end: Option<bool>,
    observation: Report,
}

#[derive(Clone, Copy)]
enum Step {
    Mark,
    End,
    Travel,
}

/// Interrupt a synthetic three-mark list after the first mark. Model the
/// queue and source separately. Even the end record's effect is assumed.
pub fn simulate() -> Vec<Scenario> {
    use Step::*;
    let pending = [Mark, Mark, End, Travel];
    [
        ("Queue discarded and source inhibited", true, true, true),
        ("Queue discarded with source latched", true, false, true),
        (
            "Queued motion retained with source inhibited",
            false,
            true,
            true,
        ),
        ("Echo only, queue continues", false, false, true),
        (
            "Disconnect before echo, queue continues",
            false,
            false,
            false,
        ),
    ]
    .into_iter()
    .map(|(assumption, discard, inhibit, echo)| {
        let mut replay = Replay::default();
        let mut list = Vec::new();
        for step in [Mark].iter().chain(&pending) {
            let mut record = [0; 12];
            record[0] = 2;
            record[1] = match step {
                Mark => 0x43,
                End => 0x80,
                Travel => 0x41,
            };
            list.extend(record);
        }
        replay.observe(0, 2, &list);
        let poll = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let stop = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        replay.observe(100, 6, &poll);
        replay.observe(200, 0x88, &[1, 1, 0x4e, 0, 0, 0, 0, 0, 3, 0, 0, 0]);
        replay.observe(300, 6, &stop);
        if echo {
            replay.observe(400, 0x88, &stop);
            replay.observe(500, 6, &poll);
            replay.observe(600, 0x88, &[1, 1, 0x66, 0, 0, 0, 0, 0, 3, 0, 0, 0]);
        }
        let mut enabled = Some(!inhibit);
        let mut moves = 0;
        let mut marks = 0;
        if !discard {
            for step in pending {
                match step {
                    // The effect of the candidate epilogue is unknown.
                    End if !inhibit => enabled = None,
                    End => {}
                    Mark | Travel => {
                        moves += 1;
                        if matches!(step, Mark) && enabled == Some(true) {
                            marks += 1;
                        }
                    }
                }
            }
        }
        Scenario {
            assumption,
            source_enabled_at_cancel_return: !inhibit,
            remaining_moves_executed: moves,
            marks_after_cancel: marks,
            source_enabled_at_end: enabled,
            observation: replay.finish(),
        }
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::classic::StopState;

    #[test]
    fn identical_observations_do_not_distinguish_latched_source_or_retained_moves() {
        let cases = simulate();
        for case in &cases {
            assert_eq!(case.observation.stop, StopState::Unconfirmed);
            assert_eq!(case.observation.observations["mark_then_0280_submitted"], 1);
        }
        for case in &cases[..4] {
            assert_eq!(
                case.observation.observations,
                cases[0].observation.observations
            );
            assert_eq!(
                case.observation.observations["mark_busy_echo_then_26_or_66"],
                1
            );
        }
        assert_eq!(cases[0].source_enabled_at_end, Some(false));
        assert_eq!(cases[1].source_enabled_at_end, Some(true));
        assert_eq!(cases[3].source_enabled_at_end, None);
        assert_eq!(
            (
                cases[2].remaining_moves_executed,
                cases[2].marks_after_cancel
            ),
            (3, 0)
        );
        assert_eq!(cases[3].marks_after_cancel, 2);
        assert_eq!(cases[4].marks_after_cancel, 2);
        assert_eq!(
            cases[4].observation.observations["stop_echo_missing_or_invalid"],
            1
        );
    }
}
