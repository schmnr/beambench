//! Stateful Aliencell Wi-Fi session with fail-closed safety gating.
//!
//! Provenance: State transitions (`2 -> 16 -> 4 -> 5 [auto CancelReadyTask] -> 6 -> 2`),
//! readiness checks, and hardware button workflow adapted from MIT-licensed PiLight
//! (`src-tauri/src/session/aliencell.rs`, commit `1aed62f`).

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::client::{AliencellClient, AliencellFeed, AliencellFeedEvent};
use crate::error::{AliencellError, AliencellResult};
use crate::protocol::border_gcode;
use crate::{AliencellDeviceInfo, AliencellMachineState, AliencellNetConfig};

const EXEC_RETRY_CODE_NOT_READY: i32 = 1_520_103;
const EXEC_RETRY_WINDOW: Duration = Duration::from_secs(15);
const EXEC_RETRY_STEP: Duration = Duration::from_millis(500);
const CANCEL_CONFIRM_TIMEOUT: Duration = Duration::from_millis(500);
const CANCEL_CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(25);
/// Maximum time to wait for the laser to finish capturing a bed photo (state 10 -> 2).
pub const PHOTO_CAPTURE_TIMEOUT: Duration = Duration::from_secs(60);

/// Result of capturing and scaling/stitching a bed photo from an Aliencell Wi-Fi controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliencellBedPhoto {
    pub jpeg_bytes: Vec<u8>,
    /// `true` when `left_out.jpg` and `right_out.jpg` were stitched with [`crate::photos_to_bed`];
    /// `false` when a single picture (`combined.jpg` / `out.jpg`) was scaled to the work area.
    pub stitched_dual_camera: bool,
}

/// High-level lifecycle of an active or armed Aliencell Wi-Fi job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AliencellJobPhase {
    None,
    /// `ExecFile` timed out after transmission; the controller may still have armed the job.
    Unsure,
    /// Uploaded and armed (`state == 4`); waiting for the physical button on the machine.
    ArmedForButton,
    /// Physical button pressed (`state == 3 | 5`); `CancelReadyTask` acknowledged on state 5.
    Preparing,
    /// Job is actively firing (`state == 6` or finishing `state == 8`).
    Running,
    /// Job was paused using the physical button on the machine (`state == 7 | 9`).
    PausedByButton,
}

/// Outcome of a software `stop()` request on an Aliencell Wi-Fi session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliencellStopOutcome {
    /// Controller was already idle with no armed or running job.
    AlreadyIdle,
    /// Successfully sent `CancelReadyTask` to disarm a job waiting for the physical button (state 4).
    CancelledArmedTask,
}

/// Events emitted while polling an [`AliencellSession`].
#[derive(Debug, Clone, PartialEq)]
pub enum AliencellSessionEvent {
    StateChanged {
        previous_raw: i32,
        raw: i32,
        state: AliencellMachineState,
    },
    AutoCancelReadyTaskSent,
    AutoCancelReadyTaskFailed(String),
    JobCompleted {
        elapsed_secs: f64,
    },
    JobDisarmed,
    TaskRefused,
    PositionUpdated {
        x: f64,
        y: f64,
    },
}

/// Snapshot of the current Aliencell session state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AliencellSessionSnapshot {
    pub connected: bool,
    pub raw_state: i32,
    pub state: AliencellMachineState,
    pub job_phase: AliencellJobPhase,
    pub beam_position: Option<(f64, f64)>,
    pub task_exec_ms: u64,
}

/// Stateful Wi-Fi session managing command RPCs, PUB feed updates, and safety gates.
pub struct AliencellSession {
    client: AliencellClient,
    feed: AliencellFeed,
    info: AliencellDeviceInfo,
    raw_state: i32,
    state: AliencellMachineState,
    job_phase: AliencellJobPhase,
    job_started_at: Option<Instant>,
    beam_position: Option<(f64, f64)>,
    task_exec_ms: u64,
    last_report: Instant,
    connected: bool,
}

impl AliencellSession {
    /// Connects to an Aliencell Wi-Fi controller using default ports (6688 / 6699 / 3661).
    pub fn connect(host: &str) -> AliencellResult<Self> {
        Self::connect_with_config(host, AliencellNetConfig::default())
    }

    /// Connects to an Aliencell Wi-Fi controller using custom ports and timeouts.
    pub fn connect_with_config(host: &str, config: AliencellNetConfig) -> AliencellResult<Self> {
        let mut client = AliencellClient::connect_with_config(host, config)?;
        let info = client.get_all_info()?;
        let feed = AliencellFeed::connect_with_config(client.host(), config)?;
        let raw_state = info.raw_state;
        let state = AliencellMachineState::from_raw(raw_state);
        let job_phase = match state {
            AliencellMachineState::ArmedForButton => AliencellJobPhase::ArmedForButton,
            AliencellMachineState::Preparing => AliencellJobPhase::Preparing,
            AliencellMachineState::Running | AliencellMachineState::Finishing => {
                AliencellJobPhase::Running
            }
            AliencellMachineState::PausedByButton => AliencellJobPhase::PausedByButton,
            _ => AliencellJobPhase::None,
        };
        Ok(Self {
            client,
            feed,
            info,
            raw_state,
            state,
            job_phase,
            job_started_at: None,
            beam_position: None,
            task_exec_ms: 0,
            last_report: Instant::now(),
            connected: true,
        })
    }

    pub fn host(&self) -> &str {
        self.client.host()
    }

    pub const fn config(&self) -> AliencellNetConfig {
        self.client.config()
    }

    pub fn info(&self) -> &AliencellDeviceInfo {
        &self.info
    }

    pub const fn raw_state(&self) -> i32 {
        self.raw_state
    }

    pub const fn machine_state(&self) -> AliencellMachineState {
        self.state
    }

    pub const fn job_phase(&self) -> AliencellJobPhase {
        self.job_phase
    }

    pub const fn beam_position(&self) -> Option<(f64, f64)> {
        self.beam_position
    }

    pub const fn task_exec_ms(&self) -> u64 {
        self.task_exec_ms
    }

    pub const fn last_report(&self) -> Instant {
        self.last_report
    }

    pub fn snapshot(&self) -> AliencellSessionSnapshot {
        AliencellSessionSnapshot {
            connected: self.connected,
            raw_state: self.raw_state,
            state: self.state,
            job_phase: self.job_phase,
            beam_position: self.beam_position,
            task_exec_ms: self.task_exec_ms,
        }
    }

    /// Returns a human-readable refusal reason if the machine is not idle and ready for a new task.
    pub fn not_ready(&self) -> Option<String> {
        match self.state {
            AliencellMachineState::Idle | AliencellMachineState::Unknown(-1) => None,
            AliencellMachineState::ArmedForButton => Some(
                "A job is already armed and waiting for the physical button on the laser. Press the button to run it, or cancel the armed task first."
                    .to_string(),
            ),
            AliencellMachineState::Preparing
            | AliencellMachineState::Running
            | AliencellMachineState::Finishing
            | AliencellMachineState::Framing
            | AliencellMachineState::Uploading
            | AliencellMachineState::TakingPhoto => {
                Some("The Aliencell laser is busy. Wait until it returns to idle.".to_string())
            }
            AliencellMachineState::PausedByButton => Some(
                "A job is paused on the laser. Press the laser's physical button to continue, or power-cycle the laser to clear it."
                    .to_string(),
            ),
            AliencellMachineState::Unknown(code) => Some(format!(
                "The Aliencell laser is not idle (state {code}). Clear it on the laser or power-cycle it before sending a new task."
            )),
        }
    }

    /// Queries fresh device info over port 6688 and updates the session's state.
    pub fn refresh_info(&mut self) -> AliencellResult<AliencellDeviceInfo> {
        let info = self.client.get_all_info()?;
        let state = info.raw_state;
        self.info = info.clone();
        if state >= 0 {
            let mut events = Vec::new();
            self.apply_state(state, &mut events);
        }
        Ok(info)
    }

    /// Drains pending telemetry reports from the PUB feed (port 6699) and advances the state machine.
    pub fn poll(&mut self) -> AliencellResult<Vec<AliencellSessionEvent>> {
        self.poll_inner(true, false)
    }

    fn poll_inner(
        &mut self,
        allow_auto_ack: bool,
        drain: bool,
    ) -> AliencellResult<Vec<AliencellSessionEvent>> {
        let mut events = Vec::new();
        for _ in 0..if drain { 128 } else { 32 } {
            match self.feed.next_event(self.info.cross_offset) {
                Ok(Some(event)) => {
                    self.last_report = Instant::now();
                    match event {
                        AliencellFeedEvent::Realtime {
                            beam_x,
                            beam_y,
                            task_exec_ms,
                            ..
                        } => {
                            if let (Some(x), Some(y)) = (beam_x, beam_y) {
                                self.beam_position = Some((x, y));
                                events.push(AliencellSessionEvent::PositionUpdated { x, y });
                            }
                            if let Some(ms) = task_exec_ms {
                                self.task_exec_ms = ms;
                            }
                        }
                        AliencellFeedEvent::Status { raw_state, .. } => {
                            self.apply_state_with_auto_ack(raw_state, allow_auto_ack, &mut events);
                        }
                        AliencellFeedEvent::Events { refused, .. } => {
                            if refused {
                                events.push(AliencellSessionEvent::TaskRefused);
                            }
                        }
                        AliencellFeedEvent::Other { .. } => {}
                    }
                }
                Ok(None) => return Ok(events),
                Err(err) => {
                    self.connected = false;
                    return Err(err);
                }
            }
        }
        if drain {
            return Err(AliencellError::NotReady(
                "Waiting for current Aliencell status. Check the machine before framing.".into(),
            ));
        }
        Ok(events)
    }

    fn apply_state(&mut self, next_raw: i32, events: &mut Vec<AliencellSessionEvent>) {
        self.apply_state_with_auto_ack(next_raw, true, events);
    }

    fn apply_state_with_auto_ack(
        &mut self,
        next_raw: i32,
        allow_auto_ack: bool,
        events: &mut Vec<AliencellSessionEvent>,
    ) {
        if next_raw == self.raw_state {
            return;
        }
        let previous_raw = self.raw_state;
        let next_state = AliencellMachineState::from_raw(next_raw);
        self.raw_state = next_raw;
        self.state = next_state;
        events.push(AliencellSessionEvent::StateChanged {
            previous_raw,
            raw: next_raw,
            state: next_state,
        });

        match (self.job_phase, next_raw) {
            (AliencellJobPhase::ArmedForButton | AliencellJobPhase::Unsure, 3 | 5 | 6) => {
                self.job_phase = AliencellJobPhase::Preparing;
            }
            (AliencellJobPhase::Unsure, 4) => {
                self.job_phase = AliencellJobPhase::ArmedForButton;
            }
            (AliencellJobPhase::Unsure, 2) if previous_raw == 4 => {
                self.job_phase = AliencellJobPhase::None;
                events.push(AliencellSessionEvent::JobDisarmed);
            }
            _ => {}
        }

        // Aliencell controllers require CancelReadyTask upon entering state 5 after the
        // physical button is pressed before transitioning to state 6 (Running).
        // Never auto-acknowledge during a software stop().
        if allow_auto_ack && next_raw == 5 && self.job_phase == AliencellJobPhase::Preparing {
            match self.client.cancel_ready_task() {
                Ok(()) => events.push(AliencellSessionEvent::AutoCancelReadyTaskSent),
                Err(err) => {
                    events.push(AliencellSessionEvent::AutoCancelReadyTaskFailed(
                        err.to_string(),
                    ));
                }
            }
        }

        match (self.job_phase, next_raw) {
            (AliencellJobPhase::Preparing, 6) => {
                self.job_phase = AliencellJobPhase::Running;
                self.job_started_at = Some(Instant::now());
                self.task_exec_ms = 0;
            }
            (AliencellJobPhase::Running, 7 | 9) => {
                self.job_phase = AliencellJobPhase::PausedByButton;
            }
            (AliencellJobPhase::PausedByButton, 6) => {
                self.job_phase = AliencellJobPhase::Running;
            }
            (AliencellJobPhase::Running | AliencellJobPhase::PausedByButton, 2) => {
                let elapsed_secs = self
                    .job_started_at
                    .take()
                    .map(|started| started.elapsed().as_secs_f64())
                    .unwrap_or(0.0);
                self.job_phase = AliencellJobPhase::None;
                events.push(AliencellSessionEvent::JobCompleted { elapsed_secs });
            }
            (AliencellJobPhase::ArmedForButton | AliencellJobPhase::Preparing, 2)
                if previous_raw != 16 =>
            {
                self.job_phase = AliencellJobPhase::None;
                self.job_started_at = None;
                events.push(AliencellSessionEvent::JobDisarmed);
            }
            _ => {}
        }
    }

    /// Uploads a border trace G-code file and instructs the controller to frame with its red cross.
    pub fn frame_bounds(
        &mut self,
        start_x: f64,
        start_y: f64,
        width_mm: f64,
        height_mm: f64,
        feed_mm_per_min: f64,
    ) -> AliencellResult<String> {
        self.poll()?;
        if let Some(reason) = self.not_ready() {
            return Err(AliencellError::NotReady(reason));
        }
        let gcode = border_gcode(width_mm, height_mm, feed_mm_per_min);
        let remote_path = self.client.upload_gcode("border.gcode", gcode.as_bytes())?;
        let delay = self.client.config().post_upload_delay;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        // Discard pending status transitions from earlier frames before
        // attributing any observations to this WalkBorder request.
        self.feed.set_poll_timeout(Duration::from_millis(2));
        let drained = self.poll_inner(false, true);
        self.feed
            .set_poll_timeout(self.client.config().feed_poll_timeout);
        drained?;
        if !matches!(
            self.state,
            AliencellMachineState::Idle | AliencellMachineState::Uploading
        ) {
            return Err(AliencellError::NotReady(
                "Aliencell state changed before framing. Check the machine.".into(),
            ));
        }
        self.client.walk_border(start_x, start_y, &remote_path)?;
        Ok(remote_path)
    }

    /// Uploads a G-code job to `/Gcode/upload` and arms it with `ExecFile`.
    pub fn start_gcode_job(&mut self, filename: &str, gcode: &[u8]) -> AliencellResult<String> {
        self.start_uploaded_job("/Gcode/upload", filename, gcode)
    }

    /// Uploads an `.al` job archive to `/ALFile/upload` and arms it with `ExecFile`.
    pub fn start_al_job(&mut self, filename: &str, al_bytes: &[u8]) -> AliencellResult<String> {
        self.start_uploaded_job("/ALFile/upload", filename, al_bytes)
    }

    fn start_uploaded_job(
        &mut self,
        endpoint: &str,
        filename: &str,
        payload: &[u8],
    ) -> AliencellResult<String> {
        let _ = self.poll();
        if !matches!(
            self.job_phase,
            AliencellJobPhase::None | AliencellJobPhase::Unsure
        ) {
            return Err(AliencellError::NotReady(
                "A job is already armed or running on the laser.".to_string(),
            ));
        }
        if let Some(reason) = self.not_ready() {
            return Err(AliencellError::NotReady(reason));
        }

        let remote_path = self.client.upload(endpoint, filename, payload)?;
        let delay = self.client.config().post_upload_delay;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }

        let deadline = Instant::now() + EXEC_RETRY_WINDOW;
        let exec_result = loop {
            match self.client.exec_file(&remote_path) {
                Err(AliencellError::DeviceRefused { code, .. })
                    if code == EXEC_RETRY_CODE_NOT_READY && Instant::now() < deadline =>
                {
                    std::thread::sleep(EXEC_RETRY_STEP);
                }
                result => break result,
            }
        };

        match exec_result {
            Ok(()) => {
                self.job_phase = AliencellJobPhase::ArmedForButton;
                self.raw_state = 4;
                self.state = AliencellMachineState::ArmedForButton;
                Ok(remote_path)
            }
            Err(err) => {
                if self.client.unanswered() {
                    self.job_phase = AliencellJobPhase::Unsure;
                }
                Err(err)
            }
        }
    }

    fn sync_live_info_for_stop(&mut self, info: AliencellDeviceInfo) -> AliencellMachineState {
        let raw = info.raw_state;
        self.info = info;
        if raw >= 0 {
            let mut events = Vec::new();
            self.apply_state_with_auto_ack(raw, false, &mut events);
        } else {
            self.raw_state = raw;
            self.state = AliencellMachineState::from_raw(raw);
        }
        AliencellMachineState::from_raw(raw)
    }

    /// Software stop: live-verified and fail-closed. ONLY cancels an armed task waiting for
    /// the physical button (`state == 4`) and confirms via fresh `GetAllInfo` that the
    /// controller actually returned to `Idle (2)`.
    ///
    /// Fail-closed safety rule: If `GetAllInfo` fails, or reports a running (`6`), preparing
    /// (`3 | 5`), paused (`7 | 9`), finishing (`8`), framing (`11`), uploading (`16`),
    /// taking-photo (`10`), or unknown state, or if `CancelReadyTask` does not transition the
    /// controller to live `Idle (2)`, returns [`AliencellError::PhysicalStopRequired`] and
    /// NEVER falsely claims the laser stopped.
    pub fn stop(&mut self) -> AliencellResult<AliencellStopOutcome> {
        // Drain queued feed events without auto-acknowledging state 5.
        let _ = self.poll_inner(false, false);

        // Always verify live controller state directly over port 6688 before deciding.
        let live_info = match self.client.get_all_info() {
            Ok(info) => info,
            Err(_) => {
                self.connected = false;
                return Err(AliencellError::PhysicalStopRequired);
            }
        };
        let live_state = self.sync_live_info_for_stop(live_info);

        if live_state.requires_physical_stop()
            || matches!(
                live_state,
                AliencellMachineState::Framing
                    | AliencellMachineState::Uploading
                    | AliencellMachineState::TakingPhoto
                    | AliencellMachineState::Unknown(_)
            )
        {
            return Err(AliencellError::PhysicalStopRequired);
        }

        if live_state == AliencellMachineState::Idle {
            if self.job_phase == AliencellJobPhase::None {
                return Ok(AliencellStopOutcome::AlreadyIdle);
            }
            return Err(AliencellError::PhysicalStopRequired);
        }

        if live_state == AliencellMachineState::ArmedForButton {
            if self.client.cancel_ready_task().is_err() {
                return Err(AliencellError::PhysicalStopRequired);
            }

            let deadline = Instant::now() + CANCEL_CONFIRM_TIMEOUT;
            loop {
                let confirm_info = match self.client.get_all_info() {
                    Ok(info) => info,
                    Err(_) => {
                        self.connected = false;
                        return Err(AliencellError::PhysicalStopRequired);
                    }
                };
                let confirm_state = self.sync_live_info_for_stop(confirm_info);
                if confirm_state == AliencellMachineState::Idle {
                    self.job_phase = AliencellJobPhase::None;
                    self.job_started_at = None;
                    self.raw_state = 2;
                    self.state = AliencellMachineState::Idle;
                    return Ok(AliencellStopOutcome::CancelledArmedTask);
                }
                if confirm_state != AliencellMachineState::ArmedForButton {
                    return Err(AliencellError::PhysicalStopRequired);
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(AliencellError::PhysicalStopRequired);
                }
                std::thread::sleep(
                    CANCEL_CONFIRM_POLL_INTERVAL.min(deadline.saturating_duration_since(now)),
                );
            }
        }

        Err(AliencellError::PhysicalStopRequired)
    }

    /// Software pause is not supported over Aliencell Wi-Fi.
    pub fn pause(&mut self) -> AliencellResult<()> {
        Err(AliencellError::UnsupportedOverWifi("Pause"))
    }

    /// Software resume is not supported over Aliencell Wi-Fi.
    pub fn resume(&mut self) -> AliencellResult<()> {
        Err(AliencellError::UnsupportedOverWifi("Resume"))
    }

    /// Software jogging is not supported over Aliencell Wi-Fi.
    pub fn jog(&mut self, _dx_mm: f64, _dy_mm: f64, _feed_mm_per_min: f64) -> AliencellResult<()> {
        Err(AliencellError::UnsupportedOverWifi("Jog"))
    }

    /// Requests a camera photo capture on the laser.
    pub fn take_photo(&mut self) -> AliencellResult<()> {
        let _ = self.poll();
        if let Some(reason) = self.not_ready() {
            return Err(AliencellError::NotReady(reason));
        }
        self.client.take_photo()
    }

    /// Downloads a captured bed photo by filename (e.g. `combined.jpg`, `left_out.jpg`).
    pub fn download_photo(&self, name: &str) -> AliencellResult<Vec<u8>> {
        self.client.photo(name)
    }

    /// Triggers `TakePhoto`, waits for the controller to finish capturing (`state 10 -> 2`),
    /// downloads the bed photo(s), and produces a bed-aligned JPEG at `ppm` pixels per mm.
    ///
    /// On dual-camera beds (`bed_width_mm >= DUAL_CAMERA_MIN_BED_WIDTH_MM`), prefers downloading
    /// `left_out.jpg` and `right_out.jpg` and stitching them with [`crate::photos_to_bed`],
    /// falling back to `combined.jpg` / `out.jpg` via [`crate::photo_over_bed`] if either half
    /// is unavailable or unreadable.
    pub fn capture_bed_photo(
        &mut self,
        bed_width_mm: f64,
        bed_height_mm: f64,
        ppm: f64,
        timeout: Duration,
    ) -> AliencellResult<AliencellBedPhoto> {
        self.take_photo()?;

        let started = Instant::now();
        let deadline = started + timeout;
        let mut seen_taking_photo = self.raw_state == 10;
        let mut last_info_probe = started;

        loop {
            if Instant::now() >= deadline {
                return Err(AliencellError::Timeout);
            }
            let events = self.poll()?;
            let mut status_reported_idle = false;
            for event in events {
                if let AliencellSessionEvent::StateChanged { raw, .. } = event {
                    if raw == 10 {
                        seen_taking_photo = true;
                    } else if raw == 2 {
                        status_reported_idle = true;
                    }
                }
            }
            if self.raw_state == 10 {
                seen_taking_photo = true;
            }
            if status_reported_idle
                && (seen_taking_photo || started.elapsed() > Duration::from_secs(3))
            {
                break;
            }
            if !seen_taking_photo
                && started.elapsed() > Duration::from_secs(3)
                && last_info_probe.elapsed() >= Duration::from_millis(500)
            {
                last_info_probe = Instant::now();
                let info = self.refresh_info()?;
                if info.raw_state == 2 {
                    break;
                }
                if info.raw_state == 10 {
                    seen_taking_photo = true;
                }
            }
        }

        if bed_width_mm >= crate::DUAL_CAMERA_MIN_BED_WIDTH_MM
            && let (Ok(left), Ok(right)) = (
                self.client.photo("left_out.jpg"),
                self.client.photo("right_out.jpg"),
            )
            && let Ok(jpeg_bytes) =
                crate::photos_to_bed(&left, &right, bed_width_mm, bed_height_mm, ppm)
        {
            return Ok(AliencellBedPhoto {
                jpeg_bytes,
                stitched_dual_camera: true,
            });
        }

        let one = self
            .client
            .photo("combined.jpg")
            .or_else(|_| self.client.photo("out.jpg"))?;
        let jpeg_bytes = crate::photo_over_bed(&one, bed_width_mm, bed_height_mm, ppm)
            .map_err(AliencellError::Protocol)?;
        Ok(AliencellBedPhoto {
            jpeg_bytes,
            stitched_dual_camera: false,
        })
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
    }
}
