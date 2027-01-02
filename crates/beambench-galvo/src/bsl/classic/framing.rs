//! Host submission timing only. No receipt, counter or timing estimate
//! establishes accepted queue depth, completed motion or source state.
use super::{Family, List, Replay, Status, question};
use serde::Serialize;
use std::collections::VecDeque;

const WINDOW_US: u64 = 1_500_000;
const MAX_EVENTS: usize = 32_768;
const MAX_DETAILS: usize = 16;

#[derive(Debug, Default, Serialize)]
pub struct FrameTiming {
    pub samples: usize,
    pub min_excess_us: u64,
    pub max_excess_us: u64,
}

impl FrameTiming {
    fn add(&mut self, excess: u64) {
        if self.samples == 0 || excess < self.min_excess_us {
            self.min_excess_us = excess;
        }
        self.samples += 1;
        self.max_excess_us = self.max_excess_us.max(excess);
    }
}

#[derive(Debug, Default, Serialize)]
pub struct M4Timing {
    #[serde(flatten)]
    summary: FrameTiming,
    previous_counter_runs: usize,
    current_counter_runs: usize,
    inconclusive_counter_runs: usize,
    runs: Vec<M4Run>,
    details_omitted: usize,
}

#[derive(Debug, Serialize)]
struct M4Run {
    elapsed_us: u64,
    submitted_travel_us: u64,
    counter_pattern: Delta,
    final_1500ms: Option<Pacing>,
    window_overflow: bool,
}

#[derive(Debug, Serialize)]
struct Pacing {
    submitted_travel_us: u64,
    submitted_dwell_us: u64,
    status_samples: usize,
    first_low: u8,
    last_low: u8,
    min_low: u8,
    max_low: u8,
    min_upper: u8,
    max_upper: u8,
}

enum Event {
    Batch { travel: u64, dwell: u64 },
    Poll { upper: u8, low: u8 },
}

#[derive(Default)]
struct Window {
    events: VecDeque<(u64, Event)>,
    overflow: bool,
}

impl Window {
    fn push(&mut self, us: u64, event: Event) {
        if self.overflow {
            return;
        }
        self.expire(us);
        if self.events.len() == MAX_EVENTS {
            self.overflow = true;
            self.events.clear();
            return;
        }
        self.events.push_back((us, event));
    }

    fn expire(&mut self, us: u64) {
        while self
            .events
            .front()
            .is_some_and(|(t, _)| us.saturating_sub(*t) > WINDOW_US)
        {
            self.events.pop_front();
        }
    }

    fn finish(mut self, stop_us: u64, elapsed: u64) -> Option<Pacing> {
        if self.overflow || elapsed < WINDOW_US {
            return None;
        }
        // Include a whole batch at its USB write timestamp, including the
        // left boundary. Never spread it over inferred execution times.
        self.expire(stop_us);
        let mut travel = 0;
        let mut dwell = 0;
        let mut summary: Option<Pacing> = None;
        for (_, event) in self.events {
            match event {
                Event::Batch {
                    travel: t,
                    dwell: d,
                } => {
                    travel += t;
                    dwell += d;
                }
                Event::Poll { upper, low } => {
                    let s = summary.get_or_insert(Pacing {
                        submitted_travel_us: 0,
                        submitted_dwell_us: 0,
                        status_samples: 0,
                        first_low: low,
                        last_low: low,
                        min_low: low,
                        max_low: low,
                        min_upper: upper,
                        max_upper: upper,
                    });
                    s.status_samples += 1;
                    s.last_low = low;
                    s.min_low = s.min_low.min(low);
                    s.max_low = s.max_low.max(low);
                    s.min_upper = s.min_upper.min(upper);
                    s.max_upper = s.max_upper.max(upper);
                }
            }
        }
        let mut summary = summary?;
        summary.submitted_travel_us = travel;
        summary.submitted_dwell_us = dwell;
        Some(summary)
    }
}

#[derive(Debug, Default, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Delta {
    #[default]
    Inconclusive,
    Previous,
    Current,
    Inconsistent,
}

struct Frame {
    family: Family,
    start_us: u64,
    travel_us: u64,
    delta: Delta,
    window: Window,
}

#[derive(Default)]
pub(super) struct Diagnostics {
    active: Option<Frame>,
    headers: usize,
    ga60: FrameTiming,
    m4: M4Timing,
    inconsistent: usize,
    ga60_excess: usize,
    m4_excess: usize,
}

impl Diagnostics {
    pub(super) fn interrupt(&mut self) {
        self.active = None;
    }

    pub(super) fn transfer(&mut self, us: u64, list: List, records: &[[u8; 12]]) {
        if let [
            [2, 0x11, kind, 0x22, flags, 0, 0x1f, 0x40, 0, 0, 0, 0],
            [2, 0x12, ..],
            [2, 0x13, ..],
        ] = records
        {
            let family = match (*kind, *flags) {
                (0, 1) => Family::M4,
                (0x11, 9) => Family::Ga60,
                _ => return self.interrupt(),
            };
            self.headers += 1;
            self.active = Some(Frame {
                family,
                start_us: us,
                travel_us: 0,
                delta: Delta::Inconclusive,
                window: Window::default(),
            });
            return;
        }
        let Some(frame) = &mut self.active else {
            return;
        };
        if !matches!(list, List::FrameOpened | List::Frame) {
            return self.interrupt();
        }
        let mut travel = 0u64;
        let mut dwell = 0u64;
        for record in records {
            let [2, 0x41, hi, lo, _, _, _, _, 0, 0, a, b] = *record else {
                return self.interrupt();
            };
            travel += u64::from(u16::from_be_bytes([hi, lo]));
            dwell += u64::from(u16::from_be_bytes([a, b]));
        }
        let Some(total) = frame.travel_us.checked_add(travel) else {
            return self.interrupt();
        };
        frame.travel_us = total;
        if frame.family == Family::M4 {
            frame.window.push(us, Event::Batch { travel, dwell });
        }
    }

    pub(super) fn status(&mut self, us: u64, status: Status) {
        if let Some(frame) = &mut self.active
            && frame.family == Family::M4
        {
            frame.window.push(
                us,
                Event::Poll {
                    upper: status.upper,
                    low: status.capacity,
                },
            );
        }
    }

    // Compare only within one opened travel stream. Equal batch sizes
    // can't disambiguate lagging counters. A different list may differ.
    pub(super) fn delta(&mut self, previous: bool, current: bool) {
        let Some(frame) = &mut self.active else {
            return;
        };
        if frame.family != Family::M4 {
            return;
        }
        frame.delta = match (frame.delta, previous, current) {
            (d, true, true) => d,
            (Delta::Inconclusive | Delta::Previous, true, false) => Delta::Previous,
            (Delta::Inconclusive | Delta::Current, false, true) => Delta::Current,
            _ => Delta::Inconsistent,
        };
    }

    fn stop(&mut self, us: u64, status: Option<Status>) {
        let Some(frame) = self.active.take() else {
            return;
        };
        let Some(Status {
            family: Some(family),
            flags: 0x0e | 0x4e,
            phase: 0x41,
            ..
        }) = status
        else {
            return;
        };
        if frame.family != family || frame.travel_us == 0 {
            return;
        }
        let Some(elapsed) = us.checked_sub(frame.start_us) else {
            return;
        };
        if elapsed == 0 {
            return;
        }
        // Omit dwell and allow the entire interval since the setup header.
        let excess = frame.travel_us.saturating_sub(elapsed);
        match family {
            Family::Ga60 => {
                self.ga60.add(excess);
                self.ga60_excess += usize::from(excess > 0);
            }
            Family::M4 => {
                match frame.delta {
                    Delta::Inconsistent => {
                        self.inconsistent += 1;
                        return;
                    }
                    Delta::Previous => self.m4.previous_counter_runs += 1,
                    Delta::Current => self.m4.current_counter_runs += 1,
                    Delta::Inconclusive => self.m4.inconclusive_counter_runs += 1,
                }
                self.m4.summary.add(excess);
                self.m4_excess += usize::from(excess > 0);
                if self.m4.runs.len() < MAX_DETAILS {
                    self.m4.runs.push(M4Run {
                        elapsed_us: elapsed,
                        submitted_travel_us: frame.travel_us,
                        counter_pattern: frame.delta,
                        window_overflow: frame.window.overflow,
                        final_1500ms: frame.window.finish(us, elapsed),
                    });
                } else {
                    self.m4.details_omitted += 1;
                }
            }
        }
    }
}

impl Replay {
    pub(super) fn observe_frame_control(&mut self, us: u64, payload: &[u8], adjacent: bool) {
        if question(payload, 1) {
            return;
        }
        if question(payload, 5) {
            let prior = self
                .last_status
                .filter(|_| adjacent && matches!(self.list, List::Frame));
            self.framing.stop(us, prior);
        } else if !matches!(self.list, List::FrameSetup)
            || !(question(payload, 4) || matches!(payload, [1, 0x11, ..]) && payload.len() == 12)
        {
            self.framing.interrupt();
        }
    }

    pub(super) fn finish_framing(&mut self, resolved: bool) {
        let d = std::mem::take(&mut self.framing);
        let mut unresolved = d.headers;
        if resolved {
            unresolved -= d.ga60.samples + d.m4.summary.samples;
            for (key, value) in [
                ("ga60_frame_travel_exceeds_elapsed", d.ga60_excess),
                ("m4_frame_travel_exceeds_elapsed", d.m4_excess),
                ("m4_frame_counter_inconsistent", d.inconsistent),
            ] {
                if value > 0 {
                    self.report.observations.insert(key, value);
                }
            }
            self.report.ga60_frame_timing = (d.ga60.samples > 0).then_some(d.ga60);
            self.report.m4_frame_timing = (d.m4.summary.samples > 0).then_some(d.m4);
        }
        if unresolved > 0 {
            self.report
                .observations
                .insert("frame_timing_unresolved", unresolved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::classic::StopState;

    const OPEN: [u8; 12] = [1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const STOP: [u8; 12] = [1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const POLL: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const BUSY: [u8; 12] = [1, 1, 0x4e, 0, 0x41, 255, 3, 0, 3, 0, 0, 0];
    const PAUSE: [u8; 12] = [1, 0x25, 0x55, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const TRAVEL: [u8; 12] = [2, 0x41, 1, 10, 0, 0, 0, 0, 0, 0, 0, 100];

    fn receipt(r: &mut Replay, us: u64, counter: u16, tail: u8) {
        let [hi, lo] = counter.to_be_bytes();
        r.observe(us, 0x84, &[0, 3, hi, lo, 0, 255, 63, 0, tail, 0, 0, 0]);
    }

    fn begin(r: &mut Replay, us: u64) {
        let mut setup = [0; 36];
        setup[..8].copy_from_slice(&[2, 0x11, 0, 0x22, 1, 0, 0x1f, 0x40]);
        setup[12..14].copy_from_slice(&[2, 0x12]);
        setup[24..26].copy_from_slice(&[2, 0x13]);
        r.observe(us, 2, &setup);
        receipt(r, us + 1, 0, 3);
        r.observe(us + 2, 6, &OPEN);
        r.observe(us + 3, 2, [TRAVEL; 2].as_flattened());
        receipt(r, us + 4, 10, 3);
    }

    fn stop(r: &mut Replay, us: u64, status: &[u8]) {
        r.observe(us - 2, 6, &POLL);
        r.observe(us - 1, 0x88, status);
        r.observe(us, 6, &STOP);
        r.observe(us + 1, 0x88, &STOP);
    }

    #[test]
    fn pacing_uses_whole_writes_in_the_final_window_and_separate_status_bytes() {
        let mut r = Replay::default();
        begin(&mut r, 0);
        // One batch just before, one exactly on the left boundary.
        r.observe(98, 2, &TRAVEL);
        receipt(&mut r, 99, 22, 3);
        r.observe(100, 2, &TRAVEL);
        receipt(&mut r, 101, 28, 3);
        for i in 0..15 {
            let mut sample = BUSY;
            sample[5] = 0x0f;
            sample[6] = 14 - i;
            let t = 200 + u64::from(i) * 100_000;
            r.observe(t, 6, &POLL);
            r.observe(t + 1, 0x88, &sample);
        }
        stop(&mut r, WINDOW_US + 100, &BUSY);
        let report = r.finish();
        assert_eq!(report.stop, StopState::Unconfirmed);
        assert!(report.ga60_frame_timing.is_none());
        let timing = report.m4_frame_timing.unwrap();
        assert_eq!(timing.summary.max_excess_us, 0);
        let run = &timing.runs[0];
        assert_eq!(run.submitted_travel_us, 4 * 266);
        assert_eq!(run.counter_pattern, Delta::Previous);
        let w = run.final_1500ms.as_ref().unwrap();
        assert_eq!((w.submitted_travel_us, w.submitted_dwell_us), (266, 100));
        assert_eq!(w.status_samples, 16);
        assert_eq!(
            (w.first_low, w.last_low, w.min_low, w.max_low),
            (14, 3, 0, 14)
        );
        assert_eq!((w.min_upper, w.max_upper), (15, 255));
    }

    #[test]
    fn inconsistent_travel_receipts_only_exclude_the_affected_run() {
        let mut r = Replay::default();
        // The setup receipt must not participate in the travel comparison.
        r.observe(0, 2, &TRAVEL);
        receipt(&mut r, 1, 100, 3);
        for (start, counter) in [(2, 16), (100, 19), (200, 22)] {
            begin(&mut r, start);
            r.observe(start + 5, 2, &TRAVEL);
            receipt(&mut r, start + 6, counter, 3);
            stop(&mut r, start + 10, &BUSY);
        }
        let report = r.finish();
        let timing = report.m4_frame_timing.unwrap();
        assert_eq!(timing.summary.samples, 2);
        assert_eq!(
            (timing.summary.min_excess_us, timing.summary.max_excess_us),
            (788, 788)
        );
        assert_eq!(timing.runs[0].counter_pattern, Delta::Current);
        assert_eq!(timing.runs[1].counter_pattern, Delta::Previous);
        assert!(timing.runs.iter().all(|r| r.final_1500ms.is_none()));
        assert_eq!(report.observations["m4_frame_counter_inconsistent"], 1);
        assert_eq!(report.observations["frame_timing_unresolved"], 1);
        assert_eq!(report.observations["m4_frame_travel_exceeds_elapsed"], 2);
        assert_eq!(report.stop, StopState::Unconfirmed);
    }

    #[test]
    fn never_promote_overlapping_status_flags_or_mixed_signatures() {
        for fault in [
            "flags",
            "tail",
            "receipt",
            "version",
            "missing",
            "pause",
            "gap",
            "stale",
            "mixed_deltas",
            "mark",
        ] {
            let mut r = Replay::default();
            begin(&mut r, 0);
            let mut sample = BUSY;
            match fault {
                "flags" => sample[2] = 0x0e,
                "tail" => sample[8] = 12,
                "receipt" => {
                    r.observe(5, 2, &TRAVEL);
                    receipt(&mut r, 6, 16, 12);
                }
                "version" => {
                    stop(&mut r, 8, &BUSY);
                    r.observe(10, 6, &[1, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                    r.observe(11, 0x88, &[1, 16, 5, 18, 8, 13, 0, 0, 0, 0, 0, 0]);
                }
                "missing" => r.observe(5, 2, &TRAVEL),
                "pause" => r.observe(5, 6, &PAUSE),
                "mixed_deltas" => {
                    r.observe(5, 2, &TRAVEL);
                    receipt(&mut r, 6, 16, 3);
                    r.observe(7, 2, [TRAVEL; 2].as_flattened());
                    receipt(&mut r, 8, 22, 3);
                }
                "mark" => {
                    r.observe(5, 2, &[2, 0x43, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                    receipt(&mut r, 6, 16, 3);
                }
                _ => {}
            }
            if fault == "stale" {
                r.observe(6, 6, &POLL);
                r.observe(7, 0x88, &BUSY);
                r.observe(8, 0x88, &PAUSE);
                r.observe(9, 6, &STOP);
                r.observe(10, 0x88, &STOP);
            } else if fault != "version" {
                stop(&mut r, if fault == "gap" { 101_000 } else { 15 }, &sample);
            }
            let report = r.finish();
            assert_eq!(report.stop, StopState::Unconfirmed);
            assert!(
                report.m4_frame_timing.is_none() && report.ga60_frame_timing.is_none(),
                "{fault}"
            );
            assert_eq!(report.observations["frame_timing_unresolved"], 1);
            assert!(!report.observations.contains_key("ga60_pause_requests"));
            if matches!(fault, "receipt" | "version") {
                assert_eq!(report.observations["mixed_controller_signatures"], 1);
            }
            if matches!(fault, "tail" | "flags") {
                assert_eq!(report.observations["status_unknown_variant"], 1);
            }
            if fault == "pause" {
                assert_eq!(report.observations["unclassified_0125_requests"], 1);
            }
        }
    }

    #[test]
    fn bounded_diagnostics_never_publish_a_partial_window_as_complete() {
        let mut r = Replay::default();
        begin(&mut r, 0);
        for _ in 0..MAX_EVENTS {
            r.observe(5, 6, &POLL);
            r.observe(5, 0x88, &BUSY);
        }
        stop(&mut r, 10, &BUSY);
        for i in 1..=MAX_DETAILS as u64 {
            begin(&mut r, i * 20);
            stop(&mut r, i * 20 + 10, &BUSY);
        }
        let timing = r.finish().m4_frame_timing.unwrap();
        assert_eq!(timing.summary.samples, MAX_DETAILS + 1);
        assert_eq!(timing.inconclusive_counter_runs, MAX_DETAILS + 1);
        assert_eq!(timing.details_omitted, 1);
        assert_eq!(timing.runs.len(), MAX_DETAILS);
        assert!(timing.runs[0].window_overflow);
        assert!(timing.runs[0].final_1500ms.is_none());
    }
}
