//! Unified xTool V2 job and frame compiler entrypoint and shared lowering IR.
//!
//! Copyright (c) 2026 PiLight Developers (MIT License).
//! Adapted from PiLight `crates/core/src/{xtool_gs,xtool_p3,xtool_v2}.rs` (commit `1aed62f`).

use std::collections::BTreeMap;

use beambench_planner::{
    DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{v2_galvo_xf, v2_pseries, v2_x1_zip};

/// Maximum S-value used across all xTool V2 firmware (tenths of a percent: `0..=1000`).
pub const XTOOL_V2_S_MAX: f64 = 1_000.0;

/// Supported xTool V2 machine families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum XToolV2Model {
    F1,
    F1Ultra,
    F2Ultra,
    F2UltraUv,
    P2,
    P2S,
    P3,
    X1,
}

impl XToolV2Model {
    /// Native upload job container format for this model.
    pub const fn job_format(self) -> XToolV2JobFormat {
        match self {
            Self::F1 | Self::F1Ultra | Self::F2Ultra | Self::F2UltraUv => XToolV2JobFormat::XfTar,
            Self::P2 | Self::P2S | Self::P3 => XToolV2JobFormat::PSeriesBgcode,
            Self::X1 => XToolV2JobFormat::X1Zip,
        }
    }

    /// Standard job filename expected by the xTool V2 upload endpoint.
    pub const fn job_filename(self) -> &'static str {
        match self.job_format() {
            XToolV2JobFormat::XfTar => "tmp.xf",
            XToolV2JobFormat::PSeriesBgcode => "tmp.bgcode",
            XToolV2JobFormat::X1Zip => "PROCESSING.zip",
        }
    }

    /// Whether this model uses a galvo head (`.xf` tar jobs).
    pub const fn is_galvo(self) -> bool {
        matches!(
            self,
            Self::F1 | Self::F1Ultra | Self::F2Ultra | Self::F2UltraUv
        )
    }

    /// Whether this model is the UV galvo (`GS009-4`).
    pub const fn is_uv(self) -> bool {
        matches!(self, Self::F2UltraUv)
    }

    /// Whether this model uses the P2/P2S `# P2s` G-code style (head Z focus, no bed lift).
    pub const fn is_p2_style(self) -> bool {
        matches!(self, Self::P2 | Self::P2S)
    }

    /// Default workspace dimensions `(width_mm, height_mm)`.
    pub const fn default_bed_mm(self) -> (f64, f64) {
        match self {
            Self::F1 => (115.0, 115.0),
            Self::F1Ultra | Self::F2Ultra => (220.0, 220.0),
            Self::F2UltraUv => (200.0, 200.0),
            Self::P2 | Self::P2S => (600.0, 305.0),
            Self::P3 => (915.0, 458.0),
            Self::X1 => (615.0, 320.0),
        }
    }

    /// Default nominal laser power in watts.
    pub const fn default_watts(self) -> f64 {
        match self {
            Self::F1 => 10.0,
            Self::F1Ultra => 20.0,
            Self::F2Ultra => 60.0,
            Self::F2UltraUv => 5.0,
            Self::P2 | Self::P2S | Self::X1 => 55.0,
            Self::P3 => 80.0,
        }
    }

    /// G-code marker prefix written in `.xf` files (`# <marker> HEAD`).
    pub const fn galvo_marker(self) -> &'static str {
        match self {
            Self::F2UltraUv => "GS009-4",
            Self::F1
            | Self::F1Ultra
            | Self::F2Ultra
            | Self::P2
            | Self::P2S
            | Self::P3
            | Self::X1 => "GS004-4",
        }
    }
}

/// Output job format emitted by the xTool V2 compiler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum XToolV2JobFormat {
    /// Galvo `.xf` POSIX ustar tar archive (`tmp.xf`).
    XfTar,
    /// P-series packed binary G-code (`tmp.bgcode`).
    PSeriesBgcode,
    /// X1 gantry ZIP archive (`PROCESSING.zip`).
    X1Zip,
}

/// Laser source selector for xTool V2 layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum XToolV2LaserSource {
    /// MOPA / Fiber / IR source (`G22` with `G0Q`, plus `G0H` except on the original F1, `"red"` in `description.json`).
    Mopa,
    /// Blue diode source (`G21`, `"blue"` in `description.json`).
    Diode,
    /// UV galvo source (`G22` with `G0Q`, no `G0H`, `"uv"` in `description.json`).
    Uv,
    /// CO2 gantry source (P2/P2S/P3/X1).
    Co2,
}

/// Per-layer / per-cut-entry parameters not carried directly on `PlanSegment`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XToolV2LayerSettings {
    pub laser_source: XToolV2LaserSource,
    /// Pulse frequency in kHz (MOPA default 65 kHz, UV default 40 kHz).
    pub frequency_khz: f64,
    /// Pulse width in nanoseconds (MOPA only, default 200 ns; unused for Diode/UV/CO2).
    pub pulse_width_ns: f64,
    /// Layer repeat count written into `.xf` `description.json` (minimum 1).
    pub repeat: u32,
    /// Whether air assist is enabled for gantry layers (P2/P2S/P3/X1).
    pub air_assist: bool,
    /// Air assist strength in percent `0.0..=100.0` (mapped to `M15 S0..=1000`).
    pub air_level_percent: f64,
    /// Requested focus Z step depth into the material in mm (positive = deeper).
    /// Refused on galvo `.xf` jobs unless `allow_experimental_galvo_z` is explicitly enabled.
    pub z_depth_mm: f64,
}

impl XToolV2LayerSettings {
    pub fn default_for_model(model: XToolV2Model) -> Self {
        match model {
            XToolV2Model::F2UltraUv => Self {
                laser_source: XToolV2LaserSource::Uv,
                frequency_khz: 40.0,
                pulse_width_ns: 0.0,
                repeat: 1,
                air_assist: false,
                air_level_percent: 0.0,
                z_depth_mm: 0.0,
            },
            XToolV2Model::F1 => Self {
                laser_source: XToolV2LaserSource::Diode,
                frequency_khz: 40.0,
                pulse_width_ns: 200.0,
                repeat: 1,
                air_assist: false,
                air_level_percent: 0.0,
                z_depth_mm: 0.0,
            },
            XToolV2Model::F1Ultra | XToolV2Model::F2Ultra => Self {
                laser_source: XToolV2LaserSource::Mopa,
                frequency_khz: 65.0,
                pulse_width_ns: 200.0,
                repeat: 1,
                air_assist: false,
                air_level_percent: 0.0,
                z_depth_mm: 0.0,
            },
            XToolV2Model::P2 | XToolV2Model::P2S | XToolV2Model::P3 | XToolV2Model::X1 => Self {
                laser_source: XToolV2LaserSource::Co2,
                frequency_khz: 0.0,
                pulse_width_ns: 0.0,
                repeat: 1,
                air_assist: false,
                air_level_percent: 0.0,
                z_depth_mm: 0.0,
            },
        }
    }
}

/// Configuration for compiling a Beam Bench `ExecutionPlan` into an xTool V2 job or frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XToolV2CompileConfig {
    pub model: XToolV2Model,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    /// Laser output in watts (used in X1 `# JS001 <W>W` markers).
    pub watts: f64,
    /// Material thickness in mm (`0..=80` for X1; subtracted from bare-bed focus `focus_v_mm` on P3 and X1).
    pub material_thickness_mm: f64,
    /// Optional bare-bed focus V/Z reference in mm:
    /// - P3: empty-bed lift focus reference `bed_v` (defaults to `BED_FOCUS_V = 179.85`), from which `material_thickness_mm` is subtracted.
    /// - X1: empty-bed focus `bed_v` (defaults to `DEFAULT_BED_FOCUS_V = 151.157`), from which `material_thickness_mm` is subtracted.
    /// - Galvo `.xf`: measured focus Z height required when `allow_experimental_galvo_z` is enabled.
    pub focus_v_mm: Option<f64>,
    /// Frame power in S-units (`0..=1000`, tenths of a percent).
    /// Defaults to `64` (6.4%) on F1/F1U/F2U, `117` (11.7%) on F2U UV, and `0` on P-series/X1.
    pub frame_power_s: u16,
    /// Frame speed in mm/min (defaults to `1_440_000.0` on galvo, `6_000.0` on gantry).
    pub frame_speed_mm_min: f64,
    /// Rotary opt-in flag — must remain `false`. xTool V2 has no verified rotary G-code,
    /// so setting either `allow_rotary` or `rotary_enabled` to `true` is refused.
    pub allow_rotary: bool,
    /// Whether the caller's machine profile currently has a rotary attachment enabled.
    /// Always refused on xTool V2 so rotary jobs can never be silently compiled as flat jobs.
    pub rotary_enabled: bool,
    /// Explicit opt-in for untested galvo `G0 Z` focus-stepping in `.xf` jobs (default `false`).
    pub allow_experimental_galvo_z: bool,
    /// Optional gantry position offset `(dx, dy)` in mm applied before scale.
    pub position_offset_mm: (f64, f64),
    /// Optional gantry scale compensation `(sx_pct, sy_pct)` in percent.
    pub scale_pct: (f64, f64),
    /// Red-dot framing offset `(dx, dy)` in mm for X1 `WALKBORDER` framing.
    pub x1_dot_offset_mm: (f64, f64),
    /// Where the P3's bed is now. A frame stays at this height; without it the
    /// frame uses the focus height for the material.
    pub p3_frame_bed_v_mm: Option<f64>,
    /// Default layer settings used when a segment's `cut_entry_id` / `layer_id` is not in `layer_settings`.
    pub default_layer: XToolV2LayerSettings,
    /// Per-layer or per-cut-entry overrides keyed by `cut_entry_id` (checked first) or `layer_id`.
    pub layer_settings: BTreeMap<String, XToolV2LayerSettings>,
}

impl XToolV2CompileConfig {
    /// Construct a model-appropriate default compile configuration.
    pub fn for_model(model: XToolV2Model) -> Self {
        let (bed_width_mm, bed_height_mm) = model.default_bed_mm();
        let (frame_power_s, frame_speed_mm_min) = match model {
            XToolV2Model::F2UltraUv => (0, v2_galvo_xf::FRAME_F),
            XToolV2Model::F1 | XToolV2Model::F1Ultra | XToolV2Model::F2Ultra => {
                (v2_galvo_xf::FRAME_S as u16, v2_galvo_xf::FRAME_F)
            }
            XToolV2Model::P2 | XToolV2Model::P2S | XToolV2Model::P3 | XToolV2Model::X1 => {
                (0, 6_000.0)
            }
        };
        Self {
            model,
            bed_width_mm,
            bed_height_mm,
            watts: model.default_watts(),
            material_thickness_mm: 0.0,
            focus_v_mm: None,
            frame_power_s,
            frame_speed_mm_min,
            allow_rotary: false,
            rotary_enabled: false,
            allow_experimental_galvo_z: false,
            position_offset_mm: (0.0, 0.0),
            scale_pct: (0.0, 0.0),
            x1_dot_offset_mm: (0.0, 0.0),
            p3_frame_bed_v_mm: None,
            default_layer: XToolV2LayerSettings::default_for_model(model),
            layer_settings: BTreeMap::new(),
        }
    }

    /// Resolve per-layer settings by `cut_entry_id`, falling back to `layer_id` and `default_layer`.
    pub fn resolve_layer(&self, cut_entry_id: &str, layer_id: &str) -> XToolV2LayerSettings {
        if !cut_entry_id.is_empty()
            && let Some(settings) = self.layer_settings.get(cut_entry_id)
        {
            return settings.clone();
        }
        if !layer_id.is_empty()
            && let Some(settings) = self.layer_settings.get(layer_id)
        {
            return settings.clone();
        }
        self.default_layer.clone()
    }

    /// Validate actual motor destinations, including each rapid and raster run-up.
    pub(crate) fn check_output_point(&self, x: f64, y: f64) -> Result<(), XToolV2CompileError> {
        if !(0.0..=self.bed_width_mm).contains(&x) || !(0.0..=self.bed_height_mm).contains(&y) {
            return Err(XToolV2CompileError::OutOfBounds {
                x,
                y,
                bed_w: self.bed_width_mm,
                bed_h: self.bed_height_mm,
            });
        }
        Ok(())
    }

    /// Apply gantry position offset and percentage scale correction (matching PiLight `Machine::corrected`).
    pub fn corrected(&self, x: f64, y: f64) -> (f64, f64) {
        let sx = 1.0 + self.scale_pct.0 / 100.0;
        let sy = 1.0 + self.scale_pct.1 / 100.0;
        (
            (x + self.position_offset_mm.0) * sx,
            (y + self.position_offset_mm.1) * sy,
        )
    }
}

/// Output produced by [`compile_v2_job`].
#[derive(Debug, Clone, PartialEq)]
pub struct XToolV2CompiledJob {
    pub format: XToolV2JobFormat,
    pub filename: String,
    pub bytes: Vec<u8>,
    pub frame_gcode: String,
    pub estimated_secs: f64,
    /// Bounding box `(min_x, min_y, max_x, max_y)` of burning moves in mm.
    pub bounds_mm: (f64, f64, f64, f64),
}

/// Errors returned by the xTool V2 job and frame compilers.
#[derive(Debug, Error)]
pub enum XToolV2CompileError {
    #[error("xTool V2 execution plan contains no burning moves")]
    EmptyPlan,
    #[error("xTool V2 invalid bed dimensions: {width_mm}x{height_mm} mm")]
    InvalidBedDimensions { width_mm: f64, height_mm: f64 },
    #[error(
        "xTool V2 coordinate ({x:.3}, {y:.3}) mm is outside the {bed_w:.1}x{bed_h:.1} mm workspace"
    )]
    OutOfBounds {
        x: f64,
        y: f64,
        bed_w: f64,
        bed_h: f64,
    },
    #[error("xTool V2 focus out of range: {0}")]
    FocusOutOfRange(String),
    #[error("xTool V2 does not support rotary attachments")]
    RotaryUnsupported,
    #[error(
        "xTool V2 galvo Z-stepping is untested and disabled by default; enable allow_experimental_galvo_z with a measured focus height to opt in"
    )]
    GalvoZSteppingDisabled,
    #[error("xTool V2 unsupported segment or parameter: {0}")]
    UnsupportedFeature(String),
    #[error("xTool V2 archive packaging failed: {0}")]
    ArchiveError(String),
}

/// Compile a Beam Bench [`ExecutionPlan`] into the target xTool V2 machine's native job file
/// (`.xf` tar, `.bgcode`, or `PROCESSING.zip`) along with its frame G-code, duration estimate,
/// and burning bounding box.
pub fn compile_v2_job(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
) -> Result<XToolV2CompiledJob, XToolV2CompileError> {
    compile_v2_job_with_motion(plan, config, |_, _| {})
}

/// Observe the exact section moves and repeat counts passed to the encoder.
/// These are in workspace coordinates before file-specific transformations.
pub fn compile_v2_job_with_motion(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
    mut observe: impl FnMut(&[V2Move], u32),
) -> Result<XToolV2CompiledJob, XToolV2CompileError> {
    validate_common_config(config)?;
    let lowered = lower_plan(plan, config)?;
    let bounds_mm = lowered.bounds_mm.ok_or(XToolV2CompileError::EmptyPlan)?;
    if !config.model.is_galvo() {
        for section in &lowered.sections {
            if section.settings.z_depth_mm != 0. {
                return Err(XToolV2CompileError::UnsupportedFeature(
                    "per-layer Z motion".into(),
                ));
            }
            for mv in &section.moves {
                let (x, y) = config.corrected(mv.x, mv.y);
                config.check_output_point(x, y)?;
            }
        }
    }

    for section in &lowered.sections {
        observe(&section.moves, section.settings.repeat.max(1));
    }
    match config.model.job_format() {
        XToolV2JobFormat::XfTar => {
            v2_galvo_xf::compile_galvo_xf(&lowered, config, bounds_mm, false)
        }
        XToolV2JobFormat::PSeriesBgcode => {
            v2_pseries::compile_pseries_bgcode(&lowered, config, bounds_mm)
        }
        XToolV2JobFormat::X1Zip => v2_x1_zip::compile_x1_zip(&lowered, config, bounds_mm),
    }
}

/// Compile a Beam Bench [`ExecutionPlan`] into plain-text frame G-code for the target xTool V2 machine.
///
/// If the plan contains explicit `PlanSegment::Frame` segments, those paths are traced.
/// Otherwise, the closed bounding-box rectangle of the plan's burning moves is traced.
pub fn compile_v2_frame(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
) -> Result<String, XToolV2CompileError> {
    validate_common_config(config)?;
    let outline = extract_frame_outline(plan, config)?;
    if config.model.is_uv() {
        return Err(XToolV2CompileError::UnsupportedFeature("UV framing".into()));
    }
    match config.model.job_format() {
        XToolV2JobFormat::XfTar => Ok(v2_galvo_xf::galvo_frame_gcode(&outline, config)),
        XToolV2JobFormat::PSeriesBgcode => v2_pseries::compile_pseries_frame(&outline, config),
        XToolV2JobFormat::X1Zip => {
            let focus = v2_x1_zip::X1Focus::from_config(config);
            v2_x1_zip::x1_frame_gcode(&outline, config, focus)
        }
    }
}

pub(crate) fn validate_common_config(
    config: &XToolV2CompileConfig,
) -> Result<(), XToolV2CompileError> {
    if config.rotary_enabled || config.allow_rotary {
        return Err(XToolV2CompileError::RotaryUnsupported);
    }
    if !config.bed_width_mm.is_finite()
        || !config.bed_height_mm.is_finite()
        || config.bed_width_mm <= 0.0
        || config.bed_height_mm <= 0.0
    {
        return Err(XToolV2CompileError::InvalidBedDimensions {
            width_mm: config.bed_width_mm,
            height_mm: config.bed_height_mm,
        });
    }
    if !config.watts.is_finite() || config.watts <= 0.0 {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "laser power rating (watts) must be positive and finite".into(),
        ));
    }
    if !config.frame_speed_mm_min.is_finite() || config.frame_speed_mm_min <= 0.0 {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "frame speed must be positive and finite".into(),
        ));
    }
    Ok(())
}

/// Internal lowered move representation shared across the three xTool V2 backends.
#[derive(Debug, Clone, Copy)]
pub struct V2Move {
    pub x: f64,
    pub y: f64,
    /// Laser power fraction in `0.0..=1.0`.
    pub power: f64,
    /// Feed rate in mm/min.
    pub feed: f64,
    pub rapid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V2RasterKind {
    Fill,
    Image,
}

#[derive(Debug, Clone)]
pub(crate) struct V2Section {
    pub layer_id: String,
    pub cut_entry_id: String,
    pub settings: XToolV2LayerSettings,
    /// Layer nominal speed in mm/s.
    pub speed_mm_s: f64,
    /// Line interval in mm (relevant for raster blocks).
    pub interval_mm: f64,
    /// True for fill / raster operations.
    pub is_fill: bool,
    /// Horizontal raster block kind (None for vectors and angled/vertical rasters).
    pub raster_kind: Option<V2RasterKind>,
    pub is_grayscale: bool,
    pub bidir: bool,
    pub moves: Vec<V2Move>,
}

impl V2Section {
    pub fn max_power(&self) -> f64 {
        self.moves
            .iter()
            .filter(|mv| !mv.rapid && mv.power > 0.0)
            .map(|mv| mv.power)
            .fold(0.0_f64, f64::max)
    }

    pub fn burns(&self) -> bool {
        self.max_power() > 0.0
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LoweredJob {
    pub sections: Vec<V2Section>,
    pub start: (f64, f64),
    pub bounds_mm: Option<(f64, f64, f64, f64)>,
}

impl LoweredJob {
    /// Closed bounding-box rectangle for framing (`border.gcode` / `tmpFrame.gcode`).
    pub fn bounding_outline(&self) -> Vec<(f64, f64)> {
        let Some((x0, y0, x1, y1)) = self.bounds_mm else {
            return Vec::new();
        };
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
    }

    /// Estimate motion duration in seconds (sum of move distances / feeds * 60 * repeat).
    pub fn estimate_motion_secs(&self) -> f64 {
        let mut total = 0.0;
        let mut at: Option<(f64, f64)> = None;
        for s in &self.sections {
            let repeat = s.settings.repeat.max(1) as f64;
            for mv in &s.moves {
                if let Some((x, y)) = at {
                    let dist = (mv.x - x).hypot(mv.y - y);
                    total += dist / mv.feed.max(1.0) * 60.0 * repeat;
                }
                at = Some((mv.x, mv.y));
            }
        }
        total
    }
}

fn check_point(
    x: f64,
    y: f64,
    config: &XToolV2CompileConfig,
) -> Result<(f64, f64), XToolV2CompileError> {
    if !x.is_finite() || !y.is_finite() {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "plan contains a non-finite coordinate".into(),
        ));
    }
    const EPS: f64 = 1e-3;
    if x < -EPS || y < -EPS || x > config.bed_width_mm + EPS || y > config.bed_height_mm + EPS {
        return Err(XToolV2CompileError::OutOfBounds {
            x,
            y,
            bed_w: config.bed_width_mm,
            bed_h: config.bed_height_mm,
        });
    }
    Ok((
        x.clamp(0.0, config.bed_width_mm),
        y.clamp(0.0, config.bed_height_mm),
    ))
}

fn same_point(a: (f64, f64), b: (f64, f64)) -> bool {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    dx * dx + dy * dy <= 1e-18
}

fn update_bounds(bounds: &mut Option<(f64, f64, f64, f64)>, x: f64, y: f64) {
    *bounds = Some(match *bounds {
        None => (x, y, x, y),
        Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
    });
}

#[allow(clippy::too_many_arguments)]
fn push_vector_moves(
    moves: &mut Vec<V2Move>,
    points: impl Iterator<Item = (f64, f64)>,
    power: f64,
    feed: f64,
    rapid_feed: f64,
    perforation: Option<(f64, f64)>,
    config: &XToolV2CompileConfig,
    bounds: &mut Option<(f64, f64, f64, f64)>,
    cancelled: &impl Fn() -> bool,
) -> Result<(), XToolV2CompileError> {
    let mut points = points.peekable();
    let Some(first) = points.next() else {
        return Ok(());
    };
    if points.peek().is_none() || power <= 0. {
        return Ok(());
    }
    let (x0, y0) = check_point(first.0, first.1, config)?;
    moves.push(V2Move {
        x: x0,
        y: y0,
        power: 0.0,
        feed: rapid_feed,
        rapid: true,
    });
    update_bounds(bounds, x0, y0);

    if let Some((on_ms, off_ms)) = perforation {
        let on_dist = feed / 60_000.0 * on_ms;
        let off_dist = feed / 60_000.0 * off_ms;
        if on_dist > 1e-6 && off_dist > 1e-6 {
            let mut in_on_phase = true;
            let mut remaining = on_dist;
            let mut previous = (x0, y0);
            for (i, (px, py)) in points.enumerate() {
                if i.is_multiple_of(1024) {
                    check_cancelled(cancelled)?;
                }
                let (ax, ay) = previous;
                let (bx, by) = check_point(px, py, config)?;
                previous = (bx, by);
                let seg_len = (bx - ax).hypot(by - ay);
                if seg_len < 1e-9 {
                    continue;
                }
                let ux = (bx - ax) / seg_len;
                let uy = (by - ay) / seg_len;
                let mut traveled = 0.0;
                while traveled < seg_len - 1e-9 {
                    if moves.len().is_multiple_of(1024) {
                        check_cancelled(cancelled)?;
                    }
                    let step = remaining.min(seg_len - traveled);
                    traveled += step;
                    let nx = ax + ux * traveled;
                    let ny = ay + uy * traveled;
                    if in_on_phase {
                        moves.push(V2Move {
                            x: nx,
                            y: ny,
                            power,
                            feed,
                            rapid: false,
                        });
                        update_bounds(bounds, nx, ny);
                    } else {
                        moves.push(V2Move {
                            x: nx,
                            y: ny,
                            power: 0.0,
                            feed: rapid_feed,
                            rapid: true,
                        });
                    }
                    remaining -= step;
                    if remaining <= 1e-9 {
                        in_on_phase = !in_on_phase;
                        remaining = if in_on_phase { on_dist } else { off_dist };
                    }
                }
            }
            return Ok(());
        }
    }

    for (i, (px, py)) in points.enumerate() {
        if i.is_multiple_of(1024) {
            check_cancelled(cancelled)?;
        }
        let (x, y) = check_point(px, py, config)?;
        moves.push(V2Move {
            x,
            y,
            power,
            feed,
            rapid: false,
        });
        update_bounds(bounds, x, y);
    }
    Ok(())
}

fn pixel_power_fraction(pixel: u8, min_pct: f64, max_pct: f64) -> f64 {
    let min_f = (min_pct.clamp(0.0, 100.0)) / 100.0;
    let max_f = (max_pct.clamp(0.0, 100.0)) / 100.0;
    if min_f >= max_f {
        return max_f;
    }
    min_f + (f64::from(pixel) / 255.0) * (max_f - min_f)
}

fn raster_point_to_world(
    local_x: f64,
    local_y: f64,
    scan_axis: ScanAxis,
    scan_angle_deg: f64,
    scan_origin: (f64, f64),
) -> (f64, f64) {
    let absolute_angle = scan_angle_deg.abs();
    let is_cardinal = absolute_angle < 0.5
        || (absolute_angle - 90.0).abs() < 0.5
        || (absolute_angle - 180.0).abs() < 0.5
        || (absolute_angle - 270.0).abs() < 0.5
        || (absolute_angle - 360.0).abs() < 0.5;
    if !is_cardinal {
        let angle = scan_angle_deg.to_radians();
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        return (
            scan_origin.0 + local_x * cos_a - local_y * sin_a,
            scan_origin.1 + local_x * sin_a + local_y * cos_a,
        );
    }
    match scan_axis {
        ScanAxis::Horizontal => (local_x, local_y),
        ScanAxis::Vertical => (local_y, local_x),
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_raster_segment(
    scanlines: &[beambench_planner::Scanline],
    line_interval_mm: f64,
    direction_mode: DirectionMode,
    power_mode: PowerMode,
    speed_mm_min: f64,
    layer_id: &str,
    cut_entry_id: &str,
    scan_angle_deg: f64,
    scan_origin: (f64, f64),
    overscan_mm: f64,
    outlines_empty: bool,
    scan_axis: ScanAxis,
    power_max_percent: f64,
    power_min_percent: f64,
    ramp_length_mm: f64,
    rapid_feed: f64,
    config: &XToolV2CompileConfig,
    bounds: &mut Option<(f64, f64, f64, f64)>,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<V2Section>, XToolV2CompileError> {
    if !speed_mm_min.is_finite() || speed_mm_min <= 0.0 {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "raster segment speed must be positive and finite".into(),
        ));
    }
    let max_power = (power_max_percent.clamp(0.0, 100.0)) / 100.0;
    if max_power <= 0.0 || scanlines.is_empty() {
        return Ok(None);
    }

    let is_horizontal =
        scan_axis == ScanAxis::Horizontal && scan_angle_deg.rem_euclid(180.0).abs() < 1e-6;
    let raster_kind = if is_horizontal {
        Some(if outlines_empty {
            V2RasterKind::Image
        } else {
            V2RasterKind::Fill
        })
    } else {
        None
    };

    // Apply model-specific horizontal raster rules (matching PiLight's p3_layer_for_job
    // and x1_layer_for_job): X1 caps scan speed at 600 mm/s and enforces v^2/2727 + 7 mm
    // run-up; P3 enforces its minimum raster_overscan(speed) run-up.
    let effective_speed_mm_min = if config.model == XToolV2Model::X1 && raster_kind.is_some() {
        speed_mm_min.min(v2_x1_zip::X1_MAX_RASTER_SPEED * 60.0)
    } else {
        speed_mm_min
    };
    let effective_speed_mm_s = effective_speed_mm_min / 60.0;
    let min_overscan = if raster_kind.is_some() {
        match config.model {
            XToolV2Model::P3 => v2_pseries::raster_overscan(effective_speed_mm_s),
            XToolV2Model::X1 => v2_x1_zip::x1_raster_overscan(effective_speed_mm_s),
            _ => 0.0,
        }
    } else {
        0.0
    };
    let overscan = overscan_mm.max(min_overscan).max(0.0);
    // Short row-to-row hops stay as laser-off G1 moves so X1/P3 raster blocks flow smoothly.
    let near_hop = (2.0 * overscan + 4.0 * line_interval_mm.max(0.01)).max(5.0);

    let mut moves = Vec::new();
    let to_world = |local_x: f64, local_y: f64| -> Result<(f64, f64), XToolV2CompileError> {
        let (wx, wy) =
            raster_point_to_world(local_x, local_y, scan_axis, scan_angle_deg, scan_origin);
        check_point(wx, wy, config)
    };
    let push_row_entry = |moves: &mut Vec<V2Move>, x: f64, y: f64| {
        let is_short_hop = moves
            .last()
            .is_some_and(|prev| (x - prev.x).hypot(y - prev.y) <= near_hop);
        if is_short_hop {
            moves.push(V2Move {
                x,
                y,
                power: 0.0,
                feed: effective_speed_mm_min,
                rapid: false,
            });
        } else {
            moves.push(V2Move {
                x,
                y,
                power: 0.0,
                feed: rapid_feed,
                rapid: true,
            });
        }
    };

    for scanline in scanlines {
        check_cancelled(cancelled)?;
        if scanline.runs.is_empty() {
            continue;
        }
        let is_ltr = matches!(scanline.direction, ScanDirection::LeftToRight);
        let direction = if is_ltr { 1.0 } else { -1.0 };
        let mut runs: Vec<_> = scanline.runs.iter().collect();
        runs.sort_by(|a, b| {
            let a_min = a.start_x_mm.min(a.end_x_mm);
            let b_min = b.start_x_mm.min(b.end_x_mm);
            if is_ltr {
                a_min.total_cmp(&b_min)
            } else {
                b_min.total_cmp(&a_min)
            }
        });

        let directed_bounds = |run: &ScanRun| {
            let min = run.start_x_mm.min(run.end_x_mm);
            let max = run.start_x_mm.max(run.end_x_mm);
            if is_ltr { (min, max) } else { (max, min) }
        };

        let (row_start, _) = directed_bounds(&runs[0]);
        let (_, row_end) = directed_bounds(&runs[runs.len() - 1]);
        let overscan_start = row_start - direction * overscan;
        let overscan_end = row_end + direction * overscan;

        if overscan > 0.0 {
            let (ox, oy) = to_world(overscan_start, scanline.y_mm)?;
            push_row_entry(&mut moves, ox, oy);
            let (sx, sy) = to_world(row_start, scanline.y_mm)?;
            moves.push(V2Move {
                x: sx,
                y: sy,
                power: 0.0,
                feed: effective_speed_mm_min,
                rapid: false,
            });
        } else {
            let (sx, sy) = to_world(row_start, scanline.y_mm)?;
            push_row_entry(&mut moves, sx, sy);
        }

        let mut current_pos = row_start;
        for (index, run) in runs.into_iter().enumerate() {
            if index.is_multiple_of(1024) {
                check_cancelled(cancelled)?;
            }
            let (run_start, run_end) = directed_bounds(&run);
            if (run_start - current_pos).abs() > 1e-9 {
                let (gx, gy) = to_world(run_start, scanline.y_mm)?;
                moves.push(V2Move {
                    x: gx,
                    y: gy,
                    power: 0.0,
                    feed: effective_speed_mm_min,
                    rapid: false,
                });
            }
            let (bsx, bsy) = to_world(run_start, scanline.y_mm)?;
            update_bounds(bounds, bsx, bsy);

            match power_mode {
                PowerMode::Binary => {
                    let min_f = (power_min_percent.clamp(0.0, 100.0)) / 100.0;
                    for seg in beambench_planner::ramp::expand_threshold_run(
                        run_start,
                        run_end,
                        ramp_length_mm,
                    ) {
                        let p = if min_f >= max_power {
                            max_power
                        } else {
                            min_f + seg.power_fraction.clamp(0.0, 1.0) * (max_power - min_f)
                        };
                        let (ex, ey) = to_world(seg.end_x_mm, scanline.y_mm)?;
                        moves.push(V2Move {
                            x: ex,
                            y: ey,
                            power: p,
                            feed: effective_speed_mm_min,
                            rapid: false,
                        });
                        if p > 0.0 {
                            update_bounds(bounds, ex, ey);
                        }
                    }
                }
                PowerMode::Grayscale if run.power_values.is_empty() => {
                    let (ex, ey) = to_world(run_end, scanline.y_mm)?;
                    moves.push(V2Move {
                        x: ex,
                        y: ey,
                        power: max_power,
                        feed: effective_speed_mm_min,
                        rapid: false,
                    });
                    update_bounds(bounds, ex, ey);
                }
                PowerMode::Grayscale => {
                    let mut powers = run.power_values.clone();
                    if !is_ltr {
                        powers.reverse();
                    }
                    let pixel_width = (run_end - run_start) / powers.len() as f64;
                    let mut group_power = powers[0];
                    for index in 1..=powers.len() {
                        if index.is_multiple_of(4096) {
                            check_cancelled(cancelled)?;
                        }
                        if index == powers.len() || powers[index] != group_power {
                            let end_pos = run_start + index as f64 * pixel_width;
                            let p = pixel_power_fraction(
                                group_power,
                                power_min_percent,
                                power_max_percent,
                            );
                            let (ex, ey) = to_world(end_pos, scanline.y_mm)?;
                            moves.push(V2Move {
                                x: ex,
                                y: ey,
                                power: p,
                                feed: effective_speed_mm_min,
                                rapid: false,
                            });
                            if p > 0.0 {
                                update_bounds(bounds, ex, ey);
                            }
                            if index < powers.len() {
                                group_power = powers[index];
                            }
                        }
                    }
                }
            }
            current_pos = run_end;
        }

        if overscan > 0.0 {
            let (ox, oy) = to_world(overscan_end, scanline.y_mm)?;
            moves.push(V2Move {
                x: ox,
                y: oy,
                power: 0.0,
                feed: effective_speed_mm_min,
                rapid: false,
            });
        }
    }

    if moves.is_empty() {
        return Ok(None);
    }

    Ok(Some(V2Section {
        layer_id: layer_id.to_string(),
        cut_entry_id: cut_entry_id.to_string(),
        settings: config.resolve_layer(cut_entry_id, layer_id),
        speed_mm_s: effective_speed_mm_s,
        interval_mm: line_interval_mm.max(0.01),
        is_fill: true,
        raster_kind,
        is_grayscale: power_mode == PowerMode::Grayscale,
        bidir: direction_mode == DirectionMode::Bidirectional,
        moves,
    }))
}

pub(crate) fn lower_plan(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
) -> Result<LoweredJob, XToolV2CompileError> {
    lower_with_steps(plan, config, None)
}

pub(crate) fn lower_with_steps(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
    focus_steps: Option<&BTreeMap<String, f64>>,
) -> Result<LoweredJob, XToolV2CompileError> {
    lower_cancellable(plan, config, focus_steps, &|| false)
}

fn check_cancelled(cancelled: &impl Fn() -> bool) -> Result<(), XToolV2CompileError> {
    if cancelled() {
        Err(XToolV2CompileError::ArchiveError("Job cancelled".into()))
    } else {
        Ok(())
    }
}

pub(crate) fn lower_cancellable(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
    focus_steps: Option<&BTreeMap<String, f64>>,
    cancelled: &impl Fn() -> bool,
) -> Result<LoweredJob, XToolV2CompileError> {
    if !plan.failed_entries.is_empty() {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "one or more operations failed planning".into(),
        ));
    }
    if focus_steps.is_some()
        && plan.segments.iter().any(|s| {
            s.depth_pass().is_some()
                || !matches!(
                    s,
                    PlanSegment::Travel { .. }
                        | PlanSegment::Vector { .. }
                        | PlanSegment::GalvoPath { .. }
                )
        })
    {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "relative focus needs ordinary vector passes".into(),
        ));
    }
    if focus_steps.is_none() && plan.requires_z_or_depth_passes() {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "Z stepping or 3D Sliced".into(),
        ));
    }
    if plan.has_pierce_pauses() {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "powered pierce pauses".into(),
        ));
    }
    let rapid_feed = if config.model.is_galvo() {
        180_000.0
    } else {
        30_000.0
    };
    let mut sections: Vec<V2Section> = Vec::new();
    let mut bounds: Option<(f64, f64, f64, f64)> = None;

    let resolve =
        |cut_entry_id: &str, layer_id: &str, pass: u32| -> Result<_, XToolV2CompileError> {
            let mut settings = config.resolve_layer(cut_entry_id, layer_id);
            if let Some(steps) = focus_steps {
                let step = *steps.get(cut_entry_id).ok_or_else(|| {
                    XToolV2CompileError::UnsupportedFeature("missing focus entry".into())
                })?;
                let min = if config.model == XToolV2Model::P3 {
                    0.1
                } else {
                    0.01
                };
                if !step.is_finite()
                    || (step != 0. && !(min..=3.).contains(&-step))
                    || settings.repeat != 1
                    || settings.z_depth_mm != 0.
                {
                    return Err(XToolV2CompileError::UnsupportedFeature(
                        "invalid relative focus step or repeat".into(),
                    ));
                }
                settings.z_depth_mm = -step * f64::from(pass);
            }
            Ok(settings)
        };
    for segment in &plan.segments {
        check_cancelled(cancelled)?;
        match segment {
            PlanSegment::Travel { .. } | PlanSegment::Frame { .. } => {}
            PlanSegment::OffsetFill { .. } => {
                return Err(XToolV2CompileError::UnsupportedFeature(
                    "unresolved Offset Fill".into(),
                ));
            }
            PlanSegment::Vector {
                polyline,
                closed,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                perforation_enabled,
                perforation_on_ms,
                perforation_off_ms,
                ..
            } => {
                if !speed_mm_min.is_finite() || *speed_mm_min <= 0.0 {
                    return Err(XToolV2CompileError::UnsupportedFeature(
                        "vector segment speed must be positive and finite".into(),
                    ));
                }
                let power = (power_percent.clamp(0.0, 100.0)) / 100.0;
                if polyline.len() < 2 || power <= 0.0 {
                    continue;
                }
                let first = (polyline[0].x, polyline[0].y);
                let last = polyline.last().unwrap();
                let closing = (*closed && !same_point(first, (last.x, last.y))).then_some(first);
                let pts = polyline.iter().map(|p| (p.x, p.y)).chain(closing);
                let settings = resolve(cut_entry_id, layer_id, segment.wait().pass)?;
                let can_merge = sections.last().is_some_and(|last| {
                    !last.is_fill
                        && last.layer_id == *layer_id
                        && last.cut_entry_id == *cut_entry_id
                        && last.settings == settings
                });
                if !can_merge {
                    sections.push(V2Section {
                        layer_id: layer_id.clone(),
                        cut_entry_id: cut_entry_id.clone(),
                        settings,
                        speed_mm_s: speed_mm_min / 60.0,
                        interval_mm: 0.1,
                        is_fill: false,
                        raster_kind: None,
                        is_grayscale: false,
                        bidir: false,
                        moves: Vec::new(),
                    });
                }
                let perf =
                    (*perforation_enabled && *perforation_on_ms > 0.0 && *perforation_off_ms > 0.0)
                        .then_some((*perforation_on_ms, *perforation_off_ms));
                let section = sections.last_mut().unwrap();
                push_vector_moves(
                    &mut section.moves,
                    pts,
                    power,
                    *speed_mm_min,
                    rapid_feed,
                    perf,
                    config,
                    &mut bounds,
                    cancelled,
                )?;
            }
            PlanSegment::Dot { .. } => {
                return Err(XToolV2CompileError::UnsupportedFeature(
                    "Dot Mode is not supported on xTool v2 controllers".into(),
                ));
            }
            PlanSegment::GalvoPath {
                path,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                ..
            } => {
                if !speed_mm_min.is_finite() || *speed_mm_min <= 0.0 {
                    return Err(XToolV2CompileError::UnsupportedFeature(
                        "galvo path speed must be positive and finite".into(),
                    ));
                }
                let power = (power_percent.clamp(0.0, 100.0)) / 100.0;
                if path.count() < 2 || power <= 0.0 {
                    continue;
                }
                let pts = path.points().map(|p| (p.x, p.y));
                let settings = resolve(cut_entry_id, layer_id, segment.wait().pass)?;
                let can_merge = sections.last().is_some_and(|last| {
                    !last.is_fill
                        && last.layer_id == *layer_id
                        && last.cut_entry_id == *cut_entry_id
                        && last.settings == settings
                });
                if !can_merge {
                    sections.push(V2Section {
                        layer_id: layer_id.clone(),
                        cut_entry_id: cut_entry_id.clone(),
                        settings,
                        speed_mm_s: speed_mm_min / 60.0,
                        interval_mm: 0.1,
                        is_fill: false,
                        raster_kind: None,
                        is_grayscale: false,
                        bidir: false,
                        moves: Vec::new(),
                    });
                }
                let section = sections.last_mut().unwrap();
                push_vector_moves(
                    &mut section.moves,
                    pts,
                    power,
                    *speed_mm_min,
                    rapid_feed,
                    None,
                    config,
                    &mut bounds,
                    cancelled,
                )?;
            }
            PlanSegment::Raster {
                scanlines,
                line_interval_mm,
                direction_mode,
                power_mode,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                scan_angle_deg,
                scan_origin,
                overscan_mm,
                outlines,
                scan_axis,
                power_max_percent,
                power_min_percent,
                ramp_length_mm,
                ..
            } => {
                if let Some(section) = lower_raster_segment(
                    scanlines,
                    *line_interval_mm,
                    *direction_mode,
                    *power_mode,
                    *speed_mm_min,
                    layer_id,
                    cut_entry_id,
                    *scan_angle_deg,
                    (scan_origin.x, scan_origin.y),
                    *overscan_mm,
                    outlines.is_empty(),
                    *scan_axis,
                    *power_max_percent,
                    *power_min_percent,
                    *ramp_length_mm,
                    rapid_feed,
                    config,
                    &mut bounds,
                    cancelled,
                )? {
                    sections.push(section);
                }
            }
        }
    }

    sections.retain(V2Section::burns);
    if sections.is_empty() || bounds.is_none() {
        return Err(XToolV2CompileError::EmptyPlan);
    }

    if focus_steps.is_some()
        && (sections[0].settings.z_depth_mm != 0.
            || !sections.iter().any(|s| s.settings.z_depth_mm > 0.))
    {
        return Err(XToolV2CompileError::UnsupportedFeature(
            "expected a surface pass followed by a focus change".into(),
        ));
    }

    Ok(LoweredJob {
        sections,
        start: (0.0, 0.0),
        bounds_mm: bounds,
    })
}

fn extract_frame_outline(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
) -> Result<Vec<(f64, f64)>, XToolV2CompileError> {
    let mut explicit = Vec::new();
    for segment in &plan.segments {
        if let PlanSegment::Frame { path, .. } = segment {
            for pt in path {
                if !pt.x.is_finite() || !pt.y.is_finite() {
                    return Err(XToolV2CompileError::UnsupportedFeature(
                        "frame path contains a non-finite coordinate".into(),
                    ));
                }
                explicit.push((pt.x, pt.y));
            }
        }
    }
    if explicit.len() >= 2 {
        return Ok(explicit);
    }
    let lowered = lower_plan(plan, config)?;
    let outline = lowered.bounding_outline();
    if outline.len() < 2 {
        return Err(XToolV2CompileError::EmptyPlan);
    }
    Ok(outline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use chrono::Utc;
    use uuid::Uuid;

    fn empty_plan() -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "v2-test".into(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::zero(), Point2D::zero()),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: Vec::new(),
            layer_order: Vec::new(),
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    fn square_plan(x0: f64, y0: f64, x1: f64, y1: f64) -> ExecutionPlan {
        let mut plan = empty_plan();
        plan.bounds = Bounds::new(Point2D::new(x0, y0), Point2D::new(x1, y1));
        plan.segments.push(PlanSegment::Vector {
            polyline: vec![
                Point2D::new(x0, y0),
                Point2D::new(x1, y0),
                Point2D::new(x1, y1),
                Point2D::new(x0, y1),
            ],
            closed: true,
            power_percent: 25.0,
            speed_mm_min: 6_000.0,
            layer_id: "layer-1".into(),
            cut_entry_id: "cut-1".into(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        });
        plan
    }

    #[test]
    fn refuses_empty_plan_for_all_models() {
        let plan = empty_plan();
        for model in [
            XToolV2Model::F1,
            XToolV2Model::F1Ultra,
            XToolV2Model::F2Ultra,
            XToolV2Model::F2UltraUv,
            XToolV2Model::P2,
            XToolV2Model::P2S,
            XToolV2Model::P3,
            XToolV2Model::X1,
        ] {
            let cfg = XToolV2CompileConfig::for_model(model);
            assert!(matches!(
                compile_v2_job(&plan, &cfg),
                Err(XToolV2CompileError::EmptyPlan)
            ));
            assert!(matches!(
                compile_v2_frame(&plan, &cfg),
                Err(XToolV2CompileError::EmptyPlan)
            ));
        }
    }

    #[test]
    fn refuses_rotary_on_all_models() {
        let plan = square_plan(10.0, 10.0, 30.0, 30.0);
        for model in [
            XToolV2Model::F1,
            XToolV2Model::F2Ultra,
            XToolV2Model::F2UltraUv,
            XToolV2Model::P2S,
            XToolV2Model::P3,
            XToolV2Model::X1,
        ] {
            let mut cfg = XToolV2CompileConfig::for_model(model);
            cfg.rotary_enabled = true;
            assert!(matches!(
                compile_v2_job(&plan, &cfg),
                Err(XToolV2CompileError::RotaryUnsupported)
            ));
            assert!(matches!(
                compile_v2_frame(&plan, &cfg),
                Err(XToolV2CompileError::RotaryUnsupported)
            ));

            let mut cfg_allow = XToolV2CompileConfig::for_model(model);
            cfg_allow.allow_rotary = true;
            assert!(matches!(
                compile_v2_job(&plan, &cfg_allow),
                Err(XToolV2CompileError::RotaryUnsupported)
            ));
        }
    }

    #[test]
    fn refuses_unsupported_segments_and_compensated_out_of_bed_motion() {
        let plan = square_plan(1., 5., 10., 20.);
        for model in [
            XToolV2Model::P2,
            XToolV2Model::P2S,
            XToolV2Model::P3,
            XToolV2Model::X1,
        ] {
            let mut cfg = XToolV2CompileConfig::for_model(model);
            cfg.position_offset_mm = (-2., 0.);
            assert!(matches!(
                compile_v2_job(&plan, &cfg),
                Err(XToolV2CompileError::OutOfBounds { .. })
            ));
            cfg.position_offset_mm = (0., 0.);
            cfg.scale_pct = (0., f64::NAN);
            assert!(matches!(
                compile_v2_job(&plan, &cfg),
                Err(XToolV2CompileError::OutOfBounds { .. })
            ));
        }
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F1);
        let mut unsupported = plan.clone();
        unsupported.segments.push(PlanSegment::OffsetFill {
            layer_id: "fill".into(),
            object_id: "hole".into(),
            offset_mm: 1.,
            angle_deg: 0.,
        });
        assert!(matches!(
            compile_v2_job(&unsupported, &cfg),
            Err(XToolV2CompileError::UnsupportedFeature(_))
        ));
        for wait in [
            beambench_planner::PlanWait {
                pass: 1,
                ..Default::default()
            },
            beambench_planner::PlanWait {
                end_pause_ms: 50,
                ..Default::default()
            },
        ] {
            let mut unsupported = plan.clone();
            *unsupported.segments[0].wait_mut().unwrap() = wait;
            assert!(matches!(
                compile_v2_job(&unsupported, &cfg),
                Err(XToolV2CompileError::UnsupportedFeature(_))
            ));
        }
    }

    #[test]
    fn x1_frame_rejects_nonfinite_head_coordinates_before_clamping() {
        let plan = square_plan(1., 5., 10., 20.);
        let mut cfg = XToolV2CompileConfig::for_model(XToolV2Model::X1);
        assert!(compile_v2_frame(&plan, &cfg).is_ok());
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            cfg.scale_pct = (0., invalid);
            assert!(compile_v2_frame(&plan, &cfg).is_err());
            cfg.scale_pct = (0., 0.);
            cfg.position_offset_mm = (invalid, 0.);
            assert!(compile_v2_frame(&plan, &cfg).is_err());
            cfg.position_offset_mm = (0., 0.);
            cfg.x1_dot_offset_mm = (0., invalid);
            assert!(compile_v2_frame(&plan, &cfg).is_err());
            assert!(compile_v2_job(&plan, &cfg).is_err());
            cfg.x1_dot_offset_mm = (0., 0.);
        }
    }

    #[test]
    fn refuses_out_of_bounds_coordinates() {
        let plan = square_plan(10.0, 10.0, 250.0, 30.0);
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
        assert!(matches!(
            compile_v2_job(&plan, &cfg),
            Err(XToolV2CompileError::OutOfBounds { .. })
        ));
    }

    #[test]
    fn compiles_explicit_frame_segment_without_burning_moves() {
        let mut plan = empty_plan();
        plan.segments.push(PlanSegment::Frame {
            path: vec![
                Point2D::new(20.0, 20.0),
                Point2D::new(50.0, 20.0),
                Point2D::new(50.0, 50.0),
                Point2D::new(20.0, 50.0),
                Point2D::new(20.0, 20.0),
            ],
            power_percent: 0.0,
            speed_mm_min: 6_000.0,
        });
        let cfg = XToolV2CompileConfig::for_model(XToolV2Model::F2Ultra);
        let frame = compile_v2_frame(&plan, &cfg).unwrap();
        assert!(frame.contains("# GS004-4 HEAD"));
        assert!(frame.contains("G0X20Y20"));
        assert!(frame.contains("G1X50Y20S64F1440000"));
        // Still fails as a burn job because Frame segments don't burn.
        assert!(matches!(
            compile_v2_job(&plan, &cfg),
            Err(XToolV2CompileError::EmptyPlan)
        ));
    }
}
