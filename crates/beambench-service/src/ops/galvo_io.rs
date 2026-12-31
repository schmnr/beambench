//! External digital IO handling for galvo controllers (JCZ LMC and BSL):
//!
//! - Edge / full-pulse foot-pedal start trigger (`start_input_bit`)
//! - Hardware emergency stop input (`stop_input_bit`)
//! - Safety door interlock (`door_input_bit` on JCZ; BSL G3 keeps `cover_input_bit`)
//! - Job-completion output pulse (`done_output_bit`)
//! - One-click live input pin detector (`detect_galvo_input_pin`)

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use beambench_common::machine::SessionState;
use beambench_core::MachineProfile;
use beambench_core::galvo::GalvoIoConfig;
use serde::Serialize;
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::jcz_runtime::JczRuntimeSession;
use crate::runtime::MachineSessionHandle;

pub(crate) const UV_FRAME_DISABLED: &str = "[uv_frame_disabled] UV framing is disabled because the working beam may turn on. Use the on-screen preview.";

/// Pointer output does not establish that the optical path is safe on a UV head.
/// Check all sources, including a UV preset saved with an older source type.
pub(crate) fn uses_uv(profile: &MachineProfile) -> bool {
    use beambench_core::galvo::GalvoSourceKind::Uv;
    profile
        .galvo
        .as_ref()
        .is_some_and(|galvo| galvo.sources.iter().any(|s| s.kind == Uv))
        || profile
            .preset_id
            .as_deref()
            .is_some_and(super::profiles::uv_galvo_preset)
}

pub(crate) fn require_frame_profile(profile: &MachineProfile) -> ServiceResult<()> {
    if uses_uv(profile) {
        return Err(ServiceError::invalid_state(UV_FRAME_DISABLED));
    }
    Ok(())
}

const DEFAULT_DETECT_TIMEOUT_MS: u64 = 8_000;
const MIN_DETECT_TIMEOUT_MS: u64 = 1_000;
const MAX_DETECT_TIMEOUT_MS: u64 = 30_000;
const DETECT_POLL_INTERVAL: Duration = Duration::from_millis(30);
const MONITOR_POLL_INTERVAL: Duration = Duration::from_millis(40);

/// Returns whether `bit` in `mask` is currently asserted under `active_high`.
#[inline]
pub fn is_bit_active(mask: u32, bit: u8, active_high: bool) -> bool {
    if bit >= 32 {
        return false;
    }
    ((mask & (1u32 << bit)) != 0) == active_high
}

/// Edge and state transitions computed from one digital input mask reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GalvoIoTransitions {
    /// Hardware stop input is currently asserted.
    pub stop_active: bool,
    /// Hardware stop transitioned from inactive to active (or was active on first sample).
    pub stop_triggered: bool,
    /// Door interlock alarm is currently active.
    pub door_alarm_active: bool,
    /// Door interlock alarm changed since the previous sample.
    pub door_alarm_changed: bool,
    /// Foot pedal / external start input triggered a new job start.
    /// Always suppressed while `stop_active`, `door_alarm_active`, or disarmed.
    pub start_triggered: bool,
}

/// Pure, deterministic edge and full-pulse state machine for galvo external IO.
///
/// Safety invariants:
/// - The first sample establishes the start-input baseline and never fires a
///   spurious foot-pedal trigger if the switch was already held when armed.
/// - Hardware `stop_input_bit` is fail-closed: if already active on the first
///   sample it reports `stop_triggered = true` immediately.
/// - Any active `stop_input_bit` or `door_input_bit` alarm suppresses foot-pedal
///   triggers and clears any pending full-pulse release latch.
#[derive(Debug, Clone)]
pub struct GalvoIoStateMachine {
    config: GalvoIoConfig,
    door_check_disabled: bool,
    initialized: bool,
    last_start_active: bool,
    start_pressed_waiting_release: bool,
    last_stop_active: bool,
    last_door_alarm_active: bool,
}

impl Default for GalvoIoStateMachine {
    fn default() -> Self {
        Self::new(GalvoIoConfig::default(), false)
    }
}

impl GalvoIoStateMachine {
    pub fn new(config: GalvoIoConfig, door_check_disabled: bool) -> Self {
        Self {
            config,
            door_check_disabled,
            initialized: false,
            last_start_active: false,
            start_pressed_waiting_release: false,
            last_stop_active: false,
            last_door_alarm_active: false,
        }
    }

    pub fn config(&self) -> GalvoIoConfig {
        self.config
    }

    pub fn door_check_disabled(&self) -> bool {
        self.door_check_disabled
    }

    /// Clear all history so the next sample captures a fresh baseline.
    pub fn reset(&mut self) {
        self.initialized = false;
        self.last_start_active = false;
        self.start_pressed_waiting_release = false;
        self.last_stop_active = false;
        self.last_door_alarm_active = false;
    }

    /// Clear any latched press waiting for release (e.g. when arming/disarming
    /// or across a job boundary) without losing baseline awareness.
    pub fn clear_start_latch(&mut self) {
        self.start_pressed_waiting_release = false;
    }

    /// Advance the state machine with a fresh digital input mask.
    pub fn update(&mut self, input_mask: u32, start_armed: bool) -> GalvoIoTransitions {
        let stop_active = self
            .config
            .stop_input_bit
            .is_some_and(|bit| is_bit_active(input_mask, bit, self.config.stop_active_high));
        let door_alarm_active = !self.door_check_disabled
            && self
                .config
                .door_input_bit
                .is_some_and(|bit| is_bit_active(input_mask, bit, self.config.door_active_high));
        let start_active = self
            .config
            .start_input_bit
            .is_some_and(|bit| is_bit_active(input_mask, bit, self.config.start_active_high));

        if !self.initialized {
            self.initialized = true;
            self.last_start_active = start_active;
            self.start_pressed_waiting_release = false;
            self.last_stop_active = stop_active;
            self.last_door_alarm_active = door_alarm_active;
            return GalvoIoTransitions {
                stop_active,
                stop_triggered: stop_active,
                door_alarm_active,
                door_alarm_changed: door_alarm_active,
                start_triggered: false,
            };
        }

        let stop_triggered = stop_active && !self.last_stop_active;
        let door_alarm_changed = door_alarm_active != self.last_door_alarm_active;
        let mut start_triggered = false;

        if !start_armed || stop_active || door_alarm_active {
            self.start_pressed_waiting_release = false;
        } else if self.config.require_full_pulse {
            if start_active && !self.last_start_active {
                self.start_pressed_waiting_release = true;
            } else if !start_active && self.last_start_active && self.start_pressed_waiting_release
            {
                self.start_pressed_waiting_release = false;
                start_triggered = true;
            }
        } else if start_active && !self.last_start_active {
            start_triggered = true;
        }

        self.last_start_active = start_active;
        self.last_stop_active = stop_active;
        self.last_door_alarm_active = door_alarm_active;

        GalvoIoTransitions {
            stop_active,
            stop_triggered,
            door_alarm_active,
            door_alarm_changed,
            start_triggered,
        }
    }
}

/// Pending `done_output_bit` pulse waiting for its de-assertion deadline.
#[derive(Debug, Clone, Copy)]
pub struct PendingDonePulse {
    pub bit: u8,
    pub active_high: bool,
    pub ends_at: Instant,
    pub session_epoch: u64,
    pub estop_gen: u64,
}

/// Ephemeral runtime state stored on `ServiceContext` for galvo external IO.
#[derive(Debug, Default)]
pub struct GalvoIoRuntime {
    pub armed: bool,
    // Invalidates an outstanding arming request even if not armed yet.
    pub arm_generation: u64,
    pub detecting_pin: bool,
    pub state_machine: GalvoIoStateMachine,
    pub pending_done_pulse: Option<PendingDonePulse>,
}

/// Result of one-click live input pin detection (`detect_galvo_input_pin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DetectedGalvoPin {
    pub bit: u8,
    pub active_high: bool,
    pub baseline_mask: u32,
    pub triggered_mask: u32,
}

/// Core pin-detection loop, parameterized for deterministic unit testing.
pub fn detect_input_pin_with(
    mut read_mask: impl FnMut() -> ServiceResult<u32>,
    timeout: Duration,
    poll_interval: Duration,
    cancelled: impl Fn() -> bool,
) -> ServiceResult<DetectedGalvoPin> {
    if cancelled() {
        return Err(ServiceError::invalid_state(
            "[galvo_io_detect_cancelled] Input pin detection was cancelled.",
        ));
    }
    let baseline_mask = read_mask()?;
    let started = Instant::now();
    loop {
        if cancelled() {
            return Err(ServiceError::invalid_state(
                "[galvo_io_detect_cancelled] Input pin detection was cancelled.",
            ));
        }
        let current_mask = read_mask()?;
        let changed = baseline_mask ^ current_mask;
        if changed != 0 {
            if changed.count_ones() > 1 {
                return Err(ServiceError::invalid_state(
                    "[galvo_io_detect_multiple] Multiple input pins changed at once. Trigger one switch at a time.",
                ));
            }
            let bit = changed.trailing_zeros() as u8;
            let active_high = (current_mask & (1u32 << bit)) != 0;
            return Ok(DetectedGalvoPin {
                bit,
                active_high,
                baseline_mask,
                triggered_mask: current_mask,
            });
        }
        if started.elapsed() >= timeout {
            return Err(ServiceError::invalid_state(
                "[galvo_io_detect_timeout] No input pin change was detected before the timer expired.",
            ));
        }
        if !poll_interval.is_zero() {
            std::thread::sleep(poll_interval);
        }
    }
}

struct DetectingPinGuard<'a>(&'a ServiceContext);

impl Drop for DetectingPinGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut rt) = self.0.galvo_io.lock() {
            rt.detecting_pin = false;
        }
    }
}

fn read_connected_galvo_inputs(ctx: &ServiceContext, idle_only: bool) -> ServiceResult<u32> {
    let mut session = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::internal(format!("Failed to lock session: {e}")))?;
    match session.as_mut() {
        Some(MachineSessionHandle::Jcz(jcz)) => {
            if idle_only && jcz.session_state() != SessionState::Ready {
                return Err(ServiceError::invalid_state(
                    "The galvo laser must be idle to detect an input pin.",
                ));
            }
            jcz.read_ports()
                .map(u32::from)
                .map_err(ServiceError::machine)
        }
        Some(MachineSessionHandle::Bsl(bsl)) => bsl
            .poll_io_inputs()
            .map_err(ServiceError::machine)?
            .ok_or_else(|| {
                ServiceError::invalid_state("The galvo laser must be idle to detect an input pin.")
            }),
        _ => Err(ServiceError::invalid_state(
            "Connect to a galvo laser to detect an input pin.",
        )),
    }
}

/// Watch live port transitions on the connected galvo controller to identify
/// which input bit toggled and infer whether it is Active High or Active Low.
pub fn detect_galvo_input_pin(
    ctx: &ServiceContext,
    timeout_ms: Option<u64>,
) -> ServiceResult<DetectedGalvoPin> {
    if ctx.job.try_lock().map(|job| job.is_some()).unwrap_or(true) {
        return Err(ServiceError::invalid_state(
            "Wait for the active job to finish before detecting an input pin.",
        ));
    }
    {
        let mut rt = ctx
            .galvo_io
            .lock()
            .map_err(|e| ServiceError::internal(format!("Failed to lock galvo_io: {e}")))?;
        if rt.detecting_pin {
            return Err(ServiceError::busy(
                "Input pin detection is already running.",
            ));
        }
        rt.detecting_pin = true;
    }
    let _guard = DetectingPinGuard(ctx);

    let estop_gen = ctx.emergency_stop_generation.load(Ordering::Acquire);
    let session_epoch = ctx.session_epoch.load(Ordering::Acquire);
    let timeout = Duration::from_millis(
        timeout_ms
            .unwrap_or(DEFAULT_DETECT_TIMEOUT_MS)
            .clamp(MIN_DETECT_TIMEOUT_MS, MAX_DETECT_TIMEOUT_MS),
    );

    detect_input_pin_with(
        || read_connected_galvo_inputs(ctx, true),
        timeout,
        DETECT_POLL_INTERVAL,
        || {
            ctx.shutting_down.load(Ordering::Acquire)
                || ctx.emergency_stop_generation.load(Ordering::Acquire) != estop_gen
                || ctx.session_epoch.load(Ordering::Acquire) != session_epoch
        },
    )
}

/// Sync the IO state machine with updated profile settings. Disarms the foot
/// pedal if the start input pin was cleared.
pub fn sync_io_config(ctx: &ServiceContext, io: GalvoIoConfig, door_check_disabled: bool) {
    let disarmed = {
        let Ok(mut rt) = ctx.galvo_io.lock() else {
            return;
        };
        let was_armed = rt.armed;
        rt.arm_generation = rt.arm_generation.wrapping_add(1);
        if io.start_input_bit.is_none() {
            rt.armed = false;
        }
        rt.state_machine = GalvoIoStateMachine::new(io, door_check_disabled);
        was_armed && !rt.armed
    };
    if disarmed {
        ctx.emit_event("galvo.io.foot_pedal_armed", json!({ "armed": false }));
    }
}

/// Disarm the foot pedal (e.g. on Emergency Stop or disconnect).
pub fn disarm_foot_pedal(ctx: &ServiceContext) {
    disarm(ctx, true);
}

fn disarm(ctx: &ServiceContext, end_pulse: bool) {
    let was_armed = {
        let Ok(mut rt) = ctx.galvo_io.lock() else {
            return;
        };
        let prev = rt.armed;
        rt.arm_generation = rt.arm_generation.wrapping_add(1);
        rt.armed = false;
        if end_pulse && let Some(pending) = rt.pending_done_pulse.as_mut() {
            pending.ends_at = Instant::now();
        }
        // A latching stop is one edge until the switch is released.
        rt.state_machine.clear_start_latch();
        prev
    };
    if was_armed {
        ctx.emit_event("galvo.io.foot_pedal_armed", json!({ "armed": false }));
    }
}

/// Capture before queueing an IPC task. A later disarm, stop, reconnect or
/// configuration change invalidates the pending request.
pub struct PedalRequest {
    armed: bool,
    generation: u64,
    epoch: u64,
}

impl PedalRequest {
    pub fn capture(ctx: &ServiceContext, armed: bool) -> ServiceResult<Self> {
        let epoch = ctx.session_epoch.load(Ordering::Acquire);
        let generation = ctx
            .galvo_io
            .lock()
            .map_err(|_| ServiceError::internal("Galvo IO unavailable."))?
            .arm_generation;
        Ok(Self {
            armed,
            generation,
            epoch,
        })
    }

    pub fn apply(self, ctx: &Arc<ServiceContext>) -> ServiceResult<bool> {
        let Self {
            armed,
            generation,
            epoch,
        } = self;
        if !armed {
            disarm(ctx, false);
            // Keep the safety monitor running independently of pedal arming.
            ensure_monitor_if_stop_configured(ctx);
            return Ok(false);
        }
        let profile = super::machine::active_profile(ctx)?;
        let Some(galvo) = profile.galvo.as_ref() else {
            return Err(ServiceError::invalid_state(
                "Foot pedal arming requires a galvo machine profile.",
            ));
        };
        if galvo.io.start_input_bit.is_none() {
            return Err(ServiceError::invalid_state(
                "Configure a foot pedal start input pin in Device Settings before arming.",
            ));
        }
        if crate::bsl_runtime::e3_layout_only(&profile) {
            return Err(ServiceError::invalid_state(
                crate::bsl_runtime::E3_LAYOUT_ONLY,
            ));
        }
        // Resolve catalog metadata without holding the session lock needed by Stop.
        let bsl_supported = profile.firmware_type.eq_ignore_ascii_case("bsl")
            && crate::bsl_runtime::marking_profile_supported(&profile);
        {
            let session = ctx
                .session
                .lock()
                .map_err(|e| ServiceError::internal(format!("Failed to lock session: {e}")))?;
            let Some(board @ (MachineSessionHandle::Jcz(_) | MachineSessionHandle::Bsl(_))) =
                session.as_ref()
            else {
                return Err(ServiceError::invalid_state(
                    "Connect to a galvo laser before arming the foot pedal.",
                ));
            };
            if let MachineSessionHandle::Bsl(bsl) = board {
                bsl.require_supported_profile()?;
                if !bsl_supported {
                    return Err(ServiceError::invalid_state(
                        crate::bsl_runtime::NEEDS_OWN_SETTINGS,
                    ));
                }
                super::profiles::validate_bsl_inputs(&galvo.io)?;
            }
            if board.session_state() != SessionState::Ready
                || ctx.shutting_down.load(Ordering::Acquire)
            {
                return Err(ServiceError::invalid_state(
                    "The galvo laser must be idle before arming the foot pedal.",
                ));
            }
            let mut rt = ctx
                .galvo_io
                .lock()
                .map_err(|_| ServiceError::internal("Galvo IO unavailable."))?;
            if generation != rt.arm_generation || epoch != ctx.session_epoch.load(Ordering::Acquire)
            {
                return Ok(false);
            }
            rt.arm_generation = rt.arm_generation.wrapping_add(1);
            rt.armed = true;
            rt.state_machine = GalvoIoStateMachine::new(galvo.io, galvo.cover_check_disabled);
            ctx.emit_event("galvo.io.foot_pedal_armed", json!({ "armed": true }));
        }
        ensure_galvo_io_monitor(ctx);
        Ok(ctx.galvo_io.lock().is_ok_and(|rt| rt.armed))
    }
}

/// Arm or disarm foot-pedal triggering for the active galvo session.
pub fn set_galvo_foot_pedal_armed(ctx: &Arc<ServiceContext>, armed: bool) -> ServiceResult<bool> {
    PedalRequest::capture(ctx, armed)?.apply(ctx)
}

/// Check JCZ hardware stop and door interlock inputs before starting a job.
/// Sends no USB commands when neither `stop_input_bit` nor `door_input_bit` is
/// configured, keeping unconfigured setups untouched.
pub fn check_jcz_start_interlocks(
    session: &mut JczRuntimeSession,
    profile: &MachineProfile,
) -> Result<(), String> {
    let Some(galvo) = profile.galvo.as_ref() else {
        return Ok(());
    };
    let io = galvo.io;
    let check_door = !galvo.cover_check_disabled && io.door_input_bit.is_some();
    let check_stop = io.stop_input_bit.is_some();
    if !check_door && !check_stop {
        return Ok(());
    }
    let mask = u32::from(session.read_ports()?);
    if let Some(bit) = io.stop_input_bit
        && is_bit_active(mask, bit, io.stop_active_high)
    {
        let level = if io.stop_active_high { "high" } else { "low" };
        return Err(format!(
            "[galvo_io_stop_active] Hardware stop input is active on IN{} (active {level}). Release the stop switch before starting.",
            bit + 1
        ));
    }
    if check_door
        && let Some(bit) = io.door_input_bit
        && is_bit_active(mask, bit, io.door_active_high)
    {
        let level = if io.door_active_high { "high" } else { "low" };
        return Err(format!(
            "[galvo_io_door_open] Door alarm active on IN{} (active {level}). Close the safety door before starting.",
            bit + 1
        ));
    }
    Ok(())
}

/// Check JCZ hardware stop and door interlock inputs during a running job tick.
/// Returns `Some((event_type, message))` if a safety interlock tripped and the
/// job must halt immediately. `is_marking` enables the door interlock check
/// (framing still checks `stop_input_bit` while allowing door-open alignment).
pub fn check_jcz_running_interlocks(
    session: &mut JczRuntimeSession,
    is_marking: bool,
) -> Option<(&'static str, String)> {
    let settings = session.settings();
    let io = settings.io;
    let check_door = is_marking && !settings.cover_check_disabled && io.door_input_bit.is_some();
    let check_stop = io.stop_input_bit.is_some();
    if !check_door && !check_stop {
        return None;
    }
    let mask = match session.read_ports() {
        Ok(bits) => u32::from(bits),
        Err(error) => {
            return Some((
                "galvo.io.door_interlock_triggered",
                format!("[galvo_io_read_failed] Safety input check failed during marking: {error}"),
            ));
        }
    };
    if let Some(bit) = io.stop_input_bit
        && is_bit_active(mask, bit, io.stop_active_high)
    {
        return Some((
            "galvo.io.stop_triggered",
            format!(
                "[galvo_io_stop_active] Hardware stop input triggered on IN{}.",
                bit + 1
            ),
        ));
    }
    if check_door
        && let Some(bit) = io.door_input_bit
        && is_bit_active(mask, bit, io.door_active_high)
    {
        return Some((
            "galvo.io.door_interlock_triggered",
            format!(
                "[galvo_io_door_open] Safety door opened on IN{} during marking.",
                bit + 1
            ),
        ));
    }
    None
}

/// Execute one synchronous poll of the connected galvo controller's external IO.
/// Used by the background monitor loop and directly by deterministic tests.
pub fn poll_galvo_io_once(ctx: &ServiceContext) -> ServiceResult<Option<GalvoIoTransitions>> {
    clear_done_pulse_if_due(ctx);
    let epoch = ctx.session_epoch.load(Ordering::Acquire);
    let arm_generation = ctx
        .galvo_io
        .lock()
        .map_err(|_| ServiceError::internal("Galvo IO unavailable."))?
        .arm_generation;
    let profile = super::machine::active_profile(ctx)?;
    let Some(galvo) = profile.galvo.as_ref() else {
        return Ok(None);
    };
    let io = galvo.io;
    if profile.firmware_type.eq_ignore_ascii_case("bsl") {
        super::profiles::validate_bsl_inputs(&io)?;
    }
    let door_disabled = galvo.cover_check_disabled;
    let (armed, detecting) = {
        let mut rt = ctx
            .galvo_io
            .lock()
            .map_err(|e| ServiceError::internal(format!("Failed to lock galvo_io: {e}")))?;
        // A concurrent IO edit may already have installed new safety inputs.
        // Never overwrite them with a snapshot from before the edit.
        if rt.arm_generation != arm_generation || ctx.session_epoch.load(Ordering::Acquire) != epoch
        {
            return Ok(None);
        }
        if rt.state_machine.config() != io
            || rt.state_machine.door_check_disabled() != door_disabled
        {
            rt.state_machine = GalvoIoStateMachine::new(io, door_disabled);
        }
        (rt.armed, rt.detecting_pin)
    };
    if detecting {
        return Ok(None);
    }
    if !armed && io.stop_input_bit.is_none() && io.door_input_bit.is_none() {
        return Ok(None);
    }

    let job_active = ctx
        .job
        .try_lock()
        .map(|guard| guard.is_some())
        .unwrap_or(true);

    let (input_mask, session_ready) = {
        let Ok(mut session_guard) = ctx.session.try_lock() else {
            return Ok(None);
        };
        if let Some(board) = session_guard.as_ref()
            && matches!(
                board.session_state(),
                SessionState::Alarm | SessionState::Error
            )
        {
            if armed {
                disarm_foot_pedal(ctx);
            }
            return Ok(None);
        }
        match session_guard.as_mut() {
            Some(MachineSessionHandle::Jcz(jcz)) => {
                let state = jcz.session_state();
                if !matches!(
                    state,
                    SessionState::Ready | SessionState::Running | SessionState::Paused
                ) {
                    return Ok(None);
                }
                let mask = u32::from(jcz.read_ports().map_err(ServiceError::machine)?);
                (mask, state == SessionState::Ready)
            }
            Some(MachineSessionHandle::Bsl(bsl)) => {
                if armed && bsl.require_supported_profile().is_err() {
                    disarm(ctx, false);
                    // BSL does not support generic stop or door monitoring.
                    return Ok(None);
                }
                let Some(mask) = bsl.poll_io_inputs().map_err(ServiceError::machine)? else {
                    return Ok(None);
                };
                (mask, true)
            }
            _ => return Ok(None),
        }
    };

    let can_accept_start = armed && !job_active && session_ready;
    let transitions = {
        let mut rt = ctx
            .galvo_io
            .lock()
            .map_err(|e| ServiceError::internal(format!("Failed to lock galvo_io: {e}")))?;
        if ctx.session_epoch.load(Ordering::Acquire) != epoch
            || io != rt.state_machine.config()
            || door_disabled != rt.state_machine.door_check_disabled()
        {
            return Ok(None);
        }
        let armed = can_accept_start && rt.armed && arm_generation == rt.arm_generation;
        let t = rt.state_machine.update(input_mask, armed);
        if t.stop_triggered {
            rt.armed = false;
        }
        // Publish while still holding the IO lock so a disarm event cannot
        // overtake an earlier trigger.
        if t.start_triggered
            && let Some(bit) = io.start_input_bit
        {
            ctx.emit_event(
                "galvo.io.foot_pedal_triggered",
                json!({
                    "input_bit": bit,
                    "arm_generation":arm_generation,
                    "session_epoch": epoch,
                }),
            );
        }

        t
    };

    if transitions.stop_triggered {
        if let Some(bit) = io.stop_input_bit {
            ctx.emit_event(
                "galvo.io.stop_triggered",
                json!({ "input_bit": bit, "active_high": io.stop_active_high }),
            );
        }
        ctx.emit_event("galvo.io.foot_pedal_armed", json!({ "armed": false }));
        let _ = super::machine::emergency_stop(ctx);
        // This sample has already advanced the door latch. Publish both
        // changes when the door and hardware stop switch together.
    }

    if transitions.door_alarm_changed
        && let Some(bit) = io.door_input_bit
    {
        ctx.emit_event(
            "galvo.io.door_state",
            json!({
                "input_bit": bit,
                "alarm_active": transitions.door_alarm_active,
            }),
        );
    }

    Ok(Some(transitions))
}

/// Seed the state machine before starting a monitor on a fresh connection.
/// The worker checks the configured inputs before its very first poll.
pub fn ensure_monitor_if_stop_configured(ctx: &Arc<ServiceContext>) {
    let _edit = ctx.lock_settings_edits();
    if let Ok(profile) = super::machine::active_profile(ctx)
        && let Some(galvo) = profile.galvo
        && (galvo.io.stop_input_bit.is_some() || galvo.io.door_input_bit.is_some())
    {
        if ctx.galvo_io.lock().is_ok_and(|rt| {
            rt.state_machine.config() != galvo.io
                || rt.state_machine.door_check_disabled() != galvo.cover_check_disabled
        }) {
            sync_io_config(ctx, galvo.io, galvo.cover_check_disabled);
        }
        ensure_galvo_io_monitor(ctx);
    }
}

/// Retire while holding both locks in session -> IO order. An arming, config
/// or connection change cannot observe a retiring worker as still running.
fn monitor_needed(ctx: &ServiceContext) -> bool {
    let session = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
    let rt = ctx.galvo_io.lock().unwrap_or_else(|e| e.into_inner());
    let io = rt.state_machine.config();
    // A failed shutdown retains the session. Watch the switches until
    // disconnect actually removes it, even during a close attempt.
    if matches!(
        session.as_ref(),
        Some(MachineSessionHandle::Jcz(_) | MachineSessionHandle::Bsl(_))
    ) && (rt.armed || io.stop_input_bit.is_some() || io.door_input_bit.is_some())
    {
        return true;
    }
    ctx.galvo_io_monitor_running.store(false, Ordering::Release);
    false
}

pub fn ensure_galvo_io_monitor(ctx: &Arc<ServiceContext>) {
    if ctx
        .galvo_io_monitor_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let weak = Arc::downgrade(ctx);
    let spawned = std::thread::Builder::new()
        .name("galvo-io-monitor".into())
        .spawn(move || {
            while let Some(ctx) = weak.upgrade() {
                if !monitor_needed(&ctx) {
                    break;
                }
                if let Err(err) = poll_galvo_io_once(&ctx) {
                    tracing::warn!(error = %err, "Galvo IO poll failed");
                    disarm_foot_pedal(&ctx);
                }
                drop(ctx);
                std::thread::sleep(MONITOR_POLL_INTERVAL);
            }
        });
    if let Err(err) = spawned {
        ctx.galvo_io_monitor_running.store(false, Ordering::Release);
        disarm_foot_pedal(ctx);
        tracing::error!(error = %err, "Could not start galvo IO monitor");
    }
}

fn write_galvo_output_bit(
    session: &mut Option<MachineSessionHandle>,
    bit: u8,
    high: bool,
) -> ServiceResult<bool> {
    match session.as_mut() {
        Some(MachineSessionHandle::Jcz(jcz)) => {
            if jcz.session_state() != SessionState::Ready {
                return Ok(false);
            }
            jcz.set_output_bit(bit, high)
                .map_err(ServiceError::machine)?;
            Ok(true)
        }
        Some(MachineSessionHandle::Bsl(bsl)) => bsl
            .write_output_bit(bit, high)
            .map_err(ServiceError::machine),
        _ => Ok(false),
    }
}

/// Called under job and session locks before a new launch can be admitted.
/// Always acquire the IO state after the session, including in the timer.
pub(super) fn begin_done_pulse(
    ctx: &ServiceContext,
    session: &mut Option<MachineSessionHandle>,
    generation: u64,
) {
    let io = match session.as_ref() {
        Some(MachineSessionHandle::Jcz(jcz)) => jcz.settings().io,
        Some(MachineSessionHandle::Bsl(bsl)) => {
            // Only gate new pulses. Clearing a previously asserted output
            // must remain possible after a profile change.
            if bsl.require_supported_profile().is_err() {
                return;
            }
            bsl.completion_io
        }
        _ => return,
    };
    let Some(bit) = io.done_output_bit else {
        return;
    };
    let Ok(mut rt) = ctx.galvo_io.lock() else {
        return;
    };
    if ctx.shutting_down.load(Ordering::Acquire)
        || generation != ctx.emergency_stop_generation.load(Ordering::Acquire)
        || rt.pending_done_pulse.is_some()
    {
        return;
    }
    // An ambiguous write can still have reached the device. Retain the
    // obligation to restore inactive even on transport error.
    let result = write_galvo_output_bit(session, bit, io.done_active_high);
    if matches!(result, Ok(false)) {
        return;
    }
    rt.pending_done_pulse = Some(PendingDonePulse {
        bit,
        active_high: io.done_active_high,
        ends_at: Instant::now() + Duration::from_millis(u64::from(io.done_pulse_ms)),
        session_epoch: ctx.session_epoch.load(Ordering::Acquire),
        estop_gen: generation,
    });
    drop(rt);
    match result {
        Ok(_) => ctx.emit_event(
            "galvo.io.done_pulse",
            json!({"output_bit":bit,"active_high":io.done_active_high,"pulse_ms":io.done_pulse_ms}),
        ),
        Err(e) => tracing::warn!(error=%e,"Galvo done output assertion unconfirmed"),
    }
}

/// Stop writes the complete inactive mask on JCZ, including in Recovery.
/// A dropped transport also ends its timer, but cannot confirm a reset.
pub(super) fn finish_done_tracking(ctx: &ServiceContext, confirmed: bool) {
    let mut rt = ctx
        .galvo_io
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if rt.pending_done_pulse.take().is_some() && !confirmed {
        tracing::warn!("Connection dropped before the completion output reset was confirmed");
    }
}

/// Keep the pending state across busy responses or failed writes. Never
/// send an old session's bit number to its replacement.
pub(super) fn clear_done_locked(
    ctx: &ServiceContext,
    session: &mut Option<MachineSessionHandle>,
    force: bool,
) -> ServiceResult<bool> {
    let mut rt = ctx
        .galvo_io
        .lock()
        .map_err(|_| ServiceError::internal("Galvo IO state unavailable"))?;
    let Some(p) = rt.pending_done_pulse else {
        return Ok(false);
    };
    if p.session_epoch != ctx.session_epoch.load(Ordering::Acquire) {
        rt.pending_done_pulse = None;
        tracing::warn!("Galvo connection changed before completion output reset could be verified");
        return Ok(false);
    }
    if !force
        && !ctx.shutting_down.load(Ordering::Acquire)
        && p.estop_gen == ctx.emergency_stop_generation.load(Ordering::Acquire)
        && Instant::now() < p.ends_at
    {
        return Ok(false);
    }
    if !write_galvo_output_bit(session, p.bit, !p.active_high)? {
        return Err(ServiceError::busy(
            "Galvo completion output reset is still pending.",
        ));
    }
    rt.pending_done_pulse = None;
    Ok(true)
}

pub fn clear_done_pulse_if_due(ctx: &ServiceContext) -> bool {
    if ctx
        .galvo_io
        .lock()
        .is_ok_and(|rt| rt.pending_done_pulse.is_none())
    {
        return false;
    }
    let Ok(mut session) = ctx.session.lock() else {
        return false;
    };
    match clear_done_locked(ctx, &mut session, false) {
        Ok(cleared) => cleared,
        Err(e) => {
            tracing::warn!(error=%e,"Galvo completion output reset failed");
            false
        }
    }
}

pub(super) fn require_done_inactive(ctx: &ServiceContext) -> ServiceResult<()> {
    if ctx
        .galvo_io
        .lock()
        .map_err(|_| ServiceError::internal("Galvo IO state unavailable"))?
        .pending_done_pulse
        .is_some()
    {
        clear_done_pulse_if_due(ctx);
        if ctx
            .galvo_io
            .lock()
            .map_err(|_| ServiceError::internal("Galvo IO state unavailable"))?
            .pending_done_pulse
            .is_some()
        {
            return Err(ServiceError::busy(
                "Wait for the galvo job-complete output to return to its inactive level.",
            ));
        }
    }
    Ok(())
}

pub fn spawn_done_pulse_clear_if_pending(ctx: &Arc<ServiceContext>) {
    let Some(pending) = ctx
        .galvo_io
        .lock()
        .ok()
        .and_then(|rt| rt.pending_done_pulse)
    else {
        return;
    };
    let weak = Arc::downgrade(ctx);
    let result = std::thread::Builder::new()
        .name("galvo-done-pulse-clear".into())
        .spawn(move || {
            while let Some(ctx) = weak.upgrade() {
                let Some(p) = ctx
                    .galvo_io
                    .lock()
                    .ok()
                    .and_then(|rt| rt.pending_done_pulse)
                else {
                    return;
                };
                if p.session_epoch != pending.session_epoch {
                    return;
                }
                if p.ends_at <= Instant::now()
                    || ctx.shutting_down.load(Ordering::Acquire)
                    || ctx.emergency_stop_generation.load(Ordering::Acquire) != p.estop_gen
                {
                    if clear_done_pulse_if_due(&ctx) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        });
    if result.is_err() {
        disarm_foot_pedal(ctx);
        clear_done_pulse_if_due(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io_cfg() -> GalvoIoConfig {
        GalvoIoConfig {
            start_input_bit: Some(1),
            start_active_high: true,
            require_full_pulse: false,
            stop_input_bit: Some(2),
            stop_active_high: true,
            door_input_bit: Some(3),
            door_active_high: false, // active-low door alarm (0 = open/alarm, 1 = closed/safe)
            done_output_bit: Some(4),
            done_active_high: true,
            done_pulse_ms: 200,
        }
    }

    #[test]
    fn status_only_bsl_rejects_pedal_arming_and_drops_an_existing_arm_on_profile_change() {
        use crate::bsl_runtime::{BslStatusSession, NEEDS_OWN_SETTINGS};
        use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
        for (sources, preset_id) in [
            (vec![], None),
            (vec![GalvoSource::default()], Some("commarker_cox")),
        ] {
            let profile = MachineProfile {
                firmware_type: "bsl".into(),
                preset_id: preset_id.map(str::to_owned),
                galvo: Some(GalvoProfileSettings {
                    sources,
                    io: GalvoIoConfig {
                        start_input_bit: Some(1),
                        done_output_bit: Some(4),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                ..Default::default()
            };
            let ctx = Arc::new(ServiceContext::with_settings(beambench_core::AppSettings {
                active_profile_id: Some(profile.id),
                machine_profiles: vec![profile],
                ..Default::default()
            }));
            // A previously armed fiber session can still have old capabilities
            // when the profile changes, before the refresh reaches the board.
            let mut session = BslStatusSession::idle_for_test();
            session.marking_sources_supported = true;
            session.lens_maps = true;
            *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Bsl(session));
            assert_eq!(
                set_galvo_foot_pedal_armed(&ctx, true).unwrap_err().message,
                NEEDS_OWN_SETTINGS
            );
            ctx.galvo_io.lock().unwrap().armed = true;
            crate::ops::machine::refresh_bsl_session(&ctx);
            assert!(!ctx.galvo_io.lock().unwrap().armed);
            assert_eq!(
                set_galvo_foot_pedal_armed(&ctx, true).unwrap_err().message,
                NEEDS_OWN_SETTINGS
            );
            assert!(!set_galvo_foot_pedal_armed(&ctx, false).unwrap());
            begin_done_pulse(
                &ctx,
                &mut ctx.session.lock().unwrap(),
                ctx.emergency_stop_generation.load(Ordering::Acquire),
            );
            assert!(ctx.galvo_io.lock().unwrap().pending_done_pulse.is_none());
            // A stale arm must not cause the monitor to access the board.
            ctx.galvo_io.lock().unwrap().armed = true;
            assert!(poll_galvo_io_once(&ctx).unwrap().is_none());
            assert!(!ctx.galvo_io.lock().unwrap().armed);
        }
    }

    #[test]
    fn rising_edge_mode_ignores_initial_held_pedal_and_fires_once_per_press() {
        let mut sm = GalvoIoStateMachine::new(io_cfg(), false);
        let door_closed = 1u32 << 3;

        // First sample with pedal ALREADY held down: must NOT fire spuriously.
        let t0 = sm.update(door_closed | (1 << 1), true);
        assert!(!t0.start_triggered);
        assert!(!t0.stop_triggered);
        assert!(!t0.door_alarm_active);

        // Release pedal.
        let t1 = sm.update(door_closed, true);
        assert!(!t1.start_triggered);

        // Press pedal -> triggers immediately on edge.
        let t2 = sm.update(door_closed | (1 << 1), true);
        assert!(t2.start_triggered);

        // Holding pedal down does not re-trigger.
        let t3 = sm.update(door_closed | (1 << 1), true);
        assert!(!t3.start_triggered);

        // Disarmed press does not trigger.
        assert!(!sm.update(door_closed, false).start_triggered);
        assert!(!sm.update(door_closed | (1 << 1), false).start_triggered);
    }

    #[test]
    fn active_low_full_pulse_mode_triggers_only_on_press_then_release() {
        let cfg = GalvoIoConfig {
            start_input_bit: Some(5),
            start_active_high: false, // active-low: bit=0 means pressed, bit=1 means released
            require_full_pulse: true,
            ..GalvoIoConfig::default()
        };
        let mut sm = GalvoIoStateMachine::new(cfg, false);
        let released = 1u32 << 5;
        let pressed = 0u32;

        // Baseline: released.
        assert!(!sm.update(released, true).start_triggered);
        // Press (1 -> 0): must NOT trigger yet when require_full_pulse is true.
        assert!(!sm.update(pressed, true).start_triggered);
        // Still held: still must NOT trigger.
        assert!(!sm.update(pressed, true).start_triggered);
        // Release (0 -> 1): completes the full pulse and triggers!
        assert!(sm.update(released, true).start_triggered);
        // Staying released does not re-trigger.
        assert!(!sm.update(released, true).start_triggered);
    }

    #[test]
    fn stop_and_door_interlocks_suppress_start_and_clear_full_pulse_latch() {
        let mut cfg = io_cfg();
        cfg.require_full_pulse = true;
        let mut sm = GalvoIoStateMachine::new(cfg, false);
        let safe_idle = 1u32 << 3; // door closed (high)

        assert!(!sm.update(safe_idle, true).start_triggered);
        // Operator presses pedal.
        assert!(!sm.update(safe_idle | (1 << 1), true).start_triggered);
        // Door opens while pedal is held -> alarm active, latch cleared.
        let door_open = sm.update(1 << 1, true);
        assert!(door_open.door_alarm_active);
        assert!(door_open.door_alarm_changed);
        assert!(!door_open.start_triggered);
        // Door closes and pedal releases -> cleared latch must NOT fire!
        let released = sm.update(safe_idle, true);
        assert!(!released.door_alarm_active);
        assert!(released.door_alarm_changed);
        assert!(!released.start_triggered);

        // Hardware stop active on first sample triggers immediately (fail-closed).
        let mut sm2 = GalvoIoStateMachine::new(cfg, false);
        let t = sm2.update(safe_idle | (1 << 2), true);
        assert!(t.stop_active);
        assert!(t.stop_triggered);
        assert!(!t.start_triggered);
    }

    #[test]
    fn door_check_disabled_allows_start_even_when_door_pin_is_open() {
        let cfg = io_cfg();
        let mut sm = GalvoIoStateMachine::new(cfg, true);
        // Door bit 3 is low (alarm), but door_check_disabled is true.
        assert!(!sm.update(0, true).door_alarm_active);
        let pressed = sm.update(1 << 1, true);
        assert!(!pressed.door_alarm_active);
        assert!(pressed.start_triggered);
    }

    #[test]
    fn detect_input_pin_identifies_active_high_and_active_low_transitions() {
        // Active-high: bit 4 rises 0 -> 1.
        let mut samples = [0x0000_u32, 0x0000, 0x0010].into_iter();
        let detected = detect_input_pin_with(
            || Ok(samples.next().unwrap_or(0x0010)),
            Duration::from_secs(1),
            Duration::ZERO,
            || false,
        )
        .unwrap();
        assert_eq!(detected.bit, 4);
        assert!(detected.active_high);
        assert_eq!(detected.baseline_mask, 0x0000);
        assert_eq!(detected.triggered_mask, 0x0010);

        // Active-low: bit 7 drops 1 -> 0.
        let mut samples = [0xFFFF_u32, 0xFFFF, 0xFFFF ^ (1 << 7)].into_iter();
        let detected = detect_input_pin_with(
            || Ok(samples.next().unwrap_or(0xFFFF ^ (1 << 7))),
            Duration::from_secs(1),
            Duration::ZERO,
            || false,
        )
        .unwrap();
        assert_eq!(detected.bit, 7);
        assert!(!detected.active_high);
    }

    #[test]
    fn detect_input_pin_rejects_multi_bit_timeout_and_cancellation() {
        let mut multi = [0u32, 0b1100].into_iter();
        let err = detect_input_pin_with(
            || Ok(multi.next().unwrap_or(0b1100)),
            Duration::from_secs(1),
            Duration::ZERO,
            || false,
        )
        .unwrap_err();
        assert!(err.message.contains("[galvo_io_detect_multiple]"));

        let err = detect_input_pin_with(|| Ok(0u32), Duration::ZERO, Duration::ZERO, || false)
            .unwrap_err();
        assert!(err.message.contains("[galvo_io_detect_timeout]"));

        let err =
            detect_input_pin_with(|| Ok(0u32), Duration::from_secs(1), Duration::ZERO, || true)
                .unwrap_err();
        assert!(err.message.contains("[galvo_io_detect_cancelled]"));
    }
}
