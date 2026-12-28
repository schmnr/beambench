//! Shared types for unsupported laser onboarding (fingerprinting, triage,
//! dossier collection, remembered lasers, and staged bring-up).

use serde::{Deserialize, Serialize};

use crate::machine::ControllerModel;

/// Maximum length of any device-supplied string kept in onboarding snapshots.
pub const MAX_ONBOARDING_DEVICE_STRING_CHARS: usize = 64;

/// Maximum raw reply bytes retained per serial probe step.
pub const MAX_ONBOARDING_PROBE_REPLY_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedUsbInterface {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Read-only USB device observation. Intentionally omits USB serial numbers so
/// reports never carry a unit-identifying hardware serial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedUsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub device_class: u8,
    pub device_subclass: u8,
    pub device_protocol: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    #[serde(default)]
    pub interfaces: Vec<ObservedUsbInterface>,
    pub bus_id: String,
    #[serde(default)]
    pub port_numbers: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_hint: Option<String>,
}

impl ObservedUsbDevice {
    pub fn item_key(&self) -> String {
        let ports = self
            .port_numbers
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(".");
        format!(
            "usb:{}:{}:{:04x}:{:04x}",
            self.bus_id, ports, self.vendor_id, self.product_id
        )
    }

    pub fn is_hub(&self) -> bool {
        self.device_class == 0x09
            || (!self.interfaces.is_empty() && self.interfaces.iter().all(|i| i.class == 0x09))
    }

    pub fn is_camera(&self) -> bool {
        let has_video =
            self.device_class == 0x0e || self.interfaces.iter().any(|i| i.class == 0x0e);
        let has_controller_interface = self.device_class == 0xff
            || self.device_class == 0x02
            || self
                .interfaces
                .iter()
                .any(|i| i.class == 0xff || i.class == 0x02);
        has_video && !has_controller_interface
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedSerialPort {
    pub port_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vid: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
}

impl ObservedSerialPort {
    pub fn item_key(&self) -> String {
        format!("serial:{}", self.port_name)
    }
}

/// Read-only camera observation. Intentionally omits `camera_id` (which can
/// embed hardware unique IDs on macOS) and dimensions (always zero without
/// opening the camera).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedCameraDevice {
    pub display_name: String,
    pub backend_kind: String,
}

impl ObservedCameraDevice {
    pub fn item_key(&self, occurrence: usize) -> String {
        format!(
            "camera:{}:{}:{}",
            self.backend_kind, self.display_name, occurrence
        )
    }
}

/// Read-only network interface observation. `ipv4_kind` is one of
/// `"link_local"`, `"private"`, `"other"`, or `"none"`. Never stores an IP or
/// MAC address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedNetworkInterface {
    pub name: String,
    pub ipv4_kind: String,
    pub is_usb_like: bool,
}

impl ObservedNetworkInterface {
    pub fn item_key(&self) -> String {
        format!("net:{}", self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareSnapshot {
    pub taken_at: String,
    #[serde(default)]
    pub usb_devices: Vec<ObservedUsbDevice>,
    #[serde(default)]
    pub serial_ports: Vec<ObservedSerialPort>,
    #[serde(default)]
    pub cameras: Vec<ObservedCameraDevice>,
    #[serde(default)]
    pub network_interfaces: Vec<ObservedNetworkInterface>,
}

impl HardwareSnapshot {
    pub fn total_count(&self) -> usize {
        self.usb_devices.len()
            + self.serial_ports.len()
            + self.cameras.len()
            + self.network_interfaces.len()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmptyScanCounts {
    pub usb_before: usize,
    pub usb_after: usize,
    pub serial_before: usize,
    pub serial_after: usize,
    pub usb_serial_after: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareDiff {
    /// Only for a genuinely empty comparison, never a filtered selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_scan: Option<EmptyScanCounts>,
    #[serde(default)]
    pub usb_devices: Vec<ObservedUsbDevice>,
    #[serde(default)]
    pub serial_ports: Vec<ObservedSerialPort>,
    #[serde(default)]
    pub cameras: Vec<ObservedCameraDevice>,
    #[serde(default)]
    pub network_interfaces: Vec<ObservedNetworkInterface>,
    pub unchanged_count: usize,
}

impl HardwareDiff {
    pub fn is_empty(&self) -> bool {
        self.usb_devices.is_empty()
            && self.serial_ports.is_empty()
            && self.cameras.is_empty()
            && self.network_interfaces.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingTier {
    KnownProtocol,
    KnownTransportNeedsReview,
    UnknownProtocol,
    NoDeviceDetected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintTransport {
    RawUsb,
    Serial,
    Network,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaserFingerprint {
    pub key: String,
    pub transport: FingerprintTransport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<u16>,
    pub generic_bridge: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_signature: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParsedGrblSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel_x_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel_y_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s_value_max: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laser_mode: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeOutcome {
    OpenFailed,
    Silent,
    UnreadableBytes,
    Recognized,
    UnrecognizedReply,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingProbeStep {
    pub baud: u32,
    pub sent: String,
    pub reply_printable: String,
    pub reply_hex: String,
    pub outcome: ProbeOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnboardingTriageResult {
    pub tier: OnboardingTier,
    pub summary_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_adapter: Option<ControllerModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_warning_code: Option<String>,
    pub diff: HardwareDiff,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<LaserFingerprint>,
    #[serde(default)]
    pub probe_transcript: Vec<OnboardingProbeStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parsed_grbl_settings: Option<ParsedGrblSettings>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionKind {
    Gantry,
    Galvo,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingPeripherals {
    #[serde(default)]
    pub homing: bool,
    #[serde(default)]
    pub autofocus: bool,
    #[serde(default)]
    pub air_assist: bool,
    #[serde(default)]
    pub door_interlock: bool,
    #[serde(default)]
    pub camera: bool,
    #[serde(default)]
    pub rotary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OnboardingDossierInput {
    pub brand_and_model: String,
    #[serde(default)]
    pub laser_sources: String,
    #[serde(default)]
    pub motion_kind: MotionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_mm: Option<[f64; 2]>,
    #[serde(default)]
    pub peripherals: OnboardingPeripherals,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_url: Option<String>,
    #[serde(default)]
    pub willing_to_test: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedLaser {
    pub id: String,
    pub fingerprint: LaserFingerprint,
    pub brand_and_model: String,
    pub first_seen: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report_sent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_notice_version: Option<String>,
    #[serde(default)]
    pub wave_done: u8,
    #[serde(default)]
    pub recordings_sent: Vec<String>,
    #[serde(default)]
    pub steps_passed: Vec<String>,
    /// What galvo setup read from this laser, for a laser whose USB identity
    /// many lasers share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo_shape: Option<BslSetupShape>,
    /// The catalog facts this laser's last galvo setup ran with, so a later
    /// catalog that carries the same facts is not news for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub galvo_facts_seen: Vec<String>,
}

/// One settings file of a galvo laser with a BSL board, by its names only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslShapeFile {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laser_type: Option<u32>,
    /// The settings groups the laser's software wrote for the source, sorted.
    #[serde(default)]
    pub groups: Vec<String>,
    /// What the laser's software says about the version that wrote the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serializer_info: Option<String>,
}

/// What kind of galvo laser a BSL board is in, from the settings files that
/// were read: names, laser types and groups. Never a value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslSetupShape {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_name: Option<String>,
    #[serde(default)]
    pub files: Vec<BslShapeFile>,
}

/// The last time galvo setup read a laser, worked or failed, for the report
/// its owner may send.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalvoSetupRecord {
    /// Stable identifier for this specific read/connect attempt so a later read
    /// of another board cannot silently replace the record attached to a report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    /// The remembered laser, when the read got far enough to tell which.
    pub fingerprint: Option<LaserFingerprint>,
    pub shape: Option<BslSetupShape>,
    pub findings: Vec<String>,
    /// `read`, or `failed: ` and what went wrong.
    pub outcome: String,
}

impl BslSetupShape {
    /// Tells lasers with the same board apart. The software version is left
    /// out, so updating the laser's software does not make a new laser.
    pub fn signature(&self) -> String {
        let board = self.board_name.as_deref().map_or_else(
            || "-".to_owned(),
            |name| {
                name.chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect()
            },
        );
        let mut files: Vec<&BslShapeFile> = self.files.iter().collect();
        files.sort_by(|left, right| left.name.cmp(&right.name));
        let mut signature = format!("bsl1;board={board};");
        for file in files {
            let mut groups = file.groups.clone();
            groups.sort();
            let laser_type = file
                .laser_type
                .map_or_else(|| "-".to_owned(), |kind| kind.to_string());
            signature.push_str(&format!("{}={laser_type}:{};", file.name, groups.join(",")));
        }
        signature
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingRequest {
    pub id: String,
    pub title_key: String,
    pub instruction_key: String,
    pub max_seconds: u32,
}

/// Declaration order is the safety order, independent of the order in a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStepKind {
    ReadStatus,
    ColdStartStatus,
    Stop,
    WaitJob,
    BeamOffJob,
    LowPowerMark,
}

impl OnboardingStepKind {
    /// Stable identifiers in RememberedLaser.steps_passed.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadStatus => "read_status",
            Self::ColdStartStatus => "cold_start_status",
            Self::Stop => "stop",
            Self::WaitJob => "wait_job",
            Self::BeamOffJob => "beam_off_job",
            Self::LowPowerMark => "low_power_mark",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressEntry {
    pub fingerprint_key: String,
    pub reply_signature: Option<String>,
    pub controller_label: String,
    pub wave: u8,
    pub steps: Vec<OnboardingStepKind>,
    pub recording_requests: Vec<RecordingRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaserNews {
    pub laser_id: String,
    pub new_steps: Vec<OnboardingStepKind>,
    pub new_recording_requests: Vec<RecordingRequest>,
    /// The laser catalog facts that change this galvo laser's setup.
    #[serde(default)]
    pub galvo_facts: Vec<String>,
}
