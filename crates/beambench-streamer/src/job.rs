//! Job controller — orchestrates the lifecycle of a streaming job.

use crate::engine::StreamingEngine;
use crate::error::StreamerError;
use crate::progress::ProgressTracker;
use beambench_common::ConsoleEntry;
use beambench_common::machine::{JobProgress, JobProgressBucket, JobState, MachineRunState};
#[cfg(test)]
use beambench_grbl::generate_gcode;
use beambench_grbl::{GcodeConfig, GcodeSpool, GrblSession, RecoverableGcode};
use beambench_planner::{ExecutionPlan, PlanSegment};
use std::time::{Duration, Instant};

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
        // Apply replies in wire order. A later read failure must not discard
        // earlier acknowledgements or replace the controller's first error.
        while let Some(response) = session.poll_response()? {
            let acknowledged = matches!(response, beambench_grbl::parser::GrblResponse::Ok)
                && self.engine.bytes_in_flight() > 0;
            self.engine.handle_response(&response, &mut self.progress)?;
            if acknowledged
                || matches!(&response, beambench_grbl::parser::GrblResponse::Status(status) if status.run_state != MachineRunState::Idle)
            {
                self.idle_ack_desync_reports = 0;
                self.idle_ack_desync_started = None;
                self.last_idle_ack_desync_status_count = session.status_report_count();
            }
        }

        if self.separate_status_queries {
            // A fresh Idle from a drained window cannot confirm a stall for
            // commands we have not sent yet.
            self.fail_if_idle_with_unacknowledged_bytes(session)?;
            self.tick_with_separate_status_queries(session)?;
        } else {
            self.engine.send_tick(session, &mut self.progress)?;
            if self
                .last_status_poll
                .is_none_or(|at| at.elapsed() >= STATUS_POLL_INTERVAL)
            {
                session.poll_status()?;
                self.last_status_poll = Some(Instant::now());
            }
        }

        // The idle health check does not run during a job, so detect a
        // controller (or Wi-Fi bridge) that accepts writes but went silent.
        if let Some(age) = session.status_response_wait_age()
            && age > self.status_timeout
            && !self.engine.homing_in_flight()
        {
            let message = format!(
                "The controller stopped responding for {} seconds during the job. Streaming stopped. Check the machine and the connection.",
                age.as_secs()
            );
            self.engine.fail(message.clone(), &mut self.progress);
            return Err(StreamerError::JobFailed(message));
        }

        self.stop_spindle_mode_output_when_held(session)?;

        if !self.separate_status_queries {
            self.fail_if_idle_with_unacknowledged_bytes(session)?;
        }

        // Check completion. A GRBL `ok` only means the line was accepted into
        // the controller's buffer — motion (including the final M5) can lag by
        // many seconds, so completion requires an Idle status RECEIVED AFTER
        // the last acknowledgment (last_status alone may be a stale pre-job
        // Idle, which would complete the job while the laser is still moving).
        if self.engine.all_acknowledged() && !self.engine.is_failed() && !self.engine.is_cancelled()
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
        let waiting_for_status = session.status_response_wait_age().is_some();
        let paused = self.engine.is_paused();
        let confirming_idle_stall = self.idle_ack_desync_reports > 0;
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
        let status_count = session.status_report_count();
        let fresh_job_status_seen = status_count > self.job_start_status_baseline;
        let idle_with_unacknowledged_bytes = fresh_job_status_seen
            && !self.engine.all_acknowledged()
            && self.engine.bytes_in_flight() > 0
            && session.last_status().run_state == MachineRunState::Idle;

        if !idle_with_unacknowledged_bytes {
            self.idle_ack_desync_reports = 0;
            self.idle_ack_desync_started = None;
            self.last_idle_ack_desync_status_count = status_count;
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

        let message = format!(
            "Controller reported Idle while {} bytes were still waiting for acknowledgement. The command stream is desynchronized, so the job was stopped instead of hanging.",
            self.engine.bytes_in_flight()
        );
        self.engine.fail(message.clone(), &mut self.progress);
        Err(StreamerError::JobFailed(message))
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
        if spindle_mode && status.run_state == MachineRunState::Hold && status.spindle_speed > 0.0 {
            session.send_realtime(beambench_grbl::commands::spindle_stop_override())?;
            self.spindle_stop_sent = true;
        }
        Ok(())
    }

    /// Pause the job.
    pub fn pause(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        // A failed hold write means the link is broken. Fail the job so the
        // service stops and releases the controller, rather than leaving the
        // engine paused while the job still reports Running.
        if let Err(error) = session.feed_hold() {
            let message =
                format!("Pause could not be sent to the controller: {error}. Streaming stopped.");
            self.engine.fail(message.clone(), &mut self.progress);
            return Err(StreamerError::JobFailed(message));
        }
        self.engine.pause();
        self.spindle_stop_sent = false;
        session.pause()?;
        self.progress.set_state(JobState::Paused);
        Ok(())
    }

    /// Resume the job.
    pub fn resume(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        session.cycle_start()?;
        session.resume()?;
        self.engine.resume();
        // Cycle start restores the output after a spindle stop override.
        self.spindle_stop_sent = false;
        self.progress.set_state(JobState::Running);
        Ok(())
    }

    /// Cancel the job.
    pub fn cancel(&mut self, session: &mut GrblSession) -> Result<(), StreamerError> {
        self.engine.cancel();
        session.soft_reset()?;
        session.send_command("M5")?;
        self.progress.set_state(JobState::Cancelled);
        Ok(())
    }

    /// Get a snapshot of current progress.
    pub fn progress(&self) -> JobProgress {
        self.progress.snapshot()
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

fn build_progress_buckets(plan: &ExecutionPlan) -> Vec<JobProgressBucket> {
    let mut buckets = Vec::<JobProgressBucket>::new();
    for segment in &plan.segments {
        let (layer_id, cut_entry_id) = match segment {
            PlanSegment::Vector {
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
            err.to_string().contains("command stream is desynchronized"),
            "unexpected error: {err}"
        );
        assert_eq!(job.progress().state, JobState::Failed);
    }

    #[test]
    fn prepare_includes_distinct_cut_entry_buckets() {
        let mut plan = make_plan();
        plan.segments.push(PlanSegment::Vector {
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
}
