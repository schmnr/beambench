//! Pause and resume requests in a single GA60 recording. No response
//! identifies a held queue, successful release or physical source state.
use super::{Family, Replay, Status, question};
use std::collections::BTreeMap;

#[derive(Default)]
enum Sequence {
    #[default]
    None,
    PauseRequested,
    StopAfterPause,
    ResumeAfterStop,
    NonbusyAfterResume,
}

#[derive(Default)]
pub(super) struct Diagnostics {
    sequence: Sequence,
    status_seen: bool,
    previous_segments: BTreeMap<&'static str, usize>,
    counts: BTreeMap<&'static str, usize>,
}

impl Diagnostics {
    fn count(&mut self, key: &'static str) {
        *self.counts.entry(key).or_default() += 1;
    }

    // A signature can precede or follow requests within a continuous
    // segment. Keep only request totals when attribution is uncertain.
    fn merge(
        into: &mut BTreeMap<&'static str, usize>,
        counts: BTreeMap<&'static str, usize>,
        resolved: bool,
    ) {
        for (key, value) in counts {
            let key = match key {
                "unclassified_0125_requests" => key,
                _ if resolved => key,
                "ga60_pause_requests" | "ga60_resume_requests" => "unclassified_0125_requests",
                _ => continue,
            };
            *into.entry(key).or_default() += value;
        }
    }

    pub(super) fn end_segment(&mut self) {
        Self::merge(
            &mut self.previous_segments,
            std::mem::take(&mut self.counts),
            self.status_seen,
        );
        self.status_seen = false;
        self.discontinuity();
    }

    pub(super) fn discontinuity(&mut self) {
        self.sequence = Sequence::None;
    }

    pub(super) fn status(&mut self, status: Status) {
        if status.family != Some(Family::Ga60) {
            self.discontinuity();
            return;
        }
        self.status_seen = true;
        match (&self.sequence, status.flags) {
            (Sequence::ResumeAfterStop, 0x26 | 0x2e) => {
                self.sequence = Sequence::NonbusyAfterResume
            }
            (Sequence::NonbusyAfterResume, 0x0e) => {
                self.count("ga60_busy_again_after_resume_without_new_list");
                self.sequence = Sequence::None;
            }
            _ => {}
        }
    }

    fn stop(&mut self) {
        if matches!(self.sequence, Sequence::PauseRequested) {
            self.count("ga60_stop_after_pause_request");
            self.sequence = Sequence::StopAfterPause;
        } else {
            self.sequence = Sequence::None;
        }
    }
}

impl Replay {
    pub(super) fn observe_ga60(&mut self, endpoint: u8, payload: &[u8]) {
        if endpoint == 2 {
            self.ga60.discontinuity();
            return;
        }
        if endpoint != 6 || question(payload, 1) {
            return;
        }
        if question(payload, 5) {
            self.ga60.stop();
        } else if payload.starts_with(&[1, 0x25]) {
            // Attribute only exact host requests. Ignore inbound copies and
            // never infer successful execution from a matching reply.
            match payload {
                [1, 0x25, 0x55, 0, 0, 0, 0, 0, 0, 0, 0, 0] => {
                    self.ga60.count("ga60_pause_requests");
                    self.ga60.sequence = Sequence::PauseRequested;
                }
                _ if question(payload, 0x25) => {
                    self.ga60.count("ga60_resume_requests");
                    self.ga60.sequence = match self.ga60.sequence {
                        Sequence::PauseRequested => {
                            self.ga60.count("ga60_resume_after_pause_request");
                            Sequence::None
                        }
                        Sequence::StopAfterPause => {
                            self.ga60.count("ga60_resume_after_pause_stop_request");
                            Sequence::ResumeAfterStop
                        }
                        _ => Sequence::None,
                    };
                }
                _ => {
                    self.count("unclassified_0125_requests");
                    self.ga60.sequence = Sequence::None;
                }
            }
        } else {
            self.ga60.sequence = Sequence::None;
        }
    }

    pub(super) fn finish_ga60(&mut self, resolved: bool) {
        self.ga60.end_segment();
        Diagnostics::merge(
            &mut self.report.observations,
            std::mem::take(&mut self.ga60.previous_segments),
            resolved,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::classic::StopState;

    const POLL: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const BUSY: [u8; 12] = [1, 1, 14, 0, 0x41, 15, 24, 0, 12, 0, 0, 0];
    const M4: [u8; 12] = [1, 1, 0x4e, 0, 0x41, 15, 24, 0, 3, 0, 0, 0];
    const OPEN: [u8; 12] = [1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const STOP: [u8; 12] = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const PAUSE: [u8; 12] = [1, 0x25, 0x55, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const RESUME: [u8; 12] = [1, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    fn poll(r: &mut Replay, us: u64, sample: &[u8]) {
        r.observe(us, 6, &POLL);
        r.observe(us + 1, 0x88, sample);
    }

    #[test]
    fn requests_need_exact_bytes_direction_and_consistent_status() {
        for (before, after) in [(None, None), (Some(M4), None), (Some(BUSY), Some(M4))] {
            let mut r = Replay::default();
            if let Some(sample) = before {
                poll(&mut r, 0, &sample);
            }
            r.observe(2, 6, &PAUSE);
            r.observe(3, 6, &RESUME);
            if let Some(sample) = after {
                poll(&mut r, 4, &sample);
            }
            let report = r.finish();
            assert_eq!(report.stop, StopState::NoRequest);
            assert_eq!(report.observations["unclassified_0125_requests"], 2);
            assert!(!report.observations.contains_key("ga60_pause_requests"));
        }
        let mut r = Replay::default();
        poll(&mut r, 0, &BUSY);
        r.observe(2, 0x88, &PAUSE);
        r.observe(3, 6, &PAUSE[..11]);
        let mut malformed = RESUME;
        malformed[11] = 1;
        r.observe(4, 6, &malformed);
        r.observe(5, 6, &RESUME);
        let report = r.finish();
        assert_eq!(report.stop, StopState::NoRequest);
        assert_eq!(report.observations["unclassified_0125_requests"], 2);
        assert_eq!(report.observations["ga60_resume_requests"], 1);
        assert!(!report.observations.contains_key("ga60_pause_requests"));
    }

    #[test]
    fn requests_do_not_bridge_list_boundaries_gaps_or_timestamp_errors() {
        for boundary in [0, 1, 2, 3] {
            let mut r = Replay::default();
            poll(&mut r, 0, &BUSY);
            r.observe(2, 6, &PAUSE);
            match boundary {
                0 => r.observe(3, 6, &OPEN),
                1 => r.observe(3, 2, &[2, 0x43, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
                2 => r.observe(1, 0x88, &PAUSE),
                _ => {}
            }
            r.observe(if boundary == 3 { 100_003 } else { 4 }, 6, &RESUME);
            let o = r.finish().observations;
            assert!(!o.contains_key("ga60_resume_after_pause_request"));
            if boundary == 3 {
                assert_eq!(o["ga60_pause_requests"], 1);
                assert_eq!(o["unclassified_0125_requests"], 1);
                assert!(!o.contains_key("ga60_resume_requests"));
            }
        }
    }

    #[test]
    fn busy_again_needs_a_nonbusy_sample_and_an_unbroken_sequence() {
        for interruption in ["none", "still_busy", "another_stop", "receipt", "gap"] {
            let mut r = Replay::default();
            r.observe(0, 6, &PAUSE);
            poll(&mut r, 1, &BUSY);
            r.observe(3, 6, &STOP);
            r.observe(4, 0x88, &STOP);
            r.observe(5, 6, &RESUME);
            let mut sample = BUSY;
            if interruption != "still_busy" {
                sample[2] = 0x26;
                sample[4] = 0;
            }
            poll(&mut r, 6, &sample);
            match interruption {
                "another_stop" => {
                    r.observe(8, 6, &STOP);
                    r.observe(9, 0x88, &STOP);
                }
                "receipt" => r.observe(8, 0x84, &[0, 3, 0, 0, 0, 0, 189, 0, 12, 0, 0, 0]),
                _ => {}
            }
            poll(
                &mut r,
                if interruption == "gap" { 110_000 } else { 10 },
                &BUSY,
            );
            let report = r.finish();
            assert_eq!(report.stop, StopState::Unconfirmed);
            if interruption == "receipt" {
                assert_eq!(report.observations["unclassified_0125_requests"], 2);
            } else {
                assert_eq!(
                    report.observations["ga60_resume_after_pause_stop_request"],
                    1
                );
            }
            assert_eq!(
                report
                    .observations
                    .contains_key("ga60_busy_again_after_resume_without_new_list"),
                interruption == "none"
            );
        }
    }

    #[test]
    fn travel_timing_uses_whole_frame_interval_and_requires_receipts() {
        let mut header = [0; 36];
        header[..8].copy_from_slice(&[2, 0x11, 0x11, 0x22, 9, 0, 0x1f, 0x40]);
        header[12..14].copy_from_slice(&[2, 0x12]);
        header[24..26].copy_from_slice(&[2, 0x13]);
        let receipt = [0, 3, 0, 0, 0, 0, 189, 0, 12, 0, 0, 0];
        let travel = [2, 0x41, 1, 244, 0, 0, 0, 0, 0, 0, 0, 100];
        for invalid in [
            None,
            Some("lost"),
            Some("mark"),
            Some("gap"),
            Some("reopen"),
        ] {
            let mut r = Replay::default();
            r.observe(0, 2, &header);
            r.observe(1, 0x84, &receipt);
            r.observe(2, 6, &OPEN);
            let mut second = travel;
            if invalid == Some("mark") {
                second[1] = 0x43;
            }
            r.observe(3, 2, [travel, second].as_flattened());
            if invalid != Some("lost") {
                r.observe(4, 0x84, &receipt);
            }
            if invalid == Some("reopen") {
                r.observe(5, 6, &OPEN);
            }
            let end = if invalid == Some("gap") { 101_000 } else { 200 };
            poll(&mut r, end - 2, &BUSY);
            r.observe(end, 6, &STOP);
            r.observe(end + 1, 0x88, &STOP);
            let report = r.finish();
            assert_eq!(report.stop, StopState::Unconfirmed);
            if invalid.is_some() {
                assert!(report.ga60_frame_timing.is_none());
                assert_eq!(report.observations["frame_timing_unresolved"], 1);
            } else {
                let timing = report.ga60_frame_timing.unwrap();
                assert_eq!(
                    (timing.samples, timing.min_excess_us, timing.max_excess_us),
                    (1, 800, 800)
                );
                assert_eq!(report.observations["ga60_frame_travel_exceeds_elapsed"], 1);
            }
        }
    }
}
