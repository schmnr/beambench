//! Machine profile definitions for laser engravers.

use std::collections::BTreeMap;
use std::fmt;

use crate::custom_gcode::CustomGcodeDialect;
use crate::galvo::GalvoProfileSettings;
use crate::quality_test::QualityTestSettings;
use crate::workspace::WorkspaceOrigin;
use beambench_common::geometry::Bounds;
use beambench_common::id::Id;
use beambench_common::markers::MachineProfileMarker;
use beambench_common::{CameraAlignment, CameraCalibration, ControllerSelection};
use serde::{Deserialize, Serialize};

/// Typed ID for machine profiles.
pub type MachineProfileId = Id<MachineProfileMarker>;

/// The setup commands sent to an xTool S1 at the start of each USB job. What
/// each one does is not published. Reference and licence:
/// `THIRD_PARTY_NOTICES.md`.
pub const XTOOL_S1_START_HEADER: &str = "$L\nM109 S1\nM96 S0\nM110 X1Y1Z1\nM7 S1";

/// Nano Duo console macros in the order specified for flat engraving.
pub const LONGER_NANO_DUO_BLUE_HEADER: &str = "$nano/work/mode=1\nT0M6";
pub const LONGER_NANO_DUO_INFRARED_HEADER: &str = "$nano/work/mode=1\nT1M6";

/// The top speed of a laser with a BSL galvo board, such as the Gweike G3:
/// 15000 mm/s, the Gweike G3 Ultra's rating. Jobs are planned no faster than this.
pub const BSL_MAX_SPEED_MM_MIN: f64 = 900_000.0;

/// The top speed BSL profiles were first created with, a gantry figure
/// that held galvo jobs to 200 mm/s.
pub const OLD_BSL_MAX_SPEED_MM_MIN: f64 = 12_000.0;

fn default_air_assist_on_gcode() -> String {
    "M7".to_string()
}

fn default_air_assist_off_gcode() -> String {
    "M9".to_string()
}

/// How GRBL G-code should be streamed to the controller.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferMode {
    /// Use GRBL's RX buffer window and keep the controller fed.
    #[default]
    Buffered,
    /// Send one line per acknowledgement. Much slower, intended for diagnostics.
    Synchronous,
}

/// DTR signal behavior when opening a serial port.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SerialDtrMode {
    /// Follow the active controller driver's default DTR policy.
    #[default]
    Auto,
    /// Explicitly assert DTR on open.
    Assert,
    /// Keep DTR de-asserted and skip DTR reset pulses on open.
    Off,
}

/// How manual GRBL jog commands are emitted.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrblJogMode {
    /// Use GRBL 1.1+ `$J=` realtime jogging, falling back to finite
    /// `G91 G0` / `G90` moves for older (< 1.1f) firmware versions.
    #[default]
    Auto,
    /// Always emit GRBL 1.1+ `$J=` realtime jog commands.
    RealtimeJ,
    /// Always emit finite `G91 G0` / `G90` moves and disable continuous jogging.
    G91Fallback,
}

/// Controller channel used for lift-table motion on Ruida machines.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuidaTableAxis {
    /// Do not expose lift-table controls until the operator selects the
    /// channel used by their machine.
    #[default]
    Disabled,
    /// The lift table is connected to the controller's Z channel.
    Z,
    /// The lift table is connected to the controller's U channel.
    U,
}

/// Controller axis channel used for rotary attachments on Ruida DSP machines.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuidaRotaryAxis {
    /// Standard Ruida rotary setup wired into the Y-axis motor port.
    #[default]
    Y,
    /// Dedicated 4th-axis rotary port on controllers such as RDC6445G/S.
    U,
}

/// Documented Ruida wire-protocol swizzle magic keys (most common first).
///
/// Corroborated against the MIT-licensed PiLight Ruida key table (commit `1aed62f`,
/// `crates/core/src/ruida.rs` and `src/lib/pidev/drivers.ts`).
pub const RUIDA_KNOWN_MAGIC_KEYS: &[u8] = &[
    0x88, 0x11, 0x10, 0x13, 0x16, 0x1A, 0x33, 0x34, 0x38, 0x60, 0x75, 0x76, 0x77, 0x83, 0x99, 0xA1,
];

/// Returns true when `key` is a documented Ruida wire-protocol swizzle key.
pub fn is_valid_ruida_magic_key(key: u8) -> bool {
    RUIDA_KNOWN_MAGIC_KEYS.contains(&key)
}

fn default_ruida_rotary_steps_per_rotation() -> u32 {
    10_000
}

/// Laser power command family used on standard Marlin profiles.
///
/// Defaults to `Standard` (`M3`/`M5`). Legacy Marlin boards wired to the
/// part-cooling fan pin can opt into `FanPwm` (`M106`/`M107`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarlinLaserCommandMode {
    #[default]
    Standard,
    FanPwm,
}

/// Mechanical style of a rotary attachment.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotaryType {
    /// The workpiece rests on driven rollers. Output scaling is based on the
    /// driven roller diameter; object diameter only defines the usable wrap.
    #[default]
    Roller,
    /// The workpiece is held by a chuck. Output scaling is based on the
    /// workpiece diameter.
    Chuck,
}

/// Controller axis used for rotary motion on a G-code machine.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotaryAxis {
    X,
    #[default]
    Y,
    /// Dedicated rotary interfaces, including the Genmitsu Kiosk, commonly
    /// expose the attachment as the controller's Z axis.
    Z,
    /// Dedicated 4th rotary axis supported by grblHAL, FluidNC, Marlin,
    /// and Smoothieware controllers.
    A,
}

/// How Z-axis offsets and per-pass focus steps are interpreted during jobs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZAxisMode {
    /// Wrap each Z offset move in a temporary relative block (`G91` / `G1 Z...` / `G90`),
    /// relative to the machine's current focus height. Safest default.
    #[default]
    RelativeTemporary,
    /// Emit absolute work-coordinate Z moves (`G1 Z<base + offset> F<feed>`).
    AbsoluteWorkCoord,
}

impl ZAxisMode {
    pub const fn to_focus_test_z_mode(self) -> crate::quality_test::FocusTestZMode {
        match self {
            Self::RelativeTemporary => crate::quality_test::FocusTestZMode::RelativeTemporary,
            Self::AbsoluteWorkCoord => crate::quality_test::FocusTestZMode::AbsoluteWorkCoord,
        }
    }
}

/// Optical source kind for a multi-source G-code laser machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GcodeSourceKind {
    Diode,
    Infrared,
}

/// One selectable laser source on a multi-source G-code machine profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcodeLaserSource {
    pub id: String,
    pub name: String,
    pub wavelength_nm: u32,
    pub kind: GcodeSourceKind,
    pub select_gcode: String,
    #[serde(default)]
    pub visible_for_framing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_scale_max: Option<u32>,
}

/// Entry in the scanning-offset calibration table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanningOffsetEntry {
    pub speed_mm_min: f64,
    pub offset_mm: f64,
}

fn default_use_g0_for_overscan() -> bool {
    true
}

fn default_z_move_feed_mm_min() -> f64 {
    300.0
}

fn default_fire_power_percent() -> f64 {
    1.0
}

/// Matches the slack the planner gives absolute-position jobs.
const ROTARY_WRAP_TOLERANCE_MM: f64 = 0.5;

enum WrappedDimension {
    Width,
    Height,
}

fn default_rotary_mm_per_rotation() -> f64 {
    50.0
}

fn default_rotary_roller_diameter_mm() -> f64 {
    16.0
}

fn default_rotary_object_diameter_mm() -> f64 {
    75.0
}

/// Local connection details remembered for a machine profile.
///
/// USB bus addresses are intentionally excluded because they are not stable
/// device identities across reconnects or hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MachineConnectionPreference {
    Serial {
        port_name: String,
        baud_rate: u32,
        controller_selection: ControllerSelection,
    },
    Network {
        host: String,
        port: u16,
        controller_selection: ControllerSelection,
    },
}

/// Stored pairing credentials for an xTool V2 controller.
///
/// Local-only authorization state: must be stripped when exporting or sharing
/// a profile and must never be included in diagnostics or logs.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XToolV2StoredCredentials {
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_sn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
}

impl fmt::Debug for XToolV2StoredCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("XToolV2StoredCredentials")
            .field("client_id", &self.client_id)
            .field("token", &"[redacted]")
            .field("device_sn", &self.device_sn)
            .field("device_model", &self.device_model)
            .finish()
    }
}

/// Saved calibration and alignment for one camera on a machine profile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedCameraConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<CameraCalibration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<CameraAlignment>,
}

/// Direction of row progression for horizontal, single-angle engraving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExhaustDirection {
    Front,
    Rear,
    Left,
    Right,
}

/// A machine profile describing a laser engraver's capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineProfile {
    pub id: MachineProfileId,
    pub name: String,
    #[serde(default)]
    pub preset_id: Option<String>,
    #[serde(default)]
    pub preset_version: Option<u32>,
    /// Explicit opt-in to using controller travel instead of the saved workspace.
    #[serde(default)]
    pub grbl_use_controller_bed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exhaust_direction: Option<ExhaustDirection>,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub max_speed_mm_min: f64,
    /// Display preference only. Stored motion settings always use mm/min.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_time_unit: Option<crate::settings::SpeedTimeUnit>,
    /// Effective XY acceleration used for duration estimates, in mm/s².
    /// Zero means unknown. GRBL profiles are synchronized from $120/$121.
    #[serde(default)]
    pub acceleration_mm_s2: f64,
    /// Paired GRBL $120/$121 readings for duration estimates only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grbl_acceleration_xy: Option<[f64; 2]>,
    /// GRBL $11, read for preview timing only. Never written to the controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub junction_deviation_mm: Option<f64>,
    pub max_power_percent: f64,
    pub s_value_max: u32,
    pub homing_enabled: bool,
    /// Run GRBL homing once after an explicit connection. Never writes firmware settings.
    #[serde(default)]
    pub home_on_connect: bool,
    pub default_baud_rate: u32,
    pub firmware_type: String,
    pub notes: String,
    /// Last successful serial or network endpoint for this profile.
    #[serde(default)]
    pub connection_preference: Option<MachineConnectionPreference>,
    #[serde(default)]
    pub selected_camera_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_camera_name: Option<String>,
    /// Optional HTTP/HTTPS JPEG, PNG, or MJPEG network camera URL for this profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_camera_url: Option<String>,
    #[serde(default)]
    pub camera_calibration: Option<CameraCalibration>,
    #[serde(default)]
    pub camera_alignment: Option<CameraAlignment>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub camera_configs: BTreeMap<String, SavedCameraConfig>,
    #[serde(default)]
    pub origin: WorkspaceOrigin,
    #[serde(default)]
    pub laser_offset_x: f64,
    #[serde(default)]
    pub laser_offset_y: f64,
    #[serde(default)]
    pub enable_laser_offset: bool,
    #[serde(default)]
    pub swap_xy: bool,
    /// When enabled, show a preflight checklist before running jobs.
    #[serde(default)]
    pub job_checklist: bool,
    /// When enabled, frame operation repeats continuously.
    #[serde(default)]
    pub frame_continuously: bool,
    /// When enabled, framing runs with low laser power instead of motion-only.
    #[serde(default)]
    pub laser_on_when_framing: bool,
    /// Pulse width for tab generation in milliseconds.
    #[serde(default)]
    pub tab_pulse_width_ms: f64,
    /// Flag indicating this is a CNC machine (non-laser).
    #[serde(default)]
    pub cnc_machine: bool,
    /// Use constant power (M3) instead of dynamic power (M4).
    #[serde(default)]
    pub use_constant_power: bool,
    /// Repeat S value on every G1 line (for GRBL clones).
    #[serde(default)]
    pub emit_s_every_g1: bool,
    #[serde(default)]
    pub grbl_raster_clustering: bool,
    /// Use rapid G0 moves for overscan approach moves.
    #[serde(default = "default_use_g0_for_overscan")]
    pub use_g0_for_overscan: bool,
    /// G-code emitted when an air-enabled cut entry starts on GRBL output.
    #[serde(default = "default_air_assist_on_gcode")]
    pub air_assist_on_gcode: String,
    /// G-code emitted when air-enabled output ends on GRBL output.
    #[serde(default = "default_air_assist_off_gcode")]
    pub air_assist_off_gcode: String,
    /// Optional delay after every air-on emission, in milliseconds.
    #[serde(default)]
    pub air_assist_on_delay_ms: u32,
    /// G-code job header injected before planned job commands.
    #[serde(default)]
    pub job_header_gcode: String,
    /// G-code job footer injected after planned job commands.
    #[serde(default)]
    pub job_footer_gcode: String,
    /// Streaming mode for GRBL sessions.
    #[serde(default)]
    pub transfer_mode: TransferMode,
    /// DTR signal override when opening a serial connection.
    #[serde(default)]
    pub serial_dtr_mode: SerialDtrMode,
    /// GRBL manual jogging command mode (`$J=` vs finite `G91 G0`/`G90` fallback).
    #[serde(default)]
    pub grbl_jog_mode: GrblJogMode,
    /// Preferred default origin for new projects made with this profile.
    #[serde(default)]
    pub preferred_default_origin: Option<WorkspaceOrigin>,
    /// Speed-keyed scanning-offset calibration table.
    #[serde(default)]
    pub scanning_offsets: Vec<ScanningOffsetEntry>,
    /// Whether scanning-offset compensation is active.
    #[serde(default)]
    pub enable_scanning_offset: bool,
    /// Beam diameter in mm for dot-width correction.
    #[serde(default)]
    pub dot_width_mm: f64,
    /// Whether dot-width correction is active.
    #[serde(default)]
    pub enable_dot_width: bool,
    /// Whether the machine supports Z-axis motions (gates Focus Test live actions).
    #[serde(default)]
    pub supports_z_moves: bool,
    /// Controlled Z move feed rate for GRBL Z offsets and Focus Test Z sweeps.
    #[serde(default = "default_z_move_feed_mm_min")]
    pub z_move_feed_mm_min: f64,
    /// How Z-axis offsets and per-pass focus steps are interpreted during jobs.
    #[serde(default)]
    pub z_mode: ZAxisMode,
    /// Invert Z movement direction for rising-bed vs. lowering-head machines.
    #[serde(default)]
    pub z_reverse_direction: bool,
    /// Stay at the current Z height across consecutive cut entries instead of
    /// retracting to starting Z between entries.
    #[serde(default)]
    pub optimize_z_moves: bool,
    /// Ruida controller channel used for bounded manual lift-table jogging.
    /// This does not enable automated Z moves in jobs or Focus Test actions.
    #[serde(default)]
    pub ruida_table_axis: RuidaTableAxis,
    /// Optional Ruida wire-protocol swizzle magic key (`None` = standard `0x88`).
    /// Must be one of [`RUIDA_KNOWN_MAGIC_KEYS`]. Never auto-probed over USB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruida_magic_key: Option<u8>,
    /// The laser has two tubes on one Ruida controller, so each cut entry can
    /// choose the first, the second or both.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ruida_two_tubes: bool,
    #[serde(default)]
    pub ruida_head2_offset_x_mm: f64,
    #[serde(default)]
    pub ruida_head2_offset_y_mm: f64,
    /// Controller channel used for a Ruida DSP rotary attachment (`y` or `u`).
    #[serde(default)]
    pub ruida_rotary_axis: RuidaRotaryAxis,
    /// Stepper pulses per full 360° rotation for a Ruida rotary attachment.
    #[serde(default = "default_ruida_rotary_steps_per_rotation")]
    pub ruida_rotary_steps_per_rotation: u32,
    /// Explicit laser command mode for standard Marlin boards (`M3`/`M5` vs
    /// legacy `M106`/`M107` fan-PWM output). Ignored by non-Marlin adapters.
    #[serde(default)]
    pub marlin_laser_command_mode: MarlinLaserCommandMode,
    /// Whether the operator has explicitly enabled the manual fire button.
    #[serde(default)]
    pub enable_laser_fire_button: bool,
    /// Manual fire button power in percent (0-100). 1.0 means 1%.
    #[serde(default = "default_fire_power_percent")]
    pub default_fire_power_percent: f64,
    /// Persisted dialog state for Material/Focus/Interval quality-test tools.
    #[serde(default)]
    pub quality_test_settings: QualityTestSettings,
    /// Whether G-code output is currently mapped to a rotary attachment.
    #[serde(default)]
    pub rotary_enabled: bool,
    /// Roller or chuck mechanics.
    #[serde(default)]
    pub rotary_type: RotaryType,
    /// Controller axis receiving the rotary motion.
    #[serde(default)]
    pub rotary_axis: RotaryAxis,
    /// Commanded controller millimetres that rotate the attachment once.
    #[serde(default = "default_rotary_mm_per_rotation")]
    pub rotary_mm_per_rotation: f64,
    /// Diameter of the driven roller. Used only for roller scaling.
    #[serde(default = "default_rotary_roller_diameter_mm")]
    pub rotary_roller_diameter_mm: f64,
    /// Diameter of the workpiece. Used for chuck scaling and wrap dimensions.
    #[serde(default = "default_rotary_object_diameter_mm")]
    pub rotary_object_diameter_mm: f64,
    /// Invert rotary motion without mirroring the artwork itself.
    #[serde(default)]
    pub rotary_reverse_direction: bool,
    /// Motor steps per full rotation of a galvo rotary attachment (chuck or
    /// driven roller). Unset on gantry profiles so existing profiles stay
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo_rotary_steps_per_rotation: Option<f64>,
    /// Strip width in millimetres for split-by-width galvo rotary marking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo_rotary_strip_width_mm: Option<f64>,
    /// When true, the rotary object lies front-to-back in the galvo field so
    /// strips are cut across X rather than Y.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo_rotary_front_to_back: Option<bool>,
    /// Symmetric overlap in millimetres between adjacent galvo rotary strips
    /// (`0.0..=2.0`, default `0.0`).
    #[serde(default)]
    pub galvo_rotary_overlap_mm: f64,
    /// When true, discrete vector shapes whose span along the rotary axis is
    /// at most `galvo_rotary_max_shape_size_mm` are kept intact in one strip.
    #[serde(default)]
    pub galvo_rotary_run_whole_shapes: bool,
    /// Maximum shape span along the rotary axis (mm) kept whole when
    /// `galvo_rotary_run_whole_shapes` is enabled (`0.0` defaults to strip width).
    #[serde(default)]
    pub galvo_rotary_max_shape_size_mm: f64,
    /// Settings for a galvo marking machine. Unset for every gantry machine,
    /// and not written when unset, so existing profiles are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo: Option<GalvoProfileSettings>,
    /// Selected xTool V2 machine family key (e.g. `"f2_ultra"`, `"p3"`, `"x1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xtool_v2_model: Option<String>,
    /// Local-only xTool V2 button-pairing credentials. Never exported in `.bbprofile`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xtool_v2_credentials: Option<XToolV2StoredCredentials>,
    /// Last measured xTool V2 focus V/Z reference in millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xtool_v2_focus_v_mm: Option<f64>,
    /// Selectable laser sources on a multi-source G-code machine (empty on single-source machines).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gcode_sources: Vec<GcodeLaserSource>,
    /// Optional custom G-code template dialect (Safe Template Mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_gcode_dialect: Option<CustomGcodeDialect>,
}

impl Default for MachineProfile {
    fn default() -> Self {
        Self {
            id: MachineProfileId::new(),
            name: "Default Machine".to_string(),
            preset_id: None,
            preset_version: None,
            grbl_use_controller_bed: false,
            exhaust_direction: None,
            bed_width_mm: 200.0,
            bed_height_mm: 200.0,
            max_speed_mm_min: 3000.0,
            speed_time_unit: None,
            acceleration_mm_s2: 0.0,
            grbl_acceleration_xy: None,
            junction_deviation_mm: None,
            max_power_percent: 100.0,
            s_value_max: 1000,
            homing_enabled: false,
            home_on_connect: false,
            default_baud_rate: 115200,
            firmware_type: "grbl".to_string(),
            notes: String::new(),
            connection_preference: None,
            selected_camera_id: None,
            selected_camera_name: None,
            network_camera_url: None,
            camera_calibration: None,
            camera_alignment: None,
            camera_configs: BTreeMap::new(),
            origin: WorkspaceOrigin::default(),
            laser_offset_x: 0.0,
            laser_offset_y: 0.0,
            enable_laser_offset: false,
            swap_xy: false,
            job_checklist: false,
            frame_continuously: false,
            laser_on_when_framing: false,
            tab_pulse_width_ms: 0.0,
            cnc_machine: false,
            use_constant_power: false,
            emit_s_every_g1: false,
            grbl_raster_clustering: false,
            use_g0_for_overscan: true,
            air_assist_on_gcode: default_air_assist_on_gcode(),
            air_assist_off_gcode: default_air_assist_off_gcode(),
            air_assist_on_delay_ms: 0,
            job_header_gcode: String::new(),
            job_footer_gcode: String::new(),
            transfer_mode: TransferMode::Buffered,
            serial_dtr_mode: SerialDtrMode::Auto,
            grbl_jog_mode: GrblJogMode::Auto,
            preferred_default_origin: None,
            scanning_offsets: Vec::new(),
            enable_scanning_offset: false,
            dot_width_mm: 0.0,
            enable_dot_width: false,
            supports_z_moves: false,
            z_move_feed_mm_min: default_z_move_feed_mm_min(),
            z_mode: ZAxisMode::RelativeTemporary,
            z_reverse_direction: false,
            optimize_z_moves: false,
            ruida_table_axis: RuidaTableAxis::Disabled,
            ruida_magic_key: None,
            ruida_two_tubes: false,
            ruida_head2_offset_x_mm: 0.,
            ruida_head2_offset_y_mm: 0.,
            ruida_rotary_axis: RuidaRotaryAxis::Y,
            ruida_rotary_steps_per_rotation: default_ruida_rotary_steps_per_rotation(),
            marlin_laser_command_mode: MarlinLaserCommandMode::Standard,
            enable_laser_fire_button: false,
            default_fire_power_percent: default_fire_power_percent(),
            quality_test_settings: QualityTestSettings::default(),
            rotary_enabled: false,
            rotary_type: RotaryType::Roller,
            rotary_axis: RotaryAxis::Y,
            rotary_mm_per_rotation: default_rotary_mm_per_rotation(),
            rotary_roller_diameter_mm: default_rotary_roller_diameter_mm(),
            rotary_object_diameter_mm: default_rotary_object_diameter_mm(),
            rotary_reverse_direction: false,
            galvo_rotary_steps_per_rotation: None,
            galvo_rotary_strip_width_mm: None,
            galvo_rotary_front_to_back: None,
            galvo_rotary_overlap_mm: 0.0,
            galvo_rotary_run_whole_shapes: false,
            galvo_rotary_max_shape_size_mm: 0.0,
            galvo: None,
            xtool_v2_model: None,
            xtool_v2_credentials: None,
            xtool_v2_focus_v_mm: None,
            gcode_sources: Vec::new(),
            custom_gcode_dialect: None,
        }
    }
}

/// Lightweight snapshot of a profile for embedding in plans/reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineProfileSnapshot {
    pub profile_id: MachineProfileId,
    pub profile_name: String,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub max_speed_mm_min: f64,
}

impl MachineProfile {
    /// Update only the original, unmodified source selection on saved or imported profiles.
    pub fn upgrade_nano_duo_header(&mut self) {
        if self.preset_version != Some(1)
            || self.firmware_type != "grbl"
            || !self.job_footer_gcode.is_empty()
            || !self.gcode_sources.is_empty()
            || self.custom_gcode_dialect.is_some()
        {
            return;
        }
        let (old_selection, header) = match self.preset_id.as_deref() {
            Some("longer_nano_duo_450nm") => ("$nano/laser/type=blue", LONGER_NANO_DUO_BLUE_HEADER),
            Some("longer_nano_duo_1064nm") => {
                ("$nano/laser/type=red", LONGER_NANO_DUO_INFRARED_HEADER)
            }
            _ => return,
        };
        if self
            .job_header_gcode
            .lines()
            .eq(["$nano/work/mode=1", old_selection])
        {
            self.job_header_gcode = header.into();
            self.preset_version = Some(2);
        }
    }

    /// True when this profile defines multiple selectable G-code laser sources.
    pub fn is_multi_source_gcode(&self) -> bool {
        self.gcode_sources.len() > 1
    }

    /// Look up one configured G-code laser source by ID.
    pub fn find_gcode_source(&self, id: &str) -> Option<&GcodeLaserSource> {
        self.gcode_sources.iter().find(|source| source.id == id)
    }

    /// Visible laser source used for framing on multi-source G-code profiles.
    pub fn visible_framing_gcode_source(&self) -> Option<&GcodeLaserSource> {
        self.gcode_sources
            .iter()
            .find(|source| source.visible_for_framing)
    }

    /// Default G-code laser source for entries that omit `gcode_source_id`.
    /// Prefers a visible framing source so layers never silently default to an
    /// invisible infrared beam.
    pub fn default_gcode_source(&self) -> Option<&GcodeLaserSource> {
        self.visible_framing_gcode_source()
            .or_else(|| self.gcode_sources.first())
    }

    /// The X1 positions its lift by absolute material thickness. Its motor
    /// settings and completion signal differ from a generic relative Z jog.
    pub fn relative_lift_blocked(&self) -> bool {
        self.preset_id.as_deref() == Some(crate::galvo::TWO_SOURCE_BSL_PRESET)
            || self.galvo.as_ref().is_some_and(|g| {
                g.relative_lift_blocked
                // Older two-source factory imports can lack a preset id.
                || (self.firmware_type.eq_ignore_ascii_case("bsl") && g.other_bsl_machine
                    && g.g3_import.is_some() && g.sources.len() > 1)
            })
    }

    /// Signed lift pulses that lower the focus by one millimetre, on a
    /// machine whose calibrated focus lift can move during a job. `None`
    /// means the machine cannot step its focus.
    pub fn focus_step_pulses_per_mm(&self) -> Option<f64> {
        if self.relative_lift_blocked() {
            return None;
        }
        let galvo = self.galvo.as_ref()?;
        let half_mm_up = galvo.g3_lift_half_mm_pulses?;
        // The lift driver moves axis 1 only.
        (self.firmware_type.eq_ignore_ascii_case("bsl")
            && !self.rotary_enabled
            && !galvo.other_bsl_machine
            && galvo.g3_z_axis_index == Some(1)
            && (200..=6400).contains(&half_mm_up.unsigned_abs()))
        .then(|| -2.0 * f64::from(half_mm_up))
    }

    /// Active pointer-to-beam offset `(x, y)` in controller millimetres
    /// (`beam_position - pointer_position`). Returns `None` when disabled,
    /// zero, non-finite, or on a galvo profile (which uses its own galvo
    /// pointer offset settings).
    pub fn active_laser_offset_mm(&self) -> Option<(f64, f64)> {
        if !self.enable_laser_offset
            || self.galvo.is_some()
            || self.firmware_type.eq_ignore_ascii_case("bsl")
            || self.firmware_type.eq_ignore_ascii_case("jcz")
        {
            return None;
        }
        if !self.laser_offset_x.is_finite() || !self.laser_offset_y.is_finite() {
            return None;
        }
        if self.laser_offset_x.abs() <= f64::EPSILON && self.laser_offset_y.abs() <= f64::EPSILON {
            return None;
        }
        Some((self.laser_offset_x, self.laser_offset_y))
    }

    /// Effective Ruida protocol swizzle key (`0x88` when unset).
    pub fn effective_ruida_magic_key(&self) -> u8 {
        self.ruida_magic_key.unwrap_or(0x88)
    }

    /// Circumference represented by the rotary workspace.
    pub fn rotary_object_circumference_mm(&self) -> f64 {
        std::f64::consts::PI * self.rotary_object_diameter_mm
    }

    /// Motor steps per full rotation for a galvo rotary attachment. Defaults
    /// to 3200 (1/16-step 200-step motor) when unset.
    pub fn galvo_rotary_steps_per_rotation_value(&self) -> f64 {
        self.galvo_rotary_steps_per_rotation
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(3200.0)
    }

    /// Surface travel in millimetres per rotation of the driven rotary shaft
    /// (driven roller circumference for rollers, object circumference for chucks).
    pub fn galvo_rotary_surface_per_rotation_mm(&self) -> Option<f64> {
        let diameter = match self.rotary_type {
            RotaryType::Roller => self.rotary_roller_diameter_mm,
            RotaryType::Chuck => self.rotary_object_diameter_mm,
        };
        (diameter.is_finite() && diameter > 0.0).then_some(std::f64::consts::PI * diameter)
    }

    /// Effective strip width setting in millimetres for galvo rotary marking.
    pub fn galvo_rotary_strip_width_value(&self) -> f64 {
        self.galvo_rotary_strip_width_mm
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(5.0)
    }

    /// Firmware tags used for JCZ LMC boards by built-in and imported profiles.
    pub fn is_jcz_profile(&self) -> bool {
        ["jcz", "jcz_lmc", "jcz_galvo", "ezcad2", "ezcad2_lite"]
            .iter()
            .any(|name| self.firmware_type.trim().eq_ignore_ascii_case(name))
    }

    /// Whether this profile uses a generic motorized galvo Z-axis (JCZ LMC or
    /// non-G3 BSL) rather than Gweike G3's calibrated focus lift.
    pub fn is_generic_galvo_z_profile(&self) -> bool {
        if self.relative_lift_blocked() {
            return false;
        }
        let Some(galvo) = self.galvo.as_ref() else {
            return false;
        };
        if self.is_jcz_profile() {
            return true;
        }
        self.firmware_type.eq_ignore_ascii_case("bsl")
            && (galvo.other_bsl_machine
                || (galvo.g3_import.is_none() && galvo.g3_lift_half_mm_pulses.is_none()))
    }

    /// True when generic galvo motorized Z-axis is enabled on a supported JCZ
    /// or non-G3 BSL profile and rotary mode is off.
    pub fn has_generic_galvo_z_axis(&self) -> bool {
        !self.rotary_enabled
            && self.is_generic_galvo_z_profile()
            && self.galvo.as_ref().is_some_and(|g| g.z_axis.enabled)
    }

    /// Whether the galvo rotary object lies front-to-back (slicing across X).
    pub fn galvo_rotary_front_to_back_value(&self) -> bool {
        self.galvo_rotary_front_to_back.unwrap_or(false)
    }

    /// Effective galvo rotary strip overlap in millimetres (`0.0..=2.0`).
    pub fn galvo_rotary_overlap_value(&self) -> f64 {
        if self.galvo_rotary_overlap_mm.is_finite() {
            self.galvo_rotary_overlap_mm.clamp(0.0, 2.0)
        } else {
            0.0
        }
    }

    /// Effective max whole-shape span in millimetres (`<= 0.0` falls back to strip width).
    pub fn galvo_rotary_max_shape_size_value(&self) -> f64 {
        if self.galvo_rotary_max_shape_size_mm.is_finite()
            && self.galvo_rotary_max_shape_size_mm > 0.0
        {
            self.galvo_rotary_max_shape_size_mm
        } else {
            self.galvo_rotary_strip_width_value()
        }
    }

    /// Controller-coordinate distance per millimetre of workpiece surface.
    pub fn rotary_command_scale(&self) -> Option<f64> {
        if !self.rotary_enabled || !self.rotary_mm_per_rotation.is_finite() {
            return None;
        }
        let reference_diameter = match self.rotary_type {
            RotaryType::Roller => self.rotary_roller_diameter_mm,
            RotaryType::Chuck => self.rotary_object_diameter_mm,
        };
        if !reference_diameter.is_finite()
            || reference_diameter <= 0.0
            || self.rotary_mm_per_rotation <= 0.0
        {
            return None;
        }
        let direction = if self.rotary_reverse_direction {
            -1.0
        } else {
            1.0
        };
        Some(direction * self.rotary_mm_per_rotation / (std::f64::consts::PI * reference_diameter))
    }

    /// The stock 2.0 presets require the identified serial adapter.
    pub fn uses_snapmaker_2_preset(&self) -> bool {
        self.firmware_type.trim().eq_ignore_ascii_case("snapmaker")
            && self
                .preset_id
                .as_deref()
                .is_some_and(|id| id.starts_with("snapmaker_2_"))
    }

    /// Both Ruida rotary ports wrap surface Y. A preset can retain an old
    /// serial preference, and a saved Ruida driver can use a generic profile.
    pub fn uses_ruida_rotary(&self) -> bool {
        use MachineConnectionPreference::{Network, Serial};
        if !self.rotary_enabled || self.galvo.is_some() {
            return false;
        }
        if self.firmware_type.trim().eq_ignore_ascii_case("ruida") {
            return true;
        }
        let Some(
            Serial {
                controller_selection,
                ..
            }
            | Network {
                controller_selection,
                ..
            },
        ) = self.connection_preference.as_ref()
        else {
            return false;
        };
        matches!(
            controller_selection,
            ControllerSelection::KnownDriver {
                driver: beambench_common::ControllerDriverId::Ruida
            }
        )
    }

    /// Which workspace dimension wraps around the workpiece, with its
    /// circumference, or `None` when no usable rotary is active.
    fn rotary_wrap(&self) -> Option<(WrappedDimension, f64)> {
        let circumference = self.rotary_object_circumference_mm();
        if !self.rotary_enabled || !circumference.is_finite() || circumference <= 0.0 {
            return None;
        }
        let wraps_width = if self.galvo.is_some() {
            self.galvo_rotary_front_to_back_value()
        } else if self.uses_ruida_rotary() {
            false
        } else {
            self.rotary_axis == RotaryAxis::X
        };
        let dimension = if wraps_width {
            WrappedDimension::Width
        } else {
            WrappedDimension::Height
        };
        Some((dimension, circumference))
    }

    /// Effective design surface while rotary mode is enabled. The physical
    /// gantry dimension remains unchanged on the linear axis, while the rotary
    /// dimension becomes one workpiece circumference.
    pub fn workspace_dimensions_mm(&self) -> (f64, f64) {
        match self.rotary_wrap() {
            Some((WrappedDimension::Width, around)) => (around, self.bed_height_mm),
            Some((WrappedDimension::Height, around)) => (self.bed_width_mm, around),
            None => (self.bed_width_mm, self.bed_height_mm),
        }
    }

    /// Slack allowed past each workspace dimension. A slight excess around the
    /// workpiece only overlaps the seam, and the circumference is shown
    /// rounded, so artwork drawn to it can be a hair too large. Physical bed
    /// edges get none.
    pub fn workspace_tolerance_mm(&self) -> (f64, f64) {
        match self.rotary_wrap() {
            Some((WrappedDimension::Width, _)) => (ROTARY_WRAP_TOLERANCE_MM, 0.0),
            Some((WrappedDimension::Height, _)) => (0.0, ROTARY_WRAP_TOLERANCE_MM),
            None => (0.0, 0.0),
        }
    }

    /// Whether planned motion stays inside the workspace, with
    /// [`Self::workspace_tolerance_mm`] applied to its position and its size.
    pub fn workspace_contains(&self, bounds: &Bounds) -> bool {
        let (width, height) = self.workspace_dimensions_mm();
        let (tolerance_x, tolerance_y) = self.workspace_tolerance_mm();
        let fits = |min: f64, max: f64, limit: f64, tolerance: f64| {
            min >= -tolerance && max <= limit + tolerance && max - min <= limit + tolerance
        };
        fits(bounds.min.x, bounds.max.x, width, tolerance_x)
            && fits(bounds.min.y, bounds.max.y, height, tolerance_y)
    }

    /// Whether this machine profile's firmware family supports a dedicated 4th rotary axis (`A`).
    pub fn supports_rotary_axis_a(&self) -> bool {
        if self.galvo.is_some() {
            return false;
        }
        let firmware = self.firmware_type.trim().to_ascii_lowercase();
        let driver_supports = self
            .connection_preference
            .as_ref()
            .map(|pref| match pref {
                MachineConnectionPreference::Serial {
                    controller_selection,
                    ..
                }
                | MachineConnectionPreference::Network {
                    controller_selection,
                    ..
                } => matches!(
                    controller_selection,
                    ControllerSelection::KnownDriver {
                        driver: beambench_common::ControllerDriverId::GrblHal
                            | beambench_common::ControllerDriverId::FluidNc
                            | beambench_common::ControllerDriverId::Marlin
                            | beambench_common::ControllerDriverId::Smoothieware
                    }
                ),
            })
            .unwrap_or(false);
        driver_supports
            || matches!(
                firmware.as_str(),
                "grblhal"
                    | "grbl_hal"
                    | "grbl-hal"
                    | "fluidnc"
                    | "fluid_nc"
                    | "fluid-nc"
                    | "marlin"
                    | "smoothieware"
            )
    }

    pub fn snapshot(&self) -> MachineProfileSnapshot {
        let (bed_width_mm, bed_height_mm) = self.workspace_dimensions_mm();
        MachineProfileSnapshot {
            profile_id: self.id,
            profile_name: self.name.clone(),
            bed_width_mm,
            bed_height_mm,
            max_speed_mm_min: self.max_speed_mm_min,
        }
    }

    /// Returns a clone safe for HTTP API responses, stripping stored controller
    /// credentials and masking any userinfo or query secrets in `network_camera_url`.
    pub fn redacted_for_api(&self) -> Self {
        let mut clone = self.clone();
        clone.xtool_v2_credentials = None;
        clone.network_camera_url = clone
            .network_camera_url
            .as_deref()
            .map(redact_network_camera_url);
        clone
    }
}

/// Masks credentials (`user:pass@`), query strings, and fragments in a network
/// camera URL while keeping scheme, host, port, and path visible.
pub fn redact_network_camera_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return "<invalid URL>".to_string();
    };
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return "<invalid URL>".to_string();
    }
    let scheme_lower = scheme.to_ascii_lowercase();
    let without_fragment = rest.split_once('#').map_or(rest, |(head, _)| head);
    let (before_query, has_query) = match without_fragment.split_once('?') {
        Some((head, _)) => (head, true),
        None => (without_fragment, false),
    };
    let (authority, path) = match before_query.find('/') {
        Some(idx) => (&before_query[..idx], &before_query[idx..]),
        None => (before_query, ""),
    };
    let (has_creds, host_port) = match authority.rsplit_once('@') {
        Some((_userinfo, host)) => (true, host),
        None => (false, authority),
    };
    if host_port.is_empty() {
        return format!("{scheme_lower}://<redacted>");
    }
    let mut safe = if has_creds {
        format!("{scheme_lower}://***@{host_port}{path}")
    } else {
        format!("{scheme_lower}://{host_port}{path}")
    };
    if has_query {
        safe.push_str("?<redacted>");
    }
    safe
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_calibrated_lift_on_axis_one_can_step_the_focus() {
        let mut profile = MachineProfile {
            firmware_type: "bsl".into(),
            ..Default::default()
        };
        assert_eq!(profile.focus_step_pulses_per_mm(), None);
        let galvo = profile.galvo.get_or_insert_with(Default::default);
        galvo.g3_z_axis_index = Some(1);
        galvo.g3_lift_half_mm_pulses = Some(-3200);
        // Up counts down on this lift, so down is positive.
        assert_eq!(profile.focus_step_pulses_per_mm(), Some(6400.0));
        profile.rotary_enabled = true;
        assert_eq!(profile.focus_step_pulses_per_mm(), None);
        profile.rotary_enabled = false;
        profile.galvo.as_mut().unwrap().other_bsl_machine = true;
        assert_eq!(profile.focus_step_pulses_per_mm(), None);
        profile.galvo.as_mut().unwrap().other_bsl_machine = false;
        profile.galvo.as_mut().unwrap().g3_z_axis_index = Some(0);
        assert_eq!(profile.focus_step_pulses_per_mm(), None);
        profile.galvo.as_mut().unwrap().g3_z_axis_index = Some(1);
        profile.galvo.as_mut().unwrap().g3_lift_half_mm_pulses = Some(100);
        assert_eq!(profile.focus_step_pulses_per_mm(), None);
        profile.firmware_type = "jcz".into();
        profile.galvo.as_mut().unwrap().g3_lift_half_mm_pulses = Some(3200);
        assert_eq!(profile.focus_step_pulses_per_mm(), None);
    }

    use super::*;

    #[test]
    fn default_profile_is_sensible() {
        let p = MachineProfile::default();
        assert_eq!(p.name, "Default Machine");
        assert_eq!(p.bed_width_mm, 200.0);
        assert_eq!(p.default_baud_rate, 115200);
        assert_eq!(p.firmware_type, "grbl");
        assert!(p.connection_preference.is_none());
        assert!(p.selected_camera_id.is_none());
        assert_eq!(p.z_move_feed_mm_min, 300.0);
        assert_eq!(p.ruida_table_axis, RuidaTableAxis::Disabled);
        assert!(!p.enable_laser_fire_button);
        assert_eq!(p.default_fire_power_percent, 1.0);
        assert!(!p.rotary_enabled);
        assert_eq!(p.rotary_axis, RotaryAxis::Y);
    }

    #[test]
    fn profile_serialization_roundtrip() {
        let p = MachineProfile {
            connection_preference: Some(MachineConnectionPreference::Network {
                host: "10.0.1.155".to_string(),
                port: 8080,
                controller_selection: ControllerSelection::KnownDriver {
                    driver: beambench_common::ControllerDriverId::GrblHal,
                },
            }),
            ..MachineProfile::default()
        };
        let json = serde_json::to_string(&p).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(p, restored);
    }

    #[test]
    fn legacy_profile_without_connection_preference_still_loads() {
        let profile = MachineProfile::default();
        let mut json = serde_json::to_value(profile).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("connection_preference");

        let restored: MachineProfile = serde_json::from_value(json).unwrap();

        assert!(restored.connection_preference.is_none());
    }

    #[test]
    fn snapshot_captures_key_fields() {
        let p = MachineProfile {
            name: "Test Laser".to_string(),
            bed_width_mm: 300.0,
            bed_height_mm: 400.0,
            max_speed_mm_min: 5000.0,
            ..Default::default()
        };
        let snap = p.snapshot();
        assert_eq!(snap.profile_name, "Test Laser");
        assert_eq!(snap.bed_width_mm, 300.0);
        assert_eq!(snap.bed_height_mm, 400.0);
        assert_eq!(snap.max_speed_mm_min, 5000.0);
        assert_eq!(snap.profile_id, p.id);
    }

    #[test]
    fn roller_rotary_uses_roller_for_scale_and_object_for_workspace() {
        let p = MachineProfile {
            rotary_enabled: true,
            rotary_type: RotaryType::Roller,
            rotary_axis: RotaryAxis::Z,
            rotary_mm_per_rotation: 80.0,
            rotary_roller_diameter_mm: 20.0,
            rotary_object_diameter_mm: 100.0,
            ..Default::default()
        };

        assert!(
            (p.rotary_command_scale().unwrap() - 80.0 / (20.0 * std::f64::consts::PI)).abs() < 1e-9
        );
        let (width, height) = p.workspace_dimensions_mm();
        assert_eq!(width, p.bed_width_mm);
        assert!((height - 100.0 * std::f64::consts::PI).abs() < 1e-9);
    }

    #[test]
    fn chuck_rotary_reverse_produces_negative_scale() {
        let p = MachineProfile {
            rotary_enabled: true,
            rotary_type: RotaryType::Chuck,
            rotary_axis: RotaryAxis::X,
            rotary_mm_per_rotation: 40.0,
            rotary_object_diameter_mm: 50.0,
            rotary_reverse_direction: true,
            ..Default::default()
        };

        assert!(p.rotary_command_scale().unwrap() < 0.0);
        assert!((p.workspace_dimensions_mm().0 - 50.0 * std::f64::consts::PI).abs() < 1e-9);
    }

    fn wrap_bounds(width: f64, height: f64) -> Bounds {
        use beambench_common::geometry::Point2D;
        Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(width, height))
    }

    #[test]
    fn only_the_wrapped_rotary_dimension_gets_slack() {
        for (rotary_axis, wraps_width) in [(RotaryAxis::X, true), (RotaryAxis::Y, false)] {
            let p = MachineProfile {
                rotary_enabled: true,
                rotary_axis,
                rotary_object_diameter_mm: 16.0,
                ..Default::default()
            };
            let (width, height) = p.workspace_dimensions_mm();
            assert_eq!(
                p.workspace_contains(&wrap_bounds(width + 0.4, height)),
                wraps_width
            );
            assert_eq!(
                p.workspace_contains(&wrap_bounds(width, height + 0.4)),
                !wraps_width
            );
            assert!(!p.workspace_contains(&wrap_bounds(width + 0.6, height)));
            assert!(!p.workspace_contains(&wrap_bounds(width, height + 0.6)));
        }
    }

    #[test]
    fn rotary_slack_does_not_add_up_across_both_ends() {
        let p = MachineProfile {
            rotary_enabled: true,
            rotary_object_diameter_mm: 16.0,
            ..Default::default()
        };
        let (width, height) = p.workspace_dimensions_mm();
        let mut bounds = wrap_bounds(width, height + 0.4);
        bounds.min.y = -0.4;
        assert!(!p.workspace_contains(&bounds));
    }

    #[test]
    fn flat_bed_edges_get_no_slack() {
        let p = MachineProfile::default();
        let (width, height) = p.workspace_dimensions_mm();
        assert!(p.workspace_contains(&wrap_bounds(width, height)));
        assert!(!p.workspace_contains(&wrap_bounds(width + 0.01, height)));
        assert!(!p.workspace_contains(&wrap_bounds(width, height + 0.01)));
    }

    // --- MachineProfile field tests ---

    #[test]
    fn machine_profile_p1_fields_roundtrip() {
        let mut p = MachineProfile::default();
        p.origin = WorkspaceOrigin::BottomLeft;
        p.laser_offset_x = 10.0;
        p.laser_offset_y = 5.0;
        p.enable_laser_offset = true;
        p.swap_xy = true;

        let json = serde_json::to_string(&p).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.origin, WorkspaceOrigin::BottomLeft);
        assert_eq!(restored.laser_offset_x, 10.0);
        assert_eq!(restored.laser_offset_y, 5.0);
        assert!(restored.enable_laser_offset);
        assert!(restored.swap_xy);
    }

    #[test]
    fn profile_with_current_required_fields_deserializes_optional_p1_defaults() {
        let json = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "name": "Current Profile",
            "bed_width_mm": 200.0,
            "bed_height_mm": 200.0,
            "max_speed_mm_min": 3000.0,
            "max_power_percent": 100.0,
            "s_value_max": 1000,
            "homing_enabled": false,
            "default_baud_rate": 115200,
            "firmware_type": "grbl",
            "notes": "",
            "use_g0_for_overscan": true
        }"#;
        let restored: MachineProfile = serde_json::from_str(json).unwrap();
        assert_eq!(restored.origin, WorkspaceOrigin::BottomLeft);
        assert_eq!(restored.laser_offset_x, 0.0);
        assert_eq!(restored.laser_offset_y, 0.0);
        assert!(!restored.enable_laser_offset);
        assert!(!restored.swap_xy);
        assert_eq!(restored.air_assist_on_gcode, "M7");
        assert_eq!(restored.air_assist_off_gcode, "M9");
        assert_eq!(restored.transfer_mode, TransferMode::Buffered);
        assert_eq!(restored.serial_dtr_mode, SerialDtrMode::Auto);
        assert_eq!(restored.grbl_jog_mode, GrblJogMode::Auto);
        assert!(restored.preset_id.is_none());
        assert!(!restored.enable_laser_fire_button);
        assert_eq!(restored.default_fire_power_percent, 1.0);
        assert_eq!(restored.ruida_table_axis, RuidaTableAxis::Disabled);
    }

    #[test]
    fn machine_profile_p1_field_defaults() {
        let p = MachineProfile::default();
        assert_eq!(p.origin, WorkspaceOrigin::BottomLeft);
        assert_eq!(p.laser_offset_x, 0.0);
        assert_eq!(p.laser_offset_y, 0.0);
        assert!(!p.enable_laser_offset);
        assert!(!p.swap_xy);
        assert_eq!(p.air_assist_on_gcode, "M7");
        assert_eq!(p.air_assist_off_gcode, "M9");
        assert_eq!(p.air_assist_on_delay_ms, 0);
        assert_eq!(p.transfer_mode, TransferMode::Buffered);
    }

    #[test]
    fn machine_profile_origin_serializes() {
        let mut p = MachineProfile::default();
        p.origin = WorkspaceOrigin::BottomLeft;
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"origin\":\"bottom_left\""));
    }

    #[test]
    fn redacted_for_api_strips_xtool_credentials_and_masks_camera_url_secrets() {
        let mut p = MachineProfile::default();
        p.xtool_v2_credentials = Some(XToolV2StoredCredentials {
            client_id: "client-123".to_string(),
            token: "super-secret-bearer-token".to_string(),
            device_sn: Some("SN-99999".to_string()),
            device_model: Some("p3".to_string()),
        });
        p.network_camera_url = Some(
            "http://camuser:topsecret@192.168.1.50:8001/stream.mjpg?token=querysecret&cam=1#frag"
                .to_string(),
        );

        let redacted = p.redacted_for_api();
        assert!(redacted.xtool_v2_credentials.is_none());
        assert_eq!(
            redacted.network_camera_url.as_deref(),
            Some("http://***@192.168.1.50:8001/stream.mjpg?<redacted>")
        );

        let serialized = serde_json::to_string(&redacted).unwrap();
        for secret in [
            "super-secret-bearer-token",
            "client-123",
            "SN-99999",
            "camuser",
            "topsecret",
            "querysecret",
            "frag",
        ] {
            assert!(
                !serialized.contains(secret),
                "redacted profile leaked `{secret}`: {serialized}"
            );
        }

        // Plain camera URL without credentials or query stays intact.
        let mut plain = MachineProfile::default();
        plain.network_camera_url = Some("http://192.168.1.50:8001/snapshot.jpg".to_string());
        assert_eq!(
            plain.redacted_for_api().network_camera_url.as_deref(),
            Some("http://192.168.1.50:8001/snapshot.jpg")
        );
    }

    #[test]
    fn machine_profile_laser_offset_persists() {
        let mut p = MachineProfile::default();
        p.laser_offset_x = 15.5;
        p.laser_offset_y = -7.2;
        p.enable_laser_offset = true;

        let json = serde_json::to_string(&p).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.laser_offset_x, 15.5);
        assert_eq!(restored.laser_offset_y, -7.2);
        assert!(restored.enable_laser_offset);
    }

    // --- Output-policy and calibration tests ---

    #[test]
    fn output_policy_fields_default_disabled() {
        let p = MachineProfile::default();
        assert!(!p.use_constant_power);
        assert!(!p.emit_s_every_g1);
        assert_eq!(p.s_value_max, 1000);
        assert!(p.use_g0_for_overscan);
        assert!(p.scanning_offsets.is_empty());
        assert!(!p.enable_scanning_offset);
        assert_eq!(p.dot_width_mm, 0.0);
        assert!(!p.enable_dot_width);
    }

    #[test]
    fn output_policy_fields_roundtrip() {
        let mut p = MachineProfile::default();
        p.use_constant_power = true;
        p.emit_s_every_g1 = true;
        p.s_value_max = 500;
        p.use_g0_for_overscan = false;
        p.scanning_offsets = vec![
            ScanningOffsetEntry {
                speed_mm_min: 1000.0,
                offset_mm: 0.05,
            },
            ScanningOffsetEntry {
                speed_mm_min: 3000.0,
                offset_mm: 0.15,
            },
        ];
        p.enable_scanning_offset = true;
        p.dot_width_mm = 0.1;
        p.enable_dot_width = true;

        let json = serde_json::to_string(&p).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();

        assert!(restored.use_constant_power);
        assert!(restored.emit_s_every_g1);
        assert_eq!(restored.s_value_max, 500);
        assert!(!restored.use_g0_for_overscan);
        assert_eq!(restored.scanning_offsets.len(), 2);
        assert_eq!(restored.scanning_offsets[0].speed_mm_min, 1000.0);
        assert_eq!(restored.scanning_offsets[1].offset_mm, 0.15);
        assert!(restored.enable_scanning_offset);
        assert_eq!(restored.dot_width_mm, 0.1);
        assert!(restored.enable_dot_width);
    }

    #[test]
    fn missing_overscan_policy_defaults_to_g0() {
        let json = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "name": "Missing Overscan",
            "bed_width_mm": 200.0,
            "bed_height_mm": 200.0,
            "max_speed_mm_min": 3000.0,
            "max_power_percent": 100.0,
            "s_value_max": 1000,
            "homing_enabled": false,
            "default_baud_rate": 115200,
            "firmware_type": "grbl",
            "notes": ""
        }"#;
        let restored: MachineProfile = serde_json::from_str(json).unwrap();
        assert!(restored.use_g0_for_overscan);
    }

    #[test]
    fn missing_current_output_policy_fields_fail() {
        let json = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "name": "Incomplete Profile",
            "bed_width_mm": 200.0,
            "bed_height_mm": 200.0,
            "max_speed_mm_min": 3000.0,
            "max_power_percent": 100.0,
            "homing_enabled": false,
            "default_baud_rate": 115200,
            "firmware_type": "grbl",
            "notes": ""
        }"#;
        let err = serde_json::from_str::<MachineProfile>(json).unwrap_err();
        assert!(err.to_string().contains("s_value_max"));
    }

    #[test]
    fn machine_profile_swap_xy_persists() {
        let mut p = MachineProfile::default();
        p.swap_xy = true;

        let json = serde_json::to_string(&p).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();

        assert!(restored.swap_xy);
    }

    #[test]
    fn machine_profile_without_galvo_serializes_without_the_key() {
        let value = serde_json::to_value(MachineProfile::default()).unwrap();
        assert!(value.get("galvo").is_none());
    }

    #[test]
    fn z_ergonomics_and_rotary_axis_a_roundtrip_and_default_compat() {
        let mut p = MachineProfile::default();
        assert_eq!(p.z_mode, ZAxisMode::RelativeTemporary);
        assert!(!p.z_reverse_direction);
        assert!(!p.optimize_z_moves);
        assert!(!p.supports_rotary_axis_a());

        p.firmware_type = "grblhal".to_string();
        assert!(p.supports_rotary_axis_a());
        p.rotary_enabled = true;
        p.rotary_axis = RotaryAxis::A;
        p.rotary_object_diameter_mm = 60.0;
        p.z_mode = ZAxisMode::AbsoluteWorkCoord;
        p.z_reverse_direction = true;
        p.optimize_z_moves = true;

        let (width, height) = p.workspace_dimensions_mm();
        assert_eq!(width, p.bed_width_mm);
        assert!((height - 60.0 * std::f64::consts::PI).abs() < 1e-9);

        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"z_mode\":\"absolute_work_coord\""));
        assert!(json.contains("\"rotary_axis\":\"a\""));
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, p);
    }

    #[test]
    fn machine_profile_json_from_before_galvo_still_loads() {
        let profile = MachineProfile::default();
        let mut value = serde_json::to_value(&profile).unwrap();
        assert!(value.as_object_mut().unwrap().remove("galvo").is_none());
        let loaded: MachineProfile = serde_json::from_value(value).unwrap();
        assert_eq!(loaded, profile);
        assert_eq!(loaded.galvo, None);
    }

    #[test]
    fn machine_profile_keeps_galvo_settings_through_save_and_load() {
        let profile = MachineProfile {
            galvo: Some(GalvoProfileSettings {
                field_width_mm: 170.0,
                field_height_mm: 170.0,
                ..GalvoProfileSettings::default()
            }),
            ..MachineProfile::default()
        };
        let json = serde_json::to_string(&profile).unwrap();
        assert!(json.contains("\"galvo\":{\"field_width_mm\":170.0"));
        assert_eq!(
            serde_json::from_str::<MachineProfile>(&json).unwrap(),
            profile
        );
    }

    #[test]
    fn machine_profile_camera_configs_and_name_roundtrip_and_omit_when_empty() {
        let default_json = serde_json::to_value(MachineProfile::default()).unwrap();
        assert!(default_json.get("selected_camera_name").is_none());
        assert!(default_json.get("camera_configs").is_none());

        let mut profile = MachineProfile {
            selected_camera_id: Some("camera-native:uvc-0c45-636d".to_string()),
            selected_camera_name: Some("LP-OCM-G160U2C-J".to_string()),
            ..MachineProfile::default()
        };
        profile.camera_configs.insert(
            "camera-native:uvc-0c45-636d".to_string(),
            SavedCameraConfig {
                display_name: Some("LP-OCM-G160U2C-J".to_string()),
                calibration: None,
                alignment: None,
            },
        );
        let json = serde_json::to_string(&profile).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, profile);
    }

    #[test]
    fn active_laser_offset_mm_respects_enable_zero_finite_and_galvo() {
        let mut profile = MachineProfile::default();
        assert_eq!(profile.active_laser_offset_mm(), None);

        profile.enable_laser_offset = true;
        assert_eq!(profile.active_laser_offset_mm(), None);

        profile.laser_offset_x = -16.0;
        profile.laser_offset_y = 2.5;
        assert_eq!(profile.active_laser_offset_mm(), Some((-16.0, 2.5)));

        profile.enable_laser_offset = false;
        assert_eq!(profile.active_laser_offset_mm(), None);

        profile.enable_laser_offset = true;
        profile.firmware_type = "bsl".to_string();
        assert_eq!(profile.active_laser_offset_mm(), None);

        profile.firmware_type = "jcz".to_string();
        assert_eq!(profile.active_laser_offset_mm(), None);

        profile.firmware_type = "grbl".to_string();
        profile.galvo = Some(GalvoProfileSettings::default());
        assert_eq!(profile.active_laser_offset_mm(), None);
    }

    #[test]
    fn serial_dtr_and_grbl_jog_modes_roundtrip() {
        let mut profile = MachineProfile::default();
        assert_eq!(profile.serial_dtr_mode, SerialDtrMode::Auto);
        assert_eq!(profile.grbl_jog_mode, GrblJogMode::Auto);

        profile.serial_dtr_mode = SerialDtrMode::Off;
        profile.grbl_jog_mode = GrblJogMode::G91Fallback;
        let json = serde_json::to_string(&profile).unwrap();
        assert!(json.contains(r#""serial_dtr_mode":"off""#));
        assert!(json.contains(r#""grbl_jog_mode":"g91_fallback""#));

        let restored: MachineProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.serial_dtr_mode, SerialDtrMode::Off);
        assert_eq!(restored.grbl_jog_mode, GrblJogMode::G91Fallback);

        profile.serial_dtr_mode = SerialDtrMode::Assert;
        profile.grbl_jog_mode = GrblJogMode::RealtimeJ;
        let restored: MachineProfile =
            serde_json::from_str(&serde_json::to_string(&profile).unwrap()).unwrap();
        assert_eq!(restored.serial_dtr_mode, SerialDtrMode::Assert);
        assert_eq!(restored.grbl_jog_mode, GrblJogMode::RealtimeJ);
    }

    #[test]
    fn gcode_sources_roundtrip_and_default_prefers_visible_source() {
        let mut profile = MachineProfile::default();
        assert!(!profile.is_multi_source_gcode());
        assert!(profile.default_gcode_source().is_none());
        assert!(profile.visible_framing_gcode_source().is_none());

        // Single-source profile omits gcode_sources from JSON for backward compatibility.
        let single_json = serde_json::to_string(&profile).unwrap();
        assert!(!single_json.contains("gcode_sources"));

        profile.gcode_sources = vec![
            GcodeLaserSource {
                id: "ir_1030nm".to_string(),
                name: "1030 nm Infrared".to_string(),
                wavelength_nm: 1030,
                kind: GcodeSourceKind::Infrared,
                select_gcode: "M500 D11".to_string(),
                visible_for_framing: false,
                power_scale_max: Some(1000),
            },
            GcodeLaserSource {
                id: "diode_450nm".to_string(),
                name: "450 nm Blue Diode".to_string(),
                wavelength_nm: 450,
                kind: GcodeSourceKind::Diode,
                select_gcode: "M500 D12".to_string(),
                visible_for_framing: true,
                power_scale_max: None,
            },
        ];
        assert!(profile.is_multi_source_gcode());
        assert_eq!(
            profile.default_gcode_source().map(|s| s.id.as_str()),
            Some("diode_450nm")
        );
        assert_eq!(
            profile
                .visible_framing_gcode_source()
                .map(|s| s.id.as_str()),
            Some("diode_450nm")
        );
        assert_eq!(
            profile
                .find_gcode_source("ir_1030nm")
                .map(|s| s.wavelength_nm),
            Some(1030)
        );

        let json = serde_json::to_string(&profile).unwrap();
        let restored: MachineProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.gcode_sources, profile.gcode_sources);
    }
}
