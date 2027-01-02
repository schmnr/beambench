//! Single-device replay evidence. Record submission, USB receipt and possible
//! progress independently. None of these counters represents completed moves.
use super::{Family, List, Replay, Status, question};

pub(in crate::bsl) fn version(reply: &[u8]) -> Option<Family> {
    match reply {
        [1, 0x10, 5, 0x12, 8, 0x0d, 0, 0, 0, 0, 0, 0] => Some(Family::Ga60),
        [1, 0x10, 5, 5, 0x7c, 0x0d, 0, 0, 0, 0, 0, 0] => Some(Family::M4),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Evidence {
    family: Option<Family>,
    pub(super) conflict: bool,
    pub(super) after_reset: Option<Family>,
    version_pending: bool,
    version_seen: bool,
    status_seen: bool,
    pending_words: Option<usize>,
    previous: Option<(u16, u16)>,
    receipts_ambiguous: bool,
    pub(super) tail_submitted: bool,
}

impl Evidence {
    pub(super) fn receipts_ambiguous(&self) -> bool {
        self.receipts_ambiguous
    }

    pub(super) fn discontinuity(&mut self) {
        self.receipts_ambiguous = true;
        self.conflict = true;
        self.after_reset = None;
        self.version_pending = false;
        self.pending_words = None;
        self.tail_submitted = false;
    }
}

impl Replay {
    fn signature(&mut self, hint: Option<Family>) {
        match (self.evidence.family, hint) {
            (None, Some(f)) => self.evidence.family = Some(f),
            (Some(a), Some(b)) if a == b => {}
            (Some(_), Some(_)) => {
                self.report
                    .observations
                    .insert("mixed_controller_signatures", 1);
                self.evidence.conflict = true;
            }
            (_, None) => self.evidence.conflict = true,
        }
    }

    pub(super) fn break_receipt_chain(&mut self) {
        if self.evidence.previous.take().is_some() {
            self.count("receipt_chain_breaks");
        }
        self.evidence.after_reset = None;
        self.evidence.tail_submitted = false;
    }

    pub(super) fn observe_evidence(&mut self, adjacent: bool, endpoint: u8, payload: &[u8]) {
        if endpoint == 6
            && (question(payload, 4)
                || question(payload, 5)
                || question(payload, 6)
                || question(payload, 0x10))
        {
            self.break_receipt_chain();
        }
        if endpoint == 2 {
            self.evidence.after_reset = None;
        }
        let asked = std::mem::take(&mut self.evidence.version_pending);
        if endpoint == 0x88 && payload.starts_with(&[1, 0x10]) {
            if asked && adjacent && !self.ambiguous_echo && !self.ambiguous_poll {
                let hint = version(payload);
                self.count(match hint {
                    Some(Family::Ga60) => "version_05_12_08_0d",
                    Some(Family::M4) => "version_05_05_7c_0d",
                    None => "version_unknown",
                });
                self.evidence.version_seen = true;
                self.signature(hint);
            } else {
                self.count("version_unpaired");
                self.evidence.conflict = true;
            }
        } else if asked {
            self.count("version_unpaired");
            self.evidence.conflict = true;
        }
        self.evidence.version_pending = endpoint == 6 && question(payload, 0x10);

        if let Some(words) = self.evidence.pending_words.take() {
            if endpoint == 0x84 && adjacent {
                self.receipt(payload, words);
            } else {
                self.lose_receipt();
            }
        } else if endpoint == 0x84 && payload.starts_with(&[0, 3]) {
            self.lose_receipt();
        }
    }

    pub(super) fn submitted(&mut self, records: &[[u8; 12]]) {
        self.count("list_transfers_submitted");
        self.evidence.pending_words = Some(records.len() * 6);
        if let [header, [2, 0x12, ..], [2, 0x13, ..]] = records
            && header.starts_with(&[2, 0x11])
        {
            self.signature(match header[2..6] {
                [0x11, 0 | 0x22, 9, 0] => Some(Family::Ga60),
                [0, 0 | 0x22, 1, 0] => Some(Family::M4),
                _ => None,
            });
        }
    }

    pub(super) fn lose_receipt(&mut self) {
        self.count("list_receipt_unpaired_or_invalid");
        // No transaction ID can disambiguate a late receipt after loss.
        self.evidence.receipts_ambiguous = true;
        self.evidence.previous = None;
    }

    fn receipt(&mut self, reply: &[u8], words: usize) {
        let &[0, 3, hi, lo, _, _, _, 0, variant @ (3 | 12), 0, 0, 0] = reply else {
            self.lose_receipt();
            return;
        };
        self.signature(Some(if variant == 12 {
            Family::Ga60
        } else {
            Family::M4
        }));
        // The 16-bit counter cannot distinguish a full cycle from a shorter write.
        let Ok(words) = u16::try_from(words) else {
            self.lose_receipt();
            return;
        };
        if self.evidence.receipts_ambiguous || self.evidence.conflict {
            self.count("list_receipt_ambiguous");
            return;
        }
        self.count("list_receipts_paired");
        let counter = u16::from_be_bytes([hi, lo]);
        if let Some((previous, prior_words)) = self.evidence.previous.replace((counter, words)) {
            let delta = counter.wrapping_sub(previous);
            if matches!(self.list, List::Frame) {
                self.framing.delta(delta == prior_words, delta == words);
            }
            self.count(match (delta == prior_words, delta == words) {
                (true, false) => "receipt_delta_previous_only",
                (false, true) => "receipt_delta_current_only",
                (true, true) => "receipt_delta_either",
                (false, false) => "receipt_delta_neither",
            });
        }
    }

    pub(super) fn progress(&mut self, status: Status) {
        self.signature(status.family);
        self.evidence.status_seen = true;
        if status.family.is_none()
            || self.evidence.conflict
            || self.ambiguous_echo
            || self.ambiguous_poll
            || !matches!(status.flags, 0x0e | 0x4e)
        {
            return;
        }
        if self.evidence.after_reset.take() == status.family {
            self.count("busy_again_without_new_list");
        }
        if matches!(self.list, List::Mark) {
            self.count("busy_mark_samples");
            if status.capacity == 189 {
                self.count("busy_mark_capacity_189");
            }
            // The status byte sometimes follows list opcode suffixes. This
            // is a sample, never a cursor or an indication of source state.
            self.count(match status.phase {
                0x43 if self.evidence.tail_submitted => "busy_43_after_0280_submission",
                0x43 => "busy_43",
                0x80 => "busy_80",
                0x41 => "busy_41",
                _ => "busy_other_phase",
            });
        }
    }

    pub(super) fn finish_evidence(&mut self) {
        if self.evidence.pending_words.is_some() {
            self.lose_receipt();
        }
        if self.evidence.version_pending {
            self.count("version_unpaired");
            self.evidence.conflict = true;
        }
        let observed = &self.report.observations;
        if observed.contains_key("receipt_delta_neither")
            || (observed.contains_key("receipt_delta_previous_only")
                && observed.contains_key("receipt_delta_current_only"))
        {
            self.count("receipt_counter_inconsistent");
        }
        if self.evidence.conflict || self.ambiguous_echo || self.ambiguous_poll {
            self.count("variant_unresolved");
        } else if self.evidence.version_seen && self.evidence.status_seen {
            match self.evidence.family {
                Some(Family::Ga60) => self.count("ga60_version_status_match"),
                Some(Family::M4) => self.count("m4_version_status_match"),
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::classic::StopState;

    const VERSION: [u8; 12] = [1, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const GA: [u8; 12] = [1, 16, 5, 18, 8, 13, 0, 0, 0, 0, 0, 0];
    const POLL: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    fn batch(r: &mut Replay, t: u64, n: usize, counter: u16, variant: u8) {
        let [a, b] = counter.to_be_bytes();
        let records = vec![[2, 0x41, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]; n];
        r.observe(t, 2, records.as_flattened());
        r.observe(t + 1, 0x84, &[0, 3, a, b, 0, 0, 189, 0, variant, 0, 0, 0]);
    }

    #[test]
    fn ga60_previous_batch_counter_wraps_and_equal_sizes_are_inconclusive() {
        let mut r = Replay::default();
        r.observe(0, 6, &VERSION);
        r.observe(1, 0x88, &GA);
        batch(&mut r, 2, 3, 65530, 12);
        batch(&mut r, 4, 55, 12, 12);
        batch(&mut r, 6, 46, 342, 12);
        batch(&mut r, 8, 46, 618, 12);
        r.observe(10, 6, &POLL);
        r.observe(11, 0x88, &[1, 1, 0x0e, 0, 0x41, 15, 3, 0, 12, 0, 0, 0]);
        let o = r.finish().observations;
        assert_eq!(o["ga60_version_status_match"], 1);
        assert_eq!(o["receipt_delta_previous_only"], 2);
        assert_eq!(o["receipt_delta_either"], 1);
        assert_eq!(o["list_receipts_paired"], 4);
        assert!(!o.contains_key("busy_mark_samples"));
    }

    #[test]
    fn m4_partial_and_variable_counts_grant_no_progress() {
        let mut r = Replay::default();
        batch(&mut r, 0, 3, 0, 3);
        batch(&mut r, 2, 1919, 7424, 3);
        batch(&mut r, 4, 504, 11514, 3);
        batch(&mut r, 6, 2, 14538, 3);
        batch(&mut r, 8, 3, 14556, 3);
        let o = r.finish().observations;
        assert_eq!(o["receipt_delta_neither"], 2);
        assert_eq!(o["receipt_delta_current_only"], 1);
        assert_eq!(o["receipt_delta_previous_only"], 1);
        assert!(!o.contains_key("busy_mark_samples"));
    }

    #[test]
    fn lost_receipt_breaks_attribution_even_after_later_valid_pairs() {
        for size in [0, 1, 10923] {
            let mut r = Replay::default();
            r.observe(1, 2, &[2, 0x41, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            batch(&mut r, 2, size, 30, 12);
            batch(&mut r, 4, 2, 36, 12);
            let o = r.finish().observations;
            assert!(o.contains_key("list_receipt_ambiguous"));
            assert!(!o.contains_key("list_receipts_paired"));
        }
    }

    #[test]
    fn never_link_receipt_deltas_across_reset_reopen_or_a_gap() {
        for op in [4, 5, 6, 0] {
            let mut r = Replay::default();
            batch(&mut r, 1, 1, 100, 12);
            if op != 0 {
                r.observe(3, 6, &[1, op, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            }
            batch(&mut r, if op == 0 { 110000 } else { 4 }, 2, 106, 12);
            let report = r.finish();
            assert_eq!(report.observations["receipt_chain_breaks"], 1);
            assert!(
                !report
                    .observations
                    .contains_key("receipt_delta_previous_only")
            );
        }
    }

    #[test]
    fn a_conflicting_header_or_lost_echo_supersedes_the_model_hint() {
        for conflict in [true, false] {
            let mut r = Replay::default();
            r.observe(0, 6, &VERSION);
            r.observe(1, 0x88, &GA);
            r.observe(2, 6, &POLL);
            r.observe(3, 0x88, &[1, 1, 0x26, 0, 0, 15, 189, 0, 12, 0, 0, 0]);
            if conflict {
                let mut setup = [0; 36];
                setup[..6].copy_from_slice(&[2, 0x11, 0, 0x22, 1, 0]);
                setup[12..14].copy_from_slice(&[2, 0x12]);
                setup[24..26].copy_from_slice(&[2, 0x13]);
                r.observe(4, 2, &setup);
            } else {
                r.observe(4, 6, &[1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            }
            let report = r.finish();
            assert!(
                !report
                    .observations
                    .contains_key("ga60_version_status_match")
            );
            assert!(report.observations.contains_key("variant_unresolved"));
        }
    }

    #[test]
    fn version_needs_a_clean_pair_and_consistent_status() {
        for (delay, variant, valid) in [(1, 12, true), (10001, 12, false), (1, 3, false)] {
            let mut r = Replay::default();
            r.observe(0, 6, &VERSION);
            r.observe(delay, 0x88, &GA);
            r.observe(delay + 1, 6, &POLL);
            r.observe(
                delay + 2,
                0x88,
                &[
                    1,
                    1,
                    if variant == 12 { 0x26 } else { 0x66 },
                    0,
                    0,
                    0,
                    189,
                    0,
                    variant,
                    0,
                    0,
                    0,
                ],
            );
            let report = r.finish();
            assert_eq!(
                report
                    .observations
                    .contains_key("ga60_version_status_match"),
                valid
            );
            assert_eq!(report.stop, StopState::NoRequest);
        }
    }

    #[test]
    fn only_a_direct_busy_to_nonbusy_framing_pair_counts_as_a_reset_pattern() {
        for reopen in [false, true] {
            let mut r = Replay::default();
            let mut setup = [0; 36];
            setup[..6].copy_from_slice(&[2, 0x11, 0x11, 0x22, 9, 0]);
            setup[12..14].copy_from_slice(&[2, 0x12]);
            setup[24..26].copy_from_slice(&[2, 0x13]);
            r.observe(0, 2, &setup);
            r.observe(1, 0x84, &[0, 3, 0, 0, 0, 0, 189, 0, 12, 0, 0, 0]);
            let open = [1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            r.observe(2, 6, &open);
            batch(&mut r, 3, 2, 18, 12);
            r.observe(5, 6, &POLL);
            r.observe(6, 0x88, &[1, 1, 14, 0, 0x41, 15, 24, 0, 12, 0, 0, 0]);
            let stop = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            r.observe(7, 6, &stop);
            r.observe(8, 0x88, &stop);
            if reopen {
                r.observe(9, 6, &open);
            }
            r.observe(10, 6, &POLL);
            r.observe(11, 0x88, &[1, 1, 0x26, 0, 0, 15, 189, 0, 12, 0, 0, 0]);
            let report = r.finish();
            assert_eq!(report.stop, StopState::Unconfirmed);
            assert_eq!(
                report
                    .observations
                    .contains_key("frame_reset_status_transition"),
                !reopen
            );
        }
    }
}
