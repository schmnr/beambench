use super::*;
use crate::ops::planning::PreparedBslRun;
use beambench_common::DepthPassProgress;
use beambench_common::machine::{JobProgress, JobState};
use beambench_galvo::bsl::cover::DoorInput;
use std::sync::atomic::AtomicUsize;

pub(crate) struct PreparedG3Job {
    pub(crate) plan: PreparedBslRun,
    pub(crate) encoded: beambench_galvo::bsl::native::EncodedJob,
    pub(crate) cover: DoorInput,
}

pub struct BslRuntimeJob {
    result: mpsc::Receiver<Result<JobState, String>>,
    cancel: mpsc::Sender<()>,
    acknowledged: Arc<AtomicUsize>,
    /// Every sliced depth pass of the job, in the order it runs them.
    pass_markers: Vec<(DepthPassProgress, usize)>,
    /// How many of them the laser has reached.
    passes: Arc<AtomicUsize>,
    started: Instant,
    /// How long the whole job was expected to take, in seconds.
    estimated_secs: f64,
    progress: JobProgress,
}

impl BslStatusSession {
    pub(crate) fn start_marking_job(
        &mut self,
        job: PreparedG3Job,
        estimated: f64,
        ctx: &ServiceContext,
        generation: u64,
    ) -> ServiceResult<BslRuntimeJob> {
        self.reap_wait();
        if self.state().0 != SessionState::Ready || self.wait.is_some() {
            return Err(ServiceError::invalid_state(
                "The G3 must be idle before starting a job.",
            ));
        }
        let PreparedG3Job {
            plan: prepared,
            encoded,
            cover,
        } = job;
        // The plan's figure leaves out the galvo's settling delays, which are
        // most of the run at high mark speeds. Never allow less than the
        // lists themselves take.
        let estimated = estimated.max(prepared.estimated_secs());
        let timeout = Duration::try_from_secs_f64(estimated * 2.0 + 10.0)
            .map_err(|_| ServiceError::invalid_input("Invalid G3 job time estimate."))?;
        let port = self.port_path.clone();
        let estop = Arc::clone(&ctx.emergency_stop_generation);
        let shutdown = Arc::clone(&ctx.shutting_down);
        let (cancel, requests) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let (complete, result) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let active = Arc::clone(&busy);
        let acknowledged = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&acknowledged);
        let passes = Arc::new(AtomicUsize::new(0));
        let reached = Arc::clone(&passes);
        let pass_markers = prepared.pass_markers();
        let total_lines = prepared.instruction_count();
        let planned_laser_source = prepared.planned_source();
        // Only the validated packets and progress metadata are needed while running.
        drop(prepared);
        std::thread::Builder::new()
            .name("g3-marking-job".into())
            .spawn(move || {
                let interrupted = std::cell::Cell::new(false);
                let cancelled = || {
                    if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        interrupted.set(true);
                    }
                    interrupted.get()
                        || estop.load(Ordering::Acquire) != generation
                        || shutdown.load(Ordering::Acquire)
                };
                let run = (|| {
                    // The normal Start request admitted these frozen single-focus lists.
                    // The live controller, cover and selector are compared before dispatch.
                    // The job goes directly over USB.
                    let state = match sdk::run_native_job_at(
                        &port,
                        encoded,
                        &cover,
                        timeout,
                        &cancelled,
                        &|| active.store(true, Ordering::Release),
                        &|count| {
                            counter.fetch_add(count, Ordering::Release);
                        },
                        &|count| reached.store(count, Ordering::Release),
                    )? {
                        beambench_galvo::bsl::native::JobRun::Completed => JobState::Completed,
                        beambench_galvo::bsl::native::JobRun::Stopped(_) => JobState::Cancelled,
                    };
                    Ok(state)
                })();
                let _ = complete.send(run);
                drop(release);
            })
            .map_err(|error| ServiceError::machine(format!("Starting G3 job worker: {error}")))?;
        self.marking_started = true;
        self.previous_inputs = None;
        self.cover_trial = None;
        self.wait = Some(WaitOwner {
            cancel: cancel.clone(),
            released,
            frame_idle: None,
            busy,
        });
        Ok(BslRuntimeJob {
            result,
            cancel,
            acknowledged,
            pass_markers,
            passes,
            started: Instant::now(),
            estimated_secs: estimated,
            progress: JobProgress {
                state: JobState::Running,
                planned_laser_source,
                total_lines,
                estimated_remaining_secs: estimated,
                ..Default::default()
            },
        })
    }
}

impl BslRuntimeJob {
    pub fn progress(&self) -> JobProgress {
        self.progress.clone()
    }

    pub fn tick(&mut self) -> JobProgress {
        if self.progress.state == JobState::Running {
            self.progress.elapsed_secs = self.started.elapsed().as_secs_f64();
            self.progress.estimated_remaining_secs =
                (self.estimated_secs - self.progress.elapsed_secs).max(0.0);
            match self.result.try_recv() {
                Ok(Ok(state)) => self.progress.state = state,
                Err(mpsc::TryRecvError::Empty) => {}
                failure => {
                    self.progress.state = JobState::Failed;
                    self.progress.error_message = Some(match failure {
                        Ok(Err(message)) => message,
                        _ => "G3 worker exited without confirming completion.".into(),
                    });
                }
            }
            // A pass marker confirms all preceding instructions, including
            // cleanup. The group's last instructions still need its final ack.
            let marker = self
                .passes
                .load(Ordering::Acquire)
                .checked_sub(1)
                .and_then(|index| self.pass_markers.get(index));
            let count = self
                .acknowledged
                .load(Ordering::Acquire)
                .max(marker.map_or(0, |(_, through)| *through));
            self.progress.acknowledged_lines = count;
            self.progress.sent_lines = count;
            self.progress.depth_pass = marker.map(|(tag, _)| *tag);
            if self.progress.state != JobState::Running {
                self.progress.estimated_remaining_secs = 0.;
            }
        }
        self.progress()
    }

    /// Tick on the connection the job runs on. A job the G3 has finished is
    /// no longer marking, so lift, focus and frame can use the G3 again
    /// without a Stop first.
    pub(crate) fn tick_on(&mut self, session: &mut BslStatusSession) -> JobProgress {
        let progress = self.tick();
        if progress.state == JobState::Completed {
            session.marking_started = false;
        }
        progress
    }

    pub fn cancel(&mut self, session: &mut BslStatusSession) -> Result<JobProgress, String> {
        session.stop()?;
        let progress = self.tick();
        match progress.state {
            JobState::Cancelled | JobState::Completed => Ok(progress),
            _ => Err(progress
                .error_message
                .unwrap_or_else(|| "G3 job shutdown is unconfirmed.".into())),
        }
    }
}

impl Drop for BslRuntimeJob {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acknowledged_lines_cannot_complete_a_g3_job_without_a_worker_result() {
        for disconnected_worker in [false, true] {
            let (worker, result) = mpsc::channel();
            let (cancel, _requests) = mpsc::channel();
            let mut job = BslRuntimeJob {
                result,
                cancel,
                acknowledged: Arc::new(AtomicUsize::new(12)),
                pass_markers: Vec::new(),
                passes: Arc::new(AtomicUsize::new(0)),
                started: Instant::now(),
                estimated_secs: 0.0,
                progress: JobProgress {
                    state: JobState::Running,
                    total_lines: 12,
                    ..Default::default()
                },
            };
            let progress = job.tick();
            assert_eq!(progress.acknowledged_lines, progress.total_lines);
            assert_eq!(progress.state, JobState::Running);
            let message = if disconnected_worker {
                "G3 worker exited without confirming completion."
            } else {
                let error = "G3 disconnected during list execution. Stop unconfirmed.";
                worker.send(Err(error.into())).unwrap();
                error
            };
            drop(worker);
            let progress = job.tick();
            assert_eq!(progress.state, JobState::Failed);
            assert_eq!(progress.error_message.as_deref(), Some(message));
            assert_eq!(job.tick().state, JobState::Failed);
        }
    }

    #[test]
    fn a_depth_job_reports_the_last_pass_the_laser_reached() {
        use beambench_common::DepthPassProgress;
        let (worker, result) = mpsc::channel();
        let (cancel, _requests) = mpsc::channel();
        let passes = Arc::new(AtomicUsize::new(0));
        let mut job = BslRuntimeJob {
            result,
            cancel,
            acknowledged: Arc::new(AtomicUsize::new(0)),
            pass_markers: (1..=3)
                .map(|pass| (DepthPassProgress { pass, total: 3 }, pass as usize * 7))
                .collect(),
            passes: Arc::clone(&passes),
            started: Instant::now(),
            estimated_secs: 0.0,
            progress: JobProgress {
                state: JobState::Running,
                ..Default::default()
            },
        };
        assert_eq!(job.tick().depth_pass, None);
        passes.store(2, Ordering::Release);
        let reached = Some(DepthPassProgress { pass: 2, total: 3 });
        assert_eq!(job.tick().depth_pass, reached);
        assert_eq!(job.progress().acknowledged_lines, 14);
        assert_eq!(job.progress().sent_lines, 14);
        // A stopped job keeps it, for Start at pass.
        worker.send(Ok(JobState::Cancelled)).unwrap();
        let stopped = job.tick();
        assert_eq!(stopped.state, JobState::Cancelled);
        assert_eq!(stopped.depth_pass, reached);
        assert_eq!(stopped.acknowledged_lines, 14);
    }

    #[test]
    fn the_remaining_time_counts_down_while_the_job_runs() {
        let (_worker, result) = mpsc::channel();
        let (cancel, _requests) = mpsc::channel();
        let mut job = BslRuntimeJob {
            result,
            cancel,
            acknowledged: Arc::new(AtomicUsize::new(0)),
            pass_markers: Vec::new(),
            passes: Arc::new(AtomicUsize::new(0)),
            started: Instant::now() - Duration::from_secs(30),
            estimated_secs: 100.0,
            progress: JobProgress {
                state: JobState::Running,
                estimated_remaining_secs: 100.0,
                ..Default::default()
            },
        };
        let remaining = job.tick().estimated_remaining_secs;
        assert!((69.0..=70.0).contains(&remaining), "{remaining}");
        // A job that runs past its estimate shows none left, not less.
        job.started = Instant::now() - Duration::from_secs(150);
        assert_eq!(job.tick().estimated_remaining_secs, 0.0);
    }

    #[test]
    fn a_finished_g3_job_leaves_the_connection_idle() {
        for outcome in [Ok(JobState::Completed), Err("G3 timed out.".to_owned())] {
            let idle = BoardStatus {
                connected: true,
                cache_ready: true,
                free_4k_blocks: 255,
                list_state: Some(ListState::Idle),
            };
            let mut session = BslStatusSession::from_board("test".into(), idle).unwrap();
            session.marking_started = true;
            let (worker, result) = mpsc::channel();
            let (cancel, _requests) = mpsc::channel();
            let mut job = BslRuntimeJob {
                result,
                cancel,
                acknowledged: Arc::new(AtomicUsize::new(0)),
                pass_markers: Vec::new(),
                passes: Arc::new(AtomicUsize::new(0)),
                started: Instant::now(),
                estimated_secs: 0.0,
                progress: JobProgress {
                    state: JobState::Running,
                    ..Default::default()
                },
            };
            assert_eq!(job.tick_on(&mut session).state, JobState::Running);
            assert!(session.marking_started);
            let completed = outcome.is_ok();
            worker.send(outcome).unwrap();
            job.tick_on(&mut session);
            // A failed job may still be marking, so Stop and disconnect still stop it.
            assert_eq!(session.marking_started, !completed);
        }
    }
}
