//! Settings for galvo marking machines, where mirrors steer the beam inside a
//! fixed field instead of a gantry moving a head.
//!
//! These types are optional on layers and machine profiles. When they are not
//! set they are not written, so projects and profiles saved before galvo
//! support existed keep exactly the same file contents.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The kind of laser source a galvo head steers. A controller needs this to
/// pick how it commands power: fiber sources take a current and a pulse
/// frequency, the others take a pulse-width signal.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GalvoSourceKind {
    #[default]
    Fiber,
    Diode,
    Co2,
    Uv,
}

/// The paired pulse fields in this source's saved factory pens. A layer
/// replaces the field that controls its selected source.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BslPenPulseDefaults {
    pub pulse_width_us: f64,
    pub mopa_width_ns: u16,
}

/// the factory software's saved MOPA master oscillator opening and closing delays, in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslMasterOscillatorTiming {
    pub open_us: u32,
    pub close_us: u32,
    /// the factory software's saved MOPA leakType. Earlier profiles contain only the delays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leak_type: Option<u32>,
}

/// One laser source on a galvo machine, with the limits a job must stay
/// inside. A machine can carry more than one source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoSource {
    /// Stable identifier that layers refer to.
    pub id: String,
    pub name: String,
    pub kind: GalvoSourceKind,
    pub max_power_percent: f64,
    pub frequency_khz_min: f64,
    pub frequency_khz_max: f64,
    pub default_frequency_khz: f64,
    /// Pulse widths in nanoseconds offered by this profile. The hardware may
    /// support others. An empty list disables pulse width selection.
    pub pulse_widths_ns: Vec<u32>,
    /// Fiber source supports arbitrary MOPA pulse widths validated against
    /// the repetition period, in addition to any listed preset widths.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustable_pulse_width: bool,
    /// Saved PWM duty percentages at requested powers 0%, 10%, ..., 100%.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pwm_duty_map_percent: Option<[f64; 11]>,
    /// Saved MOPA power curve at requested powers 0%, 10%, ..., 100%.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fiber_power_map_percent: Option<[f64; 11]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_pen_pulses: Option<BslPenPulseDefaults>,
    /// LCS2 laserType saved by factory for this physical source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_laser_mode: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_mo_timing: Option<BslMasterOscillatorTiming>,
}

/// The BSL fiber period uses a 48 MHz clock. Match the controller library's
/// single-precision frequency conversion before rounding to whole ticks.
pub fn bsl_fiber_period_ticks(frequency_khz: f64) -> u32 {
    (48_000.0 / f64::from(frequency_khz as f32)).round() as u32
}

/// The 16 legacy JCZ MOPA preset pulse widths in nanoseconds.
pub const JCZ_MOPA_PRESET_WIDTHS_NS: [u32; 16] = [
    1, 2, 4, 6, 9, 13, 20, 30, 45, 55, 60, 80, 100, 150, 200, 250,
];

/// A MOPA pulse must end before both the requested and encoded next pulse.
pub fn bsl_mopa_width_fits(width_ns: u32, frequency_khz: f64) -> bool {
    frequency_khz.is_finite()
        && frequency_khz > 0.
        && (1..=u32::from(u16::MAX)).contains(&width_ns)
        && f64::from(width_ns) * frequency_khz < 1_000_000.0
        && u64::from(width_ns) * 48 < u64::from(bsl_fiber_period_ticks(frequency_khz)) * 1000
}

/// A JCZ MOPA pulse width must be a nonzero 16-bit integer shorter than one
/// repetition period (`1_000_000 / frequency_khz` ns).
pub fn jcz_mopa_width_fits(width_ns: u32, frequency_khz: f64) -> bool {
    frequency_khz.is_finite()
        && frequency_khz > 0.0
        && (1..=u32::from(u16::MAX)).contains(&width_ns)
        && f64::from(width_ns) * frequency_khz < 1_000_000.0
}

impl GalvoSource {
    /// Setup starts with the saved pen, followed by the G3 manual's examples.
    /// Keep this order stable so we can recognize profiles created by setup.
    pub fn bsl_pen_widths(saved: u16) -> Vec<u32> {
        let saved = u32::from(saved);
        std::iter::once(saved)
            .chain(
                [100, 10, 30, 50, 150, 170, 180, 200]
                    .into_iter()
                    .filter(|&w| w != saved),
            )
            .collect()
    }

    /// Fill in what a job on a BSL board needs when this laser's own settings
    /// were never read: the controller mode of its kind of source and a plain
    /// power curve. A value that is already there stays.
    pub fn fill_standard_bsl_values(&mut self) {
        let mopa = self.kind == GalvoSourceKind::Fiber && self.adjustable_pulse_width;
        let (mode, width_ns) = match self.kind {
            GalvoSourceKind::Fiber if mopa => (3, 200),
            GalvoSourceKind::Fiber => (1, 0),
            _ => (0, 0),
        };
        self.g3_laser_mode.get_or_insert(mode);
        self.g3_pen_pulses.get_or_insert(BslPenPulseDefaults {
            pulse_width_us: 1.0,
            mopa_width_ns: width_ns,
        });
        if self.kind == GalvoSourceKind::Fiber {
            self.fiber_power_map_percent
                .get_or_insert_with(|| std::array::from_fn(|i| 10.0 * i as f64));
        } else {
            // On from the first percent, and never longer than 60% of the time.
            self.pwm_duty_map_percent
                .get_or_insert_with(|| std::array::from_fn(|i| 10.0 + 5.0 * i as f64));
        }
        if mopa {
            self.g3_mo_timing.get_or_insert(BslMasterOscillatorTiming {
                open_us: 8000,
                close_us: 0,
                leak_type: Some(0),
            });
            if self.pulse_widths_ns.is_empty() {
                self.pulse_widths_ns = Self::bsl_pen_widths(width_ns);
            }
        }
    }

    /// Mode 3 uses the selected nanosecond width, not the saved PWM field.
    /// Keep the pen duration limit for other fiber modes.
    pub fn max_job_frequency_khz(&self) -> f64 {
        if self.kind == GalvoSourceKind::Fiber
            && self.g3_laser_mode != Some(3)
            && let Some(pen) = self.g3_pen_pulses
        {
            let limit = self.frequency_khz_max.min(1000.0 / pen.pulse_width_us);
            // Division can round up. Advertise the highest value that also
            // passes the native list's period check after converting back.
            if 1000.0 / limit < pen.pulse_width_us {
                limit.next_down()
            } else {
                limit
            }
        } else {
            self.frequency_khz_max
        }
    }
}

impl Default for GalvoSource {
    fn default() -> Self {
        Self {
            id: "source-1".to_owned(),
            name: String::new(),
            kind: GalvoSourceKind::Fiber,
            max_power_percent: 100.0,
            frequency_khz_min: 20.0,
            frequency_khz_max: 100.0,
            default_frequency_khz: 30.0,
            pulse_widths_ns: Vec::new(),
            adjustable_pulse_width: false,
            pwm_duty_map_percent: None,
            fiber_power_map_percent: None,
            g3_pen_pulses: None,
            g3_laser_mode: None,
            g3_mo_timing: None,
        }
    }
}

/// Mirror and laser timing. Speeds are stored in mm/min like every other
/// speed in the project; delays are in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoTiming {
    /// Speed of a jump, a move with the laser off.
    pub jump_speed_mm_min: f64,
    /// Settling time after a short jump.
    pub jump_delay_short_us: u32,
    /// Settling time after a jump longer than `jump_delay_long_distance_mm`.
    pub jump_delay_long_us: u32,
    pub jump_delay_long_distance_mm: f64,
    /// Wait between starting a mark and switching the laser on. May be
    /// negative on some controllers.
    pub laser_on_delay_us: i32,
    /// Wait between ending a mark and switching the laser off.
    pub laser_off_delay_us: u32,
    /// Wait once the last mark of a job has run, before the list closes.
    pub mark_end_delay_us: u32,
    /// Wait after the last mark of every stroke, with the beam off, before
    /// the next jump. Only the JCZ driver sends it.
    pub stroke_end_delay_us: u32,
    /// Wait at each corner inside a continuous mark.
    pub polygon_delay_us: u32,
}

impl Default for GalvoTiming {
    fn default() -> Self {
        Self {
            jump_speed_mm_min: 120_000.0,
            jump_delay_short_us: 8,
            jump_delay_long_us: 200,
            jump_delay_long_distance_mm: 10.0,
            laser_on_delay_us: 100,
            laser_off_delay_us: 100,
            mark_end_delay_us: 300,
            stroke_end_delay_us: 0,
            polygon_delay_us: 100,
        }
    }
}

impl GalvoTiming {
    /// Settling time after a jump of the given length: the long delay past
    /// the distance threshold, the short delay otherwise.
    pub fn jump_delay_us(&self, distance_mm: f64) -> u32 {
        if distance_mm.abs() > self.jump_delay_long_distance_mm {
            self.jump_delay_long_us
        } else {
            self.jump_delay_short_us
        }
    }

    pub fn validate(&self) -> Result<(), GalvoSettingsError> {
        if !(self.jump_speed_mm_min.is_finite() && self.jump_speed_mm_min > 0.0) {
            return Err(GalvoSettingsError::InvalidTiming {
                field: "jump_speed_mm_min",
            });
        }
        if !(self.jump_delay_long_distance_mm.is_finite()
            && self.jump_delay_long_distance_mm >= 0.0)
        {
            return Err(GalvoSettingsError::InvalidTiming {
                field: "jump_delay_long_distance_mm",
            });
        }
        Ok(())
    }
}

/// the factory software's enabled source-output assignment for this laser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslSourceSelector {
    /// Zero-based output index in the controller's 32-bit port word.
    pub output_bit: u8,
    /// The configured active level (the factory GPO's bLevel flag).
    pub active_high: bool,
}

/// How a value reached a galvo profile during setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BslProvenanceKind {
    /// Taken unchanged from the machine's saved settings.
    Copied,
    /// Calculated from saved settings.
    Derived,
}

/// Where one value of a galvo profile came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslFieldProvenance {
    /// The profile field, such as `g3_lift_half_mm_pulses`.
    pub field: String,
    /// File name the value was read from, without its folder.
    pub file: String,
    /// The setting's name inside that file.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    pub kind: BslProvenanceKind,
}

/// What galvo setup recorded when it filled a profile from the machine's own
/// saved settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BslImportRecord {
    pub schema_version: u32,
    /// RFC 3339 time of the import.
    pub imported_at: String,
    #[serde(default)]
    pub provenance: Vec<BslFieldProvenance>,
    /// Profile fields setup looked for and did not find.
    #[serde(default)]
    pub unresolved: Vec<String>,
}

/// The nominal focus distance reported alongside one camera height table.
/// It is neither a lift coordinate nor a measured per-source camera reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BslFocusDistance {
    pub mm: f64,
    pub table_sha256: String,
}

/// Allowed range for the completion output pulse duration, in milliseconds.
pub const GALVO_IO_DONE_PULSE_MS_RANGE: std::ops::RangeInclusive<u32> = 50..=10_000;

/// External digital IO pin configuration for galvo controllers (JCZ LMC and BSL).
///
/// Bit indices are zero-based (0..=15 on JCZ LMC, 0..=31 on BSL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoIoConfig {
    /// Input bit wired to a foot pedal or external start button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_input_bit: Option<u8>,
    /// True when `start_input_bit` asserts at logic high (1); false for active-low (0).
    pub start_active_high: bool,
    /// Require a full press-and-release pulse on `start_input_bit` before triggering.
    pub require_full_pulse: bool,
    /// Input bit wired to a hardware emergency stop switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_input_bit: Option<u8>,
    /// True when `stop_input_bit` asserts at logic high (1); false for active-low (0).
    pub stop_active_high: bool,
    /// Input bit wired to a safety door interlock (JCZ; BSL G3 keeps `cover_input_bit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub door_input_bit: Option<u8>,
    /// True when `door_input_bit` alarm asserts at logic high (1); false for active-low (0).
    pub door_active_high: bool,
    /// Output bit pulsed when a marking job finishes cleanly.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_output_bit: Option<u8>,
    /// True when `done_output_bit` pulses logic high (1); false for active-low (0).
    pub done_active_high: bool,
    /// Duration of the completion output pulse in milliseconds (50..=10000).
    pub done_pulse_ms: u32,
}

impl Default for GalvoIoConfig {
    fn default() -> Self {
        Self {
            start_input_bit: None,
            start_active_high: false,
            require_full_pulse: false,
            stop_input_bit: None,
            stop_active_high: false,
            door_input_bit: None,
            door_active_high: false,
            done_output_bit: None,
            done_active_high: true,
            done_pulse_ms: 500,
        }
    }
}

impl GalvoIoConfig {
    /// Mecpow X1 returns the fan and aiming dot to standby on this pulse.
    pub fn mecpow_x1() -> Self {
        Self {
            done_output_bit: Some(0),
            done_active_high: true,
            done_pulse_ms: 50,
            ..Self::default()
        }
    }
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn has_any_pin(&self) -> bool {
        self.start_input_bit.is_some()
            || self.stop_input_bit.is_some()
            || self.door_input_bit.is_some()
            || self.done_output_bit.is_some()
    }

    pub fn validate(&self) -> Result<(), GalvoSettingsError> {
        for bit in [
            self.start_input_bit,
            self.stop_input_bit,
            self.door_input_bit,
            self.done_output_bit,
        ]
        .into_iter()
        .flatten()
        {
            if bit >= 32 {
                return Err(GalvoSettingsError::InvalidIo {
                    reason: "IO pin bit indices must be between 0 and 31",
                });
            }
        }
        if !GALVO_IO_DONE_PULSE_MS_RANGE.contains(&self.done_pulse_ms) {
            return Err(GalvoSettingsError::InvalidIo {
                reason: "done output pulse duration must be between 50 and 10000 ms",
            });
        }
        let inputs = [
            self.start_input_bit,
            self.stop_input_bit,
            self.door_input_bit,
        ];
        for (i, a) in inputs.iter().enumerate() {
            let Some(a) = a else { continue };
            if inputs[i + 1..].iter().flatten().any(|b| b == a) {
                return Err(GalvoSettingsError::InvalidIo {
                    reason: "start, stop, and door inputs must use distinct pins",
                });
            }
        }
        Ok(())
    }
}

/// The preset of a BSL laser whose two sources are picked in a way that only
/// its own settings give, so it cannot run on standard values.
pub const TWO_SOURCE_BSL_PRESET: &str = "mecpow_x1_galvo";

/// Galvo part of a machine profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoProfileSettings {
    /// Size of the marking field. Workspace coordinates run from zero to this
    /// size on each axis and the field centre is where the mirrors rest.
    pub field_width_mm: f64,
    pub field_height_mm: f64,
    /// Exchange the two mirror axes.
    pub swap_xy: bool,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Zero-based input index from this machine's door configuration, for diagnostics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_input_bit: Option<u8>,
    /// Level that asserts the enabled door alarm on this input in the primary
    /// controller settings. Older profiles have no recorded alarm polarity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_alarm_high: Option<bool>,
    /// The owner turned the door check off, for work that does not fit under
    /// the cover. Jobs then start and run whatever the door input reads.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cover_check_disabled: bool,
    /// Zero-based extension axis assigned to Z by this laser's saved configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_z_axis_index: Option<u8>,
    /// Signed SDK pulse count for a verified 0.5 mm upward lift step on this profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_lift_half_mm_pulses: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_focus_distance: Option<BslFocusDistance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_source_selector: Option<BslSourceSelector>,
    pub sources: Vec<GalvoSource>,
    pub timing: GalvoTiming,
    /// Offset of the framing pointer from the marking beam.
    pub pointer_offset_x_mm: f64,
    pub pointer_offset_y_mm: f64,
    /// Per-axis framing pointer scale percentage around field center (default 100%).
    #[serde(
        default = "default_pointer_scale_pct",
        skip_serializing_if = "is_default_pointer_scale_pct"
    )]
    pub pointer_scale_x_pct: f64,
    #[serde(
        default = "default_pointer_scale_pct",
        skip_serializing_if = "is_default_pointer_scale_pct"
    )]
    pub pointer_scale_y_pct: f64,
    /// JCZ output port bit used for the visible framing pointer (1..=15; default 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer_port_bit: Option<u8>,
    /// JCZ fiber master oscillator opening delay in microseconds (default 8000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_mo_delay_us: Option<u32>,
    /// JCZ standby tickle frequency in kHz (None uses board init default, 5 kHz).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standby_frequency_khz: Option<f64>,
    /// JCZ standby tickle pulse width in microseconds (None uses board init default, 2 us).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standby_pulse_width_us: Option<f64>,
    /// JCZ first-pulse-killer timing in microseconds (None uses board init default, 200 us).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_pulse_killer_us: Option<u32>,
    /// JCZ fiber mode: close the master oscillator while paused as well as idle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mo_only_when_running: bool,
    /// Path of the lens correction file on this computer, when the user
    /// chose one. The file itself is never copied into a profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correction_file: Option<String>,
    /// This laser's lens settings file on this computer, written by galvo setup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_area_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g3_import: Option<BslImportRecord>,
    /// The owner said this laser is not a Gweike G3. It has the same board,
    /// but the project has run a Gweike G3 only, so it does not count as Supported.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub other_bsl_machine: bool,
    /// This lift has no verified relative movement protocol. Preserve the
    /// restriction when the profile is renamed or its wiring is edited.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub relative_lift_blocked: bool,
    /// Distance from the scan head's mirrors down to the surface in focus,
    /// used by cylinder correction. `None` uses an estimate from the field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror_distance_mm: Option<f64>,
    /// External digital IO trigger and interlock configuration.
    #[serde(default, skip_serializing_if = "GalvoIoConfig::is_default")]
    pub io: GalvoIoConfig,
    /// Optional generic motorized Z-axis configuration for JCZ and non-G3 BSL
    /// galvo heads. Unset/default on Gweike G3, which uses its calibrated lift.
    #[serde(default, skip_serializing_if = "GalvoZAxisConfig::is_default")]
    pub z_axis: GalvoZAxisConfig,
    /// Saved F-Theta lens configurations for 1-click switching inside one
    /// machine profile. Empty on legacy profiles and omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lens_slots: Vec<GalvoLensSlot>,
    /// Identifier of the currently active slot in `lens_slots`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_lens_slot_id: Option<String>,
}

/// Allowed field width/height range for a galvo lens slot, in millimetres.
pub const GALVO_LENS_FIELD_MM_RANGE: std::ops::RangeInclusive<f64> = 10.0..=1000.0;

fn default_lens_pointer_offset_mm() -> [f64; 2] {
    [0.0, 0.0]
}

fn default_lens_pointer_scale_pct() -> [f64; 2] {
    [DEFAULT_POINTER_SCALE_PCT, DEFAULT_POINTER_SCALE_PCT]
}

/// One F-Theta lens configuration saved inside a galvo machine profile.
///
/// Switching slots swaps the live field size, mirror orientation, lens
/// correction path, mirror distance, and framing pointer calibration in one
/// step without duplicating the entire machine profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoLensSlot {
    /// Unique, non-empty identifier for this lens slot.
    pub id: String,
    /// Display name (for example `"110 mm F-Theta"`).
    pub name: String,
    /// Optional nominal focal length in millimetres (for example `110.0`, `175.0`, `300.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<f64>,
    /// Marking field width in millimetres (`10.0..=1000.0`).
    pub field_width_mm: f64,
    /// Marking field height in millimetres (`10.0..=1000.0`).
    pub field_height_mm: f64,
    /// Exchange X and Y mirror axes for this lens.
    pub swap_xy: bool,
    /// Invert X mirror axis for this lens.
    pub flip_x: bool,
    /// Invert Y mirror axis for this lens.
    pub flip_y: bool,
    /// Optional JCZ `.cor` correction file path for this lens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cor_file_path: Option<String>,
    /// Optional BSL lens/area profile path for this lens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bsl_area_profile: Option<String>,
    /// Optional mirror-to-surface distance in millimetres for cylinder correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_distance_mm: Option<f64>,
    /// Framing pointer offset `[x, y]` in millimetres (default `[0.0, 0.0]`).
    #[serde(default = "default_lens_pointer_offset_mm")]
    pub pointer_offset_mm: [f64; 2],
    /// Framing pointer scale `[x, y]` in percent (default `[100.0, 100.0]`).
    #[serde(default = "default_lens_pointer_scale_pct")]
    pub pointer_scale_pct: [f64; 2],
}

impl Default for GalvoLensSlot {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            focal_length_mm: None,
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
            cor_file_path: None,
            bsl_area_profile: None,
            mirror_distance_mm: None,
            pointer_offset_mm: default_lens_pointer_offset_mm(),
            pointer_scale_pct: default_lens_pointer_scale_pct(),
        }
    }
}

impl GalvoLensSlot {
    /// Validate bounds and required identifiers for one lens slot.
    pub fn validate(&self) -> Result<(), GalvoSettingsError> {
        let id = self.id.trim();
        let invalid = |reason: &'static str| GalvoSettingsError::InvalidLensSlot {
            id: id.to_owned(),
            reason,
        };
        if id.is_empty() {
            return Err(invalid("the lens slot identifier cannot be empty"));
        }
        if self.name.trim().is_empty() {
            return Err(invalid("the lens slot name cannot be empty"));
        }
        if let Some(focal_mm) = self.focal_length_mm
            && !(focal_mm.is_finite() && focal_mm > 0.0)
        {
            return Err(invalid(
                "the focal length must be a positive finite number of millimetres",
            ));
        }
        if !(self.field_width_mm.is_finite()
            && GALVO_LENS_FIELD_MM_RANGE.contains(&self.field_width_mm))
        {
            return Err(invalid("the field width must be between 10 and 1000 mm"));
        }
        if !(self.field_height_mm.is_finite()
            && GALVO_LENS_FIELD_MM_RANGE.contains(&self.field_height_mm))
        {
            return Err(invalid("the field height must be between 10 and 1000 mm"));
        }
        if let Some(mirror_mm) = self.mirror_distance_mm
            && !(mirror_mm.is_finite() && MIRROR_DISTANCE_RANGE_MM.contains(&mirror_mm))
        {
            return Err(invalid(
                "the mirror distance must be between 50 and 2000 mm",
            ));
        }
        if !self
            .pointer_offset_mm
            .iter()
            .all(|v| v.is_finite() && (-POINTER_OFFSET_MAX_MM..=POINTER_OFFSET_MAX_MM).contains(v))
        {
            return Err(invalid(
                "the framing pointer offset must be within ±25 mm on each axis",
            ));
        }
        if !self
            .pointer_scale_pct
            .iter()
            .all(|v| v.is_finite() && POINTER_SCALE_PCT_RANGE.contains(v))
        {
            return Err(invalid(
                "the framing pointer scale must be between 50% and 150%",
            ));
        }
        Ok(())
    }
}

/// Strict maximum downward Z travel per job on generic BSL galvo cards (`03 a0`
/// downward-only stepping), in millimetres.
pub const BSL_Z_MAX_DOWN_MM: f64 = 20.0;
pub const GALVO_Z_DEFAULT_STEPS_PER_MM: f64 = 800.0;
pub const GALVO_Z_DEFAULT_MAX_TRAVEL_MM: f64 = 20.0;
pub const GALVO_Z_MAX_TRAVEL_LIMIT_MM: f64 = 200.0;

/// Generic motorized Z-axis settings for JCZ LMC and non-G3 BSL galvo heads.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoZAxisConfig {
    pub enabled: bool,
    pub steps_per_mm: f64,
    pub reverse: bool,
    pub max_travel_mm: f64,
}

impl Default for GalvoZAxisConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            steps_per_mm: GALVO_Z_DEFAULT_STEPS_PER_MM,
            reverse: false,
            max_travel_mm: GALVO_Z_DEFAULT_MAX_TRAVEL_MM,
        }
    }
}

impl GalvoZAxisConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), GalvoSettingsError> {
        if !(self.steps_per_mm.is_finite()
            && self.steps_per_mm > 0.0
            && self.steps_per_mm <= 100_000.0)
        {
            return Err(GalvoSettingsError::InvalidZAxis {
                field: "steps_per_mm",
            });
        }
        if !(self.max_travel_mm.is_finite()
            && self.max_travel_mm > 0.0
            && self.max_travel_mm <= GALVO_Z_MAX_TRAVEL_LIMIT_MM)
        {
            return Err(GalvoSettingsError::InvalidZAxis {
                field: "max_travel_mm",
            });
        }
        Ok(())
    }
}

/// A starting value for the mirror distance of a lens with this field, kept
/// inside the allowed range. Rough: an entered measurement replaces it.
pub fn estimated_mirror_distance_mm(field_width_mm: f64, field_height_mm: f64) -> f64 {
    (2.4 * field_width_mm.max(field_height_mm)).clamp(
        *MIRROR_DISTANCE_RANGE_MM.start(),
        *MIRROR_DISTANCE_RANGE_MM.end(),
    )
}

/// Default framing pointer scale percentage (100% = unscaled).
pub const DEFAULT_POINTER_SCALE_PCT: f64 = 100.0;
/// Allowed framing pointer scale range in percent.
pub const POINTER_SCALE_PCT_RANGE: std::ops::RangeInclusive<f64> = 50.0..=150.0;
/// Maximum allowed framing pointer offset per axis in millimetres.
pub const POINTER_OFFSET_MAX_MM: f64 = 25.0;
/// Maximum allowed JCZ open master oscillator delay in microseconds.
pub const JCZ_OPEN_MO_DELAY_MAX_US: u32 = 100_000;
/// Allowed JCZ standby tickle frequency range in kHz.
pub const JCZ_STANDBY_FREQ_KHZ_RANGE: std::ops::RangeInclusive<f64> = 0.1..=200.0;
/// Allowed JCZ standby tickle pulse width range in microseconds.
pub const JCZ_STANDBY_PULSE_US_RANGE: std::ops::RangeInclusive<f64> = 0.0..=500.0;
/// Maximum allowed JCZ first-pulse-killer timing in microseconds.
pub const JCZ_FPK_MAX_US: u32 = 10_000;

fn default_pointer_scale_pct() -> f64 {
    DEFAULT_POINTER_SCALE_PCT
}

fn is_default_pointer_scale_pct(value: &f64) -> bool {
    *value == DEFAULT_POINTER_SCALE_PCT
}

/// Smallest and largest mirror distance a profile may hold, in millimetres.
pub const MIRROR_DISTANCE_RANGE_MM: std::ops::RangeInclusive<f64> = 50.0..=2000.0;
/// Smallest and largest object diameter for cylinder correction, in millimetres.
pub const CYLINDER_DIAMETER_RANGE_MM: std::ops::RangeInclusive<f64> = 3.0..=2000.0;

/// The axis of the artwork that wraps around the object.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CylinderAxis {
    #[default]
    X,
    Y,
}

/// Marking flat artwork on a round object that stays still under a galvo
/// lens: the mirror path is bent so distances in the artwork match distances
/// measured around the surface. Saved with the project.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CylinderCorrection {
    pub enabled: bool,
    pub diameter_mm: f64,
    /// The artwork axis the surface curves along.
    pub axis: CylinderAxis,
    /// Marking the inside of a ring instead of the outside of a round object.
    pub concave: bool,
}

impl Default for CylinderCorrection {
    fn default() -> Self {
        Self {
            enabled: false,
            diameter_mm: 75.0,
            axis: CylinderAxis::X,
            concave: false,
        }
    }
}

impl CylinderCorrection {
    /// Whether the diameter can be used. Checked whether or not the
    /// correction is switched on, so a saved value is always a usable one.
    pub fn validate(&self) -> Result<(), String> {
        if self.diameter_mm.is_finite() && CYLINDER_DIAMETER_RANGE_MM.contains(&self.diameter_mm) {
            Ok(())
        } else {
            Err(CYLINDER_DIAMETER_INVALID.to_string())
        }
    }
}

pub const CYLINDER_DIAMETER_INVALID: &str = "[cylinder_diameter_invalid] The object diameter for cylinder correction must be between 3 and 2000 mm.";

impl Default for GalvoProfileSettings {
    fn default() -> Self {
        Self {
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
            cover_input_bit: None,
            cover_alarm_high: None,
            cover_check_disabled: false,
            g3_z_axis_index: None,
            g3_lift_half_mm_pulses: None,
            g3_focus_distance: None,
            g3_source_selector: None,
            sources: Vec::new(),
            timing: GalvoTiming::default(),
            pointer_offset_x_mm: 0.0,
            pointer_offset_y_mm: 0.0,
            pointer_scale_x_pct: DEFAULT_POINTER_SCALE_PCT,
            pointer_scale_y_pct: DEFAULT_POINTER_SCALE_PCT,
            pointer_port_bit: None,
            open_mo_delay_us: None,
            standby_frequency_khz: None,
            standby_pulse_width_us: None,
            first_pulse_killer_us: None,
            mo_only_when_running: false,
            correction_file: None,
            g3_area_profile: None,
            g3_import: None,
            other_bsl_machine: false,
            relative_lift_blocked: false,
            mirror_distance_mm: None,
            io: GalvoIoConfig::default(),
            z_axis: GalvoZAxisConfig::default(),
            lens_slots: Vec::new(),
            active_lens_slot_id: None,
        }
    }
}

impl GalvoProfileSettings {
    /// Whether this is a laser with a BSL board other than a Gweike G3. It
    /// takes the same commands, but its lists also have to switch its source
    /// on and its red pointer on or off.
    pub fn is_other_bsl_laser(&self) -> bool {
        self.other_bsl_machine
            || self.sources.iter().any(|source| {
                matches!(source.kind, GalvoSourceKind::Uv | GalvoSourceKind::Co2)
                    || source
                        .g3_laser_mode
                        .is_some_and(|mode| !matches!(mode, 0 | 3))
            })
    }

    /// Whether a BSL laser's own settings were never read and it can run on
    /// standard values instead. How a laser with two sources picks one of
    /// them is in its own settings only.
    pub fn may_use_standard_bsl_values(&self) -> bool {
        self.other_bsl_machine
            && self.g3_import.is_none()
            && self.g3_area_profile.is_none()
            && self.sources.len() == 1
    }

    /// Whether it does: its source has been given those values.
    pub fn uses_standard_bsl_values(&self) -> bool {
        self.may_use_standard_bsl_values() && self.sources[0].g3_laser_mode.is_some()
    }

    /// Whether a JCZ fiber source supports arbitrary integer nanosecond Q-pulse
    /// widths validated against the repetition period.
    pub fn is_jcz_mopa_source(&self, source: &GalvoSource) -> bool {
        self.g3_import.is_none()
            && !self.other_bsl_machine
            && source.kind == GalvoSourceKind::Fiber
            && source.g3_laser_mode.is_none()
            && (source.adjustable_pulse_width
                || source.pulse_widths_ns.as_slice() == JCZ_MOPA_PRESET_WIDTHS_NS)
    }

    /// Imported adjustable G3 MOPA pens and JCZ MOPA fiber sources accept
    /// arbitrary validated integer nanosecond widths. Other machines and
    /// fixed-width sources retain their discrete selection rules.
    pub fn numeric_mopa_width(&self, source: &GalvoSource) -> bool {
        let g3_mopa = self.g3_import.is_some()
            && !self.other_bsl_machine
            && source.kind == GalvoSourceKind::Fiber
            && source.g3_laser_mode == Some(3)
            && source.g3_pen_pulses.is_some()
            && source.pulse_widths_ns.len() > 1;
        g3_mopa || self.is_jcz_mopa_source(source)
    }

    /// The G3 stainless color sample uses 5 ns. Extend only the generated
    /// MOPA list. Its first element remains the default for existing jobs.
    pub fn include_g3_color_pulse(&mut self) {
        let Some(import) = &mut self.g3_import else {
            return;
        };
        if self.other_bsl_machine {
            return;
        }
        for source in &mut self.sources {
            if source.kind == GalvoSourceKind::Fiber
                && source.g3_laser_mode == Some(3)
                && let Some(pen) = source.g3_pen_pulses
                && source.pulse_widths_ns == GalvoSource::bsl_pen_widths(pen.mopa_width_ns)
                && !source.pulse_widths_ns.contains(&5)
            {
                source.pulse_widths_ns.push(5);
                import.provenance.push(BslFieldProvenance {
                    field: format!("sources.{}.pulse_widths_ns", source.id),
                    file: "G3 stainless steel color sample".into(),
                    key: "Q-Pulse 5.00".into(),
                    units: Some("ns".into()),
                    kind: BslProvenanceKind::Copied,
                });
            }
        }
    }

    /// The mirror distance to plan with: the saved one, or an estimate from
    /// the lens field (2.4 times its longer side) when none was entered.
    pub fn mirror_distance_or_estimate_mm(&self) -> f64 {
        self.mirror_distance_mm.unwrap_or_else(|| {
            estimated_mirror_distance_mm(self.field_width_mm, self.field_height_mm)
        })
    }

    pub fn source(&self, id: &str) -> Option<(usize, &GalvoSource)> {
        self.sources
            .iter()
            .enumerate()
            .find(|(_, source)| source.id == id)
    }

    /// Return the currently active lens slot, if configured and present.
    pub fn active_lens_slot(&self) -> Option<&GalvoLensSlot> {
        let active_id = self.active_lens_slot_id.as_deref()?;
        self.lens_slots.iter().find(|slot| slot.id == active_id)
    }

    /// Copy the live lens-dependent fields from this galvo configuration into
    /// `slot`, preserving the slot's `id`, `name`, and `focal_length_mm`.
    pub fn snapshot_live_into_slot(&self, slot: &mut GalvoLensSlot) {
        slot.field_width_mm = self.field_width_mm;
        slot.field_height_mm = self.field_height_mm;
        slot.swap_xy = self.swap_xy;
        slot.flip_x = self.flip_x;
        slot.flip_y = self.flip_y;
        slot.cor_file_path = self.correction_file.clone();
        slot.bsl_area_profile = self.g3_area_profile.clone();
        slot.mirror_distance_mm = self.mirror_distance_mm;
        slot.pointer_offset_mm = [self.pointer_offset_x_mm, self.pointer_offset_y_mm];
        slot.pointer_scale_pct = [self.pointer_scale_x_pct, self.pointer_scale_y_pct];
    }

    /// Apply `slot`'s field size, mirror orientation, correction paths, mirror
    /// distance, and framing pointer calibration onto this live galvo config.
    pub fn apply_lens_slot(&mut self, slot: &GalvoLensSlot) {
        self.field_width_mm = slot.field_width_mm;
        self.field_height_mm = slot.field_height_mm;
        self.swap_xy = slot.swap_xy;
        self.flip_x = slot.flip_x;
        self.flip_y = slot.flip_y;
        self.correction_file = slot.cor_file_path.clone();
        self.g3_area_profile = slot.bsl_area_profile.clone();
        self.mirror_distance_mm = slot.mirror_distance_mm;
        self.pointer_offset_x_mm = slot.pointer_offset_mm[0];
        self.pointer_offset_y_mm = slot.pointer_offset_mm[1];
        self.pointer_scale_x_pct = slot.pointer_scale_pct[0];
        self.pointer_scale_y_pct = slot.pointer_scale_pct[1];
    }

    /// Check that the settings describe a usable machine. Nothing is adjusted:
    /// a value that is out of range is an error for the caller to report.
    pub fn validate(&self) -> Result<(), GalvoSettingsError> {
        if self.cover_input_bit.is_some_and(|bit| bit >= 32)
            || (self.cover_alarm_high.is_some() && self.cover_input_bit.is_none())
        {
            return Err(GalvoSettingsError::InvalidCoverInput);
        }
        if self.g3_z_axis_index.is_some_and(|index| index > 1) {
            return Err(GalvoSettingsError::InvalidZAxisIndex);
        }
        if self.g3_lift_half_mm_pulses.is_some_and(|step| {
            self.g3_z_axis_index.is_none() || !(1..=6400).contains(&step.unsigned_abs())
        }) {
            return Err(GalvoSettingsError::InvalidLiftStep);
        }
        if self
            .g3_source_selector
            .is_some_and(|selector| selector.output_bit >= 32)
        {
            return Err(GalvoSettingsError::InvalidSourceOutput);
        }
        if self
            .g3_source_selector
            .is_some_and(|selector| self.io.done_output_bit == Some(selector.output_bit))
        {
            return Err(GalvoSettingsError::InvalidIo {
                reason: "The source selector and completion output must use separate pins.",
            });
        }
        for (value, axis) in [
            (self.field_width_mm, "width"),
            (self.field_height_mm, "height"),
        ] {
            if !(value.is_finite() && value > 0.0) {
                return Err(GalvoSettingsError::InvalidField { axis });
            }
        }
        if self
            .mirror_distance_mm
            .is_some_and(|mm| !(mm.is_finite() && MIRROR_DISTANCE_RANGE_MM.contains(&mm)))
        {
            return Err(GalvoSettingsError::InvalidMirrorDistance);
        }
        self.z_axis.validate()?;
        for value in [self.pointer_offset_x_mm, self.pointer_offset_y_mm] {
            if !value.is_finite() {
                return Err(GalvoSettingsError::InvalidPointerOffset);
            }
        }
        for value in [self.pointer_scale_x_pct, self.pointer_scale_y_pct] {
            if !(value.is_finite() && POINTER_SCALE_PCT_RANGE.contains(&value)) {
                return Err(GalvoSettingsError::InvalidPointerScale);
            }
        }
        if self
            .pointer_port_bit
            .is_some_and(|bit| !(1..=15).contains(&bit))
        {
            return Err(GalvoSettingsError::InvalidPointerPortBit);
        }
        if self
            .open_mo_delay_us
            .is_some_and(|delay| delay > JCZ_OPEN_MO_DELAY_MAX_US)
        {
            return Err(GalvoSettingsError::InvalidHardwareParam {
                field: "open_mo_delay_us",
            });
        }
        if self
            .standby_frequency_khz
            .is_some_and(|khz| !(khz.is_finite() && JCZ_STANDBY_FREQ_KHZ_RANGE.contains(&khz)))
        {
            return Err(GalvoSettingsError::InvalidHardwareParam {
                field: "standby_frequency_khz",
            });
        }
        if let Some(us) = self.standby_pulse_width_us {
            let freq_khz = self.standby_frequency_khz.unwrap_or(5.0);
            if !(us.is_finite()
                && JCZ_STANDBY_PULSE_US_RANGE.contains(&us)
                && us < 1_000.0 / freq_khz)
            {
                return Err(GalvoSettingsError::InvalidHardwareParam {
                    field: "standby_pulse_width_us",
                });
            }
        }
        if self
            .first_pulse_killer_us
            .is_some_and(|fpk| fpk > JCZ_FPK_MAX_US)
        {
            return Err(GalvoSettingsError::InvalidHardwareParam {
                field: "first_pulse_killer_us",
            });
        }
        self.timing.validate()?;
        self.io.validate()?;
        for (index, source) in self.sources.iter().enumerate() {
            let invalid = |reason: &'static str| GalvoSettingsError::InvalidSource {
                id: source.id.clone(),
                reason,
            };
            if source.id.trim().is_empty() {
                return Err(invalid("the source has no identifier"));
            }
            if self.sources[..index]
                .iter()
                .any(|earlier| earlier.id == source.id)
            {
                return Err(invalid("two sources share this identifier"));
            }
            if !(source.max_power_percent.is_finite()
                && source.max_power_percent > 0.0
                && source.max_power_percent <= 100.0)
            {
                return Err(invalid("maximum power must be above 0 and at most 100"));
            }
            if !(source.frequency_khz_min.is_finite()
                && source.frequency_khz_max.is_finite()
                && source.frequency_khz_min > 0.0
                && source.frequency_khz_min <= source.frequency_khz_max)
            {
                return Err(invalid("the frequency range is not valid"));
            }
            if !(source.default_frequency_khz >= source.frequency_khz_min
                && source.default_frequency_khz <= source.frequency_khz_max)
            {
                return Err(invalid("the default frequency is outside the range"));
            }
            if source.pulse_widths_ns.contains(&0) {
                return Err(invalid("a pulse width of zero is not valid"));
            }
            // Only a MOPA fiber has a MOPA width. The pens of a standard
            // fiber (saved with a type other than MOPA 3 or PWM 0) and of a
            // source that takes a pulse signal may save none.
            let no_mopa_width = source.kind != GalvoSourceKind::Fiber
                || source
                    .g3_laser_mode
                    .is_some_and(|mode| mode != 0 && mode != 3);
            if let Some(pen) = source.g3_pen_pulses
                && (!(0.021..=1365.0).contains(&pen.pulse_width_us)
                    || (pen.mopa_width_ns == 0 && !no_mopa_width))
            {
                return Err(invalid(
                    "the saved pen pulse widths are outside the SDK ranges",
                ));
            }
            if let Some(map) = &source.pwm_duty_map_percent
                && map.iter().any(|duty| !(0.0..=100.0).contains(duty))
            {
                return Err(invalid("PWM duty percentages must be between 0 and 100"));
            }
            if let Some(map) = &source.fiber_power_map_percent
                && map.iter().any(|power| !(0.0..=100.0).contains(power))
            {
                return Err(invalid("fiber power percentages must be between 0 and 100"));
            }
        }
        for (index, slot) in self.lens_slots.iter().enumerate() {
            slot.validate()?;
            if self.lens_slots[..index]
                .iter()
                .any(|earlier| earlier.id == slot.id)
            {
                return Err(GalvoSettingsError::InvalidLensSlot {
                    id: slot.id.clone(),
                    reason: "two lens slots share this identifier",
                });
            }
        }
        if let Some(active_id) = &self.active_lens_slot_id
            && !self.lens_slots.iter().any(|slot| &slot.id == active_id)
        {
            return Err(GalvoSettingsError::InvalidLensSlot {
                id: active_id.clone(),
                reason: "the active lens slot does not exist in lens_slots",
            });
        }
        Ok(())
    }
}

/// Galvo part of one cut entry on a layer. Every field is optional: an unset
/// field uses the chosen source's default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoEntrySettings {
    /// Which source marks this entry. Unset means the profile's first source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_khz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulse_width_ns: Option<u32>,
    /// Timing for this entry in place of the profile's timing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<GalvoTiming>,
    /// Wobble for Line entries. Unset means off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wobble: Option<GalvoWobble>,
    /// Seconds to wait, beam off and mirrors still, before this entry's
    /// first mark. Unset and 0 both mean no wait, and neither is written.
    #[serde(skip_serializing_if = "no_wait")]
    pub wait_before_s: Option<f64>,
    /// Seconds to wait after this entry's last mark.
    #[serde(skip_serializing_if = "no_wait")]
    pub wait_after_s: Option<f64>,
}

/// Longest wait before or after a sub-layer, in seconds.
pub const GALVO_WAIT_MAX_S: f64 = 60.0;

fn no_wait(wait: &Option<f64>) -> bool {
    wait.is_none_or(|seconds| seconds == 0.0)
}

impl GalvoEntrySettings {
    /// The waits before and after this entry, in seconds. Nothing is
    /// adjusted: a value outside 0 to [`GALVO_WAIT_MAX_S`] is an error for
    /// the caller to report.
    pub fn waits(&self) -> Result<(f64, f64), GalvoSettingsError> {
        let wait = |value: Option<f64>, field| {
            let seconds = value.unwrap_or(0.0);
            if (0.0..=GALVO_WAIT_MAX_S).contains(&seconds) {
                Ok(seconds)
            } else {
                Err(GalvoSettingsError::InvalidWait { field })
            }
        };
        Ok((
            wait(self.wait_before_s, "before")?,
            wait(self.wait_after_s, "after")?,
        ))
    }
}

/// Smallest and largest wobble circle diameter, in millimetres.
pub const GALVO_WOBBLE_DIAMETER_MM_RANGE: (f64, f64) = (0.01, 5.0);
/// Smallest and largest distance between wobble circle centres, in millimetres.
pub const GALVO_WOBBLE_STEP_MM_RANGE: (f64, f64) = (0.005, 5.0);

/// Wobble traces small overlapping circles along a vector path so the mark
/// is wider than the beam. The artwork is not changed: the circles are
/// generated when the toolpath is planned.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoWobble {
    pub enabled: bool,
    /// Diameter of each circle.
    pub diameter_mm: f64,
    /// Distance between successive circle centres along the path.
    pub step_mm: f64,
}

impl Default for GalvoWobble {
    fn default() -> Self {
        Self {
            enabled: false,
            diameter_mm: 0.2,
            step_mm: 0.05,
        }
    }
}

impl GalvoWobble {
    /// Check the values. Nothing is adjusted: a value that is out of range
    /// is an error for the caller to report.
    pub fn validate(&self) -> Result<(), GalvoSettingsError> {
        let inside = |value: f64, (min, max): (f64, f64)| value >= min && value <= max;
        if !inside(self.diameter_mm, GALVO_WOBBLE_DIAMETER_MM_RANGE) {
            return Err(GalvoSettingsError::InvalidWobble { field: "diameter" });
        }
        if !inside(self.step_mm, GALVO_WOBBLE_STEP_MM_RANGE) {
            return Err(GalvoSettingsError::InvalidWobble { field: "step" });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum GalvoSettingsError {
    #[error("the galvo field {axis} must be a positive number")]
    InvalidField { axis: &'static str },
    #[error("the pointer offset must be a number")]
    InvalidPointerOffset,
    #[error("the pointer scale must be between 50% and 150%")]
    InvalidPointerScale,
    #[error("the JCZ pointer port bit must be between 1 and 15")]
    InvalidPointerPortBit,
    #[error("galvo hardware parameter `{field}` is outside the allowed range")]
    InvalidHardwareParam { field: &'static str },
    #[error("the mirror distance must be between 50 and 2000 mm")]
    InvalidMirrorDistance,
    #[error("the galvo cover input bit must be between 0 and 31")]
    InvalidCoverInput,
    #[error("the Z axis index must be 0 or 1")]
    InvalidZAxisIndex,
    #[error("galvo Z-axis setting `{field}` is outside the allowed range")]
    InvalidZAxis { field: &'static str },
    #[error("a calibrated focus lift step requires a Z axis and 1 to 6400 signed pulses")]
    InvalidLiftStep,
    #[error("the source output bit must be between 0 and 31")]
    InvalidSourceOutput,
    #[error("galvo timing value `{field}` is not valid")]
    InvalidTiming { field: &'static str },
    #[error("the wobble {field} is outside the allowed range")]
    InvalidWobble { field: &'static str },
    #[error("the wait {field} the sub-layer must be between 0 and 60 seconds")]
    InvalidWait { field: &'static str },
    #[error("galvo source `{id}` is not valid: {reason}")]
    InvalidSource { id: String, reason: &'static str },
    #[error("galvo IO configuration is not valid: {reason}")]
    InvalidIo { reason: &'static str },
    #[error("galvo lens slot `{id}` is not valid: {reason}")]
    InvalidLensSlot { id: String, reason: &'static str },
}

/// Starting power for a layer added while a galvo board is connected. Low on
/// purpose: nothing is carried over from gantry habits.
pub const GALVO_NEW_LAYER_POWER_PERCENT: f64 = 10.0;
/// Starting speed for such a layer: 500 mm/s.
pub const GALVO_NEW_LAYER_SPEED_MM_MIN: f64 = 30_000.0;

/// Whether the one-time notice for an Experimental galvo driver was accepted
/// for one board.
///
/// Releases up to 0.2.47 also stored three further steps here (a pointer dry
/// run and a first-mark power limit). Those were removed. Their fields are
/// ignored when an older settings file is read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoFirstUseRecord {
    /// The user accepted the notice shown before the first connection.
    pub acknowledged: bool,
}

/// Notice records for every galvo board this computer has connected to, by an
/// opaque board key.
///
/// This is local state. It lives in the settings file in the operating
/// system's configuration folder, so it survives app updates. It does not
/// depend on the app version and no migration clears it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalvoFirstUseState {
    boards: std::collections::BTreeMap<String, GalvoFirstUseRecord>,
}

impl GalvoFirstUseState {
    pub fn is_empty(&self) -> bool {
        self.boards.is_empty()
    }

    /// The record for a board. A board that was never seen has accepted nothing.
    pub fn record(&self, board_key: &str) -> GalvoFirstUseRecord {
        self.boards.get(board_key).copied().unwrap_or_default()
    }

    pub fn set(&mut self, board_key: &str, record: GalvoFirstUseRecord) {
        if record == GalvoFirstUseRecord::default() {
            self.boards.remove(board_key);
        } else {
            self.boards.insert(board_key.to_owned(), record);
        }
    }

    /// Forget every board, so each one asks again.
    pub fn clear(&mut self) {
        self.boards.clear();
    }

    pub fn board_count(&self) -> usize {
        self.boards.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timing_saved_before_the_stroke_end_delay_reads_it_as_zero() {
        let saved = r#"{"jump_speed_mm_min":240000.0,"jump_delay_short_us":30,
            "jump_delay_long_us":450,"jump_delay_long_distance_mm":10.0,
            "laser_on_delay_us":70,"laser_off_delay_us":180,
            "mark_end_delay_us":300,"polygon_delay_us":250}"#;
        let timing: GalvoTiming = serde_json::from_str(saved).unwrap();
        assert_eq!(timing.stroke_end_delay_us, 0);
        assert_eq!(timing.mark_end_delay_us, 300);
        let again: GalvoTiming = serde_json::from_str(
            &serde_json::to_string(&GalvoTiming {
                stroke_end_delay_us: 500,
                ..timing
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(again.stroke_end_delay_us, 500);
    }

    #[test]
    fn fiber_frequency_limit_fits_the_saved_pulse_after_round_trip() {
        let mut source = GalvoSource {
            frequency_khz_max: 1000.,
            g3_pen_pulses: Some(BslPenPulseDefaults {
                pulse_width_us: 1.9,
                mopa_width_ns: 100,
            }),
            ..GalvoSource::default()
        };
        let limit = source.max_job_frequency_khz();
        assert!(1000. / limit >= 1.9);
        assert!(1000. / limit.next_up() < 1.9);
        source.frequency_khz_max = 500.;
        assert_eq!(source.max_job_frequency_khz(), 500.);
    }

    #[test]
    fn mopa_width_fits_both_requested_and_encoded_periods() {
        assert_eq!(bsl_fiber_period_ticks(4000.), 12);
        assert!(bsl_mopa_width_fits(249, 4000.));
        assert!(!bsl_mopa_width_fits(250, 4000.));
        // 3900 kHz rounds to 12 ticks, a shorter period than requested.
        assert!(!bsl_mopa_width_fits(251, 3900.));
        // 3700 kHz rounds up to 13 ticks. The requested period still applies.
        assert!(!bsl_mopa_width_fits(271, 3700.));
    }

    #[test]
    fn bsl_master_oscillator_timing_preserves_explicit_zero_and_requires_both_delays() {
        let legacy: GalvoSource = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.g3_mo_timing, None);
        assert!(
            serde_json::to_value(legacy)
                .unwrap()
                .get("g3_mo_timing")
                .is_none()
        );
        let input = serde_json::json!({"g3_mo_timing": {"open_us": 8000, "close_us": 0}});
        let source: GalvoSource = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(source).unwrap()["g3_mo_timing"],
            input["g3_mo_timing"]
        );
        for partial in [
            serde_json::json!({"open_us": 8000}),
            serde_json::json!({"close_us": 0}),
        ] {
            assert!(
                serde_json::from_value::<GalvoSource>(serde_json::json!({"g3_mo_timing": partial}))
                    .is_err()
            );
        }
    }

    fn with_zero_pen_width(mode: u32) -> GalvoProfileSettings {
        let mut settings = two_source_profile();
        settings.sources[0].g3_laser_mode = Some(mode);
        settings.sources[0].g3_pen_pulses = Some(BslPenPulseDefaults {
            pulse_width_us: 10.0,
            mopa_width_ns: 0,
        });
        settings
    }

    #[test]
    fn a_standard_fiber_may_save_a_zero_mopa_width() {
        with_zero_pen_width(5).validate().unwrap();
    }

    #[test]
    fn a_mopa_fiber_may_not() {
        assert!(with_zero_pen_width(3).validate().is_err());
    }

    fn mopa() -> GalvoSource {
        GalvoSource {
            id: "fiber".to_owned(),
            name: "MOPA fiber".to_owned(),
            kind: GalvoSourceKind::Fiber,
            max_power_percent: 100.0,
            frequency_khz_min: 1.0,
            frequency_khz_max: 4000.0,
            default_frequency_khz: 30.0,
            pulse_widths_ns: vec![10, 20, 100, 200],
            ..GalvoSource::default()
        }
    }

    fn two_source_profile() -> GalvoProfileSettings {
        GalvoProfileSettings {
            field_width_mm: 170.0,
            field_height_mm: 170.0,
            flip_y: true,
            sources: vec![
                mopa(),
                GalvoSource {
                    id: "diode".to_owned(),
                    name: "Blue diode".to_owned(),
                    kind: GalvoSourceKind::Diode,
                    ..GalvoSource::default()
                },
            ],
            ..GalvoProfileSettings::default()
        }
    }

    #[test]
    fn a_profile_saved_with_a_library_folder_still_loads_and_forgets_it() {
        let saved =
            r#"{"g3_area_profile":"/data/g3/one/area.json","g3_library_dir":"C:\\library"}"#;
        let profile: GalvoProfileSettings = serde_json::from_str(saved).unwrap();
        assert_eq!(
            profile.g3_area_profile.as_deref(),
            Some("/data/g3/one/area.json")
        );
        let json = serde_json::to_string(&profile).unwrap();
        assert!(!json.contains("library"), "{json}");
    }

    #[test]
    fn bsl_setup_fields_round_trip_and_are_absent_by_default() {
        let json = serde_json::to_string(&GalvoProfileSettings::default()).unwrap();
        for key in ["g3_area_profile", "g3_import"] {
            assert!(!json.contains(key), "{key} is written only when set");
        }
        let profile = GalvoProfileSettings {
            g3_area_profile: Some("/data/g3/one/area.json".to_owned()),
            g3_import: Some(BslImportRecord {
                schema_version: 1,
                imported_at: "2026-12-09T10:00:00Z".to_owned(),
                provenance: vec![BslFieldProvenance {
                    field: "g3_lift_half_mm_pulses".to_owned(),
                    file: "made-up.cfg".to_owned(),
                    key: "lift.step".to_owned(),
                    units: Some("pulses".to_owned()),
                    kind: BslProvenanceKind::Derived,
                }],
                unresolved: vec!["sources.diode.frequency_khz_max".to_owned()],
            }),
            ..GalvoProfileSettings::default()
        };
        let json = serde_json::to_string(&profile).unwrap();
        assert!(json.contains("\"kind\":\"derived\""));
        assert_eq!(
            serde_json::from_str::<GalvoProfileSettings>(&json).unwrap(),
            profile
        );
    }

    #[test]
    fn galvo_settings_round_trip() {
        let profile = two_source_profile();
        let json = serde_json::to_string(&profile).unwrap();
        assert_eq!(
            serde_json::from_str::<GalvoProfileSettings>(&json).unwrap(),
            profile
        );
        assert!(json.contains("\"kind\":\"diode\""));

        let entry = GalvoEntrySettings {
            wait_after_s: None,
            wait_before_s: None,
            source_id: Some("diode".to_owned()),
            frequency_khz: Some(45.0),
            pulse_width_ns: Some(100),
            timing: Some(GalvoTiming {
                laser_on_delay_us: -50,
                ..GalvoTiming::default()
            }),
            wobble: Some(GalvoWobble {
                enabled: true,
                diameter_mm: 0.3,
                step_mm: 0.04,
            }),
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert_eq!(
            serde_json::from_str::<GalvoEntrySettings>(&json).unwrap(),
            entry
        );
    }

    #[test]
    fn partial_galvo_settings_load_with_defaults() {
        let profile: GalvoProfileSettings =
            serde_json::from_str(r#"{"field_width_mm":70.0,"sources":[{"id":"uv","kind":"uv"}]}"#)
                .unwrap();
        assert_eq!(profile.field_width_mm, 70.0);
        assert_eq!(profile.field_height_mm, 110.0);
        assert_eq!(profile.timing, GalvoTiming::default());
        assert_eq!(profile.sources[0].kind, GalvoSourceKind::Uv);
        assert_eq!(profile.sources[0].default_frequency_khz, 30.0);

        let timing: GalvoTiming = serde_json::from_str(r#"{"polygon_delay_us":40}"#).unwrap();
        assert_eq!(timing.polygon_delay_us, 40);
        assert_eq!(timing.jump_speed_mm_min, 120_000.0);

        let entry: GalvoEntrySettings = serde_json::from_str("{}").unwrap();
        assert_eq!(entry, GalvoEntrySettings::default());
        assert_eq!(serde_json::to_string(&entry).unwrap(), "{}");
    }

    #[test]
    fn wobble_is_off_and_unwritten_unless_set_and_partial_values_take_defaults() {
        let old: GalvoEntrySettings =
            serde_json::from_str(r#"{"source_id":"fiber","frequency_khz":45.0}"#).unwrap();
        assert_eq!(old.wobble, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("wobble"));
        let partial: GalvoEntrySettings =
            serde_json::from_str(r#"{"wobble":{"enabled":true}}"#).unwrap();
        assert_eq!(
            partial.wobble,
            Some(GalvoWobble {
                enabled: true,
                diameter_mm: 0.2,
                step_mm: 0.05,
            })
        );
        assert!(!GalvoWobble::default().enabled);
    }

    #[test]
    fn wobble_values_outside_the_range_are_reported_not_adjusted() {
        assert_eq!(GalvoWobble::default().validate(), Ok(()));
        for diameter_mm in [0.0, 0.009, 5.01, -1.0, f64::NAN, f64::INFINITY] {
            let wobble = GalvoWobble {
                diameter_mm,
                ..GalvoWobble::default()
            };
            assert_eq!(
                wobble.validate(),
                Err(GalvoSettingsError::InvalidWobble { field: "diameter" })
            );
        }
        for step_mm in [0.0, 0.004, 5.01, f64::NAN] {
            let wobble = GalvoWobble {
                step_mm,
                ..GalvoWobble::default()
            };
            assert_eq!(
                wobble.validate(),
                Err(GalvoSettingsError::InvalidWobble { field: "step" })
            );
        }
    }

    #[test]
    fn waits_default_to_none_are_not_written_and_load_from_older_files() {
        let untouched = GalvoEntrySettings::default();
        assert_eq!(untouched.waits(), Ok((0.0, 0.0)));
        assert_eq!(serde_json::to_string(&untouched).unwrap(), "{}");
        // A wait of zero is the same as no wait and is not written either.
        let zero = GalvoEntrySettings {
            wait_before_s: Some(0.0),
            wait_after_s: Some(0.0),
            ..Default::default()
        };
        assert_eq!(serde_json::to_string(&zero).unwrap(), "{}");
        let older: GalvoEntrySettings = serde_json::from_str(r#"{"frequency_khz":30.0}"#).unwrap();
        assert_eq!((older.wait_before_s, older.wait_after_s), (None, None));
        let set = GalvoEntrySettings {
            wait_before_s: Some(2.5),
            wait_after_s: Some(60.0),
            ..Default::default()
        };
        let json = serde_json::to_string(&set).unwrap();
        assert_eq!(json, r#"{"wait_before_s":2.5,"wait_after_s":60.0}"#);
        let back: GalvoEntrySettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.waits(), Ok((2.5, 60.0)));
    }

    #[test]
    fn waits_outside_the_range_are_reported_not_adjusted() {
        for seconds in [-0.1, 60.01, f64::NAN, f64::INFINITY] {
            let before = GalvoEntrySettings {
                wait_before_s: Some(seconds),
                ..Default::default()
            };
            assert_eq!(
                before.waits(),
                Err(GalvoSettingsError::InvalidWait { field: "before" })
            );
            let after = GalvoEntrySettings {
                wait_after_s: Some(seconds),
                ..Default::default()
            };
            assert_eq!(
                after.waits(),
                Err(GalvoSettingsError::InvalidWait { field: "after" })
            );
        }
    }

    #[test]
    fn jump_delay_is_short_up_to_the_threshold_and_long_past_it() {
        let timing = GalvoTiming::default();
        assert_eq!(timing.jump_delay_us(0.0), 8);
        assert_eq!(timing.jump_delay_us(10.0), 8);
        assert_eq!(timing.jump_delay_us(10.001), 200);
        assert_eq!(timing.jump_delay_us(-500.0), 200);
        // A distance that is not a number never selects the long delay by
        // accident; callers reject such coordinates before this point.
        assert_eq!(timing.jump_delay_us(f64::NAN), 8);
        let always_long = GalvoTiming {
            jump_delay_long_distance_mm: 0.0,
            ..timing
        };
        assert_eq!(always_long.jump_delay_us(0.001), 200);
    }

    #[test]
    fn valid_profiles_pass_and_sources_are_found_by_id() {
        let profile = two_source_profile();
        assert_eq!(profile.validate(), Ok(()));
        assert_eq!(profile.source("diode").map(|(index, _)| index), Some(1));
        assert!(profile.source("co2").is_none());
        // A profile with no sources is a valid description. Building a job
        // from it is refused later, where the job is known.
        assert_eq!(GalvoProfileSettings::default().validate(), Ok(()));
    }

    #[test]
    fn invalid_profiles_are_reported_not_adjusted() {
        let mut profile = two_source_profile();
        for index in [0, 1] {
            profile.g3_z_axis_index = Some(index);
            assert_eq!(profile.validate(), Ok(()));
        }
        profile.g3_z_axis_index = Some(2);
        assert_eq!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidZAxisIndex)
        );
        profile.g3_z_axis_index = None;
        for bit in [0, 7, 31] {
            profile.cover_input_bit = Some(bit);
            assert_eq!(profile.validate(), Ok(()));
        }
        profile.cover_input_bit = Some(32);
        assert_eq!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidCoverInput)
        );

        let mut profile = two_source_profile();
        profile.g3_source_selector = Some(BslSourceSelector {
            output_bit: 32,
            active_high: false,
        });
        assert_eq!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidSourceOutput)
        );

        let mut profile = two_source_profile();
        profile.field_width_mm = 0.0;
        assert_eq!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidField { axis: "width" })
        );

        let mut profile = two_source_profile();
        profile.field_height_mm = f64::NAN;
        assert_eq!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidField { axis: "height" })
        );

        let mut profile = two_source_profile();
        profile.timing.jump_speed_mm_min = 0.0;
        assert!(matches!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidTiming {
                field: "jump_speed_mm_min"
            })
        ));

        type Change = fn(&mut GalvoSource);
        let mut profile = two_source_profile();
        profile.timing.jump_delay_long_distance_mm = -1.0;
        assert!(matches!(
            profile.validate(),
            Err(GalvoSettingsError::InvalidTiming {
                field: "jump_delay_long_distance_mm"
            })
        ));

        let cases: [(Change, &str); 8] = [
            (|source| source.id = " ".to_owned(), "no identifier"),
            (|source| source.id = "fiber".to_owned(), "share"),
            (|source| source.max_power_percent = 120.0, "maximum power"),
            (|source| source.frequency_khz_min = 500.0, "frequency range"),
            (
                |source| source.default_frequency_khz = f64::NAN,
                "default frequency",
            ),
            (|source| source.pulse_widths_ns = vec![0], "zero"),
            (
                |source| source.pwm_duty_map_percent = Some([100.01; 11]),
                "PWM duty percentages",
            ),
            (
                |source| source.fiber_power_map_percent = Some([-0.1; 11]),
                "fiber power percentages",
            ),
        ];
        for (change, expected) in cases {
            let mut profile = two_source_profile();
            change(&mut profile.sources[1]);
            let error = profile.validate().unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn cylinder_correction_is_absent_from_old_files_and_survives_a_round_trip() {
        // A profile saved before the mirror distance existed.
        let old: GalvoProfileSettings =
            serde_json::from_str(r#"{"field_width_mm":110.0,"field_height_mm":110.0}"#).unwrap();
        assert_eq!(old.mirror_distance_mm, None);
        assert_eq!(old.mirror_distance_or_estimate_mm(), 264.0);
        assert!(
            !serde_json::to_string(&old)
                .unwrap()
                .contains("mirror_distance")
        );
        let measured = GalvoProfileSettings {
            mirror_distance_mm: Some(310.0),
            ..old.clone()
        };
        assert_eq!(measured.mirror_distance_or_estimate_mm(), 310.0);
        let again: GalvoProfileSettings =
            serde_json::from_str(&serde_json::to_string(&measured).unwrap()).unwrap();
        assert_eq!(again.mirror_distance_mm, Some(310.0));
        for bad in [49.9, 2000.1, f64::NAN] {
            let profile = GalvoProfileSettings {
                mirror_distance_mm: Some(bad),
                ..old.clone()
            };
            assert_eq!(
                profile.validate(),
                Err(GalvoSettingsError::InvalidMirrorDistance)
            );
        }
        // The estimate stays inside what a profile may hold.
        assert_eq!(estimated_mirror_distance_mm(10.0, 10.0), 50.0);
        assert_eq!(estimated_mirror_distance_mm(900.0, 1200.0), 2000.0);

        // A project keeps what was set, and missing keys take the defaults.
        let saved: CylinderCorrection =
            serde_json::from_str(r#"{"enabled":true,"diameter_mm":20.0,"axis":"y"}"#).unwrap();
        assert_eq!(
            saved,
            CylinderCorrection {
                enabled: true,
                diameter_mm: 20.0,
                axis: CylinderAxis::Y,
                concave: false,
            }
        );
        assert!(!CylinderCorrection::default().enabled);
        assert!(CylinderCorrection::default().validate().is_ok());
        for bad in [2.9, 2000.1, f64::INFINITY] {
            let cylinder = CylinderCorrection {
                diameter_mm: bad,
                ..CylinderCorrection::default()
            };
            assert!(
                cylinder
                    .validate()
                    .unwrap_err()
                    .starts_with("[cylinder_diameter_invalid] ")
            );
        }
    }

    #[test]
    fn pointer_scale_and_jcz_hardware_params_default_silently_and_validate_bounds() {
        let old: GalvoProfileSettings =
            serde_json::from_str(r#"{"field_width_mm":110.0,"field_height_mm":110.0}"#).unwrap();
        assert_eq!(old.pointer_scale_x_pct, 100.0);
        assert_eq!(old.pointer_scale_y_pct, 100.0);
        assert_eq!(old.pointer_port_bit, None);
        assert_eq!(old.open_mo_delay_us, None);
        assert_eq!(old.standby_frequency_khz, None);
        assert_eq!(old.standby_pulse_width_us, None);
        assert_eq!(old.first_pulse_killer_us, None);
        assert!(!old.mo_only_when_running);
        let json = serde_json::to_string(&old).unwrap();
        for key in [
            "pointer_scale_x_pct",
            "pointer_scale_y_pct",
            "pointer_port_bit",
            "open_mo_delay_us",
            "standby_frequency_khz",
            "standby_pulse_width_us",
            "first_pulse_killer_us",
            "mo_only_when_running",
        ] {
            assert!(!json.contains(key), "{key} should be omitted at default");
        }

        let tuned = GalvoProfileSettings {
            pointer_scale_x_pct: 98.5,
            pointer_scale_y_pct: 102.0,
            pointer_port_bit: Some(9),
            open_mo_delay_us: Some(6_000),
            standby_frequency_khz: Some(10.0),
            standby_pulse_width_us: Some(1.5),
            first_pulse_killer_us: Some(150),
            mo_only_when_running: true,
            ..old.clone()
        };
        assert_eq!(tuned.validate(), Ok(()));
        let round_trip: GalvoProfileSettings =
            serde_json::from_str(&serde_json::to_string(&tuned).unwrap()).unwrap();
        assert_eq!(round_trip, tuned);

        for bad_scale in [49.9, 150.1, f64::NAN] {
            let bad = GalvoProfileSettings {
                pointer_scale_x_pct: bad_scale,
                ..old.clone()
            };
            assert_eq!(bad.validate(), Err(GalvoSettingsError::InvalidPointerScale));
        }
        for bad_bit in [0, 16] {
            let bad = GalvoProfileSettings {
                pointer_port_bit: Some(bad_bit),
                ..old.clone()
            };
            assert_eq!(
                bad.validate(),
                Err(GalvoSettingsError::InvalidPointerPortBit)
            );
        }
        let bad_duty = GalvoProfileSettings {
            standby_frequency_khz: Some(5.0),
            standby_pulse_width_us: Some(200.0),
            ..old.clone()
        };
        assert!(matches!(
            bad_duty.validate(),
            Err(GalvoSettingsError::InvalidHardwareParam {
                field: "standby_pulse_width_us"
            })
        ));
    }

    #[test]
    fn jcz_mopa_width_fits_checks_period_and_detects_mopa_profiles() {
        assert!(jcz_mopa_width_fits(1, 30.0));
        assert!(jcz_mopa_width_fits(350, 40.0));
        assert!(jcz_mopa_width_fits(499, 2000.0));
        assert!(!jcz_mopa_width_fits(500, 2000.0));
        assert!(!jcz_mopa_width_fits(0, 30.0));
        assert!(!jcz_mopa_width_fits(65536, 1.0));

        let mut profile = GalvoProfileSettings {
            sources: vec![GalvoSource {
                kind: GalvoSourceKind::Fiber,
                pulse_widths_ns: JCZ_MOPA_PRESET_WIDTHS_NS.to_vec(),
                ..GalvoSource::default()
            }],
            ..GalvoProfileSettings::default()
        };
        assert!(profile.numeric_mopa_width(&profile.sources[0]));
        profile.sources[0].pulse_widths_ns = vec![100, 200];
        assert!(!profile.numeric_mopa_width(&profile.sources[0]));
        profile.sources[0].adjustable_pulse_width = true;
        assert!(profile.numeric_mopa_width(&profile.sources[0]));
    }

    #[test]
    fn galvo_io_config_defaults_round_trip_and_validates() {
        // Older profiles without an `io` field deserialize with default IO config
        // and omit `io` on re-serialization when nothing is configured.
        let old: GalvoProfileSettings =
            serde_json::from_str(r#"{"field_width_mm":110.0,"field_height_mm":110.0}"#).unwrap();
        assert_eq!(old.io, GalvoIoConfig::default());
        assert!(old.io.is_default());
        assert!(!serde_json::to_string(&old).unwrap().contains("\"io\""));

        // Non-default IO config round-trips cleanly.
        let configured = GalvoProfileSettings {
            io: GalvoIoConfig {
                start_input_bit: Some(1),
                start_active_high: true,
                require_full_pulse: true,
                stop_input_bit: Some(2),
                stop_active_high: false,
                door_input_bit: Some(3),
                door_active_high: false,
                done_output_bit: Some(4),
                done_active_high: true,
                done_pulse_ms: 250,
            },
            ..old.clone()
        };
        assert!(configured.validate().is_ok());
        let json = serde_json::to_string(&configured).unwrap();
        assert!(json.contains("\"io\""));
        let decoded: GalvoProfileSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.io, configured.io);

        // Out-of-range pins, pulse duration, and duplicate input pins fail validation.
        let mut bad_bit = configured.clone();
        bad_bit.io.start_input_bit = Some(32);
        assert!(matches!(
            bad_bit.validate(),
            Err(GalvoSettingsError::InvalidIo { .. })
        ));

        let mut bad_pulse = configured.clone();
        bad_pulse.io.done_pulse_ms = 10;
        assert!(matches!(
            bad_pulse.validate(),
            Err(GalvoSettingsError::InvalidIo { .. })
        ));

        let mut dup_input = configured.clone();
        dup_input.io.stop_input_bit = dup_input.io.start_input_bit;
        assert!(matches!(
            dup_input.validate(),
            Err(GalvoSettingsError::InvalidIo { .. })
        ));
    }

    #[test]
    fn z_axis_config_defaults_omitted_on_old_files_and_validates_bounds() {
        let old: GalvoProfileSettings =
            serde_json::from_str(r#"{"field_width_mm":110.0,"field_height_mm":110.0}"#).unwrap();
        assert_eq!(old.z_axis, GalvoZAxisConfig::default());
        assert!(!old.z_axis.enabled);
        assert!(!serde_json::to_string(&old).unwrap().contains("z_axis"));

        let mut custom = old.clone();
        custom.z_axis = GalvoZAxisConfig {
            enabled: true,
            steps_per_mm: 1600.0,
            reverse: true,
            max_travel_mm: 15.0,
        };
        assert!(custom.validate().is_ok());
        let round_trip: GalvoProfileSettings =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(round_trip.z_axis, custom.z_axis);

        let mut bad_steps = custom.clone();
        bad_steps.z_axis.steps_per_mm = 0.0;
        assert_eq!(
            bad_steps.validate(),
            Err(GalvoSettingsError::InvalidZAxis {
                field: "steps_per_mm"
            })
        );

        let mut bad_travel = custom;
        bad_travel.z_axis.max_travel_mm = 250.0;
        assert_eq!(
            bad_travel.validate(),
            Err(GalvoSettingsError::InvalidZAxis {
                field: "max_travel_mm"
            })
        );
    }

    #[test]
    fn lens_slots_omitted_on_legacy_profiles_and_validated_when_present() {
        let legacy: GalvoProfileSettings =
            serde_json::from_str(r#"{"field_width_mm":110.0,"field_height_mm":110.0}"#).unwrap();
        assert!(legacy.lens_slots.is_empty());
        assert_eq!(legacy.active_lens_slot_id, None);
        let serialized = serde_json::to_string(&legacy).unwrap();
        assert!(!serialized.contains("lens_slots"));
        assert!(!serialized.contains("active_lens_slot_id"));
        assert!(legacy.validate().is_ok());

        let slot = GalvoLensSlot {
            id: "lens-110".to_owned(),
            name: "110 mm F-Theta".to_owned(),
            focal_length_mm: Some(110.0),
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            swap_xy: false,
            flip_x: false,
            flip_y: true,
            cor_file_path: Some("/cal/110.cor".to_owned()),
            bsl_area_profile: None,
            mirror_distance_mm: Some(190.0),
            pointer_offset_mm: [1.5, -0.5],
            pointer_scale_pct: [101.0, 99.5],
        };
        let mut with_slots = legacy.clone();
        with_slots.lens_slots = vec![slot.clone()];
        with_slots.active_lens_slot_id = Some("lens-110".to_owned());
        assert!(with_slots.validate().is_ok());
        let round_trip: GalvoProfileSettings =
            serde_json::from_str(&serde_json::to_string(&with_slots).unwrap()).unwrap();
        assert_eq!(round_trip.lens_slots, vec![slot]);
        assert_eq!(round_trip.active_lens_slot_id.as_deref(), Some("lens-110"));

        // Invalid active_lens_slot_id fails validation.
        let mut dangling = with_slots.clone();
        dangling.active_lens_slot_id = Some("missing".to_owned());
        assert!(matches!(
            dangling.validate(),
            Err(GalvoSettingsError::InvalidLensSlot { .. })
        ));

        // Duplicate slot IDs fail validation.
        let mut duplicate = with_slots.clone();
        duplicate.lens_slots.push(duplicate.lens_slots[0].clone());
        assert!(matches!(
            duplicate.validate(),
            Err(GalvoSettingsError::InvalidLensSlot { .. })
        ));

        // Out-of-bounds field / pointer / focal length fail validation.
        let mut bad_field = with_slots.clone();
        bad_field.lens_slots[0].field_width_mm = 5.0;
        assert!(matches!(
            bad_field.validate(),
            Err(GalvoSettingsError::InvalidLensSlot { .. })
        ));

        let mut bad_pointer = with_slots.clone();
        bad_pointer.lens_slots[0].pointer_offset_mm = [30.0, 0.0];
        assert!(matches!(
            bad_pointer.validate(),
            Err(GalvoSettingsError::InvalidLensSlot { .. })
        ));

        let mut bad_scale = with_slots.clone();
        bad_scale.lens_slots[0].pointer_scale_pct = [49.0, 100.0];
        assert!(matches!(
            bad_scale.validate(),
            Err(GalvoSettingsError::InvalidLensSlot { .. })
        ));

        let mut bad_focal = with_slots;
        bad_focal.lens_slots[0].focal_length_mm = Some(0.0);
        assert!(matches!(
            bad_focal.validate(),
            Err(GalvoSettingsError::InvalidLensSlot { .. })
        ));
    }

    #[test]
    fn a_laser_whose_own_settings_were_never_read_gets_standard_values() {
        let filled = |kind, adjustable_pulse_width| {
            let mut source = GalvoSource {
                kind,
                adjustable_pulse_width,
                ..GalvoSource::default()
            };
            source.fill_standard_bsl_values();
            source
        };
        for kind in [GalvoSourceKind::Uv, GalvoSourceKind::Co2] {
            let source = filled(kind, false);
            assert_eq!(source.g3_laser_mode, Some(0));
            assert!(source.g3_pen_pulses.is_some());
            let map = source.pwm_duty_map_percent.unwrap();
            assert_eq!([map[0], map[1], map[5], map[10]], [10.0, 15.0, 35.0, 60.0]);
            assert_eq!(source.fiber_power_map_percent, None);
        }
        let fiber = filled(GalvoSourceKind::Fiber, false);
        assert_eq!(fiber.g3_laser_mode, Some(1));
        assert_eq!(fiber.fiber_power_map_percent.unwrap()[3], 30.0);
        assert!(fiber.pulse_widths_ns.is_empty() && fiber.g3_mo_timing.is_none());
        let mopa = filled(GalvoSourceKind::Fiber, true);
        assert_eq!(mopa.g3_laser_mode, Some(3));
        assert_eq!(mopa.g3_mo_timing.unwrap().open_us, 8000);
        assert_eq!(mopa.pulse_widths_ns[0], 200);

        // What was read from the laser stays.
        let mut own = GalvoSource {
            g3_laser_mode: Some(5),
            fiber_power_map_percent: Some([1.0; 11]),
            ..GalvoSource::default()
        };
        own.fill_standard_bsl_values();
        assert_eq!(own.g3_laser_mode, Some(5));
        assert_eq!(own.fiber_power_map_percent, Some([1.0; 11]));
    }

    #[test]
    fn a_gweike_g3_is_never_taken_for_another_bsl_laser() {
        let source = |kind, mode| GalvoSource {
            kind,
            g3_laser_mode: mode,
            ..GalvoSource::default()
        };
        let mut laser = GalvoProfileSettings {
            sources: vec![
                source(GalvoSourceKind::Fiber, Some(3)),
                source(GalvoSourceKind::Diode, Some(0)),
            ],
            ..GalvoProfileSettings::default()
        };
        assert!(!laser.is_other_bsl_laser() && !laser.uses_standard_bsl_values());
        laser.other_bsl_machine = true;
        assert!(laser.is_other_bsl_laser());
        // How it picks between its two sources is not known.
        assert!(!laser.uses_standard_bsl_values());
        laser.sources.pop();
        assert!(laser.uses_standard_bsl_values());
        // A source without a controller mode has no values yet.
        laser.sources[0].g3_laser_mode = None;
        assert!(laser.may_use_standard_bsl_values() && !laser.uses_standard_bsl_values());
        laser.sources[0].fill_standard_bsl_values();
        assert!(laser.uses_standard_bsl_values());
        laser.g3_area_profile = Some("/lens/area.json".into());
        assert!(laser.is_other_bsl_laser() && !laser.uses_standard_bsl_values());
        for (kind, mode) in [
            (GalvoSourceKind::Uv, Some(0)),
            (GalvoSourceKind::Co2, None),
            (GalvoSourceKind::Fiber, Some(1)),
        ] {
            let laser = GalvoProfileSettings {
                sources: vec![source(kind, mode)],
                ..GalvoProfileSettings::default()
            };
            assert!(laser.is_other_bsl_laser(), "{kind:?}");
        }
    }
}
