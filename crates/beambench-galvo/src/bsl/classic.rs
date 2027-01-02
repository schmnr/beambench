//! Diagnostic decoder for older BSL boards. No transport, command writer,
//! ready state or permission to run a job is exposed by this module.

use std::collections::BTreeMap;

mod evidence;
pub(super) use evidence::version;
mod framing;
mod ga60;
pub use framing::{FrameTiming, M4Timing};
mod simulation;
pub use simulation::simulate;

pub(super) fn refusal(request: &[u8], reply: &[u8]) -> bool {
    matches!(request, [0xfe, 0xff, _, _, _, 0, 0xaa, 0x05 | 0xc1, ..])
        && matches!(reply, [0, 0, 0xff, 0xff, ..])
        && reply.len() == 12
        && request[4..8] == reply[4..8]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Family {
    M4,
    Ga60,
}

impl Family {
    pub(super) fn note(self) -> &'static str {
        match self {
            Self::M4 => " Status resembles an AtomStack M4.",
            Self::Ga60 => " Status resembles a Monport GA60.",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Status {
    flags: u8,
    phase: u8,
    upper: u8,
    capacity: u8,
    family: Option<Family>,
}

impl Status {
    pub(super) fn decode(reply: &[u8]) -> Option<Self> {
        let &[
            1,
            1,
            flags @ (0x26 | 0x2e | 0x0e | 0x4e | 0x66 | 0x6e),
            0,
            phase,
            upper,
            capacity,
            a,
            b,
            c,
            d,
            e,
        ] = reply
        else {
            return None;
        };
        // The last five bytes separate the two observed variants. The
        // flags alone still describe a shape on boards with unknown tails.
        let family = match (flags, [a, b, c, d, e]) {
            (0x4e | 0x66 | 0x6e, [0, 3, 0, 0, 0]) => Some(Family::M4),
            (0x0e | 0x26 | 0x2e, [0, 12, 0, 0, 0]) => Some(Family::Ga60),
            _ => None,
        };
        Some(Self {
            flags,
            family,
            phase,
            upper,
            capacity,
        })
    }

    pub(super) fn family(self) -> Option<Family> {
        self.family
    }

    pub(super) fn shape(self) -> &'static str {
        match self.flags {
            0x26 | 0x2e => "short_12b_idle_pattern",
            0x0e => "short_12b_running_pattern",
            0x4e => "short_12b_m4_pattern_4e",
            0x66 => "short_12b_m4_pattern_66",
            0x6e => "short_12b_m4_pattern_6e",
            _ => unreachable!(),
        }
    }
}

/// Retain the diagnostic labels used in older reports.
pub fn short_status_shape(reply: &[u8]) -> Option<&'static str> {
    Status::decode(reply).map(Status::shape)
}

/// A conservative correlation limit for adjacent packets in recordings.
/// This is neither a device timeout nor an estimate of shutdown latency.
const PAIR_US: u64 = 10_000;

#[derive(Default, Clone, Copy)]
enum List {
    FrameSetup,
    FrameOpened,
    Frame,
    Mark,
    #[default]
    Unknown,
}

#[derive(Clone, Copy)]
enum Pending {
    Framed([u8; 8]),
    Poll,
    Echo,
}

/// An echo is evidence of receipt only. USB observations alone cannot
/// establish whether the source has shut down or buffered moves were lost.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub enum StopState {
    #[default]
    NoRequest,
    #[serde(rename = "Stop Unconfirmed")]
    Unconfirmed,
}

#[derive(Default, Debug, serde::Serialize)]
pub struct Report {
    pub stop: StopState,
    pub observations: BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ga60_frame_timing: Option<FrameTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub m4_frame_timing: Option<M4Timing>,
}

/// Replay a single device in capture order. Never reuse across disconnects.
#[derive(Default)]
pub struct Replay {
    report: Report,
    evidence: evidence::Evidence,
    ga60: ga60::Diagnostics,
    framing: framing::Diagnostics,
    last_us: Option<u64>,
    pending: Option<Pending>,
    ambiguous_echo: bool,
    ambiguous_poll: bool,
    list: List,
    last_status: Option<Status>,
    // Set only for a stop immediately after a busy sample. A list reopen,
    // unrelated transfer or gap breaks the chain.
    interruption: Option<(Family, List, Status)>,
}

fn question(bytes: &[u8], opcode: u8) -> bool {
    bytes.len() == 12 && bytes[..2] == [1, opcode] && bytes[2..] == [0; 10]
}

impl Replay {
    fn count(&mut self, key: &'static str) {
        *self.report.observations.entry(key).or_default() += 1;
    }

    fn lost_echo(&mut self) {
        self.count("stop_echo_missing_or_invalid");
        // No sequence number distinguishes a delayed echo from a retry.
        self.ambiguous_echo = true;
        self.interruption = None;
    }

    pub fn observe(&mut self, us: u64, endpoint: u8, payload: &[u8]) {
        if self.last_us.is_some_and(|last| us < last) {
            self.count("timestamp_regression");
            self.evidence.discontinuity();
            self.ga60.end_segment();
            self.framing.interrupt();
            match self.pending.take() {
                Some(Pending::Echo) => self.lost_echo(),
                Some(Pending::Poll) => self.count("status_unpaired"),
                _ => {}
            }
            if endpoint == 6 && question(payload, 5) {
                self.report.stop = StopState::Unconfirmed;
                self.count("stop_requests");
                self.lost_echo();
            }
            self.ambiguous_poll = true;
            self.list = List::Unknown;
            self.last_status = None;
            self.interruption = None;
            self.ambiguous_echo = true;
            return;
        }
        let gap = self.last_us.replace(us).map_or(0, |last| us - last);
        // Keep list context across bursts, but never across long capture gaps.
        if gap > 100_000 {
            self.list = List::Unknown;
            self.break_receipt_chain();
            self.ga60.end_segment();
            self.framing.interrupt();
        }
        let adjacent = gap <= PAIR_US;
        self.observe_evidence(adjacent, endpoint, payload);
        self.observe_ga60(endpoint, payload);
        if endpoint == 6 {
            self.observe_frame_control(us, payload, adjacent);
        }
        let before = self.last_status.take();
        match self.pending.take() {
            Some(Pending::Echo) => {
                if adjacent && endpoint == 0x88 && question(payload, 5) && !self.ambiguous_echo {
                    self.count("stop_exact_echo");
                    return;
                }
                self.lost_echo();
                if endpoint == 0x88 {
                    self.ambiguous_poll |= payload.starts_with(&[1, 1]);
                    return;
                }
            }
            Some(Pending::Framed(prefix)) => {
                if adjacent && endpoint == 0x88 && refusal(&prefix, payload) {
                    self.count("framed_request_refused");
                    return;
                }
            }
            Some(Pending::Poll) if adjacent && endpoint == 0x88 => {
                if let Some(status) = Status::decode(payload) {
                    if self.ambiguous_poll {
                        self.count("status_ambiguous");
                    } else {
                        self.status(us, status);
                    }
                    return;
                }
                self.count("status_unrecognized");
                self.interruption = None;
                self.ambiguous_poll = true;
                self.ambiguous_echo |= payload.starts_with(&[1, 5]);
                return;
            }
            Some(Pending::Poll) => {
                self.count("status_unpaired");
                self.interruption = None;
                self.ambiguous_poll = true;
                if endpoint == 0x88 && payload.starts_with(&[1, 1]) {
                    return;
                }
            }
            None => {}
        }
        if endpoint == 0x06 && question(payload, 1) {
            if !adjacent {
                self.interruption = None;
            }
            self.pending = Some(Pending::Poll);
            return;
        }
        if self.interruption.take().is_some() {
            self.count("stop_intervening_transfer");
        }
        match endpoint {
            0x06 if question(payload, 5) => {
                self.report.stop = StopState::Unconfirmed;
                self.count("stop_requests");
                self.pending = Some(Pending::Echo);
                let list = std::mem::take(&mut self.list);
                self.evidence.tail_submitted = false;
                match before.filter(|_| adjacent) {
                    Some(
                        prior @ Status {
                            family: Some(f),
                            flags: 0x0e | 0x4e,
                            ..
                        },
                    ) => {
                        self.interruption = Some((f, list, prior));
                        self.count(match list {
                            List::Frame => "stop_after_frame_busy_pattern",
                            List::Mark => "stop_after_mark_busy_pattern",
                            _ => "stop_after_busy_unknown_list",
                        });
                    }
                    Some(Status {
                        family: Some(_), ..
                    }) if matches!(list, List::Mark) => {
                        self.count("stop_after_mark_nonbusy_pattern")
                    }
                    _ => self.count("stop_other_context"),
                }
            }
            0x06 if matches!(payload, [0xfe, 0xff, _, _, _, 0, 0xaa, 0x05 | 0xc1, ..]) => {
                self.pending = Some(Pending::Framed(payload[..8].try_into().unwrap()));
                self.list = List::Unknown;
            }
            // Setup precedes a second list open and a stream of travels.
            0x06 if question(payload, 4) => {
                self.evidence.tail_submitted = false;
                self.list = match self.list {
                    List::FrameSetup => List::FrameOpened,
                    _ => List::Unknown,
                }
            }
            0x88 if payload.starts_with(&[1, 1]) => {
                self.ambiguous_poll = true;
                self.count("status_unpaired");
            }
            0x88 if payload.starts_with(&[1, 5]) => {
                self.ambiguous_echo = true;
                self.count("stop_unpaired_reply");
            }
            0x02 => self.records(us, payload),
            _ => {}
        }
    }

    fn status(&mut self, us: u64, status: Status) {
        self.last_status = Some(status);
        self.progress(status);
        self.ga60.status(status);
        self.framing.status(us, status);
        if let Some(family) = status.family {
            self.count(match family {
                Family::M4 => "m4_status_signature",
                Family::Ga60 => "ga60_status_signature",
            });
        } else {
            self.count("status_unknown_variant");
        }
        if let Some((family, list, prior)) = self.interruption.take() {
            if self.ambiguous_poll || self.ambiguous_echo || self.evidence.conflict {
                self.count("stop_other_status_pattern");
                return;
            }
            if status.family == Some(family) && matches!(status.flags, 0x26 | 0x66) {
                self.evidence.after_reset = Some(family);
            }
            if matches!(list, List::Frame)
                && status.family == Some(family)
                && matches!(status.flags, 0x26 | 0x66)
                && prior.phase == 0x41
                && status.phase == 0
                && prior.capacity < 189
                && status.capacity == 189
            {
                self.count("frame_reset_status_transition");
            }
            self.count(match (list, status.family == Some(family), status.flags) {
                (List::Frame, true, 0x26 | 0x66) => "frame_busy_echo_then_26_or_66",
                (List::Mark, true, 0x26 | 0x66) => "mark_busy_echo_then_26_or_66",
                _ => "stop_other_status_pattern",
            });
        }
    }

    fn records(&mut self, us: u64, payload: &[u8]) {
        let (records, tail) = payload.as_chunks::<12>();
        if records.is_empty() || !tail.is_empty() {
            self.list = List::Unknown;
            self.evidence.tail_submitted = false;
            self.lose_receipt();
            return;
        }
        self.submitted(records);
        self.framing.transfer(us, self.list, records);
        let mut preceding_mark = false;
        for record in records {
            if record.starts_with(&[2, 0x11]) || record.starts_with(&[2, 0x43]) {
                self.evidence.tail_submitted = false;
            }
            match record {
                [2, 0x11, 0, 0x22, 1, ..] | [2, 0x11, 0x11, 0x22, 9, ..]
                    if payload.len() == 36
                        && payload[12..14] == [2, 0x12]
                        && payload[24..26] == [2, 0x13] =>
                {
                    self.list = List::FrameSetup
                }
                [2, 0x41, ..] if matches!(self.list, List::FrameOpened) => self.list = List::Frame,
                [2, 0x11, ..] => self.list = List::Unknown,
                [2, 0x43, ..] => {
                    self.list = List::Mark;
                    self.count("mark_records_submitted");
                }
                // A list epilogue in the same transfer is not evidence the
                // controller executed it, especially if the list was aborted.
                [2, 0x80, rest @ ..] if preceding_mark && *rest == [0; 10] => {
                    self.evidence.tail_submitted = true;
                    self.count("mark_then_0280_submitted");
                }
                _ => {}
            }
            preceding_mark = record.starts_with(&[2, 0x43]);
        }
    }

    pub fn finish(mut self) -> Report {
        match self.pending {
            Some(Pending::Echo) => self.lost_echo(),
            Some(Pending::Poll) => {
                self.count("status_unpaired");
                self.ambiguous_poll = true;
            }
            _ => {}
        }
        self.finish_evidence();
        let resolved = !self.evidence.conflict
            && !self.evidence.receipts_ambiguous()
            && !self.ambiguous_echo
            && !self.ambiguous_poll;
        self.finish_ga60(resolved);
        self.finish_framing(resolved);
        self.report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOP: [u8; 12] = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const OPEN: [u8; 12] = [1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const POLL: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn echo_must_be_exact_adjacent_and_unambiguous() {
        let mut boundary = Replay::default();
        boundary.observe(1, 6, &STOP);
        boundary.observe(1 + PAIR_US, 0x88, &STOP);
        assert_eq!(boundary.finish().observations["stop_exact_echo"], 1);
        let mut bad = STOP;
        bad[11] = 1;
        for (time, ep, reply) in [
            (1, 0x88, &bad[..]),
            (1, 0x88, &STOP[..11]),
            (1, 0x84, &STOP),
            (1, 0x88, &POLL),
            (PAIR_US + 2, 0x88, &STOP),
            (0, 0x88, &STOP),
        ] {
            let mut r = Replay::default();
            r.observe(1, 6, &STOP);
            r.observe(time, ep, reply);
            r.observe(time + 2, 6, &STOP);
            // Could be the first response arriving late.
            r.observe(time + 3, 0x88, &STOP);
            let report = r.finish();
            assert_eq!(report.stop, StopState::Unconfirmed);
            assert_eq!(report.observations["stop_echo_missing_or_invalid"], 2);
            assert!(!report.observations.contains_key("stop_exact_echo"));
            assert!(!report.observations.contains_key("stop_unpaired_reply"));
        }
        let mut r = Replay::default();
        r.observe(0, 6, &bad);
        r.observe(1, 0x88, &STOP);
        let report = r.finish();
        assert_eq!(report.stop, StopState::NoRequest);
        assert_eq!(report.observations["stop_unpaired_reply"], 1);
    }

    #[test]
    fn delayed_status_cannot_be_assigned_to_a_later_poll() {
        let mut r = Replay::default();
        r.observe(1, 6, &POLL);
        r.observe(2, 6, &POLL);
        r.observe(3, 0x88, &[1, 1, 0x4e, 0, 0, 0, 0, 0, 3, 0, 0, 0]);
        r.observe(4, 6, &STOP);
        r.observe(5, 0x88, &STOP);
        let report = r.finish();
        assert_eq!(report.observations["status_ambiguous"], 1);
        assert_eq!(report.observations["stop_other_context"], 1);
        assert!(!report.observations.contains_key("m4_status_signature"));

        let mut r = Replay::default();
        r.observe(2, 6, &POLL);
        r.observe(1, 6, &STOP);
        let report = r.finish();
        assert_eq!(report.stop, StopState::Unconfirmed);
        assert_eq!(report.observations["status_unpaired"], 1);
        assert_eq!(report.observations["stop_echo_missing_or_invalid"], 1);
    }

    #[test]
    fn only_a_direct_same_variant_poll_links_a_frame_interruption() {
        for (flags, tail) in [(0x0e, 12), (0x4e, 3)] {
            for (reopen, mixed, gap) in [
                (false, false, 0),
                (true, false, 0),
                (false, true, 0),
                (false, false, 100_001),
            ] {
                let mut r = Replay::default();
                let mut setup = [0; 36];
                let header = if tail == 12 {
                    [2, 0x11, 0x11, 0x22, 9]
                } else {
                    [2, 0x11, 0, 0x22, 1]
                };
                setup[..5].copy_from_slice(&header);
                setup[12..14].copy_from_slice(&[2, 0x12]);
                setup[24..26].copy_from_slice(&[2, 0x13]);
                r.observe(0, 2, &setup);
                r.observe(10, 6, &OPEN);
                r.observe(20, 2, &[2, 0x41, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                r.observe(gap + 30, 6, &POLL);
                r.observe(gap + 40, 0x88, &[1, 1, flags, 0, 0, 0, 0, 0, tail, 0, 0, 0]);
                r.observe(gap + 50, 6, &STOP);
                r.observe(gap + 60, 0x88, &STOP);
                if reopen {
                    r.observe(gap + 65, 6, &OPEN);
                }
                r.observe(gap + 70, 6, &POLL);
                r.observe(
                    gap + 80,
                    0x88,
                    &[
                        1,
                        1,
                        flags + 0x18,
                        0,
                        0,
                        0,
                        0,
                        0,
                        if mixed { 7 } else { tail },
                        0,
                        0,
                        0,
                    ],
                );
                let report = r.finish();
                assert_eq!(report.stop, StopState::Unconfirmed);
                assert_eq!(
                    report
                        .observations
                        .contains_key("frame_busy_echo_then_26_or_66"),
                    !reopen && !mixed && gap == 0
                );
            }
        }
    }

    #[test]
    fn a_mark_and_a_later_transfer_do_not_make_one_epilogue() {
        let mut r = Replay::default();
        r.observe(0, 2, &[2, 0x43, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        r.observe(1, 2, &[2, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        r.observe(2, 6, &POLL);
        let report = r.finish();
        assert!(!report.observations.contains_key("mark_then_0280_submitted"));
        assert_eq!(report.observations["status_unpaired"], 1);
    }
}
