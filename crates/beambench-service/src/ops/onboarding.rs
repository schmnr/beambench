//! Unsupported laser onboarding: read-only hardware snapshots, safe serial
//! probing, remembered lasers, and compact onboarding report entries.

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use beambench_common::feedback::{DiagnosticLogEntry, scrub_string};
use beambench_common::machine::ControllerModel;
use beambench_common::onboarding::{
    HardwareDiff, HardwareSnapshot, LaserFingerprint, LaserRecordingSummary,
    MAX_ONBOARDING_PROBE_REPLY_BYTES, ObservedCameraDevice, ObservedNetworkInterface,
    ObservedSerialPort, ObservedUsbDevice, ObservedUsbInterface, OnboardingDossierInput,
    OnboardingProbeStep, OnboardingTier, OnboardingTriageResult, ParsedGrblSettings, ProbeOutcome,
    RememberedLaser,
};
use beambench_discovery::hardware_snapshot::{
    classify_hardware_diff, diff_snapshots, filter_diff_excluding, is_generic_usb_serial_bridge,
    sanitize_device_string,
};
use beambench_serial::{RealSerialTransport, SerialError, SerialTransport, list_available_ports};
use chrono::Utc;
use nusb::MaybeFuture;
use serde_json::json;
use uuid::Uuid;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::persist;

pub const ONBOARDING_LOG_TARGET: &str = "machine_onboarding";
pub const MAX_ONBOARDING_LOG_ENTRIES: usize = 24;
/// Bound each compact JSON log message so it stays safely under the site's
/// per-entry `recent_logs[i].message` cap.
const MAX_ONBOARDING_LOG_MESSAGE_CHARS: usize = 1600;
const SAFE_PROBE_BAUDS: &[u32] = &[
    115_200, 250_000, 921_600, 460_800, 230_400, 57_600, 38_400, 19_200, 9_600,
];
const MARLIN_FALLBACK_BAUDS: &[u32] = &[250_000, 115_200];
const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_millis(350);
const TOTAL_PROBE_BUDGET: Duration = Duration::from_secs(12);

/// Read-only hardware enumerator for before/after onboarding snapshots.
/// Implementations must never open a USB device, claim an interface, open a
/// camera stream, or send bytes to any hardware endpoint.
pub trait HardwareEnumerator {
    fn snapshot(&self) -> HardwareSnapshot;
}

/// Real OS-backed read-only hardware enumerator.
pub struct SystemEnumerator;

impl HardwareEnumerator for SystemEnumerator {
    fn snapshot(&self) -> HardwareSnapshot {
        HardwareSnapshot {
            taken_at: Utc::now().to_rfc3339(),
            usb_devices: enumerate_usb_devices(),
            serial_ports: enumerate_serial_ports(),
            cameras: enumerate_cameras(),
            network_interfaces: enumerate_network_interfaces(),
        }
    }
}

/// Deterministic test enumerator that returns canned snapshots in order.
#[cfg(test)]
pub struct FixedEnumerator {
    snapshots: std::sync::Mutex<std::collections::VecDeque<HardwareSnapshot>>,
}

#[cfg(test)]
impl FixedEnumerator {
    pub fn new(snapshots: impl IntoIterator<Item = HardwareSnapshot>) -> Self {
        Self {
            snapshots: std::sync::Mutex::new(snapshots.into_iter().collect()),
        }
    }
}

#[cfg(test)]
impl HardwareEnumerator for FixedEnumerator {
    fn snapshot(&self) -> HardwareSnapshot {
        self.snapshots
            .lock()
            .expect("fixed enumerator lock")
            .pop_front()
            .unwrap_or_default()
    }
}

/// Abstraction over opening a serial port for the safe probe so unit tests can
/// inject mock transports and verify DTR is never toggled.
pub trait SerialProbeOpener {
    fn open(&self, port_name: &str, baud: u32) -> Result<Box<dyn SerialTransport>, SerialError>;
}

struct RealSerialProbeOpener;

impl SerialProbeOpener for RealSerialProbeOpener {
    fn open(&self, port_name: &str, baud: u32) -> Result<Box<dyn SerialTransport>, SerialError> {
        let mut transport = RealSerialTransport::new_without_dtr(port_name, baud);
        transport.open()?;
        Ok(Box::new(transport))
    }
}

#[derive(Debug, Clone, Default)]
pub struct OnboardingSessionState {
    pub before: Option<HardwareSnapshot>,
    pub after: Option<HardwareSnapshot>,
    pub raw_diff: Option<HardwareDiff>,
    pub triage: Option<OnboardingTriageResult>,
    pub excluded_item_keys: HashSet<String>,
    pub probed_port: Option<String>,
    pub staged_dossier: Option<OnboardingDossierInput>,
    pub recordings: Vec<LaserRecordingSummary>,
}

fn lock_err(name: &str, err: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {err}"))
}

fn ensure_no_active_job(ctx: &ServiceContext) -> ServiceResult<()> {
    let has_job = ctx.job.lock().map_err(|e| lock_err("job", e))?.is_some();
    if has_job || ctx.job_tick_loop_running.load(Ordering::Relaxed) {
        return Err(ServiceError::machine(
            "[onboarding_job_active] Finish or stop the running job before scanning or probing.",
        ));
    }
    Ok(())
}

/// Capture the "before" snapshot (with the laser unplugged or switched off).
/// Returns the total count of currently attached devices seen.
pub fn capture_baseline(ctx: &ServiceContext) -> ServiceResult<usize> {
    capture_baseline_with(ctx, &SystemEnumerator)
}

pub fn capture_baseline_with(
    ctx: &ServiceContext,
    enumerator: &dyn HardwareEnumerator,
) -> ServiceResult<usize> {
    ensure_no_active_job(ctx)?;
    let snapshot = enumerator.snapshot();
    let count = snapshot.total_count();
    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    *guard = Some(OnboardingSessionState {
        before: Some(snapshot),
        ..Default::default()
    });
    Ok(count)
}

/// Capture the "after" snapshot (with the laser plugged in and switched on),
/// compute the diff, and return the initial triage result.
pub fn capture_attached_and_triage(ctx: &ServiceContext) -> ServiceResult<OnboardingTriageResult> {
    capture_attached_and_triage_with(ctx, &SystemEnumerator)
}

pub fn capture_attached_and_triage_with(
    ctx: &ServiceContext,
    enumerator: &dyn HardwareEnumerator,
) -> ServiceResult<OnboardingTriageResult> {
    ensure_no_active_job(ctx)?;
    let before = {
        let guard = ctx
            .onboarding_session
            .lock()
            .map_err(|e| lock_err("onboarding_session", e))?;
        guard
            .as_ref()
            .and_then(|session| session.before.clone())
            .ok_or_else(|| {
                ServiceError::invalid_input(
                    "[onboarding_no_baseline] Run the first scan with the laser unplugged before scanning again.",
                )
            })?
    };

    let after = enumerator.snapshot();
    let raw_diff = diff_snapshots(&before, &after);
    let mut triage = classify_hardware_diff(&raw_diff);
    enrich_platform_driver_warnings(&mut triage);

    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard.get_or_insert_with(OnboardingSessionState::default);
    session.after = Some(after);
    session.raw_diff = Some(raw_diff);
    session.excluded_item_keys.clear();
    session.probed_port = None;
    session.triage = Some(triage.clone());
    Ok(triage)
}

/// Update which newly detected devices are excluded (unticked on the Found
/// screen), recomputing triage and the laser fingerprint.
pub fn set_excluded_devices(
    ctx: &ServiceContext,
    excluded_item_keys: Vec<String>,
) -> ServiceResult<OnboardingTriageResult> {
    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard.as_mut().ok_or_else(|| {
        ServiceError::invalid_input("[onboarding_no_baseline] No onboarding scan is active.")
    })?;
    let raw_diff = session.raw_diff.as_ref().ok_or_else(|| {
        ServiceError::invalid_input("[onboarding_no_baseline] Complete both scans first.")
    })?;

    let excluded: HashSet<String> = excluded_item_keys.into_iter().collect();
    let filtered = filter_diff_excluding(raw_diff, &excluded);
    let mut triage = classify_hardware_diff(&filtered);
    enrich_platform_driver_warnings(&mut triage);

    // Preserve probe results only if the probed serial port is still included.
    if let (Some(probed_port), Some(previous)) = (&session.probed_port, &session.triage)
        && filtered
            .serial_ports
            .iter()
            .any(|port| &port.port_name == probed_port)
        && !previous.probe_transcript.is_empty()
    {
        triage.probe_transcript = previous.probe_transcript.clone();
        triage.parsed_grbl_settings = previous.parsed_grbl_settings.clone();
        if let Some(model) = previous.matched_adapter {
            triage.matched_adapter = Some(model);
            triage.tier = OnboardingTier::KnownProtocol;
            triage.summary_code = "onboarding.triage.known_protocol".to_owned();
        }
        if let (Some(fp), Some(prev_sig)) = (
            triage.fingerprint.as_mut(),
            previous
                .fingerprint
                .as_ref()
                .and_then(|fp| fp.reply_signature.as_ref()),
        ) {
            fp.reply_signature = Some(prev_sig.clone());
        }
    }

    session.excluded_item_keys = excluded;
    session.triage = Some(triage.clone());
    Ok(triage)
}

/// Stage the user's laser dossier in the session so report preview and
/// submission include it without duplicating form fields.
pub fn stage_dossier(ctx: &ServiceContext, dossier: OnboardingDossierInput) -> ServiceResult<()> {
    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard.get_or_insert_with(OnboardingSessionState::default);
    session.staged_dossier = Some(dossier);
    Ok(())
}

/// Run the read-only serial probe on a port that appeared in the hardware diff.
/// Never toggles DTR and never sends motion, laser-on, or settings-write bytes.
pub fn run_safe_probe(
    ctx: &ServiceContext,
    port_name: &str,
) -> ServiceResult<OnboardingTriageResult> {
    run_safe_probe_with(
        ctx,
        port_name,
        &RealSerialProbeOpener,
        DEFAULT_STEP_TIMEOUT,
        TOTAL_PROBE_BUDGET,
    )
}

pub fn run_safe_probe_with(
    ctx: &ServiceContext,
    port_name: &str,
    opener: &dyn SerialProbeOpener,
    step_timeout: Duration,
    total_budget: Duration,
) -> ServiceResult<OnboardingTriageResult> {
    ensure_no_active_job(ctx)?;

    let mut triage = {
        let guard = ctx
            .onboarding_session
            .lock()
            .map_err(|e| lock_err("onboarding_session", e))?;
        let session = guard.as_ref().ok_or_else(|| {
            ServiceError::invalid_input(
                "[onboarding_port_not_in_diff] Run the scan before asking the laser.",
            )
        })?;
        let triage = session.triage.clone().ok_or_else(|| {
            ServiceError::invalid_input(
                "[onboarding_port_not_in_diff] Run the scan before asking the laser.",
            )
        })?;
        if !triage
            .diff
            .serial_ports
            .iter()
            .any(|port| port.port_name == port_name)
        {
            return Err(ServiceError::invalid_input(
                "[onboarding_port_not_in_diff] That serial port was not found in the scan diff.",
            ));
        }
        triage
    };

    let started = Instant::now();
    let mut transcript: Vec<OnboardingProbeStep> = Vec::new();
    let mut matched_adapter: Option<ControllerModel> = None;
    let mut reply_signature: Option<String> = None;
    let mut parsed_grbl_settings: Option<ParsedGrblSettings> = None;
    let mut open_failed_bauds: HashSet<u32> = HashSet::new();

    // Phase 1: non-resetting `?` status query across standard bauds. Only send
    // `$I` and `$$` after `?` confirms a GRBL-responsive stream.
    for &baud in SAFE_PROBE_BAUDS {
        if started.elapsed() >= total_budget {
            break;
        }
        let mut transport = match opener.open(port_name, baud) {
            Ok(transport) => transport,
            Err(err) => {
                open_failed_bauds.insert(baud);
                transcript.push(OnboardingProbeStep {
                    baud,
                    sent: "?".to_owned(),
                    reply_printable: sanitize_device_string(&err.to_string()),
                    reply_hex: String::new(),
                    outcome: ProbeOutcome::OpenFailed,
                });
                continue;
            }
        };

        let status_bytes = send_and_collect(transport.as_mut(), b"?", step_timeout);
        let status_step = classify_probe_reply(baud, "?", &status_bytes, is_grbl_status_or_banner);
        let grbl_responsive = status_step.outcome == ProbeOutcome::Recognized;
        transcript.push(status_step);

        if grbl_responsive {
            let info_bytes = send_and_collect(transport.as_mut(), b"$I\n", step_timeout);
            let info_text = printable_reply(&info_bytes);
            let (model, sig) = identify_grbl_family(&info_text, &printable_reply(&status_bytes));
            transcript.push(classify_probe_reply(baud, "$I", &info_bytes, |text| {
                !text.trim().is_empty()
            }));

            let settings_bytes = send_and_collect(transport.as_mut(), b"$$\n", step_timeout);
            let settings_text = printable_reply(&settings_bytes);
            let parsed = parse_grbl_settings(&settings_text);
            transcript.push(classify_probe_reply(baud, "$$", &settings_bytes, |text| {
                text.contains("$130=") || text.contains("$30=") || text.contains("$32=")
            }));

            matched_adapter = Some(model);
            reply_signature = sig;
            parsed_grbl_settings = parsed;
            let _ = transport.close();
            break;
        }

        let _ = transport.close();
    }

    // Phase 2: fallback `M115` (Marlin / Snapmaker / Smoothieware) only when
    // `?` did not produce a GRBL-responsive stream.
    if matched_adapter.is_none() {
        for &baud in MARLIN_FALLBACK_BAUDS {
            if started.elapsed() >= total_budget || open_failed_bauds.contains(&baud) {
                continue;
            }
            let mut transport = match opener.open(port_name, baud) {
                Ok(transport) => transport,
                Err(err) => {
                    transcript.push(OnboardingProbeStep {
                        baud,
                        sent: "M115".to_owned(),
                        reply_printable: sanitize_device_string(&err.to_string()),
                        reply_hex: String::new(),
                        outcome: ProbeOutcome::OpenFailed,
                    });
                    continue;
                }
            };

            let m115_bytes = send_and_collect(transport.as_mut(), b"M115\n", step_timeout);
            let m115_text = printable_reply(&m115_bytes);
            let identified = identify_m115_firmware(&m115_text);
            let step = classify_probe_reply(baud, "M115", &m115_bytes, |_| identified.is_some());
            transcript.push(step);
            let _ = transport.close();

            if let Some((model, sig)) = identified {
                matched_adapter = Some(model);
                reply_signature = sig;
                break;
            }
        }
    }

    triage.probe_transcript = transcript;
    triage.parsed_grbl_settings = parsed_grbl_settings;
    if let Some(model) = matched_adapter {
        triage.matched_adapter = Some(model);
        triage.tier = OnboardingTier::KnownProtocol;
        triage.summary_code = "onboarding.triage.known_protocol".to_owned();
    } else if triage
        .probe_transcript
        .iter()
        .any(|step| step.outcome == ProbeOutcome::UnrecognizedReply)
    {
        triage.tier = OnboardingTier::UnknownProtocol;
        triage.summary_code = "onboarding.triage.serial_unrecognized".to_owned();
    } else {
        triage.tier = OnboardingTier::UnknownProtocol;
        triage.summary_code = "onboarding.triage.serial_silent".to_owned();
    }
    if let (Some(fp), Some(sig)) = (triage.fingerprint.as_mut(), reply_signature) {
        fp.reply_signature = Some(sig);
    }

    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    if let Some(session) = guard.as_mut() {
        session.probed_port = Some(port_name.to_owned());
        session.triage = Some(triage.clone());
    }

    Ok(triage)
}

pub fn clear_onboarding_session(ctx: &ServiceContext) {
    if let Ok(mut guard) = ctx.onboarding_session.lock() {
        *guard = None;
    }
}

/// Remember a fingerprinted laser locally (updating in place when the same
/// `fingerprint.key` is seen again, regardless of which USB port it moved to).
pub fn remember_laser(
    _ctx: &ServiceContext,
    fingerprint: LaserFingerprint,
    dossier: &OnboardingDossierInput,
    mark_report_sent: bool,
) -> ServiceResult<RememberedLaser> {
    let mut lasers = persist::load_onboarding_lasers();
    let now = Utc::now().to_rfc3339();
    let brand_and_model = dossier.brand_and_model.trim().to_owned();

    let updated = if let Some(existing) = lasers
        .iter_mut()
        .find(|item| item.fingerprint.key == fingerprint.key)
    {
        existing.fingerprint = fingerprint;
        if !brand_and_model.is_empty() {
            existing.brand_and_model = brand_and_model;
        }
        if mark_report_sent {
            existing.last_report_sent = Some(now);
        }
        existing.clone()
    } else {
        let entry = RememberedLaser {
            id: Uuid::new_v4().to_string(),
            fingerprint,
            brand_and_model,
            first_seen: now.clone(),
            last_report_sent: mark_report_sent.then_some(now),
            dismissed_notice_version: None,
            wave_done: 0,
            recordings_sent: Vec::new(),
            steps_passed: Vec::new(),
        };
        lasers.push(entry.clone());
        entry
    };

    persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence)?;
    Ok(updated)
}

pub fn dismiss_laser_notice(
    _ctx: &ServiceContext,
    id: &str,
    app_version: &str,
) -> ServiceResult<()> {
    let mut lasers = persist::load_onboarding_lasers();
    let Some(laser) = lasers.iter_mut().find(|item| item.id == id) else {
        return Err(ServiceError::not_found(format!(
            "Remembered laser '{id}' not found"
        )));
    };
    laser.dismissed_notice_version = Some(app_version.to_owned());
    persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence)?;
    Ok(())
}

pub fn list_remembered_lasers(_ctx: &ServiceContext) -> ServiceResult<Vec<RememberedLaser>> {
    Ok(persist::load_onboarding_lasers())
}

pub fn forget_laser(_ctx: &ServiceContext, id: &str) -> ServiceResult<()> {
    let mut lasers = persist::load_onboarding_lasers();
    let before_len = lasers.len();
    lasers.retain(|item| item.id != id);
    if lasers.len() != before_len {
        persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence)?;
    }
    Ok(())
}

/// Format the active onboarding session and dossier into bounded, scrubbed
/// `DiagnosticLogEntry` lines under target `"machine_onboarding"`.
pub fn format_log_entries(session: &OnboardingSessionState, ts: &str) -> Vec<DiagnosticLogEntry> {
    let mut entries = Vec::new();
    let mut push_json = |value: serde_json::Value| {
        if entries.len() >= MAX_ONBOARDING_LOG_ENTRIES {
            return;
        }
        let raw = serde_json::to_string(&value).unwrap_or_default();
        let scrubbed = scrub_string(&raw);
        let message: String = scrubbed
            .chars()
            .take(MAX_ONBOARDING_LOG_MESSAGE_CHARS)
            .collect();
        entries.push(DiagnosticLogEntry {
            ts: ts.to_owned(),
            level: "info".to_owned(),
            target: ONBOARDING_LOG_TARGET.to_owned(),
            message,
        });
    };

    if let Some(triage) = &session.triage {
        push_json(json!({
            "kind": "triage",
            "tier": triage.tier,
            "summary_code": triage.summary_code,
            "matched_adapter": triage.matched_adapter,
            "driver_warning_code": triage.driver_warning_code,
            "fingerprint": triage.fingerprint,
            "unchanged_count": triage.diff.unchanged_count,
            "parsed_grbl_settings": triage.parsed_grbl_settings,
        }));

        for dev in &triage.diff.usb_devices {
            push_json(json!({
                "kind": "usb",
                "device": dev,
            }));
        }
        for port in &triage.diff.serial_ports {
            push_json(json!({
                "kind": "serial",
                "port": port,
            }));
        }
        for cam in &triage.diff.cameras {
            push_json(json!({
                "kind": "camera",
                "camera": cam,
            }));
        }
        for net in &triage.diff.network_interfaces {
            push_json(json!({
                "kind": "network",
                "interface": net,
            }));
        }
        for step in &triage.probe_transcript {
            // Keep printable + bounded hex so a single step stays well under the log message cap.
            let reply_printable: String = step.reply_printable.chars().take(400).collect();
            let reply_hex: String = step.reply_hex.chars().take(800).collect();
            push_json(json!({
                "kind": "probe_step",
                "baud": step.baud,
                "sent": step.sent,
                "outcome": step.outcome,
                "reply_printable": reply_printable,
                "reply_hex": reply_hex,
            }));
        }
    }

    if let Some(dossier) = &session.staged_dossier {
        let bounded_notes: String = dossier.notes.chars().take(600).collect();
        push_json(json!({
            "kind": "dossier",
            "brand_and_model": dossier.brand_and_model,
            "laser_sources": dossier.laser_sources,
            "motion_kind": dossier.motion_kind,
            "workspace_mm": dossier.workspace_mm,
            "peripherals": dossier.peripherals,
            "manual_url": dossier.manual_url,
            "willing_to_test": dossier.willing_to_test,
            "notes": bounded_notes,
        }));
    }

    entries
}

fn enrich_platform_driver_warnings(triage: &mut OnboardingTriageResult) {
    if triage.driver_warning_code.is_some() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let missing_driver = triage.diff.usb_devices.iter().any(|dev| {
            !dev.is_hub()
                && !dev.is_camera()
                && !is_generic_usb_serial_bridge(dev)
                && dev.driver.as_deref().unwrap_or("").trim().is_empty()
        });
        if missing_driver {
            triage.driver_warning_code =
                Some("onboarding.driver.windows_missing_driver".to_owned());
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = is_generic_usb_serial_bridge;
    }
}

fn send_and_collect(
    transport: &mut dyn SerialTransport,
    payload: &[u8],
    timeout: Duration,
) -> Vec<u8> {
    if transport.write_bytes(payload).is_err() {
        return Vec::new();
    }
    let _ = transport.flush();
    let deadline = Instant::now() + timeout;
    let mut collected = Vec::new();
    let mut last_rx = Instant::now();
    let idle_grace = Duration::from_millis(40).min(timeout / 2);

    while Instant::now() < deadline && collected.len() < MAX_ONBOARDING_PROBE_REPLY_BYTES {
        match transport.read_available() {
            Ok(bytes) if !bytes.is_empty() => {
                let remaining = MAX_ONBOARDING_PROBE_REPLY_BYTES - collected.len();
                collected.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
                last_rx = Instant::now();
            }
            Ok(_) => {
                if !collected.is_empty() && last_rx.elapsed() >= idle_grace {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
    collected
}

fn printable_reply(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            b'\r' => ' ',
            b'\n' => '\n',
            0x20..=0x7e => b as char,
            _ => '.',
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn hex_reply(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_mostly_unreadable(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let printable = bytes
        .iter()
        .filter(|&&b| matches!(b, 0x20..=0x7e | b'\r' | b'\n' | b'\t'))
        .count();
    printable * 2 < bytes.len()
}

fn classify_probe_reply(
    baud: u32,
    sent: &str,
    bytes: &[u8],
    recognized: impl FnOnce(&str) -> bool,
) -> OnboardingProbeStep {
    if bytes.is_empty() {
        return OnboardingProbeStep {
            baud,
            sent: sent.to_owned(),
            reply_printable: String::new(),
            reply_hex: String::new(),
            outcome: ProbeOutcome::Silent,
        };
    }
    let reply_printable = printable_reply(bytes);
    let reply_hex = hex_reply(bytes);
    let outcome = if is_mostly_unreadable(bytes) {
        ProbeOutcome::UnreadableBytes
    } else if recognized(&reply_printable) {
        ProbeOutcome::Recognized
    } else {
        ProbeOutcome::UnrecognizedReply
    };
    OnboardingProbeStep {
        baud,
        sent: sent.to_owned(),
        reply_printable,
        reply_hex,
        outcome,
    }
}

fn is_grbl_status_or_banner(text: &str) -> bool {
    let has_status = text.contains('<') && text.contains('>') && text.contains('|');
    let lower = text.to_ascii_lowercase();
    has_status || lower.contains("grbl ") || lower.contains("fluidnc")
}

fn identify_grbl_family(info: &str, status: &str) -> (ControllerModel, Option<String>) {
    let combined = format!("{info}\n{status}");
    let lower = combined.to_ascii_lowercase();
    let model = if lower.contains("fluidnc") {
        ControllerModel::FluidNc
    } else if lower.contains("grblhal") {
        ControllerModel::GrblHal
    } else {
        ControllerModel::Grbl
    };
    let sig_source = info
        .lines()
        .find(|line| !line.trim().is_empty() && line.trim() != "ok")
        .or_else(|| status.lines().find(|line| !line.trim().is_empty()));
    let signature = sig_source
        .map(sanitize_device_string)
        .filter(|s| !s.is_empty());
    (model, signature)
}

fn identify_m115_firmware(text: &str) -> Option<(ControllerModel, Option<String>)> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("smoothieware") || lower.contains("smoothie") {
        return Some((
            ControllerModel::Smoothieware,
            Some(sanitize_device_string(
                text.lines().next().unwrap_or("Smoothieware"),
            )),
        ));
    }
    if lower.contains("snapmaker") {
        return Some((
            ControllerModel::Snapmaker,
            Some(sanitize_device_string(
                text.lines().next().unwrap_or("Snapmaker"),
            )),
        ));
    }
    if lower.contains("firmware_name:marlin") || lower.contains("firmware_name:") {
        return Some((
            ControllerModel::Marlin,
            Some(sanitize_device_string(
                text.lines().next().unwrap_or("Marlin"),
            )),
        ));
    }
    None
}

fn parse_grbl_settings(text: &str) -> Option<ParsedGrblSettings> {
    let mut parsed = ParsedGrblSettings::default();
    let mut found_any = false;
    for line in text.lines() {
        let trimmed = line.trim();
        let Some((key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let val = raw_val.split_whitespace().next().unwrap_or("").trim();
        match key.trim() {
            "$130" => {
                if let Ok(v) = val.parse::<f64>()
                    && v.is_finite()
                {
                    parsed.travel_x_mm = Some(v);
                    found_any = true;
                }
            }
            "$131" => {
                if let Ok(v) = val.parse::<f64>()
                    && v.is_finite()
                {
                    parsed.travel_y_mm = Some(v);
                    found_any = true;
                }
            }
            "$30" => {
                if let Ok(v) = val.parse::<f64>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    parsed.s_value_max = Some(v.round() as u32);
                    found_any = true;
                }
            }
            "$32" => {
                if let Ok(v) = val.parse::<u32>() {
                    parsed.laser_mode = Some(v != 0);
                    found_any = true;
                }
            }
            _ => {}
        }
    }
    found_any.then_some(parsed)
}

fn enumerate_usb_devices() -> Vec<ObservedUsbDevice> {
    let Ok(listed) = nusb::list_devices().wait() else {
        return Vec::new();
    };
    let mut devices: Vec<ObservedUsbDevice> = listed
        .map(|info| ObservedUsbDevice {
            vendor_id: info.vendor_id(),
            product_id: info.product_id(),
            device_class: info.class(),
            device_subclass: info.subclass(),
            device_protocol: info.protocol(),
            manufacturer: info
                .manufacturer_string()
                .map(sanitize_device_string)
                .filter(|s| !s.is_empty()),
            product: info
                .product_string()
                .map(sanitize_device_string)
                .filter(|s| !s.is_empty()),
            interfaces: info
                .interfaces()
                .map(|iface| ObservedUsbInterface {
                    number: iface.interface_number(),
                    class: iface.class(),
                    subclass: iface.subclass(),
                    protocol: iface.protocol(),
                    name: iface
                        .interface_string()
                        .map(sanitize_device_string)
                        .filter(|s| !s.is_empty()),
                })
                .collect(),
            bus_id: sanitize_device_string(usb_bus_id(&info)),
            port_numbers: usb_port_numbers(&info),
            driver: usb_driver(&info)
                .map(sanitize_device_string)
                .filter(|s| !s.is_empty()),
            known_hint: None,
        })
        .collect();
    devices.sort_by(|a, b| {
        a.bus_id
            .cmp(&b.bus_id)
            .then_with(|| a.port_numbers.cmp(&b.port_numbers))
            .then_with(|| a.vendor_id.cmp(&b.vendor_id))
            .then_with(|| a.product_id.cmp(&b.product_id))
    });
    devices
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn usb_bus_id(info: &nusb::DeviceInfo) -> &str {
    info.bus_id()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn usb_bus_id(_info: &nusb::DeviceInfo) -> &str {
    "unsupported"
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn usb_port_numbers(info: &nusb::DeviceInfo) -> Vec<u8> {
    info.port_chain().to_vec()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn usb_port_numbers(_info: &nusb::DeviceInfo) -> Vec<u8> {
    Vec::new()
}

#[cfg(target_os = "windows")]
fn usb_driver(info: &nusb::DeviceInfo) -> Option<&str> {
    info.driver()
}

#[cfg(not(target_os = "windows"))]
fn usb_driver(_info: &nusb::DeviceInfo) -> Option<&str> {
    None
}

fn enumerate_serial_ports() -> Vec<ObservedSerialPort> {
    let Ok(ports) = list_available_ports() else {
        return Vec::new();
    };
    let mut observed: Vec<ObservedSerialPort> = ports
        .into_iter()
        .map(|port| ObservedSerialPort {
            port_name: port.port_name,
            vid: port.vid,
            pid: port.pid,
            manufacturer: (!port.manufacturer.trim().is_empty())
                .then(|| sanitize_device_string(&port.manufacturer)),
            description: (!port.description.trim().is_empty())
                .then(|| sanitize_device_string(&port.description)),
            driver: None,
        })
        .collect();
    observed.sort_by(|a, b| a.port_name.cmp(&b.port_name));
    observed
}

fn enumerate_cameras() -> Vec<ObservedCameraDevice> {
    let mut cameras: Vec<ObservedCameraDevice> = beambench_camera::list_native_cameras_fresh()
        .into_iter()
        .map(|cam| ObservedCameraDevice {
            display_name: sanitize_device_string(&cam.display_name),
            backend_kind: format!("{:?}", cam.backend_kind).to_ascii_lowercase(),
        })
        .collect();
    cameras.sort_by(|a, b| {
        a.display_name
            .cmp(&b.display_name)
            .then_with(|| a.backend_kind.cmp(&b.backend_kind))
    });
    cameras
}

fn classify_ipv4_kind(addr: Ipv4Addr) -> &'static str {
    let octets = addr.octets();
    if octets[0] == 169 && octets[1] == 254 {
        "link_local"
    } else if octets[0] == 10
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 168)
    {
        "private"
    } else {
        "other"
    }
}

fn ipv4_kind_rank(kind: &str) -> u8 {
    match kind {
        "link_local" => 3,
        "private" => 2,
        "other" => 1,
        _ => 0,
    }
}

#[cfg(unix)]
fn enumerate_network_interfaces() -> Vec<ObservedNetworkInterface> {
    use std::collections::HashMap;
    use std::ffi::CStr;

    let mut by_name: HashMap<String, (&'static str, bool)> = HashMap::new();
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `getifaddrs` initializes `addrs` on success and we always free it via `freeifaddrs`.
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 || addrs.is_null() {
        return Vec::new();
    }

    let mut cursor = addrs;
    while !cursor.is_null() {
        // SAFETY: `cursor` points to a valid `libc::ifaddrs` node returned by `getifaddrs`.
        let ifa = unsafe { &*cursor };
        if !ifa.ifa_name.is_null() && (ifa.ifa_flags & (libc::IFF_LOOPBACK as u32)) == 0 {
            // SAFETY: `ifa_name` is a NUL-terminated C string from the OS.
            let raw_name = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_string_lossy();
            let name = sanitize_device_string(&raw_name);
            if !name.is_empty() {
                let mut kind = "none";
                if !ifa.ifa_addr.is_null() {
                    // SAFETY: `ifa_addr` is non-null; check `sa_family` before casting to `sockaddr_in`.
                    let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
                    if family == libc::AF_INET {
                        let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                        if !ip.is_loopback() {
                            kind = classify_ipv4_kind(ip);
                        }
                    }
                }
                let is_usb = unix_interface_is_usb_like(&name);
                by_name
                    .entry(name)
                    .and_modify(|(existing_kind, existing_usb)| {
                        if ipv4_kind_rank(kind) > ipv4_kind_rank(existing_kind) {
                            *existing_kind = kind;
                        }
                        *existing_usb |= is_usb;
                    })
                    .or_insert((kind, is_usb));
            }
        }
        cursor = ifa.ifa_next;
    }

    // SAFETY: `addrs` was allocated by `getifaddrs`.
    unsafe { libc::freeifaddrs(addrs) };

    let mut result: Vec<ObservedNetworkInterface> = by_name
        .into_iter()
        .map(
            |(name, (ipv4_kind, is_usb_like))| ObservedNetworkInterface {
                name,
                ipv4_kind: ipv4_kind.to_owned(),
                is_usb_like,
            },
        )
        .collect();
    result.sort_by(|a, b| a.name.cmp(&b.name));
    result
}

#[cfg(target_os = "linux")]
fn unix_interface_is_usb_like(name: &str) -> bool {
    let sys_device = std::path::Path::new("/sys/class/net")
        .join(name)
        .join("device");
    std::fs::canonicalize(sys_device)
        .ok()
        .and_then(|path| {
            path.to_str()
                .map(|s| s.to_ascii_lowercase().contains("/usb"))
        })
        .unwrap_or(false)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn unix_interface_is_usb_like(name: &str) -> bool {
    name.to_ascii_lowercase().contains("usb")
}

#[cfg(windows)]
fn enumerate_network_interfaces() -> Vec<ObservedNetworkInterface> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u8> = vec![0u8; size as usize];

    for _ in 0..3 {
        // SAFETY: `buf` is sized to `size` bytes and valid for writing by `GetAdaptersAddresses`.
        let status = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if status == ERROR_BUFFER_OVERFLOW {
            buf.resize(size as usize, 0);
            continue;
        }
        if status != NO_ERROR {
            return Vec::new();
        }

        let mut result = Vec::new();
        let mut cursor = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cursor.is_null() {
            // SAFETY: `cursor` points within `buf` to a valid `IP_ADAPTER_ADDRESSES_LH`.
            let adapter = unsafe { &*cursor };
            if adapter.IfType != IF_TYPE_SOFTWARE_LOOPBACK {
                let name = wide_ptr_to_string(adapter.FriendlyName);
                let desc = wide_ptr_to_string(adapter.Description);
                let desc_lower = desc.to_ascii_lowercase();
                let name_lower = name.to_ascii_lowercase();
                let is_usb_like = ["usb", "rndis", "cdc", "ncm", "ecm"]
                    .iter()
                    .any(|needle| desc_lower.contains(needle) || name_lower.contains(needle));

                let mut best_kind = "none";
                let mut unicast = adapter.FirstUnicastAddress;
                while !unicast.is_null() {
                    // SAFETY: `unicast` is a valid linked-list node in `buf`.
                    let u = unsafe { &*unicast };
                    if !u.Address.lpSockaddr.is_null() {
                        let family = unsafe { (*u.Address.lpSockaddr).sa_family };
                        if family == AF_INET {
                            let sin = unsafe { &*(u.Address.lpSockaddr as *const SOCKADDR_IN) };
                            let raw = unsafe { sin.sin_addr.S_un.S_addr };
                            let ip = Ipv4Addr::from(u32::from_be(raw));
                            if !ip.is_loopback() {
                                let kind = classify_ipv4_kind(ip);
                                if ipv4_kind_rank(kind) > ipv4_kind_rank(best_kind) {
                                    best_kind = kind;
                                }
                            }
                        }
                    }
                    unicast = u.Next;
                }

                let cleaned = sanitize_device_string(&name);
                if !cleaned.is_empty() {
                    result.push(ObservedNetworkInterface {
                        name: cleaned,
                        ipv4_kind: best_kind.to_owned(),
                        is_usb_like,
                    });
                }
            }
            cursor = adapter.Next;
        }
        result.sort_by(|a, b| a.name.cmp(&b.name));
        return result;
    }

    Vec::new()
}

#[cfg(windows)]
fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    // SAFETY: `ptr` is a NUL-terminated UTF-16 string from Win32.
    while unsafe { *ptr.add(len) } != 0 && len < 256 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf16_lossy(slice)
}

#[cfg(not(any(unix, windows)))]
fn enumerate_network_interfaces() -> Vec<ObservedNetworkInterface> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use beambench_common::onboarding::{FingerprintTransport, MotionKind, OnboardingPeripherals};

    fn sample_usb(vid: u16, pid: u16, class: u8, product: &str, port: u8) -> ObservedUsbDevice {
        ObservedUsbDevice {
            vendor_id: vid,
            product_id: pid,
            device_class: class,
            device_subclass: 0,
            device_protocol: 0,
            manufacturer: Some("Maker".to_owned()),
            product: Some(product.to_owned()),
            interfaces: vec![ObservedUsbInterface {
                number: 0,
                class,
                subclass: 0,
                protocol: 0,
                name: None,
            }],
            bus_id: "1".to_owned(),
            port_numbers: vec![port],
            driver: None,
            known_hint: None,
        }
    }

    fn sample_serial(name: &str, vid: Option<u16>, pid: Option<u16>) -> ObservedSerialPort {
        ObservedSerialPort {
            port_name: name.to_owned(),
            vid,
            pid,
            manufacturer: Some("WCH".to_owned()),
            description: Some("USB Serial".to_owned()),
            driver: None,
        }
    }

    struct RecordingMockTransport {
        name: String,
        baud: u32,
        open: bool,
        dtr_calls: Arc<Mutex<Vec<bool>>>,
        sent: Arc<Mutex<Vec<(u32, Vec<u8>)>>>,
        responder: Arc<dyn Fn(u32, &[u8]) -> Vec<u8> + Send + Sync>,
        rx_buf: Vec<u8>,
    }

    impl SerialTransport for RecordingMockTransport {
        fn open(&mut self) -> Result<(), SerialError> {
            self.open = true;
            Ok(())
        }
        fn close(&mut self) -> Result<(), SerialError> {
            self.open = false;
            Ok(())
        }
        fn is_open(&self) -> bool {
            self.open
        }
        fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
            self.sent.lock().unwrap().push((self.baud, data.to_vec()));
            let reply = (self.responder)(self.baud, data);
            self.rx_buf.extend_from_slice(&reply);
            Ok(data.len())
        }
        fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
            let mut bytes = line.as_bytes().to_vec();
            bytes.push(b'\n');
            self.write_bytes(&bytes).map(|_| ())
        }
        fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
            Ok(std::mem::take(&mut self.rx_buf))
        }
        fn read_line(&mut self) -> Result<Option<String>, SerialError> {
            Ok(None)
        }
        fn flush(&mut self) -> Result<(), SerialError> {
            Ok(())
        }
        fn set_dtr(&mut self, level: bool) -> Result<(), SerialError> {
            self.dtr_calls.lock().unwrap().push(level);
            Ok(())
        }
        fn port_name(&self) -> &str {
            &self.name
        }
    }

    struct MockProbeOpener {
        dtr_calls: Arc<Mutex<Vec<bool>>>,
        sent: Arc<Mutex<Vec<(u32, Vec<u8>)>>>,
        responder: Arc<dyn Fn(u32, &[u8]) -> Vec<u8> + Send + Sync>,
    }

    impl SerialProbeOpener for MockProbeOpener {
        fn open(
            &self,
            port_name: &str,
            baud: u32,
        ) -> Result<Box<dyn SerialTransport>, SerialError> {
            Ok(Box::new(RecordingMockTransport {
                name: port_name.to_owned(),
                baud,
                open: true,
                dtr_calls: Arc::clone(&self.dtr_calls),
                sent: Arc::clone(&self.sent),
                responder: Arc::clone(&self.responder),
                rx_buf: Vec::new(),
            }))
        }
    }

    fn sample_dossier(model: &str) -> OnboardingDossierInput {
        OnboardingDossierInput {
            brand_and_model: model.to_owned(),
            laser_sources: "20W diode".to_owned(),
            motion_kind: MotionKind::Gantry,
            workspace_mm: Some([400.0, 400.0]),
            peripherals: OnboardingPeripherals::default(),
            manual_url: Some("https://example.com/manual.pdf".to_owned()),
            willing_to_test: true,
            notes: "Arrived with USB cable".to_owned(),
        }
    }

    #[test]
    fn baseline_then_attached_reports_only_the_new_serial_port() {
        let ctx = ServiceContext::with_settings(Default::default());
        let before = HardwareSnapshot {
            taken_at: "t0".to_owned(),
            serial_ports: vec![sample_serial("COM1", None, None)],
            ..Default::default()
        };
        let mut after = before.clone();
        after.taken_at = "t1".to_owned();
        after
            .serial_ports
            .push(sample_serial("COM7", Some(0x1a86), Some(0x7523)));

        let enumerator = FixedEnumerator::new([before, after]);
        let baseline_count = capture_baseline_with(&ctx, &enumerator).unwrap();
        assert_eq!(baseline_count, 1);

        let triage = capture_attached_and_triage_with(&ctx, &enumerator).unwrap();
        assert_eq!(triage.tier, OnboardingTier::KnownTransportNeedsReview);
        assert_eq!(triage.diff.serial_ports.len(), 1);
        assert_eq!(triage.diff.serial_ports[0].port_name, "COM7");
        assert_eq!(triage.diff.unchanged_count, 1);
    }

    #[test]
    fn attached_without_baseline_is_refused() {
        let ctx = ServiceContext::with_settings(Default::default());
        let enumerator = FixedEnumerator::new([HardwareSnapshot::default()]);
        let err = capture_attached_and_triage_with(&ctx, &enumerator).unwrap_err();
        assert!(err.to_string().contains("[onboarding_no_baseline]"));
    }

    #[test]
    fn nothing_new_gives_no_device_detected() {
        let ctx = ServiceContext::with_settings(Default::default());
        let snap = HardwareSnapshot {
            taken_at: "t0".to_owned(),
            serial_ports: vec![sample_serial("COM1", None, None)],
            ..Default::default()
        };
        let enumerator = FixedEnumerator::new([snap.clone(), snap]);
        capture_baseline_with(&ctx, &enumerator).unwrap();
        let triage = capture_attached_and_triage_with(&ctx, &enumerator).unwrap();
        assert_eq!(triage.tier, OnboardingTier::NoDeviceDetected);
        assert!(triage.fingerprint.is_none());
    }

    #[test]
    fn excluding_an_unrelated_usb_device_recomputes_the_fingerprint() {
        let ctx = ServiceContext::with_settings(Default::default());
        let phone = sample_usb(0x05ac, 0x12a8, 0x00, "Phone", 1);
        let bridge = sample_usb(0x1a86, 0x7523, 0xff, "CH340", 2);
        let after = HardwareSnapshot {
            taken_at: "t1".to_owned(),
            usb_devices: vec![phone.clone(), bridge],
            serial_ports: vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
            ..Default::default()
        };
        let enumerator = FixedEnumerator::new([HardwareSnapshot::default(), after]);
        capture_baseline_with(&ctx, &enumerator).unwrap();
        let initial = capture_attached_and_triage_with(&ctx, &enumerator).unwrap();
        assert_eq!(
            initial.fingerprint.as_ref().map(|fp| fp.key.as_str()),
            Some("usb:05ac:12a8")
        );

        let updated = set_excluded_devices(&ctx, vec![phone.item_key()]).unwrap();
        assert_eq!(
            updated.fingerprint.as_ref().map(|fp| fp.key.as_str()),
            Some("serial:1a86:7523")
        );
        assert_eq!(updated.diff.usb_devices.len(), 1);
    }

    #[test]
    fn safe_probe_reads_a_mock_grbl_port_without_toggling_dtr() {
        let ctx = ServiceContext::with_settings(Default::default());
        let after = HardwareSnapshot {
            taken_at: "t1".to_owned(),
            serial_ports: vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
            ..Default::default()
        };
        let enumerator = FixedEnumerator::new([HardwareSnapshot::default(), after]);
        capture_baseline_with(&ctx, &enumerator).unwrap();
        capture_attached_and_triage_with(&ctx, &enumerator).unwrap();

        let dtr_calls = Arc::new(Mutex::new(Vec::new()));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let opener = MockProbeOpener {
            dtr_calls: Arc::clone(&dtr_calls),
            sent: Arc::clone(&sent),
            responder: Arc::new(|baud, data| {
                if baud != 115_200 {
                    return Vec::new();
                }
                match data {
                    b"?" => b"<Idle|MPos:0.000,0.000,0.000|FS:0,0>\r\n".to_vec(),
                    b"$I\n" => b"[VER:1.1h.20190825:]\r\n[OPT:V,15,128]\r\nok\r\n".to_vec(),
                    b"$$\n" => {
                        b"$30=1000\r\n$32=1\r\n$130=400.000\r\n$131=380.000\r\nok\r\n".to_vec()
                    }
                    _ => Vec::new(),
                }
            }),
        };

        let result = run_safe_probe_with(
            &ctx,
            "COM5",
            &opener,
            Duration::from_millis(5),
            Duration::from_secs(2),
        )
        .unwrap();

        assert!(
            dtr_calls.lock().unwrap().is_empty(),
            "DTR must never be toggled"
        );
        assert_eq!(result.matched_adapter, Some(ControllerModel::Grbl));
        assert_eq!(result.tier, OnboardingTier::KnownProtocol);
        assert_eq!(
            result
                .fingerprint
                .as_ref()
                .and_then(|fp| fp.reply_signature.as_deref()),
            Some("[VER:1.1h.20190825:]")
        );
        let parsed = result.parsed_grbl_settings.expect("GRBL settings parsed");
        assert_eq!(parsed.travel_x_mm, Some(400.0));
        assert_eq!(parsed.travel_y_mm, Some(380.0));
        assert_eq!(parsed.s_value_max, Some(1000));
        assert_eq!(parsed.laser_mode, Some(true));
    }

    #[test]
    fn safe_probe_does_not_send_settings_query_to_a_silent_or_non_grbl_port() {
        let ctx = ServiceContext::with_settings(Default::default());
        let after = HardwareSnapshot {
            taken_at: "t1".to_owned(),
            serial_ports: vec![sample_serial("COM8", Some(0x10c4), Some(0xea60))],
            ..Default::default()
        };
        let enumerator = FixedEnumerator::new([HardwareSnapshot::default(), after]);
        capture_baseline_with(&ctx, &enumerator).unwrap();
        capture_attached_and_triage_with(&ctx, &enumerator).unwrap();

        let sent = Arc::new(Mutex::new(Vec::new()));
        let opener = MockProbeOpener {
            dtr_calls: Arc::new(Mutex::new(Vec::new())),
            sent: Arc::clone(&sent),
            responder: Arc::new(|_, _| Vec::new()),
        };

        let result = run_safe_probe_with(
            &ctx,
            "COM8",
            &opener,
            Duration::from_millis(2),
            Duration::from_secs(2),
        )
        .unwrap();

        assert_eq!(result.matched_adapter, None);
        let sent_log = sent.lock().unwrap();
        assert!(
            !sent_log
                .iter()
                .any(|(_, bytes)| bytes == b"$$\n" || bytes == b"$I\n")
        );
        // Every baud attempted for `?` plus `M115` fallback must stay in the transcript.
        assert_eq!(
            result.probe_transcript.len(),
            SAFE_PROBE_BAUDS.len() + MARLIN_FALLBACK_BAUDS.len()
        );
    }

    #[test]
    fn safe_probe_refuses_a_port_that_was_not_in_the_diff() {
        let ctx = ServiceContext::with_settings(Default::default());
        let after = HardwareSnapshot {
            taken_at: "t1".to_owned(),
            serial_ports: vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
            ..Default::default()
        };
        let enumerator = FixedEnumerator::new([HardwareSnapshot::default(), after]);
        capture_baseline_with(&ctx, &enumerator).unwrap();
        capture_attached_and_triage_with(&ctx, &enumerator).unwrap();

        let opener = MockProbeOpener {
            dtr_calls: Arc::new(Mutex::new(Vec::new())),
            sent: Arc::new(Mutex::new(Vec::new())),
            responder: Arc::new(|_, _| Vec::new()),
        };
        let err = run_safe_probe_with(
            &ctx,
            "COM1",
            &opener,
            Duration::from_millis(5),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(err.to_string().contains("[onboarding_port_not_in_diff]"));
    }

    #[test]
    fn safe_probe_and_scans_are_refused_while_a_job_runs() {
        let ctx = ServiceContext::with_settings(Default::default());
        ctx.job_tick_loop_running.store(true, Ordering::Relaxed);
        let enumerator = FixedEnumerator::new([HardwareSnapshot::default()]);

        let err = capture_baseline_with(&ctx, &enumerator).unwrap_err();
        assert!(err.to_string().contains("[onboarding_job_active]"));

        let err = capture_attached_and_triage_with(&ctx, &enumerator).unwrap_err();
        assert!(err.to_string().contains("[onboarding_job_active]"));

        let opener = MockProbeOpener {
            dtr_calls: Arc::new(Mutex::new(Vec::new())),
            sent: Arc::new(Mutex::new(Vec::new())),
            responder: Arc::new(|_, _| Vec::new()),
        };
        let err = run_safe_probe_with(
            &ctx,
            "COM5",
            &opener,
            Duration::from_millis(5),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(err.to_string().contains("[onboarding_job_active]"));
    }

    #[test]
    fn remembering_the_same_fingerprint_twice_keeps_one_entry() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let fp = LaserFingerprint {
            key: "usb:1234:5678".to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x1234),
            product_id: Some(0x5678),
            generic_bridge: false,
            reply_signature: None,
        };

        let first = remember_laser(&ctx, fp.clone(), &sample_dossier("Acme L1"), false).unwrap();
        let second = remember_laser(&ctx, fp, &sample_dossier("Acme L1 Pro"), true).unwrap();

        assert_eq!(first.id, second.id);
        assert_eq!(second.brand_and_model, "Acme L1 Pro");
        assert!(second.last_report_sent.is_some());
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 1);
    }

    #[test]
    fn remembered_lasers_survive_a_reload_and_forget_removes_only_that_laser() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let fp1 = LaserFingerprint {
            key: "usb:1111:2222".to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x1111),
            product_id: Some(0x2222),
            generic_bridge: false,
            reply_signature: None,
        };
        let fp2 = LaserFingerprint {
            key: "usb:3333:4444".to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x3333),
            product_id: Some(0x4444),
            generic_bridge: false,
            reply_signature: None,
        };

        let l1 = remember_laser(&ctx, fp1, &sample_dossier("Laser A"), true).unwrap();
        let l2 = remember_laser(&ctx, fp2, &sample_dossier("Laser B"), true).unwrap();

        let reloaded = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(reloaded.len(), 2);

        forget_laser(&ctx, &l1.id).unwrap();
        let remaining = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, l2.id);
    }

    #[test]
    fn an_unreadable_file_starts_empty_and_is_kept_aside() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let path = persist::onboarding_lasers_path().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not valid json").unwrap();

        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert!(lasers.is_empty());

        let kept = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains("onboarding-lasers.json.unreadable-")
            });
        assert!(kept, "unreadable file must be preserved aside");
    }

    #[test]
    fn a_different_usb_port_is_the_same_laser() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let diff_port_a = HardwareDiff {
            usb_devices: vec![sample_usb(0x1234, 0x5678, 0xff, "Laser", 1)],
            ..Default::default()
        };
        let diff_port_b = HardwareDiff {
            usb_devices: vec![sample_usb(0x1234, 0x5678, 0xff, "Laser", 4)],
            ..Default::default()
        };
        let fp_a = classify_hardware_diff(&diff_port_a).fingerprint.unwrap();
        let fp_b = classify_hardware_diff(&diff_port_b).fingerprint.unwrap();
        assert_eq!(fp_a.key, fp_b.key);
        assert!(!fp_a.key.contains("port"));

        let first = remember_laser(&ctx, fp_a, &sample_dossier("Acme"), true).unwrap();
        let second = remember_laser(&ctx, fp_b, &sample_dossier("Acme"), true).unwrap();
        assert_eq!(first.id, second.id);
    }
}
