//! Pure command/response sequencing for a read-only Marlin identity probe.

use beambench_gcode::LineProtocolEvent;

use crate::MarlinIdentity;

pub const MARLIN_IDENTITY_COMMAND: &str = "M115";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarlinIdentityProbeOutcome {
    Succeeded,
    Rejected,
    RetryRequested,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarlinIdentityProbeResult {
    pub identity: MarlinIdentity,
    pub outcome: MarlinIdentityProbeOutcome,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ProbePhase {
    #[default]
    NotStarted,
    WaitingForAcknowledgement,
    Complete(MarlinIdentityProbeOutcome),
}

/// Deterministic M115 probe state machine. Transport deadlines are owned by
/// the future Marlin session so transcript tests need no clock or hardware.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarlinIdentityProbeSequence {
    phase: ProbePhase,
}

impl MarlinIdentityProbeSequence {
    pub fn begin(&mut self) -> Option<&'static str> {
        if self.phase != ProbePhase::NotStarted {
            return None;
        }
        self.phase = ProbePhase::WaitingForAcknowledgement;
        Some(MARLIN_IDENTITY_COMMAND)
    }

    pub fn observe(&mut self, event: &LineProtocolEvent) {
        if self.phase != ProbePhase::WaitingForAcknowledgement {
            return;
        }
        self.phase = match event {
            LineProtocolEvent::Acknowledged { .. } => {
                ProbePhase::Complete(MarlinIdentityProbeOutcome::Succeeded)
            }
            LineProtocolEvent::CommandError { .. } => {
                ProbePhase::Complete(MarlinIdentityProbeOutcome::Rejected)
            }
            LineProtocolEvent::RetryRequested { .. } => {
                ProbePhase::Complete(MarlinIdentityProbeOutcome::RetryRequested)
            }
            LineProtocolEvent::Busy { .. } | LineProtocolEvent::Informational { .. } => return,
        };
    }

    pub fn timeout(&mut self) {
        if self.phase == ProbePhase::WaitingForAcknowledgement {
            self.phase = ProbePhase::Complete(MarlinIdentityProbeOutcome::TimedOut);
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self.phase, ProbePhase::Complete(_))
    }

    pub fn finish(self, identity: MarlinIdentity) -> Option<MarlinIdentityProbeResult> {
        let ProbePhase::Complete(outcome) = self.phase else {
            return None;
        };
        Some(MarlinIdentityProbeResult { identity, outcome })
    }
}

/// Some controllers append a separate acknowledgement to each unsolicited
/// status report. Keep the debt across reads, even when a report is split
/// across ticks. A missing reply must cause a timeout, never advance a job.
#[derive(Default)]
pub(crate) struct Replies {
    pending_status: usize,
}

pub(crate) fn status_value(line: &str) -> Option<&str> {
    let line = line.trim();
    let line = if line
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("echo:"))
    {
        line[5..].trim_start()
    } else {
        line
    };
    let key = line.split([':', '=', ' ', '\t']).next()?;
    (key.eq_ignore_ascii_case("sys_status") || key.eq_ignore_ascii_case("sys_staus"))
        .then(|| line[key.len()..].trim_start_matches([':', '=', ' ', '\t']))
}

impl Replies {
    pub(crate) fn classify(&mut self, line: &str) -> Option<LineProtocolEvent> {
        if status_value(line).is_some() {
            self.pending_status = self.pending_status.saturating_add(1);
            return None;
        }
        let event = beambench_gcode::classify_marlin_response(line);
        if self.pending_status > 0 && matches!(event, LineProtocolEvent::Acknowledged { .. }) {
            self.pending_status -= 1;
            return None;
        }
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use beambench_gcode::classify_marlin_response;

    use super::*;

    #[test]
    fn m115_probe_waits_through_information_and_busy_lines() {
        let mut probe = MarlinIdentityProbeSequence::default();
        assert_eq!(probe.begin(), Some("M115"));
        assert_eq!(probe.begin(), None);

        probe.observe(&classify_marlin_response("FIRMWARE_NAME:Marlin 2.1.3"));
        probe.observe(&classify_marlin_response("busy: processing"));
        assert!(!probe.is_complete());

        probe.observe(&classify_marlin_response("ok"));
        assert!(probe.is_complete());
        assert_eq!(
            probe.finish(MarlinIdentity::default()).unwrap().outcome,
            MarlinIdentityProbeOutcome::Succeeded
        );
    }

    #[test]
    fn errors_resends_and_timeouts_have_distinct_outcomes() {
        let outcome_for = |line: &str| {
            let mut probe = MarlinIdentityProbeSequence::default();
            probe.begin();
            probe.observe(&classify_marlin_response(line));
            probe.finish(MarlinIdentity::default()).unwrap().outcome
        };

        assert_eq!(
            outcome_for("Error:Unknown command: M115"),
            MarlinIdentityProbeOutcome::Rejected
        );
        assert_eq!(
            outcome_for("Resend: 7"),
            MarlinIdentityProbeOutcome::RetryRequested
        );

        let mut timed_out = MarlinIdentityProbeSequence::default();
        timed_out.begin();
        timed_out.timeout();
        assert_eq!(
            timed_out.finish(MarlinIdentity::default()).unwrap().outcome,
            MarlinIdentityProbeOutcome::TimedOut
        );
    }
}
