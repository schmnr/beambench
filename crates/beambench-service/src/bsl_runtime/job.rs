use super::*;
use crate::ops::planning::PreparedBslRun;
use beambench_common::machine::{JobProgress, JobState};
use beambench_galvo::bsl::cover::DoorInput;
use std::sync::atomic::AtomicUsize;

pub(crate) struct PreparedG3Job {
    pub(crate) plan: PreparedBslRun,
    pub(crate) cover: DoorInput,
}

pub struct BslRuntimeJob {
    result: mpsc::Receiver<Result<JobState, String>>,
    cancel: mpsc::Sender<()>,
    acknowledged: Arc<AtomicUsize>,
    started: Instant,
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
            cover,
        } = job;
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
        let total_lines = prepared.instruction_count();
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
                    let lists = prepared.sequence().map_err(|e| e.message)?;
                    // The normal Start request admitted these frozen single-focus lists.
                    // The live controller, cover and selector are compared before dispatch.
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    if sdk::uses_library() {
                        let state = {
                            use beambench_galvo::bsl::staging::windows::SequenceOutcome;
                            let outcome = unsafe {
                                sdk::run_marking_job_with_progress_at(
                                    &port,
                                    &lists,
                                    prepared.fiber_start_us(),
                                    &cover,
                                    timeout,
                                    &cancelled,
                                    &|| active.store(true, Ordering::Release),
                                    &|count| {
                                        counter.fetch_add(count, Ordering::Release);
                                    },
                                )
                            }?;
                            match outcome {
                                SequenceOutcome::Completed(_) => JobState::Completed,
                                SequenceOutcome::Stopped(_) => JobState::Cancelled,
                            }
                        };
                        return Ok(state);
                    }
                    // Without it the job goes directly over USB.
                    let state = match sdk::run_native_job_at(
                        &port,
                        &lists,
                        prepared.fiber_start_us(),
                        &cover,
                        timeout,
                        &cancelled,
                        &|| active.store(true, Ordering::Release),
                        &|count| {
                            counter.fetch_add(count, Ordering::Release);
                        },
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
            started: Instant::now(),
            progress: JobProgress {
                state: JobState::Running,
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
            let count = self.acknowledged.load(Ordering::Acquire);
            self.progress.acknowledged_lines = count;
            self.progress.sent_lines = count;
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
                started: Instant::now(),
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
                started: Instant::now(),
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
