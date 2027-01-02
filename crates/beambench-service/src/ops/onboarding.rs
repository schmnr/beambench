//! Unsupported laser onboarding: read-only hardware snapshots, safe serial
//! probing, remembered lasers, and compact onboarding report entries.

pub mod actions;
pub mod classic;
pub mod configuration;
pub mod passive;
pub mod software;

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::LazyLock;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use beambench_common::feedback::{DiagnosticLogEntry, scrub_string};
use beambench_common::machine::ControllerModel;
use beambench_common::onboarding::{
    BslSetupShape, FingerprintTransport, GalvoSetupRecord, HardwareDiff, HardwareSnapshot,
    LaserFingerprint, MAX_ONBOARDING_PROBE_REPLY_BYTES, ObservedCameraDevice,
    ObservedNetworkInterface, ObservedSerialPort, ObservedUsbDevice, ObservedUsbInterface,
    OnboardingDossierInput, OnboardingProbeStep, OnboardingTier, OnboardingTriageResult,
    ParsedGrblSettings, ProbeOutcome, RememberedLaser,
};
use beambench_core::MachineProfile;
use beambench_discovery::hardware_snapshot::{
    classify_hardware_diff, diff_snapshots, filter_diff_excluding, is_generic_usb_serial_bridge,
    is_shared_board_vid_pid, sanitize_device_string,
};
use beambench_serial::{
    RealSerialTransport, SerialError, SerialTransport, port_list::port_metadata,
};
use chrono::Utc;
use nusb::MaybeFuture;
use serde_json::json;
use uuid::Uuid;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::persist;

pub const ONBOARDING_LOG_TARGET: &str = "machine_onboarding";
pub const MAX_ONBOARDING_LOG_ENTRIES: usize = 24;
/// Keep individual device entries compact even for large composite devices.
const MAX_ONBOARDING_LOG_MESSAGE_CHARS: usize = 1600;
// Explicit-profile devices use 230400 and 460800. Never sweep those rates.
const SAFE_PROBE_BAUDS: &[u32] = &[115_200, 250_000, 921_600, 57_600, 38_400, 19_200, 9_600];
const MARLIN_FALLBACK_BAUDS: &[u32] = &[250_000, 115_200];
const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_millis(350);
const TOTAL_PROBE_BUDGET: Duration = Duration::from_secs(12);
// Verbose settings can place $30 and the travel limits past the transcript.
// Only the parser sees this temporary buffer, under the same read deadline.
const MAX_SETTINGS_BYTES: usize = 16 * 1024;

/// Optional subsystems can be unavailable (for example a missing camera backend).
/// Only compare a category if both listings succeeded.
#[derive(Default)]
pub struct Scan {
    devices: HardwareSnapshot,
    usb_instances: HashSet<UsbInstance>,
    cameras_unavailable: bool,
    network_unavailable: bool,
}

fn scan_failed() -> ServiceError {
    ServiceError::machine("[onboarding_scan_failed] Could not list devices. Retry the scan.")
}

fn stale_scan() -> ServiceError {
    ServiceError::stale_revision("[onboarding_no_baseline] The scan or selection changed.")
}

/// Read-only hardware enumerator for before/after onboarding snapshots.
/// Implementations must never open a USB device, claim an interface, open a
/// camera stream, or send bytes to any hardware endpoint.
pub trait HardwareEnumerator {
    fn snapshot(&self) -> ServiceResult<Scan>;
    fn retry_serial_ports(&self) -> Option<Vec<ObservedSerialPort>> {
        None
    }
}

/// Real OS-backed read-only hardware enumerator.
pub struct SystemEnumerator;

impl HardwareEnumerator for SystemEnumerator {
    fn retry_serial_ports(&self) -> Option<Vec<ObservedSerialPort>> {
        std::thread::sleep(std::time::Duration::from_millis(350));
        enumerate_serial_ports().ok()
    }

    fn snapshot(&self) -> ServiceResult<Scan> {
        let (usb_devices, usb_instances) = enumerate_usb_devices()?;
        let serial_ports = enumerate_serial_ports()?;
        let cameras = enumerate_cameras();
        let network = enumerate_network_interfaces();
        Ok(Scan {
            usb_instances,
            cameras_unavailable: cameras.is_none(),
            network_unavailable: network.is_none(),
            devices: HardwareSnapshot {
                taken_at: Utc::now().to_rfc3339(),
                usb_devices,
                serial_ports,
                cameras: cameras.unwrap_or_default(),
                network_interfaces: network.unwrap_or_default(),
            },
        })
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
    fn snapshot(&self) -> ServiceResult<Scan> {
        let devices = self
            .snapshots
            .lock()
            .expect("fixed enumerator lock")
            .pop_front()
            .ok_or_else(scan_failed)?;
        Ok(Scan {
            devices,
            ..Default::default()
        })
    }
}

/// Kept in the current scan only. OS instance IDs and USB addresses can change
/// on re-enumeration even when the new bridge has the same VID/PID.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(super) struct UsbInstance {
    id: nusb::DeviceId,
    address: u8,
    vendor: u16,
    product: u16,
    bus: String,
    ports: Vec<u8>,
}

impl UsbInstance {
    fn from_info(info: &nusb::DeviceInfo) -> Self {
        Self {
            id: info.id(),
            address: info.device_address(),
            vendor: info.vendor_id(),
            product: info.product_id(),
            bus: usb_bus_id(info).into(),
            ports: usb_port_numbers(info),
        }
    }

    fn could_back(&self, port: &ObservedSerialPort) -> bool {
        port.vid.is_none_or(|id| id == self.vendor) && port.pid.is_none_or(|id| id == self.product)
    }
}

trait SerialProbeOpener {
    fn verify(
        &self,
        port: &ObservedSerialPort,
        expected: &HashSet<UsbInstance>,
    ) -> ServiceResult<()>;
    fn open(&self, port_name: &str, baud: u32) -> Result<Box<dyn SerialTransport>, SerialError>;
}

struct RealSerialProbeOpener;

impl SerialProbeOpener for RealSerialProbeOpener {
    fn verify(
        &self,
        port: &ObservedSerialPort,
        expected: &HashSet<UsbInstance>,
    ) -> ServiceResult<()> {
        let current = enumerate_serial_ports()?;
        let instances = nusb::list_devices()
            .wait()
            .map_err(|_| scan_failed())?
            .map(|info| UsbInstance::from_info(&info))
            .filter(|dev| dev.could_back(port))
            .collect::<HashSet<_>>();
        verify_endpoint(port, &current, expected, &instances)
    }

    fn open(&self, port_name: &str, baud: u32) -> Result<Box<dyn SerialTransport>, SerialError> {
        let mut transport = RealSerialTransport::new_private_probe(port_name, baud);
        transport.open()?;
        Ok(Box::new(transport))
    }
}

fn verify_endpoint<T: Eq + std::hash::Hash>(
    port: &ObservedSerialPort,
    current: &[ObservedSerialPort],
    expected: &HashSet<T>,
    instances: &HashSet<T>,
) -> ServiceResult<()> {
    // Missing USB evidence on both scans is not a positive match for a
    // port the OS identified as USB.
    if !current.contains(port)
        || (port.vid.is_some() && expected.is_empty())
        || expected != instances
    {
        return Err(stale_scan());
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct OnboardingSessionState {
    pub(super) revision: Uuid,
    pub(super) cameras_unavailable: bool,
    pub(super) network_unavailable: bool,
    pub before: Option<HardwareSnapshot>,
    pub after: Option<HardwareSnapshot>,
    pub(super) usb_instances: HashSet<UsbInstance>,
    pub raw_diff: Option<HardwareDiff>,
    pub triage: Option<OnboardingTriageResult>,
    pub excluded_item_keys: HashSet<String>,
    pub probed_port: Option<String>,
    // Only populated by the probe, never from a supplied fingerprint.
    pub(super) verified_signature: Option<String>,
    // Bounded numeric settings kept locally for the optional diagnostics preview.
    pub(super) settings_lines: Vec<String>,
    pub staged_dossier: Option<OnboardingDossierInput>,
    /// What galvo setup read, for a report sent from galvo setup.
    pub galvo_setup: Option<GalvoSetupRecord>,
}

fn lock_err(name: &str, err: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {err}"))
}

pub fn ensure_no_active_job(ctx: &ServiceContext) -> ServiceResult<()> {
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
    // Retire the previous baseline before starting any fallible work.
    let revision = Uuid::new_v4();
    *ctx.onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))? = Some(OnboardingSessionState {
        revision,
        ..Default::default()
    });
    let scan = enumerator.snapshot()?;
    let count = scan.devices.total_count();
    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard
        .as_mut()
        .filter(|s| s.revision == revision)
        .ok_or_else(stale_scan)?;
    session.before = Some(scan.devices);
    session.cameras_unavailable = scan.cameras_unavailable;
    session.network_unavailable = scan.network_unavailable;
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
    capture_attached_for_discovery(ctx, enumerator, false)
}

/// Use the same physical and driver checks, but never expose catalogue matches
/// or a remembered fingerprint during a blind discovery session.
pub fn capture_attached_for_discovery(
    ctx: &ServiceContext,
    enumerator: &dyn HardwareEnumerator,
    blind: bool,
) -> ServiceResult<OnboardingTriageResult> {
    ensure_no_active_job(ctx)?;
    let (revision, before, skip_cameras, skip_network) = {
        let mut guard = ctx
            .onboarding_session
            .lock()
            .map_err(|e| lock_err("onboarding_session", e))?;
        let session = guard.as_mut().ok_or_else(stale_scan)?;
        let before = session.before.clone().ok_or_else(stale_scan)?;
        session.revision = Uuid::new_v4();
        session.triage = None;
        session.raw_diff = None;
        (
            session.revision,
            before,
            session.cameras_unavailable,
            session.network_unavailable,
        )
    };
    let scan = enumerator.snapshot()?;
    let mut after = scan.devices;
    if skip_cameras || scan.cameras_unavailable {
        after.cameras.clear();
    }
    if skip_network || scan.network_unavailable {
        after.network_interfaces.clear();
    }
    let mut raw_diff = diff_snapshots(&before, &after);
    // USB enumeration can precede creation of the serial device. Never open
    // a port here or promote one already present in the baseline.
    if raw_diff.serial_ports.is_empty()
        && raw_diff
            .usb_devices
            .iter()
            .any(is_generic_usb_serial_bridge)
    {
        for _ in 0..3 {
            let Some(ports) = enumerator.retry_serial_ports() else {
                break;
            };
            after.serial_ports = ports;
            raw_diff = diff_snapshots(&before, &after);
            if !raw_diff.serial_ports.is_empty() {
                break;
            }
        }
    }
    let mut triage = classify_selection(&raw_diff, &raw_diff);
    if blind {
        hide_controller_hints(&mut triage);
    }

    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard
        .as_mut()
        .filter(|s| s.revision == revision)
        .ok_or_else(stale_scan)?;
    session.after = Some(after);
    session.usb_instances = scan.usb_instances;
    session.raw_diff = Some(raw_diff);
    session.excluded_item_keys.clear();
    session.probed_port = None;
    session.verified_signature = None;
    session.triage = Some(triage.clone());
    Ok(triage)
}

/// A serial reply identifies only its own endpoint. Never fall back to a
/// different USB device when the OS omitted this port's USB IDs.
fn probed_fingerprint(diff: &HardwareDiff, port: &ObservedSerialPort) -> Option<LaserFingerprint> {
    let (vid, pid) = (port.vid?, port.pid?);
    let selected = HardwareDiff {
        serial_ports: vec![port.clone()],
        usb_devices: diff
            .usb_devices
            .iter()
            .filter(|d| {
                d.vendor_id == vid && d.product_id == pid && is_generic_usb_serial_bridge(d)
            })
            .cloned()
            .collect(),
        ..Default::default()
    };
    beambench_discovery::hardware_snapshot::fingerprint_from_diff(&selected)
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
    let mut triage = classify_selection(&filtered, raw_diff);

    // Keep evidence for the selected endpoint, never an old USB selection.
    if let (Some(probed_port), Some(previous)) = (&session.probed_port, &session.triage)
        && let Some(port) = filtered
            .serial_ports
            .iter()
            .find(|port| &port.port_name == probed_port)
        && !previous.probe_transcript.is_empty()
    {
        triage.probe_transcript = previous.probe_transcript.clone();
        triage.parsed_grbl_settings = previous.parsed_grbl_settings.clone();
        triage.matched_adapter = previous.matched_adapter;
        triage.tier = previous.tier;
        triage.summary_code.clone_from(&previous.summary_code);
        triage.fingerprint = probed_fingerprint(&filtered, port);
        if let (Some(fp), Some(old)) = (&mut triage.fingerprint, &previous.fingerprint) {
            fp.reply_signature.clone_from(&old.reply_signature);
        }
    } else {
        session.settings_lines.clear();
        session.verified_signature = None;
    }

    session.revision = Uuid::new_v4();
    if session
        .triage
        .as_ref()
        .is_some_and(|t| t.summary_code == BLIND_SCAN)
    {
        hide_controller_hints(&mut triage);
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
    session.revision = Uuid::new_v4();
    session.staged_dossier = Some(dossier);
    Ok(())
}

/// What galvo laser setup last read, worked or failed, if it has read anything.
pub fn galvo_setup_record(ctx: &ServiceContext) -> ServiceResult<Option<GalvoSetupRecord>> {
    galvo_setup_record_by_id(ctx, None)
}

/// Look up a specific galvo setup/handshake record by `record_id`, or the most
/// recent record when `record_id` is omitted. When a specific ID is requested
/// and absent, returns `Ok(None)` rather than substituting another board's read.
pub fn galvo_setup_record_by_id(
    ctx: &ServiceContext,
    record_id: Option<&str>,
) -> ServiceResult<Option<GalvoSetupRecord>> {
    match record_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(wanted) => {
            let from_history = ctx
                .galvo_setup_history
                .lock()
                .map_err(|e| lock_err("galvo_setup_history", e))?
                .iter()
                .rev()
                .find(|r| r.record_id.as_deref() == Some(wanted))
                .cloned();
            if from_history.is_some() {
                return Ok(from_history);
            }
            Ok(ctx
                .last_galvo_setup
                .lock()
                .map_err(|e| lock_err("last_galvo_setup", e))?
                .clone()
                .filter(|r| r.record_id.as_deref() == Some(wanted)))
        }
        None => Ok(ctx
            .last_galvo_setup
            .lock()
            .map_err(|e| lock_err("last_galvo_setup", e))?
            .clone()),
    }
}

/// Start a report from galvo laser setup: a fresh session holding the
/// details and what setup last read, with nothing from an earlier scan.
pub fn stage_galvo_review(
    ctx: &ServiceContext,
    dossier: OnboardingDossierInput,
) -> ServiceResult<()> {
    stage_galvo_review_by_id(ctx, dossier, None)
}

/// Start a report bound to a specific galvo setup/handshake `record_id` when
/// provided, refusing to silently substitute another board's record if missing.
pub fn stage_galvo_review_by_id(
    ctx: &ServiceContext,
    dossier: OnboardingDossierInput,
    record_id: Option<&str>,
) -> ServiceResult<()> {
    let wanted = record_id.map(str::trim).filter(|id| !id.is_empty());
    let record = galvo_setup_record_by_id(ctx, wanted)?.ok_or_else(|| {
        if wanted.is_some() {
            ServiceError::invalid_input(
                "That laser setup read is no longer available. Read the laser again before sending details.",
            )
        } else {
            ServiceError::invalid_input("Run galvo laser setup first.")
        }
    })?;
    stage_galvo_record(ctx, dossier, record)
}

/// Only include the selected JCZ board, or an unambiguous single board.
/// An absent or ambiguous board still permits a model-only report.
pub fn stage_jcz_review(
    ctx: &ServiceContext,
    dossier: OnboardingDossierInput,
    port: &str,
) -> ServiceResult<Option<LaserFingerprint>> {
    let mut boards = super::usb_identity_diagnostics::current_listing()
        .unwrap_or_default()
        .into_iter()
        .filter(|b| {
            b.vendor_id == 0x9588
                && matches!(b.product_id, 0x9899 | 0x9980)
                && (port.is_empty() || port == b.port_path())
        });
    let mut record = GalvoSetupRecord {
        outcome: "JCZ setup".into(),
        ..Default::default()
    };
    if let (Some(mut board), None) = (boards.next(), boards.next()) {
        board.device_version = None;
        record.findings.push(board.summary_line_without_location());
        record.fingerprint = Some(LaserFingerprint {
            key: format!("usb:9588:{:04x}", board.product_id),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(board.vendor_id),
            product_id: Some(board.product_id),
            generic_bridge: false,
            reply_signature: None,
        });
    }
    let fingerprint = record.fingerprint.clone();
    stage_galvo_record(ctx, dossier, record)?;
    Ok(fingerprint)
}

fn stage_galvo_record(
    ctx: &ServiceContext,
    dossier: OnboardingDossierInput,
    record: GalvoSetupRecord,
) -> ServiceResult<()> {
    *ctx.onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))? = Some(OnboardingSessionState {
        revision: Uuid::new_v4(),
        staged_dossier: Some(dossier),
        galvo_setup: Some(record),
        ..OnboardingSessionState::default()
    });
    Ok(())
}

struct ProbeSelection {
    triage: OnboardingTriageResult,
    revision: Uuid,
    port: ObservedSerialPort,
    instances: HashSet<UsbInstance>,
}

impl ProbeSelection {
    fn verify(&self, ctx: &ServiceContext, opener: &dyn SerialProbeOpener) -> ServiceResult<()> {
        opener.verify(&self.port, &self.instances)?;
        ensure_no_active_job(ctx)?;
        let guard = ctx
            .onboarding_session
            .lock()
            .map_err(|e| lock_err("onboarding_session", e))?;
        if guard.as_ref().is_none_or(|s| s.revision != self.revision) {
            return Err(stale_scan());
        }
        Ok(())
    }
}

fn select_probe(ctx: &ServiceContext, port_name: &str) -> ServiceResult<ProbeSelection> {
    ensure_no_active_job(ctx)?;

    let selection = {
        let mut guard = ctx
            .onboarding_session
            .lock()
            .map_err(|e| lock_err("onboarding_session", e))?;
        let session = guard.as_mut().ok_or_else(|| {
            ServiceError::invalid_input(
                "[onboarding_port_not_in_diff] Run the scan before asking the laser.",
            )
        })?;
        let triage = session.triage.clone().ok_or_else(|| {
            ServiceError::invalid_input(
                "[onboarding_port_not_in_diff] Run the scan before asking the laser.",
            )
        })?;
        let port = triage
            .diff
            .serial_ports
            .iter()
            .find(|p| p.port_name == port_name)
            .ok_or_else(|| {
                ServiceError::invalid_input("[onboarding_port_not_in_diff] Port unavailable.")
            })?
            .clone();
        if !matches!(
            triage.summary_code.as_str(),
            "onboarding.triage.serial_needs_probe" | "onboarding.triage.serial_unavailable"
        ) || session
            .raw_diff
            .as_ref()
            .is_some_and(requires_explicit_profile)
        {
            return Err(ServiceError::invalid_input(
                "[onboarding_port_not_in_diff] That port is unavailable for automatic probing.",
            ));
        }
        session.revision = Uuid::new_v4();
        let instances = session
            .usb_instances
            .iter()
            .filter(|dev| dev.could_back(&port))
            .cloned()
            .collect();
        ProbeSelection {
            triage,
            revision: session.revision,
            port,
            instances,
        }
    };

    Ok(selection)
}

pub use beambench_marlin::artisan::ArtisanStatus;

/// A dedicated diagnostic, never a fingerprint or a route to a live profile.
pub fn artisan_status(ctx: &ServiceContext, port_name: &str) -> Option<ArtisanStatus> {
    artisan_status_with(ctx, port_name, &RealSerialProbeOpener)
}

fn artisan_status_with(
    ctx: &ServiceContext,
    port_name: &str,
    opener: &dyn SerialProbeOpener,
) -> Option<ArtisanStatus> {
    let _gate = ctx.controller_connection_gate.try_lock().ok()?;
    if ctx.session.try_lock().ok()?.is_some()
        || ctx.pending_controller_connection.try_lock().ok()?.is_some()
    {
        return None;
    }
    let selected = select_probe(ctx, port_name).ok()?;
    selected.port.vid?;
    selected.port.pid?;
    selected.verify(ctx, opener).ok()?;
    let mut serial = opener.open(port_name, 115_200).ok()?;
    let report = beambench_marlin::artisan::read_status(serial.as_mut(), || {
        selected.verify(ctx, opener).is_ok()
    });
    serial.close().ok()?;
    selected.verify(ctx, opener).ok()?;
    report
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

fn run_safe_probe_with(
    ctx: &ServiceContext,
    port_name: &str,
    opener: &dyn SerialProbeOpener,
    step_timeout: Duration,
    total_budget: Duration,
) -> ServiceResult<OnboardingTriageResult> {
    let selected = select_probe(ctx, port_name)?;
    let mut triage = selected.triage.clone();
    let revision = selected.revision;
    let port = &selected.port;
    let check_selection = || selected.verify(ctx, opener);

    let started = Instant::now();
    let mut settings_lines = Vec::new();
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
        check_selection()?;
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

        check_selection()?;
        let status_bytes = send_and_collect(transport.as_mut(), b"?", step_timeout);
        let status_step = classify_probe_reply(baud, "?", &status_bytes, is_grbl_status_or_banner);
        let grbl_responsive = status_step.outcome == ProbeOutcome::Recognized;
        let stop = status_step.outcome == ProbeOutcome::UnrecognizedReply
            || explicit_profile_name(&status_step.reply_printable);
        transcript.push(status_step);

        if stop {
            let _ = transport.close();
            break;
        }
        if grbl_responsive {
            check_selection()?;
            let info_bytes = send_and_collect(transport.as_mut(), b"$I\n", step_timeout);
            let info_text = printable_reply(&info_bytes);
            if explicit_profile_name(&info_text) {
                let _ = transport.close();
                break;
            }
            let (model, sig) = identify_grbl_family(&info_text, &printable_reply(&status_bytes));
            transcript.push(classify_probe_reply(baud, "$I", &info_bytes, |text| {
                !text.trim().is_empty()
            }));

            check_selection()?;
            let settings_bytes = send_and_collect(transport.as_mut(), b"$$\n", step_timeout);
            // A timeout or the probe byte limit can split a number. Only trust
            // complete lines from the raw reply. The printable transcript replaces
            // invalid bytes with dots, which could turn noise into a decimal point.
            if !is_mostly_unreadable(&settings_bytes)
                && let Some(end) = settings_bytes
                    .iter()
                    .rposition(|b| matches!(b, b'\r' | b'\n'))
                && let Ok(text) = std::str::from_utf8(&settings_bytes[..end])
            {
                parsed_grbl_settings = parse_grbl_settings(text);
                settings_lines = numeric_settings(text);
            }
            transcript.push(classify_probe_reply(baud, "$$", &settings_bytes, |_| {
                parsed_grbl_settings.is_some()
            }));
            matched_adapter = Some(model);
            if lossless_ascii(&status_bytes) && lossless_ascii(&info_bytes) {
                reply_signature = sig;
            }
            let _ = transport.close();
            break;
        }

        let _ = transport.close();
    }

    // Phase 2: fallback `M115` (Marlin / Snapmaker / Smoothieware) only when
    // `?` did not produce a GRBL-responsive stream.
    if matched_adapter.is_none()
        && transcript.iter().all(|s| {
            matches!(
                s.outcome,
                ProbeOutcome::Silent | ProbeOutcome::OpenFailed | ProbeOutcome::UnreadableBytes
            )
        })
    {
        for &baud in MARLIN_FALLBACK_BAUDS {
            if started.elapsed() >= total_budget || open_failed_bauds.contains(&baud) {
                continue;
            }
            check_selection()?;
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

            check_selection()?;
            let m115_bytes = send_and_collect(transport.as_mut(), b"M115\n", step_timeout);
            let m115_text = printable_reply(&m115_bytes);
            let identified = identify_m115_firmware(&m115_text);
            let step = classify_probe_reply(baud, "M115", &m115_bytes, |_| identified.is_some());
            transcript.push(step);
            let _ = transport.close();

            if let Some((model, sig)) = identified {
                matched_adapter = Some(model);
                if lossless_ascii(&m115_bytes) && matches!(m115_bytes.last(), Some(b'\n' | b'\r')) {
                    reply_signature = sig;
                }
                break;
            }
        }
    }

    check_selection()?;
    triage.fingerprint = probed_fingerprint(&triage.diff, port);
    triage.probe_transcript = transcript;
    triage.parsed_grbl_settings = parsed_grbl_settings;
    if let Some(model) = matched_adapter {
        triage.matched_adapter = Some(model);
        triage.tier = OnboardingTier::KnownProtocol;
        triage.summary_code = "onboarding.triage.known_protocol".to_owned();
    } else if triage
        .probe_transcript
        .iter()
        .all(|step| step.outcome == ProbeOutcome::OpenFailed)
    {
        triage.tier = OnboardingTier::KnownTransportNeedsReview;
        triage.summary_code = "onboarding.triage.serial_unavailable".into();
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
    if let Some(fp) = triage.fingerprint.as_mut() {
        fp.reply_signature.clone_from(&reply_signature);
    }

    let mut guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard
        .as_mut()
        .filter(|s| s.revision == revision)
        .ok_or_else(stale_scan)?;
    session.revision = Uuid::new_v4();
    session.probed_port = Some(port_name.to_owned());
    session.settings_lines = settings_lines;
    session.verified_signature = reply_signature;
    session.triage = Some(triage.clone());

    Ok(triage)
}

fn numeric_settings(text: &str) -> Vec<String> {
    static SETTING: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\$[0-9]{1,5}=-?[0-9]{1,12}(?:\.[0-9]{1,12})?$").unwrap()
    });
    text.lines()
        .filter_map(|s| s.split_whitespace().next())
        .filter(|s| SETTING.is_match(s))
        .map(str::to_owned)
        .collect()
}

fn scrubbed_reply(step: &OnboardingProbeStep) -> serde_json::Value {
    static IDENTIFIER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:s/?n|serial(?:[_ ]?(?:no|number))?|ssid|uuid|mac|pwd|password|token|secret|key|user)\s*[:= ]\s*[^\r\n]*|\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b|\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b").unwrap()
    });
    let text = scrub_text(&step.reply_printable);
    let clean = IDENTIFIER.replace_all(&text, "<redacted>");
    // Never leave a reversible copy of redacted text in the hex field.
    let hex = if clean == step.reply_printable && !clean.contains("<redacted>") {
        Some(&step.reply_hex)
    } else {
        None
    };
    json!({"baud":step.baud,"sent":step.sent,"outcome":step.outcome,"reply_printable":clean,"reply_hex":hex})
}

/// Local preview only. An explicit request can open the one selected USB
/// device to read cached descriptors. Never claim an interface or send data.
pub fn discovery_details(ctx: &ServiceContext) -> ServiceResult<serde_json::Value> {
    discovery_details_with(ctx, || nusb::list_devices().wait().ok())
}

fn discovery_details_with<I: Iterator<Item = nusb::DeviceInfo>>(
    ctx: &ServiceContext,
    list: impl FnOnce() -> Option<I>,
) -> ServiceResult<serde_json::Value> {
    ensure_no_active_job(ctx)?;
    let (revision, mut details, selected, instances) = {
        let guard = ctx
            .onboarding_session
            .lock()
            .map_err(|e| lock_err("onboarding_session", e))?;
        let s = guard.as_ref().ok_or_else(stale_scan)?;
        let t = s.triage.as_ref().ok_or_else(stale_scan)?;
        let replies: Vec<_> = t
            .probe_transcript
            .iter()
            .filter(|p| !p.reply_hex.is_empty())
            .map(scrubbed_reply)
            .collect();
        let selected = match t.diff.usb_devices.as_slice() {
            [d] => Some(d.clone()),
            _ => None,
        };
        (
            s.revision,
            json!({"serial":replies,"grbl_settings":s.settings_lines}),
            selected,
            s.usb_instances.clone(),
        )
    };
    if let Some(d) = selected {
        // A user may disconnect the laser before reviewing the recorded
        // replies. Never substitute a new device on the same port.
        let info = list().and_then(|mut devices| {
            devices.find(|info| {
                info.vendor_id() == d.vendor_id
                    && info.product_id() == d.product_id
                    && usb_bus_id(info) == d.bus_id
                    && usb_port_numbers(info) == d.port_numbers
                    && instances.contains(&UsbInstance::from_info(info))
            })
        });
        if let Some(info) = info {
            let mut endpoints = Vec::new();
            if let Ok(device) = info.open().wait()
                && let Ok(config) = device.active_configuration()
            {
                for interface in config.interface_alt_settings() {
                    for ep in interface
                        .endpoints()
                        .take(64usize.saturating_sub(endpoints.len()))
                    {
                        endpoints.push(json!({"interface":interface.interface_number(), "alternate":interface.alternate_setting(),
                        "address":ep.address(), "direction":format!("{:?}",ep.direction()),
                        "transfer_type":format!("{:?}",ep.transfer_type()),"wMaxPacketSize":ep.max_packet_size_raw()}));
                    }
                }
            }
            details["usb"] = json!({"vendor_id":d.vendor_id,"product_id":d.product_id,"bcdDevice":info.device_version(),"endpoints":endpoints});
        } else if details["serial"].as_array().is_none_or(Vec::is_empty)
            && details["grbl_settings"]
                .as_array()
                .is_none_or(Vec::is_empty)
        {
            return Err(stale_scan());
        }
    }
    if ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?
        .as_ref()
        .is_none_or(|s| s.revision != revision)
    {
        return Err(stale_scan());
    }
    Ok(details)
}

pub fn clear_onboarding_session(ctx: &ServiceContext) {
    if let Ok(mut guard) = ctx.onboarding_session.lock() {
        *guard = None;
    }
}

/// Save a new, inactive draft. The caller's connection details are a stale
/// selection check only. The probe in the current session supplies the values.
pub fn create_draft_profile_from_session(
    ctx: &ServiceContext,
    dossier: &OnboardingDossierInput,
    expected_port: &str,
    expected_adapter: ControllerModel,
    expected_baud: u32,
) -> ServiceResult<MachineProfile> {
    let guard = ctx
        .onboarding_session
        .lock()
        .map_err(|e| lock_err("onboarding_session", e))?;
    let session = guard.as_ref().ok_or_else(stale_scan)?;
    let triage = session.triage.as_ref().ok_or_else(stale_scan)?;
    if session.probed_port.as_deref() != Some(expected_port)
        || !triage
            .diff
            .serial_ports
            .iter()
            .any(|port| port.port_name == expected_port)
        || triage.tier != OnboardingTier::KnownProtocol
        || triage.matched_adapter != Some(expected_adapter)
    {
        return Err(stale_scan());
    }
    let profile = draft_profile(dossier, triage)?;
    if profile.default_baud_rate != expected_baud {
        return Err(stale_scan());
    }
    drop(guard);
    super::profiles::insert_draft_profile(ctx, profile)
}

fn draft_axis(reported: Option<f64>, stated: Option<f64>) -> ServiceResult<f64> {
    let range = 20.0..=3000.0;
    let invalid = || {
        ServiceError::invalid_input(
            "[onboarding_draft_workspace] Enter a work area between 20 and 3000 mm on each axis.",
        )
    };
    if stated.is_some_and(|size| !range.contains(&size)) {
        return Err(invalid());
    }
    // Controller travel can be an unconfigured default. Never expand the
    // stated area, and never substitute a generic bed when both are missing.
    match (reported.filter(|size| range.contains(size)), stated) {
        (Some(a), Some(b)) => Ok(a.min(b)),
        (Some(size), None) | (None, Some(size)) => Ok(size),
        (None, None) => Err(invalid()),
    }
}

fn draft_profile(
    dossier: &OnboardingDossierInput,
    triage: &OnboardingTriageResult,
) -> ServiceResult<MachineProfile> {
    let model = dossier.brand_and_model.trim();
    if model.is_empty() || model.chars().count() > 128 || model.chars().any(char::is_control) {
        return Err(ServiceError::invalid_input(
            "[onboarding_draft_model] Enter a single-line model name of up to 128 characters.",
        ));
    }
    let adapter = triage.matched_adapter.ok_or_else(stale_scan)?;
    let (firmware, query) = match adapter {
        ControllerModel::Grbl => ("grbl", "?"),
        ControllerModel::FluidNc => ("fluid_nc", "?"),
        ControllerModel::GrblHal => ("grbl_hal", "?"),
        ControllerModel::Marlin => ("marlin", "M115"),
        ControllerModel::Snapmaker => ("snapmaker", "M115"),
        ControllerModel::Smoothieware => ("smoothieware", "M115"),
        _ => return Err(stale_scan()),
    };
    let reply = triage
        .probe_transcript
        .iter()
        .find(|step| step.sent == query && step.outcome == ProbeOutcome::Recognized)
        .ok_or_else(stale_scan)?;
    let settings = triage
        .parsed_grbl_settings
        .as_ref()
        .filter(|_| query == "?");
    // M115 identifies firmware only. Use those adapters' draft defaults,
    // never a GRBL power scale. A GRBL response needs a usable $30.
    let s_value_max = match adapter {
        ControllerModel::Marlin | ControllerModel::Snapmaker => {
            beambench_marlin::MarlinPowerScale::default().maximum()
        }
        ControllerModel::Smoothieware => {
            beambench_smoothieware::SmoothiewarePowerScale::default().maximum_s_value as u32
        }
        _ => settings
            .and_then(|s| s.s_value_max)
            .filter(|v| *v > 0)
            .ok_or_else(|| {
                ServiceError::invalid_input(
                    "[onboarding_draft_power] The controller did not report a usable power maximum.",
                )
            })?,
    };
    // $32 is a controller setting. Preserve the observation without changing
    // power commands, inferring a non-laser machine, or writing any settings.
    let notes = settings
        .and_then(|s| s.laser_mode)
        .map(|enabled| format!("$32={}", u8::from(enabled)))
        .unwrap_or_default();
    Ok(MachineProfile {
        name: model.to_owned(),
        firmware_type: firmware.to_owned(),
        default_baud_rate: reply.baud,
        bed_width_mm: draft_axis(
            settings.and_then(|s| s.travel_x_mm),
            dossier.workspace_mm.map(|size| size[0]),
        )?,
        bed_height_mm: draft_axis(
            settings.and_then(|s| s.travel_y_mm),
            dossier.workspace_mm.map(|size| size[1]),
        )?,
        s_value_max,
        notes,
        air_assist_on_gcode: String::new(),
        air_assist_off_gcode: String::new(),
        ..MachineProfile::default()
    })
}

/// Remember a laser across port moves. Shared bridges require matching model evidence.
pub fn remember_laser(
    ctx: &ServiceContext,
    fingerprint: LaserFingerprint,
    dossier: &OnboardingDossierInput,
    mark_report_sent: bool,
) -> ServiceResult<RememberedLaser> {
    remember_laser_with_report(ctx, fingerprint, dossier, mark_report_sent, None)
}

/// Remember a laser and, when a report was just sent, record its report ID so
/// follow-up captures can link back automatically.
pub fn remember_laser_with_report(
    _ctx: &ServiceContext,
    fingerprint: LaserFingerprint,
    dossier: &OnboardingDossierInput,
    mark_report_sent: bool,
    report_id: Option<&str>,
) -> ServiceResult<RememberedLaser> {
    let cleaned_report_id = report_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 64);
    remember(
        fingerprint,
        dossier.brand_and_model.trim(),
        mark_report_sent,
        cleaned_report_id,
        None,
    )
}

/// The USB identity of every galvo laser with a BSL board.
const BSL_BOARD_KEY: &str = "usb:04b4:1004";

/// Remember a galvo laser with a BSL board by what setup read from it.
pub fn remember_galvo_laser(
    _ctx: &ServiceContext,
    shape: &BslSetupShape,
) -> ServiceResult<RememberedLaser> {
    let signature = shape.signature();
    let fingerprint = LaserFingerprint {
        key: BSL_BOARD_KEY.to_owned(),
        transport: FingerprintTransport::RawUsb,
        vendor_id: Some(0x04b4),
        product_id: Some(0x1004),
        generic_bridge: false,
        reply_signature: Some(signature.clone()),
    };
    // When multiple distinct named lasers already share this board signature
    // (exact match, or agreeing signatures when the incoming read has no board
    // name), an unnamed setup read cannot tell which one is plugged in; do not
    // persist an orphaned unnamed entry that would emit duplicate support
    // notifications. Subsequent named saves or follow-up reports still match or
    // create the right named entry.
    let existing = persist::load_onboarding_lasers();
    let named_matches = existing
        .iter()
        .filter(|laser| {
            laser.fingerprint.key == BSL_BOARD_KEY
                && !laser.brand_and_model.trim().is_empty()
                && signature_of(&laser.fingerprint).is_some_and(|old| {
                    old == signature
                        || (board_unknown(&signature) && signatures_agree(old, &signature))
                })
        })
        .count();
    if named_matches >= 2 {
        return Ok(RememberedLaser {
            id: Uuid::new_v4().to_string(),
            fingerprint,
            brand_and_model: String::new(),
            first_seen: Utc::now().to_rfc3339(),
            last_report_sent: None,
            last_report_id: None,
            dismissed_notice_version: None,
            wave_done: 0,
            recordings_sent: Vec::new(),
            steps_passed: Vec::new(),
            galvo_shape: Some(shape.clone()),
            galvo_facts_seen: Vec::new(),
        });
    }
    remember(fingerprint, "", false, None, Some(shape.clone()))
}

/// Give the remembered galvo laser with `signature` the name it was saved
/// with. An empty name, or no such laser, changes nothing. Never overwrites a
/// differently-named remembered laser or carries its report history onto a
/// second laser sharing the same board signature.
pub fn name_galvo_laser(_ctx: &ServiceContext, signature: &str, name: &str) -> ServiceResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(());
    }
    let mut lasers = persist::load_onboarding_lasers();
    let matches_sig = |laser: &RememberedLaser| {
        laser.fingerprint.key == BSL_BOARD_KEY
            && signature_of(&laser.fingerprint)
                .is_some_and(|old| old == signature || signatures_agree(old, signature))
    };

    // 1. Already remembered under this same model name and signature: keep in place.
    if let Some(existing) = lasers
        .iter_mut()
        .find(|laser| matches_sig(laser) && laser.brand_and_model.trim().eq_ignore_ascii_case(name))
    {
        name.clone_into(&mut existing.brand_and_model);
        return persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence);
    }

    // 2. An unnamed setup read matching this signature: name it in place.
    if let Some(index) = only_one(
        lasers
            .iter()
            .enumerate()
            .filter(|(_, laser)| matches_sig(laser) && laser.brand_and_model.trim().is_empty()),
    )
    .map(|(index, _)| index)
    {
        name.clone_into(&mut lasers[index].brand_and_model);
        return persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence);
    }

    // 3. Another named laser already holds this signature (e.g. PM 30W vs PM 50W):
    // leave the existing laser and its report history untouched, and create a
    // clean remembered entry for this newly saved laser. If `signature` has no
    // board name and multiple distinct boards agree with it, preserve the
    // unknown board identity rather than inheriting the first board's name.
    let exact_template = lasers
        .iter()
        .find(|laser| {
            laser.fingerprint.key == BSL_BOARD_KEY
                && signature_of(&laser.fingerprint) == Some(signature)
        })
        .cloned();
    let (template, ambiguous_board) = if let Some(template) = exact_template {
        (template, false)
    } else {
        let agreeing: Vec<&RememberedLaser> =
            lasers.iter().filter(|laser| matches_sig(laser)).collect();
        let Some(first) = agreeing.first().copied() else {
            return Ok(());
        };
        let distinct_boards: std::collections::BTreeSet<&str> = agreeing
            .iter()
            .filter_map(|laser| signature_of(&laser.fingerprint))
            .filter_map(split_board)
            .map(|(board, _)| board)
            .filter(|board| *board != "-")
            .collect();
        (
            first.clone(),
            board_unknown(signature) && distinct_boards.len() > 1,
        )
    };
    let mut fingerprint = template.fingerprint;
    let mut galvo_shape = template.galvo_shape;
    if ambiguous_board {
        fingerprint.reply_signature = Some(signature.to_owned());
        if let Some(shape) = galvo_shape.as_mut() {
            shape.board_name = None;
        }
    } else if fingerprint
        .reply_signature
        .as_deref()
        .is_none_or(board_unknown)
        && !board_unknown(signature)
    {
        fingerprint.reply_signature = Some(signature.to_owned());
    }
    lasers.push(RememberedLaser {
        id: Uuid::new_v4().to_string(),
        fingerprint,
        brand_and_model: name.to_owned(),
        first_seen: Utc::now().to_rfc3339(),
        last_report_sent: None,
        last_report_id: None,
        dismissed_notice_version: None,
        wave_done: 0,
        recordings_sent: Vec::new(),
        steps_passed: Vec::new(),
        galvo_shape,
        galvo_facts_seen: Vec::new(),
    });
    persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence)
}

/// Galvo setup has just run with these catalog facts, so a later catalog
/// that carries them again is not news for this laser.
pub fn galvo_setup_ran(signature: &str, facts: &[String]) -> ServiceResult<()> {
    galvo_setup_ran_for_name(signature, "", facts)
}

/// Record the catalog facts a named galvo setup save ran with, targeting only
/// the matching `(signature, name)` laser when `name` is non-empty so another
/// model sharing the same board signature is never touched.
pub fn galvo_setup_ran_for_name(
    signature: &str,
    name: &str,
    facts: &[String],
) -> ServiceResult<()> {
    let mut lasers = persist::load_onboarding_lasers();
    let trimmed = name.trim();
    let index = if trimmed.is_empty() {
        galvo_laser_at(&lasers, signature)
    } else {
        lasers
            .iter()
            .position(|laser| {
                laser.fingerprint.key == BSL_BOARD_KEY
                    && laser.brand_and_model.trim().eq_ignore_ascii_case(trimmed)
                    && signature_of(&laser.fingerprint)
                        .is_some_and(|old| old == signature || signatures_agree(old, signature))
            })
            .or_else(|| galvo_laser_at(&lasers, signature))
    };
    let Some(laser) = index.map(|index| &mut lasers[index]) else {
        return Ok(());
    };
    laser.galvo_facts_seen = facts.to_vec();
    persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence)
}

/// The remembered galvo laser a setup read with `signature` is.
fn galvo_laser_at(lasers: &[RememberedLaser], signature: &str) -> Option<usize> {
    let galvo = lasers
        .iter()
        .enumerate()
        .filter(|(_, laser)| laser.fingerprint.key == BSL_BOARD_KEY);
    let signed = |laser: &RememberedLaser| laser.fingerprint.reply_signature.clone();
    only_one(
        galvo
            .clone()
            .filter(|(_, laser)| signed(laser).as_deref() == Some(signature)),
    )
    .or_else(|| {
        only_one(galvo.filter(|(_, laser)| {
            signed(laser).is_some_and(|old| signatures_agree(&old, signature))
        }))
    })
    .map(|(index, _)| index)
}

fn only_one<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    match (items.next(), items.next()) {
        (Some(item), None) => Some(item),
        _ => None,
    }
}

/// The board name and the rest of a galvo setup signature.
fn split_board(signature: &str) -> Option<(&str, &str)> {
    signature.strip_prefix("bsl1;board=")?.split_once(';')
}

/// Whether a galvo setup signature was read without the board's name.
fn board_unknown(signature: &str) -> bool {
    split_board(signature).is_some_and(|(board, _)| board == "-")
}

/// Two setup reads of one galvo laser: the same files, and the same board
/// name unless one read could not get it.
fn signatures_agree(old: &str, new: &str) -> bool {
    old == new
        || match (split_board(old), split_board(new)) {
            (Some((old_board, old_files)), Some((new_board, new_files))) => {
                old_files == new_files && (old_board == "-" || new_board == "-")
            }
            _ => false,
        }
}

fn signature_of(fp: &LaserFingerprint) -> Option<&str> {
    fp.reply_signature
        .as_deref()
        .filter(|signature| !signature.trim().is_empty())
}

fn models_compatible(old_model: &str, new_model: &str) -> bool {
    let old = old_model.trim();
    let new = new_model.trim();
    old.is_empty() || new.is_empty() || old.eq_ignore_ascii_case(new)
}

fn is_known_g3_signature(signature: &str) -> bool {
    split_board(signature).is_some_and(|(board, files)| {
        board == "SEA-LASER"
            && files.split(';').any(|segment| segment.contains("=0:"))
            && files.split(';').any(|segment| segment.contains("=3:"))
    })
}

fn looks_like_g3_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.contains("g3") || lower.contains("gweike")
}

/// Whether a remembered BSL signature is compatible with a user-supplied model
/// name on a shared VID:PID (such as `04b4:1004`). Prevents a Gweike G3 from
/// ever matching an ACMER/Atomstack entry (or vice versa) in either direction.
fn signature_compatible_with_model(signature: &str, model: &str) -> bool {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return true;
    }
    if is_known_g3_signature(signature) {
        return looks_like_g3_model(trimmed);
    }
    if let Some((board, _)) = split_board(signature)
        && board != "-"
        && !board.eq_ignore_ascii_case("SEA-LASER")
    {
        let board_lower = board.to_ascii_lowercase();
        let model_lower = trimmed.to_ascii_lowercase();
        if !model_lower.contains(&board_lower) && !board_lower.contains(&model_lower) {
            return false;
        }
    }
    true
}

/// The remembered laser `new` is, for a USB identity many lasers share.
/// Two signatures must agree. Distinct model names on a shared VID:PID
/// (such as two different lasers using 04b4:1004) are never merged.
fn same_shared_board(
    lasers: &[RememberedLaser],
    new: &LaserFingerprint,
    new_model: &str,
) -> Option<usize> {
    let same_key = |laser: &&RememberedLaser| laser.fingerprint.key == new.key;
    let compatible = |laser: &RememberedLaser| models_compatible(&laser.brand_and_model, new_model);
    let position = |wanted: &dyn Fn(&RememberedLaser) -> bool| {
        lasers
            .iter()
            .position(|laser| same_key(&laser) && wanted(laser))
    };
    let unsigned = |laser: &RememberedLaser| signature_of(&laser.fingerprint).is_none();
    match signature_of(new) {
        Some(signature) => {
            let trimmed_model = new_model.trim();
            let exact = if trimmed_model.is_empty() {
                // An unnamed board read prefers an existing unnamed entry with
                // the same signature, or a unique named entry — never picking
                // arbitrarily between two differently-named models sharing a
                // board signature (e.g. ACMER PM 30W vs PM 50W).
                position(&|laser| {
                    signature_of(&laser.fingerprint) == Some(signature)
                        && laser.brand_and_model.trim().is_empty()
                })
                .or_else(|| {
                    only_one(lasers.iter().enumerate().filter(|(_, laser)| {
                        same_key(laser) && signature_of(&laser.fingerprint) == Some(signature)
                    }))
                    .map(|(index, _)| index)
                })
            } else {
                position(&|laser| {
                    signature_of(&laser.fingerprint) == Some(signature)
                        && laser
                            .brand_and_model
                            .trim()
                            .eq_ignore_ascii_case(trimmed_model)
                })
                .or_else(|| {
                    only_one(lasers.iter().enumerate().filter(|(_, laser)| {
                        same_key(laser)
                            && laser
                                .brand_and_model
                                .trim()
                                .eq_ignore_ascii_case(trimmed_model)
                            && signature_of(&laser.fingerprint)
                                .is_some_and(|old| signatures_agree(old, signature))
                    }))
                    .map(|(index, _)| index)
                })
                .or_else(|| {
                    only_one(lasers.iter().enumerate().filter(|(_, laser)| {
                        same_key(laser)
                            && signature_of(&laser.fingerprint) == Some(signature)
                            && laser.brand_and_model.trim().is_empty()
                    }))
                    .map(|(index, _)| index)
                })
            };
            exact
                .or_else(|| {
                    // The same laser read once without the board's name, still
                    // requiring compatible model names.
                    only_one(lasers.iter().enumerate().filter(|(_, laser)| {
                        same_key(laser)
                            && compatible(laser)
                            && signature_of(&laser.fingerprint)
                                .is_some_and(|old| signatures_agree(old, signature))
                    }))
                    .map(|(index, _)| index)
                })
                .or_else(|| {
                    // Only upgrade an unsigned shared-board entry when there is a single
                    // model- and signature-compatible candidate.
                    only_one(lasers.iter().enumerate().filter(|(_, laser)| {
                        same_key(laser)
                            && unsigned(laser)
                            && compatible(laser)
                            && signature_compatible_with_model(signature, &laser.brand_and_model)
                    }))
                    .map(|(index, _)| index)
                })
        }
        None => position(&|laser| {
            !new_model.trim().is_empty()
                && laser
                    .brand_and_model
                    .trim()
                    .eq_ignore_ascii_case(new_model.trim())
        })
        .or_else(|| {
            if new_model.trim().is_empty() {
                only_one(
                    lasers
                        .iter()
                        .enumerate()
                        .filter(|(_, laser)| same_key(laser) && unsigned(laser)),
                )
                .map(|(index, _)| index)
            } else {
                position(&|laser| unsigned(laser) && compatible(laser))
            }
        })
        .or_else(|| {
            // An unsigned scan on a shared VID:PID can only attach to an
            // existing signed laser when it is the sole remembered laser on
            // that board key AND compatible with both model and signature.
            only_one(
                lasers
                    .iter()
                    .enumerate()
                    .filter(|(_, laser)| same_key(laser)),
            )
            .filter(|(_, laser)| {
                compatible(laser)
                    && signature_of(&laser.fingerprint)
                        .is_none_or(|sig| signature_compatible_with_model(sig, new_model))
            })
            .map(|(index, _)| index)
        }),
    }
}

fn is_shared_board(fp: &LaserFingerprint) -> bool {
    fp.vendor_id
        .zip(fp.product_id)
        .is_some_and(|(vid, pid)| is_shared_board_vid_pid(vid, pid))
}

/// Whether `old` and `new` are the same laser. A shared serial chip needs the
/// same model and signatures that do not disagree.
fn same_laser(
    old: &LaserFingerprint,
    old_model: &str,
    new: &LaserFingerprint,
    new_model: &str,
) -> bool {
    if old.key != new.key {
        return false;
    }
    !(old.generic_bridge || new.generic_bridge)
        || (old_model.trim().eq_ignore_ascii_case(new_model)
            && !new_model.is_empty()
            && match (&old.reply_signature, &new.reply_signature) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            })
}

fn remember(
    fingerprint: LaserFingerprint,
    brand_and_model: &str,
    mark_report_sent: bool,
    report_id: Option<&str>,
    galvo_shape: Option<BslSetupShape>,
) -> ServiceResult<RememberedLaser> {
    let mut lasers = persist::load_onboarding_lasers();
    let now = Utc::now().to_rfc3339();
    let brand_and_model = brand_and_model.to_owned();

    let index = if is_shared_board(&fingerprint) {
        same_shared_board(&lasers, &fingerprint, &brand_and_model)
    } else {
        lasers.iter().position(|item| {
            same_laser(
                &item.fingerprint,
                &item.brand_and_model,
                &fingerprint,
                &brand_and_model,
            )
        })
    };
    let updated = if let Some(existing) = index.map(|index| &mut lasers[index]) {
        let mut fingerprint = fingerprint;
        let mut galvo_shape = galvo_shape;
        // A read without the board's name keeps the name an earlier read found.
        let board_was_known = match (
            fingerprint.reply_signature.as_deref(),
            existing.fingerprint.reply_signature.as_deref(),
        ) {
            (Some(new), Some(old)) => board_unknown(new) && !board_unknown(old),
            _ => false,
        };
        if fingerprint.reply_signature.is_none() || board_was_known {
            fingerprint
                .reply_signature
                .clone_from(&existing.fingerprint.reply_signature);
        }
        if board_was_known
            && let (Some(shape), Some(old)) = (galvo_shape.as_mut(), existing.galvo_shape.as_ref())
        {
            shape.board_name.clone_from(&old.board_name);
        }
        existing.fingerprint = fingerprint;
        if !brand_and_model.is_empty() {
            existing.brand_and_model = brand_and_model;
        }
        if mark_report_sent {
            existing.last_report_sent = Some(now);
            if let Some(id) = report_id {
                existing.last_report_id = Some(id.to_owned());
            }
        }
        if galvo_shape.is_some() {
            existing.galvo_shape = galvo_shape;
        }
        existing.clone()
    } else {
        let entry = RememberedLaser {
            id: Uuid::new_v4().to_string(),
            fingerprint,
            brand_and_model,
            first_seen: now.clone(),
            last_report_sent: mark_report_sent.then_some(now),
            last_report_id: mark_report_sent
                .then(|| report_id.map(str::to_owned))
                .flatten(),
            dismissed_notice_version: None,
            wave_done: 0,
            recordings_sent: Vec::new(),
            steps_passed: Vec::new(),
            galvo_shape,
            galvo_facts_seen: Vec::new(),
        };
        lasers.push(entry.clone());
        entry
    };

    persist::save_onboarding_lasers(&lasers).map_err(ServiceError::persistence)?;
    Ok(updated)
}

/// Later: hide this laser's news until the app or the laser catalog changes.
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
    let serial = super::laser_catalog::current_catalog().serial;
    laser.dismissed_notice_version =
        Some(super::onboarding_progress::notice_key(app_version, serial));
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

/// Scrub string values before JSON escaping. Only reply_to_email is an explicit contact field.
pub(super) fn scrub_text(raw: &str) -> String {
    static PRIVATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(/dev/(?:cu\.|tty|serial/)[^\s,]*|\b(?:enx|wlx)[a-f0-9]{12}\b|[^\s@]+@[^\s@]+|(?:token|password|api[_-]?key|authorization|secret)\s*[:=]\s*(?:bearer\s+)?\S+|https?://[^\s?#]+[?#]\S+)"
        ).expect("valid onboarding redaction pattern")
    });
    PRIVATE
        .replace_all(&scrub_string(raw), "<redacted>")
        .into_owned()
}

pub(super) fn scrub_fields(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) => *s = scrub_text(s),
        serde_json::Value::Array(items) => items.iter_mut().for_each(scrub_fields),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(scrub_fields),
        _ => {}
    }
}

/// Format the active onboarding session and dossier into bounded, scrubbed
/// `DiagnosticLogEntry` lines under target `"machine_onboarding"`.
pub fn format_log_entries(session: &OnboardingSessionState, ts: &str) -> Vec<DiagnosticLogEntry> {
    let mut entries = Vec::new();
    let mut push_json = |mut value: serde_json::Value| {
        if entries.len() >= MAX_ONBOARDING_LOG_ENTRIES {
            return;
        }
        scrub_fields(&mut value);
        let mut message = value.to_string();
        if message.chars().count() > MAX_ONBOARDING_LOG_MESSAGE_CHARS {
            // The full text is also in the report title and notes. Keep
            // structured answers even when the expanded text is too long.
            if value["kind"] == "dossier" {
                for key in ["notes", "manual_url", "laser_sources", "brand_and_model"] {
                    value[key] = serde_json::Value::Null;
                    value["truncated"] = true.into();
                    message = value.to_string();
                    if message.chars().count() <= MAX_ONBOARDING_LOG_MESSAGE_CHARS {
                        break;
                    }
                }
            } else {
                message = json!({"kind":value["kind"], "truncated":true}).to_string();
            }
        }
        entries.push(DiagnosticLogEntry {
            ts: ts.to_owned(),
            level: "info".to_owned(),
            target: ONBOARDING_LOG_TARGET.to_owned(),
            message,
        });
    };

    if let Some(triage) = &session.triage {
        let mut fingerprint = triage
            .fingerprint
            .clone()
            .filter(|_| triage.summary_code != BLIND_SCAN);
        if let Some(fp) = &mut fingerprint
            && (triage.tier != OnboardingTier::KnownProtocol
                || fp.reply_signature != session.verified_signature)
        {
            fp.reply_signature = None;
        }
        push_json(json!({
            "kind": "triage",
            "tier": triage.tier,
            "summary_code": triage.summary_code,
            "matched_adapter": triage.matched_adapter,
            "driver_warning_code": triage.driver_warning_code,
            "fingerprint": fingerprint,
            "unchanged_count": triage.diff.unchanged_count,
            "parsed_grbl_settings": triage.parsed_grbl_settings,
        }));
    }

    // Reserve space for the questionnaire before any variable-length lists.
    if let Some(dossier) = &session.staged_dossier {
        let bounded_notes: String = scrub_text(&dossier.notes).chars().take(600).collect();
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
    if let Some(record) = &session.galvo_setup {
        for entry in galvo_setup_entries(record) {
            push_json(entry);
        }
    }
    if let Some(triage) = &session.triage {
        for dev in &triage.diff.usb_devices {
            push_json(json!({
                "kind": "usb",
                "device": dev,
            }));
        }
        for (i, port) in triage.diff.serial_ports.iter().enumerate() {
            let mut port = port.clone();
            port.port_name = format!("port-{}", i + 1);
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
        for (i, net) in triage.diff.network_interfaces.iter().enumerate() {
            let mut net = net.clone();
            net.name = format!("interface-{}", i + 1);
            push_json(json!({
                "kind": "network",
                "interface": net,
            }));
        }
        for step in &triage.probe_transcript {
            // Raw replies, including hex, can expose device identifiers or credentials.
            push_json(json!({
                "kind": "probe_step",
                "baud": step.baud,
                "sent": step.sent,
                "outcome": step.outcome,
            }));
        }
    }

    entries
}

const BLIND_SCAN: &str = "onboarding.triage.blind_scan";

fn hide_controller_hints(triage: &mut OnboardingTriageResult) {
    triage.summary_code = BLIND_SCAN.into();
    if triage.tier != OnboardingTier::NoDeviceDetected {
        triage.tier = OnboardingTier::UnknownProtocol;
    }
    triage.matched_adapter = None;
    // Keep the selected hardware key locally so a neutral report can receive news.
    triage.fingerprint =
        beambench_discovery::hardware_snapshot::fingerprint_from_diff(&triage.diff);
    triage.parsed_grbl_settings = None;
    for device in &mut triage.diff.usb_devices {
        device.known_hint = None;
    }
}

/// What galvo setup read, as report entries: the outcome first, then the
/// findings, as many to an entry as fit its size.
fn galvo_setup_entries(record: &GalvoSetupRecord) -> Vec<serde_json::Value> {
    const MAX_FINDING_CHARS: usize = 600;
    let fits = |value: &serde_json::Value| {
        value.to_string().chars().count() <= MAX_ONBOARDING_LOG_MESSAGE_CHARS
    };
    let mut entries = vec![json!({
        "kind": "galvo_setup",
        "outcome": scrub_text(&record.outcome).chars().take(MAX_FINDING_CHARS).collect::<String>(),
    })];
    if let Some(fp) = &record.fingerprint {
        entries.push(json!({"kind":"galvo_setup", "fingerprint":fp}));
    }
    if let Some(shape) = &record.shape {
        let whole = json!({"kind":"galvo_setup", "shape":shape});
        if fits(&whole) {
            entries.push(whole);
        } else {
            for file in &shape.files {
                entries.push(json!({"kind":"galvo_setup","shape":{"board_name":shape.board_name,"files":[file]}}));
            }
        }
    }
    let mut chunk: Vec<String> = Vec::new();
    for finding in &record.findings {
        let finding: String = scrub_text(finding)
            .chars()
            .take(MAX_FINDING_CHARS)
            .collect();
        let mut next = chunk.clone();
        next.push(finding.clone());
        if !chunk.is_empty() && !fits(&json!({"kind": "galvo_setup", "findings": next})) {
            entries.push(json!({"kind": "galvo_setup", "findings": chunk}));
            chunk = vec![finding];
        } else {
            chunk = next;
        }
    }
    if !chunk.is_empty() {
        entries.push(json!({"kind": "galvo_setup", "findings": chunk}));
    }
    entries
}

fn classify_selection(filtered: &HardwareDiff, raw: &HardwareDiff) -> OnboardingTriageResult {
    let mut triage = classify_hardware_diff(filtered);
    enrich_platform_driver_warnings(&mut triage);
    // Removing a USB row must not unlock its restricted serial endpoint.
    if requires_explicit_profile(raw)
        && triage.summary_code == "onboarding.triage.serial_needs_probe"
    {
        triage.tier = OnboardingTier::UnknownProtocol;
        triage.summary_code = "onboarding.triage.explicit_profile".into();
    }
    triage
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
    let limit = if payload == b"$$\n" {
        MAX_SETTINGS_BYTES
    } else {
        MAX_ONBOARDING_PROBE_REPLY_BYTES
    };

    while Instant::now() < deadline && collected.len() < limit {
        match transport.read_available() {
            Ok(bytes) if !bytes.is_empty() => {
                let remaining = limit - collected.len();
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

// A dot inserted by printable_reply must never become a version separator.
fn lossless_ascii(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|b| matches!(b, 0x20..=0x7e | b'\r' | b'\n'))
}

fn printable_reply(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            b'\r' | b'\n' => '\n',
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
    let retained = &bytes[..bytes.len().min(MAX_ONBOARDING_PROBE_REPLY_BYTES)];
    let reply_printable = printable_reply(retained);
    let reply_hex = hex_reply(retained);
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

fn explicit_profile_name(text: &str) -> bool {
    let name: String = text
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    ["laserpecker", "xtool", "makeblock"]
        .iter()
        .any(|brand| name.contains(brand))
}

fn requires_explicit_profile(diff: &HardwareDiff) -> bool {
    diff.serial_ports.iter().any(|p| {
        [
            p.manufacturer.as_deref(),
            p.description.as_deref(),
            Some(&p.port_name),
        ]
        .into_iter()
        .flatten()
        .any(explicit_profile_name)
    }) || diff.usb_devices.iter().any(|d| {
        [d.manufacturer.as_deref(), d.product.as_deref()]
            .into_iter()
            .flatten()
            .chain(d.interfaces.iter().filter_map(|i| i.name.as_deref()))
            .any(explicit_profile_name)
    })
}

fn is_grbl_status_or_banner(text: &str) -> bool {
    use beambench_common::machine::MachineRunState;
    use beambench_grbl::parser::{parse_run_state, parse_status_position_fields};
    let mut detector = beambench_grbl::GrblFamilyIdentityDetector::default();
    for line in text.lines().map(str::trim) {
        if let Some(frame) = line.strip_prefix('<').and_then(|v| v.strip_suffix('>'))
            && let Some((state, _)) = frame.split_once('|')
            && parse_run_state(state) != MachineRunState::Unknown
        {
            let fields = parse_status_position_fields(frame);
            if fields.machine_position.is_some() || fields.work_position.is_some() {
                return true;
            }
        }
        detector.observe_line(line);
    }
    matches!(
        detector.identity().status,
        beambench_common::GrblFamilyIdentityStatus::ProtocolCompatible
            | beambench_common::GrblFamilyIdentityStatus::Provisional
    )
}

fn identify_grbl_family(info: &str, status: &str) -> (ControllerModel, Option<String>) {
    use beambench_common::GrblFamilyIdentityStatus;
    let mut detector = beambench_grbl::GrblFamilyIdentityDetector::default();
    for line in status.lines().chain(info.lines()) {
        detector.observe_line(line);
    }
    let identity = detector.identity();
    let model = match identity.controller_model() {
        ControllerModel::Unknown => ControllerModel::Grbl,
        other => other,
    };
    // A compatible banner alone isn't proof of a firmware release. Require a
    // single, closed controller-info record and discard its entire OEM field.
    if matches!(
        identity.status,
        GrblFamilyIdentityStatus::Conflicting | GrblFamilyIdentityStatus::Provisional
    ) || status.matches("[VER:").count() + info.matches("[VER:").count() != 1
        || status
            .lines()
            .chain(info.lines())
            .map(str::trim)
            .any(|line| {
                line.starts_with("FIRMWARE_NAME:")
                    || (line.starts_with("[FIRMWARE:") && line != "[FIRMWARE:grblHAL]")
            })
    {
        return (model, None);
    }
    let version = info.lines().find_map(|line| {
        let body = line.trim().strip_prefix("[VER:")?.strip_suffix(']')?;
        let (version, _) = body.split_once(':')?;
        if model == ControllerModel::FluidNc {
            // The detector can include a branch name, commit and platform.
            let release = identity
                .firmware_version
                .as_deref()?
                .split_ascii_whitespace()
                .next()?;
            return is_release(release).then(|| format!("FluidNC:{release}"));
        }
        static GRBL: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(concat!(
                r"^[0-9]{1,2}\.[0-9]{1,2}[a-z]?",
                r"(\.20[0-9]{2}(0[1-9]|1[0-2])(0[1-9]|[12][0-9]|3[01]))?$"
            ))
            .expect("valid GRBL release pattern")
        });
        GRBL.is_match(version).then(|| match model {
            ControllerModel::GrblHal => format!("grblHAL:{version}"),
            _ => format!("[VER:{version}:]"),
        })
    });
    (model, version)
}

fn is_release(version: &str) -> bool {
    static RELEASE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[0-9]{1,2}(\.[0-9]{1,2}){2,3}$").unwrap());
    RELEASE.is_match(version)
}

fn identify_m115_firmware(text: &str) -> Option<(ControllerModel, Option<String>)> {
    let mut marlin = beambench_marlin::MarlinIdentityDetector::default();
    let mut smoothie = beambench_smoothieware::SmoothiewareIdentityDetector::default();
    for line in text.lines() {
        marlin.observe_line(line);
        smoothie.observe_line(line);
    }
    let identity = marlin
        .identity()
        .positive_identity()
        .or_else(|| smoothie.identity().positive_identity())?;
    let version = identity.firmware_version.as_deref().and_then(|v| {
        if text.matches("FIRMWARE_NAME:").count() != 1
            || text.matches("FIRMWARE_VERSION:").count()
                != usize::from(identity.model == ControllerModel::Smoothieware)
        {
            return None;
        }
        match identity.model {
            ControllerModel::Marlin if is_release(v) => Some(format!("Marlin:{v}")),
            ControllerModel::Snapmaker if is_release(v.strip_prefix("SM2-")?) => {
                Some(format!("Snapmaker:{v}"))
            }
            ControllerModel::Smoothieware if is_release(v) => Some(format!("Smoothieware:{v}")),
            _ => None,
        }
    });
    Some((identity.model, version))
}

fn parse_grbl_settings(text: &str) -> Option<ParsedGrblSettings> {
    let mut parsed = ParsedGrblSettings::default();
    let mut found_any = false;
    for line in text.split(['\r', '\n']) {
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
                // Parse as an integer with optional decimal zeroes. Rounding
                // a malformed fraction through f64 could invent a power scale.
                static POWER: LazyLock<regex::Regex> = LazyLock::new(|| {
                    regex::Regex::new(r"^([0-9]+)(?:\.0+)?(?:[ \t]+\([^()]*\))?$")
                        .expect("valid GRBL power setting pattern")
                });
                let captures = POWER.captures(raw_val.trim())?;
                let value = captures[1].parse::<u32>().ok()?;
                if value == 0 || parsed.s_value_max.is_some_and(|previous| previous != value) {
                    return None;
                }
                parsed.s_value_max = Some(value);
                found_any = true;
            }
            "$32" => {
                if let Ok(v @ 0..=1) = val.parse::<u32>() {
                    parsed.laser_mode = Some(v == 1);
                    found_any = true;
                }
            }
            _ => {}
        }
    }
    found_any.then_some(parsed)
}

fn enumerate_usb_devices() -> ServiceResult<(Vec<ObservedUsbDevice>, HashSet<UsbInstance>)> {
    let mut instances = HashSet::new();
    let listed = nusb::list_devices().wait().map_err(|_| scan_failed())?;
    let mut devices: Vec<ObservedUsbDevice> = listed
        .inspect(|info| {
            instances.insert(UsbInstance::from_info(info));
        })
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
    Ok((devices, instances))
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

fn serial_driver(_path: &str, _vid: Option<u16>, _pid: Option<u16>) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let name = std::path::Path::new(_path).file_name()?;
        let link = std::fs::read_link(
            std::path::Path::new("/sys/class/tty")
                .join(name)
                .join("device/driver"),
        )
        .ok()?;
        Some(sanitize_device_string(link.file_name()?.to_str()?))
    }
    #[cfg(windows)]
    {
        let (vid, pid) = (_vid?, _pid?);
        let mut devices = nusb::list_devices()
            .wait()
            .ok()?
            .filter(|d| d.vendor_id() == vid && d.product_id() == pid);
        let device = devices.next()?;
        if devices.next().is_none() {
            return device.driver().map(sanitize_device_string);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let name = _path.rsplit_once('.')?.1;
        for family in ["usbserial", "usbmodem", "wchusbserial", "SLAB_USBtoUART"] {
            if name.starts_with(family) {
                return Some(family.into());
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    None
}

fn enumerate_serial_ports() -> ServiceResult<Vec<ObservedSerialPort>> {
    let ports = port_metadata().map_err(|_| scan_failed())?;
    let mut observed: Vec<ObservedSerialPort> = ports
        .into_iter()
        .map(|port| ObservedSerialPort {
            driver: serial_driver(&port.port_name, port.vid, port.pid),
            port_name: port.port_name,
            vid: port.vid,
            pid: port.pid,
            manufacturer: (!port.manufacturer.trim().is_empty())
                .then(|| sanitize_device_string(&port.manufacturer)),
            description: (!port.description.trim().is_empty())
                .then(|| sanitize_device_string(&port.description)),
        })
        .collect();
    observed.sort_by(|a, b| a.port_name.cmp(&b.port_name));
    Ok(observed)
}

fn enumerate_cameras() -> Option<Vec<ObservedCameraDevice>> {
    let mut cameras: Vec<ObservedCameraDevice> = beambench_camera::list_native_cameras_fresh()?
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
    Some(cameras)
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
fn enumerate_network_interfaces() -> Option<Vec<ObservedNetworkInterface>> {
    use std::collections::HashMap;
    use std::ffi::CStr;

    let mut by_name: HashMap<String, (&'static str, bool)> = HashMap::new();
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `getifaddrs` initializes `addrs` on success and we always free it via `freeifaddrs`.
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 || addrs.is_null() {
        return None;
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
    Some(result)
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
        || (cfg!(target_os = "macos")
            && name
                .strip_prefix("en")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n >= 5))
}

#[cfg(windows)]
fn enumerate_network_interfaces() -> Option<Vec<ObservedNetworkInterface>> {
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
            return None;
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
        return Some(result);
    }

    None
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
fn enumerate_network_interfaces() -> Option<Vec<ObservedNetworkInterface>> {
    None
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
        fn verify(&self, _: &ObservedSerialPort, _: &HashSet<UsbInstance>) -> ServiceResult<()> {
            Ok(())
        }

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
    fn unplugging_usb_does_not_discard_recorded_serial_details() {
        let ctx = ServiceContext::with_settings(Default::default());
        let after = HardwareSnapshot {
            usb_devices: vec![sample_usb(0x1234, 0x5678, 255, "Controller", 1)],
            ..Default::default()
        };
        let en = FixedEnumerator::new([HardwareSnapshot::default(), after]);
        capture_baseline_with(&ctx, &en).unwrap();
        capture_attached_and_triage_with(&ctx, &en).unwrap();
        let preview = || discovery_details_with(&ctx, || Some(std::iter::empty()));
        assert!(preview().is_err());
        {
            let mut guard = ctx.onboarding_session.lock().unwrap();
            let s = guard.as_mut().unwrap();
            s.settings_lines = vec!["$100=42".into()];
            s.triage
                .as_mut()
                .unwrap()
                .probe_transcript
                .push(classify_probe_reply(
                    115200,
                    "$I",
                    b"[OPT:V,15,128]",
                    |_| true,
                ));
        }
        let details = preview().unwrap();
        assert!(details.get("usb").is_none());
        assert_eq!(details["serial"][0]["reply_printable"], "[OPT:V,15,128]");
        assert_eq!(details["grbl_settings"][0], "$100=42");
    }

    #[test]
    fn optional_preview_drops_hex_when_text_is_sensitive() {
        let step = classify_probe_reply(115200, "$I", b"[OPT:V,15,128]\nserial=private", |_| true);
        let preview = scrubbed_reply(&step);
        assert!(preview["reply_hex"].is_null());
        assert!(!preview.to_string().contains("private"));
        assert!(preview.to_string().contains("[OPT:V,15,128]"));
        assert_eq!(
            numeric_settings("$0=10\n$1=3.2 (comment)\n$wifi=secret\n$2=bad"),
            ["$0=10", "$1=3.2"]
        );
    }

    #[test]
    fn bridge_retry_ignores_baseline_ports_and_keeps_new_ones() {
        struct LatePort(FixedEnumerator);
        impl HardwareEnumerator for LatePort {
            fn snapshot(&self) -> ServiceResult<Scan> {
                self.0.snapshot()
            }
            fn retry_serial_ports(&self) -> Option<Vec<ObservedSerialPort>> {
                Some(self.0.snapshot().unwrap().devices.serial_ports)
            }
        }
        let ctx = ServiceContext::with_settings(Default::default());
        let old = sample_serial("COM1", None, None);
        let new = sample_serial("COM7", Some(0x1a86), Some(0x7523));
        let base = HardwareSnapshot {
            serial_ports: vec![old.clone()],
            ..Default::default()
        };
        let after = HardwareSnapshot {
            usb_devices: vec![sample_usb(0x1a86, 0x7523, 255, "USB Serial", 2)],
            ..base.clone()
        };
        let ready = HardwareSnapshot {
            serial_ports: vec![old, new],
            ..Default::default()
        };
        let en = LatePort(FixedEnumerator::new([base.clone(), after, base, ready]));
        capture_baseline_with(&ctx, &en).unwrap();
        let found = capture_attached_for_discovery(&ctx, &en, true).unwrap();
        assert_eq!(found.diff.serial_ports.len(), 1);
        assert!(en.0.snapshots.lock().unwrap().is_empty());
    }

    #[test]
    fn blind_scan_keeps_the_selection_but_hides_identifiers_after_filtering() {
        let ctx = ServiceContext::with_settings(Default::default());
        let hub = sample_usb(0x1234, 0x1111, 9, "Hub", 1);
        let mut controller = sample_usb(0x04b4, 0x1004, 255, "Controller", 2);
        controller.known_hint = Some("bsl".into());
        let after = HardwareSnapshot {
            usb_devices: vec![hub.clone(), controller],
            ..Default::default()
        };
        let en = FixedEnumerator::new([HardwareSnapshot::default(), after]);
        capture_baseline_with(&ctx, &en).unwrap();
        let first = capture_attached_for_discovery(&ctx, &en, true).unwrap();
        let filtered = set_excluded_devices(&ctx, vec![hub.item_key()]).unwrap();
        assert_eq!(filtered.diff.usb_devices.len(), 1);
        assert_eq!(filtered.fingerprint.as_ref().unwrap().key, "usb:04b4:1004");
        for t in [first, filtered] {
            assert_eq!(t.tier, OnboardingTier::UnknownProtocol);
            assert!(t.matched_adapter.is_none());
            assert!(t.diff.usb_devices.iter().all(|d| d.known_hint.is_none()));
        }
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

    fn mock_scan(ctx: &ServiceContext, ports: Vec<ObservedSerialPort>) -> OnboardingTriageResult {
        let en = FixedEnumerator::new([
            HardwareSnapshot::default(),
            HardwareSnapshot {
                serial_ports: ports,
                ..Default::default()
            },
        ]);
        capture_baseline_with(ctx, &en).unwrap();
        capture_attached_and_triage_with(ctx, &en).unwrap()
    }

    const ARTISAN_M115: &str = concat!(
        "FIRMWARE_NAME:Marlin V2.2.32-1117 PROTOCOL_VERSION:1.0 ",
        "MACHINE_TYPE:STM32F407VGT6 EXTRUDER_COUNT:2 AXIS_COUNT:5 UUID:private\n",
        "sys_staus: 0\nok\nCap:EMERGENCY_PARSER:0\nok\n"
    );

    #[test]
    fn artisan_probe_rejects_busy_or_ambiguous_replies_before_module_requests() {
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(
            &ctx,
            vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
        );
        for response in [
            ARTISAN_M115.replace("sys_staus: 0", "sys_status: 2"),
            ARTISAN_M115.replace("AXIS_COUNT:5", "AXIS_COUNT:3"),
            ARTISAN_M115.replace("ok\nCap:", "Error: rejected\nCap:"),
            format!("{ARTISAN_M115}ok\n"),
            "x".repeat(16385),
        ] {
            let opener = MockProbeOpener {
                dtr_calls: Default::default(),
                sent: Default::default(),
                responder: Arc::new(move |_, line| {
                    assert_eq!(line, b"M115\n");
                    response.as_bytes().to_vec()
                }),
            };
            assert!(artisan_status_with(&ctx, "COM5", &opener).is_none());
            assert_eq!(opener.sent.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn artisan_probe_is_private_and_cannot_create_a_live_session() {
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(
            &ctx,
            vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
        );
        let opener =
            MockProbeOpener {
                dtr_calls: Default::default(),
                sent: Default::default(),
                responder: Arc::new(|baud, line| {
                    assert_eq!(baud, 115200);
                    match line {
                    b"M115\n" => ARTISAN_M115.as_bytes().to_vec(),
                    b"M1005\n" => concat!(
                        "product SN: private\nModule ID: 0x14, SN: private, sta: 2\n",
                        "Machine Size: A400\nok\n"
                    ).as_bytes().to_vec(),
                    b"M1006\n" => concat!(
                        "Tool Head: LASER\nsafety state: 1\nsafety_lock: LOCK\n",
                        "BT MAC: private\nsys_status: 0\nok\nEmergency Stop button: Triggered\nok\n"
                    ).as_bytes().to_vec(),
                    _ => panic!("unexpected probe"),
                }
                }),
            };
        assert!(artisan_status_with(&ctx, "COM6", &opener).is_none());
        let gate = ctx.controller_connection_gate.lock().unwrap();
        assert!(artisan_status_with(&ctx, "COM5", &opener).is_none());
        drop(gate);
        assert!(opener.sent.lock().unwrap().is_empty());
        let report = artisan_status_with(&ctx, "COM5", &opener).unwrap();
        assert_eq!(
            report,
            ArtisanStatus {
                watts: 40,
                safety_state: Some(1),
                locked: Some(true),
                emergency_triggered: Some(true)
            }
        );
        assert!(!serde_json::to_string(&report).unwrap().contains("private"));
        assert_eq!(opener.sent.lock().unwrap().len(), 3);
        assert!(opener.dtr_calls.lock().unwrap().is_empty());
        assert!(ctx.session.lock().unwrap().is_none());
        let guard = ctx.onboarding_session.lock().unwrap();
        let scan = guard.as_ref().unwrap();
        assert!(scan.verified_signature.is_none());
        assert!(scan.triage.as_ref().unwrap().probe_transcript.is_empty());
    }

    fn probe_fixture(
        ctx: &ServiceContext,
        opener: &dyn SerialProbeOpener,
    ) -> ServiceResult<OnboardingTriageResult> {
        run_safe_probe_with(
            ctx,
            "COM5",
            opener,
            Duration::from_millis(5),
            Duration::from_secs(2),
        )
    }

    fn probe_bridge(
        status: &'static [u8],
        info: &'static [u8],
        m115: &'static [u8],
    ) -> (ServiceContext, LaserFingerprint) {
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(
            &ctx,
            vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
        );
        let opener = MockProbeOpener {
            dtr_calls: Default::default(),
            sent: Default::default(),
            responder: Arc::new(move |_, data| match data {
                b"?" => status.to_vec(),
                b"$I\n" => info.to_vec(),
                b"M115\n" => m115.to_vec(),
                _ => vec![],
            }),
        };
        let triage = probe_fixture(&ctx, &opener).unwrap();
        (ctx, triage.fingerprint.unwrap())
    }

    fn report_fingerprint(ctx: &ServiceContext) -> LaserFingerprint {
        let guard = ctx.onboarding_session.lock().unwrap();
        let entries = format_log_entries(guard.as_ref().unwrap(), "ts");
        for entry in &entries {
            for private in [
                "reply_printable",
                "reply_hex",
                "private",
                "MPos:",
                "FIRMWARE_NAME:",
            ] {
                assert!(!entry.message.contains(private), "{}", entry.message);
            }
        }
        let triage: serde_json::Value = serde_json::from_str(&entries[0].message).unwrap();
        serde_json::from_value(triage["fingerprint"].clone()).unwrap()
    }

    #[test]
    fn reported_version_matches_the_remembered_bridge_only_with_the_same_signature() {
        use crate::ops::onboarding_progress::news_for;
        use beambench_common::onboarding::{OnboardingStepKind, ProgressEntry};
        let _guard = crate::test_support::PersistTestGuard::new();
        let (ctx, local) = probe_bridge(
            b"<Idle|MPos:0,0,0>",
            b"[VER:1.1h.20190825:private]\r\n",
            b"",
        );
        let saved = remember_laser(&ctx, local, &sample_dossier("Sample"), true).unwrap();
        let reported = report_fingerprint(&ctx);
        assert!(reported.generic_bridge);
        assert_eq!(
            reported.reply_signature.as_deref(),
            Some("[VER:1.1h.20190825:]")
        );
        let mut row = ProgressEntry {
            fingerprint_key: reported.key,
            reply_signature: reported.reply_signature,
            controller_label: "Sample".into(),
            wave: 1,
            steps: vec![OnboardingStepKind::ReadStatus],
            recording_requests: vec![],
        };
        assert!(news_for(&saved, std::slice::from_ref(&row), "1").is_some());
        row.reply_signature = Some("[VER:1.1f:]".into());
        assert!(news_for(&saved, &[row], "1").is_none());

        // Even plausible replacement text didn't come from this probe.
        let mut guard = ctx.onboarding_session.lock().unwrap();
        let triage = guard.as_mut().unwrap().triage.as_mut().unwrap();
        triage.fingerprint.as_mut().unwrap().reply_signature = Some("[VER:1.1f:]".into());
        drop(guard);
        assert_eq!(report_fingerprint(&ctx).reply_signature, None);
    }

    #[test]
    fn report_versions_exclude_custom_builds_and_device_fields() {
        for (info, expected) in [
            ("[VER:1.1h:private]", "[VER:1.1h:]"),
            ("[VER:1.1h:]\r[FIRMWARE:grblHAL]\r", "grblHAL:1.1h"),
            (
                "[FIRMWARE:grblHAL]\n[VER:1.1f.20260709:private]",
                "grblHAL:1.1f.20260709",
            ),
            (
                "[VER:3.9 FluidNC v3.9.9 (private-deadbee) (esp32-wifi) :private]",
                "FluidNC:3.9.9",
            ),
        ] {
            let (ctx, local) = probe_bridge(b"<Idle|MPos:0,0,0>", info.as_bytes(), b"");
            assert_eq!(local.reply_signature.as_deref(), Some(expected));
            assert_eq!(report_fingerprint(&ctx), local);
        }
        for (reply, expected) in [
            (
                "FIRMWARE_NAME:Marlin 2.1.3 MACHINE_TYPE:private\n",
                "Marlin:2.1.3",
            ),
            (
                "FIRMWARE_NAME:Marlin SM2-4.7.2 UUID:private\n",
                "Snapmaker:SM2-4.7.2",
            ),
            (
                "FIRMWARE_NAME:Smoothieware, FIRMWARE_VERSION:1.2.3, UUID:private\n",
                "Smoothieware:1.2.3",
            ),
        ] {
            let (ctx, local) = probe_bridge(b"", b"", reply.as_bytes());
            assert_eq!(local.reply_signature.as_deref(), Some(expected));
            assert_eq!(report_fingerprint(&ctx), local);
        }
    }

    #[test]
    fn untrusted_replies_supply_no_signature_locally_or_in_reports() {
        let status = b"<Idle|MPos:0,0,0>".as_slice();
        for (question, info, m115) in [
            (
                b"private [VER:1.1h:]".as_slice(),
                b"".as_slice(),
                b"".as_slice(),
            ),
            (status, b"[VER:1.private:]", b""),
            (status, b"[VER:1.1h.20260709:private", b""),
            (status, b"[VER:1\xff1h:]", b""),
            (status, b"[VER:1.1h:]\n[VER:1.1f:]", b""),
            (status, b"[VER:1.1h:]\n[FIRMWARE:Other]", b""),
            (status, b"[VER:1.1h.12345678:]", b""),
            (status, b"[VER:3.9 FluidNC v3.9.9-private:]", b""),
            (
                status,
                b"[FIRMWARE:grblHAL]\n[VER:3.9 FluidNC v3.9.9:]",
                b"",
            ),
            (b"", b"", b"FIRMWARE_NAME:Marlin 2.1.3-private\n"),
            (b"", b"", b"FIRMWARE_NAME:Marlin 2.1.3"),
            (
                b"",
                b"",
                b"FIRMWARE_NAME:Marlin 2.1.3 FIRMWARE_VERSION:2.1.4\n",
            ),
            (
                b"",
                b"",
                b"FIRMWARE_NAME:Smoothieware, FIRMWARE_VERSION:private\n",
            ),
            (
                b"",
                b"",
                b"FIRMWARE_NAME:Marlin 2.1.3\nFIRMWARE_NAME:Marlin 2.1.4\n",
            ),
        ] {
            let (ctx, local) = probe_bridge(question, info, m115);
            assert_eq!(local.reply_signature, None);
            assert_eq!(report_fingerprint(&ctx).reply_signature, None);
        }
    }

    mod draft {
        use super::*;
        use crate::ops::profiles;
        use crate::test_support::{PersistTestGuard, make_config_dir_unwritable};

        fn probed(settings: &'static str) -> ServiceContext {
            probed_with_info("", settings)
        }

        fn probed_with_info(info: &'static str, settings: &'static str) -> ServiceContext {
            probe_bytes(info, format!("{settings}\r\n").into_bytes())
        }

        fn probe_bytes(info: &'static str, settings: Vec<u8>) -> ServiceContext {
            let ctx = ServiceContext::with_settings(Default::default());
            mock_scan(&ctx, vec![sample_serial("COM5", None, None)]);
            let opener = MockProbeOpener {
                dtr_calls: Default::default(),
                sent: Default::default(),
                responder: Arc::new(move |baud, data| match (baud, data) {
                    (57_600, b"?") => b"<Idle|MPos:0,0,0>".to_vec(),
                    (57_600, b"$I\n") => info.as_bytes().to_vec(),
                    (57_600, b"$$\n") => settings.clone(),
                    _ => vec![],
                }),
            };
            probe_fixture(&ctx, &opener).unwrap();
            ctx
        }

        fn create(
            ctx: &ServiceContext,
            dossier: &OnboardingDossierInput,
        ) -> ServiceResult<MachineProfile> {
            create_draft_profile_from_session(ctx, dossier, "COM5", ControllerModel::Grbl, 57_600)
        }

        #[test]
        fn corrupted_or_incomplete_replies_do_not_supply_a_power_scale() {
            let _guard = PersistTestGuard::new();
            let mut noise = vec![0xff; 50];
            noise.extend_from_slice(b"\n$30=255\r\n");
            let mut capped = vec![b'\n'; MAX_SETTINGS_BYTES - 7];
            capped.extend_from_slice(b"$30=1000\r\n");
            for bytes in [noise, capped, b"$30=25".to_vec(), b"$30=1\xff0\n".to_vec()] {
                let ctx = probe_bytes("", bytes);
                assert!(create(&ctx, &sample_dossier("Example")).is_err());
            }
        }

        #[test]
        fn verbose_settings_are_parsed_beyond_the_bounded_transcript() {
            let _guard = PersistTestGuard::new();
            let mut bytes = b"$100=250.00\r\n".repeat(128);
            bytes.extend_from_slice(
                b"$30=1000.000 (max RPM)\r\n$32=0\r\n$130=310.50\r\n$131=220\r\nok\r\n",
            );
            let ctx = probe_bytes("", bytes);
            let p = create(&ctx, &sample_dossier("Example")).unwrap();
            assert_eq!(p.s_value_max, 1000);
            assert_eq!(p.notes, "$32=0");
            assert_eq!((p.bed_width_mm, p.bed_height_mm), (310.5, 220.));
            let guard = ctx.onboarding_session.lock().unwrap();
            let triage = guard.as_ref().unwrap().triage.as_ref().unwrap();
            let step = triage.probe_transcript.last().unwrap();
            assert_eq!(step.outcome, ProbeOutcome::Recognized);
            assert!(step.reply_printable.len() <= MAX_ONBOARDING_PROBE_REPLY_BYTES);
            assert_eq!(
                step.reply_hex.split_ascii_whitespace().count(),
                MAX_ONBOARDING_PROBE_REPLY_BYTES
            );
            assert!(!step.reply_printable.contains("$30="));
        }

        #[test]
        fn optional_features_stay_off() {
            let _guard = PersistTestGuard::new();
            let ctx = probed("$30=255.000\n$32=0\n$130=20\n$131=3000");
            let mut dossier = sample_dossier("  Example  ");
            dossier.workspace_mm = None;
            dossier.peripherals = OnboardingPeripherals {
                homing: true,
                autofocus: true,
                air_assist: true,
                camera: true,
                rotary: true,
                door_interlock: true,
            };
            let p = create(&ctx, &dossier).unwrap();
            assert_eq!(p.name, "Example (draft)");
            assert_eq!(p.firmware_type, "grbl");
            assert_eq!(p.default_baud_rate, 57_600);
            assert_eq!((p.bed_width_mm, p.bed_height_mm), (20., 3000.));
            assert_eq!(p.s_value_max, 255);
            assert_eq!(p.notes, "$32=0");
            assert!(p.connection_preference.is_none() && p.selected_camera_id.is_none());
            assert!(
                !p.homing_enabled && !p.home_on_connect && !p.rotary_enabled && !p.supports_z_moves
            );
            assert!(
                !p.enable_laser_fire_button && !p.laser_on_when_framing && !p.use_constant_power
            );
            assert!(p.air_assist_on_gcode.is_empty() && p.air_assist_off_gcode.is_empty());
            assert!(p.job_header_gcode.is_empty() && p.job_footer_gcode.is_empty());
            assert_eq!(profiles::get_active_profile_id(&ctx).unwrap(), None);
        }

        #[test]
        fn nonsense_travel_values_fall_back_to_the_stated_size() {
            let _guard = PersistTestGuard::new();
            for settings in [
                "$30=1000\n$130=19\n$131=3001",
                "$30=1000\n$130=NaN\n$131=inf",
            ] {
                let ctx = probed(settings);
                let mut dossier = sample_dossier("Example");
                let p = create(&ctx, &dossier).unwrap();
                assert_eq!((p.bed_width_mm, p.bed_height_mm), (400., 400.));
                dossier.workspace_mm = None;
                assert!(create(&ctx, &dossier).is_err());
            }
        }

        #[test]
        fn two_sizes_that_disagree_use_the_smaller() {
            let _guard = PersistTestGuard::new();
            let ctx = probed("$30=1000\n$32=1\n$130=200\n$131=500");
            let p = create(&ctx, &sample_dossier("Example")).unwrap();
            assert_eq!((p.bed_width_mm, p.bed_height_mm), (200., 400.));
            assert_eq!(p.notes, "$32=1");
        }

        #[test]
        fn grbl_variants_retain_their_identity_and_partial_travel() {
            let _guard = PersistTestGuard::new();
            for (info, model, firmware) in [
                (
                    "[VER:3.9 FluidNC v3.9.9:OEM]",
                    ControllerModel::FluidNc,
                    "fluid_nc",
                ),
                ("[FIRMWARE:grblHAL]", ControllerModel::GrblHal, "grbl_hal"),
            ] {
                let ctx = probed_with_info(info, "$30=800\n$32=2\n$130=210");
                let profile = create_draft_profile_from_session(
                    &ctx,
                    &sample_dossier("Example"),
                    "COM5",
                    model,
                    57_600,
                )
                .unwrap();
                assert_eq!(profile.firmware_type, firmware);
                assert_eq!(profile.s_value_max, 800);
                assert_eq!((profile.bed_width_mm, profile.bed_height_mm), (210., 400.));
                assert!(profile.notes.is_empty());
            }
        }

        #[test]
        fn an_existing_profile_with_the_same_name_is_kept() {
            let _guard = PersistTestGuard::new();
            let ctx = probed("$30=1000");
            let dossier = sample_dossier("Example");
            let first = create(&ctx, &dossier).unwrap();
            ctx.settings.lock().unwrap().active_profile_id = Some(first.id);
            let second = create(&ctx, &dossier).unwrap();
            assert_ne!(second.id, first.id);
            assert_eq!(second.name, "Example (draft 2)");
            let saved = persist::load_settings();
            assert_eq!(saved.active_profile_id, Some(first.id));
            assert_eq!(saved.machine_profiles, [first, second]);
            assert_eq!(
                profiles::list_profiles(&ctx).unwrap(),
                saved.machine_profiles
            );
            let _blocker = make_config_dir_unwritable();
            assert!(create(&ctx, &dossier).is_err());
            assert_eq!(
                profiles::list_profiles(&ctx).unwrap(),
                saved.machine_profiles
            );
        }

        #[test]
        fn requires_a_current_recognized_probe_of_the_selected_serial_port() {
            let _guard = PersistTestGuard::new();
            let ctx = ServiceContext::with_settings(Default::default());
            let dossier = sample_dossier("Example");
            assert!(create(&ctx, &dossier).is_err());
            mock_scan(&ctx, vec![sample_serial("COM5", None, None)]);
            assert!(create(&ctx, &dossier).is_err());
            let ctx = probed("$30=1000");
            for (port, model, baud) in [
                ("COM6", ControllerModel::Grbl, 57_600),
                ("COM5", ControllerModel::Marlin, 57_600),
                ("COM5", ControllerModel::Grbl, 115_200),
            ] {
                assert!(
                    create_draft_profile_from_session(&ctx, &dossier, port, model, baud).is_err()
                );
            }
            set_excluded_devices(&ctx, vec!["serial:COM5".into()]).unwrap();
            assert!(create(&ctx, &dossier).is_err());
            assert!(profiles::list_profiles(&ctx).unwrap().is_empty());
        }

        #[test]
        fn invalid_model_workspace_or_power_cannot_create_a_profile() {
            let _guard = PersistTestGuard::new();
            let ctx = probed("$30=1000\n$130=200\n$131=200");
            for model in ["  ", "Line\nbreak", &"x".repeat(129)] {
                assert!(create(&ctx, &sample_dossier(model)).is_err());
            }
            for bad in [f64::NAN, f64::INFINITY, 0., 19.99, 3000.01] {
                let mut dossier = sample_dossier("Example");
                dossier.workspace_mm = Some([bad, 300.]);
                assert!(create(&ctx, &dossier).is_err());
            }
            assert!(profiles::list_profiles(&ctx).unwrap().is_empty());
            for settings in [
                "",
                "$30=0",
                "$30=-2",
                "$30=1.7",
                "$30=1.0000000000000001",
                "$30=1e3",
                "$30=100 malformed",
                "$30=100\n$30=1000",
                "$30=100\n$30=0",
                "$30=1.5\n$30=100",
                "$30=4294967296",
                "$30=NaN",
            ] {
                assert!(
                    create(&probed(settings), &sample_dossier("Example")).is_err(),
                    "{settings}"
                );
            }
        }

        #[test]
        fn m115_uses_the_identified_adapter_and_its_default_scale() {
            let _guard = PersistTestGuard::new();
            for (reply, model, firmware, scale) in [
                (
                    "FIRMWARE_NAME:Marlin 2.1.3",
                    ControllerModel::Marlin,
                    "marlin",
                    255,
                ),
                (
                    "FIRMWARE_NAME:Marlin SM2-4.7.2",
                    ControllerModel::Snapmaker,
                    "snapmaker",
                    255,
                ),
                (
                    "FIRMWARE_NAME:Smoothieware",
                    ControllerModel::Smoothieware,
                    "smoothieware",
                    1,
                ),
            ] {
                let ctx = ServiceContext::with_settings(Default::default());
                mock_scan(&ctx, vec![sample_serial("COM5", None, None)]);
                let opener = MockProbeOpener {
                    dtr_calls: Default::default(),
                    sent: Default::default(),
                    responder: Arc::new(move |_, data| {
                        if data == b"M115\n" {
                            reply.as_bytes().to_vec()
                        } else {
                            vec![]
                        }
                    }),
                };
                probe_fixture(&ctx, &opener).unwrap();
                let p = create_draft_profile_from_session(
                    &ctx,
                    &sample_dossier("Example"),
                    "COM5",
                    model,
                    250_000,
                )
                .unwrap();
                assert_eq!(p.firmware_type, firmware);
                assert_eq!(p.s_value_max, scale);
                assert_eq!(p.default_baud_rate, 250_000);
                assert!(p.notes.is_empty());
            }
        }
    }

    #[test]
    fn unrelated_text_never_unlocks_follow_up_queries() {
        for reply in [
            "<sensor|temperature:22>",
            "<Idle|MPos:oops,0,0>",
            "not grbl 1.1",
            "FluidNC manual",
            "LaserPecker\n<Idle|MPos:0,0,0>",
        ] {
            let ctx = ServiceContext::with_settings(Default::default());
            mock_scan(&ctx, vec![sample_serial("COM5", None, None)]);
            let opener = MockProbeOpener {
                dtr_calls: Default::default(),
                sent: Default::default(),
                responder: Arc::new(move |_, _| reply.as_bytes().to_vec()),
            };
            let result = probe_fixture(&ctx, &opener).unwrap();
            assert_eq!(result.matched_adapter, None, "{reply}");
            assert_eq!(*opener.sent.lock().unwrap(), vec![(115200, b"?".to_vec())]);
        }
        assert!(is_grbl_status_or_banner("Grbl 1.1h ['$' for help]"));
        assert!(is_grbl_status_or_banner("<Idle|WPos:0,1,0>"));
    }

    #[test]
    fn fallback_requires_exact_firmware_identity() {
        for unrelated in [
            "FIRMWARE_NAME:Other",
            "FIRMWARE_NAME:Marlinish",
            "Snapmaker or Smoothie?",
        ] {
            assert!(identify_m115_firmware(unrelated).is_none(), "{unrelated}");
        }
        assert_eq!(
            identify_m115_firmware("FIRMWARE_NAME:Marlin 2.1.3")
                .unwrap()
                .0,
            ControllerModel::Marlin
        );
        assert_eq!(
            identify_m115_firmware("FIRMWARE_NAME:Smoothieware")
                .unwrap()
                .0,
            ControllerModel::Smoothieware
        );
    }

    #[test]
    fn explicit_profile_devices_never_open_for_automatic_probing() {
        struct NeverOpen;
        impl SerialProbeOpener for NeverOpen {
            fn verify(
                &self,
                _: &ObservedSerialPort,
                _: &HashSet<UsbInstance>,
            ) -> ServiceResult<()> {
                Ok(())
            }

            fn open(&self, _: &str, _: u32) -> Result<Box<dyn SerialTransport>, SerialError> {
                panic!("restricted port opened")
            }
        }
        for product in ["xTool D1 Pro", "Laser Pecker LP4", "Makeblock"] {
            let ctx = ServiceContext::with_settings(Default::default());
            let mut port = sample_serial("COM5", None, None);
            port.description = Some(product.into());
            assert_eq!(
                mock_scan(&ctx, vec![port]).tier,
                OnboardingTier::UnknownProtocol
            );
            assert!(probe_fixture(&ctx, &NeverOpen).is_err());
        }
        assert!(
            !SAFE_PROBE_BAUDS
                .iter()
                .any(|b| matches!(b, 230400 | 460800))
        );
    }

    #[test]
    fn exclusion_during_probe_cannot_restore_the_port_or_send_more_queries() {
        let ctx = Arc::new(ServiceContext::with_settings(Default::default()));
        mock_scan(&ctx, vec![sample_serial("COM5", None, None)]);
        let shared = Arc::clone(&ctx);
        let opener = MockProbeOpener {
            dtr_calls: Default::default(),
            sent: Default::default(),
            responder: Arc::new(move |_, _| {
                set_excluded_devices(&shared, vec!["serial:COM5".into()]).unwrap();
                b"<Idle|MPos:0,1,0>".to_vec()
            }),
        };
        assert!(probe_fixture(&ctx, &opener).is_err());
        assert_eq!(opener.sent.lock().unwrap().len(), 1);
        let guard = ctx.onboarding_session.lock().unwrap();
        let triage = guard.as_ref().unwrap().triage.as_ref().unwrap();
        assert!(triage.diff.is_empty() && triage.probe_transcript.is_empty());
    }

    #[test]
    fn selected_serial_device_owns_the_probe_fingerprint() {
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(
            &ctx,
            vec![
                sample_serial("COM1", Some(0x1a86), Some(0x7523)),
                sample_serial("COM5", Some(0x0403), Some(0x6001)),
            ],
        );
        let opener = MockProbeOpener {
            dtr_calls: Default::default(),
            sent: Default::default(),
            responder: Arc::new(|_, _| b"<Idle|MPos:0,1,0>".to_vec()),
        };
        let result = probe_fixture(&ctx, &opener).unwrap();
        assert_eq!(result.fingerprint.unwrap().key, "serial:0403:6001");
        let updated = set_excluded_devices(&ctx, vec!["serial:COM1".into()]).unwrap();
        assert_eq!(updated.fingerprint.unwrap().key, "serial:0403:6001");
    }

    #[test]
    fn probed_port_without_ids_never_inherits_an_excluded_adapter() {
        let ctx = ServiceContext::with_settings(Default::default());
        let other = sample_usb(0x0403, 0x6001, 0xff, "Other", 1);
        let en = FixedEnumerator::new([
            HardwareSnapshot::default(),
            HardwareSnapshot {
                serial_ports: vec![sample_serial("COM5", None, None)],
                usb_devices: vec![other.clone()],
                ..Default::default()
            },
        ]);
        capture_baseline_with(&ctx, &en).unwrap();
        capture_attached_and_triage_with(&ctx, &en).unwrap();
        let opener = MockProbeOpener {
            dtr_calls: Default::default(),
            sent: Default::default(),
            responder: Arc::new(|_, _| b"<Idle|MPos:0,1,0>".to_vec()),
        };
        let result = probe_fixture(&ctx, &opener).unwrap();
        assert!(result.fingerprint.is_none());
        let selected = set_excluded_devices(&ctx, vec![other.item_key()]).unwrap();
        assert!(selected.diff.usb_devices.is_empty());
        assert!(selected.fingerprint.is_none());
        assert_eq!(selected.matched_adapter, Some(ControllerModel::Grbl));
        let guard = ctx.onboarding_session.lock().unwrap();
        let entries = format_log_entries(guard.as_ref().unwrap(), "ts");
        assert!(!entries.iter().any(|e| e.message.contains("0403:6001")));
    }

    #[test]
    fn endpoint_changes_abort_before_open_and_before_each_query() {
        struct Swapped {
            checks: std::cell::Cell<usize>,
            change_at: usize,
            inner: MockProbeOpener,
        }
        impl SerialProbeOpener for Swapped {
            fn verify(
                &self,
                port: &ObservedSerialPort,
                _: &HashSet<UsbInstance>,
            ) -> ServiceResult<()> {
                self.checks.set(self.checks.get() + 1);
                let instance = if self.checks.get() >= self.change_at {
                    2
                } else {
                    1
                };
                verify_endpoint(
                    port,
                    std::slice::from_ref(port),
                    &HashSet::from([1]),
                    &HashSet::from([instance]),
                )
            }
            fn open(&self, name: &str, baud: u32) -> Result<Box<dyn SerialTransport>, SerialError> {
                assert!(self.checks.get() < self.change_at);
                self.inner.open(name, baud)
            }
        }
        let port = sample_serial("COM5", Some(0x1a86), Some(0x7523));
        let other = sample_serial("COM5", Some(0x0403), Some(0x6001));
        let ids = HashSet::from([1]);
        assert!(verify_endpoint(&port, &[other], &ids, &ids).is_err());
        assert!(verify_endpoint(&port, &[], &ids, &ids).is_err());
        let missing = HashSet::<u8>::new();
        assert!(verify_endpoint(&port, std::slice::from_ref(&port), &missing, &missing).is_err());
        for (change_at, writes) in [(1, 0), (2, 0), (3, 1), (4, 2), (5, 3)] {
            let ctx = ServiceContext::with_settings(Default::default());
            mock_scan(&ctx, vec![port.clone()]);
            let opener = Swapped {
                checks: Default::default(),
                change_at,
                inner: MockProbeOpener {
                    dtr_calls: Default::default(),
                    sent: Default::default(),
                    responder: Arc::new(|_, _| b"<Idle|MPos:0,1,0>".to_vec()),
                },
            };
            assert!(
                probe_fixture(&ctx, &opener)
                    .unwrap_err()
                    .to_string()
                    .contains("[onboarding_no_baseline]")
            );
            assert_eq!(opener.inner.sent.lock().unwrap().len(), writes);
        }
    }

    #[test]
    fn a_busy_port_can_be_retried_without_being_reported_as_silent() {
        struct Busy;
        impl SerialProbeOpener for Busy {
            fn verify(
                &self,
                _: &ObservedSerialPort,
                _: &HashSet<UsbInstance>,
            ) -> ServiceResult<()> {
                Ok(())
            }
            fn open(&self, _: &str, _: u32) -> Result<Box<dyn SerialTransport>, SerialError> {
                Err(SerialError::AlreadyOpen)
            }
        }
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(&ctx, vec![sample_serial("COM5", None, None)]);
        let result = probe_fixture(&ctx, &Busy).unwrap();
        assert!(
            result
                .probe_transcript
                .iter()
                .all(|s| s.outcome == ProbeOutcome::OpenFailed)
        );
        assert_eq!(result.summary_code, "onboarding.triage.serial_unavailable");
        let available = MockProbeOpener {
            dtr_calls: Default::default(),
            sent: Default::default(),
            responder: Arc::new(|_, _| b"<Idle|MPos:0,1,0>".to_vec()),
        };
        assert_eq!(
            probe_fixture(&ctx, &available).unwrap().matched_adapter,
            Some(ControllerModel::Grbl)
        );
    }

    #[test]
    fn a_large_report_keeps_the_questionnaire_within_both_limits() {
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(
            &ctx,
            (0..30)
                .map(|n| sample_serial(&format!("COM{n}"), None, None))
                .collect(),
        );
        for length in [10, 2000] {
            let mut dossier = sample_dossier("A");
            dossier.peripherals.rotary = true;
            dossier.laser_sources = "x".repeat(length);
            stage_dossier(&ctx, dossier).unwrap();
            let guard = ctx.onboarding_session.lock().unwrap();
            let entries = format_log_entries(guard.as_ref().unwrap(), "ts");
            assert_eq!(entries.len(), MAX_ONBOARDING_LOG_ENTRIES);
            assert!(
                entries
                    .iter()
                    .all(|e| e.message.chars().count() <= MAX_ONBOARDING_LOG_MESSAGE_CHARS)
            );
            let answers: serde_json::Value = serde_json::from_str(&entries[1].message).unwrap();
            assert_eq!(answers["kind"], "dossier");
            assert_eq!(answers["brand_and_model"], "A");
            assert_eq!(answers["peripherals"]["rotary"], true);
            assert_eq!(answers["workspace_mm"], json!([400.0, 400.0]));
        }
    }

    #[test]
    fn failed_baseline_cannot_reuse_an_older_scan() {
        let ctx = ServiceContext::with_settings(Default::default());
        mock_scan(&ctx, vec![]);
        assert!(capture_baseline_with(&ctx, &FixedEnumerator::new([])).is_err());
        let en = FixedEnumerator::new([HardwareSnapshot {
            serial_ports: vec![sample_serial("COM5", None, None)],
            ..Default::default()
        }]);
        assert!(capture_attached_and_triage_with(&ctx, &en).is_err());
        assert!(
            ctx.onboarding_session
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .triage
                .is_none()
        );
    }

    #[test]
    fn unavailable_baseline_categories_cannot_report_existing_devices() {
        struct PartialScan;
        impl HardwareEnumerator for PartialScan {
            fn snapshot(&self) -> ServiceResult<Scan> {
                Ok(Scan {
                    cameras_unavailable: true,
                    network_unavailable: true,
                    ..Default::default()
                })
            }
        }
        let ctx = ServiceContext::with_settings(Default::default());
        capture_baseline_with(&ctx, &PartialScan).unwrap();
        let en = FixedEnumerator::new([HardwareSnapshot {
            cameras: vec![ObservedCameraDevice {
                display_name: "Existing camera".into(),
                backend_kind: "native".into(),
            }],
            network_interfaces: vec![ObservedNetworkInterface {
                name: "eth0".into(),
                ipv4_kind: "private".into(),
                is_usb_like: false,
            }],
            serial_ports: vec![sample_serial("COM5", None, None)],
            ..Default::default()
        }]);
        let diff = capture_attached_and_triage_with(&ctx, &en).unwrap().diff;
        assert!(diff.cameras.is_empty() && diff.network_interfaces.is_empty());
        assert_eq!(diff.serial_ports.len(), 1);
    }

    #[test]
    fn closing_during_either_scan_cannot_recreate_a_session() {
        struct ClosingScan<'a>(&'a ServiceContext);
        impl HardwareEnumerator for ClosingScan<'_> {
            fn snapshot(&self) -> ServiceResult<Scan> {
                clear_onboarding_session(self.0);
                Ok(Scan::default())
            }
        }
        let ctx = ServiceContext::with_settings(Default::default());
        assert!(capture_baseline_with(&ctx, &ClosingScan(&ctx)).is_err());
        assert!(ctx.onboarding_session.lock().unwrap().is_none());
        capture_baseline_with(&ctx, &FixedEnumerator::new([HardwareSnapshot::default()])).unwrap();
        assert!(capture_attached_and_triage_with(&ctx, &ClosingScan(&ctx)).is_err());
        assert!(ctx.onboarding_session.lock().unwrap().is_none());
    }

    #[test]
    fn shared_bridges_require_matching_model_and_compatible_signatures() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let mut fp = mock_scan(
            &ctx,
            vec![sample_serial("COM5", Some(0x1a86), Some(0x7523))],
        )
        .fingerprint
        .unwrap();
        fp.reply_signature = Some("v1".into());
        let first = remember_laser(&ctx, fp.clone(), &sample_dossier("A"), true).unwrap();
        let second = remember_laser(&ctx, fp.clone(), &sample_dossier("B"), false).unwrap();
        assert_ne!(first.id, second.id);
        assert!(second.last_report_sent.is_none());
        fp.reply_signature = Some("v2".into());
        let third = remember_laser(&ctx, fp.clone(), &sample_dossier("B"), true).unwrap();
        assert_ne!(second.id, third.id);
        let moved = remember_laser(&ctx, fp, &sample_dossier(" b "), false).unwrap();
        assert_eq!(moved.id, third.id);
        assert_eq!(moved.last_report_sent, third.last_report_sent);
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 3);
    }

    fn galvo_shape(board: Option<&str>) -> beambench_common::onboarding::BslSetupShape {
        beambench_common::onboarding::BslSetupShape {
            board_name: board.map(str::to_owned),
            files: vec![beambench_common::onboarding::BslShapeFile {
                name: "lcsparam.cfg".into(),
                laser_type: Some(3),
                groups: vec!["mopaPar".into()],
                serializer_info: None,
            }],
        }
    }

    #[test]
    fn a_g3_and_another_bsl_laser_are_remembered_apart() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let g3 = remember_galvo_laser(&ctx, &galvo_shape(Some("SEA-LASER"))).unwrap();
        let other = remember_galvo_laser(&ctx, &galvo_shape(Some("ACMER"))).unwrap();
        assert_ne!(g3.id, other.id);
        assert_eq!(g3.fingerprint.key, "usb:04b4:1004");
        assert!(!g3.fingerprint.generic_bridge);
        // A scan alone cannot tell lasers with this board apart.
        let mut scanned = g3.fingerprint.clone();
        scanned.reply_signature = None;
        let unknown = remember_laser(&ctx, scanned, &sample_dossier("Galvo"), false).unwrap();
        assert_ne!(unknown.id, g3.id);
        assert_ne!(unknown.id, other.id);
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 3);
    }

    #[test]
    fn a_plain_scan_and_a_setup_read_of_one_galvo_laser_are_remembered_once() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let shape = galvo_shape(Some("ACMER"));
        let mut scanned = remember_galvo_laser(&ctx, &shape).unwrap().fingerprint;
        crate::persist::save_onboarding_lasers(&[]).unwrap();
        scanned.reply_signature = None;
        let first =
            remember_laser(&ctx, scanned.clone(), &sample_dossier("ACMER PM"), true).unwrap();
        let read = remember_galvo_laser(&ctx, &shape).unwrap();
        assert_eq!(read.id, first.id);
        assert_eq!(read.fingerprint.reply_signature, Some(shape.signature()));
        let again = remember_laser(&ctx, scanned, &sample_dossier("ACMER PM"), false).unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.fingerprint.reply_signature, Some(shape.signature()));
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 1);
    }

    #[test]
    fn a_read_without_the_board_name_is_the_same_galvo_laser() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let named = remember_galvo_laser(&ctx, &galvo_shape(Some("ACMER"))).unwrap();
        let unnamed = remember_galvo_laser(&ctx, &galvo_shape(None)).unwrap();
        assert_eq!(unnamed.id, named.id);
        // The board name stays once it is known.
        assert_eq!(
            unnamed.fingerprint.reply_signature,
            named.fingerprint.reply_signature
        );
        assert_eq!(
            unnamed.galvo_shape.unwrap().board_name.as_deref(),
            Some("ACMER")
        );
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 1);
        // Saving setup after a read without the name names the same laser.
        let unknown_board = galvo_shape(None).signature();
        name_galvo_laser(&ctx, &unknown_board, "My PM").unwrap();
        galvo_setup_ran(&unknown_board, &["fact".to_owned()]).unwrap();
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers[0].brand_and_model, "My PM");
        assert_eq!(lasers[0].galvo_facts_seen, ["fact"]);
    }

    #[test]
    fn a_board_name_read_later_fills_in_the_galvo_laser() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let unnamed = remember_galvo_laser(&ctx, &galvo_shape(None)).unwrap();
        let named = remember_galvo_laser(&ctx, &galvo_shape(Some("ACMER"))).unwrap();
        assert_eq!(named.id, unnamed.id);
        assert_eq!(
            named.fingerprint.reply_signature,
            Some(galvo_shape(Some("ACMER")).signature())
        );
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 1);
    }

    #[test]
    fn a_read_without_the_board_name_never_picks_between_two_lasers() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let first = remember_galvo_laser(&ctx, &galvo_shape(Some("ACMER"))).unwrap();
        let second = remember_galvo_laser(&ctx, &galvo_shape(Some("OTHER"))).unwrap();
        let unnamed = remember_galvo_laser(&ctx, &galvo_shape(None)).unwrap();
        assert_ne!(unnamed.id, first.id);
        assert_ne!(unnamed.id, second.id);
    }

    #[test]
    fn the_same_bsl_laser_read_twice_is_remembered_once() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let first = remember_galvo_laser(&ctx, &galvo_shape(Some("ACMER"))).unwrap();
        let again = remember_galvo_laser(&ctx, &galvo_shape(Some("ACMER"))).unwrap();
        assert_eq!(first.id, again.id);
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 1);
    }

    #[test]
    fn sending_details_updates_the_remembered_galvo_laser_in_place() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let shape = galvo_shape(Some("ACMER"));
        let first = remember_galvo_laser(&ctx, &shape).unwrap();
        assert_eq!(first.brand_and_model, "");
        let sent = remember_laser(
            &ctx,
            first.fingerprint.clone(),
            &sample_dossier("ACMER PM"),
            true,
        )
        .unwrap();
        assert_eq!(sent.id, first.id);
        assert_eq!(sent.brand_and_model, "ACMER PM");
        assert_eq!(sent.galvo_shape, Some(shape.clone()));
        // Reading it again keeps the name it was sent with.
        let read = remember_galvo_laser(&ctx, &shape).unwrap();
        assert_eq!(read.brand_and_model, "ACMER PM");
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 1);
    }

    #[test]
    fn naming_a_galvo_laser_needs_a_name_and_a_remembered_laser() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let shape = galvo_shape(Some("ACMER"));
        name_galvo_laser(&ctx, &shape.signature(), "Nobody").unwrap();
        assert!(list_remembered_lasers(&ctx).unwrap().is_empty());
        remember_galvo_laser(&ctx, &shape).unwrap();
        name_galvo_laser(&ctx, &shape.signature(), "  ").unwrap();
        name_galvo_laser(&ctx, "bsl1;board=other;", "Other").unwrap();
        assert_eq!(list_remembered_lasers(&ctx).unwrap()[0].brand_and_model, "");
        name_galvo_laser(&ctx, &shape.signature(), " ACMER PM ").unwrap();
        assert_eq!(
            list_remembered_lasers(&ctx).unwrap()[0].brand_and_model,
            "ACMER PM"
        );
    }

    fn galvo_record(findings: Vec<String>) -> beambench_common::onboarding::GalvoSetupRecord {
        beambench_common::onboarding::GalvoSetupRecord {
            record_id: None,
            fingerprint: None,
            shape: Some(galvo_shape(Some("ACMER"))),
            findings,
            outcome: "failed: Unsupported laser mode 5.".into(),
        }
    }

    #[test]
    fn a_report_carries_galvo_setup_entries_after_the_dossier() {
        let session = OnboardingSessionState {
            staged_dossier: Some(sample_dossier("ACMER PM")),
            galvo_setup: Some(galvo_record(vec!["lcsparam.cfg: laser type 5".into()])),
            ..OnboardingSessionState::default()
        };
        let entries = format_log_entries(&session, "ts");
        let kinds: Vec<serde_json::Value> = entries
            .iter()
            .map(|entry| serde_json::from_str::<serde_json::Value>(&entry.message).unwrap())
            .collect();
        assert_eq!(kinds[0]["kind"], "dossier");
        assert_eq!(kinds[1]["kind"], "galvo_setup");
        assert_eq!(kinds[1]["outcome"], "failed: Unsupported laser mode 5.");
        assert!(
            kinds
                .iter()
                .any(|row| row["shape"]["board_name"] == "ACMER")
        );
        let all = entries
            .iter()
            .map(|entry| entry.message.as_str())
            .collect::<String>();
        assert!(all.contains("lcsparam.cfg: laser type 5"), "{all}");
    }

    #[test]
    fn staging_a_galvo_review_copies_the_last_setup_read() {
        let ctx = ServiceContext::with_settings(Default::default());
        let record = galvo_record(vec!["lcsparam.cfg: laser type 5".into()]);
        *ctx.last_galvo_setup.lock().unwrap() = Some(record.clone());
        // An old scan must not ride along in a report sent from galvo setup.
        *ctx.onboarding_session.lock().unwrap() = Some(OnboardingSessionState {
            probed_port: Some("COM9".into()),
            ..OnboardingSessionState::default()
        });
        stage_galvo_review(&ctx, sample_dossier("ACMER PM")).unwrap();
        {
            let guard = ctx.onboarding_session.lock().unwrap();
            let session = guard.as_ref().unwrap();
            assert_eq!(session.galvo_setup.as_ref(), Some(&record));
            assert_eq!(session.probed_port, None);
            assert_eq!(
                session.staged_dossier.as_ref().unwrap().brand_and_model,
                "ACMER PM"
            );
        }
        // Back to the details and Continue keeps what setup read.
        stage_dossier(&ctx, sample_dossier("ACMER PM 30W")).unwrap();
        let guard = ctx.onboarding_session.lock().unwrap();
        assert_eq!(guard.as_ref().unwrap().galvo_setup.as_ref(), Some(&record));
        assert_eq!(galvo_setup_record(&ctx).unwrap(), Some(record));
    }

    #[test]
    fn a_galvo_review_without_a_setup_read_is_refused() {
        let ctx = ServiceContext::with_settings(Default::default());
        let error = stage_galvo_review(&ctx, sample_dossier("ACMER PM")).unwrap_err();
        assert!(
            error.to_string().contains("Run galvo laser setup first."),
            "{error}"
        );
        assert!(ctx.onboarding_session.lock().unwrap().is_none());
        assert_eq!(galvo_setup_record(&ctx).unwrap(), None);
    }

    #[test]
    fn galvo_findings_are_split_to_fit_the_entry_limit() {
        let findings: Vec<String> = (0..40)
            .map(|index| format!("{index:02} {}", "x".repeat(497)))
            .collect();
        let session = OnboardingSessionState {
            staged_dossier: Some(sample_dossier("ACMER PM")),
            galvo_setup: Some(galvo_record(findings.clone())),
            ..OnboardingSessionState::default()
        };
        let entries = format_log_entries(&session, "ts");
        assert!(entries.len() <= MAX_ONBOARDING_LOG_ENTRIES);
        let galvo: Vec<serde_json::Value> = entries
            .iter()
            .map(|entry| {
                assert!(
                    entry.message.chars().count() <= MAX_ONBOARDING_LOG_MESSAGE_CHARS,
                    "{}",
                    entry.message
                );
                serde_json::from_str::<serde_json::Value>(&entry.message).unwrap()
            })
            .filter(|value| value["kind"] == "galvo_setup")
            .collect();
        assert!(galvo.len() > 2, "{galvo:#?}");
        assert!(galvo.iter().all(|value| value["truncated"].is_null()));
        let sent: Vec<String> = galvo
            .iter()
            .filter_map(|value| value["findings"].as_array())
            .flatten()
            .map(|finding| finding.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(sent, findings[..sent.len()]);
        assert!(sent.len() >= 30, "{}", sent.len());
    }

    #[test]
    fn different_models_sharing_04b4_1004_never_merge_or_overwrite_each_other() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let unsigned_bsl = LaserFingerprint {
            key: BSL_BOARD_KEY.to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x04b4),
            product_id: Some(0x1004),
            generic_bridge: false,
            reply_signature: None,
        };
        let acmer = remember_laser(
            &ctx,
            unsigned_bsl.clone(),
            &sample_dossier("ACMER PM 30W"),
            true,
        )
        .unwrap();
        let atomstack = remember_laser(
            &ctx,
            unsigned_bsl.clone(),
            &sample_dossier("Atomstack M4"),
            true,
        )
        .unwrap();
        assert_ne!(acmer.id, atomstack.id);
        let g3_shape = BslSetupShape {
            board_name: Some("SEA-LASER".into()),
            files: vec![
                beambench_common::onboarding::BslShapeFile {
                    name: "lcsparam.cfg".into(),
                    laser_type: Some(0),
                    groups: vec!["LmcPar".into()],
                    serializer_info: None,
                },
                beambench_common::onboarding::BslShapeFile {
                    name: "lcsparam_red.cfg".into(),
                    laser_type: Some(3),
                    groups: vec!["LmcPar".into()],
                    serializer_info: None,
                },
            ],
        };
        let g3 = remember_galvo_laser(&ctx, &g3_shape).unwrap();
        assert_ne!(g3.id, acmer.id);
        assert_ne!(g3.id, atomstack.id);
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 3);
    }

    #[test]
    fn a_single_acmer_record_and_a_g3_never_match_each_other_in_either_order() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let unsigned_bsl = LaserFingerprint {
            key: BSL_BOARD_KEY.to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x04b4),
            product_id: Some(0x1004),
            generic_bridge: false,
            reply_signature: None,
        };
        let g3_shape = BslSetupShape {
            board_name: Some("SEA-LASER".into()),
            files: vec![
                beambench_common::onboarding::BslShapeFile {
                    name: "lcsparam.cfg".into(),
                    laser_type: Some(0),
                    groups: vec!["LmcPar".into()],
                    serializer_info: None,
                },
                beambench_common::onboarding::BslShapeFile {
                    name: "lcsparam_red.cfg".into(),
                    laser_type: Some(3),
                    groups: vec!["LmcPar".into()],
                    serializer_info: None,
                },
            ],
        };
        // Direction 1: single existing ACMER record must NOT be overwritten by a G3 read.
        let acmer = remember_laser(
            &ctx,
            unsigned_bsl.clone(),
            &sample_dossier("ACMER PM 30W"),
            true,
        )
        .unwrap();
        let g3 = remember_galvo_laser(&ctx, &g3_shape).unwrap();
        assert_ne!(g3.id, acmer.id);
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 2);
        assert!(lasers.iter().any(|l| l.brand_and_model == "ACMER PM 30W"));

        // Direction 2: single existing signed G3 (unnamed) must NOT be hijacked by an ACMER scan.
        crate::persist::save_onboarding_lasers(&[]).unwrap();
        let g3_first = remember_galvo_laser(&ctx, &g3_shape).unwrap();
        let acmer_second =
            remember_laser(&ctx, unsigned_bsl, &sample_dossier("ACMER PM 30W"), true).unwrap();
        assert_ne!(acmer_second.id, g3_first.id);
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 2);
    }

    #[test]
    fn quick_report_attaches_bound_record_id_even_after_reading_another_board() {
        let ctx = ServiceContext::with_settings(Default::default());
        crate::ops::bsl_setup::record_connect_failure(
            &ctx,
            None,
            "[bsl_unexpected_reply] board A detail",
        );
        let board_a = galvo_setup_record(&ctx).unwrap().unwrap();
        let board_a_id = board_a.record_id.clone().expect("record_id assigned");

        // A second board read overwrites the global last_galvo_setup.
        crate::ops::bsl_setup::record_connect_failure(
            &ctx,
            None,
            "[bsl_status_timeout] board B detail",
        );
        let board_b = galvo_setup_record(&ctx).unwrap().unwrap();
        assert_ne!(board_b.record_id, Some(board_a_id.clone()));

        // Staging with board A's record_id must attach board A, never board B.
        stage_galvo_review_by_id(&ctx, sample_dossier("ACMER PM 30W"), Some(&board_a_id)).unwrap();
        let staged = ctx
            .onboarding_session
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .galvo_setup
            .clone()
            .unwrap();
        assert!(
            staged.outcome.contains("board A detail"),
            "{}",
            staged.outcome
        );
        assert!(
            !staged.outcome.contains("board B detail"),
            "{}",
            staged.outcome
        );

        // An unknown record_id must fail instead of silently attaching board B.
        let err = stage_galvo_review_by_id(
            &ctx,
            sample_dossier("ACMER PM 30W"),
            Some("galvo-setup-nonexistent"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("no longer available"), "{err}");
    }

    #[test]
    fn bsl_connect_failure_is_carried_in_minimized_onboarding_reports_without_usb_paths() {
        let ctx = ServiceContext::with_settings(Default::default());
        crate::ops::bsl_setup::record_connect_failure(
            &ctx,
            None,
            "[bsl_unexpected_reply] The laser answered, but not with a status reply (it sent 12 bytes: 01 01 20 00 [reason: wrong_length]; then timed out; /Users/alice/LmcPar.cfg). [older board 0101: 12 bytes: 00 00 ff ff 80 00 aa 05 00 00 00 00, 12 bytes: 01 01 20 00 12 34 5a 00 00 00 00 07; 0110: 12 bytes: 01 10 05 12 08 0d 00 00 00 00 00 09] [endpoints: 02 out Bulk, 84 in Bulk, 06 out Bulk, 88 in Bulk]",
        );
        let stored = galvo_setup_record(&ctx).unwrap().unwrap();
        assert!(!stored.outcome.contains("alice"), "{}", stored.outcome);
        stage_galvo_review(&ctx, sample_dossier("ACMER PM 30W")).unwrap();
        let preview = crate::ops::feedback::preview_feedback_report(
            &ctx,
            beambench_common::feedback::FeedbackReportInput {
                kind: beambench_common::feedback::FeedbackKind::Connectivity,
                title: Some("ACMER PM 30W".into()),
                description: None,
                notes: None,
                reply_to_email: None,
                include_project_file: false,
                source_context: Some(beambench_common::feedback::FeedbackSourceContext {
                    feature: Some("machine_onboarding".into()),
                    ..Default::default()
                }),
            },
        )
        .unwrap();
        assert!(preview.connection_events.is_empty());
        let logs: Vec<&str> = preview
            .recent_logs
            .iter()
            .filter(|e| e.target == ONBOARDING_LOG_TARGET)
            .map(|e| e.message.as_str())
            .collect();
        let joined = logs.join("\n");
        assert!(joined.contains("bsl_unexpected_reply"), "{joined}");
        assert!(joined.contains("12 bytes: 01 01 20 00"), "{joined}");
        // What an older board said about itself arrives whole.
        assert!(
            joined.contains("0110: 12 bytes: 01 10 05 12 08 0d 00 00 00 00 00 09"),
            "{joined}"
        );
        assert!(joined.contains("endpoints: 02 out Bulk"), "{joined}");
        assert!(joined.contains("step: connecting to the laser"), "{joined}");
        assert!(!joined.contains("bus "), "{joined}");
        assert!(!joined.contains("ports "), "{joined}");
    }

    #[test]
    fn different_models_sharing_identical_board_signature_never_merge() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let shared_sig = "bsl1;board=SEA-LASER;lcsparam.cfg=3:mopaPar;";
        let fp = LaserFingerprint {
            key: BSL_BOARD_KEY.to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x04b4),
            product_id: Some(0x1004),
            generic_bridge: false,
            reply_signature: Some(shared_sig.to_owned()),
        };
        let pm30 = remember_laser_with_report(
            &ctx,
            fp.clone(),
            &sample_dossier("ACMER PM 30W"),
            true,
            Some("r-pm30"),
        )
        .unwrap();
        let pm50 = remember_laser_with_report(
            &ctx,
            fp,
            &sample_dossier("ACMER PM 50W"),
            true,
            Some("r-pm50"),
        )
        .unwrap();
        assert_ne!(pm30.id, pm50.id);
        assert_eq!(pm30.last_report_id.as_deref(), Some("r-pm30"));
        assert_eq!(pm50.last_report_id.as_deref(), Some("r-pm50"));
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 2);
        assert!(lasers.iter().any(|l| l.brand_and_model == "ACMER PM 30W"
            && l.last_report_id.as_deref() == Some("r-pm30")));
        assert!(lasers.iter().any(|l| l.brand_and_model == "ACMER PM 50W"
            && l.last_report_id.as_deref() == Some("r-pm50")));
    }

    #[test]
    fn galvo_setup_record_by_id_returns_exact_record_after_intervening_board_read() {
        let ctx = ServiceContext::with_settings(Default::default());
        let id_a = crate::ops::bsl_setup::record_connect_failure_with_id(
            &ctx,
            None,
            "[bsl_status_timeout] board A timeout",
            Some("attempt-board-a"),
        );
        let id_b = crate::ops::bsl_setup::record_connect_failure_with_id(
            &ctx,
            None,
            "[bsl_unexpected_reply] board B unexpected",
            Some("attempt-board-b"),
        );
        assert_eq!(id_a, "attempt-board-a");
        assert_eq!(id_b, "attempt-board-b");

        let rec_a = galvo_setup_record_by_id(&ctx, Some("attempt-board-a"))
            .unwrap()
            .unwrap();
        assert!(
            rec_a.outcome.contains("board A timeout"),
            "{}",
            rec_a.outcome
        );
        assert!(!rec_a.outcome.contains("board B"), "{}", rec_a.outcome);

        // Requesting an unknown record_id never silently returns board B.
        assert_eq!(
            galvo_setup_record_by_id(&ctx, Some("attempt-missing")).unwrap(),
            None
        );
    }

    #[test]
    fn rereading_shared_signature_and_submitting_followup_never_creates_unnamed_third_entry() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let shape = galvo_shape(Some("SEA-LASER"));
        let fp = LaserFingerprint {
            key: BSL_BOARD_KEY.to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x04b4),
            product_id: Some(0x1004),
            generic_bridge: false,
            reply_signature: Some(shape.signature()),
        };

        // Remember two distinct models sharing the exact same board signature.
        let pm30 = remember_laser_with_report(
            &ctx,
            fp.clone(),
            &sample_dossier("ACMER PM 30W"),
            true,
            Some("r-pm30"),
        )
        .unwrap();
        let pm50 = remember_laser_with_report(
            &ctx,
            fp,
            &sample_dossier("ACMER PM 50W"),
            true,
            Some("r-pm50"),
        )
        .unwrap();
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 2);

        // Reading one of them again must return a fingerprint without persisting an unnamed 3rd entry.
        let reread = remember_galvo_laser(&ctx, &shape).unwrap();
        assert_eq!(
            reread.fingerprint.reply_signature.as_deref(),
            Some(shape.signature().as_str())
        );
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 2);

        // Submitting a follow-up for ACMER PM 30W updates PM 30W in place and leaves only the 2 named entries.
        let updated = remember_laser_with_report(
            &ctx,
            reread.fingerprint,
            &sample_dossier("ACMER PM 30W"),
            true,
            Some("r-pm30-followup"),
        )
        .unwrap();
        assert_eq!(updated.id, pm30.id);
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 2);
        assert!(lasers.iter().all(|l| !l.brand_and_model.trim().is_empty()));
        assert!(lasers.iter().any(|l| l.id == pm30.id
            && l.brand_and_model == "ACMER PM 30W"
            && l.last_report_id.as_deref() == Some("r-pm30-followup")));
        assert!(lasers.iter().any(|l| l.id == pm50.id
            && l.brand_and_model == "ACMER PM 50W"
            && l.last_report_id.as_deref() == Some("r-pm50")));
    }

    #[test]
    fn third_controller_without_board_name_preserves_unknown_board_identity_when_two_boards_share_files()
     {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());

        // Two different controllers sharing the same settings files but distinct board names.
        let shape_a = galvo_shape(Some("ACMER"));
        let shape_b = galvo_shape(Some("OTHER"));
        remember_galvo_laser(&ctx, &shape_a).unwrap();
        name_galvo_laser(&ctx, &shape_a.signature(), "Laser A").unwrap();
        remember_galvo_laser(&ctx, &shape_b).unwrap();
        name_galvo_laser(&ctx, &shape_b.signature(), "Laser B").unwrap();

        // A third controller supplies no board name (board=-) with the same settings files.
        let shape_unknown = galvo_shape(None);
        remember_galvo_laser(&ctx, &shape_unknown).unwrap();
        name_galvo_laser(&ctx, &shape_unknown.signature(), "Laser C").unwrap();

        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 3);
        let laser_c = lasers
            .iter()
            .find(|l| l.brand_and_model == "Laser C")
            .expect("Laser C must be remembered");
        assert_eq!(
            laser_c.fingerprint.reply_signature.as_deref(),
            Some(shape_unknown.signature().as_str())
        );
        assert_eq!(
            laser_c
                .galvo_shape
                .as_ref()
                .and_then(|s| s.board_name.as_deref()),
            None
        );

        // Even calling name_galvo_laser directly with board=- must preserve unknown board identity.
        name_galvo_laser(&ctx, &shape_unknown.signature(), "Laser D").unwrap();
        let lasers = list_remembered_lasers(&ctx).unwrap();
        let laser_d = lasers
            .iter()
            .find(|l| l.brand_and_model == "Laser D")
            .expect("Laser D must be remembered");
        assert_eq!(
            laser_d.fingerprint.reply_signature.as_deref(),
            Some(shape_unknown.signature().as_str())
        );
        assert_eq!(
            laser_d
                .galvo_shape
                .as_ref()
                .and_then(|s| s.board_name.as_deref()),
            None
        );
    }

    #[test]
    fn missing_board_name_reread_keeps_followup_and_save_clean_without_duplicates() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(Default::default());
        let known_shape = galvo_shape(Some("SEA-LASER"));
        let missing_board_shape = galvo_shape(None);
        let known_fp = LaserFingerprint {
            key: BSL_BOARD_KEY.to_owned(),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(0x04b4),
            product_id: Some(0x1004),
            generic_bridge: false,
            reply_signature: Some(known_shape.signature()),
        };

        // Start with two distinct models sharing the same known board signature.
        let pm30 = remember_laser_with_report(
            &ctx,
            known_fp.clone(),
            &sample_dossier("ACMER PM 30W"),
            true,
            Some("r-pm30"),
        )
        .unwrap();
        let pm50 = remember_laser_with_report(
            &ctx,
            known_fp,
            &sample_dossier("ACMER PM 50W"),
            true,
            Some("r-pm50"),
        )
        .unwrap();
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 2);

        // 1. Reread without board name: must NOT persist a duplicate unnamed entry.
        let reread = remember_galvo_laser(&ctx, &missing_board_shape).unwrap();
        assert_eq!(list_remembered_lasers(&ctx).unwrap().len(), 2);

        // 2. Submit a follow-up report for ACMER PM 30W after the missing-board-name reread:
        // must update PM 30W in place, keep its known board name, and never create a duplicate.
        let updated = remember_laser_with_report(
            &ctx,
            reread.fingerprint,
            &sample_dossier("ACMER PM 30W"),
            true,
            Some("r-pm30-followup"),
        )
        .unwrap();
        assert_eq!(updated.id, pm30.id);
        assert_eq!(
            updated.fingerprint.reply_signature.as_deref(),
            Some(known_shape.signature().as_str())
        );
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 2);
        assert!(lasers.iter().any(|l| l.id == pm30.id
            && l.brand_and_model == "ACMER PM 30W"
            && l.last_report_id.as_deref() == Some("r-pm30-followup")));
        assert!(lasers.iter().any(|l| l.id == pm50.id
            && l.brand_and_model == "ACMER PM 50W"
            && l.last_report_id.as_deref() == Some("r-pm50")));

        // 3. Save an existing model after a missing-board-name reread: must keep only the 2 models.
        let _reread_again = remember_galvo_laser(&ctx, &missing_board_shape).unwrap();
        name_galvo_laser(&ctx, &missing_board_shape.signature(), "ACMER PM 50W").unwrap();
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 2);

        // 4. Save a brand-new 3rd model after a missing-board-name reread: creates a clean 3rd entry
        // with no inherited report history while leaving PM 30W and PM 50W intact.
        name_galvo_laser(&ctx, &missing_board_shape.signature(), "ACMER PM 80W").unwrap();
        let lasers = list_remembered_lasers(&ctx).unwrap();
        assert_eq!(lasers.len(), 3);
        let pm80 = lasers
            .iter()
            .find(|l| l.brand_and_model == "ACMER PM 80W")
            .expect("ACMER PM 80W must be saved");
        assert_eq!(pm80.last_report_id, None);
        assert_eq!(pm80.last_report_sent, None);
    }
}
