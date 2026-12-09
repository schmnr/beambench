//! Progress of one freshly sealed list in slot 1. Create a new tracker for
//! every execution, even when consecutive lists have the same end position.
use super::sdk::slot_one_busy;
use std::{collections::VecDeque, time::Duration};

/// Keep a small history of controller reports for failed runs. The SDK position
/// can reach the list end while the G3 is still busy. It is not an XY reading.
#[derive(Default)]
pub(super) struct StatusHistory {
    changes: VecDeque<(u128, (u32, bool, u32))>,
}

impl StatusHistory {
    pub(super) fn record(&mut self, elapsed: Duration, state: (u32, bool, u32)) {
        if self.changes.back().is_some_and(|(_, last)| *last == state) {
            return;
        }
        // Preserve the initial reading as well as the most recent transitions.
        if self.changes.len() == 8 {
            self.changes.remove(1);
        }
        self.changes.push_back((elapsed.as_millis(), state));
    }

    pub(super) fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub(super) fn describe(&self) -> String {
        self.changes
            .iter()
            .map(|(ms, (bits, ready, pos))| {
                format!("{ms} ms [list {bits:#x}, ready {ready}, position {pos}]")
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(super) struct ListProgress {
    end: u32,
    saw_running: bool,
    left_running: bool,
    last_position: Option<u32>,
    pub(super) intermediate: Option<u32>,
}

impl ListProgress {
    pub(super) fn new(end: u32) -> Self {
        Self {
            end,
            saw_running: false,
            left_running: false,
            last_position: None,
            intermediate: None,
        }
    }

    pub(super) fn buffer_was_busy(&self) -> bool {
        self.last_position.is_some()
    }

    pub(super) fn finished(
        &mut self,
        bits: u32,
        ready: bool,
        position: u32,
    ) -> Result<bool, String> {
        let end = self.end;
        self.finished_with(bits, ready, position, |pos| Ok(pos == end))
    }

    pub(super) fn finished_with(
        &mut self,
        bits: u32,
        ready: bool,
        position: u32,
        confirm_end: impl FnOnce(u32) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if slot_one_busy(bits)? {
            if self.left_running {
                return Err("The G3 list became busy again after returning to idle.".into());
            }
            self.saw_running = true;
            // The ready buffer can initially report the preceding list's
            // position, including u32::MAX on the first run.
            if ready && !self.buffer_was_busy() {
                return Ok(false);
            }
            if position > self.end || self.last_position.is_some_and(|last| position < last) {
                return Err(format!(
                    "Unexpected G3 execution position {position}/{}.",
                    self.end
                ));
            }
            self.last_position = Some(position);
            if position > 0 && position < self.end {
                self.intermediate = Some(position);
            }
            return Ok(false);
        }
        self.left_running = self.saw_running;
        if !self.left_running || !ready {
            return Ok(false);
        }
        if !self.buffer_was_busy()
            || position > self.end
            || self.last_position.is_some_and(|last| position < last)
            || !confirm_end(position)?
        {
            return Err(format!(
                "Unconfirmed G3 execution: position {position}/{}, buffer busy seen={}.",
                self.end,
                self.buffer_was_busy()
            ));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, ListProgress, StatusHistory};

    #[test]
    fn failure_history_retains_the_baseline_and_recent_changes() {
        let mut history = StatusHistory::default();
        history.record(Duration::ZERO, (0, true, u32::MAX));
        for i in 1..=12 {
            let state = (0x100, false, i * 18);
            history.record(Duration::from_millis(i.into()), state);
            history.record(Duration::from_millis(100), state);
        }
        assert_eq!(history.changes.len(), 8);
        assert_eq!(history.changes[0], (0, (0, true, u32::MAX)));
        assert_eq!(history.changes[1], (6, (0x100, false, 108)));
        assert_eq!(history.changes[7], (12, (0x100, false, 216)));
    }

    #[test]
    fn each_slot_reuse_requires_fresh_busy_and_idle_even_at_the_same_end() {
        for end in [1170, 450, 450] {
            let mut run = ListProgress::new(end);
            assert_eq!(run.finished(0, true, end), Ok(false));
            assert_eq!(run.finished(0x100, true, u32::MAX), Ok(false));
            assert!(!run.buffer_was_busy());
            assert_eq!(run.finished(0x100, false, end), Ok(false));
            assert!(run.buffer_was_busy());
            assert_eq!(run.finished(0x100, true, end), Ok(false));
            assert_eq!(run.finished(0, false, end), Ok(false));
            assert_eq!(run.finished(0, true, end), Ok(true));
            assert_eq!(run.intermediate, None);
        }
    }

    #[test]
    fn cached_position_cannot_establish_intermediate_motion() {
        let mut run = ListProgress::new(42);
        assert_eq!(run.finished(0x100, true, 7), Ok(false));
        assert_eq!(run.finished(0x100, false, 42), Ok(false));
        assert_eq!(run.finished(0, true, 42), Ok(true));
        assert_eq!(run.intermediate, None);
    }

    #[test]
    fn rejects_invalid_position_and_restarted_list() {
        for bad in [6, 180] {
            let mut run = ListProgress::new(108);
            assert_eq!(run.finished(0x100, false, 7), Ok(false));
            assert_eq!(run.intermediate, Some(7));
            assert!(run.finished(0x100, false, bad).is_err());
        }
        let mut run = ListProgress::new(108);
        assert_eq!(run.finished(0x100, false, 18), Ok(false));
        assert_eq!(run.finished(0, false, 18), Ok(false));
        assert!(run.finished(0x100, false, 108).is_err());
    }
}
