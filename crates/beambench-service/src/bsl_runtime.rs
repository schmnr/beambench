pub(crate) mod autofocus;
pub(crate) mod camera_align;
pub(crate) mod cover;
mod job;
pub use job::BslRuntimeJob;
pub(crate) use job::{BslEncodedWork, PreparedBslJob, PreparedBslRotaryStrip, PreparedBslZStretch};

use beambench_common::machine::{ControllerProductTier, MachineRunState, SessionState};
use beambench_core::galvo::GalvoSourceKind;
use beambench_galvo::bsl::sdk::{self, BoardStatus, ListState};
use beambench_galvo::bsl::work_light::{self, BslWorkLight};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use crate::{
    context::ServiceContext,
    error::{ServiceError, ServiceResult},
    runtime::MachineSessionHandle,
};

/// The worker holds the SDK until its completion sender is dropped. Stop and
/// disconnect can signal it without taking a second SDK handle.
struct WaitOwner {
    cancel: mpsc::Sender<()>,
    released: mpsc::Receiver<()>,
    frame_idle: Option<mpsc::Receiver<BoardStatus>>,
    busy: Arc<AtomicBool>,
    /// Set while the controller holds a job that Pause asked it to hold.
    paused: Arc<AtomicBool>,
    /// Set once a job is over and its worker is bringing the focus lift back
    /// to where it stood when the job started.
    returning_lift: Arc<AtomicBool>,
    /// Stop asks the worker to leave the lift where it is.
    leave_lift: Arc<AtomicBool>,
}

/// Whether a galvo job can be paused. The controller's pause has only been
/// recorded on a list that waits, so it stays off until it has been seen
/// holding a list that marks. `BEAMBENCH_BSL_PAUSE=1` switches it on for that
/// test.
pub(crate) fn pause_enabled() -> bool {
    std::env::var_os("BEAMBENCH_BSL_PAUSE").is_some_and(|value| value == "1")
}

/// Whether a job can switch this laser's sources on. A UV or CO₂ laser that
/// an earlier setup saved as a fiber would be sent the commands of a source
/// it does not have.
pub(crate) fn marking_profile_supported(profile: &beambench_core::MachineProfile) -> bool {
    profile.galvo.as_ref().is_some_and(|galvo| {
        !galvo.sources.is_empty()
            && !(galvo
                .sources
                .iter()
                .any(|source| source.kind == GalvoSourceKind::Fiber)
                && profile
                    .preset_id
                    .as_deref()
                    .is_some_and(crate::ops::profiles::bsl_pulse_preset))
    })
}

/// The E3 shares the control endpoints but its buffer units, laser timing
/// and lift behavior are not verified for live jobs.
pub(crate) fn e3_layout_only(profile: &beambench_core::MachineProfile) -> bool {
    profile
        .preset_id
        .as_deref()
        .is_some_and(|id| id == "xlaserlab_e3" || id.starts_with("xlaserlab_e3_"))
}

pub(crate) fn live_marking_supported(profile: &beambench_core::MachineProfile) -> bool {
    !e3_layout_only(profile) && marking_profile_supported(profile)
}

pub(crate) const E3_LAYOUT_ONLY: &str =
    "XLaserlab E3 presets are for layout and simulation only. Live USB control is unavailable.";

pub(crate) const NEEDS_OWN_SETTINGS: &str =
    "Jobs need this laser's own settings. Run Set up galvo laser.";

#[derive(serde::Serialize)]
pub struct InputReading {
    pub input_mask: u32,
    pub previous_mask: Option<u32>,
}

fn centering_grids(
    profile: &beambench_core::MachineProfile,
) -> ServiceResult<crate::ops::bsl_calibration::SourceGrids> {
    if let Some(standard) = crate::ops::bsl_calibration::standard_grids(profile) {
        return standard;
    }
    let area = profile
        .galvo
        .as_ref()
        .and_then(|g| g.g3_area_profile.as_deref())
        .ok_or_else(|| ServiceError::invalid_state("The laser needs its lens settings."))?;
    crate::ops::bsl_calibration::read_source_grids(std::path::Path::new(area))
}

fn check_frame_start(ctx: &ServiceContext, generation: u64) -> ServiceResult<()> {
    if ctx.shutting_down.load(Ordering::Acquire)
        || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    {
        return Err(crate::ops::machine::frame_not_running());
    }
    // A mark may have completed since the frame was prepared.
    if ctx
        .galvo_io
        .lock()
        .map_err(|_| ServiceError::busy("Galvo IO unavailable."))?
        .pending_done_pulse
        .is_some()
    {
        return Err(ServiceError::busy(
            "Wait for the completion output to return inactive.",
        ));
    }
    Ok(())
}

pub(crate) fn preview_frame(
    ctx: &ServiceContext,
    generation: u64,
    list: &beambench_galvo::bsl::mirror::MirrorList,
    grid: &beambench_galvo::bsl::calibration::GridCorrection,
    test: Option<&crate::ops::quality_test::QualityTestLaunch>,
    live: Option<Arc<crate::ops::planning::LiveFrame>>,
) -> ServiceResult<()> {
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (confirmed, frame_idle) = mpsc::channel();
    let port = {
        let mut session = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The laser is busy."))?;
        check_frame_start(ctx, generation)?;
        let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect the laser before framing.",
            ));
        };
        board.require_framing()?;
        board.reap_wait();
        if board.state().0 != SessionState::Ready || board.marking_started || board.wait.is_some() {
            return Err(ServiceError::invalid_state(
                "The laser must be idle to frame artwork.",
            ));
        }
        if let Some(test) = test {
            test.check(ctx)?;
        }
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: Some(frame_idle),
            busy: Arc::new(AtomicBool::new(true)),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        board.cover_trial = None;
        board.previous_inputs = None;
        board.live_frame.clone_from(&live);
        ctx.emit_event(
            "job.frame.started",
            serde_json::json!({"frame_id":live.as_ref().map(|frame|frame.id)}),
        );
        board.port_path.clone()
    };
    let stopped = std::cell::Cell::new(false);
    let cancelled = || {
        if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            stopped.set(true);
        }
        stopped.get()
            || ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    };
    let result = match &live {
        Some(live) => sdk::preview_live_outline_at(&port, list, grid, &cancelled, &live.outline),
        None => sdk::preview_outline_at(&port, list, grid, &cancelled),
    }
    .map(|idle| {
        let _ = confirmed.send(idle);
    });
    drop(release);
    result.map_err(ServiceError::machine)
}

/// Start a non-blocking BSL red-dot alignment preview loop that stays alive on
/// a background worker thread so subsequent nudge calls can swap `live.outline`
/// in real time and Stop / Emergency Stop cancels it cleanly.
pub(crate) fn start_live_red_dot_frame(
    ctx: &ServiceContext,
    generation: u64,
    list: beambench_galvo::bsl::mirror::MirrorList,
    live: Arc<crate::ops::planning::LiveFrame>,
) -> ServiceResult<()> {
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (confirmed, frame_idle) = mpsc::channel();
    let port = {
        let mut session = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The laser is busy."))?;
        check_frame_start(ctx, generation)?;
        let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect the laser before framing.",
            ));
        };
        board.require_framing()?;
        board.reap_wait();
        if board.state().0 != SessionState::Ready || board.marking_started || board.wait.is_some() {
            return Err(ServiceError::invalid_state(
                "The laser must be idle to frame artwork.",
            ));
        }
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: Some(frame_idle),
            busy: Arc::new(AtomicBool::new(true)),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        board.cover_trial = None;
        board.previous_inputs = None;
        board.live_frame = Some(Arc::clone(&live));
        ctx.emit_event("job.frame.started", serde_json::json!({"frame_id":live.id}));
        board.port_path.clone()
    };
    let shutdown = Arc::clone(&ctx.shutting_down);
    let estop = Arc::clone(&ctx.emergency_stop_generation);
    std::thread::Builder::new()
        .name("bsl-red-dot-frame".into())
        .spawn(move || {
            let stopped = std::cell::Cell::new(false);
            let cancelled = || {
                if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    stopped.set(true);
                }
                stopped.get()
                    || shutdown.load(Ordering::Acquire)
                    || estop.load(Ordering::Acquire) != generation
            };
            match live.framing_grid() {
                Ok(grid) => match sdk::preview_live_outline_at(
                    &port,
                    &list,
                    grid,
                    &cancelled,
                    &live.outline,
                ) {
                    Ok(idle) => {
                        let _ = confirmed.send(idle);
                    }
                    Err(error) => tracing::warn!(%error, "BSL red-dot preview failed"),
                },
                Err(error) => tracing::warn!(%error, "BSL preview grid unavailable"),
            }
            drop(release);
        })
        .map_err(|e| ServiceError::internal(format!("Failed to start BSL red-dot preview: {e}")))?;
    Ok(())
}

/// Serialize a connected diagnostic read with this session's background poll.
pub fn read_board_status(ctx: &ServiceContext) -> ServiceResult<BoardStatus> {
    let handle = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
    if let Some(MachineSessionHandle::Bsl(session)) = handle.as_ref() {
        return sdk::poll_status_at(&session.port_path)
            .map_err(ServiceError::machine)?
            .ok_or_else(|| ServiceError::machine("Another BSL operation is in progress."));
    }
    drop(handle);
    sdk::read_status().map_err(ServiceError::machine)
}

pub fn read_axes(ctx: &ServiceContext) -> ServiceResult<sdk::AxisReadback> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    let z_axis = profile
        .galvo
        .as_ref()
        .filter(|_| profile.firmware_type.eq_ignore_ascii_case("bsl"))
        .and_then(|g| g.g3_z_axis_index);
    let mut handle = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser to read its extension axes.",
        ));
    };
    session.reap_wait();
    if session.wait.is_none() && session.state().0 != SessionState::Ready {
        // A run that just ended leaves the board state unread until the next poll.
        session.poll().map_err(ServiceError::machine)?;
    }
    if session.state().0 != SessionState::Ready {
        return Err(ServiceError::invalid_state(
            "The laser must be ready and idle to read its extension axes.",
        ));
    }
    let report =
        sdk::read_axis_counters(Some(&session.port_path), z_axis).map_err(ServiceError::machine)?;
    drop(handle);
    trace_lift_counter(&report, None);
    Ok(report)
}

// Manual jogs and readbacks are separate from autofocus. Keep the raw
// counter so camera and USB observations can be matched across jobs.
fn trace_lift_counter(report: &sdk::AxisReadback, jog: Option<i32>) {
    if std::env::var_os("BEAMBENCH_FOCUS_TRACE").is_some() {
        eprintln!(
            "G3 lift {:?} axis={:?} counters={:?} jog_pulses={:?}",
            std::time::SystemTime::now(),
            report.configured_z_axis,
            report.axes.each_ref().map(|a| a.position_word),
            jog
        );
    }
}

fn manual_lift_pulses(half_mm_up: i32, up: bool, distance_mm: f64) -> ServiceResult<i32> {
    if !matches!(distance_mm, 0.1 | 0.5 | 1.0 | 2.0 | 5.0 | 10.0)
        || !(200..=6400).contains(&half_mm_up.unsigned_abs())
    {
        return Err(ServiceError::invalid_input(
            "Invalid lift step or calibration.",
        ));
    }
    let pulses = (2.0 * distance_mm * f64::from(half_mm_up)).round() as i32;
    if pulses.unsigned_abs() < beambench_galvo::bsl::native::SMALLEST_LIFT_MOVE {
        return Err(ServiceError::invalid_input(
            "The selected lift step is too small for this machine.",
        ));
    }
    Ok(if up { pulses } else { -pulses })
}

pub fn step_lift(
    ctx: &ServiceContext,
    up: bool,
    distance_mm: f64,
    generation: u64,
    epoch: u64,
) -> ServiceResult<sdk::AxisReadback> {
    let job = ctx
        .job
        .try_lock()
        .map_err(|_| ServiceError::busy("The laser is busy."))?;
    if job.is_some()
        || ctx.session_epoch.load(Ordering::Acquire) != epoch
        || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    {
        return Err(ServiceError::invalid_state(
            "The laser is busy or its connection changed.",
        ));
    }
    let mut handle = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser to move its lift.",
        ));
    };
    session.require_supported_profile()?;
    session.reap_wait();
    if session.wait.is_none() && session.state().0 != SessionState::Ready {
        session.poll().map_err(ServiceError::machine)?;
    }
    if session.state().0 != SessionState::Ready || session.marking_started || session.wait.is_some()
    {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to move its lift.",
        ));
    }
    let profile = crate::ops::machine::active_profile(ctx)?;
    let (index, up_step) = profile
        .galvo
        .as_ref()
        .filter(|_| {
            !profile.relative_lift_blocked()
                && profile.firmware_type.eq_ignore_ascii_case("bsl")
                && !profile.rotary_enabled
        })
        .and_then(|settings| {
            settings
                .g3_z_axis_index
                .zip(settings.g3_lift_half_mm_pulses)
        })
        .filter(|(_, p)| (1..=6400).contains(&p.unsigned_abs()))
        .ok_or_else(|| {
            ServiceError::invalid_state("The active galvo profile needs a calibrated focus lift.")
        })?;
    let pulses = manual_lift_pulses(up_step, up, distance_mm)?;
    let guard = session.focus_preflight(&profile)?;
    let port = session.port_path.clone();
    // Do not hold the session mutex while the motor runs. Stop and
    // disconnect need to reach the worker even during a long jog.
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (confirmed, idle) = mpsc::channel();
    session.board = None;
    session.cover_trial = None;
    session.previous_inputs = None;
    session.wait = Some(WaitOwner {
        cancel,
        released,
        frame_idle: Some(idle),
        busy: Arc::new(AtomicBool::new(true)),
        paused: Arc::default(),
        returning_lift: Arc::default(),
        leave_lift: Arc::default(),
    });
    drop(handle);
    drop(job);
    let cancelled = || {
        ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
            || !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty))
    };
    let result = sdk::jog_lift_at(&port, index, pulses, &guard, &cancelled);
    if let Ok(report) = &result {
        trace_lift_counter(report, Some(pulses));
    }
    // Make the confirmed idle status available to the next click even
    // inside the status poll throttle window.
    if let Ok(report) = &result {
        let _ = confirmed.send(report.board_after_read.clone());
    }
    drop(release);
    result.map_err(ServiceError::machine)
}

/// Turn the BSL rotary axis by `steps` motor steps on the desktop's connection.
/// Releases the session mutex while the motor runs so Stop/Emergency Stop can
/// interrupt immediately.
pub fn turn_rotary(
    ctx: &ServiceContext,
    steps: i64,
    steps_per_rotation: f64,
    generation: u64,
    epoch: u64,
) -> ServiceResult<bool> {
    let job = ctx
        .job
        .try_lock()
        .map_err(|_| ServiceError::busy("The laser is busy."))?;
    if job.is_some()
        || ctx.session_epoch.load(Ordering::Acquire) != epoch
        || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    {
        return Err(ServiceError::invalid_state(
            "The laser is busy or its connection changed.",
        ));
    }
    let mut handle = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser to turn the rotary.",
        ));
    };
    session.require_supported_profile()?;
    session.reap_wait();
    if session.wait.is_none() && session.state().0 != SessionState::Ready {
        session.poll().map_err(ServiceError::machine)?;
    }
    if session.state().0 != SessionState::Ready || session.marking_started || session.wait.is_some()
    {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to turn the rotary.",
        ));
    }
    let port = session.port_path.clone();
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    session.board = None;
    session.cover_trial = None;
    session.previous_inputs = None;
    session.wait = Some(WaitOwner {
        cancel,
        released,
        frame_idle: None,
        busy: Arc::new(AtomicBool::new(true)),
        paused: Arc::default(),
        returning_lift: Arc::default(),
        leave_lift: Arc::default(),
    });
    drop(handle);
    drop(job);
    let stopped = std::cell::Cell::new(false);
    let cancelled = || {
        if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            stopped.set(true);
        }
        stopped.get()
            || ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
    };
    let result = sdk::turn_rotary_at(&port, steps, steps_per_rotation, &cancelled);
    drop(release);
    match result.map_err(ServiceError::machine)? {
        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Completed => Ok(true),
        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Cancelled => Ok(false),
    }
}

/// Step a non-G3 BSL galvo head downward by `down_mm` millimetres via the
/// documented `03 a0` downward-only primitive (strictly capped at 20.0 mm).
pub fn step_generic_z(
    ctx: &ServiceContext,
    down_mm: f64,
    config: &beambench_core::galvo::GalvoZAxisConfig,
    generation: u64,
    epoch: u64,
) -> ServiceResult<bool> {
    let job = ctx
        .job
        .try_lock()
        .map_err(|_| ServiceError::busy("The laser is busy."))?;
    if job.is_some()
        || ctx.session_epoch.load(Ordering::Acquire) != epoch
        || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    {
        return Err(ServiceError::invalid_state(
            "The laser is busy or its connection changed.",
        ));
    }
    let mut handle = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser to move its Z axis.",
        ));
    };
    session.require_supported_profile()?;
    session.reap_wait();
    if session.wait.is_none() && session.state().0 != SessionState::Ready {
        session.poll().map_err(ServiceError::machine)?;
    }
    if session.state().0 != SessionState::Ready || session.marking_started || session.wait.is_some()
    {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to move its Z axis.",
        ));
    }
    let port = session.port_path.clone();
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    session.board = None;
    session.cover_trial = None;
    session.previous_inputs = None;
    session.wait = Some(WaitOwner {
        cancel,
        released,
        frame_idle: None,
        busy: Arc::new(AtomicBool::new(true)),
        paused: Arc::default(),
        returning_lift: Arc::default(),
        leave_lift: Arc::default(),
    });
    drop(handle);
    drop(job);
    let stopped = std::cell::Cell::new(false);
    let cancelled = || {
        if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            stopped.set(true);
        }
        stopped.get()
            || ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
            || ctx.session_epoch.load(Ordering::Acquire) != epoch
    };
    let result = sdk::step_generic_z_at(&port, down_mm, config, &cancelled);
    drop(release);
    match result.map_err(ServiceError::machine)? {
        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Completed => Ok(true),
        beambench_galvo::bsl::rotary::RotaryTurnOutcome::Cancelled => Ok(false),
    }
}

const WORK_LIGHT_WAIT: Duration = Duration::from_secs(2);

/// Switch the laser's camera work light on the desktop's connection, which must
/// be idle. Waits out a brief exchange, such as the settings question a laser
/// that is still starting up gets every few seconds.
pub fn set_work_light(ctx: &ServiceContext, level: BslWorkLight) -> ServiceResult<()> {
    let deadline = Instant::now() + WORK_LIGHT_WAIT;
    let stops = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let epoch = ctx.session_epoch.load(Ordering::Acquire);
    let mut handle = loop {
        match ctx.session.try_lock() {
            Ok(handle)
                if ctx.emergency_stop_generation.load(Ordering::Acquire) == stops
                    && ctx.session_epoch.load(Ordering::Acquire) == epoch =>
            {
                break handle;
            }
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            // Still busy, or stopped or reconnected while waiting.
            _ => {
                return Err(ServiceError::busy(
                    "The laser is busy. Wait for the current operation to finish.",
                ));
            }
        }
    };
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser to switch its work light.",
        ));
    };
    session.require_supported_profile()?;
    session.reap_wait();
    if session.state().0 != SessionState::Ready || session.marking_started || session.wait.is_some()
    {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to switch its work light.",
        ));
    }
    work_light::set_bsl_work_light_at(&session.port_path, level).map_err(ServiceError::machine)?;
    session.work_light = Some(level);
    Ok(())
}

/// Read the selected board, or default to the idle connection or only board.
pub fn read_board_files(
    ctx: &ServiceContext,
    selected: Option<&str>,
) -> ServiceResult<Vec<beambench_galvo::bsl::board_files::BoardFile>> {
    read_board_files_with(ctx, selected, |port| {
        beambench_galvo::bsl::native::read_board_files(port).map_err(ServiceError::machine)
    })
}

fn read_board_files_with(
    ctx: &ServiceContext,
    selected: Option<&str>,
    read: impl FnOnce(Option<&str>) -> ServiceResult<Vec<beambench_galvo::bsl::board_files::BoardFile>>,
) -> ServiceResult<Vec<beambench_galvo::bsl::board_files::BoardFile>> {
    let mut handle = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy("The laser is busy. Wait for the current operation to finish.")
    })?;
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        // The connection is not to a galvo board, so the read does not touch
        // it. Let it go: another laser's job and its Stop must not wait for a
        // read that can take a minute.
        drop(handle);
        return read(selected);
    };
    if selected.is_some_and(|port| port != session.port_path) {
        // A read on a separate USB interface must never delay Stop on this one.
        drop(handle);
        return read(selected);
    }
    session.reap_wait();
    if session.state().0 != SessionState::Ready || session.marking_started || session.wait.is_some()
    {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to read its settings.",
        ));
    }
    let port = session.port_path.clone();
    // The connection stays locked for the read, so nothing else starts.
    read(selected.or(Some(&port)))
}

pub fn read_inputs(ctx: &ServiceContext) -> ServiceResult<InputReading> {
    let mut handle = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
    let Some(MachineSessionHandle::Bsl(session)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser to read its inputs.",
        ));
    };
    session
        .read_inputs_with(sdk::read_idle_ports_at)
        .map_err(ServiceError::machine)
}

pub fn check_stop(ctx: &ServiceContext, generation: u64) -> ServiceResult<sdk::WaitOutcome> {
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let busy = Arc::new(AtomicBool::new(false));
    let port = {
        let mut session = ctx
            .session
            .lock()
            .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
        let Some(MachineSessionHandle::Bsl(session)) = session.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect to the laser before testing Stop.",
            ));
        };
        if ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
        {
            return Err(ServiceError::invalid_state(
                "Stop check cancelled before staging.",
            ));
        }
        session.reap_wait();
        if session.state().0 != SessionState::Ready || session.wait.is_some() {
            return Err(ServiceError::invalid_state(
                "The laser must be ready and idle to test Stop.",
            ));
        }
        session.previous_inputs = None;
        session.cover_trial = None;
        session.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: None,
            busy: Arc::clone(&busy),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        session.port_path.clone()
    };
    let result = sdk::check_stop_at(
        &port,
        || {
            !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty))
                || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
                || ctx.shutting_down.load(Ordering::Acquire)
        },
        || busy.store(true, Ordering::Release),
    );
    drop(release);
    result.map_err(ServiceError::machine)
}

/// Polls and jobs share one SDK session until disconnect.
pub struct BslStatusSession {
    waiting_for_idle_since: Option<Instant>,
    pub(crate) port_path: String,
    board: Option<BoardStatus>,
    marking_started: bool,
    /// Pin assignment captured with the running job, never a later profile.
    pub(crate) completion_io: beambench_core::galvo::GalvoIoConfig,
    wait: Option<WaitOwner>,
    previous_inputs: Option<u32>,
    cover_trial: Option<cover::Comparison>,
    last_read: Instant,
    connection: Option<sdk::BoardConnection>,
    // The board cannot report brightness. Only remember acknowledged
    // requests on this connection, including the saved setting on connect.
    work_light: Option<BslWorkLight>,
    focus_read: Option<autofocus::SessionFocus>,
    focus_revision: u64,
    /// Since when the laser has ignored requests for its settings files.
    files_silent_since: Option<Instant>,
    /// A job needs the profile's lens maps. Set when the connection is opened
    /// for a profile that has them.
    pub(crate) lens_maps: bool,
    pub(crate) marking_sources_supported: bool,
    pub(crate) e3_layout_only: bool,
    pub(crate) uv_source: bool,
    /// The profile says this laser is not a Gweike G3. Set when the
    /// connection is opened.
    pub(crate) other_machine: bool,
    /// The frame started from the laser panel, while its outline can still
    /// be replaced. A frame that has stopped refuses a replacement itself.
    pub(crate) live_frame: Option<Arc<crate::ops::planning::LiveFrame>>,
}

/// What became of the worker that was asked to stop.
#[derive(Debug, PartialEq)]
enum Asked {
    /// It let go of the controller.
    Released,
    /// Its job is over and it is bringing the focus lift back up.
    LiftReturning,
}

pub(crate) fn active_outline(ctx: &ServiceContext, id: uuid::Uuid) -> bool {
    ctx.session.lock().is_ok_and(|guard|matches!(guard.as_ref(),Some(MachineSessionHandle::Bsl(board)) if board.live_frame.as_ref().is_some_and(|f|f.id==id)))
}

pub(crate) fn stop_outline(ctx: &ServiceContext, id: uuid::Uuid) {
    if let Ok(guard) = ctx.session.lock()
        && let Some(MachineSessionHandle::Bsl(board)) = guard.as_ref()
        && board
            .live_frame
            .as_ref()
            .is_some_and(|frame| frame.id == id)
        && let Some(wait) = board.wait.as_ref()
    {
        let _ = wait.cancel.send(());
    }
}
impl WaitOwner {
    /// Ask the worker to stop and wait for it. With `everything`, a focus
    /// lift on its way back is stopped as well and nothing short of the
    /// worker letting go counts. Otherwise a Stop is for the job, and a
    /// second one for the lift.
    fn ask_to_stop(&self, everything: bool, patience: Duration) -> Result<Asked, String> {
        let was_returning = self.returning_lift.load(Ordering::Acquire);
        if everything || was_returning {
            self.leave_lift.store(true, Ordering::Release);
        }
        let _ = self.cancel.send(());
        let asked = Instant::now();
        while matches!(
            self.released.recv_timeout(Duration::from_millis(10)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            if !everything && !was_returning && self.returning_lift.load(Ordering::Acquire) {
                return Ok(Asked::LiftReturning);
            }
            if asked.elapsed() >= patience {
                return Err(
                    "The running check has not released the controller. Stop unconfirmed.".into(),
                );
            }
        }
        Ok(Asked::Released)
    }
}

impl BslStatusSession {
    /// The project runs a Gweike G3. Another laser takes the same commands
    /// from the same board, which makes it Beta. One whose sources Beam Bench
    /// does not know can only be read and stopped.
    pub(crate) const fn product_tier(&self) -> ControllerProductTier {
        if !self.other_machine {
            ControllerProductTier::Supported
        } else if self.marking_sources_supported {
            ControllerProductTier::Beta
        } else {
            ControllerProductTier::Experimental
        }
    }

    pub(crate) fn connect(port_path: String) -> Result<Self, String> {
        let (connection, board) = sdk::BoardConnection::open(&port_path)?;
        let mut session = Self::from_board(port_path, board)?;
        session.connection = Some(connection);
        Ok(session)
    }

    #[cfg(test)]
    pub(crate) fn idle_for_test() -> Self {
        Self::from_board(
            "test".into(),
            BoardStatus {
                connected: true,
                cache_ready: true,
                free_4k_blocks: 255,
                list_state: Some(ListState::Idle),
            },
        )
        .unwrap()
    }

    pub(crate) fn require_framing(&self) -> ServiceResult<()> {
        self.require_supported_profile()?;
        if self.uv_source {
            return Err(ServiceError::invalid_state(
                crate::ops::galvo_io::UV_FRAME_DISABLED,
            ));
        }
        Ok(())
    }

    pub(crate) fn require_supported_profile(&self) -> ServiceResult<()> {
        if self.e3_layout_only {
            return Err(ServiceError::invalid_state(E3_LAYOUT_ONLY));
        }
        if !self.marking_sources_supported {
            return Err(ServiceError::invalid_state(NEEDS_OWN_SETTINGS));
        }
        Ok(())
    }

    /// A job needs both lens maps and support for this machine's sources.
    pub(crate) fn can_run_job(&self) -> bool {
        self.lens_maps && self.marking_sources_supported
    }

    pub(crate) fn disconnect(&mut self) -> Result<(), String> {
        self.reap_wait();
        if self.wait.is_some() || self.marking_started {
            // A closed connection cannot bring a focus lift back up.
            self.stop_now()?;
        }
        if let Some(mut connection) = self.connection.take() {
            connection.close()?;
        }
        Ok(())
    }

    fn from_board(port_path: String, board: BoardStatus) -> Result<Self, String> {
        if !board.connected || board.list_state.is_none() {
            return Err("The selected controller did not report a connected list manager.".into());
        }
        let idle = board.cache_ready && board.list_state == Some(ListState::Idle);
        tracing::info!(cache_ready=board.cache_ready, list=?board.list_state, free_blocks=board.free_4k_blocks, "BSL initial board status");
        Ok(Self {
            waiting_for_idle_since: (!idle).then(Instant::now),
            port_path,
            board: Some(board),
            marking_started: false,
            completion_io: Default::default(),
            wait: None,
            previous_inputs: None,
            cover_trial: None,
            last_read: Instant::now(),
            connection: None,
            work_light: None,
            focus_read: None,
            focus_revision: 0,
            files_silent_since: None,
            lens_maps: false,
            uv_source: false,
            marking_sources_supported: false,
            e3_layout_only: false,
            other_machine: false,
            live_frame: None,
        })
    }

    pub(crate) fn has_active_operation(&mut self) -> bool {
        self.reap_wait();
        self.wait.is_some() || self.marking_started
    }

    pub(crate) fn reap_wait(&mut self) {
        if self
            .wait
            .as_ref()
            .is_some_and(|wait| !matches!(wait.released.try_recv(), Err(mpsc::TryRecvError::Empty)))
        {
            self.board = self.wait.take().and_then(|w| w.frame_idle?.try_recv().ok());
            // The frame that operation may have been is over.
            self.live_frame = None;
        }
    }

    fn read_inputs_with(
        &mut self,
        read: impl FnOnce(&str) -> Result<sdk::PortLevels, String>,
    ) -> Result<InputReading, String> {
        let previous_mask = self.previous_inputs.take();
        self.reap_wait();
        if self.state().0 != SessionState::Ready {
            self.cover_trial = None;
            return Err("The laser must be ready and idle to compare its inputs.".into());
        }
        self.board = None;
        let levels = read(&self.port_path).inspect_err(|_| self.cover_trial = None)?;
        self.board = Some(levels.board_after_read);
        self.last_read = Instant::now();
        if previous_mask != Some(levels.input_mask) {
            self.cover_trial = None;
        }
        self.previous_inputs = Some(levels.input_mask);
        Ok(InputReading {
            input_mask: levels.input_mask,
            previous_mask,
        })
    }

    /// Read live inputs for external IO monitoring (foot pedal / stop / pin
    /// detection) while the controller is idle, without disturbing any active
    /// cover-comparison trial state. Returns `Ok(None)` while busy.
    pub(crate) fn poll_io_inputs(&mut self) -> Result<Option<u32>, String> {
        self.reap_wait();
        if self.wait.is_some() || self.marking_started || self.state().0 != SessionState::Ready {
            return Ok(None);
        }
        let levels = sdk::read_idle_ports_at(&self.port_path)?;
        self.board = Some(levels.board_after_read);
        self.last_read = Instant::now();
        Ok(Some(levels.input_mask))
    }

    /// Set or clear a single general-purpose output bit while idle (used for
    /// `done_output_bit` completion pulses).
    pub(crate) fn write_output_bit(&mut self, bit: u8, high: bool) -> Result<bool, String> {
        self.write_output_with(bit, high, sdk::write_idle_output_bit_at)
    }

    fn write_output_with(
        &mut self,
        bit: u8,
        high: bool,
        write_idle: impl FnOnce(&str, u8, bool) -> Result<(), String>,
    ) -> Result<bool, String> {
        if self.has_active_operation() {
            return Ok(false);
        }
        // Reaping a completed mark discards the old status sample. The SDK
        // checks for idle on the actual board immediately before writing.
        write_idle(&self.port_path, bit, high)?;
        Ok(true)
    }

    pub(crate) fn poll(&mut self) -> Result<(), String> {
        self.reap_wait();
        if self.wait.is_some() {
            return Ok(());
        }
        if self.board.is_some() && self.last_read.elapsed() < Duration::from_millis(250) {
            return Ok(());
        }
        self.board = None;
        let board = sdk::poll_status_at(&self.port_path).inspect_err(|_| {
            self.previous_inputs = None;
            self.cover_trial = None;
        })?;
        if !board
            .as_ref()
            .is_some_and(|b| b.connected && b.cache_ready && b.list_state == Some(ListState::Idle))
        {
            self.previous_inputs = None;
            self.cover_trial = None;
        }
        if board
            .as_ref()
            .is_some_and(|board| !board.connected || board.list_state.is_none())
        {
            return Err("The selected controller disconnected.".into());
        }
        if let Some(status) = &board
            && status.cache_ready
            && status.list_state == Some(ListState::Idle)
            && let Some(started) = self.waiting_for_idle_since.take()
        {
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                free_blocks = status.free_4k_blocks,
                "BSL first idle status after connection"
            );
        }
        self.board = board;
        self.last_read = Instant::now();
        Ok(())
    }

    pub(crate) fn state(&self) -> (SessionState, MachineRunState) {
        if let Some(wait) = &self.wait {
            return if wait.paused.load(Ordering::Acquire) {
                (SessionState::Paused, MachineRunState::Hold)
            } else if wait.busy.load(Ordering::Acquire) {
                (SessionState::Running, MachineRunState::Run)
            } else {
                (SessionState::Validating, MachineRunState::Unknown)
            };
        }
        match self
            .board
            .as_ref()
            .and_then(|board| board.list_state.map(|state| (state, board.cache_ready)))
        {
            Some((ListState::Idle, true)) => (SessionState::Ready, MachineRunState::Idle),
            Some((ListState::Running | ListState::Looping, _)) => {
                (SessionState::Running, MachineRunState::Run)
            }
            Some((ListState::Paused, _)) => (SessionState::Paused, MachineRunState::Hold),
            _ => (SessionState::Validating, MachineRunState::Unknown),
        }
    }

    /// Stop everything, a returning focus lift included: Emergency Stop and
    /// disconnect. Returns only once the controller is confirmed idle.
    pub(crate) fn stop_now(&mut self) -> Result<(), String> {
        self.stop_with(true).map(|_| ())
    }

    fn stop_with(&mut self, everything: bool) -> Result<Asked, String> {
        self.previous_inputs = None;
        self.cover_trial = None;
        self.board = None;
        if let Some(wait) = &self.wait {
            if wait.ask_to_stop(everything, Duration::from_secs(2))? == Asked::LiftReturning {
                // The job this Stop was for is over, with the controller
                // idle and the laser off. Its worker keeps the connection
                // while it brings the focus lift back up.
                self.marking_started = false;
                return Ok(Asked::LiftReturning);
            }
            if let Some(idle) = wait.frame_idle.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.wait = None;
                self.live_frame = None;
                self.board = Some(idle);
                self.last_read = Instant::now();
                return Ok(Asked::Released);
            }
            self.wait = None;
            self.live_frame = None;
        }
        self.board = Some(if self.marking_started {
            sdk::stop_marking_at(&self.port_path)?
        } else {
            sdk::stop_at(&self.port_path)?
        });
        self.marking_started = false;
        self.last_read = Instant::now();
        Ok(Asked::Released)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_frame_start_refuses_a_stop_or_shutdown() {
        let ctx = ServiceContext::new();
        let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
        assert!(check_frame_start(&ctx, generation).is_ok());
        ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
        assert!(check_frame_start(&ctx, generation).is_err());
        ctx.shutting_down.store(true, Ordering::Release);
        assert!(check_frame_start(&ctx, generation + 1).is_err());
    }

    #[test]
    fn manual_lift_distance_uses_the_profile_scale_and_direction() {
        for (mm, pulses) in [
            (0.1, 640),
            (0.5, 3200),
            (1., 6400),
            (2., 12800),
            (5., 32000),
            (10., 64000),
        ] {
            assert_eq!(manual_lift_pulses(-3200, true, mm).unwrap(), -pulses);
            assert_eq!(manual_lift_pulses(-3200, false, mm).unwrap(), pulses);
        }
        assert_eq!(manual_lift_pulses(2400, true, 10.).unwrap(), 48000);
        assert!(manual_lift_pulses(1000, true, 0.1).is_err());
        for mm in [0., -1., 0.11, 10.1, f64::INFINITY, f64::NAN] {
            assert!(manual_lift_pulses(3200, true, mm).is_err());
        }
        for scale in [0, 6401, i32::MIN] {
            assert!(manual_lift_pulses(scale, true, 10.).is_err());
        }
    }

    use crate::runtime::MachineSessionHandle;
    use beambench_common::machine::DeviceCapabilities;

    #[test]
    fn reading_a_different_board_never_waits_on_the_marking_session() {
        let ctx = crate::ServiceContext::new();
        let idle = BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(ListState::Idle),
        };
        let mut session = BslStatusSession::from_board("a".into(), idle).unwrap();
        session.marking_started = true;
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Bsl(session));
        read_board_files_with(&ctx, Some("b"), |port| {
            assert_eq!(port, Some("b"));
            assert!(ctx.session.try_lock().is_ok());
            Ok(vec![])
        })
        .unwrap();
        for port in [None, Some("a")] {
            assert!(read_board_files_with(&ctx, port, |_| panic!("active board")).is_err());
        }
    }

    #[test]
    fn reading_a_board_with_no_galvo_connection_leaves_the_connection_free() {
        // Setup reads a laser by itself when it opens. Another laser's job and
        // its Stop must not wait for that read.
        let ctx = crate::ServiceContext::new();
        read_board_files_with(&ctx, Some("usb / 2"), |port| {
            assert_eq!(port, Some("usb / 2"));
            Ok(Vec::new())
        })
        .unwrap();
        let files = read_board_files_with(&ctx, None, |port| {
            assert_eq!(port, None);
            assert!(ctx.session.try_lock().is_ok(), "the connection is held");
            Ok(Vec::new())
        })
        .unwrap();
        assert!(files.is_empty());
    }

    #[test]
    fn a_profile_chosen_while_connected_reaches_the_connection() {
        let ctx = crate::ServiceContext::new();
        let profile = beambench_core::MachineProfile {
            firmware_type: "bsl".to_owned(),
            galvo: Some(beambench_core::galvo::GalvoProfileSettings {
                other_bsl_machine: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let id = profile.id;
        ctx.settings.lock().unwrap().machine_profiles.push(profile);
        *ctx.session.lock().unwrap() =
            Some(MachineSessionHandle::Bsl(BslStatusSession::idle_for_test()));

        crate::ops::profiles::set_active_profile(&ctx, Some(id)).unwrap();

        let handle = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Bsl(session)) = handle.as_ref() else {
            panic!("the connection is still open");
        };
        assert!(session.other_machine);
    }

    #[test]
    fn the_work_light_waits_for_a_brief_exchange_to_finish() {
        let ctx = crate::ServiceContext::new();
        let while_held = |held_for: Duration, stop: bool| {
            let (held, holding) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                let ctx = &ctx;
                scope.spawn(move || {
                    let session = ctx.session.lock().unwrap();
                    held.send(()).unwrap();
                    std::thread::sleep(held_for);
                    if stop {
                        ctx.emergency_stop_generation.fetch_add(1, Ordering::AcqRel);
                    }
                    drop(session);
                });
                holding.recv().unwrap();
                set_work_light(ctx, BslWorkLight::On).unwrap_err().message
            })
        };
        let brief = Duration::from_millis(200);
        let busy = "The laser is busy. Wait for the current operation to finish.";
        // Past the lock, so the answer describes the session and not a collision.
        assert_eq!(
            while_held(brief, false),
            "Connect to the laser to switch its work light."
        );
        // A long operation still answers busy, and Emergency Stop cancels it.
        assert_eq!(while_held(WORK_LIGHT_WAIT * 3 / 2, false), busy);
        assert_eq!(while_held(brief, true), busy);
    }

    #[test]
    fn changing_presets_refreshes_live_controls_on_an_open_board() {
        use beambench_core::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind::*};
        let ctx = crate::ServiceContext::new();
        *ctx.session.lock().unwrap() =
            Some(MachineSessionHandle::Bsl(BslStatusSession::idle_for_test()));
        for (kinds, preset, allowed) in [
            (vec![Fiber], None, true),
            (vec![Uv], None, true),
            (vec![Diode, Uv], None, true),
            (vec![Uv], Some("sculpfun_v5_70mm"), true),
            (vec![Uv], Some("xlaserlab_e3_10w_70mm"), false),
            (vec![Uv], Some("xlaserlab_e3"), false),
            (vec![Diode], None, true),
            (vec![Co2], None, true),
            (vec![Fiber, Diode], None, true),
            (vec![Co2], Some("commarker_cox"), true),
            // An earlier setup saved this CO₂ laser as a fiber.
            (vec![Fiber], Some("commarker_cox"), false),
            (vec![], None, false),
        ] {
            let profile = beambench_core::MachineProfile {
                firmware_type: "bsl".into(),
                preset_id: preset.map(str::to_owned),
                galvo: Some(GalvoProfileSettings {
                    sources: kinds
                        .iter()
                        .map(|&kind| GalvoSource {
                            kind,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let id = profile.id;
            ctx.settings.lock().unwrap().machine_profiles.push(profile);
            crate::ops::profiles::set_active_profile(&ctx, Some(id)).unwrap();
            let mut lock = ctx.session.lock().unwrap();
            let handle = lock.as_mut().unwrap();
            let MachineSessionHandle::Bsl(session) = handle else {
                panic!("connection changed")
            };
            assert_eq!(
                session.require_framing().is_ok(),
                allowed && !kinds.contains(&Uv)
            );
            let e3 = preset.is_some_and(|id| id.starts_with("xlaserlab_e3"));
            if e3 {
                assert_eq!(
                    session.require_framing().unwrap_err().message,
                    E3_LAYOUT_ONLY
                );
            } else if kinds.contains(&Uv) {
                assert_eq!(
                    session.require_framing().unwrap_err().message,
                    crate::ops::galvo_io::UV_FRAME_DISABLED
                );
            }
            session.lens_maps = true;
            let caps = handle.capabilities();
            assert_eq!(caps.can_run_job, allowed, "{kinds:?}");
            assert_eq!(caps.supports_rotary, allowed);
            assert_eq!(handle.session_state(), SessionState::Ready);
            assert_eq!(handle.machine_status().run_state, MachineRunState::Idle);
            drop(lock);
            if !allowed {
                let generation = ctx.emergency_stop_generation.load(Ordering::Acquire);
                let epoch = ctx.session_epoch.load(Ordering::Acquire);
                for error in [
                    turn_rotary(&ctx, 1, 100., generation, epoch).unwrap_err(),
                    step_generic_z(&ctx, 1., &Default::default(), generation, epoch).unwrap_err(),
                    step_lift(&ctx, false, 1., generation, epoch).unwrap_err(),
                    set_work_light(&ctx, BslWorkLight::On).unwrap_err(),
                ] {
                    assert_eq!(
                        error.message,
                        if e3 {
                            E3_LAYOUT_ONLY
                        } else {
                            NEEDS_OWN_SETTINGS
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn input_comparisons_use_the_selected_port_and_reset_on_error_or_reconnect() {
        let idle = || BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(ListState::Idle),
        };
        let connect = || BslStatusSession::from_board("port-a".into(), idle()).unwrap();
        let sample = |mask| {
            move |port: &str| {
                assert_eq!(port, "port-a");
                Ok(sdk::PortLevels {
                    input_mask: mask,
                    output_mask: 9,
                    board_after_read: idle(),
                })
            }
        };
        let mut session = connect();
        let first = session.read_inputs_with(sample(u32::MAX)).unwrap();
        assert_eq!((first.previous_mask, first.input_mask), (None, u32::MAX));
        let second = session.read_inputs_with(sample(0)).unwrap();
        assert_eq!(
            (second.previous_mask, second.input_mask),
            (Some(u32::MAX), 0)
        );
        assert!(
            session
                .read_inputs_with(|_| Err("USB read failed".into()))
                .is_err()
        );
        assert!(
            session
                .read_inputs_with(|_| panic!("must wait for a fresh idle poll"))
                .is_err()
        );
        session.board = Some(idle());
        assert_eq!(
            session.read_inputs_with(sample(7)).unwrap().previous_mask,
            None
        );
        let mut replacement = connect();
        assert_eq!(
            replacement
                .read_inputs_with(sample(7))
                .unwrap()
                .previous_mask,
            None
        );
    }

    #[test]
    fn only_a_stop_for_the_job_lets_a_focus_lift_keep_returning() {
        let owner = || {
            let (cancel, request) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let wait = WaitOwner {
                cancel,
                released,
                frame_idle: None,
                busy: Arc::default(),
                paused: Arc::default(),
                returning_lift: Arc::default(),
                leave_lift: Arc::default(),
            };
            (wait, request, release)
        };
        let short = Duration::from_millis(50);
        let left = |wait: &WaitOwner| wait.leave_lift.load(Ordering::Acquire);

        // Stop for the job, and the worker starts bringing the lift back
        // while Stop waits: the lift carries on.
        let (wait, request, _release) = owner();
        let returning = Arc::clone(&wait.returning_lift);
        let worker = std::thread::spawn(move || {
            request.recv().unwrap();
            returning.store(true, Ordering::Release);
        });
        assert_eq!(wait.ask_to_stop(false, short), Ok(Asked::LiftReturning));
        worker.join().unwrap();
        assert!(!left(&wait));
        // A second Stop is for the lift, and waits for the worker.
        assert!(wait.ask_to_stop(false, short).is_err());
        assert!(left(&wait));

        // Emergency Stop in that same window never settles for a returning
        // lift: it tells the lift to stay and waits for the worker to let go.
        let (wait, request, release) = owner();
        let returning = Arc::clone(&wait.returning_lift);
        let worker = std::thread::spawn(move || {
            request.recv().unwrap();
            returning.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(30));
            drop(release);
        });
        assert_eq!(
            wait.ask_to_stop(true, Duration::from_secs(2)),
            Ok(Asked::Released)
        );
        worker.join().unwrap();
        assert!(left(&wait));
        // A worker that never lets go leaves the stop unconfirmed.
        let (wait, _request, _release) = owner();
        wait.returning_lift.store(true, Ordering::Release);
        assert!(wait.ask_to_stop(true, short).is_err());
    }

    #[test]
    fn wait_owner_reports_observed_activity_and_invalidates_the_cached_idle_read() {
        let mut session = BslStatusSession::from_board(
            "test".into(),
            BoardStatus {
                connected: true,
                cache_ready: true,
                free_4k_blocks: 255,
                list_state: Some(ListState::Idle),
            },
        )
        .unwrap();
        let (cancel, _request) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        session.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: None,
            busy: Arc::clone(&busy),
            paused: Arc::clone(&paused),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        session.poll().unwrap();
        assert_eq!(session.state().0, SessionState::Validating);
        busy.store(true, Ordering::Release);
        assert_eq!(session.state().0, SessionState::Running);
        // A job the worker holds reads as paused, and as running again after.
        paused.store(true, Ordering::Release);
        assert_eq!(
            session.state(),
            (SessionState::Paused, MachineRunState::Hold)
        );
        paused.store(false, Ordering::Release);
        assert_eq!(session.state().0, SessionState::Running);
        assert!(
            !session
                .write_output_with(0, true, |_, _, _| unreachable!())
                .unwrap()
        );
        drop(release);
        let mut writes = Vec::new();
        for high in [true, false] {
            assert!(
                session
                    .write_output_with(0, high, |_, bit, value| {
                        writes.push((bit, value));
                        Ok(())
                    })
                    .unwrap()
            );
        }
        assert_eq!(writes, [(0, true), (0, false)]);
        assert!(session.wait.is_none());
        assert_eq!(session.state().0, SessionState::Validating);
    }

    #[test]
    fn status_only_session_tracks_external_activity_without_motion_capabilities() {
        for (list, ready, session, machine) in [
            (
                ListState::Idle,
                true,
                SessionState::Ready,
                MachineRunState::Idle,
            ),
            (
                ListState::Idle,
                false,
                SessionState::Validating,
                MachineRunState::Unknown,
            ),
            (
                ListState::Open,
                true,
                SessionState::Validating,
                MachineRunState::Unknown,
            ),
            (
                ListState::Running,
                true,
                SessionState::Running,
                MachineRunState::Run,
            ),
            (
                ListState::Looping,
                false,
                SessionState::Running,
                MachineRunState::Run,
            ),
            (
                ListState::Paused,
                true,
                SessionState::Paused,
                MachineRunState::Hold,
            ),
        ] {
            let status = BoardStatus {
                connected: true,
                cache_ready: ready,
                free_4k_blocks: 255,
                list_state: Some(list),
            };
            let handle = MachineSessionHandle::Bsl(
                BslStatusSession::from_board("test".into(), status).unwrap(),
            );
            assert_eq!(handle.session_state(), session);
            assert_eq!(handle.machine_status().run_state, machine);
            assert_eq!(
                handle.capabilities(),
                DeviceCapabilities {
                    can_run_job: false,
                    ..DeviceCapabilities::disabled()
                }
            );
            assert!(handle.work_to_machine_offset().is_none());
        }
        // A job needs the profile's lens maps.
        let idle = || BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(ListState::Idle),
        };
        let mut with_maps = BslStatusSession::from_board("test".into(), idle()).unwrap();
        with_maps.lens_maps = true;
        with_maps.marking_sources_supported = true;
        assert!(
            MachineSessionHandle::Bsl(with_maps)
                .capabilities()
                .can_run_job
        );
        // Another laser with the board is Beta, and Experimental while Beam
        // Bench can only read its status and stop it.
        let bsl =
            MachineSessionHandle::Bsl(BslStatusSession::from_board("test".into(), idle()).unwrap());
        assert_eq!(
            bsl.controller_product_tier(),
            Some(ControllerProductTier::Supported)
        );
        assert!(!bsl.experimental_mode());
        for (marks, tier) in [
            (true, ControllerProductTier::Beta),
            (false, ControllerProductTier::Experimental),
        ] {
            let mut other = BslStatusSession::from_board("test".into(), idle()).unwrap();
            other.other_machine = true;
            other.marking_sources_supported = marks;
            let other = MachineSessionHandle::Bsl(other);
            assert_eq!(other.controller_product_tier(), Some(tier));
            assert_eq!(other.experimental_mode(), !marks);
        }
        let disconnected = BoardStatus {
            connected: false,
            cache_ready: true,
            free_4k_blocks: 0,
            list_state: None,
        };
        assert!(BslStatusSession::from_board("test".into(), disconnected).is_err());
    }

    #[test]
    fn controller_info_names_any_bsl_board_not_one_machine() {
        // Bug reports and the connection log show this for every BSL board,
        // whatever name it gives over USB.
        let idle = BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(ListState::Idle),
        };
        let session =
            MachineSessionHandle::Bsl(BslStatusSession::from_board("port-a".into(), idle).unwrap());
        let info = session.controller_info().unwrap();
        assert_eq!(
            info.get("Banner").map(String::as_str),
            Some("BSL galvo laser USB status monitor")
        );
        assert_eq!(info.get("USB port").map(String::as_str), Some("port-a"));
    }
}
