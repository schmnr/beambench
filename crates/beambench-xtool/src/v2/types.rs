//! Shared data types, error definitions, event translators, and calibration parsers for xTool V2.
//!
//! Portions adapted from MIT-licensed PiLight (`crates/xtool/src/v2.rs`,
//! `crates/core/src/xtool_p3.rs`, `crates/core/src/xtool_v2.rs`, and
//! `src-tauri/src/session/xtool_v2/gs.rs`, commit `1aed62f`).
//! Copyright (c) 2026 PiLight Developers.

use std::io;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use uuid::Uuid;

use super::framing::FrameError;

/// Default X1 CO2 empty-bed focus position (V axis, mm downward from top) when the device
/// calibration file `laser_force_measure.json` is unavailable.
pub const X1_DEFAULT_BED_FOCUS_V: f64 = 151.157;
/// Default X1 bed-below-focus calibration offset (mm).
pub const X1_BED_BELOW_FOCUS: f64 = -2.08;

/// P3 IR sensor distance to material surface when in focus (40 mm lens), mm.
pub const P3_FOCUS_DISTANCE: f64 = 142.3;
/// P3 lift position focusing on a 0 mm surface on the slats, mm.
pub const P3_BED_FOCUS_V: f64 = 179.85;
/// P3 measure approach margin before fine reading, mm.
pub const P3_APPROACH_MARGIN: f64 = 1.5;
/// Maximum allowed P3 reading past `P3_BED_FOCUS_V` before rejecting as hole/off-bed, mm.
pub const P3_MOST_BELOW: f64 = 2.0;

/// Default F2 Ultra bare-bed autofocus lift position (mm), measured on physical hardware in
/// PiLight (`src/lib/pidev/drivers.ts`, commit `1aed62f`: bare bed 7.62 mm, 5.94 mm jig plate
/// 13.56 mm). Subtracted from the autofocus lift reported by `gs_wait_focus` when the profile
/// does not override `xtool_v2_focus_v_mm`.
pub const F2_ULTRA_DEFAULT_BED_Z_MM: f64 = 7.62;

/// Typed errors produced by the xTool V2 transport and protocol client.
#[derive(Debug, Error)]
pub enum V2Error {
    #[error("xTool V2 I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("xTool V2 TLS error: {0}")]
    Tls(String),
    #[error("xTool V2 WebSocket handshake failed: {0}")]
    Handshake(String),
    #[error("xTool V2 wire frame error: {0}")]
    Frame(#[from] FrameError),
    #[error("xTool V2 JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("xTool V2 protocol error: {0}")]
    Protocol(String),
    #[error("xTool V2 requires physical button pairing: {message}")]
    PairingRequired { message: String },
    #[error("xTool V2 pairing refused{}: {message}", code.map(|c| format!(" (code {c})")).unwrap_or_default())]
    PairingRefused { code: Option<i64>, message: String },
    #[error("xTool V2 pairing cancelled")]
    PairingCancelled,
    #[error("xTool V2 pairing timed out waiting for physical button press")]
    PairingTimeout,
    #[error("xTool V2 session is not paired")]
    NotPaired,
    #[error("xTool V2 operation timed out: {operation}")]
    Timeout { operation: String },
    #[error("xTool V2 device refused {endpoint} (code {code}): {message}")]
    DeviceRefused {
        endpoint: String,
        code: i64,
        message: String,
    },
    #[error("xTool V2 upload failed: {0}")]
    Upload(String),
    #[error("xTool V2 download failed: {0}")]
    Download(String),
    #[error("xTool V2 file checksum mismatch for {filename}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        filename: String,
        expected: String,
        actual: String,
    },
    #[error("xTool V2 stop was not confirmed idle: {reason}")]
    StopNotConfirmed { reason: String },
    #[error("xTool V2 lid interlock blocked operation: {0}")]
    LidBlocked(String),
    #[error("xTool V2 measurement invalid: {0}")]
    InvalidMeasurement(String),
    #[error("xTool V2 connection closed: {0}")]
    Closed(String),
    #[error("xTool V2 operation aborted by emergency stop")]
    Cancelled,
}

/// Which JSON request dialect a V2 xTool machine speaks over port 28900.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2Dialect {
    /// X1 / original V2 request set (`/v1/project/...`, `/v1/platform/...`).
    X1,
    /// GS / P-series request set (`/v1/device/machineInfo`, `/v1/processing/...`, `/v1/peripheral/param`),
    /// spoken by F1, F1 Ultra, F2 Ultra, F2 Ultra UV, P2, P2S, and P3.
    Gs,
}

/// How the `file_stream` WebSocket is managed across transfers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2FileSocketMode {
    /// Open a fresh `file_stream` socket per transfer with 64 KB chunks (X1, F2 Ultra, P3).
    #[default]
    PerTransfer,
    /// Open `file_stream` at connect, keep it alive with `0x21`/`0x02` beats, and use 1 MB chunks (P2 / P2S).
    Kept,
}

/// Persistent pairing credentials for an xTool V2 controller.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct V2PairedCredentials {
    /// Optional client/session UUID; generated automatically if empty.
    #[serde(default)]
    pub client_id: String,
    /// Long-lived pairing token returned by `/v1/user/auth-status` or `/v1/user/parity`.
    #[serde(default)]
    pub token: String,
    /// Optional device serial number reported by the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_sn: Option<String>,
    /// Optional device model reported by the machine (e.g. `"P3"`, `"P2S"`, `"F2 Ultra"`, `"X1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
}

/// Normalized execution mode reported by a V2 controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2WorkMode {
    #[default]
    Idle,
    WorkReady,
    WorkPlay,
    WorkPause,
    WorkDone,
    Unknown,
}

/// Snapshot of an xTool V2 machine's current runtime state.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct V2DeviceState {
    pub mode: V2WorkMode,
    pub raw_mode: String,
    pub sub_mode: String,
    pub desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lid_open: Option<bool>,
    pub framing: bool,
    pub busy: bool,
}

impl V2DeviceState {
    /// Returns true if the controller is confirmed idle / finished and not running or armed.
    pub fn is_idle(&self) -> bool {
        matches!(self.mode, V2WorkMode::Idle | V2WorkMode::WorkDone) && !self.busy && !self.framing
    }

    /// Build a state snapshot from GS `/v1/device/runtime-infos` `curMode` fields.
    pub fn from_gs_cur_mode(mode: &str, sub_mode: &str, desc: &str) -> Self {
        let framing = desc.eq_ignore_ascii_case("frame");
        let work_mode = if mode.eq_ignore_ascii_case("Work") {
            match sub_mode {
                "working" => V2WorkMode::WorkPlay,
                "pause" | "paused" => V2WorkMode::WorkPause,
                _ => V2WorkMode::WorkReady,
            }
        } else if mode.eq_ignore_ascii_case("Idle")
            || mode.eq_ignore_ascii_case("P_IDLE")
            || mode.eq_ignore_ascii_case("Standby")
        {
            V2WorkMode::Idle
        } else if mode.eq_ignore_ascii_case("P_WORK_DONE") {
            V2WorkMode::WorkDone
        } else {
            V2WorkMode::Unknown
        };
        let busy = matches!(work_mode, V2WorkMode::WorkPlay | V2WorkMode::WorkPause);
        Self {
            mode: work_mode,
            raw_mode: mode.to_string(),
            sub_mode: sub_mode.to_string(),
            desc: desc.to_string(),
            lid_open: None,
            framing: framing && matches!(work_mode, V2WorkMode::WorkPlay | V2WorkMode::WorkReady),
            busy,
        }
    }

    /// Build a state snapshot from an X1 `/v1/platform/device/state` mode string.
    pub fn from_x1_mode(mode: &str, framing: bool) -> Self {
        let work_mode = match mode {
            "WorkPlay" => V2WorkMode::WorkPlay,
            "WorkReady" => V2WorkMode::WorkReady,
            "WorkPause" => V2WorkMode::WorkPause,
            "Idle" | "Standby" => V2WorkMode::Idle,
            _ => V2WorkMode::Unknown,
        };
        let busy = matches!(work_mode, V2WorkMode::WorkPlay | V2WorkMode::WorkPause);
        Self {
            mode: work_mode,
            raw_mode: mode.to_string(),
            sub_mode: String::new(),
            desc: String::new(),
            lid_open: None,
            framing: framing && matches!(work_mode, V2WorkMode::WorkPlay | V2WorkMode::WorkReady),
            busy,
        }
    }
}

/// Machine identity and initial status gathered during `connect_and_identify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2MachineInfo {
    pub host: String,
    pub port: u16,
    pub dialect: V2Dialect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_sn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_code: Option<String>,
    pub paired: bool,
    pub initial_state: V2DeviceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_machine_info: Option<Value>,
}

/// Normalized job/frame process lifecycle action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2ProcessAction {
    Ready,
    Start,
    Pause,
    Resume,
    Finish,
    Cancel,
    Other(String),
}

impl V2ProcessAction {
    pub fn from_wire(action: &str) -> Self {
        match action {
            "ready" => Self::Ready,
            "start" => Self::Start,
            "pause" => Self::Pause,
            "resume" => Self::Resume,
            "finish" => Self::Finish,
            "cancel" | "stop" => Self::Cancel,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Normalized event emitted by an xTool V2 controller over the instruction socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum V2DeviceEvent {
    StateChanged(V2DeviceState),
    Process {
        action: V2ProcessAction,
    },
    LidChanged {
        open: bool,
    },
    CameraLidLimit {
        open: bool,
    },
    Alarm {
        name: String,
        level: String,
        info: Value,
    },
    Raw(Value),
}

/// Stateful translator converting GS / P-series `/work/status`, `/device/status`, and `/work/mode`
/// messages into normalized [`V2DeviceEvent`] items.
///
/// Mirrors PiLight's `gs_translate` (commit `1aed62f`), including P2S `STATUS_CONTROLLER` support,
/// ignoring non-transitional `"Work" / "workReady"` mode pings, and resetting `stop_sent` cleanly
/// after a stopped job ends.
#[derive(Debug, Clone, Default)]
pub struct GsEventTranslator {
    prev_mode: String,
    stop_sent: bool,
}

impl GsEventTranslator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_stop_sent(&mut self) {
        self.stop_sent = true;
    }

    pub fn clear_stop_sent(&mut self) {
        self.stop_sent = false;
    }

    pub fn reset_mode(&mut self, mode: impl Into<String>) {
        self.prev_mode = mode.into();
    }

    pub fn translate(&mut self, raw: &Value) -> Vec<V2DeviceEvent> {
        let url = raw.get("url").and_then(Value::as_str);

        if url == Some("/camera/imu_limit_status") {
            return vec![V2DeviceEvent::CameraLidLimit { open: true }];
        }
        if url == Some("/camera/imu_check_no_limit_trigger") {
            return vec![V2DeviceEvent::CameraLidLimit { open: false }];
        }

        let is_work_status = url == Some("/work/status")
            || (url == Some("/device/status")
                && raw.pointer("/data/module").and_then(Value::as_str)
                    == Some("STATUS_CONTROLLER"));

        if is_work_status {
            let ty = raw
                .pointer("/data/type")
                .and_then(Value::as_str)
                .unwrap_or("");
            let (mode_key, work_mode, action) = match ty {
                "WORK_PREPARED" => (
                    "P_WORK",
                    V2WorkMode::WorkReady,
                    Some(V2ProcessAction::Ready),
                ),
                "WORK_STARTED" if self.prev_mode != "P_PAUSE" => (
                    "P_WORKING",
                    V2WorkMode::WorkPlay,
                    Some(V2ProcessAction::Start),
                ),
                "WORK_STARTED" | "WORK_RESUMED" | "WORK_CONTINUED" => (
                    "P_WORKING",
                    V2WorkMode::WorkPlay,
                    Some(V2ProcessAction::Resume),
                ),
                "WORK_PAUSED" => (
                    "P_PAUSE",
                    V2WorkMode::WorkPause,
                    Some(V2ProcessAction::Pause),
                ),
                "WORK_FINISHED" => {
                    let act = if std::mem::take(&mut self.stop_sent) {
                        V2ProcessAction::Cancel
                    } else {
                        V2ProcessAction::Finish
                    };
                    ("P_WORK_DONE", V2WorkMode::Idle, Some(act))
                }
                "WORK_STOPED" | "WORK_STOPPED" | "WORK_CANCELED" => {
                    self.stop_sent = false;
                    ("P_IDLE", V2WorkMode::Idle, Some(V2ProcessAction::Cancel))
                }
                _ => return Vec::new(),
            };
            if self.prev_mode == mode_key {
                return Vec::new();
            }
            self.prev_mode = mode_key.to_string();
            let mut out = vec![V2DeviceEvent::StateChanged(V2DeviceState {
                mode: work_mode,
                raw_mode: mode_key.to_string(),
                sub_mode: String::new(),
                desc: String::new(),
                lid_open: None,
                framing: false,
                busy: matches!(work_mode, V2WorkMode::WorkPlay | V2WorkMode::WorkPause),
            })];
            if let Some(action) = action {
                out.push(V2DeviceEvent::Process { action });
            }
            return out;
        }

        if url != Some("/work/mode") {
            return Vec::new();
        }
        let Some(m) = raw.pointer("/data/info/mode").and_then(Value::as_str) else {
            return Vec::new();
        };
        // P-series devices repeatedly emit "Work" / "workReady" throughout an active job;
        // their real transitions come through `/work/status` or `/device/status`.
        if m == "Work" {
            return Vec::new();
        }

        let work_mode = match m {
            "P_WORK" => V2WorkMode::WorkReady,
            "P_WORKING" => V2WorkMode::WorkPlay,
            "P_PAUSE" => V2WorkMode::WorkPause,
            "P_WORK_DONE" => V2WorkMode::Idle,
            _ => V2WorkMode::Idle,
        };
        let mut out = vec![V2DeviceEvent::StateChanged(V2DeviceState {
            mode: work_mode,
            raw_mode: m.to_string(),
            sub_mode: raw
                .pointer("/data/info/subMode")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            desc: String::new(),
            lid_open: None,
            framing: false,
            busy: matches!(work_mode, V2WorkMode::WorkPlay | V2WorkMode::WorkPause),
        })];

        let action = match (self.prev_mode.as_str(), m) {
            (p, "P_WORK") if p != "P_WORK" => Some(V2ProcessAction::Ready),
            ("P_PAUSE", "P_WORKING") => Some(V2ProcessAction::Resume),
            (p, "P_WORKING") if p != "P_WORKING" => Some(V2ProcessAction::Start),
            (p, "P_PAUSE") if p != "P_PAUSE" => Some(V2ProcessAction::Pause),
            ("P_WORK" | "P_WORKING" | "P_PAUSE", "P_IDLE") => {
                Some(if std::mem::take(&mut self.stop_sent) {
                    V2ProcessAction::Cancel
                } else {
                    V2ProcessAction::Finish
                })
            }
            (p, "P_WORK_DONE") if p != "P_WORK_DONE" => {
                Some(if std::mem::take(&mut self.stop_sent) {
                    V2ProcessAction::Cancel
                } else {
                    V2ProcessAction::Finish
                })
            }
            _ => None,
        };
        self.prev_mode = m.to_string();
        if let Some(action) = action {
            out.push(V2DeviceEvent::Process { action });
        }
        out
    }
}

/// Parse an X1-dialect instruction-socket event message into normalized [`V2DeviceEvent`] items.
pub fn parse_x1_events(raw: &Value) -> Vec<V2DeviceEvent> {
    let mut out = Vec::new();
    if let Some(m) = raw
        .pointer("/data/~1v1~1platform~1device~1state/mode")
        .and_then(Value::as_str)
    {
        out.push(V2DeviceEvent::StateChanged(V2DeviceState::from_x1_mode(
            m, false,
        )));
    }
    if let Some(open) = raw
        .pointer("/data/~1v1~1project~1peripheral~1lid/state")
        .and_then(Value::as_bool)
    {
        out.push(V2DeviceEvent::LidChanged { open });
    }
    if let Some(arr) = raw.get("data").and_then(Value::as_array) {
        for ev in arr {
            let name = ev.get("name").and_then(Value::as_str).unwrap_or("");
            if name == "/v1/platform/device/process" {
                if let Some(action) = ev.pointer("/content/action").and_then(Value::as_str)
                    && action != "pausing"
                {
                    out.push(V2DeviceEvent::Process {
                        action: V2ProcessAction::from_wire(action),
                    });
                }
            } else if let Some(level) = ev.get("level").and_then(Value::as_str)
                && matches!(level, "ERROR" | "WARN" | "ALARM")
            {
                out.push(V2DeviceEvent::Alarm {
                    name: name.to_string(),
                    level: level.to_string(),
                    info: ev.get("info").cloned().unwrap_or(Value::Null),
                });
            }
        }
    }
    out
}

/// Measurement strategy for `V2Client::measure_distance`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "strategy", rename_all = "snake_case")]
pub enum V2MeasureRequest {
    /// P3 two-pass IR distance measurement with bed lift approach.
    P3BedLift {
        x_mm: f64,
        y_mm: f64,
        bed_width_mm: f64,
    },
    /// F2 Ultra / GS center autofocus (`P_AUTOFOCUS` + `auto_start` + `FOCUS_FINISHED`).
    GsCenterAutofocus { bed_z_mm: f64 },
    /// X1 red-dot coarse + fine surface measurement against `laser_force_measure.json`.
    X1RedDot {
        x_mm: f64,
        y_mm: f64,
        bed_width_mm: f64,
        bed_height_mm: f64,
        bed_focus_v_mm: Option<f64>,
        bed_below_focus_mm: f64,
    },
}

/// Result returned by `V2Client::measure_distance`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct V2MeasureResult {
    /// Computed material height above the bed in millimeters (rounded to 0.1 mm, >= 0.0).
    pub material_height_mm: f64,
    /// Raw optical/IR sensor reading when available, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_distance_mm: Option<f64>,
    /// Focus axis position (lift V on P3, surface V on X1, Z on F2 Ultra), mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_axis_mm: Option<f64>,
    /// Empty-bed focus reference used to compute `material_height_mm`, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bed_focus_reference_mm: Option<f64>,
}

/// Camera target for `V2Client::capture_camera`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "camera", rename_all = "snake_case")]
pub enum V2CameraKind {
    /// X1 lid camera (`"far"`).
    X1Lid { home_first: bool },
    /// X1 head close-up camera (`"near"`).
    X1Head { home_first: bool },
    /// P3 lid camera (`farAdjust` straightened overview JPEG for `thickness_mm`).
    P3Lid { thickness_mm: f64 },
    /// P2 / P2S fixed overview camera (`GET /v1/camera/image`, stream `"0"`).
    P2sOverview,
    /// F1 / F1 Ultra / F2 Ultra / F2 Ultra UV field camera (`POST /v1/camera` + `GET /v1/camera/snap`).
    GsField { ir_light: bool },
}

impl V2CameraKind {
    pub fn x1_lid() -> Self {
        Self::X1Lid { home_first: true }
    }

    pub fn x1_head() -> Self {
        Self::X1Head { home_first: false }
    }

    pub fn gs_field() -> Self {
        Self::GsField { ir_light: false }
    }
}

/// JPEG camera snapshot downloaded over the `file_stream` socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V2CameraSnapshot {
    pub kind: V2CameraKind,
    pub filename: String,
    pub jpeg_bytes: Vec<u8>,
    pub md5_hex: String,
}

/// P2 / P2S overview camera factory calibration grid (`global_calib.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V2P2sGrid {
    pub width: usize,
    pub height: usize,
    pub points: Vec<(f64, f64)>,
    pub dst_width: f64,
    pub dst_height: f64,
}

/// F2 Ultra / GS field camera factory calibration grid (`global_calib.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V2GsCameraGrid {
    pub grid_size: usize,
    pub points: Vec<(f64, f64)>,
}

/// Target job upload profile for `V2Client::upload_and_prepare_job`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum V2UploadTarget {
    /// X1 `PROCESSING.zip` gantry job.
    X1Zip {
        task_id: String,
        is_engraving: bool,
        workhead: String,
        lens_type: u32,
    },
    /// P3 packed G-code job (`tmp.bgcode`, `mode: LIFTING_PLATFORM_PROCESS` + estimated time).
    P3Bgcode {
        task_id: String,
        estimated_secs: u64,
    },
    /// P2 / P2S packed G-code job (`tmp.bgcode`, plain upload config without `LIFTING_PLATFORM_PROCESS`).
    P2sBgcode {
        task_id: String,
        check_lid_closed: bool,
    },
    /// F1 / F1 Ultra / F2 Ultra / F2 Ultra UV galvo job (`tmp.xf` tar archive).
    GsXf { task_id: String },
}

/// Target frame-trace upload profile for `V2Client::upload_and_frame`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum V2FrameTarget {
    /// X1 red-dot frame (`border.zip`, button-started).
    X1Zip { workhead: String },
    /// P3 laser-off frame (`tmpFrame.gcode`, `LIFTING_PLATFORM_PROCESS`, button-started).
    P3Gcode,
    /// F1 / F2 Ultra galvo frame (`tmpFrame.gcode`, `autoStart: 1`, `loopPrint: "1"` until `stop()`).
    GsGcode,
}

/// Tuning knobs for `V2Client::stop_with_options`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V2StopOptions {
    pub max_attempts: u32,
    pub confirm_timeout: Duration,
    pub retry_delay: Duration,
}

impl Default for V2StopOptions {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            confirm_timeout: Duration::from_secs(6),
            retry_delay: Duration::from_millis(250),
        }
    }
}

/// Confirmation summary returned by `V2Client::stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2StopReport {
    pub attempts: u32,
    pub confirmed_idle: bool,
    pub saw_stop_event: bool,
    pub final_state: V2DeviceState,
}

/// Compute material height (mm) from an X1 surface level (`V + red_dot_distance`).
pub fn material_height(bed_focus_v: f64, surface: f64, bed_below_focus: f64) -> f64 {
    (bed_focus_v - bed_below_focus) - surface
}

/// Extract `CO2.b + CO2.delta` from an X1 `laser_force_measure.json` document.
pub fn bed_focus_from_calibration(v: &Value) -> Option<f64> {
    let b = v.pointer("/CO2/b")?.as_f64()?;
    let delta = v
        .pointer("/CO2/delta")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    Some(b + delta)
}

/// P3 focus lift position `V` from current lift `v_now` and IR distance reading (mm).
pub fn p3_focus_lift(v_now: f64, distance_mm: f64) -> f64 {
    v_now + distance_mm - P3_FOCUS_DISTANCE
}

/// P3 material height (mm) corresponding to a focused lift position `v` (clamped at 0.0).
pub fn p3_height_for_lift(v: f64) -> f64 {
    (P3_BED_FOCUS_V - v).max(0.0)
}

/// Parse a P2 / P2S `global_calib.json` document into a [`V2P2sGrid`].
pub fn parse_p2s_grid(cal: &Value) -> Result<V2P2sGrid, V2Error> {
    let num = |k: &str| cal.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let width = num("grid_num_w") as usize;
    let height = num("grid_num_h") as usize;
    let raw = cal
        .get("data0")
        .and_then(Value::as_str)
        .ok_or_else(|| V2Error::Protocol("camera calibration missing data0 grid".into()))?;
    let points = parse_bracket_points(raw);
    let expected = width.saturating_mul(height);
    if width < 2 || height < 2 || points.len() != expected {
        return Err(V2Error::Protocol(format!(
            "camera calibration has {} points for a {width}x{height} grid",
            points.len()
        )));
    }
    Ok(V2P2sGrid {
        width,
        height,
        points,
        dst_width: num("image_dst_w"),
        dst_height: num("image_dst_h"),
    })
}

/// Parse an F2 Ultra / GS `global_calib.json` document into a [`V2GsCameraGrid`].
pub fn parse_gs_camera_grid(cal: &Value) -> Result<V2GsCameraGrid, V2Error> {
    let grid_size = cal.get("grid_num_w").and_then(Value::as_u64).unwrap_or(0) as usize;
    let raw = cal
        .get("data0")
        .and_then(Value::as_str)
        .ok_or_else(|| V2Error::Protocol("camera calibration missing data0 grid".into()))?;
    let points = parse_bracket_points(raw);
    let expected = grid_size.saturating_mul(grid_size);
    if grid_size < 2 || points.len() != expected {
        return Err(V2Error::Protocol(format!(
            "camera calibration has {} points for a {grid_size}x{grid_size} grid",
            points.len()
        )));
    }
    Ok(V2GsCameraGrid { grid_size, points })
}

fn parse_bracket_points(raw: &str) -> Vec<(f64, f64)> {
    raw.split(']')
        .filter_map(|part| {
            let trimmed = part.trim().trim_start_matches('[');
            let (a, b) = trimmed.split_once(',')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        })
        .collect()
}

/// Generate an xTool-style task identifier: `<uuid-v4>_LASER_PLANE_CO2_<watts>W_VECTOR_CUTTING`.
pub fn generate_task_id(watts: f64) -> String {
    format!(
        "{}_LASER_PLANE_CO2_{}W_VECTOR_CUTTING",
        Uuid::new_v4(),
        watts.round() as i64
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn missing_or_unknown_modes_are_never_idle() {
        for raw in ["", "UnsupportedMode"] {
            for state in [
                V2DeviceState::from_gs_cur_mode(raw, "", ""),
                V2DeviceState::from_x1_mode(raw, false),
            ] {
                assert_eq!(state.mode, V2WorkMode::Unknown);
                assert!(!state.is_idle());
            }
        }
    }

    #[test]
    fn parse_p2s_grid_reads_valid_and_rejects_short() {
        let cal = json!({
            "version": 1,
            "calib_mech": "P2",
            "image_src_w": 4656,
            "image_src_h": 3496,
            "image_dst_w": 2440,
            "image_dst_h": 1220,
            "grid_num_w": 3,
            "grid_num_h": 2,
            "data0": "[426.77,1255.62][462.50,1244.71][498.00,1234.00][430.1,1290.5][466.2,1280.0][501.9,1269.3]"
        });
        let g = parse_p2s_grid(&cal).expect("valid grid");
        assert_eq!((g.width, g.height, g.points.len()), (3, 2, 6));
        assert_eq!(g.points[2], (498.0, 1234.0));
        assert_eq!((g.dst_width, g.dst_height), (2440.0, 1220.0));

        let bad = json!({"grid_num_w": 3, "grid_num_h": 3, "data0": "[1,2][3,4]"});
        assert!(parse_p2s_grid(&bad).is_err());
    }

    #[test]
    fn parse_gs_camera_grid_reads_valid_and_rejects_wrong_length() {
        let cal = json!({
            "grid_num_w": 2,
            "data0": "[10.5,20.5][30.5,20.5][10.5,40.5][30.5,40.5]"
        });
        let g = parse_gs_camera_grid(&cal).expect("valid GS grid");
        assert_eq!(g.grid_size, 2);
        assert_eq!(g.points.len(), 4);
        assert_eq!(g.points[3], (30.5, 40.5));

        let bad = json!({"grid_num_w": 3, "data0": "[1,2][3,4][5,6][7,8]"});
        assert!(parse_gs_camera_grid(&bad).is_err());
    }

    #[test]
    fn x1_calibration_and_material_height_match_capture() {
        let cal = json!({"CO2": {"a": 1.2149308919906616, "b": 152.2, "c": 1.3534423112869263, "delta": -1.0432592630386353}});
        let v = bed_focus_from_calibration(&cal).expect("bed focus");
        assert!((v - 151.157).abs() < 0.001);

        let ply = material_height(151.157, 147.31, X1_BED_BELOW_FOCUS);
        assert!((ply - 5.925).abs() < 0.02);
        let bed = material_height(151.157, 153.75, X1_BED_BELOW_FOCUS);
        assert!(bed < 0.0 && bed > -1.0);
    }

    #[test]
    fn gs_translator_handles_p3_multi_trace_and_p2s_lifecycle_and_stop_reset() {
        let mut tr = GsEventTranslator::new();
        let mut actions = Vec::new();
        for t in [
            "WORK_PREPARED",
            "WORK_STARTED",
            "WORK_PREPARED",
            "WORK_STARTED",
            "WORK_PREPARED",
            "WORK_STOPED",
        ] {
            let v = json!({"url": "/work/status", "data": {"type": t}});
            for ev in tr.translate(&v) {
                if let V2DeviceEvent::Process { action } = ev {
                    actions.push(action);
                }
            }
        }
        assert_eq!(
            actions,
            [
                V2ProcessAction::Ready,
                V2ProcessAction::Start,
                V2ProcessAction::Ready,
                V2ProcessAction::Start,
                V2ProcessAction::Ready,
                V2ProcessAction::Cancel,
            ]
        );

        let mut p2s = GsEventTranslator::new();
        let status = |t: &str| {
            json!({
                "url": "/device/status",
                "method": "NOTIFY",
                "data": {"module": "STATUS_CONTROLLER", "type": t}
            })
        };
        let mode = |m: &str, sub: &str| {
            json!({
                "url": "/work/mode",
                "method": "REPORT",
                "data": {"info": {"mode": m, "subMode": sub}}
            })
        };
        let mut p2s_actions = Vec::new();
        let mut p2s_modes = Vec::new();
        for msg in [
            status("WORK_PREPARED"),
            mode("Work", "workReady"),
            status("WORK_STARTED"),
            mode("Work", "workReady"),
            status("WORK_PAUSED"),
            mode("Work", "workReady"),
            status("WORK_STARTED"),
            mode("Work", "workReady"),
            status("WORK_FINISHED"),
            mode("P_WORK_DONE", ""),
        ] {
            for ev in p2s.translate(&msg) {
                match ev {
                    V2DeviceEvent::Process { action } => p2s_actions.push(action),
                    V2DeviceEvent::StateChanged(s) => p2s_modes.push(s.mode),
                    _ => {}
                }
            }
        }
        assert_eq!(
            p2s_actions,
            [
                V2ProcessAction::Ready,
                V2ProcessAction::Start,
                V2ProcessAction::Pause,
                V2ProcessAction::Resume,
                V2ProcessAction::Finish,
            ]
        );
        assert_eq!(
            p2s_modes,
            [
                V2WorkMode::WorkReady,
                V2WorkMode::WorkPlay,
                V2WorkMode::WorkPause,
                V2WorkMode::WorkPlay,
                V2WorkMode::Idle,
                V2WorkMode::Idle,
            ]
        );

        // Stop flag must not bleed into the next job.
        let mut s_tr = GsEventTranslator::new();
        let step = |tr: &mut GsEventTranslator, t: &str| {
            let v = json!({"url": "/work/status", "data": {"type": t}});
            tr.translate(&v).into_iter().find_map(|ev| match ev {
                V2DeviceEvent::Process { action } => Some(action),
                _ => None,
            })
        };
        assert_eq!(
            step(&mut s_tr, "WORK_PREPARED"),
            Some(V2ProcessAction::Ready)
        );
        assert_eq!(
            step(&mut s_tr, "WORK_STARTED"),
            Some(V2ProcessAction::Start)
        );
        s_tr.mark_stop_sent();
        assert_eq!(
            step(&mut s_tr, "WORK_STOPED"),
            Some(V2ProcessAction::Cancel)
        );
        assert_eq!(
            step(&mut s_tr, "WORK_PREPARED"),
            Some(V2ProcessAction::Ready)
        );
        assert_eq!(
            step(&mut s_tr, "WORK_STARTED"),
            Some(V2ProcessAction::Start)
        );
        assert_eq!(
            step(&mut s_tr, "WORK_FINISHED"),
            Some(V2ProcessAction::Finish)
        );
    }

    #[test]
    fn task_id_has_uuid_v4_prefix() {
        let id = generate_task_id(55.0);
        assert!(id.ends_with("_LASER_PLANE_CO2_55W_VECTOR_CUTTING"), "{id}");
        let uuid_part = &id[..36];
        assert!(Uuid::parse_str(uuid_part).is_ok());
    }
}
