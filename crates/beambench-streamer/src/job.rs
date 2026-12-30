//! Job controller — orchestrates the lifecycle of a streaming job.

use crate::engine::{SentLine, StreamingEngine};
use crate::error::StreamerError;
use crate::progress::ProgressTracker;
use crate::resend::{
    FLUSH_LINE, FLUSH_REPLY_TIMEOUT, MAX_RESEND_ATTEMPTS, position_tolerance_mm,
    reported_position_mm, resend_refusal, within_tolerance,
};
use beambench_common::ConsoleEntry;
use beambench_common::machine::{
    GrblPause, JobProgress, JobProgressBucket, JobState, MachineRunState,
};
#[cfg(test)]
use beambench_grbl::generate_gcode;
use beambench_grbl::modal::LineEnd;
use beambench_grbl::parser::GrblResponse;
use beambench_grbl::{GcodeConfig, GcodeSpool, GrblSession, RecoverableGcode};
use beambench_planner::{ExecutionPlan, PlanSegment};
use std::time::{Duration, Instant};
use tracing::warn;

/// How often to query controller status during a job. Keeps the UI's
/// machine state live while streaming and gives the completion gate fresh
/// reports to act on.
const STATUS_POLL_INTERVAL: Duration = Duration::from_millis(200);
/// Leave time for several send windows between routine polls on controllers
/// whose serial responses can overlap.
const SEPARATE_STATUS_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Probe a stalled or planner-limited controller even if replies haven't drained.
const STATUS_DRAIN_LIMIT: Duration = Duration::from_millis(750);
const IDLE_ACK_DESYNC_REPORT_LIMIT: u8 = 5;
/// A controller that accepts writes but answers no status query for this
/// long during a job is treated as lost. GRBL answers `?` immediately even
/// while executing long moves or dwells. Matches the idle health timeout.
const STATUS_RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);

/// Orchestrates a complete job lifecycle: prepare → start → tick → complete.
pub struct JobController {
    engine: StreamingEngine,
    progress: ProgressTracker,
    last_status_poll: Option<Instant>,
    separate_status_queries: bool,
    status_drain_started: Option<Instant>,
    /// Status-report count when all lines became acknowledged. Completion
    /// requires a report RECEIVED AFTER this point: `last_status` may hold a
    /// stale pre-job Idle, and trusting it would mark jobs complete while
    /// the machine is still executing buffered motion.
    awaiting_idle_baseline: Option<u64>,
    /// Status-report count at job start. Used to distinguish fresh job-time
    /// Idle reports from the pre-job Idle snapshot held by the session.
    job_start_status_baseline: u64,
    /// Number of fresh Idle reports observed while bytes are still in flight.
    /// This catches a serial/ack desync where GRBL has drained the job window
    /// and gone Idle but Beam Bench is still waiting for missing `ok`s.
    idle_ack_desync_reports: u8,
    idle_ack_desync_started: Option<Instant>,
    last_idle_ack_desync_status_count: u64,
    /// How long status queries may go unanswered before the job fails.
    pub(crate) status_timeout: Duration,
    /// Spindle stop override already sent for the current pause.
    spindle_stop_sent: bool,
    /// Only set once the controller reports its own hold or door status.
    grbl_pause: Option<GrblPause>,
    /// Recovery of lines the controller lost (see `crate::resend`).
    resend: ResendState,
    /// Flush lines sent in this job.
    resend_attempts: u8,
    /// First unacknowledged line when the last flush was sent.
    last_lost_first_line: Option<usize>,
    /// How long the flush line may go unanswered before the job fails.
    pub(crate) flush_reply_timeout: Duration,
}

/// Where a resend of lines the controller lost stands.
#[derive(Debug)]
enum ResendState {
    Idle,
    /// The flush line is out; its one reply must be an error. `decided_at`
    /// is where the head was when the resend was decided. `moved` records a
    /// status other than Idle since then, which ends the attempt.
    Flushing {
        sent_at: Instant,
        decided_at: LineEnd,
        moved: bool,
    },
    /// The flush was rejected with `reply`; the next fresh status must show
    /// the head still Idle where the last acknowledged line left it and
    /// where it was when the resend was decided.
    Confirming {
        status_baseline: u64,
        reply: String,
        decided_at: LineEnd,
    },
    /// Paused while flushing: take the flush reply so it never fails the job.
    SwallowReply {
        sent_at: Instant,
    },
}

impl JobController {
    /// Prepare a job from an execution plan.
    pub fn prepare(plan: &ExecutionPlan, config: &GcodeConfig) -> Result<Self, StreamerError> {
        let spool = GcodeSpool::generate(plan, config)?;
        Ok(Self::from_plan_spool(spool, plan, config))
    }

    /// Like `prepare`, but keeps the generated G-code as the file `path` so the
    /// job can be continued after a stop.
    pub fn prepare_recoverable(
        plan: &ExecutionPlan,
        config: &GcodeConfig,
        path: &std::path::Path,
    ) -> Result<(Self, RecoverableGcode), StreamerError> {
        let (spool, saved) = GcodeSpool::generate_recoverable(plan, config, path)?;
        Ok((Self::from_plan_spool(spool, plan, config), saved))
    }

    /// A job that streams a continuation spool. It has no progress buckets or
    /// duration estimate.
    pub fn from_continuation(
        spool: GcodeSpool,
        transfer_mode: beambench_core::TransferMode,
    ) -> Self {
        let total = spool.len();
        let engine = StreamingEngine::from_spool(spool, transfer_mode);
        Self::from_parts(engine, ProgressTracker::new(total))
    }

    fn from_plan_spool(spool: GcodeSpool, plan: &ExecutionPlan, config: &GcodeConfig) -> Self {
        let total = spool.len();
        let engine = StreamingEngine::from_spool(spool, config.transfer_mode);
        let progress = ProgressTracker::with_buckets_and_duration(
            total,
            build_progress_buckets(plan),
            Some(plan.estimated_duration_secs),
        );
        Self::from_parts(engine, progress)
    }

    /// A job streaming exactly `lines`.
    #[cfg(test)]
    pub(crate) fn from_lines_for_test(
        lines: Vec<String>,
        transfer_mode: beambench_core::TransferMode,
    ) -> Self {
        let progress = ProgressTracker::new(lines.len());
        let engine = StreamingEngine::new_with_transfer_mode(lines, transfer_mode);
        Self::from_parts(engine, progress)
    }

    fn from_parts(engine: StreamingEngine, progress: ProgressTracker) -> Self {
        Self {
            engine,
            progress,
            last_status_poll: None,
            separate_status_queries: false,
            status_drain_started: None,
            awaiting_idle_baseline: None,
            job_start_status_baseline: 0,
            idle_ack_desync_reports: 0,
            idle_ack_desync_started: None,
            last_idle_ack_desync_status_count: 0,
            status_timeout: STATUS_RESPONSE_TIMEOUT,
            spindle_stop_sent: false,
            grbl_pause: None,
            resend: ResendState::Idle,
            resend_attempts: 0,
            last_lost_first_line: None,
            flush_reply_timeout: FLUSH_REPLY_TIMEOUT,
        }
    }

    /// Start the job.
    pub fn start(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        self.start_with_status_query_separation(session, false)
    }

    /// Start with optional separation between status queries and command replies.
    pub fn start_with_status_query_separation(
        &mut self,
        session: &mut GrblSession,
        separate_status_queries: bool,
    ) -> Result<(), StreamerError> {
        if let Some(age) = session.status_response_wait_age()
            && age > self.status_timeout
        {
            let message = format!(
                "The controller has not answered a status request for {} seconds. The job did not start. Check the machine and the connection.",
                age.as_secs()
            );
            self.engine.fail(message.clone(), &mut self.progress);
            return Err(StreamerError::JobFailed(message));
        }
        session.start_running()?;
        self.progress.set_state(JobState::Running);
        self.separate_status_queries = separate_status_queries;
        self.last_status_poll = separate_status_queries.then(Instant::now);
        self.status_drain_started = None;
        self.awaiting_idle_baseline = None;
        self.job_start_status_baseline = session.status_report_count();
        self.idle_ack_desync_reports = 0;
        self.idle_ack_desync_started = None;
        self.last_idle_ack_desync_status_count = self.job_start_status_baseline;
        // A status request from idle may still be outstanding at Start.
        if !separate_status_queries || session.status_response_wait_age().is_none() {
            self.engine.send_tick(session, &mut self.progress)?;
        }
        Ok(())
    }

    /// Process one tick: handle responses and send more commands.
    pub fn tick(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        // A pause can fail between ticks. Leave the first failure intact for
        // service cleanup even if the controller has since reported Hold.
        if self.engine.is_failed() {
            self.resend = ResendState::Idle;
            return Ok(());
        }
        // Apply replies in wire order. A later read failure must not discard
        // earlier acknowledgements or replace the controller's first error.
        let previous_status_count = session.status_report_count();
        while let Some(response) = session.poll_response()? {
            if self.take_flush_reply(&response, session)? {
                continue;
            }
            let acknowledged =
                matches!(response, GrblResponse::Ok) && self.engine.bytes_in_flight() > 0;
            self.engine.handle_response(&response, &mut self.progress)?;
            if acknowledged
                || matches!(&response, GrblResponse::Status(status) if status.run_state != MachineRunState::Idle)
            {
                self.reset_idle_ack_desync(session);
            }
            if matches!(response, GrblResponse::Status(_)) {
                self.observe_suspension(session)?;
                self.note_status_while_flushing(session);
                self.confirm_resend(session)?;
            }
        }
        if let ResendState::Flushing { sent_at, .. } | ResendState::SwallowReply { sent_at } =
            self.resend
            && sent_at.elapsed() >= self.flush_reply_timeout
        {
            let reason = if matches!(self.resend, ResendState::Flushing { moved: true, .. }) {
                "head moved after flush"
            } else {
                "no reply to flush"
            };
            return self.refuse_resend(reason);
        }

        // An acknowledgement may free buffer space without answering the
        // outstanding status query. Never refill that space after timeout.
        // The idle health check does not run during a job, so detect a
        // controller (or Wi-Fi bridge) that accepts writes but went silent.
        if let Some(age) = session.status_response_wait_age()
            && age > self.status_timeout
            && !self.engine.homing_in_flight()
        {
            let message = format!(
                "The controller stopped responding for {} seconds during the job. Streaming stopped. {} Check the machine and the connection.",
                age.as_secs(),
                self.pending_line_context()
            );
            self.engine.fail(message.clone(), &mut self.progress);
            return Err(StreamerError::JobFailed(message));
        }

        if self.separate_status_queries {
            // A fresh Idle from a drained window cannot confirm a stall for
            // commands we have not sent yet.
            self.fail_if_idle_with_unacknowledged_bytes(session)?;
            self.tick_with_separate_status_queries(session)?;
        } else {
            // Nothing new goes out while a resend is under way.
            if matches!(self.resend, ResendState::Idle) {
                self.engine.send_tick(session, &mut self.progress)?;
            }
            if self
                .last_status_poll
                .is_none_or(|at| at.elapsed() >= STATUS_POLL_INTERVAL)
            {
                session.poll_status()?;
                self.last_status_poll = Some(Instant::now());
            }
        }

        // The stop override toggles. Never act on a cached pre-resume Hold.
        if session.status_report_count() != previous_status_count {
            self.stop_spindle_mode_output_when_held(session)?;
        }

        if !self.separate_status_queries {
            self.fail_if_idle_with_unacknowledged_bytes(session)?;
        }

        // Check completion. A GRBL `ok` only means the line was accepted into
        // the controller's buffer — motion (including the final M5) can lag by
        // many seconds, so completion requires an Idle status RECEIVED AFTER
        // the last acknowledgment (last_status alone may be a stale pre-job
        // Idle, which would complete the job while the laser is still moving).
        if !self.engine.is_paused()
            && self.engine.all_acknowledged()
            && !self.engine.is_failed()
            && !self.engine.is_cancelled()
        {
            let baseline = *self
                .awaiting_idle_baseline
                .get_or_insert_with(|| session.status_report_count());
            let fresh_status_seen = session.status_report_count() > baseline;
            if fresh_status_seen && session.last_status().run_state == MachineRunState::Idle {
                self.progress.set_state(JobState::Completed);
                session.stop()?;
            }
        }

        Ok(())
    }

    fn tick_with_separate_status_queries(
        &mut self,
        session: &mut GrblSession,
    ) -> Result<(), StreamerError> {
        // Replies on these controllers can collide with status replies, so
        // leave the wire to the flush reply. Its own timeout covers silence.
        if matches!(
            self.resend,
            ResendState::Flushing { .. } | ResendState::SwallowReply { .. }
        ) {
            return Ok(());
        }
        let waiting_for_status = session.status_response_wait_age().is_some();
        let paused = self.engine.is_paused();
        // A resend being confirmed polls promptly and sends nothing, as for a
        // suspected stall.
        let confirming_idle_stall = self.idle_ack_desync_reports > 0
            || matches!(self.resend, ResendState::Confirming { .. });
        let interval =
            if waiting_for_status || paused || confirming_idle_stall || self.engine.all_sent() {
                STATUS_POLL_INTERVAL
            } else {
                SEPARATE_STATUS_POLL_INTERVAL
            };
        let due = self
            .last_status_poll
            .is_none_or(|at| at.elapsed() >= interval);
        if due {
            // Stop refilling the send window so ordinary status replies have
            // a turn on the wire. Keep probing on a stall or during feed hold.
            let draining_since = self.status_drain_started.get_or_insert_with(Instant::now);
            if waiting_for_status
                || paused
                || confirming_idle_stall
                || self.engine.bytes_in_flight() == 0
                || draining_since.elapsed() >= STATUS_DRAIN_LIMIT
            {
                session.poll_status()?;
                self.last_status_poll = Some(Instant::now());
                self.status_drain_started = None;
            }
        } else if !waiting_for_status && !confirming_idle_stall {
            self.engine.send_tick(session, &mut self.progress)?;
        }
        Ok(())
    }

    fn fail_if_idle_with_unacknowledged_bytes(
        &mut self,
        session: &mut GrblSession,
    ) -> Result<(), StreamerError> {
        // A resend under way owns this window: its flush reply timeout and
        // confirm step decide, and its Idle reports must not start another.
        // A failed job keeps its first error. A physical cycle start may
        // report Idle while the host is still waiting for explicit Resume.
        if !matches!(self.resend, ResendState::Idle)
            || self.engine.is_failed()
            || self.grbl_pause.is_some()
        {
            return Ok(());
        }
        let status_count = session.status_report_count();
        let fresh_job_status_seen = status_count > self.job_start_status_baseline;
        let idle_with_unacknowledged_bytes = fresh_job_status_seen
            && !self.engine.all_acknowledged()
            && self.engine.bytes_in_flight() > 0
            && session.last_status().run_state == MachineRunState::Idle;

        if !idle_with_unacknowledged_bytes {
            self.reset_idle_ack_desync(session);
            return Ok(());
        }

        if status_count != self.last_idle_ack_desync_status_count {
            self.idle_ack_desync_reports = self.idle_ack_desync_reports.saturating_add(1);
            self.last_idle_ack_desync_status_count = status_count;
            self.idle_ack_desync_started
                .get_or_insert_with(Instant::now);
        }

        // A G4 delay, including air-assist startup time, legitimately reports
        // Idle without acknowledging the block until its timer expires. Only
        // count stalled reports after that delay, allowing the usual response
        // margin instead of failing at the exact dwell deadline.
        if let (Some(idle_since), Some(delay)) = (
            self.idle_ack_desync_started,
            self.engine.pending_dwell_duration(),
        ) && idle_since.elapsed() < delay
        {
            self.idle_ack_desync_reports = 0;
            return Ok(());
        }
        if self.idle_ack_desync_reports < IDLE_ACK_DESYNC_REPORT_LIMIT {
            return Ok(());
        }
        self.start_resend(session)
    }

    fn reset_idle_ack_desync(&mut self, session: &GrblSession) {
        self.idle_ack_desync_reports = 0;
        self.idle_ack_desync_started = None;
        self.last_idle_ack_desync_status_count = session.status_report_count();
    }

    /// The controller went Idle with lines unacknowledged. When its position
    /// proves none of them ran, send the flush line that makes it reject
    /// whatever part of a line it holds. Otherwise fail the job.
    fn start_resend(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        let decided_at = match self.resend_check(session) {
            Ok(position) => position,
            Err(reason) => return self.refuse_resend(&reason),
        };
        if let Err(error) = session.send_command(FLUSH_LINE) {
            return self.refuse_resend(&format!("flush could not be sent: {error}"));
        }
        self.resend_attempts += 1;
        self.last_lost_first_line = Some(self.engine.first_pending_line_number());
        self.resend = ResendState::Flushing {
            sent_at: Instant::now(),
            decided_at,
            moved: false,
        };
        Ok(())
    }

    /// Where the head is if the unacknowledged lines may be resent now, or
    /// why they must not be.
    fn resend_check(&self, session: &GrblSession) -> Result<LineEnd, String> {
        if self.engine.is_paused() || self.engine.is_cancelled() {
            return Err("paused".into());
        }
        if self.resend_attempts >= MAX_RESEND_ATTEMPTS {
            return Err("limit reached".into());
        }
        if self.last_lost_first_line == Some(self.engine.first_pending_line_number()) {
            return Err("same line lost twice".into());
        }
        // Waiting on the flush and the confirming report keeps the head where
        // it is. In constant power the laser would burn that spot the whole
        // time, so the job stops at once instead.
        if self.engine.last_acknowledged_holds_beam_on() {
            return Err("laser on at rest in constant power".into());
        }
        let position = fresh_position_mm(session)?;
        let unacknowledged: Vec<&SentLine> = self.engine.unacknowledged().collect();
        match resend_refusal(
            self.engine.last_acknowledged_end(),
            &unacknowledged,
            position,
            resend_tolerance_mm(session),
        ) {
            Some(reason) => Err(reason),
            None => Ok(position),
        }
    }

    /// Why the unacknowledged lines must not be resent now, if anything.
    #[cfg(test)]
    fn resend_refusal_reason(&self, session: &GrblSession) -> Option<String> {
        self.resend_check(session).err()
    }

    /// While the flush reply is owed, a status other than Idle means the
    /// head may be moving. The attempt then ends without a resend.
    fn note_status_while_flushing(&mut self, session: &GrblSession) {
        if let ResendState::Flushing { moved, .. } = &mut self.resend
            && session.last_status().run_state != MachineRunState::Idle
        {
            *moved = true;
        }
    }

    /// Take the controller's reply to the flush line. Returns whether
    /// `response` was that reply. Only an error proves its buffer is empty.
    fn take_flush_reply(
        &mut self,
        response: &GrblResponse,
        session: &GrblSession,
    ) -> Result<bool, StreamerError> {
        let rejection = match response {
            GrblResponse::Ok => None,
            GrblResponse::Error(code) => Some(format!("error:{code}")),
            GrblResponse::ErrorText(text) => Some(format!("error: {text}")),
            _ => return Ok(false),
        };
        match std::mem::replace(&mut self.resend, ResendState::Idle) {
            ResendState::Idle => Ok(false),
            ResendState::Flushing { moved: true, .. } => {
                self.refuse_resend("head moved after flush")
            }
            ResendState::Flushing { decided_at, .. } => match rejection {
                Some(reply) => {
                    self.resend = ResendState::Confirming {
                        status_baseline: session.status_report_count(),
                        reply,
                        decided_at,
                    };
                    Ok(true)
                }
                None => self.refuse_resend("flush answered ok"),
            },
            ResendState::SwallowReply { .. } => match rejection {
                Some(_) => Ok(true),
                None => self.refuse_resend("flush answered ok"),
            },
            // Nothing else is owed a reply once the flush was rejected.
            ResendState::Confirming { .. } => self.refuse_resend("unexpected reply after flush"),
        }
    }

    /// After the flush was rejected, the first fresh status must show the
    /// head still Idle where the last acknowledged line left it and where it
    /// was when the resend was decided. Then the lost lines go back in front
    /// of the queue.
    fn confirm_resend(&mut self, session: &GrblSession) -> Result<(), StreamerError> {
        let ResendState::Confirming {
            status_baseline,
            reply,
            decided_at,
        } = &self.resend
        else {
            return Ok(());
        };
        if session.status_report_count() <= *status_baseline {
            return Ok(());
        }
        let reply = reply.clone();
        if let Some(reason) = self.confirm_refusal_reason(session, *decided_at) {
            return self.refuse_resend(&reason);
        }
        let bytes = self.engine.bytes_in_flight();
        let after_line = self.engine.first_pending_line_number() - 1;
        let lines = self.engine.requeue_unacknowledged(&mut self.progress);
        self.progress.record_resend();
        self.reset_idle_ack_desync(session);
        self.resend = ResendState::Idle;
        warn!(
            "resend: controller lost {lines} lines ({bytes} bytes) after line {after_line}; cleared and resent (resend {} of {MAX_RESEND_ATTEMPTS}); flush reply {reply}",
            self.resend_attempts
        );
        Ok(())
    }

    /// Why the fresh status after a rejected flush does not allow the
    /// resend, if anything. `decided_at` is where the head was when the
    /// resend was decided.
    fn confirm_refusal_reason(&self, session: &GrblSession, decided_at: LineEnd) -> Option<String> {
        if session.last_status().run_state != MachineRunState::Idle {
            return Some("head moved after flush".into());
        }
        let position = match fresh_position_mm(session) {
            Ok(position) => position,
            Err(reason) => return Some(reason.into()),
        };
        let tolerance = resend_tolerance_mm(session);
        let unmoved = within_tolerance(position, decided_at, tolerance)
            && self
                .engine
                .last_acknowledged_end()
                .is_some_and(|end| within_tolerance(position, end, tolerance));
        (!unmoved).then(|| "head moved after flush".into())
    }

    /// Log why the lost lines are not resent, then fail the job exactly as
    /// the stall guard always has.
    fn refuse_resend<T>(&mut self, reason: &str) -> Result<T, StreamerError> {
        warn!("resend refused: {reason}");
        self.resend = ResendState::Idle;
        let message = format!(
            "Controller reported Idle while {} bytes were still waiting for acknowledgement. The command stream is desynchronized, so the job was stopped. {}",
            self.engine.bytes_in_flight(),
            self.pending_line_context()
        );
        self.engine.fail(message.clone(), &mut self.progress);
        Err(StreamerError::JobFailed(message))
    }

    fn pending_line_context(&self) -> String {
        let Some(line) = self.engine.unacknowledged().next() else {
            return "No commands were awaiting acknowledgement.".into();
        };
        // Report the first outstanding command, never infer which one executed.
        // Keep coordinates, comments and arbitrary custom commands out of diagnostics.
        let kind = command_word(&line.text).map_or_else(String::new, |word| format!(" ({word})"));
        format!(
            "First unacknowledged stream line {}{kind}.",
            self.engine.first_pending_line_number()
        )
    }

    /// A physical hold or door event can arrive between acknowledgements.
    /// Stop refilling the window before processing the next send tick. Keep
    /// reading replies, including any failure of an in-flight resend check.
    fn observe_suspension(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        let status = session.last_status();
        let pause = match (status.run_state, status.run_substate) {
            (MachineRunState::Hold | MachineRunState::Door, Some(0)) => GrblPause::Ready,
            (MachineRunState::Door, Some(1)) => GrblPause::DoorOpen,
            (MachineRunState::Door, Some(3)) if self.grbl_pause == Some(GrblPause::Resuming) => {
                GrblPause::Resuming
            }
            (MachineRunState::Hold | MachineRunState::Door, _) => GrblPause::Waiting,
            (MachineRunState::Run | MachineRunState::Idle, _)
                if self.grbl_pause == Some(GrblPause::Resuming) =>
            {
                return self.finish_resume(session);
            }
            // The operator may have resumed at the machine, or a queued
            // Hold:0 may have arrived after our cycle start. Keep the host
            // paused until explicitly released, without sending a second
            // cycle start to an already running controller.
            (MachineRunState::Run | MachineRunState::Idle, _) if self.grbl_pause.is_some() => {
                self.spindle_stop_sent = false;
                GrblPause::Ready
            }
            _ if self.grbl_pause.is_some() => GrblPause::Waiting,
            _ => return Ok(()),
        };
        self.grbl_pause = Some(pause);
        if !self.engine.is_paused() {
            session.pause()?;
            self.engine.pause();
            self.abandon_resend_for_pause();
            self.progress.set_state(JobState::Paused);
        }
        Ok(())
    }

    /// In spindle mode (`$32=0`) GRBL keeps the output on during feed hold;
    /// only laser mode turns it off. Once the controller reports Hold with
    /// output still on, send the spindle stop override so a paused job never
    /// burns one spot. Old firmware with comma status reports never parses as
    /// Hold, so it never receives this GRBL 1.1 byte.
    fn stop_spindle_mode_output_when_held(
        &mut self,
        session: &mut GrblSession,
    ) -> Result<(), StreamerError> {
        if !self.engine.is_paused() || self.spindle_stop_sent {
            return Ok(());
        }
        let spindle_mode = session.settings().get(32) == Some(0.0);
        let status = session.last_status();
        if spindle_mode
            && status.run_state == MachineRunState::Hold
            && matches!(status.run_substate, Some(0) | None)
            && status.spindle_speed > 0.0
        {
            session.send_realtime(beambench_grbl::commands::spindle_stop_override())?;
            self.spindle_stop_sent = true;
        }
        Ok(())
    }

    /// Pause the job.
    pub fn pause(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        if self.engine.is_failed() || self.engine.is_cancelled() {
            return Err(StreamerError::NoActiveJob);
        }
        if self.engine.is_paused() && self.grbl_pause != Some(GrblPause::Resuming) {
            return Ok(());
        }
        if self.grbl_pause.is_some() {
            self.grbl_pause = Some(GrblPause::Waiting);
        }
        // A failed state transition after sending hold is just as terminal
        // as a failed write. The controller may already have paused.
        if let Err(error) = session.feed_hold().and_then(|()| session.pause()) {
            let message = format!("Pause failed: {error}. Streaming stopped.");
            self.engine.fail(message.clone(), &mut self.progress);
            return Err(StreamerError::JobFailed(message));
        }
        self.engine.pause();
        self.abandon_resend_for_pause();
        self.progress.set_state(JobState::Paused);
        Ok(())
    }

    fn abandon_resend_for_pause(&mut self) {
        // Drain any outstanding flush reply. If movement was already
        // detected, preserve the refusal even across a pause.
        self.resend = match self.resend {
            ResendState::Flushing {
                sent_at,
                moved: false,
                ..
            } => ResendState::SwallowReply { sent_at },
            ResendState::Confirming { .. } => ResendState::Idle,
            _ => return,
        };
        // Resume may retry these lines with fresh checks. The abandoned
        // attempt still counts toward the limit for this job.
        self.last_lost_first_line = None;
    }

    /// Resume the job.
    pub fn resume(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        if !self.engine.is_paused()
            || self.engine.is_failed()
            || self.engine.is_cancelled()
            || session.session_state() != beambench_common::machine::SessionState::Paused
        {
            return Err(StreamerError::NoActiveJob);
        }
        match self.grbl_pause {
            Some(GrblPause::Ready) => {
                match (
                    session.last_status().run_state,
                    session.last_status().run_substate,
                ) {
                    (MachineRunState::Run | MachineRunState::Idle, _) => {
                        return self.finish_resume(session);
                    }
                    (MachineRunState::Hold | MachineRunState::Door, Some(0)) => {
                        session.cycle_start()?
                    }
                    _ => return Err(StreamerError::ResumeBlocked),
                }
                // Cycle start can restore output even if another hold arrives
                // before Run. Keep the send window closed until confirmation.
                self.spindle_stop_sent = false;
                self.grbl_pause = Some(GrblPause::Resuming);
                Ok(())
            }
            Some(_) => Err(StreamerError::ResumeBlocked),
            None => {
                // Legacy controllers may never send a Hold status.
                session.cycle_start()?;
                self.finish_resume(session)
            }
        }
    }

    fn finish_resume(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        session.resume()?;
        self.grbl_pause = None;
        self.engine.resume();
        // Cycle start restores the output after a spindle stop override.
        self.spindle_stop_sent = false;
        self.progress.set_state(JobState::Running);
        Ok(())
    }

    /// Cancel the job.
    pub fn cancel(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        self.engine.cancel();
        self.resend = ResendState::Idle;
        session.soft_reset()?;
        session.send_command("M5")?;
        self.progress.set_state(JobState::Cancelled);
        Ok(())
    }

    /// Get a snapshot of current progress.
    pub fn progress(&self) -> JobProgress {
        let mut progress = self.progress.snapshot();
        if progress.state == JobState::Paused {
            progress.grbl_pause = self.grbl_pause;
        }
        // GRBL acknowledges buffered lines. Report which pass was accepted,
        // never advance from lines merely queued or sent by the host.
        progress.depth_pass = progress
            .acknowledged_lines
            .checked_sub(1)
            .and_then(|line| self.engine.depth_pass_at(line));
        progress
    }

    /// Get job-stream console entries (newest first, up to limit).
    pub fn get_console_entries(&self, limit: usize) -> Vec<ConsoleEntry> {
        self.engine.get_console_entries(limit)
    }

    /// Check if the job is complete.
    pub fn is_complete(&self) -> bool {
        self.progress.state() == JobState::Completed
    }

    /// Check if the job failed.
    pub fn is_failed(&self) -> bool {
        self.engine.is_failed()
    }
}

/// The work position in the latest status report, in millimetres. A report
/// without a readable position of its own leaves an earlier one in the
/// session, which says nothing about where the head is now.
fn fresh_position_mm(session: &GrblSession) -> Result<LineEnd, &'static str> {
    reported_position_mm(
        session.last_status(),
        session.work_position_valid() && session.last_status_had_position(),
        session.settings().get(13),
    )
}

fn command_word(line: &str) -> Option<String> {
    let line = line.trim_start();
    let bytes = line.as_bytes();
    if !matches!(bytes.first(), Some(b'G' | b'g' | b'M' | b'm')) {
        return None;
    }
    let digits = bytes[1..].iter().take_while(|c| c.is_ascii_digit()).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let mut end = 1 + digits;
    if bytes.get(end) == Some(&b'.') {
        let fraction = bytes[end + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if !(1..=3).contains(&fraction) {
            return None;
        }
        end += 1 + fraction;
    }
    Some(line[..end].to_ascii_uppercase())
}

/// How far the reported position may be from an expected end point.
fn resend_tolerance_mm(session: &GrblSession) -> f64 {
    position_tolerance_mm(session.settings().get(100), session.settings().get(101))
}

fn build_progress_buckets(plan: &ExecutionPlan) -> Vec<JobProgressBucket> {
    let mut buckets = Vec::<JobProgressBucket>::new();
    for segment in &plan.segments {
        let (layer_id, cut_entry_id) = match segment {
            PlanSegment::Vector {
                layer_id,
                cut_entry_id,
                ..
            }
            | PlanSegment::Dot {
                layer_id,
                cut_entry_id,
                ..
            }
            | PlanSegment::Raster {
                layer_id,
                cut_entry_id,
                ..
            } if !cut_entry_id.is_empty() => (layer_id, cut_entry_id),
            _ => continue,
        };

        if let Some(existing) = buckets
            .iter_mut()
            .find(|bucket| bucket.layer_id == *layer_id && bucket.cut_entry_id == *cut_entry_id)
        {
            existing.segment_count += 1;
        } else {
            buckets.push(JobProgressBucket {
                layer_id: layer_id.clone(),
                cut_entry_id: cut_entry_id.clone(),
                segment_count: 1,
            });
        }
    }
    buckets
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::{ExecutionPlan, PlanSegment};
    use beambench_serial::MockSerialTransport;
    use chrono::Utc;
    use uuid::Uuid;

    fn make_plan() -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 100.0,
            estimated_duration_secs: 10.0,
            segments: vec![
                PlanSegment::Travel {
                    start: Point2D::new(0.0, 0.0),
                    end: Point2D::new(10.0, 0.0),
                },
                PlanSegment::Vector {
                    wait: Default::default(),
                    polyline: vec![Point2D::new(10.0, 0.0), Point2D::new(20.0, 0.0)],
                    closed: false,
                    power_percent: 50.0,
                    speed_mm_min: 1000.0,
                    layer_id: "l1".to_string(),
                    cut_entry_id: "entry-1".to_string(),
                    perforation_enabled: false,
                    perforation_on_ms: 0.0,
                    perforation_off_ms: 0.0,
                    source_object_id: None,
                    source_subpath_index: None,
                },
            ],
            layer_order: vec!["l1".to_string()],
            failed_entries: vec![],
            warnings: vec![],
        }
    }

    fn make_ready_session() -> GrblSession {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        session
    }

    #[test]
    fn spooled_job_preserves_every_command_across_windows_and_pause_resume() {
        for mode in [
            beambench_core::TransferMode::Buffered,
            beambench_core::TransferMode::Synchronous,
        ] {
            let mut plan = make_plan();
            plan.segments.extend((0..200).map(|i| PlanSegment::Travel {
                start: Point2D::zero(),
                end: Point2D::new(i as f64, 10.0),
            }));
            let config = GcodeConfig {
                transfer_mode: mode,
                ..Default::default()
            };
            let expected = generate_gcode(&plan, &config).unwrap();
            let spool = GcodeSpool::generate(&plan, &config).unwrap();
            let mut engine = StreamingEngine::from_spool(spool, mode);
            let mut session = make_ready_session();
            session.clear_console_log();
            let mut progress = ProgressTracker::new(expected.len());
            let mut paused = false;
            for _ in 0..expected.len() + 10 {
                let sent = engine.send_tick(&mut session, &mut progress).unwrap();
                if !paused && sent > 0 {
                    engine.pause();
                    assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
                    engine.resume();
                    paused = true;
                }
                for _ in 0..sent {
                    engine
                        .handle_response(&beambench_grbl::parser::GrblResponse::Ok, &mut progress)
                        .unwrap();
                }
                if engine.all_acknowledged() {
                    break;
                }
            }
            assert!(engine.all_acknowledged());
            let actual: Vec<_> = session
                .get_console_log(1000)
                .into_iter()
                .rev()
                .filter(|e| e.direction == beambench_common::console::ConsoleDirection::Sent)
                .map(|e| e.content)
                .collect();
            assert_eq!(actual, expected);
            engine.cancel();
            assert_eq!(engine.send_tick(&mut session, &mut progress).unwrap(), 0);
        }
    }

    #[test]
    fn failed_resume_does_not_restart_streaming() {
        use beambench_serial::{SerialError, SerialTransport};
        struct RejectResume(MockSerialTransport);
        impl SerialTransport for RejectResume {
            fn open(&mut self) -> Result<(), SerialError> {
                self.0.open()
            }
            fn close(&mut self) -> Result<(), SerialError> {
                self.0.close()
            }
            fn is_open(&self) -> bool {
                self.0.is_open()
            }
            fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
                if data == b"~" {
                    return Err(SerialError::WriteFailed("injected resume failure".into()));
                }
                self.0.write_bytes(data)
            }
            fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
                self.0.write_line(line)
            }
            fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
                self.0.read_available()
            }
            fn read_line(&mut self) -> Result<Option<String>, SerialError> {
                self.0.read_line()
            }
            fn flush(&mut self) -> Result<(), SerialError> {
                self.0.flush()
            }
            fn port_name(&self) -> &str {
                self.0.port_name()
            }
        }
        let mut transport = MockSerialTransport::new("failed-resume");
        transport.enqueue_response("Grbl 1.1h");
        let responses = transport.handle();
        let mut session = GrblSession::new(Box::new(RejectResume(transport)));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        let config = GcodeConfig {
            transfer_mode: beambench_core::TransferMode::Synchronous,
            ..Default::default()
        };
        let mut job = JobController::prepare(&make_plan(), &config).unwrap();
        job.start(&mut session).unwrap();
        job.pause(&mut session).unwrap();
        let sent_before_resume = job.progress().sent_lines;
        assert!(job.resume(&mut session).is_err());
        responses.enqueue_response("ok");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Paused);
        assert_eq!(
            job.progress().sent_lines,
            sent_before_resume,
            "failed resume sent another command"
        );
        assert!(job.engine.is_paused());
    }

    #[test]
    fn prepare_creates_job() {
        let plan = make_plan();
        let config = GcodeConfig::default();
        let job = JobController::prepare(&plan, &config).unwrap();
        let snap = job.progress();
        assert!(snap.total_lines > 0);
        assert_eq!(snap.state, JobState::Preparing);
    }

    #[test]
    fn grbl_pass_progress_uses_acknowledged_lines_and_the_original_pass_numbers() {
        use beambench_common::DepthPassProgress;
        use beambench_planner::{
            DepthPassTag, DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };
        let mut plan = make_plan();
        let first = plan.segments.len();
        for (pass, cleanup) in [(3, false), (3, true), (4, false)] {
            plan.segments.push(PlanSegment::Raster {
                wait: Default::default(),
                scanlines: vec![Scanline {
                    y_mm: 10.,
                    runs: vec![ScanRun {
                        start_x_mm: 10.,
                        end_x_mm: 20.,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                power_mode: PowerMode::Binary,
                speed_mm_min: 1000.,
                layer_id: "depth".into(),
                cut_entry_id: "image".into(),
                scan_angle_deg: 0.,
                scan_origin: Point2D::zero(),
                overscan_mm: 2.,
                outlines: vec![],
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 10.,
                power_min_percent: 0.,
                dot_width_correction_mm: 0.,
                ramp_length_mm: 0.,
                x_pixel_mm: 0.1,
                depth_pass: Some(DepthPassTag {
                    round: None,
                    stack: 0,
                    pass,
                    total: 4,
                    cleanup,
                }),
            });
        }
        let slices = plan.segments.split_off(first);
        plan.segments
            .extend(beambench_planner::optimize::travel::insert_travel_segments(
                slices,
            ));
        assert!(matches!(
            plan.segments[first + 1],
            PlanSegment::Travel { .. }
        ));
        assert!(matches!(
            plan.segments[first + 3],
            PlanSegment::Travel { .. }
        ));
        // The travel after this stack is outside the depth job.
        let after_stack = plan.segments.len();
        plan.segments.push(PlanSegment::Travel {
            start: Point2D::new(20., 10.),
            end: Point2D::zero(),
        });
        for air in [false, true] {
            let mut config = GcodeConfig::default();
            if air {
                config.air_assist_cut_entry_ids.push("image".into());
                config.air_assist_on_delay_ms = 100;
            }
            let dir = tempfile::tempdir().unwrap();
            let (recoverable, saved) =
                JobController::prepare_recoverable(&plan, &config, &dir.path().join("job.gcode"))
                    .unwrap();
            let index = saved.index;
            for mut job in [JobController::prepare(&plan, &config).unwrap(), recoverable] {
                assert!(job.progress().depth_pass.is_none());
                let mut session = make_ready_session();
                for line in 0..job.progress().total_lines {
                    let before = job.progress().depth_pass;
                    job.engine
                        .send_tick(&mut session, &mut job.progress)
                        .unwrap();
                    assert_eq!(job.progress().depth_pass, before);
                    job.engine
                        .handle_response(&GrblResponse::Ok, &mut job.progress)
                        .unwrap();
                    let expected = if line < index.segment_first_line[first]
                        || line >= index.segment_first_line[after_stack]
                    {
                        None
                    } else {
                        Some(DepthPassProgress {
                            round: None,
                            pass: if line < index.segment_first_line[first + 4] {
                                3
                            } else {
                                4
                            },
                            total: 4,
                        })
                    };
                    assert_eq!(
                        job.progress().depth_pass,
                        expected,
                        "line {line} with air {air}"
                    );
                }
            }
        }
    }

    #[test]
    fn prepare_recoverable_streams_the_same_lines() {
        let mut plan = make_plan();
        plan.segments.extend((0..50).map(|i| PlanSegment::Travel {
            start: Point2D::zero(),
            end: Point2D::new(i as f64, 10.0),
        }));
        let config = GcodeConfig::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.gcode");

        let run = |mut job: JobController| {
            let mut transport = MockSerialTransport::new("recoverable");
            transport.enqueue_response("Grbl 1.1h");
            let mock = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.poll().unwrap();
            session.mark_ready().unwrap();
            session.clear_console_log();
            job.start(&mut session).unwrap();
            for _ in 0..1000 {
                let progress = job.progress();
                for _ in progress.acknowledged_lines..progress.sent_lines {
                    mock.enqueue_response("ok");
                }
                mock.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");
                job.tick(&mut session).unwrap();
                if job.is_complete() {
                    break;
                }
            }
            assert!(job.is_complete());
            let mut sent: Vec<String> = session
                .get_console_log(1000)
                .into_iter()
                .filter(|entry| {
                    entry.direction == beambench_common::console::ConsoleDirection::Sent
                })
                .map(|entry| entry.content)
                .collect();
            sent.reverse();
            (sent, job.progress().total_lines, job.progress().buckets)
        };
        let plain = run(JobController::prepare(&plan, &config).unwrap());
        let (job, saved) = JobController::prepare_recoverable(&plan, &config, &path).unwrap();
        assert_eq!(saved.line_count, plain.1);
        let recoverable = run(job);
        assert!(!plain.0.is_empty());
        assert_eq!(recoverable, plain);
    }

    #[test]
    fn start_transitions_to_running() {
        let plan = make_plan();
        let config = GcodeConfig::default();
        let mut job = JobController::prepare(&plan, &config).unwrap();
        let mut session = make_ready_session();

        job.start(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Running);
        assert!(job.progress().sent_lines > 0);
    }

    #[test]
    fn pause_and_resume() {
        let plan = make_plan();
        let config = GcodeConfig::default();
        let mut job = JobController::prepare(&plan, &config).unwrap();
        let mut session = make_ready_session();

        job.start(&mut session).unwrap();
        job.pause(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Paused);

        job.resume(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Running);
    }

    /// Ready session reporting `$32` as given, plus a handle for the wire.
    fn ready_session_with_laser_mode(
        laser_mode: u8,
    ) -> (GrblSession, beambench_serial::MockSerialHandle) {
        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        transport.enqueue_response(&format!("$32={laser_mode}"));
        let handle = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        (session, handle)
    }

    fn spindle_stops(handle: &beambench_serial::MockSerialHandle) -> usize {
        handle
            .sent_bytes()
            .iter()
            .filter(|bytes| bytes.as_slice() == beambench_grbl::commands::spindle_stop_override())
            .count()
    }

    #[test]
    fn separating_status_queries_prevents_reported_falcon_reply_collisions() {
        // Synthetic coordinates with the two observed 64-byte status prefixes.
        let joined_replies = [
            "<Run|MPos:120.000,130.000,0.000|Bf:12,65520|FS:8000,0|WCO:0.000,ok\r",
            "<Run|MPos:130.000,135.000,0.000|Bf:0,65518|FS:6000,300|Ov:100,10ok\r",
        ];
        let config = GcodeConfig {
            gcode_prefix: "G1 X100.000 S000000\n".repeat(600),
            ..Default::default()
        };
        let plan = make_plan();
        let expected = generate_gcode(&plan, &config).unwrap();
        for separate in [false, true] {
            let (mut session, wire) = ready_session_with_laser_mode(1);
            let mut job = JobController::prepare(&plan, &config).unwrap();
            job.start_with_status_query_separation(&mut session, separate)
                .unwrap();

            let mut replied = 0;
            let mut collisions = 0;
            let mut status_queries = 0;
            for tick in 0..expected.len() * 2 {
                let sent = wire.sent_lines().len();
                let queries = wire.sent_bytes().len();
                for _ in status_queries..queries {
                    if replied < sent && collisions < 6 {
                        wire.enqueue_response(joined_replies[collisions % joined_replies.len()]);
                        collisions += 1;
                        replied += 1;
                    } else if replied == sent {
                        wire.enqueue_response("<Idle|MPos:100,10,0|FS:0,0>");
                    } else {
                        wire.enqueue_response("<Run|MPos:100,10,0|FS:6000,0>");
                    }
                }
                status_queries = queries;
                if replied < sent {
                    wire.enqueue_response("ok\r");
                    replied += 1;
                }

                // Advance the poll timer without sleeping. The device model
                // replies to one buffered command at a time between ticks.
                if tick % 19 == 0 {
                    job.last_status_poll = None;
                }
                if let Err(error) = job.tick(&mut session) {
                    assert!(!separate, "unexpected separated job failure: {error}");
                    assert!(
                        error
                            .to_string()
                            .contains("command stream is desynchronized")
                    );
                    break;
                }
                if job.is_complete() {
                    break;
                }
            }

            assert!(
                status_queries > 6,
                "the test must exercise repeated status queries"
            );
            let progress = job.progress();
            if separate {
                assert_eq!(collisions, 0);
                assert_eq!(progress.state, JobState::Completed);
                assert_eq!(progress.acknowledged_lines, expected.len());
                assert_eq!(wire.sent_lines(), expected);
            } else {
                assert_eq!(collisions, 6);
                assert_eq!(progress.state, JobState::Failed);
                assert_eq!(progress.sent_lines - progress.acknowledged_lines, 6);
                assert!(progress.sent_lines < expected.len());
            }
        }
    }

    #[test]
    fn separated_job_waits_for_an_outstanding_status_and_retries_a_truncated_reply() {
        let (mut session, wire) = ready_session_with_laser_mode(1);
        session.poll_status().unwrap();
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start_with_status_query_separation(&mut session, true)
            .unwrap();
        assert!(wire.sent_lines().is_empty());

        wire.enqueue_response("<Idle|MPos:0,0,0|FS:0,0|WCO:0.000,");
        job.last_status_poll = None;
        job.tick(&mut session).unwrap();
        assert_eq!(wire.sent_bytes(), [b"?", b"?"]);
        assert!(wire.sent_lines().is_empty());

        wire.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert!(!wire.sent_lines().is_empty());
    }

    #[test]
    fn separated_job_still_probes_and_stops_on_missing_replies() {
        let (mut session, wire) = ready_session_with_laser_mode(1);
        let config = GcodeConfig {
            gcode_prefix: "G1 X100.000 S000000\n".repeat(30),
            ..Default::default()
        };
        let mut job = JobController::prepare(&make_plan(), &config).unwrap();
        job.start_with_status_query_separation(&mut session, true)
            .unwrap();
        let sent = wire.sent_lines();
        assert!(!sent.is_empty());

        job.last_status_poll = None;
        job.tick(&mut session).unwrap();
        assert!(wire.sent_bytes().is_empty());
        job.status_drain_started = Some(Instant::now() - STATUS_DRAIN_LIMIT);
        job.tick(&mut session).unwrap();
        assert_eq!(wire.sent_bytes(), [b"?"]);

        for _ in 1..IDLE_ACK_DESYNC_REPORT_LIMIT {
            wire.enqueue_response("<Idle|MPos:100,0,0|FS:0,0>");
            job.last_status_poll = None;
            job.tick(&mut session).unwrap();
        }
        wire.enqueue_response("<Idle|MPos:100,0,0|FS:0,0>");
        let error = job.tick(&mut session).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("command stream is desynchronized")
        );
        assert_eq!(wire.sent_lines(), sent);
        assert_eq!(job.progress().acknowledged_lines, 0);
    }

    #[test]
    fn separated_job_polls_for_spindle_hold_even_with_pending_commands() {
        let (mut session, wire) = ready_session_with_laser_mode(0);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start_with_status_query_separation(&mut session, true)
            .unwrap();
        assert!(job.progress().buffer_fill_bytes > 0);
        job.pause(&mut session).unwrap();
        job.last_status_poll = Some(Instant::now() - STATUS_POLL_INTERVAL);
        job.tick(&mut session).unwrap();
        assert_eq!(wire.sent_bytes(), [b"!", b"?"]);

        wire.enqueue_response("<Hold:0|MPos:5,0,0|FS:0,1000>");
        job.tick(&mut session).unwrap();
        assert_eq!(spindle_stops(&wire), 1);
    }

    #[test]
    fn external_hold_pauses_before_refill_and_requires_confirmed_resume() {
        for separate in [false, true] {
            let (mut session, wire) = ready_session_with_laser_mode(0);
            let mut job = JobController::from_lines_for_test(
                vec!["G1 X1".into(), "G1 X2".into()],
                beambench_core::TransferMode::Synchronous,
            );
            job.start_with_status_query_separation(&mut session, separate)
                .unwrap();
            wire.enqueue_response("ok");
            wire.enqueue_response("<Hold:1|FS:10,500>");
            job.tick(&mut session).unwrap();
            assert_eq!(
                session.session_state(),
                beambench_common::machine::SessionState::Paused
            );
            assert_eq!(job.progress().state, JobState::Paused);
            assert_eq!(job.progress().grbl_pause, Some(GrblPause::Waiting));
            assert!(matches!(
                job.resume(&mut session),
                Err(StreamerError::ResumeBlocked)
            ));
            assert_eq!(spindle_stops(&wire), 0);
            for _ in 0..3 {
                wire.enqueue_response("<Hold:0|FS:0,500>");
                job.tick(&mut session).unwrap();
            }
            assert_eq!(spindle_stops(&wire), 1);
            assert_eq!(job.progress().grbl_pause, Some(GrblPause::Ready));
            assert!(!wire.sent_bytes().iter().any(|b| b == b"!" || b == b"~"));
            job.resume(&mut session).unwrap();
            assert!(job.resume(&mut session).is_err());
            job.tick(&mut session).unwrap();
            assert_eq!(job.progress().grbl_pause, Some(GrblPause::Resuming));
            assert_eq!(wire.sent_lines().len(), 1);
            wire.enqueue_response("<Run|FS:100,500>");
            job.tick(&mut session).unwrap();
            assert_eq!(job.progress().state, JobState::Running);
            assert_eq!(job.progress().grbl_pause, None);
            assert_eq!(wire.sent_lines().len(), 2);
            assert_eq!(spindle_stops(&wire), 1);
        }
    }

    #[test]
    fn physical_cycle_start_does_not_refill_or_require_another_cycle_start() {
        let (mut session, wire) = ready_session_with_laser_mode(1);
        let mut job = JobController::from_lines_for_test(
            vec!["G1 X1".into(), "G1 X2".into()],
            beambench_core::TransferMode::Synchronous,
        );
        job.start(&mut session).unwrap();
        wire.enqueue_response("<Hold:0|FS:0,0>");
        wire.enqueue_response("ok");
        job.tick(&mut session).unwrap();
        wire.enqueue_response("<Run|FS:100,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Paused);
        assert_eq!(wire.sent_lines().len(), 1);
        job.resume(&mut session).unwrap();
        job.tick(&mut session).unwrap();
        assert_eq!(wire.sent_lines().len(), 2);
        assert!(!wire.sent_bytes().iter().any(|b| b == b"~"));
    }

    #[test]
    fn door_and_unknown_hold_states_block_resume_until_ready() {
        let (mut session, wire) = ready_session_with_laser_mode(1);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        for state in ["Hold", "Door:2", "Door:1", "Door", "Door:3", "Door:9"] {
            wire.enqueue_response(&format!("<{state}|FS:0,0>"));
            job.tick(&mut session).unwrap();
            assert_eq!(job.progress().state, JobState::Paused);
            assert!(job.resume(&mut session).is_err());
        }
        assert!(!wire.sent_bytes().iter().any(|b| b == b"~"));
        wire.enqueue_response("<Door:0|FS:0,0>");
        job.tick(&mut session).unwrap();
        job.resume(&mut session).unwrap();
        wire.enqueue_response("<Door:3|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().grbl_pause, Some(GrblPause::Resuming));
        assert!(job.resume(&mut session).is_err());
        wire.enqueue_response("<Door:1|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().grbl_pause, Some(GrblPause::DoorOpen));
        assert_eq!(wire.sent_bytes().iter().filter(|b| *b == b"~").count(), 1);
        job.cancel(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Cancelled);
    }

    #[test]
    fn interrupted_resume_stops_output_only_on_a_new_powered_hold() {
        for interruption in [None, Some("<Hold:1|FS:10,500>"), Some("<Door:1|FS:0,0>")] {
            let (mut session, wire) = ready_session_with_laser_mode(0);
            let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
            job.start(&mut session).unwrap();
            wire.enqueue_response("<Hold:0|FS:0,500>");
            job.tick(&mut session).unwrap();
            assert_eq!(spindle_stops(&wire), 1);
            job.resume(&mut session).unwrap();
            if let Some(status) = interruption {
                wire.enqueue_response(status);
            } else {
                job.pause(&mut session).unwrap();
            }
            job.tick(&mut session).unwrap();
            assert_eq!(spindle_stops(&wire), 1);
            for _ in 0..2 {
                wire.enqueue_response("<Hold:0|FS:0,500>");
                job.tick(&mut session).unwrap();
                assert_eq!(spindle_stops(&wire), 2);
                assert_eq!(job.progress().state, JobState::Paused);
            }
        }
    }

    #[test]
    fn pause_in_spindle_mode_stops_output_once_hold_is_reported() {
        let (mut session, handle) = ready_session_with_laser_mode(0);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        job.pause(&mut session).unwrap();
        // Still decelerating with output on: nothing yet.
        assert_eq!(spindle_stops(&handle), 0);
        handle.enqueue_response("<Hold:0|MPos:5.000,0.000,0.000|FS:0,1000>");
        job.tick(&mut session).unwrap();
        assert_eq!(
            spindle_stops(&handle),
            1,
            "laser left on during a spindle-mode pause"
        );
        // Repeated Hold reports must not toggle the output back on.
        handle.enqueue_response("<Hold:0|MPos:5.000,0.000,0.000|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(spindle_stops(&handle), 1);
        // GRBL restores the output itself on cycle start; a second pause in
        // the same job stops it again.
        job.resume(&mut session).unwrap();
        handle.enqueue_response("<Run|MPos:5.500,0.000,0.000|FS:500,1000>");
        job.tick(&mut session).unwrap();
        job.pause(&mut session).unwrap();
        handle.enqueue_response("<Hold:0|MPos:6.000,0.000,0.000|FS:0,1000>");
        job.tick(&mut session).unwrap();
        assert_eq!(spindle_stops(&handle), 2);
    }

    #[test]
    fn pause_in_laser_mode_needs_no_spindle_stop() {
        let (mut session, handle) = ready_session_with_laser_mode(1);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        job.pause(&mut session).unwrap();
        handle.enqueue_response("<Hold:0|MPos:5.000,0.000,0.000|FS:0,1000>");
        job.tick(&mut session).unwrap();
        assert_eq!(spindle_stops(&handle), 0);
    }

    #[test]
    fn failed_pause_write_fails_the_job_instead_of_stalling() {
        let (mut session, handle) = ready_session_with_laser_mode(1);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        handle.fail_next_byte_writes(1);
        assert!(job.pause(&mut session).is_err());
        assert_eq!(job.progress().state, JobState::Failed);
        assert!(job.is_failed());
        let failed = job.progress().error_message;
        assert!(job.pause(&mut session).is_err());
        assert_eq!(job.progress().error_message, failed);
    }

    #[test]
    fn failed_session_transition_after_hold_fails_the_job() {
        let (mut session, handle) = ready_session_with_laser_mode(1);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.start(&mut session).unwrap();
        session.stop().unwrap();
        assert!(job.pause(&mut session).is_err());
        assert!(handle.sent_bytes().iter().any(|bytes| bytes == b"!"));
        assert_eq!(job.progress().state, JobState::Failed);
        assert!(job.is_failed());
    }

    #[test]
    fn expired_idle_query_blocks_the_first_batch() {
        for separate in [false, true] {
            let (mut session, handle) = ready_session_with_laser_mode(1);
            let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
            session.poll_status().unwrap();
            job.status_timeout = Duration::ZERO;
            let before = handle.sent_lines();
            assert!(
                job.start_with_status_query_separation(&mut session, separate)
                    .is_err()
            );
            assert_eq!(handle.sent_lines(), before);
            assert_eq!(job.progress().state, JobState::Failed);
        }
    }

    #[test]
    fn acknowledgement_after_status_timeout_does_not_release_more_motion() {
        let (mut session, handle) = ready_session_with_laser_mode(1);
        let config = GcodeConfig {
            transfer_mode: beambench_core::TransferMode::Synchronous,
            ..GcodeConfig::default()
        };
        let mut job = JobController::prepare(&make_plan(), &config).unwrap();
        job.start(&mut session).unwrap();
        session.poll_status().unwrap();
        job.status_timeout = Duration::ZERO;
        let before = handle.sent_lines();
        handle.enqueue_response("ok");
        let error = job.tick(&mut session).unwrap_err();
        assert!(error.to_string().contains("stopped responding"), "{error}");
        assert_eq!(job.progress().state, JobState::Failed);
        assert_eq!(job.progress().acknowledged_lines, 1);
        assert_eq!(handle.sent_lines(), before);
    }

    #[test]
    fn silent_controller_fails_the_job() {
        let (mut session, _handle) = ready_session_with_laser_mode(1);
        let mut job = JobController::prepare(&make_plan(), &GcodeConfig::default()).unwrap();
        job.status_timeout = Duration::from_millis(300);
        job.start(&mut session).unwrap();
        let started = Instant::now();
        let error = loop {
            match job.tick(&mut session) {
                Ok(()) => {
                    assert!(
                        started.elapsed() < Duration::from_secs(5),
                        "job never failed"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => break error,
            }
        };
        assert!(error.to_string().contains("stopped responding"), "{error}");
        assert_eq!(job.progress().state, JobState::Failed);
    }

    #[test]
    fn homing_in_custom_job_gcode_may_stay_silent() {
        let (mut session, _handle) = ready_session_with_laser_mode(1);
        let config = GcodeConfig {
            gcode_prefix: "$H".to_string(),
            ..Default::default()
        };
        let mut job = JobController::prepare(&make_plan(), &config).unwrap();
        job.status_timeout = Duration::from_millis(100);
        job.start(&mut session).unwrap();
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(500) {
            job.tick(&mut session).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(job.progress().state, JobState::Running);
    }

    #[test]
    fn cancel_sets_cancelled() {
        let plan = make_plan();
        let config = GcodeConfig::default();
        let mut job = JobController::prepare(&plan, &config).unwrap();
        let mut session = make_ready_session();

        job.start(&mut session).unwrap();
        job.cancel(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Cancelled);
        assert_eq!(session.get_console_log(1)[0].content, "M5");
    }

    #[test]
    fn completion_waits_for_machine_idle() {
        let plan = make_plan();
        let config = GcodeConfig::default();
        let mut job = JobController::prepare(&plan, &config).unwrap();

        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        let mock = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();

        job.start(&mut session).unwrap();
        let total = job.progress().total_lines;

        // Ack every line while the machine keeps reporting Run.
        let mut guard = 0;
        loop {
            let snap = job.progress();
            if snap.acknowledged_lines >= total {
                break;
            }
            for _ in 0..(snap.sent_lines - snap.acknowledged_lines) {
                mock.enqueue_response("ok");
            }
            mock.enqueue_response("<Run|MPos:10.000,20.000,0.000|FS:1000,500>");
            job.tick(&mut session).unwrap();
            guard += 1;
            assert!(guard < 100, "job never drained");
        }

        // Every line is acknowledged, but GRBL is still executing buffered
        // motion (status Run) — the job must not report Completed yet.
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Running);

        // A fresh Idle report finally completes the job.
        mock.enqueue_response("<Idle|MPos:10.000,20.000,0.000|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Completed);
    }

    #[test]
    fn completion_rejects_stale_pre_job_idle_status() {
        // last_status defaults to Idle before any report arrives. With all
        // lines acknowledged but NO status received after the acks, the job
        // must stay Running — trusting the stale Idle completed jobs while
        // the machine was still cutting (field report: ACMER S1).
        let plan = make_plan();
        let config = GcodeConfig::default();
        let mut job = JobController::prepare(&plan, &config).unwrap();

        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        let mock = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();

        job.start(&mut session).unwrap();
        let total = job.progress().total_lines;

        let mut guard = 0;
        while job.progress().acknowledged_lines < total {
            let snap = job.progress();
            for _ in 0..(snap.sent_lines - snap.acknowledged_lines) {
                mock.enqueue_response("ok");
            }
            job.tick(&mut session).unwrap();
            guard += 1;
            assert!(guard < 100, "job never drained");
        }

        // All acked, no fresh status: several ticks must NOT complete.
        for _ in 0..5 {
            job.tick(&mut session).unwrap();
        }
        assert_eq!(
            job.progress().state,
            JobState::Running,
            "stale pre-job Idle must not complete the job"
        );

        // A fresh Idle report completes it.
        mock.enqueue_response("<Idle|MPos:0.000,0.000,0.000|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Completed);
    }

    #[test]
    fn stall_diagnostics_include_only_the_leading_command_word() {
        assert_eq!(command_word("g2X5Y7I1J0").as_deref(), Some("G2"));
        assert_eq!(command_word(" G38.2 Z-1").as_deref(), Some("G38.2"));
        assert_eq!(command_word("G3 X1 (comment)").as_deref(), Some("G3"));
        assert_eq!(command_word("; comments"), None);
        assert_eq!(command_word("M1234"), None);
    }

    #[test]
    fn repeated_fresh_idle_with_unacknowledged_bytes_fails_job() {
        let plan = make_plan();
        let config = GcodeConfig::default();
        let mut job = JobController::prepare(&plan, &config).unwrap();

        let mut transport = MockSerialTransport::new("mock");
        transport.enqueue_response("Grbl 1.1h");
        let mock = transport.handle();
        let mut session = GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();

        job.start(&mut session).unwrap();
        assert!(job.progress().sent_lines > 0);
        assert_eq!(job.progress().acknowledged_lines, 0);

        for _ in 0..(IDLE_ACK_DESYNC_REPORT_LIMIT - 1) {
            mock.enqueue_response("<Idle|MPos:24.400,94.875,0.000|FS:0,0>");
            job.tick(&mut session).unwrap();
            assert_eq!(job.progress().state, JobState::Running);
        }

        mock.enqueue_response("<Idle|MPos:24.400,94.875,0.000|FS:0,0>");
        let err = job.tick(&mut session).unwrap_err();
        assert!(
            err.to_string().contains("command stream is desynchronized")
                && err
                    .to_string()
                    .contains("First unacknowledged stream line 1"),
            "unexpected error: {err}"
        );
        assert_eq!(job.progress().state, JobState::Failed);
    }

    #[test]
    fn prepare_includes_distinct_cut_entry_buckets() {
        let mut plan = make_plan();
        plan.segments.push(PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(20.0, 0.0), Point2D::new(30.0, 0.0)],
            closed: false,
            power_percent: 60.0,
            speed_mm_min: 900.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "entry-2".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        });
        let config = GcodeConfig::default();
        let job = JobController::prepare(&plan, &config).unwrap();
        let progress = job.progress();
        assert_eq!(progress.buckets.len(), 2);
        assert_eq!(progress.buckets[0].cut_entry_id, "entry-1");
        assert_eq!(progress.buckets[1].cut_entry_id, "entry-2");
    }

    #[test]
    fn healthy_idle_acknowledgements_do_not_fail_a_job() {
        for mode in [
            beambench_core::TransferMode::Buffered,
            beambench_core::TransferMode::Synchronous,
        ] {
            let config = GcodeConfig {
                gcode_prefix: "G4 P0\n".repeat(200),
                transfer_mode: mode,
                ..GcodeConfig::default()
            };
            let mut job = JobController::prepare(&make_plan(), &config).unwrap();
            let mut transport = MockSerialTransport::new("healthy-idle");
            transport.enqueue_response("Grbl 1.1h");
            let mock = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.poll().unwrap();
            session.mark_ready().unwrap();
            job.start(&mut session).unwrap();

            for _ in 0..job.progress().total_lines + 2 {
                let progress = job.progress();
                for _ in progress.acknowledged_lines..progress.sent_lines {
                    mock.enqueue_response("ok");
                }
                mock.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");
                job.tick(&mut session).unwrap();
                if job.is_complete() {
                    break;
                }
            }
            assert!(job.is_complete(), "healthy {mode:?} job did not complete");
        }
    }

    #[test]
    fn air_assist_dwell_allows_its_delay_but_still_detects_a_missing_ack() {
        for mode in [
            beambench_core::TransferMode::Buffered,
            beambench_core::TransferMode::Synchronous,
        ] {
            for expires in [false, true] {
                let config = GcodeConfig {
                    air_assist_cut_entry_ids: vec!["entry-1".to_owned()],
                    air_assist_on_delay_ms: 10_000,
                    transfer_mode: mode,
                    ..GcodeConfig::default()
                };
                let commands = generate_gcode(&make_plan(), &config).unwrap();
                let dwell_index = commands
                    .iter()
                    .position(|line| line == "G4 P10.000")
                    .unwrap();
                let mut job = JobController::prepare(&make_plan(), &config).unwrap();
                let mut transport = MockSerialTransport::new("air-delay");
                transport.enqueue_response("Grbl 1.1h");
                let mock = transport.handle();
                let mut session = GrblSession::new(Box::new(transport));
                session.connect().unwrap();
                session.poll().unwrap();
                session.mark_ready().unwrap();
                job.start(&mut session).unwrap();
                while job.progress().acknowledged_lines < dwell_index {
                    let progress = job.progress();
                    assert!(progress.sent_lines > progress.acknowledged_lines);
                    for _ in progress.acknowledged_lines..progress.sent_lines.min(dwell_index) {
                        mock.enqueue_response("ok");
                    }
                    job.tick(&mut session).unwrap();
                }
                assert_eq!(
                    job.engine.pending_dwell_duration(),
                    Some(Duration::from_secs(10))
                );
                for _ in 0..IDLE_ACK_DESYNC_REPORT_LIMIT + 3 {
                    mock.enqueue_response("<Idle|MPos:10,0,0|FS:0,0>");
                    job.tick(&mut session).unwrap();
                    assert_eq!(job.progress().state, JobState::Running);
                }
                if expires {
                    job.idle_ack_desync_started = Some(Instant::now() - Duration::from_secs(11));
                    for _ in 0..IDLE_ACK_DESYNC_REPORT_LIMIT - 1 {
                        mock.enqueue_response("<Idle|MPos:10,0,0|FS:0,0>");
                        job.tick(&mut session).unwrap();
                    }
                    mock.enqueue_response("<Idle|MPos:10,0,0|FS:0,0>");
                    assert!(job.tick(&mut session).is_err());
                    assert_eq!(job.progress().state, JobState::Failed);
                } else {
                    mock.enqueue_response("ok");
                    job.tick(&mut session).unwrap();
                    // Completing the dwell must reset the stall detector for the next block.
                    for _ in 0..IDLE_ACK_DESYNC_REPORT_LIMIT - 1 {
                        mock.enqueue_response("<Idle|MPos:10,0,0|FS:0,0>");
                        job.tick(&mut session).unwrap();
                    }
                    for _ in 0..job.progress().total_lines + 2 {
                        let progress = job.progress();
                        for _ in progress.acknowledged_lines..progress.sent_lines {
                            mock.enqueue_response("ok");
                        }
                        mock.enqueue_response("<Idle|MPos:20,0,0|FS:0,0>");
                        job.tick(&mut session).unwrap();
                        if job.is_complete() {
                            break;
                        }
                    }
                    assert!(job.is_complete());
                }
            }
        }
    }

    fn assert_controller_interruption_stops_streaming(response: &str, expected_error: &str) {
        for paused in [false, true] {
            let config = GcodeConfig {
                transfer_mode: beambench_core::TransferMode::Synchronous,
                ..GcodeConfig::default()
            };
            let mut job = JobController::prepare(&make_plan(), &config).unwrap();
            let mut transport = MockSerialTransport::new("interrupted-job");
            transport.enqueue_response("Grbl 1.1h");
            let mock = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.poll().unwrap();
            session.mark_ready().unwrap();
            job.start(&mut session).unwrap();
            if paused {
                job.pause(&mut session).unwrap();
            }
            let before = job.progress();
            mock.enqueue_response(response);
            // A later status in the same receive batch must not hide the interruption.
            mock.enqueue_response("ok");
            mock.enqueue_response("<Idle|MPos:0,0,0|FS:0,0>");
            let error = job.tick(&mut session).unwrap_err();
            assert!(error.to_string().contains(expected_error), "{error}");
            assert_eq!(job.progress().state, JobState::Failed);
            assert_eq!(job.progress().sent_lines, before.sent_lines);
            assert_eq!(job.progress().acknowledged_lines, before.acknowledged_lines);
        }
    }

    #[test]
    fn controller_restart_aborts_running_and_paused_jobs() {
        assert_controller_interruption_stops_streaming("Grbl 1.1h ['$' for help]", "restarted");
        assert_controller_interruption_stops_streaming(
            "SimpleLaser 1.1h ['$' for help]",
            "restarted",
        );
    }

    #[test]
    fn alarm_status_alone_aborts_running_and_paused_jobs() {
        assert_controller_interruption_stops_streaming("<Alarm|MPos:0,0,0|FS:0,0>", "Alarm");
    }
    #[test]
    fn prepare_rejects_oversized_custom_commands_before_start() {
        let config = GcodeConfig {
            gcode_suffix: format!("G1 X{}", "1".repeat(130)),
            ..GcodeConfig::default()
        };
        assert!(JobController::prepare(&make_plan(), &config).is_err());
    }

    // Resending lines the controller lost (feedback #108).

    /// Acknowledged before the loss; the last line ends at X60.494 Y47.412.
    const ACKED_108: [&str; 6] = [
        "G90",
        "G21",
        "G0 X0 Y47.412",
        "G1 F6000",
        "G1 X60.394 S0",
        "G1 X60.494 S500",
    ];
    /// The eight raster lines #108 lost: 120 bytes on the wire.
    const LOST_108: [&str; 8] = [
        "G1 X60.594 S0",
        "G1 X60.694 S500",
        "G1 X60.794 S0",
        "G1 X60.994 S500",
        "G1 X61.094 S0",
        "G1 X61.694 S500",
        "G1 X61.794 S0",
        "G1 X61.894 S500",
    ];
    const TAIL_108: [&str; 2] = ["G1 X62.000 S0", "G1 X62.100 S500"];
    const IDLE_108_WCO: &str = "<Idle|MPos:60.497,47.412,0.000|FS:0,500|WCO:0.000,0.000,0.000>";
    const IDLE_108: &str = "<Idle|MPos:60.497,47.412,0.000|FS:0,500>";
    const IDLE_END: &str = "<Idle|MPos:62.100,47.412,0.000|FS:0,0>";
    /// Idle reports that carry no readable position.
    const IDLE_NO_POSITION: &str = "<Idle|FS:0,500>";
    const IDLE_108_CORRUPT: &str = "<Idle|MPos:60.4x7,47.412,0.000|FS:0,500>";
    const RESEND_SETTINGS: [&str; 3] = ["$13=0", "$100=80.000", "$101=80.000"];
    const BUFFERED: beambench_core::TransferMode = beambench_core::TransferMode::Buffered;

    fn job_lines(parts: &[&[&str]]) -> Vec<String> {
        parts
            .iter()
            .flat_map(|part| part.iter().map(|line| line.to_string()))
            .collect()
    }

    fn job_108(tail: &[&str]) -> Vec<String> {
        job_lines(&[&ACKED_108, &LOST_108, tail])
    }

    #[test]
    fn a_position_report_appended_to_ok_releases_exactly_one_line() {
        let mut rig = Rig::start(
            vec!["G1 X1".into(), "G1 X2".into(), "G1 X3".into()],
            beambench_core::TransferMode::Synchronous,
            &RESEND_SETTINGS,
            false,
        );
        rig.job.tick(&mut rig.session).unwrap();
        assert_eq!(rig.job.progress().sent_lines, 1);
        rig.reply("ok<Run|MPos:1,0,0|FS:100,0>").unwrap();
        assert_eq!(rig.session.status_report_count(), 1);
        assert_eq!(rig.job.progress().acknowledged_lines, 1);
        assert_eq!(rig.job.progress().sent_lines, 2);
        rig.reply("book<Idle|MPos:2,0,0|FS:0,0>").unwrap();
        assert_eq!(rig.job.progress().acknowledged_lines, 1);
        assert_eq!(rig.job.progress().sent_lines, 2);
    }

    /// A job on a mock controller that reported `settings` before the job.
    struct Rig {
        job: JobController,
        session: GrblSession,
        wire: beambench_serial::MockSerialHandle,
    }

    impl Rig {
        fn start(
            lines: Vec<String>,
            mode: beambench_core::TransferMode,
            settings: &[&str],
            separate: bool,
        ) -> Self {
            let mut transport = MockSerialTransport::new("resend");
            transport.enqueue_response("Grbl 1.1h");
            for setting in settings {
                transport.enqueue_response(setting);
            }
            let wire = transport.handle();
            let mut session = GrblSession::new(Box::new(transport));
            session.connect().unwrap();
            session.poll().unwrap();
            session.mark_ready().unwrap();
            let mut job = JobController::from_lines_for_test(lines, mode);
            job.start_with_status_query_separation(&mut session, separate)
                .unwrap();
            Self { job, session, wire }
        }

        fn buffered(lines: Vec<String>) -> Self {
            Self::start(lines, BUFFERED, &RESEND_SETTINGS, false)
        }

        fn reply(&mut self, line: &str) -> Result<(), StreamerError> {
            self.wire.enqueue_response(line);
            self.job.tick(&mut self.session)
        }

        /// Answer an open status query so a separated job keeps sending.
        fn answer_open_status_query(&self) {
            if self.session.status_response_wait_age().is_some() {
                self.wire
                    .enqueue_response("<Run|MPos:0.000,0.000,0.000|FS:1000,0>");
            }
        }

        /// Acknowledge lines in order until `count` are acknowledged.
        fn ack_through(&mut self, count: usize) {
            for _ in 0..1000 {
                let progress = self.job.progress();
                if progress.acknowledged_lines >= count {
                    return;
                }
                for _ in progress.acknowledged_lines..progress.sent_lines.min(count) {
                    self.wire.enqueue_response("ok");
                }
                self.answer_open_status_query();
                self.job.tick(&mut self.session).unwrap();
            }
            panic!("never acknowledged {count} lines");
        }

        /// Report Idle until the stall guard acts on the last report.
        fn stall(&mut self, first: &str, rest: &str) -> Result<(), StreamerError> {
            let flushes = self.flushes();
            self.reply(first)?;
            for _ in 2..IDLE_ACK_DESYNC_REPORT_LIMIT {
                self.reply(rest)?;
            }
            assert_eq!(self.flushes(), flushes, "flushed before the report limit");
            self.reply(rest)
        }

        /// Stall, reject the flush, then confirm the position with `rest`.
        fn clear_and_resend(&mut self, first: &str, rest: &str) {
            self.stall(first, rest).unwrap();
            assert_eq!(
                self.wire.sent_lines().last().map(String::as_str),
                Some(FLUSH_LINE)
            );
            self.reply("error:1").unwrap();
            self.reply(rest).unwrap();
        }

        fn flushes(&self) -> usize {
            self.wire
                .sent_lines()
                .iter()
                .filter(|line| *line == FLUSH_LINE)
                .count()
        }

        fn sent_after_flush(&self) -> Vec<String> {
            let sent = self.wire.sent_lines();
            let flush = sent
                .iter()
                .rposition(|line| line == FLUSH_LINE)
                .expect("no flush line sent");
            sent[flush + 1..].to_vec()
        }

        /// Acknowledge everything, then report Idle until the job completes.
        fn finish(&mut self, idle: &str) {
            for _ in 0..1000 {
                let progress = self.job.progress();
                if progress.state == JobState::Completed {
                    return;
                }
                for _ in progress.acknowledged_lines..progress.sent_lines {
                    self.wire.enqueue_response("ok");
                }
                if progress.acknowledged_lines == progress.total_lines {
                    self.wire.enqueue_response(idle);
                } else {
                    self.answer_open_status_query();
                }
                self.job.tick(&mut self.session).unwrap();
            }
            panic!("job never completed: {:?}", self.job.progress());
        }

        fn error_message(&self) -> String {
            self.job.progress().error_message.unwrap_or_default()
        }

        fn refusal(&self) -> Option<String> {
            self.job.resend_refusal_reason(&self.session)
        }

        /// What the latest status says about a resend waiting to confirm.
        fn confirm_refusal(&self) -> Option<String> {
            let ResendState::Confirming { decided_at, .. } = self.job.resend else {
                panic!("no resend waiting to confirm: {:?}", self.job.resend);
            };
            self.job.confirm_refusal_reason(&self.session, decided_at)
        }
    }

    fn assert_desync_failure(rig: &Rig, result: Result<(), StreamerError>) {
        let error = result.expect_err("the job should have failed").to_string();
        assert!(
            error.contains("Controller reported Idle while")
                && error.contains("command stream is desynchronized"),
            "{error}"
        );
        assert_eq!(rig.job.progress().state, JobState::Failed);
    }

    /// Report Idle until the guard acts, and check that it refused for
    /// `reason` and failed the job without sending a flush.
    fn assert_stall_refused(rig: &mut Rig, first: &str, rest: &str, reason: &str) {
        let flushes = rig.flushes();
        rig.reply(first).unwrap();
        assert_eq!(rig.refusal().as_deref(), Some(reason));
        for _ in 2..IDLE_ACK_DESYNC_REPORT_LIMIT {
            rig.reply(rest).unwrap();
        }
        let result = rig.reply(rest);
        assert_desync_failure(rig, result);
        assert_eq!(rig.flushes(), flushes, "flushed despite: {reason}");
    }

    fn assert_completed_once_resent(rig: &Rig) {
        let progress = rig.job.progress();
        assert_eq!(progress.state, JobState::Completed);
        assert_eq!(progress.sent_lines, progress.total_lines);
        assert_eq!(progress.acknowledged_lines, progress.total_lines);
        assert_eq!(progress.resent_line_batches, 1);
        assert_eq!(rig.flushes(), 1);
    }

    const HELP_TEXT: &str =
        "[HLP:$$ $# $G $I $N $x=val $Nx=line $J=line $SLP $C $X $H ~ ! ? ctrl-x]";
    const RUNNING: &str = "<Run|MPos:0.000,0.000,0.000|FS:1000,0>";

    #[test]
    fn help_nobody_asked_for_does_not_answer_a_job_line() {
        // 16 bytes a line with its end, so seven fit.
        let lines = (0..40).map(|x| format!("G1X{x:04}Y0S100F6")).collect();
        let mut rig = Rig::buffered(lines);
        assert_eq!(rig.wire.sent_lines().len(), 7);

        for _ in 0..3 {
            rig.reply(HELP_TEXT).unwrap();
            rig.reply(RUNNING).unwrap();
            rig.reply("ok").unwrap();
        }
        assert_eq!(rig.wire.sent_lines().len(), 7, "sent more than fits");
        assert_eq!(rig.job.progress().acknowledged_lines, 0);

        rig.reply("ok").unwrap();
        assert_eq!(rig.wire.sent_lines().len(), 8);
        rig.finish("<Idle|MPos:39.000,0.000,0.000|FS:0,0>");
    }

    #[test]
    fn room_is_kept_for_a_board_that_asks_for_help() {
        // Nine 14-byte lines leave one byte free, too little for its `$`.
        let lines: Vec<String> = (0..40).map(|x| format!("G1X{x:04}S100F6")).collect();
        assert_eq!(lines[0].len() + 1, 14);
        let mut rig = Rig::buffered(lines);
        assert_eq!(rig.wire.sent_lines().len(), 9);

        rig.reply(HELP_TEXT).unwrap();
        rig.reply("ok").unwrap();
        rig.reply("ok").unwrap();

        assert_eq!(rig.wire.sent_lines().len(), 9, "no room left for the board");
        assert_eq!(rig.job.engine.bytes_in_flight(), 8 * 14);
    }

    #[test]
    fn the_longest_line_is_still_sent_to_a_board_that_asks_for_help() {
        let longest = format!("G1 X{:0>122}", 1);
        assert_eq!(longest.len(), 126);
        let mut rig = Rig::buffered(vec!["G90".into(), longest.clone(), "M5".into()]);
        assert_eq!(rig.wire.sent_lines(), ["G90"]);

        rig.reply(HELP_TEXT).unwrap();
        rig.reply("ok").unwrap();
        assert_eq!(rig.wire.sent_lines(), ["G90"]);
        rig.reply("ok").unwrap();

        assert_eq!(rig.wire.sent_lines(), ["G90".to_string(), longest]);
    }

    #[test]
    fn report_108_lost_lines_are_cleared_and_resent() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        assert_eq!(rig.wire.sent_lines()[ACKED_108.len()..], LOST_108);
        assert_eq!(rig.job.engine.bytes_in_flight(), 120);

        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        assert_eq!(
            rig.wire.sent_lines().last().map(String::as_str),
            Some(FLUSH_LINE)
        );
        rig.reply("error:1").unwrap();
        assert!(
            rig.sent_after_flush().is_empty(),
            "resent before a fresh Idle confirmed the position"
        );
        rig.reply(IDLE_108).unwrap();
        assert_eq!(rig.sent_after_flush(), LOST_108);
        assert_eq!(rig.job.progress().state, JobState::Running);

        rig.finish(IDLE_END);
        assert_completed_once_resent(&rig);
    }

    #[test]
    fn constant_power_with_the_laser_on_fails_without_flush() {
        // The last acknowledged line left the laser on (S500) under M3, so
        // it is burning one spot for as long as the head rests there.
        let lines = job_lines(&[&["M3 S0"], &ACKED_108, &LOST_108, &TAIL_108]);
        let mut rig = Rig::buffered(lines);
        rig.ack_through(1 + ACKED_108.len());
        assert_stall_refused(
            &mut rig,
            IDLE_108_WCO,
            IDLE_108,
            "laser on at rest in constant power",
        );
    }

    #[test]
    fn dynamic_power_lost_lines_are_still_resent() {
        let lines = job_lines(&[&["M4 S0"], &ACKED_108, &LOST_108, &TAIL_108]);
        let mut rig = Rig::buffered(lines);
        rig.ack_through(1 + ACKED_108.len());
        rig.clear_and_resend(IDLE_108_WCO, IDLE_108);
        assert_eq!(rig.sent_after_flush(), LOST_108);
    }

    #[test]
    fn oks_lost_instead_fails_without_flush() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        // The head is at the last lost line's end: those lines ran and only
        // their oks were lost.
        assert_stall_refused(
            &mut rig,
            "<Idle|MPos:61.894,47.412,0.000|FS:0,0|WCO:0.000,0.000,0.000>",
            "<Idle|MPos:61.894,47.412,0.000|FS:0,0>",
            "head not at the last acknowledged end point",
        );
    }

    #[test]
    fn ok_reply_to_flush_fails_without_resend() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        let result = rig.reply("ok");
        assert_desync_failure(&rig, result);
        assert_eq!(
            rig.job.progress().acknowledged_lines,
            ACKED_108.len(),
            "the flush reply acknowledged a lost line"
        );
        // Nothing later may resend on the failed job.
        let _ = rig.reply(IDLE_108);
        let _ = rig.reply("error:1");
        let _ = rig.reply(IDLE_108);
        assert!(rig.sent_after_flush().is_empty());
        assert_eq!(rig.flushes(), 1);

        // Also while paused.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.job.pause(&mut rig.session).unwrap();
        let result = rig.reply("ok");
        assert_desync_failure(&rig, result);
        assert!(rig.sent_after_flush().is_empty());
    }

    #[test]
    fn failure_during_flush_ends_the_resend() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        assert!(rig.reply("ALARM:1").is_err());
        let _ = rig.reply("error:1");
        let _ = rig.reply(IDLE_108);
        assert!(rig.sent_after_flush().is_empty());
        assert_eq!(rig.job.progress().resent_line_batches, 0);
        assert_eq!(rig.error_message(), "GRBL alarm 1");
    }

    #[test]
    fn head_moved_or_another_reply_after_flush_fails_without_resend() {
        for after_rejection in [
            // Idle where the first lost line ends.
            &["<Idle|MPos:60.594,47.412,0.000|FS:0,0>"][..],
            &["<Run|MPos:60.497,47.412,0.000|FS:1000,0>"][..],
            // Nothing else is owed a reply once the flush was rejected.
            &["ok", IDLE_108][..],
            &["error:1", IDLE_108][..],
        ] {
            let mut rig = Rig::buffered(job_108(&TAIL_108));
            rig.ack_through(ACKED_108.len());
            rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
            rig.reply("error:1").unwrap();
            for line in &after_rejection[..after_rejection.len() - 1] {
                rig.wire.enqueue_response(line);
            }
            let result = rig.reply(after_rejection[after_rejection.len() - 1]);
            assert_desync_failure(&rig, result);
            assert!(rig.sent_after_flush().is_empty(), "{after_rejection:?}");
            assert_eq!(rig.job.progress().acknowledged_lines, ACKED_108.len());
            assert_eq!(rig.job.progress().resent_line_batches, 0);
        }
    }

    /// Whether the engine was handed this response.
    fn engine_saw(rig: &Rig, response: &GrblResponse) -> bool {
        let text = format!("{response:?}");
        rig.job
            .get_console_entries(usize::MAX)
            .iter()
            .any(|entry| entry.content == text)
    }

    #[test]
    fn controller_pause_during_resend_requires_a_fresh_flush_after_resume() {
        for status in [
            "<Hold:0|MPos:60.497,47.412,0.000|FS:0,0>",
            "<Door:0|MPos:60.497,47.412,0.000|FS:0,0>",
        ] {
            for confirming in [false, true] {
                let mut rig = Rig::buffered(job_108(&TAIL_108));
                rig.ack_through(ACKED_108.len());
                rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
                if confirming {
                    rig.reply("error:1").unwrap();
                }
                rig.reply(status).unwrap();
                if !confirming {
                    rig.reply("error:1").unwrap();
                }
                assert_eq!(rig.job.progress().state, JobState::Paused);
                assert_eq!(rig.job.progress().acknowledged_lines, ACKED_108.len());
                assert!(rig.sent_after_flush().is_empty());
                assert!(matches!(rig.job.resend, ResendState::Idle));
                if confirming {
                    // Physical cycle start alone cannot restart a resend.
                    for _ in 0..=IDLE_ACK_DESYNC_REPORT_LIMIT {
                        rig.reply(IDLE_108).unwrap();
                    }
                    assert_eq!(rig.job.progress().state, JobState::Paused);
                    assert_eq!(rig.flushes(), 1);
                }
                rig.job.resume(&mut rig.session).unwrap();
                rig.clear_and_resend(IDLE_108, IDLE_108);
                assert_eq!(rig.flushes(), 2);
                rig.finish(IDLE_END);
                assert_eq!(rig.job.progress().state, JobState::Completed);
                assert_eq!(rig.job.progress().resent_line_batches, 1);
            }
        }
    }

    #[test]
    fn motion_while_flushing_fails_without_resend() {
        for status in [
            "<Run|MPos:60.497,47.412,0.000|FS:1000,500>",
            "<Jog|MPos:60.497,47.412,0.000|FS:1000,0>",
        ] {
            let mut rig = Rig::buffered(job_108(&TAIL_108));
            rig.ack_through(ACKED_108.len());
            rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
            // The attempt ends with the flush reply, which it still takes.
            rig.reply(status).unwrap();
            assert!(
                matches!(rig.job.resend, ResendState::Flushing { moved: true, .. }),
                "{status}"
            );
            // A subsequent hold cannot erase evidence of motion.
            rig.reply("<Hold:0|MPos:60.497,47.412,0.000|FS:0,0>")
                .unwrap();
            let result = rig.reply("error:1");
            assert_desync_failure(&rig, result);
            assert!(
                !engine_saw(&rig, &GrblResponse::Error(1)),
                "{status}: the flush reply reached the engine"
            );
            let _ = rig.reply(IDLE_108);
            assert!(rig.sent_after_flush().is_empty(), "{status}");
            assert_eq!(rig.job.progress().acknowledged_lines, ACKED_108.len());
            assert_eq!(rig.job.progress().resent_line_batches, 0);
        }

        // The same when the flush reply never comes.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.reply("<Run|MPos:60.497,47.412,0.000|FS:1000,500>")
            .unwrap();
        rig.job.flush_reply_timeout = Duration::ZERO;
        let result = rig.job.tick(&mut rig.session);
        assert_desync_failure(&rig, result);
        assert!(rig.sent_after_flush().is_empty());
    }

    #[test]
    fn confirm_must_also_match_where_the_head_was_when_the_resend_was_decided() {
        // Both positions are within 0.01875 mm of the last acknowledged end
        // (X60.494), but 0.034 mm from each other: the head moved.
        const DECIDED_WCO: &str = "<Idle|MPos:60.511,47.412,0.000|FS:0,0|WCO:0.000,0.000,0.000>";
        const DECIDED: &str = "<Idle|MPos:60.511,47.412,0.000|FS:0,0>";
        const ELSEWHERE: &str = "<Idle|MPos:60.477,47.412,0.000|FS:0,0>";

        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(DECIDED_WCO, DECIDED).unwrap();
        rig.reply("error:1").unwrap();
        rig.wire.enqueue_response(ELSEWHERE);
        rig.session.poll_response().unwrap();
        assert_eq!(
            rig.confirm_refusal().as_deref(),
            Some("head moved after flush")
        );

        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(DECIDED_WCO, DECIDED).unwrap();
        rig.reply("error:1").unwrap();
        let result = rig.reply(ELSEWHERE);
        assert_desync_failure(&rig, result);
        assert!(rig.sent_after_flush().is_empty());
        assert_eq!(rig.job.progress().resent_line_batches, 0);

        // Still where it was: resent.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.clear_and_resend(DECIDED_WCO, DECIDED);
        assert_eq!(rig.sent_after_flush(), LOST_108);
    }

    #[test]
    fn no_reply_to_flush_fails_after_two_seconds() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        assert_eq!(rig.job.flush_reply_timeout, Duration::from_secs(2));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.job.tick(&mut rig.session).unwrap();
        assert_eq!(rig.job.progress().state, JobState::Running);

        rig.job.flush_reply_timeout = Duration::ZERO;
        let result = rig.job.tick(&mut rig.session);
        assert_desync_failure(&rig, result);
        // A reply after the deadline neither resends nor replaces the error.
        let _ = rig.reply("error:1");
        let _ = rig.reply(IDLE_108);
        assert!(rig.sent_after_flush().is_empty());
        assert!(!rig.error_message().contains("GRBL error"));

        // Also while paused.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.job.pause(&mut rig.session).unwrap();
        rig.job.flush_reply_timeout = Duration::ZERO;
        let result = rig.job.tick(&mut rig.session);
        assert_desync_failure(&rig, result);
    }

    #[test]
    fn unplain_lost_line_or_relative_mode_fails_without_flush() {
        for (lost, reason) in [
            (&["M8", "G1 X60.594 S0"][..], "line not plain: M8"),
            (
                &["G1 X60.594 S0", "G4 P1", "G1 X60.694 S500"][..],
                "line not plain: G4 P1",
            ),
            (&["G1 X60.594 S0", "G1 Z-1"][..], "line not plain: G1 Z-1"),
        ] {
            let mut rig = Rig::buffered(job_lines(&[&ACKED_108, lost, &TAIL_108]));
            rig.ack_through(ACKED_108.len());
            assert_eq!(rig.wire.sent_lines()[ACKED_108.len()], lost[0]);
            assert_stall_refused(&mut rig, IDLE_108_WCO, IDLE_108, reason);
        }

        let relative = job_lines(&[
            &["G90", "G21", "G0 X0 Y47.412", "G91", "G1 X0.1 S500"],
            &["G1 X0.1 S0", "G1 X0.1 S500"],
        ]);
        let mut rig = Rig::buffered(relative);
        rig.ack_through(5);
        assert_stall_refused(
            &mut rig,
            "<Idle|MPos:0.100,47.412,0.000|FS:0,0|WCO:0.000,0.000,0.000>",
            "<Idle|MPos:0.100,47.412,0.000|FS:0,0>",
            "end point unknown",
        );
    }

    #[test]
    fn invalid_work_position_or_unknown_units_fail_without_flush() {
        let mut rig = Rig::start(
            job_108(&TAIL_108),
            BUFFERED,
            &["$100=80.000", "$101=80.000"],
            false,
        );
        rig.ack_through(ACKED_108.len());
        assert_stall_refused(&mut rig, IDLE_108_WCO, IDLE_108, "report units unknown");

        // MPos-only reports and no WCO yet: the work position is unknown.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        assert_stall_refused(&mut rig, IDLE_108, IDLE_108, "work position not valid");
    }

    #[test]
    fn idle_without_a_position_at_the_decision_fails_without_flush() {
        // No report carries a position; the last one came with a Run report
        // at the last acknowledged end.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.reply("<Run|MPos:60.497,47.412,0.000|FS:1000,500|WCO:0.000,0.000,0.000>")
            .unwrap();
        assert_stall_refused(
            &mut rig,
            IDLE_NO_POSITION,
            IDLE_NO_POSITION,
            "work position not valid",
        );

        // Only the report that decides lacks a readable position.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.reply(IDLE_108_WCO).unwrap();
        for _ in 2..IDLE_ACK_DESYNC_REPORT_LIMIT {
            rig.reply(IDLE_108).unwrap();
        }
        let result = rig.reply(IDLE_108_CORRUPT);
        assert_desync_failure(&rig, result);
        assert_eq!(rig.refusal().as_deref(), Some("work position not valid"));
        assert_eq!(rig.flushes(), 0);
    }

    /// A job whose flush line was just rejected, waiting to confirm.
    fn rig_with_rejected_flush() -> Rig {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.reply("error:1").unwrap();
        assert!(matches!(rig.job.resend, ResendState::Confirming { .. }));
        rig
    }

    #[test]
    fn confirm_without_a_position_fails_without_resend() {
        for confirm in [IDLE_NO_POSITION, IDLE_108_CORRUPT] {
            // The reason it gives, read before the job acts on the report.
            let mut rig = rig_with_rejected_flush();
            rig.wire.enqueue_response(confirm);
            rig.session.poll_response().unwrap();
            assert_eq!(
                rig.confirm_refusal().as_deref(),
                Some("work position not valid"),
                "{confirm}"
            );

            let mut rig = rig_with_rejected_flush();
            let result = rig.reply(confirm);
            assert_desync_failure(&rig, result);
            assert!(rig.sent_after_flush().is_empty(), "{confirm}");
            assert_eq!(rig.job.progress().acknowledged_lines, ACKED_108.len());
            assert_eq!(rig.job.progress().resent_line_batches, 0);
        }
    }

    #[test]
    fn inch_reports_are_converted_before_comparing() {
        let mut rig = Rig::start(
            job_108(&TAIL_108),
            BUFFERED,
            &["$13=1", "$100=80.000", "$101=80.000"],
            false,
        );
        rig.ack_through(ACKED_108.len());
        // X60.497 Y47.412 mm, reported in inches.
        rig.clear_and_resend(
            "<Idle|MPos:2.3818,1.8666,0.0000|FS:0,20|WCO:0.0000,0.0000,0.0000>",
            "<Idle|MPos:2.3818,1.8666,0.0000|FS:0,20>",
        );
        assert_eq!(rig.sent_after_flush(), LOST_108);
    }

    /// Header, then raster lines: line `3 + i` ends at X(50 + 0.1 i) Y47.412.
    fn raster_job(rows: usize) -> Vec<String> {
        let mut lines = job_lines(&[&["G90", "G21", "G0 X0 Y47.412"]]);
        lines.extend((1..=rows).map(|i| {
            let power = if i % 2 == 0 { 0 } else { 500 };
            format!("G1 X{:.3} S{power}", 50.0 + 0.1 * i as f64)
        }));
        lines
    }

    /// Idle at the end of raster line `line`.
    fn raster_idle(line: usize, wco: bool) -> String {
        let x = 50.0 + 0.1 * (line - 3) as f64;
        let wco = if wco { "|WCO:0.000,0.000,0.000" } else { "" };
        format!("<Idle|MPos:{x:.3},47.412,0.000|FS:0,0{wco}>")
    }

    #[test]
    fn fourth_loss_and_same_line_twice_fail() {
        // The resent lines are lost again.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.clear_and_resend(IDLE_108_WCO, IDLE_108);
        assert_eq!(rig.sent_after_flush(), LOST_108);
        assert_stall_refused(&mut rig, IDLE_108, IDLE_108, "same line lost twice");
        assert_eq!(rig.flushes(), 1);

        // Losses at three different lines are resent; the fourth fails.
        let mut rig = Rig::buffered(raster_job(90));
        for acked in [13, 33, 53] {
            rig.ack_through(acked);
            rig.clear_and_resend(&raster_idle(acked, true), &raster_idle(acked, false));
        }
        assert_eq!(rig.job.progress().resent_line_batches, 3);
        rig.ack_through(73);
        assert_stall_refused(
            &mut rig,
            &raster_idle(73, true),
            &raster_idle(73, false),
            "limit reached",
        );
        assert_eq!(rig.flushes(), usize::from(MAX_RESEND_ATTEMPTS));
    }

    #[test]
    fn stop_or_pause_during_flush_never_reports_the_flush_error() {
        // Pause while the flush reply is outstanding; the controller reports
        // Hold before the reply. The reply is taken and the job stays paused.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.job.pause(&mut rig.session).unwrap();
        assert!(matches!(rig.job.resend, ResendState::SwallowReply { .. }));
        rig.wire
            .enqueue_response("<Hold:0|MPos:60.497,47.412,0.000|FS:0,0>");
        rig.reply("error:1").unwrap();
        assert_eq!(rig.job.progress().state, JobState::Paused);
        assert!(matches!(rig.job.resend, ResendState::Idle));
        // After Resume the lost lines get a fresh attempt and the job goes on.
        rig.job.resume(&mut rig.session).unwrap();
        rig.clear_and_resend(IDLE_108, IDLE_108);
        assert_eq!(rig.flushes(), 2);
        assert_eq!(rig.job.progress().state, JobState::Running);
        rig.finish(IDLE_END);
        let progress = rig.job.progress();
        assert_eq!(progress.state, JobState::Completed);
        assert_eq!(progress.acknowledged_lines, progress.total_lines);
        assert_eq!(progress.resent_line_batches, 1);

        // The same without a Hold report in between: the first flush's reply
        // is taken, never failing the job, and a fresh attempt resends.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.job.pause(&mut rig.session).unwrap();
        rig.job.resume(&mut rig.session).unwrap();
        rig.reply("error:1").unwrap();
        assert!(!rig.error_message().contains("GRBL error"));
        assert!(rig.sent_after_flush().is_empty());
        rig.clear_and_resend(IDLE_108, IDLE_108);
        assert_eq!(rig.flushes(), 2);
        assert_eq!(rig.sent_after_flush(), LOST_108);
        assert_eq!(rig.job.progress().state, JobState::Running);

        // Pause after the rejection, before the position is confirmed.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.reply("error:1").unwrap();
        rig.job.pause(&mut rig.session).unwrap();
        assert!(matches!(rig.job.resend, ResendState::Idle));
        assert_eq!(rig.refusal().as_deref(), Some("paused"));
        let result = rig.reply(IDLE_108);
        assert_desync_failure(&rig, result);
        assert!(rig.sent_after_flush().is_empty());

        // Stop while the flush reply is outstanding.
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.job.cancel(&mut rig.session).unwrap();
        assert!(matches!(rig.job.resend, ResendState::Idle));
        assert_eq!(rig.job.progress().state, JobState::Cancelled);
        assert_eq!(rig.job.progress().error_message, None);
        assert_eq!(rig.wire.sent_lines().last().map(String::as_str), Some("M5"));
    }

    #[test]
    fn separate_status_queries_path_resends_report_108() {
        let mut rig = Rig::start(job_108(&TAIL_108), BUFFERED, &RESEND_SETTINGS, true);
        rig.ack_through(ACKED_108.len());
        assert_eq!(rig.wire.sent_lines()[ACKED_108.len()..], LOST_108);
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        assert_eq!(rig.flushes(), 1);

        // No status query may share the wire with the flush reply.
        let queries = rig.wire.sent_bytes().len();
        rig.job.last_status_poll = None;
        rig.job.tick(&mut rig.session).unwrap();
        assert_eq!(rig.wire.sent_bytes().len(), queries);

        rig.reply("error:1").unwrap();
        assert!(rig.sent_after_flush().is_empty());
        rig.reply(IDLE_108).unwrap();
        for _ in 0..20 {
            if rig.sent_after_flush().len() >= LOST_108.len() {
                break;
            }
            rig.answer_open_status_query();
            rig.job.tick(&mut rig.session).unwrap();
        }
        assert_eq!(rig.sent_after_flush(), LOST_108);

        rig.finish(IDLE_END);
        assert_completed_once_resent(&rig);
    }

    #[test]
    fn resend_of_final_lines_completes_job() {
        let mut rig = Rig::buffered(job_108(&[]));
        rig.ack_through(ACKED_108.len());
        assert!(rig.job.engine.all_sent());
        rig.clear_and_resend(IDLE_108_WCO, IDLE_108);
        assert_eq!(rig.sent_after_flush(), LOST_108);
        assert!(!rig.job.engine.all_acknowledged());
        // An Idle before the resent lines are acknowledged must not finish it.
        rig.reply(IDLE_108).unwrap();
        assert_eq!(rig.job.progress().state, JobState::Running);

        rig.finish("<Idle|MPos:61.894,47.412,0.000|FS:0,0>");
        assert_completed_once_resent(&rig);
    }

    #[test]
    fn status_before_flush_reply_is_not_the_reply() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.stall(IDLE_108_WCO, IDLE_108).unwrap();
        rig.reply(IDLE_108).unwrap();
        assert!(matches!(rig.job.resend, ResendState::Flushing { .. }));

        // A status received before the reply cannot confirm the position.
        rig.wire.enqueue_response(IDLE_108);
        rig.reply("error:1").unwrap();
        assert!(matches!(rig.job.resend, ResendState::Confirming { .. }));
        assert!(rig.sent_after_flush().is_empty());

        rig.reply(IDLE_108).unwrap();
        assert_eq!(rig.sent_after_flush(), LOST_108);
    }

    #[test]
    fn synchronous_mode_resends_single_lost_line() {
        let mut rig = Rig::start(
            job_108(&TAIL_108),
            beambench_core::TransferMode::Synchronous,
            &RESEND_SETTINGS,
            false,
        );
        rig.ack_through(ACKED_108.len());
        assert_eq!(rig.wire.sent_lines()[ACKED_108.len()..], [LOST_108[0]]);
        rig.clear_and_resend(IDLE_108_WCO, IDLE_108);
        assert_eq!(rig.sent_after_flush(), [LOST_108[0]]);

        rig.finish(IDLE_END);
        assert_completed_once_resent(&rig);
    }

    #[test]
    fn synchronous_mode_streams_one_line_handles_pgm_end_and_preserves_tail_controls() {
        let lines = vec![
            "G90".into(),
            "G1 X10 Y10 S200 F1000".into(),
            "G1 X20 Y10".into(),
            "M5".into(),
        ];
        // Subcase 1: Pause/Resume during the tail window, then [MSG:Pgm End] + fresh Idle completes.
        let (mut session, wire) = ready_session_with_laser_mode(1);
        let mut job = JobController::from_lines_for_test(
            lines.clone(),
            beambench_core::TransferMode::Synchronous,
        );
        job.start(&mut session).unwrap();
        for expected_sent in 1..=lines.len() {
            assert_eq!(wire.sent_lines().len(), expected_sent);
            // Without an `ok`, another tick must not send the next line.
            job.tick(&mut session).unwrap();
            assert_eq!(wire.sent_lines().len(), expected_sent);
            wire.enqueue_response("ok");
            wire.enqueue_response("<Run|MPos:10.000,10.000,0.000|FS:1000,200>");
            job.tick(&mut session).unwrap();
        }
        assert_eq!(job.progress().acknowledged_lines, lines.len());
        assert_eq!(job.progress().state, JobState::Running);

        // [MSG:Pgm End] is handled cleanly without error and does not prematurely finish while Run continues.
        wire.enqueue_response("[MSG:Pgm End]");
        wire.enqueue_response("<Run|MPos:20.000,10.000,0.000|FS:1000,0>");
        job.tick(&mut session).unwrap();
        assert!(!job.is_failed());
        assert_eq!(job.progress().state, JobState::Running);

        // Pause and resume stay usable in this tail window.
        job.pause(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Paused);
        wire.enqueue_response("<Hold:0|MPos:20.000,10.000,0.000|FS:0,0>");
        job.tick(&mut session).unwrap();
        job.resume(&mut session).unwrap();
        wire.enqueue_response("<Run|MPos:20.000,10.000,0.000|FS:1000,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Running);

        // Fresh Idle completes the job.
        wire.enqueue_response("<Idle|MPos:20.000,10.000,0.000|FS:0,0>");
        job.tick(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Completed);

        // Subcase 2: Cancel stays usable in the tail window after all lines are acknowledged.
        let (mut session, wire) = ready_session_with_laser_mode(1);
        let mut job =
            JobController::from_lines_for_test(lines, beambench_core::TransferMode::Synchronous);
        job.start(&mut session).unwrap();
        for _ in 0..4 {
            wire.enqueue_response("ok");
            wire.enqueue_response("<Run|MPos:10.000,10.000,0.000|FS:1000,200>");
            job.tick(&mut session).unwrap();
        }
        assert_eq!(job.progress().state, JobState::Running);
        job.cancel(&mut session).unwrap();
        assert_eq!(job.progress().state, JobState::Cancelled);
    }

    #[test]
    fn mpos_with_wco_compares_work_position() {
        let mut rig = Rig::buffered(job_108(&TAIL_108));
        rig.ack_through(ACKED_108.len());
        rig.clear_and_resend(
            "<Idle|MPos:70.497,57.412,0|WCO:10,10,0>",
            "<Idle|MPos:70.497,57.412,0.000|FS:0,500>",
        );
        assert_eq!(rig.sent_after_flush(), LOST_108);
    }
}
