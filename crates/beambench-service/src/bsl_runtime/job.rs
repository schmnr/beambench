use super::*;
use crate::ops::planning::PreparedBslRun;
use beambench_common::DepthPassProgress;
use beambench_common::machine::{JobProgress, JobState};
use beambench_galvo::bsl::cover::DoorInput;
use std::sync::atomic::{AtomicI32, AtomicUsize};

pub(crate) struct PreparedBslRotaryStrip {
    pub(crate) encoded: beambench_galvo::bsl::native::EncodedJob,
    pub(crate) turn_steps: i64,
    pub(crate) instructions: usize,
}

pub(crate) struct PreparedBslZStretch {
    pub(crate) encoded: beambench_galvo::bsl::native::EncodedJob,
    pub(crate) delta_down_mm: f64,
    pub(crate) instructions: usize,
}

pub(crate) enum BslEncodedWork {
    Flat(beambench_galvo::bsl::native::EncodedJob),
    Rotary {
        strips: Vec<PreparedBslRotaryStrip>,
        steps_per_rotation: f64,
    },
    ZStepped {
        stretches: Vec<PreparedBslZStretch>,
        z_axis: beambench_core::galvo::GalvoZAxisConfig,
    },
}

pub(crate) struct PreparedBslJob {
    pub(crate) completion_io: beambench_core::galvo::GalvoIoConfig,
    pub(crate) focus_test: Option<(beambench_core::MachineProfile, String, f64)>,
    pub(crate) plan: PreparedBslRun,
    pub(crate) encoded: BslEncodedWork,
    pub(crate) cover: DoorInput,
    /// Signed lift pulses that lower the focus by a millimetre, for a job
    /// that moves the focus lift.
    pub(crate) lift_pulses_per_mm: Option<f64>,
}

/// Sent to the app when a job leaves the focus lift below where it started
/// and when it is brought back.
pub(crate) const FOCUS_LIFT_EVENT: &str = "machine.focus_lift";

/// After a job that lowered the focus lift: bring it back to where it stood
/// when the job started, and tell the app. `offset` is where the lift stands,
/// in pulses from there. The lift stays where it is after a job that failed,
/// after Emergency Stop and when the app is closing. Returns where the lift
/// was left.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settle_lift(
    offset: i32,
    per_mm: f64,
    ended_well: bool,
    emergency: &dyn Fn() -> bool,
    leave: &dyn Fn() -> bool,
    returning: &AtomicBool,
    move_lift: &dyn Fn(i32, &dyn Fn() -> bool) -> beambench_galvo::bsl::native::LiftMove,
    emit: &dyn Fn(&str, serde_json::Value),
) -> i32 {
    let below = |offset: i32| f64::from(offset) / per_mm;
    let tell = |state: &str, offset: i32| {
        emit(
            FOCUS_LIFT_EVENT,
            serde_json::json!({ "state": state, "below_start_mm": below(offset) }),
        );
    };
    if offset == 0 {
        return 0;
    }
    // Less than the lift can move: it is as good as back.
    if offset.unsigned_abs() < beambench_galvo::bsl::native::SMALLEST_LIFT_MOVE {
        return offset;
    }
    if !ended_well || emergency() {
        tell("left", offset);
        return offset;
    }
    returning.store(true, Ordering::Release);
    tell("returning", offset);
    let moved = move_lift(-offset, &|| emergency() || leave());
    // A counter that could not be read leaves the last known place standing.
    let offset = offset + moved.moved.unwrap_or(0);
    let back = moved.left.is_ok()
        && offset.unsigned_abs() < beambench_galvo::bsl::native::SMALLEST_LIFT_MOVE;
    tell(if back { "returned" } else { "left" }, offset);
    offset
}

/// A pause is asked for here and happens in the worker. Nothing here waits
/// for the controller: Stop must never queue behind a pause.
#[derive(Default)]
struct PauseControl {
    /// Whether this job may be paused at all.
    allowed: bool,
    /// What the Pause and Resume buttons last asked for.
    wanted: Arc<AtomicBool>,
    /// Set by the worker while the controller shows the job held.
    confirmed: Arc<AtomicBool>,
    /// Since when the job is seen paused.
    since: Option<Instant>,
    /// Time spent in earlier pauses of this job.
    total: Duration,
}

pub struct BslRuntimeJob {
    result: mpsc::Receiver<Result<JobState, String>>,
    cancel: mpsc::Sender<()>,
    pause: PauseControl,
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

/// How long to say the job will take, and how long to let it run.
///
/// The lists' own time is the one the laser keeps. The plan's figure is made
/// for a laser head that has to be moved: too long for mirrors between many
/// small shapes, and too short where the settling delays are most of the run.
/// The limit still allows for the longer of the two.
fn expected_time_and_limit(plan_secs: f64, list_secs: f64) -> ServiceResult<(f64, Duration)> {
    let limit = Duration::try_from_secs_f64(plan_secs.max(list_secs) * 2.0 + 10.0)
        .map_err(|_| ServiceError::invalid_input("Invalid galvo job time estimate."))?;
    Ok((list_secs, limit))
}

impl BslStatusSession {
    pub(crate) fn start_marking_job(
        &mut self,
        job: PreparedBslJob,
        estimated: f64,
        ctx: &ServiceContext,
        generation: u64,
    ) -> ServiceResult<BslRuntimeJob> {
        self.reap_wait();
        if !self.can_run_job() {
            return Err(ServiceError::invalid_state(
                "This BSL connection supports status and Stop only.",
            ));
        }
        if self.state().0 != SessionState::Ready || self.wait.is_some() {
            return Err(ServiceError::invalid_state(
                "The laser must be idle before starting a job.",
            ));
        }
        let PreparedBslJob {
            completion_io,
            focus_test,
            plan: prepared,
            encoded,
            cover,
            lift_pulses_per_mm,
        } = job;
        let emit = ctx.event_emitter();
        let lift_at = Arc::new(AtomicI32::new(0));
        let returning_lift = Arc::new(AtomicBool::new(false));
        let leave_lift = Arc::new(AtomicBool::new(false));
        let (lift_returning, lift_left) = (Arc::clone(&returning_lift), Arc::clone(&leave_lift));
        let (estimated, timeout) = expected_time_and_limit(estimated, prepared.estimated_secs())?;
        let port = self.port_path.clone();
        let estop = Arc::clone(&ctx.emergency_stop_generation);
        let shutdown = Arc::clone(&ctx.shutting_down);
        let (cancel, requests) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let (complete, result) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let active = Arc::clone(&busy);
        let wanted = Arc::new(AtomicBool::new(false));
        let pause_wanted = Arc::clone(&wanted);
        let confirmed = Arc::new(AtomicBool::new(false));
        let pause_confirmed = Arc::clone(&confirmed);
        let acknowledged = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&acknowledged);
        let passes = Arc::new(AtomicUsize::new(0));
        let reached = Arc::clone(&passes);
        let pass_markers = prepared.pass_markers();
        let total_lines = prepared.instruction_count();
        let planned_laser_source = prepared.planned_source();
        // The encoder owns the validated contours, lens maps and progress metadata.
        drop(prepared);
        let epoch = ctx.session_epoch.load(Ordering::Acquire);
        let completed_test = Arc::clone(&ctx.focus_test);
        if let Ok(mut slot) = completed_test.lock() {
            *slot = None;
        }
        let observer = crate::job_diagnostics::current();
        std::thread::Builder::new()
            .name("bsl-marking-job".into())
            .spawn(move || {
                let _scope = crate::job_diagnostics::scope(observer);
                let interrupted = std::cell::Cell::new(false);
                let cancelled = || {
                    if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        interrupted.set(true);
                    }
                    interrupted.get()
                        || estop.load(Ordering::Acquire) != generation
                        || shutdown.load(Ordering::Acquire)
                };
                // Only a completed test that returns to its original counters
                // can supply a relative starting point for choosing a row.
                let axes = || sdk::read_axis_counters(Some(&port), Some(1)).ok()
                    .filter(|read| read.axes.iter().all(|a| a.stopped))
                    .map(|read| read.axes.map(|a| a.position_word));
                let start = focus_test.as_ref().and_then(|_| axes());
                let run = (|| -> Result<JobState, String> {
                    match encoded {
                        BslEncodedWork::Flat(encoded) => {
                            // The normal Start request admitted these frozen single-focus lists.
                            // The live controller, cover and selector are compared before dispatch.
                            // The job goes directly over USB.
                            let state = match sdk::run_native_job_at(
                                &port,
                                encoded,
                                &cover,
                                timeout,
                                &cancelled,
                                &|| pause_wanted.load(Ordering::Acquire),
                                &|on| pause_confirmed.store(on, Ordering::Release),
                                &|| active.store(true, Ordering::Release),
                                &|count| {
                                    counter.fetch_max(count, Ordering::Release);
                                },
                                &|count| reached.store(count, Ordering::Release),
                                &|offset| lift_at.store(offset, Ordering::Release),
                            )? {
                                beambench_galvo::bsl::native::JobRun::Completed => {
                                    JobState::Completed
                                }
                                beambench_galvo::bsl::native::JobRun::Stopped(_) => {
                                    JobState::Cancelled
                                }
                            };
                            Ok(state)
                        }
                        BslEncodedWork::Rotary {
                            strips,
                            steps_per_rotation,
                        } => {
                            let mut turned: i64 = 0;
                            let mut instructions_done: usize = 0;
                            for strip in strips {
                                if cancelled() {
                                    return Ok(JobState::Cancelled);
                                }
                                while pause_wanted.load(Ordering::Acquire) {
                                    pause_confirmed.store(true, Ordering::Release);
                                    if cancelled() {
                                        pause_confirmed.store(false, Ordering::Release);
                                        return Ok(JobState::Cancelled);
                                    }
                                    std::thread::sleep(Duration::from_millis(10));
                                }
                                pause_confirmed.store(false, Ordering::Release);
                                if strip.turn_steps != 0 {
                                    active.store(true, Ordering::Release);
                                    match sdk::turn_rotary_at(
                                        &port,
                                        strip.turn_steps,
                                        steps_per_rotation,
                                        &cancelled,
                                    )? {
                                        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Completed => {
                                            turned = turned.saturating_add(strip.turn_steps);
                                        }
                                        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Cancelled => {
                                            // Do NOT return to origin on Stop.
                                            return Ok(JobState::Cancelled);
                                        }
                                    }
                                }
                                let base = instructions_done;
                                match sdk::run_native_job_at(
                                    &port,
                                    strip.encoded,
                                    &cover,
                                    timeout,
                                    &cancelled,
                                    &|| pause_wanted.load(Ordering::Acquire),
                                    &|on| pause_confirmed.store(on, Ordering::Release),
                                    &|| active.store(true, Ordering::Release),
                                    &|count| {
                                        counter.fetch_max(base + count, Ordering::Release);
                                    },
                                    &|count| reached.store(count, Ordering::Release),
                                    &|_| {},
                                )? {
                                    beambench_galvo::bsl::native::JobRun::Completed => {
                                        instructions_done += strip.instructions;
                                        counter.fetch_max(instructions_done, Ordering::Release);
                                    }
                                    beambench_galvo::bsl::native::JobRun::Stopped(_) => {
                                        // Mid-strip Stop: cancel all remaining strips and do NOT
                                        // return rotary to origin.
                                        return Ok(JobState::Cancelled);
                                    }
                                }
                            }
                            // Clean completion: return rotary to origin (-total_turned).
                            if turned != 0 && !cancelled() {
                                match sdk::turn_rotary_at(
                                    &port,
                                    -turned,
                                    steps_per_rotation,
                                    &cancelled,
                                )? {
                                    beambench_galvo::bsl::rotary::RotaryTurnOutcome::Completed => {}
                                    beambench_galvo::bsl::rotary::RotaryTurnOutcome::Cancelled => {
                                        return Ok(JobState::Cancelled);
                                    }
                                }
                            }
                            Ok(JobState::Completed)
                        }
                        BslEncodedWork::ZStepped { stretches, z_axis } => {
                            let mut instructions_done: usize = 0;
                            let mut passes_done: usize = 0;
                            for stretch in stretches {
                                if cancelled() {
                                    return Ok(JobState::Cancelled);
                                }
                                while pause_wanted.load(Ordering::Acquire) {
                                    pause_confirmed.store(true, Ordering::Release);
                                    if cancelled() {
                                        pause_confirmed.store(false, Ordering::Release);
                                        return Ok(JobState::Cancelled);
                                    }
                                    std::thread::sleep(Duration::from_millis(10));
                                }
                                pause_confirmed.store(false, Ordering::Release);
                                if stretch.delta_down_mm > 1e-9 {
                                    active.store(true, Ordering::Release);
                                    match sdk::step_generic_z_at(
                                        &port,
                                        stretch.delta_down_mm,
                                        &z_axis,
                                        &cancelled,
                                    )? {
                                        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Completed => {}
                                        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Cancelled => {
                                            return Ok(JobState::Cancelled);
                                        }
                                    }
                                }
                                let base_instr = instructions_done;
                                let base_passes = passes_done;
                                let max_pass = std::cell::Cell::new(0usize);
                                match sdk::run_native_job_at(
                                    &port,
                                    stretch.encoded,
                                    &cover,
                                    timeout,
                                    &cancelled,
                                    &|| pause_wanted.load(Ordering::Acquire),
                                    &|on| pause_confirmed.store(on, Ordering::Release),
                                    &|| active.store(true, Ordering::Release),
                                    &|count| {
                                        counter.fetch_max(base_instr + count, Ordering::Release);
                                    },
                                    &|count| {
                                        max_pass.set(max_pass.get().max(count));
                                        reached.store(base_passes + count, Ordering::Release);
                                    },
                                    &|_| {},
                                )? {
                                    beambench_galvo::bsl::native::JobRun::Completed => {
                                        instructions_done += stretch.instructions;
                                        passes_done += max_pass.get();
                                        counter.fetch_max(instructions_done, Ordering::Release);
                                    }
                                    beambench_galvo::bsl::native::JobRun::Stopped(_) => {
                                        return Ok(JobState::Cancelled);
                                    }
                                }
                            }
                            // Generic BSL `03 a0` Z-stepping is downward-only; do not attempt to raise.
                            Ok(JobState::Completed)
                        }
                    }
                })();
                let ended_well = matches!(run, Ok(JobState::Completed | JobState::Cancelled));
                if let Some(per_mm) = lift_pulses_per_mm {
                    // The job is over. A Stop from here on is for the lift.
                    let returned = std::cell::Cell::new(false);
                    let remaining = settle_lift(
                        lift_at.load(Ordering::Acquire),
                        per_mm,
                        ended_well,
                        &|| {
                            estop.load(Ordering::Acquire) != generation
                                || shutdown.load(Ordering::Acquire)
                        },
                        &|| lift_left.load(Ordering::Acquire),
                        &lift_returning,
                        &|pulses, cancelled| {
                            let result = sdk::move_lift_at(&port, pulses, &cover, cancelled);
                            returned.set(result.left.is_ok() && result.moved == Some(pulses));
                            result
                        },
                        &emit,
                    );
                    if let (Some((profile, source, step_mm)), Some(start)) = (focus_test, start)
                        && matches!(run, Ok(JobState::Completed))
                        && remaining == 0 && returned.get() && !cancelled()
                        && axes() == Some(start)
                        && let Ok(mut slot) = completed_test.lock()
                    {
                        *slot = Some(autofocus::height::CompletedTest::new(
                            profile, source, step_mm, start, epoch, generation,
                        ));
                    }
                }
                // Publish the lift outcome before completion can arm another part.
                // Send before clearing pause so a paused job never flashes running.
                // Completion can immediately trigger the output pulse. Give
                // the port back before publishing it to the tick thread.
                drop(release);
                let _ = complete.send(run);
                pause_confirmed.store(false, Ordering::Release);
            })
            .map_err(|error| {
                ServiceError::machine(format!("Starting galvo job worker: {error}"))
            })?;
        self.marking_started = true;
        self.completion_io = completion_io;
        self.previous_inputs = None;
        self.cover_trial = None;
        self.wait = Some(WaitOwner {
            cancel: cancel.clone(),
            released,
            frame_idle: None,
            busy,
            paused: Arc::clone(&confirmed),
            returning_lift,
            leave_lift,
        });
        Ok(BslRuntimeJob {
            result,
            cancel,
            pause: PauseControl {
                allowed: pause_enabled(),
                wanted,
                confirmed,
                ..PauseControl::default()
            },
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

    /// Whether this job can be paused.
    pub fn can_pause(&self) -> bool {
        self.pause.allowed
    }

    /// Ask the worker to pause. The job reads as paused once the controller
    /// shows it, on a later tick. Asking twice is asking once.
    pub fn pause(&mut self) -> Result<JobProgress, String> {
        self.ask_pause(true)
    }

    pub fn resume(&mut self) -> Result<JobProgress, String> {
        self.ask_pause(false)
    }

    fn ask_pause(&mut self, on: bool) -> Result<JobProgress, String> {
        if !self.pause.allowed {
            return Err("Pause is not available for the laser yet.".into());
        }
        if !matches!(self.progress.state, JobState::Running | JobState::Paused) {
            return Err("No galvo job is running.".into());
        }
        self.pause.wanted.store(on, Ordering::Release);
        Ok(self.tick())
    }

    pub fn tick(&mut self) -> JobProgress {
        if matches!(self.progress.state, JobState::Running | JobState::Paused) {
            // The worker says when the controller holds the job and when it
            // runs again. The clock stands still in between.
            if self.pause.confirmed.load(Ordering::Acquire) {
                self.pause.since.get_or_insert_with(Instant::now);
                self.progress.state = JobState::Paused;
            } else {
                if let Some(since) = self.pause.since.take() {
                    self.pause.total += since.elapsed();
                }
                self.progress.state = JobState::Running;
            }
            let paused =
                self.pause.total + self.pause.since.map_or(Duration::ZERO, |at| at.elapsed());
            self.progress.elapsed_secs =
                self.started.elapsed().saturating_sub(paused).as_secs_f64();
            self.progress.estimated_remaining_secs =
                (self.estimated_secs - self.progress.elapsed_secs).max(0.0);
            match self.result.try_recv() {
                Ok(Ok(state)) => self.progress.state = state,
                Err(mpsc::TryRecvError::Empty) => {}
                failure => {
                    self.progress.state = JobState::Failed;
                    self.progress.error_message = Some(match failure {
                        Ok(Err(message)) => message,
                        _ => "Worker exited without confirming completion.".into(),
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
            if !matches!(self.progress.state, JobState::Running | JobState::Paused) {
                self.progress.estimated_remaining_secs = 0.;
            }
        }
        self.progress()
    }

    /// Tick on the connection the job runs on. A job the laser has finished is
    /// no longer marking, so lift, focus and frame can use the laser again
    /// without a Stop first.
    pub(crate) fn tick_on(&mut self, session: &mut BslStatusSession) -> JobProgress {
        let progress = self.tick();
        if progress.state == JobState::Completed {
            session.marking_started = false;
        }
        progress
    }

    pub fn cancel(&mut self, session: &mut BslStatusSession) -> Result<JobProgress, String> {
        let stopped = session.stop_with(false)?;
        let mut progress = self.tick();
        // The worker confirms marking has stopped before it starts returning
        // the lift. Cancel can finish here without publishing a completion
        // that could arm auto-start. The session still owns the lift worker.
        if stopped == Asked::LiftReturning
            && matches!(progress.state, JobState::Running | JobState::Paused)
        {
            self.pause.confirmed.store(false, Ordering::Release);
            self.progress.state = JobState::Cancelled;
            self.progress.estimated_remaining_secs = 0.0;
            progress = self.progress();
        }
        match progress.state {
            JobState::Cancelled | JobState::Completed => Ok(progress),
            _ => Err(progress
                .error_message
                .unwrap_or_else(|| "Galvo job shutdown is unconfirmed.".into())),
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

    /// What `settle_lift` did: where it left the lift, the moves it asked
    /// for and the states it told the app.
    fn settle(
        offset: i32,
        ended_well: bool,
        emergency: bool,
        outcome: impl Fn(i32) -> beambench_galvo::bsl::native::LiftMove,
    ) -> (i32, Vec<i32>, Vec<(String, f64)>, bool) {
        let moves = std::cell::RefCell::new(Vec::new());
        let told = std::cell::RefCell::new(Vec::new());
        let returning = AtomicBool::new(false);
        let left = settle_lift(
            offset,
            6400.0,
            ended_well,
            &|| emergency,
            &|| false,
            &returning,
            &|pulses, _| {
                moves.borrow_mut().push(pulses);
                outcome(pulses)
            },
            &|event, payload| {
                assert_eq!(event, FOCUS_LIFT_EVENT);
                told.borrow_mut().push((
                    payload["state"].as_str().unwrap().to_owned(),
                    payload["below_start_mm"].as_f64().unwrap(),
                ));
            },
        );
        (
            left,
            moves.into_inner(),
            told.into_inner(),
            returning.load(Ordering::Acquire),
        )
    }

    #[test]
    fn the_lift_returns_after_a_job_that_ended_well_and_stays_after_one_that_did_not() {
        use beambench_galvo::bsl::native::LiftMove;
        let all_the_way = |pulses: i32| LiftMove {
            left: Ok(0),
            moved: Some(pulses),
        };
        // Completed or stopped, 0.3 mm down: back up by exactly that.
        let (left, moves, told, returning) = settle(1920, true, false, all_the_way);
        assert_eq!((left, moves), (0, vec![-1920]));
        assert_eq!(told, [("returning".into(), 0.3), ("returned".into(), 0.0)]);
        assert!(returning);
        // A job that failed, or Emergency Stop: nothing moves, and the app is told.
        for (ended_well, emergency) in [(false, false), (true, true)] {
            let (left, moves, told, returning) = settle(1920, ended_well, emergency, all_the_way);
            assert_eq!(left, 1920);
            assert!(moves.is_empty());
            assert_eq!(told, [("left".into(), 0.3)]);
            assert!(!returning);
        }
        // A job that never moved the lift says and does nothing.
        let (left, moves, told, _) = settle(0, true, false, all_the_way);
        assert_eq!((left, moves.len(), told.len()), (0, 0, 0));
        // Closer to the start than the lift can move: as good as back.
        let (left, moves, told, _) = settle(200, true, false, all_the_way);
        assert_eq!((left, moves.len(), told.len()), (200, 0, 0));
        // A return that Stop or a fault ended part way reports where it got to.
        let (left, _, told, _) = settle(6400, true, false, |_| LiftMove {
            left: Err("Focus lift step interrupted.".into()),
            moved: Some(-1600),
        });
        assert_eq!(left, 4800);
        assert_eq!(told[1], ("left".into(), 0.75));
        // A lift that lowers on a falling counter reads the same.
        let moves = std::cell::RefCell::new(Vec::new());
        settle_lift(
            -1920,
            -6400.0,
            true,
            &|| false,
            &|| false,
            &AtomicBool::new(false),
            &|pulses, _| {
                moves.borrow_mut().push(pulses);
                all_the_way(pulses)
            },
            &|_, payload| assert!(payload["below_start_mm"].as_f64().unwrap() >= 0.0),
        );
        assert_eq!(moves.into_inner(), [1920]);
    }

    #[test]
    fn the_countdown_uses_the_lists_and_the_time_limit_the_longer_figure() {
        // Many short jumps: the plan's figure is far too long for mirrors.
        let (shown, limit) = expected_time_and_limit(2.0, 0.7).unwrap();
        assert_eq!(shown, 0.7);
        assert_eq!(limit, Duration::from_secs(14));
        // Fast marks: the plan's figure leaves out the settling delays.
        let (shown, limit) = expected_time_and_limit(1.0, 3.0).unwrap();
        assert_eq!(shown, 3.0);
        assert_eq!(limit, Duration::from_secs(16));
        assert!(expected_time_and_limit(f64::NAN, f64::NAN).is_err());
    }

    #[test]
    fn acknowledged_lines_cannot_complete_a_bsl_job_without_a_worker_result() {
        for disconnected_worker in [false, true] {
            let (worker, result) = mpsc::channel();
            let (cancel, _requests) = mpsc::channel();
            let mut job = BslRuntimeJob {
                result,
                cancel,
                pause: PauseControl::default(),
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
                "Worker exited without confirming completion."
            } else {
                let error = "Laser disconnected during list execution. Stop unconfirmed.";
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
            pause: PauseControl::default(),
            acknowledged: Arc::new(AtomicUsize::new(0)),
            pass_markers: (1..=3)
                .map(|pass| {
                    (
                        DepthPassProgress {
                            round: None,
                            pass,
                            total: 3,
                        },
                        pass as usize * 7,
                    )
                })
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
        let reached = Some(DepthPassProgress {
            round: None,
            pass: 2,
            total: 3,
        });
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
            pause: PauseControl::default(),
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

    /// A running job whose worker is this test.
    fn running(
        allowed: bool,
    ) -> (
        BslRuntimeJob,
        mpsc::Sender<Result<JobState, String>>,
        mpsc::Receiver<()>,
    ) {
        let (worker, result) = mpsc::channel();
        let (cancel, requests) = mpsc::channel();
        let job = BslRuntimeJob {
            result,
            cancel,
            pause: PauseControl {
                allowed,
                ..PauseControl::default()
            },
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
        (job, worker, requests)
    }

    #[test]
    fn cancel_finishes_while_the_worker_is_returning_the_lift() {
        let idle = BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(ListState::Idle),
        };
        let mut session = BslStatusSession::from_board("test".into(), idle).unwrap();
        let (mut job, _worker, request) = running(true);
        job.pause.confirmed.store(true, Ordering::Release);
        let (_release, released) = mpsc::channel();
        let returning = Arc::new(AtomicBool::new(false));
        session.marking_started = true;
        session.wait = Some(WaitOwner {
            cancel: job.cancel.clone(),
            released,
            frame_idle: None,
            busy: Arc::default(),
            paused: Arc::default(),
            returning_lift: Arc::clone(&returning),
            leave_lift: Arc::default(),
        });
        let worker = std::thread::spawn(move || {
            request.recv().unwrap();
            returning.store(true, Ordering::Release);
        });
        assert_eq!(job.cancel(&mut session).unwrap().state, JobState::Cancelled);
        worker.join().unwrap();
        assert!(!session.marking_started);
        assert!(session.wait.is_some());
        assert!(!job.pause.confirmed.load(Ordering::Acquire));
    }

    #[test]
    fn a_job_reads_as_paused_only_once_the_controller_holds_it() {
        let (mut job, _worker, _requests) = running(true);
        // Asked, and asked again by a second click: not paused yet.
        assert_eq!(job.pause().unwrap().state, JobState::Running);
        assert_eq!(job.pause().unwrap().state, JobState::Running);
        assert!(job.pause.wanted.load(Ordering::Acquire));
        job.pause.confirmed.store(true, Ordering::Release);
        assert_eq!(job.tick().state, JobState::Paused);
        // Resume is the same: asked now, running once the worker says so.
        assert_eq!(job.resume().unwrap().state, JobState::Paused);
        assert!(!job.pause.wanted.load(Ordering::Acquire));
        job.pause.confirmed.store(false, Ordering::Release);
        assert_eq!(job.tick().state, JobState::Running);
    }

    #[test]
    fn the_clock_and_the_countdown_stand_still_during_a_pause() {
        let (mut job, _worker, _requests) = running(true);
        job.pause.confirmed.store(true, Ordering::Release);
        job.tick();
        // Paused 40 s ago, 10 s into the job, after an earlier pause of 5 s.
        job.pause.since = Some(Instant::now() - Duration::from_secs(40));
        job.pause.total = Duration::from_secs(5);
        job.started = Instant::now() - Duration::from_secs(55);
        let paused = job.tick();
        assert_eq!(paused.state, JobState::Paused);
        assert!((9.9..=10.1).contains(&paused.elapsed_secs), "{paused:?}");
        assert!((89.9..=90.1).contains(&paused.estimated_remaining_secs));
        // A second click on Pause does not restart the pause.
        job.pause().unwrap();
        assert!(job.pause.since.unwrap().elapsed() >= Duration::from_secs(40));
        job.pause.confirmed.store(false, Ordering::Release);
        let resumed = job.tick();
        assert_eq!(resumed.state, JobState::Running);
        assert!((9.9..=10.1).contains(&resumed.elapsed_secs), "{resumed:?}");
        assert!(job.pause.total >= Duration::from_secs(45));
    }

    #[test]
    fn a_paused_job_that_ends_is_no_longer_paused() {
        for (outcome, state) in [
            (
                Err("Cover input IN8 is at its blocking level.".to_owned()),
                JobState::Failed,
            ),
            (Ok(JobState::Cancelled), JobState::Cancelled),
        ] {
            let (mut job, worker, _requests) = running(true);
            job.pause.confirmed.store(true, Ordering::Release);
            assert_eq!(job.tick().state, JobState::Paused);
            worker.send(outcome).unwrap();
            let ended = job.tick();
            assert_eq!(ended.state, state);
            assert_eq!(ended.estimated_remaining_secs, 0.0);
            assert!(job.pause().is_err(), "a job that ended cannot be paused");
        }
        // A worker that is gone without a result is a failure, paused or not.
        let (mut job, worker, _requests) = running(true);
        job.pause.confirmed.store(true, Ordering::Release);
        job.tick();
        drop(worker);
        assert_eq!(job.tick().state, JobState::Failed);
    }

    #[test]
    fn a_job_that_may_not_be_paused_refuses_in_plain_words() {
        let (mut job, _worker, _requests) = running(false);
        assert!(!job.can_pause());
        assert_eq!(
            job.pause().unwrap_err(),
            "Pause is not available for the laser yet."
        );
        assert!(!job.pause.wanted.load(Ordering::Acquire));
        assert_eq!(job.tick().state, JobState::Running);
    }

    #[test]
    fn a_finished_bsl_job_leaves_the_connection_idle() {
        for outcome in [Ok(JobState::Completed), Err("Laser timed out.".to_owned())] {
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
                pause: PauseControl::default(),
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
