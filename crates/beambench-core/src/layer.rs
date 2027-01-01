use crate::galvo::GalvoEntrySettings;
use beambench_common::markers::{CutEntryMarker, LayerMarker};
use beambench_common::{ColorTag, Id, RasterMode};
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_false() -> bool {
    false
}

/// Largest number of rounds a layer's sub-layers can be repeated.
pub const GLOBAL_PASSES_MAX: u32 = 500;

fn default_global_passes() -> u32 {
    1
}

/// Serde default for other types that carry the setting.
pub fn default_global_passes_value() -> u32 {
    1
}

/// True for the value that is not written to files.
pub fn is_default_global_passes(value: &u32) -> bool {
    *value == 1
}

/// Check a number of global passes against the allowed range.
pub fn validate_global_passes(value: u32) -> Result<(), String> {
    if (1..=GLOBAL_PASSES_MAX).contains(&value) {
        Ok(())
    } else {
        Err(format!(
            "[global_passes_invalid] Global passes must be between 1 and {GLOBAL_PASSES_MAX}."
        ))
    }
}

/// Largest focus step between two rounds of a layer, in millimetres.
pub const FOCUS_STEP_MAX_MM: f64 = 1.0;
/// Furthest a job may lower the focus below where it started.
pub const FOCUS_STEP_TOTAL_MAX_MM: f64 = 10.0;

/// True for the value that is not written to files.
pub fn is_zero_focus_step(value: &f64) -> bool {
    *value == 0.0
}

/// Check a focus step on its own.
pub fn validate_focus_step(step_mm: f64) -> Result<(), String> {
    if step_mm.is_finite() && (0.0..=FOCUS_STEP_MAX_MM).contains(&step_mm) {
        Ok(())
    } else {
        Err(format!(
            "[focus_step_invalid] The focus step must be between 0 and {FOCUS_STEP_MAX_MM} mm."
        ))
    }
}

/// How far below its start the focus is during round `round` (the first is
/// 0) of a layer that steps by `step_mm`.
pub fn focus_drop_mm(step_mm: f64, round: u32) -> f64 {
    step_mm * f64::from(round)
}

/// Check a focus step together with the rounds it is applied over.
pub fn validate_focus_travel(step_mm: f64, global_passes: u32) -> Result<(), String> {
    validate_focus_step(step_mm)?;
    validate_focus_total(focus_drop_mm(step_mm, global_passes.saturating_sub(1)))
}

/// Check the furthest a job lowers the focus below where it started.
pub fn validate_focus_total(total_mm: f64) -> Result<(), String> {
    // A hair of slack, so that 100 rounds of 0.1 mm is not refused over
    // rounding.
    if total_mm <= FOCUS_STEP_TOTAL_MAX_MM + 1e-9 {
        Ok(())
    } else {
        Err(format!(
            "[focus_step_too_far] The focus would move more than {FOCUS_STEP_TOTAL_MAX_MM} mm in total. Use a smaller focus step, fewer passes or fewer global passes."
        ))
    }
}

fn default_fill_opacity() -> f64 {
    1.0
}

fn default_line_interval_mm() -> f64 {
    0.1
}

fn default_tab_width_mm() -> f64 {
    3.0
}

/// Largest closed-loop overcut extension past the start seam, in millimetres.
pub const OVERCUT_MAX_MM: f64 = 10.0;
/// Largest lead-in or lead-out length, in millimetres.
pub const LEAD_LENGTH_MAX_MM: f64 = 50.0;
/// Smallest lead-in or lead-out approach angle, in degrees.
pub const LEAD_ANGLE_MIN_DEG: f64 = 5.0;
/// Largest lead-in or lead-out approach angle, in degrees.
pub const LEAD_ANGLE_MAX_DEG: f64 = 180.0;
/// Default lead-in / lead-out approach angle, in degrees.
pub const DEFAULT_LEAD_ANGLE_DEG: f64 = 45.0;
/// Largest cut-through start or end pause duration, in milliseconds.
pub const CUT_PAUSE_MAX_MS: u32 = 5_000;
/// Smallest stationary dot pulse duration, in milliseconds.
pub const DOT_TIME_MIN_MS: f64 = 0.1;
/// Largest stationary dot pulse duration, in milliseconds.
pub const DOT_TIME_MAX_MS: f64 = 5_000.0;
/// Default stationary dot pulse duration, in milliseconds.
pub const DEFAULT_DOT_TIME_MS: f64 = 1.0;
/// Smallest arc-length spacing between consecutive dots, in millimetres.
pub const DOT_SPACING_MIN_MM: f64 = 0.05;
/// Largest arc-length spacing between consecutive dots, in millimetres.
pub const DOT_SPACING_MAX_MM: f64 = 50.0;
/// Default arc-length spacing between consecutive dots, in millimetres.
pub const DEFAULT_DOT_SPACING_MM: f64 = 0.5;

fn default_lead_angle_deg() -> f64 {
    DEFAULT_LEAD_ANGLE_DEG
}

fn default_dot_time_ms() -> f64 {
    DEFAULT_DOT_TIME_MS
}

fn default_dot_spacing_mm() -> f64 {
    DEFAULT_DOT_SPACING_MM
}

fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn is_default_lead_angle_deg(value: &f64) -> bool {
    *value == DEFAULT_LEAD_ANGLE_DEG
}

fn is_default_dot_time_ms(value: &f64) -> bool {
    *value == DEFAULT_DOT_TIME_MS
}

fn is_default_dot_spacing_mm(value: &f64) -> bool {
    *value == DEFAULT_DOT_SPACING_MM
}

fn default_one() -> u32 {
    1
}

fn default_ninety() -> f64 {
    90.0
}

fn default_halftone_cpi() -> u32 {
    10
}

fn default_newsprint_angle() -> f64 {
    45.0
}

fn default_newsprint_frequency() -> f64 {
    10.0
}

pub type LayerId = Id<LayerMarker>;
pub type CutEntryId = Id<CutEntryMarker>;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationType {
    Image,
    #[default]
    Line,
    Fill,
    /// Legacy serialized operation; the layer Mode control presents it as Line.
    Score,
    /// Legacy serialized operation; the layer Mode control presents it as Line.
    Cut,
    OffsetFill,
    Tool,
}

impl OperationType {
    pub fn uses_raster_settings(self) -> bool {
        matches!(
            self,
            OperationType::Image | OperationType::Fill | OperationType::OffsetFill
        )
    }

    pub fn uses_vector_settings(self) -> bool {
        matches!(
            self,
            OperationType::Line
                | OperationType::Score
                | OperationType::Cut
                | OperationType::OffsetFill
        )
    }

    pub fn is_tool(self) -> bool {
        matches!(self, OperationType::Tool)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterSettings {
    pub dpi: u32,
    pub mode: RasterMode,
    pub scan_angle: f64,
    pub bidirectional: bool,
    pub overscan_mm: f64,
    pub passes: u32,
    #[serde(default = "default_line_interval_mm")]
    pub line_interval_mm: f64,
    #[serde(default)]
    pub crosshatch: bool,
    #[serde(default)]
    pub flood_fill: bool,
    #[serde(default = "default_one")]
    pub angle_passes: u32,
    #[serde(default = "default_ninety")]
    pub angle_increment_deg: f64,
    #[serde(default)]
    pub pass_through: bool,
    #[serde(default = "default_halftone_cpi")]
    pub halftone_cells_per_inch: u32,
    #[serde(default)]
    pub halftone_angle_deg: f64,
    #[serde(default = "default_newsprint_angle")]
    pub newsprint_angle_deg: f64,
    #[serde(default = "default_newsprint_frequency")]
    pub newsprint_frequency: f64,
    #[serde(default)]
    pub invert: bool,
    #[serde(default)]
    pub dot_width_correction_mm: f64,
    #[serde(default)]
    pub ramp_length_mm: f64,
    /// Number of passes a sliced depth image is engraved in.
    #[serde(
        default = "default_depth_layers",
        skip_serializing_if = "is_default_depth_layers"
    )]
    pub depth_layers: u32,
    /// First pass to run, so a stopped depth job can continue where it ended.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub depth_start_layer: u32,
    /// Cleanup pass for sliced depth engraving. `None` runs no cleanup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_cleanup: Option<DepthCleanup>,
    /// How far the focus is lowered after each pass of a sliced depth
    /// engraving, in millimetres, on a laser with a focus lift. 0 is off.
    #[serde(default, skip_serializing_if = "is_zero_focus_step")]
    pub depth_focus_step_mm: f64,
    /// Degrees a fill's hatch turns further with every round of the layer's
    /// global passes, on a galvo. 0 repeats every round unchanged.
    #[serde(default, skip_serializing_if = "is_zero_focus_step")]
    pub round_angle_step_deg: f64,
    /// How standard Fill shapes are grouped when rasterizing (all shapes at
    /// once, groups together, or each shape individually).
    #[serde(default, skip_serializing_if = "is_default_fill_grouping")]
    pub fill_grouping_mode: FillGroupingMode,
}

fn is_default_fill_grouping(mode: &FillGroupingMode) -> bool {
    *mode == FillGroupingMode::AllShapesAtOnce
}

/// Largest turn of a fill's hatch from one round to the next, in degrees.
pub const ROUND_ANGLE_STEP_MAX_DEG: f64 = 180.0;

/// Check the turn of a fill's hatch between rounds.
pub fn validate_round_angle_step(step_deg: f64) -> Result<(), String> {
    if step_deg.is_finite() && (0.0..=ROUND_ANGLE_STEP_MAX_DEG).contains(&step_deg) {
        Ok(())
    } else {
        Err(format!(
            "[hatch_step_invalid] Rotate per round must be between 0 and {ROUND_ANGLE_STEP_MAX_DEG} degrees."
        ))
    }
}

/// Largest number of passes a sliced depth image can be engraved in.
pub const DEPTH_LAYERS_MAX: u32 = 1000;

fn default_depth_layers() -> u32 {
    100
}

fn is_default_depth_layers(value: &u32) -> bool {
    *value == default_depth_layers()
}

fn is_one(value: &u32) -> bool {
    *value == 1
}

/// A fast, low power pass that clears debris between the main passes of a
/// sliced depth engraving.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DepthCleanup {
    /// Main passes between two cleanup passes.
    pub every_n_passes: u32,
    /// Clean the whole image instead of only what the passes since the last
    /// cleanup engraved.
    #[serde(default)]
    pub whole_image: bool,
    pub speed_mm_min: f64,
    pub power_percent: f64,
    /// `None` uses the cut entry's frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_khz: Option<f64>,
    /// `None` uses the cut entry's pulse width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pulse_width_ns: Option<u32>,
    pub line_interval_mm: f64,
}

impl Default for DepthCleanup {
    fn default() -> Self {
        Self {
            every_n_passes: 2,
            whole_image: false,
            speed_mm_min: 180_000.0,
            power_percent: 25.0,
            frequency_khz: None,
            pulse_width_ns: None,
            line_interval_mm: 0.03,
        }
    }
}

impl Default for RasterSettings {
    fn default() -> Self {
        Self {
            dpi: 254,
            mode: RasterMode::FloydSteinberg,
            scan_angle: 0.0,
            bidirectional: true,
            overscan_mm: 2.5,
            passes: 1,
            line_interval_mm: 0.1,
            crosshatch: false,
            flood_fill: false,
            angle_passes: 1,
            angle_increment_deg: 90.0,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            depth_layers: default_depth_layers(),
            depth_start_layer: 1,
            depth_cleanup: None,
            depth_focus_step_mm: 0.0,
            round_angle_step_deg: 0.0,
            fill_grouping_mode: FillGroupingMode::AllShapesAtOnce,
        }
    }
}

impl RasterSettings {
    /// How far below the starting focus sliced pass `pass` (from 1) is marked.
    pub fn depth_focus_drop_mm(&self, pass: u32) -> f64 {
        focus_drop_mm(self.depth_focus_step_mm, pass.saturating_sub(1))
    }

    /// Number of passes for sliced depth engraving, kept within 1 to
    /// [`DEPTH_LAYERS_MAX`].
    pub fn depth_pass_total(&self) -> u32 {
        self.depth_layers.clamp(1, DEPTH_LAYERS_MAX)
    }

    /// First pass to run, kept within 1 to [`Self::depth_pass_total`].
    pub fn depth_first_pass(&self) -> u32 {
        self.depth_start_layer.clamp(1, self.depth_pass_total())
    }

    /// Refuse sliced depth settings that cannot run.
    pub fn validate_depth(&self) -> Result<(), String> {
        let Some(cleanup) = &self.depth_cleanup else {
            return Ok(());
        };
        if cleanup.every_n_passes == 0 {
            return Err("The cleanup pass must run after at least 1 pass.".to_string());
        }
        if !(cleanup.speed_mm_min.is_finite() && cleanup.speed_mm_min > 0.0) {
            return Err("The cleanup pass speed must be greater than zero.".to_string());
        }
        if !(cleanup.power_percent > 0.0 && cleanup.power_percent <= 100.0) {
            return Err(
                "The cleanup pass power must be above 0 and at most 100 percent.".to_string(),
            );
        }
        if !(cleanup.line_interval_mm.is_finite() && cleanup.line_interval_mm > 0.0) {
            return Err("The cleanup pass line interval must be greater than zero.".to_string());
        }
        Ok(())
    }

    pub fn effective_dpi(&self) -> u32 {
        if self.line_interval_mm > 0.0 {
            (25.4 / self.line_interval_mm).round() as u32
        } else if self.dpi > 0 {
            self.dpi
        } else {
            254
        }
    }

    pub fn effective_line_interval_mm(&self) -> f64 {
        if self.line_interval_mm > 0.0 {
            self.line_interval_mm
        } else if self.dpi > 0 {
            25.4 / self.dpi as f64
        } else {
            0.1
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PerforationLengths {
    pub on: f64,
    pub off: f64,
}

impl PerforationLengths {
    pub fn timings_ms(self, speed_mm_min: f64) -> Result<(f64, f64), String> {
        if !speed_mm_min.is_finite() || speed_mm_min <= 0.0 {
            return Err("Perforation needs a positive cutting speed.".into());
        }
        let mm_per_ms = speed_mm_min / 60_000.0;
        let on = self.on / mm_per_ms;
        let off = self.off / mm_per_ms;
        if self.on < 0.001 || self.off < 0.001 || !on.is_finite() || !off.is_finite() {
            return Err("Perforation on and off lengths must each be at least 0.001 mm.".into());
        }
        Ok((on, off))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorSettings {
    pub passes: u32,
    pub perforation_enabled: bool,
    pub perforation_on_ms: f64,
    pub perforation_off_ms: f64,
    /// Authoritative when present. Older projects and timed cuts omit this pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perforation_lengths_mm: Option<PerforationLengths>,
    /// Signed path offset for closed Line/Cut/Score contours. Positive expands
    /// outer contours and contracts holes; zero disables kerf compensation.
    #[serde(default)]
    pub kerf_offset_mm: f64,
    #[serde(default)]
    pub tab_count: u32,
    #[serde(default = "default_tab_width_mm")]
    pub tab_width_mm: f64,
    #[serde(default)]
    pub offset_overlap_mm: f64,
    #[serde(default)]
    pub offset_outward: bool,
    #[serde(default)]
    pub offset_fill_grouping_mode: OffsetFillGroupingMode,
    /// Extends closed vector loops past the start seam on the final pass (mm).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub overcut_mm: f64,
    /// Prepend a scrap-side lead-in segment before closed vector loops.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lead_in_enabled: bool,
    /// Lead-in segment length, in millimetres.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub lead_in_length_mm: f64,
    /// Lead-in approach angle relative to the contour tangent, in degrees.
    #[serde(
        default = "default_lead_angle_deg",
        skip_serializing_if = "is_default_lead_angle_deg"
    )]
    pub lead_in_angle_deg: f64,
    /// Use a smooth tangential circular arc instead of a straight line for lead-in/out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lead_in_arc: bool,
    /// Append a scrap-side lead-out segment after closed vector loops.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lead_out_enabled: bool,
    /// Lead-out segment length, in millimetres.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub lead_out_length_mm: f64,
    /// Lead-out exit angle relative to the contour tangent, in degrees.
    #[serde(
        default = "default_lead_angle_deg",
        skip_serializing_if = "is_default_lead_angle_deg"
    )]
    pub lead_out_angle_deg: f64,
    /// Cut-through start pierce dwell before motion begins, in milliseconds.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub start_pause_ms: u32,
    /// Cut-through end dwell before turning the beam off, in milliseconds.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub end_pause_ms: u32,
    /// Fire stationary laser pulses at fixed arc-length spacing along vector paths.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dot_mode_enabled: bool,
    /// Stationary laser pulse duration per dot, in milliseconds.
    #[serde(
        default = "default_dot_time_ms",
        skip_serializing_if = "is_default_dot_time_ms"
    )]
    pub dot_time_ms: f64,
    /// Arc-length spacing between consecutive dots along vector paths, in millimetres.
    #[serde(
        default = "default_dot_spacing_mm",
        skip_serializing_if = "is_default_dot_spacing_mm"
    )]
    pub dot_spacing_mm: f64,
}

impl VectorSettings {
    /// Validate cut-quality settings against their allowed numeric ranges.
    pub fn validate_cut_quality(&self) -> Result<(), String> {
        if !self.overcut_mm.is_finite() || !(0.0..=OVERCUT_MAX_MM).contains(&self.overcut_mm) {
            return Err(format!(
                "Overcut must be between 0 and {OVERCUT_MAX_MM} mm."
            ));
        }
        if !self.lead_in_length_mm.is_finite()
            || !(0.0..=LEAD_LENGTH_MAX_MM).contains(&self.lead_in_length_mm)
        {
            return Err(format!(
                "Lead-in length must be between 0 and {LEAD_LENGTH_MAX_MM} mm."
            ));
        }
        if !self.lead_in_angle_deg.is_finite()
            || !(LEAD_ANGLE_MIN_DEG..=LEAD_ANGLE_MAX_DEG).contains(&self.lead_in_angle_deg)
        {
            return Err(format!(
                "Lead-in angle must be between {LEAD_ANGLE_MIN_DEG} and {LEAD_ANGLE_MAX_DEG} degrees."
            ));
        }
        if !self.lead_out_length_mm.is_finite()
            || !(0.0..=LEAD_LENGTH_MAX_MM).contains(&self.lead_out_length_mm)
        {
            return Err(format!(
                "Lead-out length must be between 0 and {LEAD_LENGTH_MAX_MM} mm."
            ));
        }
        if !self.lead_out_angle_deg.is_finite()
            || !(LEAD_ANGLE_MIN_DEG..=LEAD_ANGLE_MAX_DEG).contains(&self.lead_out_angle_deg)
        {
            return Err(format!(
                "Lead-out angle must be between {LEAD_ANGLE_MIN_DEG} and {LEAD_ANGLE_MAX_DEG} degrees."
            ));
        }
        if self.start_pause_ms > CUT_PAUSE_MAX_MS {
            return Err(format!(
                "Start pause must be between 0 and {CUT_PAUSE_MAX_MS} ms."
            ));
        }
        if self.end_pause_ms > CUT_PAUSE_MAX_MS {
            return Err(format!(
                "End pause must be between 0 and {CUT_PAUSE_MAX_MS} ms."
            ));
        }
        if self.dot_mode_enabled && self.perforation_enabled {
            return Err("Dot Mode and Perforation cannot be enabled at the same time.".to_string());
        }
        if !self.dot_time_ms.is_finite()
            || !(DOT_TIME_MIN_MS..=DOT_TIME_MAX_MS).contains(&self.dot_time_ms)
        {
            return Err(format!(
                "Dot time must be between {DOT_TIME_MIN_MS} and {DOT_TIME_MAX_MS} ms."
            ));
        }
        if !self.dot_spacing_mm.is_finite()
            || !(DOT_SPACING_MIN_MM..=DOT_SPACING_MAX_MM).contains(&self.dot_spacing_mm)
        {
            return Err(format!(
                "Dot spacing must be between {DOT_SPACING_MIN_MM} and {DOT_SPACING_MAX_MM} mm."
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffsetFillGroupingMode {
    #[default]
    AllShapesAtOnce,
    GroupsTogether,
    ShapesIndividually,
}

/// Shared grouping mode used by both Offset Fill and standard Fill layers.
pub type FillGroupingMode = OffsetFillGroupingMode;

impl Default for VectorSettings {
    fn default() -> Self {
        Self {
            passes: 1,
            perforation_enabled: false,
            perforation_on_ms: 60.0,
            perforation_off_ms: 60.0,
            perforation_lengths_mm: Some(PerforationLengths { on: 1.0, off: 1.0 }),
            kerf_offset_mm: 0.0,
            tab_count: 0,
            tab_width_mm: 3.0,
            offset_overlap_mm: 0.0,
            offset_outward: false,
            offset_fill_grouping_mode: OffsetFillGroupingMode::AllShapesAtOnce,
            overcut_mm: 0.0,
            lead_in_enabled: false,
            lead_in_length_mm: 0.0,
            lead_in_angle_deg: DEFAULT_LEAD_ANGLE_DEG,
            lead_in_arc: false,
            lead_out_enabled: false,
            lead_out_length_mm: 0.0,
            lead_out_angle_deg: DEFAULT_LEAD_ANGLE_DEG,
            start_pause_ms: 0,
            end_pause_ms: 0,
            dot_mode_enabled: false,
            dot_time_ms: DEFAULT_DOT_TIME_MS,
            dot_spacing_mm: DEFAULT_DOT_SPACING_MM,
        }
    }
}

/// M4: batch-toggle mode for layer enabled/visible operations.
///
/// `OnlyThisOn` powers the row-menu "Disable/Hide all but this one" actions — the kept layer
/// stays on, every other layer is turned off in one undo snapshot. The other variants drive the
/// header-menu Enable all / Disable all / Invert actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayerBatchToggle {
    AllOn,
    AllOff,
    Invert,
    OnlyThisOn {
        keep: LayerId,
    },
    OnlyGalvoSource {
        project_id: String,
        profile_id: String,
        source_id: String,
    },
}

/// Optional per-sub-layer override for G-code laser power mode (`M4` dynamic vs `M3` constant).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerPowerMode {
    /// Follow the active machine profile's `use_constant_power` setting.
    #[default]
    Inherit,
    /// Emit dynamic laser power (`M4`) for this sub-layer.
    DynamicM4,
    /// Emit constant laser power (`M3`) for this sub-layer.
    ConstantM3,
}

/// Laser tube that burns a cut entry on a machine with two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaserTube {
    First,
    Second,
    Both,
}

/// The second tube's own powers while both tubes burn. A minimum of zero is
/// "not set", as it is for the entry's own minimum.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SecondTubePower {
    pub power_percent: f64,
    #[serde(default)]
    pub power_min_percent: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LaserTubeSettings {
    pub tube: LaserTube,
    /// Used only while both tubes burn. Absent means the second tube follows
    /// the entry's own powers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<SecondTubePower>,
}

impl SecondTubePower {
    pub fn is_valid(&self) -> bool {
        [self.power_percent, self.power_min_percent]
            .iter()
            .all(|power| (0.0..=100.0).contains(power))
    }
}

impl LaserTubeSettings {
    /// Without what the choice does not use: the first tube needs no choice,
    /// and a tube that burns alone takes the entry's powers.
    fn tidied(mut self) -> Option<Self> {
        match self.tube {
            LaserTube::First => None,
            LaserTube::Second => Some(Self {
                second: None,
                ..self
            }),
            LaserTube::Both => {
                if let Some(second) = &mut self.second
                    && second.is_valid()
                {
                    second.power_min_percent = second.power_min_percent.min(second.power_percent);
                }
                Some(self)
            }
        }
    }

    /// Power, minimum power and tube of a layer from a file that switches each
    /// tube on and off. `second` is `None` while the second tube is off.
    pub(crate) fn imported(
        first_on: bool,
        power_percent: f64,
        power_min_percent: f64,
        second: Option<SecondTubePower>,
    ) -> (f64, f64, Option<Self>) {
        let Some(mut second) = second else {
            return if first_on {
                (power_percent, power_min_percent, None)
            } else {
                // Neither tube burns this layer.
                (0.0, 0.0, None)
            };
        };
        second.power_min_percent = second.power_min_percent.min(second.power_percent);
        if first_on && power_percent > 0.0 {
            let both = Self {
                tube: LaserTube::Both,
                second: Some(second),
            };
            return (power_percent, power_min_percent, Some(both));
        }
        // The only tube that burns takes the layer's own powers.
        let alone = Self {
            tube: LaserTube::Second,
            second: None,
        };
        (second.power_percent, second.power_min_percent, Some(alone))
    }
}

/// M4: clipboard payload shape for `paste_layer_entries` — mirrors `CutEntry` minus `id`.
///
/// The backend mints a fresh `CutEntryId` for every entry built from a template, so a single
/// clipboard can be pasted onto N target layers without aliasing entry ids. Frontend never
/// supplies ids; the type is enforced structurally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutEntryTemplate {
    pub operation: OperationType,
    pub speed_mm_min: f64,
    pub power_percent: f64,
    pub raster_settings: Option<RasterSettings>,
    pub vector_settings: Option<VectorSettings>,
    #[serde(default)]
    pub air_assist: bool,
    #[serde(default)]
    pub power_min_percent: f64,
    #[serde(default)]
    pub z_offset_mm: f64,
    /// Incremental Z focus step applied on each pass after the first (mm).
    #[serde(default)]
    pub z_step_per_pass_mm: f64,
    /// Optional per-sub-layer override for G-code laser power mode (`M3`/`M4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_mode: Option<LayerPowerMode>,
    #[serde(default)]
    pub gcode_prefix: String,
    #[serde(default)]
    pub gcode_suffix: String,
    #[serde(default = "default_true")]
    pub output_enabled: bool,
    /// Settings for galvo marking machines. Not written when unset, so files
    /// saved without them are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo: Option<GalvoEntrySettings>,
    /// Selected laser source ID on multi-source G-code profiles. Absent on
    /// single-source machines so saved files stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcode_source_id: Option<String>,
    /// Tube that burns this entry on a laser with two. Absent means the first
    /// tube, so other files stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laser_tube: Option<LaserTubeSettings>,
    /// Last independent power of the inactive tube. Never used for output
    /// until the user selects that tube again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactive_tube_power: Option<SecondTubePower>,
}

impl CutEntryTemplate {
    /// Snapshot a `CutEntry` into a clipboard template (drops the id).
    pub fn from_entry(entry: &CutEntry) -> Self {
        Self {
            operation: entry.operation,
            speed_mm_min: entry.speed_mm_min,
            power_percent: entry.power_percent,
            raster_settings: entry.raster_settings.clone(),
            vector_settings: entry.vector_settings.clone(),
            air_assist: entry.air_assist,
            power_min_percent: entry.power_min_percent,
            z_offset_mm: entry.z_offset_mm,
            z_step_per_pass_mm: entry.z_step_per_pass_mm,
            power_mode: entry.power_mode,
            gcode_prefix: entry.gcode_prefix.clone(),
            gcode_suffix: entry.gcode_suffix.clone(),
            output_enabled: entry.output_enabled,
            galvo: entry.galvo.clone(),
            gcode_source_id: entry.gcode_source_id.clone(),
            laser_tube: entry.laser_tube,
            inactive_tube_power: entry.inactive_tube_power,
        }
    }

    /// Materialize this template into a fresh `CutEntry` with a newly minted id.
    pub fn into_entry(self) -> CutEntry {
        CutEntry {
            id: CutEntryId::new(),
            operation: self.operation,
            speed_mm_min: self.speed_mm_min,
            power_percent: self.power_percent,
            raster_settings: self.raster_settings,
            vector_settings: self.vector_settings,
            air_assist: self.air_assist,
            power_min_percent: self.power_min_percent,
            z_offset_mm: self.z_offset_mm,
            z_step_per_pass_mm: self.z_step_per_pass_mm,
            power_mode: self.power_mode,
            gcode_prefix: self.gcode_prefix,
            gcode_suffix: self.gcode_suffix,
            output_enabled: self.output_enabled,
            galvo: self.galvo,
            gcode_source_id: self.gcode_source_id,
            laser_tube: self.laser_tube,
            inactive_tube_power: self.inactive_tube_power,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutEntry {
    pub id: CutEntryId,
    pub operation: OperationType,
    pub speed_mm_min: f64,
    pub power_percent: f64,
    pub raster_settings: Option<RasterSettings>,
    pub vector_settings: Option<VectorSettings>,
    #[serde(default)]
    pub air_assist: bool,
    #[serde(default)]
    pub power_min_percent: f64,
    #[serde(default)]
    pub z_offset_mm: f64,
    /// Incremental Z focus step applied on each pass after the first (mm).
    #[serde(default)]
    pub z_step_per_pass_mm: f64,
    /// Optional per-sub-layer override for G-code laser power mode (`M3`/`M4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_mode: Option<LayerPowerMode>,
    #[serde(default)]
    pub gcode_prefix: String,
    #[serde(default)]
    pub gcode_suffix: String,
    #[serde(default = "default_true")]
    pub output_enabled: bool,
    /// Settings for galvo marking machines. Not written when unset, so files
    /// saved without them are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub galvo: Option<GalvoEntrySettings>,
    /// Selected laser source ID on multi-source G-code profiles. Absent on
    /// single-source machines so saved files stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcode_source_id: Option<String>,
    /// Tube that burns this entry on a laser with two. Absent means the first
    /// tube, so other files stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laser_tube: Option<LaserTubeSettings>,
    /// Last independent power of the inactive tube. Never used for output
    /// until the user selects that tube again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactive_tube_power: Option<SecondTubePower>,
}

impl CutEntry {
    /// Canonical non-output marker used by T1/T2 tool layers.
    ///
    /// Tool layers intentionally carry no editable cut settings. Numeric fields stay neutral only
    /// so older serialization and summary surfaces can still deserialize/render the entry shape.
    pub fn tool_marker() -> Self {
        Self {
            id: CutEntryId::new(),
            operation: OperationType::Tool,
            speed_mm_min: 0.0,
            power_percent: 0.0,
            raster_settings: None,
            vector_settings: None,
            air_assist: false,
            power_min_percent: 0.0,
            z_offset_mm: 0.0,
            z_step_per_pass_mm: 0.0,
            power_mode: None,
            gcode_prefix: String::new(),
            gcode_suffix: String::new(),
            output_enabled: false,
            galvo: None,
            gcode_source_id: None,
            laser_tube: None,
            inactive_tube_power: None,
        }
    }

    /// M4: canonical built-in default entry for the given operation.
    ///
    /// Single source of truth used by `CutEntry::new`, layer creation paths
    /// (`Layer::new_single_entry` → `add_layer` / `ensure_default_layer`), and the
    /// `reset_cut_entry_to_defaults` Tauri command. Frontend must not duplicate these
    /// values — call the backend reset op instead.
    pub fn defaults_for(operation: OperationType) -> Self {
        let (raster_settings, vector_settings) = match operation {
            OperationType::Image | OperationType::Fill => (Some(RasterSettings::default()), None),
            OperationType::OffsetFill => (
                Some(RasterSettings::default()),
                Some(VectorSettings::default()),
            ),
            OperationType::Tool => return Self::tool_marker(),
            _ => (None, Some(VectorSettings::default())),
        };

        Self {
            id: CutEntryId::new(),
            operation,
            speed_mm_min: 1000.0,
            power_percent: 50.0,
            raster_settings,
            vector_settings,
            air_assist: false,
            power_min_percent: 0.0,
            z_offset_mm: 0.0,
            z_step_per_pass_mm: 0.0,
            power_mode: None,
            gcode_prefix: String::new(),
            gcode_suffix: String::new(),
            output_enabled: true,
            galvo: None,
            gcode_source_id: None,
            laser_tube: None,
            inactive_tube_power: None,
        }
    }

    pub fn new(operation: OperationType) -> Self {
        Self::defaults_for(operation)
    }

    pub fn ensure_raster_settings(&mut self) {
        if self.raster_settings.is_none() {
            self.raster_settings = Some(RasterSettings::default());
        }
    }

    /// M4: passes count read from the operation-appropriate settings bag.
    ///
    /// Used by `Layer::cut_strength` for Sort Cuts Last. Falls back to 1 when neither bag is
    /// populated (e.g., a freshly stubbed transient seed). Image/Fill use raster passes; vector
    /// ops use vector passes.
    pub fn passes_for_operation(&self) -> u32 {
        match self.operation {
            OperationType::Image | OperationType::Fill => {
                self.raster_settings.as_ref().map(|r| r.passes).unwrap_or(1)
            }
            OperationType::Tool => 0,
            _ => self.vector_settings.as_ref().map(|v| v.passes).unwrap_or(1),
        }
    }

    pub fn apply_patch(&mut self, patch: &CutEntryPatch) -> bool {
        if patch.z_step_per_pass_mm.is_some_and(|v| !v.is_finite())
            || patch.z_offset_mm.is_some_and(|v| !v.is_finite())
            || patch
                .laser_tube
                .flatten()
                .and_then(|settings| settings.second)
                .is_some_and(|power| !power.is_valid())
        {
            return false;
        }
        let mut next = self.clone();
        let operation_changed = patch.operation.is_some();

        if let Some(id) = patch.id {
            next.id = id;
        }
        if let Some(operation) = patch.operation {
            next.operation = operation;
        }
        if let Some(speed_mm_min) = patch.speed_mm_min {
            next.speed_mm_min = speed_mm_min;
        }
        if let Some(power_percent) = patch.power_percent {
            next.power_percent = power_percent;
        }
        if let Some(raster_settings) = &patch.raster_settings {
            next.raster_settings = raster_settings.clone();
        }
        if let Some(vector_settings) = &patch.vector_settings {
            next.vector_settings = vector_settings.clone();
        }
        if let Some(air_assist) = patch.air_assist {
            next.air_assist = air_assist;
        }
        if let Some(power_min_percent) = patch.power_min_percent {
            next.power_min_percent = power_min_percent;
        }
        if let Some(z_offset_mm) = patch.z_offset_mm {
            next.z_offset_mm = z_offset_mm;
        }
        if let Some(z_step_per_pass_mm) = patch.z_step_per_pass_mm {
            next.z_step_per_pass_mm = z_step_per_pass_mm;
        }
        if let Some(power_mode) = patch.power_mode {
            next.power_mode = power_mode;
        }
        if let Some(gcode_prefix) = &patch.gcode_prefix {
            next.gcode_prefix = gcode_prefix.clone();
        }
        if let Some(gcode_suffix) = &patch.gcode_suffix {
            next.gcode_suffix = gcode_suffix.clone();
        }
        if let Some(output_enabled) = patch.output_enabled {
            next.output_enabled = output_enabled;
        }
        if let Some(galvo) = &patch.galvo {
            next.galvo = galvo.clone();
        }
        if let Some(gcode_source_id) = &patch.gcode_source_id {
            next.gcode_source_id = gcode_source_id.clone();
        }
        if let Some(laser_tube) = patch.laser_tube {
            next.laser_tube = laser_tube.and_then(LaserTubeSettings::tidied);
            let before = self.laser_tube.map_or(LaserTube::First, |v| v.tube);
            let after = next.laser_tube.map_or(LaserTube::First, |v| v.tube);
            if before != after {
                let active = SecondTubePower {
                    power_percent: self.power_percent,
                    power_min_percent: self.power_min_percent,
                };
                let other = if before == LaserTube::Both {
                    self.laser_tube.and_then(|v| v.second)
                } else {
                    self.inactive_tube_power
                };
                if other.is_some_and(|p| !p.is_valid())
                    && after == LaserTube::Second
                    && patch.power_percent.is_none()
                    && laser_tube.and_then(|v| v.second).is_none()
                {
                    return false;
                }
                let other = other.filter(SecondTubePower::is_valid);
                let (first, second) = if before == LaserTube::Second {
                    (other.unwrap_or(active), Some(active))
                } else {
                    (active, other)
                };
                let selected = match after {
                    LaserTube::Both => {
                        if let Some(settings) = &mut next.laser_tube {
                            settings.second = settings.second.or(second);
                        }
                        next.inactive_tube_power = None;
                        first
                    }
                    LaserTube::First => {
                        next.inactive_tube_power = second;
                        first
                    }
                    LaserTube::Second => {
                        next.inactive_tube_power = Some(first);
                        laser_tube
                            .and_then(|v| v.second)
                            .or(second)
                            .unwrap_or(first)
                    }
                };
                // Explicit power edits in the same patch apply to the new selection.
                next.power_percent = patch.power_percent.unwrap_or(selected.power_percent);
                next.power_min_percent = patch
                    .power_min_percent
                    .unwrap_or(selected.power_min_percent)
                    .min(next.power_percent);
            }
        }

        if operation_changed {
            if next.operation == OperationType::Tool {
                let id = next.id;
                next = CutEntry::tool_marker();
                next.id = id;
            } else if next.operation == OperationType::OffsetFill {
                if next.raster_settings.is_none() {
                    next.raster_settings = Some(RasterSettings::default());
                }
                if next.vector_settings.is_none() {
                    next.vector_settings = Some(VectorSettings::default());
                }
            } else if next.operation.uses_raster_settings() {
                next.vector_settings = None;
                if next.raster_settings.is_none() {
                    next.raster_settings = Some(RasterSettings::default());
                }
            } else {
                next.raster_settings = None;
                if next.vector_settings.is_none() {
                    next.vector_settings = Some(VectorSettings::default());
                }
            }
        }

        // Keep a timing equivalent for older readers. Planning always resolves
        // lengths again because speeds can also change outside the editor.
        if (patch.speed_mm_min.is_some() || patch.vector_settings.is_some())
            && let Some(settings) = next.vector_settings.as_mut()
            && settings.perforation_enabled
            && let Some(lengths) = settings.perforation_lengths_mm
            && let Ok((on, off)) = lengths.timings_ms(next.speed_mm_min)
        {
            settings.perforation_on_ms = on;
            settings.perforation_off_ms = off;
        }

        if *self == next {
            false
        } else {
            *self = next;
            true
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CutEntryPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<CutEntryId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<OperationType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_mm_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raster_settings: Option<Option<RasterSettings>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_settings: Option<Option<VectorSettings>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub air_assist: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_min_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_offset_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_step_per_pass_mm: Option<f64>,
    /// `Some(None)` clears the override (inherits machine default); `None` leaves it unchanged.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::double_option::deserialize"
    )]
    pub power_mode: Option<Option<LayerPowerMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcode_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcode_suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_enabled: Option<bool>,
    /// `Some(None)` clears the galvo settings; `None` leaves them alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::double_option::deserialize"
    )]
    pub galvo: Option<Option<GalvoEntrySettings>>,
    /// `Some(None)` clears the selected G-code laser source; `None` leaves it alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::double_option::deserialize"
    )]
    pub gcode_source_id: Option<Option<String>>,
    /// `Some(None)` goes back to the first tube; `None` leaves the choice alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::double_option::deserialize"
    )]
    pub laser_tube: Option<Option<LaserTubeSettings>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, alias = "color", skip_serializing_if = "Option::is_none")]
    pub color_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_passes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_step_mm: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub enabled: bool,
    pub order_index: u32,
    pub color_tag: ColorTag,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_false")]
    pub is_tool_layer: bool,
    /// Design-canvas opacity for layers rendered with a filled appearance.
    /// This is presentation-only and does not affect toolpath generation.
    #[serde(default = "default_fill_opacity")]
    pub fill_opacity: f64,
    pub entries: Vec<CutEntry>,
    /// How many times a galvo job runs the whole ordered set of sub-layers.
    /// Each sub-layer's own passes run inside every round. Not written when
    /// 1, so files saved before this setting come out unchanged.
    #[serde(
        default = "default_global_passes",
        skip_serializing_if = "is_default_global_passes"
    )]
    pub global_passes: u32,
    /// How far a laser with a motorised focus lift lowers the focus toward
    /// the material after each round of global passes, in millimetres. Not
    /// written when 0.
    #[serde(default, skip_serializing_if = "is_zero_focus_step")]
    pub focus_step_mm: f64,
    /// Set on the layer that holds the camera line-up pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_pattern: Option<PatternLayoutTag>,
}

/// What the camera line-up needs to number the rings of a placed pattern.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PatternLayoutTag {
    /// Older layers omit this field and carry the original three double rings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_count: Option<u8>,
    pub pitch_mm: f64,
    pub cols: u32,
    pub rows: u32,
}

impl Layer {
    pub fn new_single_entry(name: impl Into<String>, operation: OperationType) -> Self {
        Self {
            id: LayerId::new(),
            name: name.into(),
            enabled: true,
            order_index: 0,
            color_tag: ColorTag::default(),
            visible: true,
            is_tool_layer: false,
            fill_opacity: default_fill_opacity(),
            entries: vec![CutEntry::new(operation)],
            global_passes: 1,
            focus_step_mm: 0.0,
            camera_pattern: None,
        }
    }

    pub fn new(name: impl Into<String>, operation: OperationType) -> Self {
        Self::new_single_entry(name, operation)
    }

    pub fn primary_entry(&self) -> &CutEntry {
        self.entries
            .first()
            .expect("Layer invariant violated: entries must not be empty")
    }

    /// Image controls and the canvas use the first Image step even when a
    /// recipe begins with a vector step. Fall back to the primary for older layers.
    pub fn image_entry_index(&self) -> usize {
        self.entries
            .iter()
            .position(|entry| entry.operation == OperationType::Image)
            .unwrap_or(0)
    }

    pub fn primary_entry_mut(&mut self) -> &mut CutEntry {
        self.entries
            .first_mut()
            .expect("Layer invariant violated: entries must not be empty")
    }

    pub fn ensure_raster_settings(&mut self) {
        self.primary_entry_mut().ensure_raster_settings();
    }

    pub fn canonicalize_tool_layer(&mut self) {
        self.is_tool_layer = true;
        self.entries = vec![CutEntry::tool_marker()];
        self.global_passes = 1;
        self.focus_step_mm = 0.0;
    }

    /// M4 Sort Cuts Last heuristic: higher score → sorts later (more cut-like).
    ///
    /// Score = energy_density (passes × power% / max(speed, 1)) + line_bias.
    /// Energy carries most of the signal so a high-power slow Cut sorts after a low-power fast
    /// Fill regardless of `OperationType`. The line-bias is a tiebreaker that pushes Score and
    /// Line/Cut/OffsetFill ops later when energy is comparable, so cut-class
    /// operations finish after engraving.
    pub fn cut_strength(&self) -> f64 {
        let e = self.primary_entry();
        let energy = (e.passes_for_operation() as f64) * e.power_percent / e.speed_mm_min.max(1.0);
        let line_bias = match e.operation {
            OperationType::Image | OperationType::Fill => 0.0,
            OperationType::Tool => 0.0,
            OperationType::Score => 1.0,
            OperationType::Line | OperationType::Cut | OperationType::OffsetFill => 2.0,
        };
        energy + line_bias
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_cut_entry_has_raster_settings() {
        let entry = CutEntry::new(OperationType::Image);
        assert!(entry.raster_settings.is_some());
        assert!(entry.vector_settings.is_none());
    }

    #[test]
    fn line_cut_entry_has_vector_settings() {
        let entry = CutEntry::new(OperationType::Line);
        assert!(entry.raster_settings.is_none());
        assert!(entry.vector_settings.is_some());
    }

    #[test]
    fn effective_dpi_prefers_canonical_line_interval() {
        let mut rs = RasterSettings::default();
        rs.dpi = 100;
        rs.line_interval_mm = 0.05;
        assert_eq!(rs.effective_dpi(), 508);
    }

    #[test]
    fn effective_dpi_falls_back_to_legacy_dpi() {
        let mut rs = RasterSettings::default();
        rs.dpi = 300;
        rs.line_interval_mm = 0.0;
        assert_eq!(rs.effective_dpi(), 300);
    }

    #[test]
    fn effective_dpi_falls_back_to_sensible_default() {
        let mut rs = RasterSettings::default();
        rs.dpi = 0;
        rs.line_interval_mm = 0.0;
        assert_eq!(rs.effective_dpi(), 254);
    }

    #[test]
    fn effective_line_interval_mm_prefers_canonical() {
        let mut rs = RasterSettings::default();
        rs.dpi = 100;
        rs.line_interval_mm = 0.08;
        assert!((rs.effective_line_interval_mm() - 0.08).abs() < 1e-9);
    }

    #[test]
    fn effective_line_interval_mm_falls_back_to_legacy_dpi() {
        let mut rs = RasterSettings::default();
        rs.dpi = 254;
        rs.line_interval_mm = 0.0;
        assert!((rs.effective_line_interval_mm() - 0.1).abs() < 1e-4);
    }

    #[test]
    fn depth_settings_default_and_clamp() {
        let mut rs = RasterSettings::default();
        assert_eq!((rs.depth_layers, rs.depth_start_layer), (100, 1));
        assert!(rs.depth_cleanup.is_none());
        rs.depth_layers = 5000;
        assert_eq!(rs.depth_pass_total(), 1000);
        rs.depth_layers = 0;
        assert_eq!(rs.depth_pass_total(), 1);
        rs.depth_layers = 50;
        rs.depth_start_layer = 80;
        assert_eq!(rs.depth_first_pass(), 50);
        rs.depth_start_layer = 0;
        assert_eq!(rs.depth_first_pass(), 1);
    }

    #[test]
    fn the_focus_step_per_pass_and_the_turn_per_round_default_to_none_and_are_not_written() {
        let json = serde_json::to_value(RasterSettings::default()).unwrap();
        for key in ["depth_focus_step_mm", "round_angle_step_deg"] {
            assert!(json.get(key).is_none(), "{key}");
        }
        let mut rs: RasterSettings = serde_json::from_value(json).unwrap();
        assert_eq!(
            (rs.depth_focus_step_mm, rs.round_angle_step_deg),
            (0.0, 0.0)
        );
        rs.depth_focus_step_mm = 0.02;
        rs.round_angle_step_deg = 45.0;
        let back: RasterSettings =
            serde_json::from_str(&serde_json::to_string(&rs).unwrap()).unwrap();
        assert_eq!(back, rs);
        // Pass 1 is marked where the focus started.
        assert_eq!(rs.depth_focus_drop_mm(1), 0.0);
        assert!((rs.depth_focus_drop_mm(51) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn the_turn_per_round_is_held_to_half_a_turn() {
        for step in [0.0, 0.5, 90.0, 180.0] {
            assert!(validate_round_angle_step(step).is_ok());
        }
        for step in [-0.1, 180.1, f64::NAN, f64::INFINITY] {
            let error = validate_round_angle_step(step).unwrap_err();
            assert!(error.contains("[hatch_step_invalid]"), "{error}");
        }
        assert!(validate_focus_total(FOCUS_STEP_TOTAL_MAX_MM).is_ok());
        assert!(
            validate_focus_total(FOCUS_STEP_TOTAL_MAX_MM + 0.01)
                .unwrap_err()
                .contains("[focus_step_too_far]")
        );
    }

    #[test]
    fn default_raster_settings_serialize_without_depth_fields() {
        let json = serde_json::to_value(RasterSettings::default()).unwrap();
        for key in ["depth_layers", "depth_start_layer", "depth_cleanup"] {
            assert!(json.get(key).is_none(), "{key} must be omitted at defaults");
        }
    }

    #[test]
    fn raster_settings_saved_before_depth_fields_reload_unchanged() {
        let saved = serde_json::json!({
            "dpi": 254, "mode": "floyd_steinberg", "scan_angle": 0.0, "bidirectional": true,
            "overscan_mm": 2.5, "passes": 1, "line_interval_mm": 0.1, "crosshatch": false,
            "flood_fill": false, "angle_passes": 1, "angle_increment_deg": 90.0,
            "pass_through": false, "halftone_cells_per_inch": 10, "halftone_angle_deg": 0.0,
            "newsprint_angle_deg": 45.0, "newsprint_frequency": 10.0, "invert": false,
            "dot_width_correction_mm": 0.0, "ramp_length_mm": 0.0
        });
        let loaded: RasterSettings = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(loaded, RasterSettings::default());
        assert_eq!(serde_json::to_value(&loaded).unwrap(), saved);
    }

    #[test]
    fn depth_settings_round_trip_when_set() {
        let rs = RasterSettings {
            mode: RasterMode::DepthMap,
            depth_layers: 300,
            depth_start_layer: 120,
            depth_cleanup: Some(DepthCleanup {
                every_n_passes: 3,
                frequency_khz: Some(100.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let json = serde_json::to_string(&rs).unwrap();
        assert!(json.contains("\"mode\":\"depth_map\""));
        assert_eq!(serde_json::from_str::<RasterSettings>(&json).unwrap(), rs);
    }

    #[test]
    fn depth_cleanup_that_cannot_run_is_rejected() {
        let mut rs = RasterSettings {
            depth_cleanup: Some(DepthCleanup {
                every_n_passes: 0,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(rs.validate_depth().is_err());
        rs.depth_cleanup = Some(DepthCleanup {
            power_percent: 0.0,
            ..Default::default()
        });
        assert!(rs.validate_depth().is_err());
        rs.depth_cleanup = Some(DepthCleanup {
            speed_mm_min: f64::NAN,
            ..Default::default()
        });
        assert!(rs.validate_depth().is_err());
        rs.depth_cleanup = Some(DepthCleanup {
            line_interval_mm: 0.0,
            ..Default::default()
        });
        assert!(rs.validate_depth().is_err());
        rs.depth_cleanup = Some(DepthCleanup::default());
        assert!(rs.validate_depth().is_ok());
        rs.depth_cleanup = None;
        assert!(rs.validate_depth().is_ok());
    }

    #[test]
    fn raster_settings_defaults_have_new_image_fields_off() {
        let rs = RasterSettings::default();
        assert!(!rs.invert);
        assert_eq!(rs.dot_width_correction_mm, 0.0);
        assert_eq!(rs.ramp_length_mm, 0.0);
    }

    #[test]
    fn layer_new_has_single_entry() {
        let layer = Layer::new_single_entry("Test", OperationType::Cut);
        assert_eq!(layer.entries.len(), 1);
        assert_eq!(layer.primary_entry().operation, OperationType::Cut);
    }

    #[test]
    fn layer_roundtrips_through_json() {
        let layer = Layer::new_single_entry("Engrave", OperationType::Line);
        let json = serde_json::to_string(&layer).unwrap();
        let restored: Layer = serde_json::from_str(&json).unwrap();
        assert_eq!(layer, restored);
    }

    #[test]
    fn perforation_speed_edits_preserve_the_saved_unit() {
        let mut entry = CutEntry::new(OperationType::Line);
        let settings = entry.vector_settings.as_mut().unwrap();
        settings.perforation_enabled = true;
        settings.perforation_lengths_mm = Some(PerforationLengths { on: 1.25, off: 0.5 });
        let patch = CutEntryPatch {
            speed_mm_min: Some(3000.0),
            ..Default::default()
        };
        entry.apply_patch(&patch);
        let mut saved = serde_json::to_value(&entry).unwrap();
        assert_eq!(
            serde_json::from_value::<CutEntry>(saved.clone()).unwrap(),
            entry
        );
        let vector = saved["vector_settings"].as_object_mut().unwrap();
        assert_eq!(vector["perforation_on_ms"], 25.0);
        assert_eq!(vector["perforation_off_ms"], 10.0);

        vector.remove("perforation_lengths_mm");
        let mut legacy: CutEntry = serde_json::from_value(saved).unwrap();
        legacy.apply_patch(&CutEntryPatch {
            speed_mm_min: Some(600.0),
            ..Default::default()
        });
        let timed = legacy.vector_settings.unwrap();
        assert_eq!(timed.perforation_lengths_mm, None);
        assert_eq!(
            (timed.perforation_on_ms, timed.perforation_off_ms),
            (25.0, 10.0)
        );
        assert!(
            serde_json::to_value(timed)
                .unwrap()
                .get("perforation_lengths_mm")
                .is_none()
        );
    }

    #[test]
    fn legacy_layer_without_fill_opacity_defaults_to_opaque() {
        let layer = Layer::new_single_entry("Engrave", OperationType::Fill);
        let mut json = serde_json::to_value(layer).unwrap();
        json.as_object_mut().unwrap().remove("fill_opacity");

        let restored: Layer = serde_json::from_value(json).unwrap();

        assert_eq!(restored.fill_opacity, 1.0);
    }

    #[test]
    fn operation_type_serializes_snake_case() {
        let json = serde_json::to_string(&OperationType::Image).unwrap();
        assert_eq!(json, "\"image\"");
    }

    #[test]
    fn uses_raster_settings_classification() {
        assert!(OperationType::Image.uses_raster_settings());
        assert!(OperationType::Fill.uses_raster_settings());
        assert!(OperationType::OffsetFill.uses_raster_settings());
        assert!(!OperationType::Line.uses_raster_settings());
        assert!(!OperationType::Cut.uses_raster_settings());
        assert!(!OperationType::Score.uses_raster_settings());
        assert!(!OperationType::Tool.uses_raster_settings());
    }

    #[test]
    fn uses_vector_settings_classification() {
        assert!(OperationType::Line.uses_vector_settings());
        assert!(OperationType::Cut.uses_vector_settings());
        assert!(OperationType::Score.uses_vector_settings());
        assert!(OperationType::OffsetFill.uses_vector_settings());
        assert!(!OperationType::Image.uses_vector_settings());
        assert!(!OperationType::Fill.uses_vector_settings());
        assert!(!OperationType::Tool.uses_vector_settings());
    }

    #[test]
    fn tool_marker_has_no_output_settings() {
        let entry = CutEntry::tool_marker();
        assert_eq!(entry.operation, OperationType::Tool);
        assert_eq!(entry.speed_mm_min, 0.0);
        assert_eq!(entry.power_percent, 0.0);
        assert!(!entry.output_enabled);
        assert!(entry.raster_settings.is_none());
        assert!(entry.vector_settings.is_none());
    }

    #[test]
    fn canonicalize_tool_layer_replaces_cut_entries() {
        let mut layer = Layer::new_single_entry("T1", OperationType::Cut);
        layer.entries[0].speed_mm_min = 5000.0;
        layer.entries.push(CutEntry::new(OperationType::Image));

        layer.canonicalize_tool_layer();

        assert!(layer.is_tool_layer);
        assert_eq!(layer.entries.len(), 1);
        assert_eq!(layer.primary_entry().operation, OperationType::Tool);
        assert_eq!(layer.primary_entry().speed_mm_min, 0.0);
        assert!(!layer.primary_entry().output_enabled);
    }

    #[test]
    fn offset_fill_defaults_include_raster_and_vector_settings() {
        let entry = CutEntry::defaults_for(OperationType::OffsetFill);
        assert!(entry.raster_settings.is_some());
        assert!(entry.vector_settings.is_some());
        assert_eq!(
            entry.vector_settings.unwrap().offset_fill_grouping_mode,
            OffsetFillGroupingMode::AllShapesAtOnce
        );
    }

    #[test]
    fn new_layer_defaults_live_on_primary_entry() {
        let layer = Layer::new_single_entry("Test", OperationType::Line);
        let entry = layer.primary_entry();
        assert!(layer.visible);
        assert!(!layer.is_tool_layer);
        assert_eq!(layer.fill_opacity, 1.0);
        assert!(entry.output_enabled);
        assert!(!entry.air_assist);
        assert_eq!(entry.power_min_percent, 0.0);
        assert_eq!(entry.z_offset_mm, 0.0);
        assert_eq!(entry.gcode_prefix, "");
        assert_eq!(entry.gcode_suffix, "");
    }

    #[test]
    fn ensure_raster_settings_populates_primary_entry() {
        let mut layer = Layer::new_single_entry("Test", OperationType::Cut);
        assert!(layer.primary_entry().raster_settings.is_none());
        layer.ensure_raster_settings();
        assert!(layer.primary_entry().raster_settings.is_some());
    }

    #[test]
    fn cut_entry_patch_noop_returns_false() {
        let mut entry = CutEntry::new(OperationType::Line);
        let patch = CutEntryPatch::default();
        assert!(!entry.apply_patch(&patch));
    }

    #[test]
    fn cut_entry_patch_updates_fields_and_preserves_siblings() {
        let mut entry = CutEntry::new(OperationType::Cut);
        let id = entry.id;
        let vector_settings = entry.vector_settings.clone();
        let patch = CutEntryPatch {
            speed_mm_min: Some(2500.0),
            power_percent: Some(75.0),
            output_enabled: Some(false),
            ..Default::default()
        };

        assert!(entry.apply_patch(&patch));
        assert_eq!(entry.id, id);
        assert_eq!(entry.speed_mm_min, 2500.0);
        assert_eq!(entry.power_percent, 75.0);
        assert!(!entry.output_enabled);
        assert_eq!(entry.vector_settings, vector_settings);
    }

    #[test]
    fn cut_entry_patch_can_clear_nullable_settings() {
        let mut entry = CutEntry::new(OperationType::Image);
        assert!(entry.raster_settings.is_some());
        let patch = CutEntryPatch {
            raster_settings: Some(None),
            ..Default::default()
        };
        assert!(entry.apply_patch(&patch));
        assert!(entry.raster_settings.is_none());
    }

    #[test]
    fn global_passes_default_to_one_and_are_not_written_until_set() {
        let mut layer = Layer::new("Mark", OperationType::Line);
        let mut value = serde_json::to_value(&layer).unwrap();
        assert!(value.get("global_passes").is_none());
        // A file from before the setting loads with one round.
        assert!(
            value
                .as_object_mut()
                .unwrap()
                .remove("global_passes")
                .is_none()
        );
        assert_eq!(
            serde_json::from_value::<Layer>(value)
                .unwrap()
                .global_passes,
            1
        );

        layer.global_passes = 20;
        let json = serde_json::to_string(&layer).unwrap();
        assert!(json.contains("\"global_passes\":20"));
        assert_eq!(
            serde_json::from_str::<Layer>(&json).unwrap().global_passes,
            20
        );

        // A tool layer has no sub-layers to repeat.
        layer.canonicalize_tool_layer();
        assert_eq!(layer.global_passes, 1);

        let patch: LayerPatch = serde_json::from_str(r#"{"global_passes":5}"#).unwrap();
        assert_eq!(patch.global_passes, Some(5));
        assert!(
            serde_json::to_value(LayerPatch::default())
                .unwrap()
                .get("global_passes")
                .is_none()
        );
    }

    #[test]
    fn a_focus_step_defaults_to_none_and_is_not_written_until_set() {
        let mut layer = Layer::new("Mark", OperationType::Line);
        let value = serde_json::to_value(&layer).unwrap();
        assert!(value.get("focus_step_mm").is_none());
        // A file from before the setting loads without a step.
        assert_eq!(
            serde_json::from_value::<Layer>(value)
                .unwrap()
                .focus_step_mm,
            0.0
        );
        layer.focus_step_mm = 0.05;
        let json = serde_json::to_string(&layer).unwrap();
        assert!(json.contains("\"focus_step_mm\":0.05"));
        assert_eq!(
            serde_json::from_str::<Layer>(&json).unwrap().focus_step_mm,
            0.05
        );
        layer.canonicalize_tool_layer();
        assert_eq!(layer.focus_step_mm, 0.0);
        let patch: LayerPatch = serde_json::from_str(r#"{"focus_step_mm":0.1}"#).unwrap();
        assert_eq!(patch.focus_step_mm, Some(0.1));
    }

    #[test]
    fn a_focus_step_is_held_to_its_range_and_to_the_total_travel() {
        for step in [0.0, 0.02, FOCUS_STEP_MAX_MM] {
            assert!(validate_focus_step(step).is_ok());
        }
        for step in [-0.01, 1.01, f64::NAN, f64::INFINITY] {
            let error = validate_focus_step(step).unwrap_err();
            assert!(error.contains("[focus_step_invalid]"), "{error}");
        }
        // 101 rounds of 0.1 mm lower the focus by 10 mm, the furthest allowed.
        assert!(validate_focus_travel(0.1, 101).is_ok());
        assert!(validate_focus_travel(1.0, 11).is_ok());
        assert!(validate_focus_travel(1.0, 1).is_ok());
        for (step, rounds) in [(0.1, 102), (1.0, 12), (0.05, 500)] {
            let error = validate_focus_travel(step, rounds).unwrap_err();
            assert!(error.contains("[focus_step_too_far]"), "{error}");
        }
        assert!(validate_focus_travel(0.0, 500).is_ok());
    }

    #[test]
    fn global_passes_outside_one_to_the_maximum_are_refused() {
        assert!(validate_global_passes(1).is_ok());
        assert!(validate_global_passes(GLOBAL_PASSES_MAX).is_ok());
        for value in [0, GLOBAL_PASSES_MAX + 1] {
            let error = validate_global_passes(value).unwrap_err();
            assert!(error.contains("[global_passes_invalid]"), "{error}");
        }
    }

    #[test]
    fn cut_entry_without_galvo_serializes_without_the_key() {
        // Files saved before galvo support must come out byte for byte the
        // same, so an unset galvo field is never written.
        for operation in [
            OperationType::Line,
            OperationType::Fill,
            OperationType::Image,
            OperationType::OffsetFill,
            OperationType::Tool,
        ] {
            let entry = CutEntry::defaults_for(operation);
            let value = serde_json::to_value(&entry).unwrap();
            assert!(value.get("galvo").is_none(), "{operation:?}");
            let template = serde_json::to_value(CutEntryTemplate::from_entry(&entry)).unwrap();
            assert!(template.get("galvo").is_none(), "{operation:?}");
        }
        let patch = serde_json::to_value(CutEntryPatch::default()).unwrap();
        assert!(patch.get("galvo").is_none());
    }

    #[test]
    fn cut_entry_json_from_before_galvo_still_loads() {
        let entry = CutEntry::defaults_for(OperationType::Fill);
        let mut value = serde_json::to_value(&entry).unwrap();
        assert!(value.as_object_mut().unwrap().remove("galvo").is_none());
        let loaded: CutEntry = serde_json::from_value(value).unwrap();
        assert_eq!(loaded, entry);
        assert_eq!(loaded.galvo, None);
    }

    #[test]
    fn cut_entry_keeps_galvo_settings_through_save_and_load() {
        let mut entry = CutEntry::defaults_for(OperationType::Line);
        entry.galvo = Some(GalvoEntrySettings {
            wait_after_s: None,
            wait_before_s: None,
            source_id: Some("fiber".to_owned()),
            frequency_khz: Some(45.0),
            pulse_width_ns: Some(100),
            timing: None,
            wobble: None,
        });
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains("\"galvo\":{\"source_id\":\"fiber\""));
        assert_eq!(serde_json::from_str::<CutEntry>(&json).unwrap(), entry);
    }

    #[test]
    fn template_and_patch_carry_galvo_settings() {
        let galvo = GalvoEntrySettings {
            frequency_khz: Some(60.0),
            // A recipe keeps the sub-layer's own timing with the rest.
            timing: Some(crate::galvo::GalvoTiming {
                polygon_delay_us: 250,
                ..Default::default()
            }),
            ..GalvoEntrySettings::default()
        };
        let mut entry = CutEntry::defaults_for(OperationType::Line);
        entry.galvo = Some(galvo.clone());

        let copied = CutEntryTemplate::from_entry(&entry).into_entry();
        assert_eq!(copied.galvo, Some(galvo.clone()));
        assert_ne!(copied.id, entry.id);

        // A patch that does not mention galvo leaves it alone.
        let mut patched = entry.clone();
        let power: CutEntryPatch = serde_json::from_str(r#"{"power_percent":12}"#).unwrap();
        assert!(patched.apply_patch(&power));
        assert_eq!(patched.galvo, Some(galvo.clone()));

        let clear: CutEntryPatch = serde_json::from_str(r#"{"galvo":null}"#).unwrap();
        assert!(patched.apply_patch(&clear));
        assert_eq!(patched.galvo, None);
        assert_eq!(patched.power_percent, 12.0);
        assert!(!patched.apply_patch(&clear));

        let set: CutEntryPatch =
            serde_json::from_value(serde_json::json!({ "galvo": galvo })).unwrap();
        assert!(patched.apply_patch(&set));
        assert_eq!(patched.galvo, Some(galvo));
    }

    #[test]
    fn cut_entry_z_step_and_power_mode_roundtrip_and_patch() {
        let mut entry = CutEntry::defaults_for(OperationType::Line);
        for invalid in [f64::NAN, f64::INFINITY] {
            assert!(!entry.apply_patch(&CutEntryPatch {
                z_step_per_pass_mm: Some(invalid),
                ..Default::default()
            }));
        }
        assert_eq!(entry.z_step_per_pass_mm, 0.0);
        assert_eq!(entry.power_mode, None);

        let set: CutEntryPatch =
            serde_json::from_str(r#"{"z_step_per_pass_mm":-0.75,"power_mode":"constant_m3"}"#)
                .unwrap();
        assert!(entry.apply_patch(&set));
        assert_eq!(entry.z_step_per_pass_mm, -0.75);
        assert_eq!(entry.power_mode, Some(LayerPowerMode::ConstantM3));

        let copied = CutEntryTemplate::from_entry(&entry).into_entry();
        assert_eq!(copied.z_step_per_pass_mm, -0.75);
        assert_eq!(copied.power_mode, Some(LayerPowerMode::ConstantM3));

        let clear: CutEntryPatch = serde_json::from_str(r#"{"power_mode":null}"#).unwrap();
        assert!(entry.apply_patch(&clear));
        assert_eq!(entry.power_mode, None);
    }

    #[test]
    fn tube_powers_follow_the_selected_head_through_edits_and_reload() {
        let mut entry = CutEntry::new(OperationType::Line);
        entry.power_percent = 40.0;
        entry.power_min_percent = 9.0;
        let change = |entry: &mut CutEntry, json: &str| {
            assert!(entry.apply_patch(&serde_json::from_str(json).unwrap()));
        };
        change(
            &mut entry,
            r#"{"laser_tube":{"tube":"both","second":{"power_percent":15,"power_min_percent":5}}}"#,
        );
        change(&mut entry, r#"{"laser_tube":{"tube":"second"}}"#);
        assert_eq!((entry.power_percent, entry.power_min_percent), (15., 5.));
        change(&mut entry, r#"{"power_percent":12}"#);
        let mut entry: CutEntry =
            serde_json::from_str(&serde_json::to_string(&entry).unwrap()).unwrap();
        change(&mut entry, r#"{"laser_tube":null}"#);
        assert_eq!((entry.power_percent, entry.power_min_percent), (40., 9.));
        let mut entry = CutEntryTemplate::from_entry(&entry).into_entry();
        change(&mut entry, r#"{"laser_tube":{"tube":"both"}}"#);
        assert_eq!(entry.laser_tube.unwrap().second.unwrap().power_percent, 12.);
        change(
            &mut entry,
            r#"{"laser_tube":{"tube":"second"},"power_percent":10}"#,
        );
        assert_eq!((entry.power_percent, entry.power_min_percent), (10., 5.));
        change(&mut entry, r#"{"laser_tube":{"tube":"both"}}"#);
        assert_eq!((entry.power_percent, entry.power_min_percent), (40., 9.));
        assert_eq!(entry.laser_tube.unwrap().second.unwrap().power_percent, 10.);
    }

    #[test]
    fn tube_switch_rejects_out_of_range_power_and_can_repair_bad_saved_values() {
        let mut entry = CutEntry::new(OperationType::Line);
        assert!(!entry.apply_patch(&serde_json::from_str(r#"{"laser_tube":{"tube":"second","second":{"power_percent":150,"power_min_percent":-5}}}"#).unwrap()));
        entry.inactive_tube_power = Some(SecondTubePower {
            power_percent: 150.,
            power_min_percent: 0.,
        });
        assert!(
            !entry
                .apply_patch(&serde_json::from_str(r#"{"laser_tube":{"tube":"second"}}"#).unwrap())
        );
        assert!(
            entry.apply_patch(
                &serde_json::from_str(r#"{"laser_tube":{"tube":"second"},"power_percent":20}"#)
                    .unwrap()
            )
        );
        assert_eq!(entry.power_percent, 20.);
    }

    #[test]
    fn the_laser_tube_is_saved_copied_and_cleared() {
        let mut entry = CutEntry::new(OperationType::Line);
        assert!(
            !serde_json::to_string(&entry)
                .unwrap()
                .contains("laser_tube")
        );

        let patch: CutEntryPatch = serde_json::from_str(
            r#"{"laser_tube":{"tube":"both","second":{"power_percent":40.0}}}"#,
        )
        .unwrap();
        assert!(entry.apply_patch(&patch));
        let both = Some(LaserTubeSettings {
            tube: LaserTube::Both,
            second: Some(SecondTubePower {
                power_percent: 40.0,
                power_min_percent: 0.0,
            }),
        });
        assert_eq!(entry.laser_tube, both);
        let saved: CutEntry =
            serde_json::from_str(&serde_json::to_string(&entry).unwrap()).unwrap();
        assert_eq!(saved.laser_tube, both);
        let copied = CutEntryTemplate::from_entry(&entry).into_entry();
        assert_eq!(copied.laser_tube, both);

        let high_min: CutEntryPatch = serde_json::from_str(
            r#"{"laser_tube":{"tube":"both","second":{"power_percent":20.0,"power_min_percent":30.0}}}"#,
        ).unwrap();
        let mut limited = entry.clone();
        assert!(limited.apply_patch(&high_min));
        assert_eq!(
            limited
                .laser_tube
                .unwrap()
                .second
                .unwrap()
                .power_min_percent,
            20.0
        );
        let speed: CutEntryPatch = serde_json::from_str(r#"{"speed_mm_min":123.0}"#).unwrap();
        entry.apply_patch(&speed);
        assert_eq!(entry.laser_tube, both);
        // The second tube alone uses the entry's powers, and the first tube is
        // what an entry burns with anyway.
        let alone: CutEntryPatch = serde_json::from_str(
            r#"{"laser_tube":{"tube":"second","second":{"power_percent":40.0}}}"#,
        )
        .unwrap();
        let mut changed = entry.clone();
        assert!(changed.apply_patch(&alone));
        let choice = changed.laser_tube.unwrap();
        assert_eq!((choice.tube, choice.second), (LaserTube::Second, None));
        let first: CutEntryPatch =
            serde_json::from_str(r#"{"laser_tube":{"tube":"first"}}"#).unwrap();
        assert!(changed.apply_patch(&first));
        assert_eq!(changed.laser_tube, None);
        for bad in ["120.0", "-1.0"] {
            let bad: CutEntryPatch = serde_json::from_str(&format!(
                r#"{{"laser_tube":{{"tube":"both","second":{{"power_percent":{bad}}}}}}}"#
            ))
            .unwrap();
            assert!(!changed.apply_patch(&bad));
        }
        let cleared: CutEntryPatch = serde_json::from_str(r#"{"laser_tube":null}"#).unwrap();
        entry.apply_patch(&cleared);
        assert_eq!(entry.laser_tube, None);
    }

    #[test]
    fn template_and_patch_carry_gcode_source_id_with_backward_compat() {
        let mut entry = CutEntry::defaults_for(OperationType::Line);
        assert_eq!(entry.gcode_source_id, None);
        // Omitted when unset so legacy single-source project JSON stays unchanged.
        let plain_json = serde_json::to_string(&entry).unwrap();
        assert!(!plain_json.contains("gcode_source_id"));

        entry.gcode_source_id = Some("ir_1030nm".to_string());
        let copied = CutEntryTemplate::from_entry(&entry).into_entry();
        assert_eq!(copied.gcode_source_id.as_deref(), Some("ir_1030nm"));

        let mut patched = entry.clone();
        let untouched: CutEntryPatch = serde_json::from_str(r#"{"power_percent":40}"#).unwrap();
        assert!(patched.apply_patch(&untouched));
        assert_eq!(patched.gcode_source_id.as_deref(), Some("ir_1030nm"));

        let switched: CutEntryPatch =
            serde_json::from_str(r#"{"gcode_source_id":"diode_450nm"}"#).unwrap();
        assert!(patched.apply_patch(&switched));
        assert_eq!(patched.gcode_source_id.as_deref(), Some("diode_450nm"));

        let cleared: CutEntryPatch = serde_json::from_str(r#"{"gcode_source_id":null}"#).unwrap();
        assert!(patched.apply_patch(&cleared));
        assert_eq!(patched.gcode_source_id, None);
    }

    #[test]
    fn vector_settings_cut_quality_defaults_are_omitted_and_backward_compatible() {
        let defaults = VectorSettings::default();
        assert_eq!(defaults.overcut_mm, 0.0);
        assert!(!defaults.lead_in_enabled);
        assert_eq!(defaults.lead_in_length_mm, 0.0);
        assert_eq!(defaults.lead_in_angle_deg, 45.0);
        assert!(!defaults.lead_in_arc);
        assert!(!defaults.lead_out_enabled);
        assert_eq!(defaults.lead_out_length_mm, 0.0);
        assert_eq!(defaults.lead_out_angle_deg, 45.0);
        assert_eq!(defaults.start_pause_ms, 0);
        assert_eq!(defaults.end_pause_ms, 0);
        assert!(!defaults.dot_mode_enabled);
        assert_eq!(defaults.dot_time_ms, 1.0);
        assert_eq!(defaults.dot_spacing_mm, 0.5);
        assert!(defaults.validate_cut_quality().is_ok());

        let json = serde_json::to_value(&defaults).unwrap();
        for key in [
            "overcut_mm",
            "lead_in_enabled",
            "lead_in_length_mm",
            "lead_in_angle_deg",
            "lead_in_arc",
            "lead_out_enabled",
            "lead_out_length_mm",
            "lead_out_angle_deg",
            "start_pause_ms",
            "end_pause_ms",
            "dot_mode_enabled",
            "dot_time_ms",
            "dot_spacing_mm",
        ] {
            assert!(
                json.get(key).is_none(),
                "{key} should be omitted at default"
            );
        }

        // Legacy JSON saved before Cut Quality Pack reloads with canonical defaults.
        let loaded: VectorSettings = serde_json::from_value(json).unwrap();
        assert_eq!(loaded, defaults);
    }

    #[test]
    fn vector_settings_cut_quality_roundtrips_through_entry_patch_and_template() {
        let mut entry = CutEntry::defaults_for(OperationType::Line);
        let custom = VectorSettings {
            overcut_mm: 1.75,
            lead_in_enabled: true,
            lead_in_length_mm: 4.5,
            lead_in_angle_deg: 60.0,
            lead_in_arc: true,
            lead_out_enabled: true,
            lead_out_length_mm: 3.0,
            lead_out_angle_deg: 30.0,
            start_pause_ms: 250,
            end_pause_ms: 100,
            dot_mode_enabled: true,
            dot_time_ms: 2.5,
            dot_spacing_mm: 1.25,
            ..VectorSettings::default()
        };
        assert!(custom.validate_cut_quality().is_ok());

        let patch = CutEntryPatch {
            vector_settings: Some(Some(custom.clone())),
            ..Default::default()
        };
        assert!(entry.apply_patch(&patch));
        assert_eq!(entry.vector_settings.as_ref(), Some(&custom));

        let copied = CutEntryTemplate::from_entry(&entry).into_entry();
        assert_eq!(copied.vector_settings.as_ref(), Some(&custom));

        let serialized = serde_json::to_string(&entry).unwrap();
        let restored: CutEntry = serde_json::from_str(&serialized).unwrap();
        assert_eq!(restored.vector_settings.as_ref(), Some(&custom));
    }

    #[test]
    fn vector_settings_cut_quality_validation_enforces_ranges() {
        let bad_cases = [
            VectorSettings {
                overcut_mm: -0.1,
                ..Default::default()
            },
            VectorSettings {
                overcut_mm: 10.1,
                ..Default::default()
            },
            VectorSettings {
                overcut_mm: f64::NAN,
                ..Default::default()
            },
            VectorSettings {
                lead_in_length_mm: -1.0,
                ..Default::default()
            },
            VectorSettings {
                lead_in_length_mm: 50.1,
                ..Default::default()
            },
            VectorSettings {
                lead_in_angle_deg: 4.9,
                ..Default::default()
            },
            VectorSettings {
                lead_in_angle_deg: 180.1,
                ..Default::default()
            },
            VectorSettings {
                lead_out_length_mm: 50.1,
                ..Default::default()
            },
            VectorSettings {
                lead_out_angle_deg: 4.0,
                ..Default::default()
            },
            VectorSettings {
                lead_out_angle_deg: 181.0,
                ..Default::default()
            },
            VectorSettings {
                start_pause_ms: 5001,
                ..Default::default()
            },
            VectorSettings {
                end_pause_ms: 5001,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                perforation_enabled: true,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                dot_time_ms: 0.05,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                dot_time_ms: 5000.1,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                dot_time_ms: f64::NAN,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                dot_spacing_mm: 0.04,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                dot_spacing_mm: 50.1,
                ..Default::default()
            },
            VectorSettings {
                dot_mode_enabled: true,
                dot_spacing_mm: f64::INFINITY,
                ..Default::default()
            },
        ];
        for bad in bad_cases {
            assert!(
                bad.validate_cut_quality().is_err(),
                "expected invalid: {bad:?}"
            );
        }
    }

    #[test]
    fn fill_grouping_mode_is_backward_compatible_and_omitted_when_default() {
        let default_rs = RasterSettings::default();
        assert_eq!(
            default_rs.fill_grouping_mode,
            FillGroupingMode::AllShapesAtOnce
        );
        let default_json = serde_json::to_string(&default_rs).unwrap();
        assert!(
            !default_json.contains("fill_grouping_mode"),
            "default fill_grouping_mode should be omitted: {default_json}"
        );
        let roundtrip: RasterSettings = serde_json::from_str(&default_json).unwrap();
        assert_eq!(
            roundtrip.fill_grouping_mode,
            FillGroupingMode::AllShapesAtOnce
        );

        let custom = RasterSettings {
            fill_grouping_mode: FillGroupingMode::GroupsTogether,
            ..Default::default()
        };
        let custom_json = serde_json::to_string(&custom).unwrap();
        assert!(custom_json.contains(r#""fill_grouping_mode":"groups_together""#));
        let restored: RasterSettings = serde_json::from_str(&custom_json).unwrap();
        assert_eq!(
            restored.fill_grouping_mode,
            FillGroupingMode::GroupsTogether
        );
    }
}
