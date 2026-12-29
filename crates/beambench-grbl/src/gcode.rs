//! G-code generation from ExecutionPlan segments.

use crate::error::GrblError;
use beambench_common::geometry::Point2D;
use beambench_core::{
    CustomGcodeDialect, FinishPosition, FocusTestZMode, GcodeLaserSource, LayerPowerMode,
    RotaryAxis, TransferMode,
};
use beambench_planner::{
    ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, Scanline, z_offset_command,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LumosHead {
    Fiber,
    Diode,
}

/// Configuration for G-code generation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcodeConfig {
    /// Live GRBL identity capability only. Never accepted from saved settings.
    #[serde(skip)]
    pub raster_cluster_limit: u8,
    /// Only set by the stock Nano Duo profile. These M codes have other
    /// meanings on unrelated controllers.
    #[serde(skip)]
    pub nano_duo_job_boundaries: bool,
    /// Stock Lumos fiber and interchangeable diode heads only.
    #[serde(skip)]
    pub lumos_head: Option<LumosHead>,
    /// Only the Marlin adapter requests millisecond P words. Keep raw
    /// user commands and templates in their own dialect.
    #[serde(skip)]
    pub dwell_milliseconds: bool,
    pub laser_mode: bool,
    pub use_relative_coords: bool,
    /// Custom G-code lines injected after the preamble (before any segments).
    #[serde(default)]
    pub gcode_prefix: String,
    /// Custom G-code lines injected before the postamble (after all segments).
    #[serde(default)]
    pub gcode_suffix: String,
    /// Where the laser moves after the job completes.
    #[serde(default)]
    pub finish_position: FinishPosition,
    /// Custom X coordinate for FinishPosition::CustomXY.
    #[serde(default)]
    pub finish_x: Option<f64>,
    /// Custom Y coordinate for FinishPosition::CustomXY.
    #[serde(default)]
    pub finish_y: Option<f64>,
    /// Use constant power (M3) instead of dynamic power (M4).
    #[serde(default)]
    pub use_constant_power: bool,
    /// Repeat S value on every G1 line.
    #[serde(default)]
    pub emit_s_every_g1: bool,
    /// Maximum controller S-value that represents 100% power.
    pub s_value_max: u32,
    /// Use rapid G0 moves for overscan approach moves.
    pub use_g0_for_overscan: bool,
    /// Flattened scanning-offset table: (speed_mm_min, offset_mm) pairs, sorted by speed.
    #[serde(default)]
    pub scanning_offsets: Vec<(f64, f64)>,
    /// Whether scanning-offset compensation is active.
    #[serde(default)]
    pub enable_scanning_offset: bool,
    /// Cut-entry IDs whose generated segments should run with air assist enabled.
    #[serde(default)]
    pub air_assist_cut_entry_ids: Vec<String>,
    /// Air-assist command emitted when entering air-enabled GRBL output.
    #[serde(default = "default_air_assist_on_gcode")]
    pub air_assist_on_gcode: String,
    /// Air-assist command emitted when leaving air-enabled GRBL output.
    #[serde(default = "default_air_assist_off_gcode")]
    pub air_assist_off_gcode: String,
    /// Delay after every air-on command, in milliseconds.
    #[serde(default)]
    pub air_assist_on_delay_ms: u32,
    /// GRBL streaming mode.
    #[serde(default)]
    pub transfer_mode: TransferMode,
    /// Whether generated GRBL should emit Z moves for cut-entry offsets.
    #[serde(default)]
    pub z_moves_enabled: bool,
    /// Controlled feed rate for Z moves, in mm/min.
    #[serde(default = "default_z_move_feed_mm_min")]
    pub z_move_feed_mm_min: f64,
    /// Base absolute Z target before per-entry offsets are applied.
    #[serde(default)]
    pub z_base_mm: f64,
    /// Z movement interpretation for per-entry offsets.
    #[serde(default)]
    pub z_mode: FocusTestZMode,
    /// Invert Z offset and per-pass step direction for rising-bed vs. lowering-head machines.
    #[serde(default)]
    pub z_reverse_direction: bool,
    /// Keep current Z depth across consecutive entries instead of retracting
    /// to starting Z between distinct cut entries.
    #[serde(default = "default_optimize_z_moves")]
    pub optimize_z_moves: bool,
    /// Cut-entry IDs and their configured Z offsets in mm.
    #[serde(default)]
    pub z_offset_cut_entry_ids: Vec<(String, f64)>,
    /// Cut-entry IDs and their incremental Z focus step per pass in mm.
    #[serde(default)]
    pub z_step_per_pass_cut_entry_ids: Vec<(String, f64)>,
    /// Optional per-cut-entry power mode overrides (`M4` dynamic vs `M3` constant).
    #[serde(default)]
    pub power_mode_cut_entry_ids: Vec<(String, LayerPowerMode)>,
    /// Optional runtime rotary mapping. Artwork remains expressed in surface
    /// millimetres; this transform maps the rotary dimension to controller
    /// coordinates at emission time.
    #[serde(default)]
    pub rotary: Option<RotaryGcodeConfig>,
    /// Selectable laser sources on a multi-source G-code machine (empty on single-source machines).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gcode_sources: Vec<GcodeLaserSource>,
    /// Cut-entry IDs and their configured G-code laser source IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gcode_source_cut_entry_ids: Vec<(String, String)>,
    /// Explicit laser source ID for framing jobs on multi-source G-code profiles
    /// (e.g. visible 450 nm diode when burn layers use invisible IR).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_gcode_source_id: Option<String>,
    /// Optional custom G-code template dialect (Safe Template Mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_dialect: Option<CustomGcodeDialect>,
}

/// Runtime values needed to map a 2D surface plan onto a rotary controller
/// axis without changing the controller's persistent firmware settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RotaryGcodeConfig {
    pub axis: RotaryAxis,
    /// Controller-coordinate millimetres per surface millimetre. Negative
    /// values reverse rotary direction.
    pub command_scale: f64,
    /// Plan-space point placed at the live rotary starting position.
    pub surface_origin_x_mm: f64,
    pub surface_origin_y_mm: f64,
    /// Current work-coordinate position of the controller axis used by the
    /// rotary. This keeps absolute G-code continuous with the live machine.
    pub axis_origin_mm: f64,
}

fn default_air_assist_on_gcode() -> String {
    "M7".to_string()
}

fn default_air_assist_off_gcode() -> String {
    "M9".to_string()
}

fn default_z_move_feed_mm_min() -> f64 {
    300.0
}

fn default_optimize_z_moves() -> bool {
    true
}

impl GcodeConfig {
    /// Framing and positioning can reuse the engraving profile. Only wrap
    /// marking jobs whose source and start/end commands are still stock.
    pub fn is_nano_duo_job(&self, plan: &ExecutionPlan) -> bool {
        self.nano_duo_job_boundaries
            && self.rotary.is_none()
            && self.custom_dialect.is_none()
            && self.gcode_suffix.is_empty()
            && self.gcode_sources.is_empty()
            && matches!(
                self.gcode_prefix.as_str(),
                beambench_core::machine_profile::LONGER_NANO_DUO_BLUE_HEADER
                    | beambench_core::machine_profile::LONGER_NANO_DUO_INFRARED_HEADER
            )
            && !plan
                .segments
                .iter()
                .any(|s| matches!(s, PlanSegment::Frame { .. }))
            && plan.segments.iter().any(|s| {
                matches!(
                    s,
                    PlanSegment::Vector { .. }
                        | PlanSegment::Raster { .. }
                        | PlanSegment::Dot { .. }
                )
            })
    }
}

impl Default for GcodeConfig {
    fn default() -> Self {
        Self {
            nano_duo_job_boundaries: false,
            lumos_head: None,
            dwell_milliseconds: false,
            laser_mode: true,
            raster_cluster_limit: 0,
            use_relative_coords: false,
            gcode_prefix: String::new(),
            gcode_suffix: String::new(),
            finish_position: FinishPosition::Origin,
            finish_x: None,
            finish_y: None,
            use_constant_power: false,
            emit_s_every_g1: false,
            s_value_max: 1000,
            use_g0_for_overscan: true,
            scanning_offsets: Vec::new(),
            enable_scanning_offset: false,
            air_assist_cut_entry_ids: Vec::new(),
            air_assist_on_gcode: default_air_assist_on_gcode(),
            air_assist_off_gcode: default_air_assist_off_gcode(),
            air_assist_on_delay_ms: 0,
            transfer_mode: TransferMode::Buffered,
            z_moves_enabled: false,
            z_move_feed_mm_min: default_z_move_feed_mm_min(),
            z_base_mm: 0.0,
            z_mode: FocusTestZMode::AbsoluteWorkCoord,
            z_reverse_direction: false,
            optimize_z_moves: default_optimize_z_moves(),
            z_offset_cut_entry_ids: Vec::new(),
            z_step_per_pass_cut_entry_ids: Vec::new(),
            power_mode_cut_entry_ids: Vec::new(),
            rotary: None,
            gcode_sources: Vec::new(),
            gcode_source_cut_entry_ids: Vec::new(),
            frame_gcode_source_id: None,
            custom_dialect: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct MappedPoint {
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    a: Option<f64>,
}

impl MappedPoint {
    fn words(self) -> String {
        let mut words = Vec::with_capacity(4);
        if let Some(x) = self.x {
            words.push(format!("X{x:.3}"));
        }
        if let Some(y) = self.y {
            words.push(format!("Y{y:.3}"));
        }
        if let Some(z) = self.z {
            words.push(format!("Z{z:.3}"));
        }
        if let Some(a) = self.a {
            words.push(format!("A{a:.3}"));
        }
        words.join(" ")
    }
}

fn validate_rotary_config(config: &GcodeConfig) -> Result<(), GrblError> {
    let Some(rotary) = config.rotary else {
        return Ok(());
    };
    if !rotary.command_scale.is_finite() || rotary.command_scale.abs() <= f64::EPSILON {
        return Err(GrblError::GcodeError(
            "rotary command scale must be a finite non-zero number".to_string(),
        ));
    }
    if !rotary.surface_origin_x_mm.is_finite()
        || !rotary.surface_origin_y_mm.is_finite()
        || !rotary.axis_origin_mm.is_finite()
    {
        return Err(GrblError::GcodeError(
            "rotary runtime origin must contain finite coordinates".to_string(),
        ));
    }
    if rotary.axis == RotaryAxis::Z && config.z_moves_enabled {
        return Err(GrblError::GcodeError(
            "rotary Z-axis output cannot be combined with job Z offsets".to_string(),
        ));
    }
    Ok(())
}

fn map_point(point: Point2D, config: &GcodeConfig) -> MappedPoint {
    let Some(rotary) = config.rotary else {
        return MappedPoint {
            x: Some(point.x),
            y: Some(point.y),
            z: None,
            a: None,
        };
    };
    match rotary.axis {
        RotaryAxis::X => MappedPoint {
            x: Some(
                rotary.axis_origin_mm
                    + (point.x - rotary.surface_origin_x_mm) * rotary.command_scale,
            ),
            y: Some(point.y),
            z: None,
            a: None,
        },
        RotaryAxis::Y => MappedPoint {
            x: Some(point.x),
            y: Some(
                rotary.axis_origin_mm
                    + (point.y - rotary.surface_origin_y_mm) * rotary.command_scale,
            ),
            z: None,
            a: None,
        },
        RotaryAxis::Z => MappedPoint {
            x: Some(point.x),
            y: None,
            z: Some(
                rotary.axis_origin_mm
                    + (point.y - rotary.surface_origin_y_mm) * rotary.command_scale,
            ),
            a: None,
        },
        RotaryAxis::A => MappedPoint {
            x: Some(point.x),
            y: None,
            z: None,
            a: Some(
                rotary.axis_origin_mm
                    + (point.y - rotary.surface_origin_y_mm) * rotary.command_scale,
            ),
        },
    }
}

fn mapped_feed(
    start: Point2D,
    end: Point2D,
    surface_feed_mm_min: f64,
    config: &GcodeConfig,
) -> f64 {
    if config.rotary.is_none() {
        return surface_feed_mm_min;
    }
    let surface_dx = end.x - start.x;
    let surface_dy = end.y - start.y;
    let surface_distance = surface_dx.hypot(surface_dy);
    if surface_distance <= f64::EPSILON {
        return surface_feed_mm_min;
    }
    let mapped_start = map_point(start, config);
    let mapped_end = map_point(end, config);
    let dx = mapped_end.x.unwrap_or(0.0) - mapped_start.x.unwrap_or(0.0);
    let dy = mapped_end.y.unwrap_or(0.0) - mapped_start.y.unwrap_or(0.0);
    let dz = mapped_end.z.unwrap_or(0.0) - mapped_start.z.unwrap_or(0.0);
    let da = mapped_end.a.unwrap_or(0.0) - mapped_start.a.unwrap_or(0.0);
    let command_distance = (dx * dx + dy * dy + dz * dz + da * da).sqrt();
    surface_feed_mm_min * command_distance / surface_distance
}

/// A feed rate for an F word. Whole numbers as before; a positive feed under
/// 1 mm/min keeps its decimals instead of rounding to F0, which GRBL rejects.
pub(crate) fn fmt_feed(feed: f64) -> String {
    if feed >= 1.0 || feed <= 0.0 {
        format!("{feed:.0}")
    } else {
        let text = format!("{feed:.3}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text == "0" {
            "0.001".to_string()
        } else {
            text.to_string()
        }
    }
}

fn mapped_motion(
    code: &str,
    point: Point2D,
    feed: Option<f64>,
    suffix: &str,
    config: &GcodeConfig,
) -> String {
    let words = map_point(point, config).words();
    match feed {
        Some(feed) => format!("{code} {words} F{}{suffix}", fmt_feed(feed)),
        None => format!("{code} {words}{suffix}"),
    }
}

/// Convert an ExecutionPlan into a sequence of G-code lines.
pub fn generate_gcode(
    plan: &ExecutionPlan,
    config: &GcodeConfig,
) -> Result<Vec<String>, GrblError> {
    let mut output = Vec::new();
    let mut bytes = 0usize;
    generate_gcode_to(plan, config, &mut |line| {
        bytes = bytes.saturating_add(line.capacity() + 2 * std::mem::size_of::<String>());
        if bytes > 256 * 1024 * 1024 {
            // Marlin, Smoothieware, Snapmaker and xTool share this generator and
            // have no spooled path, so the guidance has to be something every
            // caller can actually act on.
            return Err(GrblError::GcodeError("Generated output exceeds the 256 MiB in-memory command budget. Reduce the job size, image DPI, or number of passes.".into()));
        }
        output.push(line);
        Ok(())
    })?;
    Ok(output)
}

/// Where each plan segment starts in the generated output, recorded by the same
/// code that emits the lines so the two cannot drift apart.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GcodeIndex {
    /// 0-based line of the first line emitted for each plan segment, after its
    /// air-assist and Z lines.
    pub segment_first_line: Vec<usize>,
    /// Whether air assist is on while each plan segment runs.
    pub segment_air_assist: Vec<bool>,
    /// Line count before the final air-assist off, Z return, suffix and postamble.
    pub body_end_line: usize,
    /// One point per raster row and per vector path, in output order.
    pub restart_points: Vec<RestartPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RestartKind {
    RasterRow,
    VectorPath,
}

/// A place where a stopped job can be picked up again. After output line `line`
/// the head stands at the start of a raster row (including its overscan
/// lead-in) or at the first point of a vector path, with the laser not
/// burning. The burn of that row or path continues from `line + 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RestartPoint {
    pub line: usize,
    pub kind: RestartKind,
    /// Plan segment the marked line belongs to.
    pub segment: usize,
    /// Air-assist state at the marked line.
    pub air_assist_on: bool,
}

struct LineSink<'a> {
    write: &'a mut dyn FnMut(String) -> Result<(), GrblError>,
    count: usize,
    segment: usize,
    /// Plan segment that emitted the most recent line.
    last_line_segment: usize,
    air_assist: bool,
    restart_points: Vec<RestartPoint>,
    error: Option<GrblError>,
    last_rapid: Option<String>,
    last_line_is_m5: bool,
    frame_travel_feed: Option<f64>,
}
impl LineSink<'_> {
    fn push(&mut self, line: String) {
        self.last_rapid = None;
        self.last_line_is_m5 = line == "M5";
        self.count += 1;
        self.last_line_segment = self.segment;
        if self.error.is_none() {
            self.error = (self.write)(line).err();
        }
    }
    /// Suppress only consecutive identical generated absolute rapids. Any
    /// intervening output, including custom G-code, invalidates the match.
    fn push_rapid(&mut self, line: String) {
        if self.last_rapid.as_ref() == Some(&line) {
            return;
        }
        self.push(line.clone());
        self.last_rapid = Some(line);
    }
    /// Mark the most recently emitted line as a restart point.
    fn mark_restart(&mut self, kind: RestartKind) {
        self.restart_points.push(RestartPoint {
            line: self.count.saturating_sub(1),
            kind,
            segment: self.last_line_segment,
            air_assist_on: self.air_assist,
        });
    }
    fn check(&mut self) -> Result<(), GrblError> {
        self.error.take().map_or(Ok(()), Err)
    }
}

/// Emit exactly the same commands as `generate_gcode` without retaining them.
/// Sink failures stop generation before another raster row is expanded.
pub fn generate_gcode_to(
    plan: &ExecutionPlan,
    config: &GcodeConfig,
    write: &mut dyn FnMut(String) -> Result<(), GrblError>,
) -> Result<(), GrblError> {
    generate_gcode_indexed_to(plan, config, write).map(|_| ())
}

struct ResolvedGcodeSources<'a> {
    by_id: HashMap<&'a str, &'a GcodeLaserSource>,
    entry_map: HashMap<&'a str, &'a str>,
    default_source: &'a GcodeLaserSource,
    frame_source: &'a GcodeLaserSource,
}

impl<'a> ResolvedGcodeSources<'a> {
    fn resolve_segment(&self, segment: &PlanSegment) -> Option<&'a GcodeLaserSource> {
        let cut_entry_id = segment_cut_entry_id(segment)?;
        let source = self
            .entry_map
            .get(cut_entry_id)
            .and_then(|source_id| self.by_id.get(source_id).copied())
            .unwrap_or(self.default_source);
        Some(source)
    }
}

fn validate_and_resolve_gcode_sources<'a>(
    plan: &ExecutionPlan,
    config: &'a GcodeConfig,
) -> Result<Option<ResolvedGcodeSources<'a>>, GrblError> {
    if config.gcode_sources.is_empty() {
        if let Some(frame_id) = config.frame_gcode_source_id.as_deref() {
            return Err(GrblError::GcodeError(format!(
                "Unknown G-code laser source '{frame_id}': machine profile defines no selectable G-code sources"
            )));
        }
        return Ok(None);
    }

    let mut by_id = HashMap::with_capacity(config.gcode_sources.len());
    for source in &config.gcode_sources {
        let id = source.id.trim();
        if id.is_empty() {
            return Err(GrblError::GcodeError(
                "G-code laser source ID must not be empty".into(),
            ));
        }
        if source.select_gcode.trim().is_empty() {
            return Err(GrblError::GcodeError(format!(
                "G-code laser source '{id}' must define a non-empty select_gcode command"
            )));
        }
        if source.power_scale_max == Some(0) {
            return Err(GrblError::GcodeError(format!(
                "G-code laser source '{id}' power_scale_max must be greater than zero"
            )));
        }
        if by_id.insert(source.id.as_str(), source).is_some() {
            return Err(GrblError::GcodeError(format!(
                "Duplicate G-code laser source ID '{id}'"
            )));
        }
    }

    let default_source = config
        .gcode_sources
        .iter()
        .find(|source| source.visible_for_framing)
        .unwrap_or(&config.gcode_sources[0]);

    let frame_source = match config.frame_gcode_source_id.as_deref() {
        Some(frame_id) => *by_id.get(frame_id).ok_or_else(|| {
            GrblError::GcodeError(format!("Unknown G-code laser source '{frame_id}'"))
        })?,
        None => default_source,
    };

    let entry_map: HashMap<&str, &str> = config
        .gcode_source_cut_entry_ids
        .iter()
        .map(|(entry_id, source_id)| (entry_id.as_str(), source_id.as_str()))
        .collect();

    for segment in &plan.segments {
        let Some(cut_entry_id) = segment_cut_entry_id(segment) else {
            continue;
        };
        if let Some(&source_id) = entry_map.get(cut_entry_id)
            && !by_id.contains_key(source_id)
        {
            return Err(GrblError::GcodeError(format!(
                "Unknown G-code laser source '{source_id}'"
            )));
        }
    }

    Ok(Some(ResolvedGcodeSources {
        by_id,
        entry_map,
        default_source,
        frame_source,
    }))
}

fn emit_gcode_source_select(lines: &mut LineSink<'_>, source: &GcodeLaserSource) {
    if !lines.last_line_is_m5 {
        lines.push("M5".to_string());
    }
    push_custom_gcode(lines, &source.select_gcode);
    restore_generated_modes_after(lines, &source.select_gcode);
}

/// The line that opens the start commands of the xTool S1 and F1 Ultra. What it
/// does is not published.
pub(crate) const XTOOL_OPENING: &str = "$L";

/// Whether a job's custom start block opens with that line. It is then the
/// first line of the job, as published, so it is sent ahead of the preamble.
pub(crate) fn has_xtool_opening(start_gcode: &str) -> bool {
    start_gcode
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        == Some(XTOOL_OPENING)
}

/// Same output as `generate_gcode_to`, plus an index of where each plan segment
/// starts in that output.
pub fn generate_gcode_indexed_to(
    plan: &ExecutionPlan,
    config: &GcodeConfig,
    write: &mut dyn FnMut(String) -> Result<(), GrblError>,
) -> Result<GcodeIndex, GrblError> {
    if let Some(dialect) = config.custom_dialect.as_ref().filter(|d| d.enabled) {
        return crate::custom_dialect::generate_custom_dialect_indexed_to(
            plan, config, dialect, write,
        );
    }
    validate_rotary_config(config)?;
    let resolved_sources = validate_and_resolve_gcode_sources(plan, config)?;
    let mut frame_feed: Option<f64> = None;
    for segment in &plan.segments {
        if let PlanSegment::Frame { speed_mm_min, .. } = segment {
            if !speed_mm_min.is_finite() || *speed_mm_min <= 0.0 {
                return Err(GrblError::GcodeError(
                    "Framing speed must be positive and finite".into(),
                ));
            }
            frame_feed = Some(frame_feed.map_or(*speed_mm_min, |feed| feed.min(*speed_mm_min)));
        }
    }
    let frame_only = frame_feed.is_some()
        && plan.segments.iter().all(|segment| {
            matches!(
                segment,
                PlanSegment::Travel { .. } | PlanSegment::Frame { .. }
            )
        });
    let nano_duo_job = config.is_nano_duo_job(plan);
    let mut lines = LineSink {
        write,
        count: 0,
        segment: 0,
        last_line_segment: 0,
        air_assist: false,
        restart_points: Vec::new(),
        error: None,
        last_rapid: None,
        last_line_is_m5: false,
        frame_travel_feed: frame_feed.filter(|_| frame_only),
    };
    let opening = has_xtool_opening(&config.gcode_prefix);
    if opening {
        lines.push(XTOOL_OPENING.into());
    }
    for line in ["G90", "G21", "M5"] {
        lines.push(line.into());
    }

    // Inject user prefix
    if !config.gcode_prefix.is_empty() {
        for line in config
            .gcode_prefix
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .skip(usize::from(opening))
        {
            // Enter engraving mode before initializing the job. Select the
            // source after initialization, with the beam still off.
            if nano_duo_job && matches!(line, "T0M6" | "T1M6") {
                lines.push("M98".into());
            }
            lines.push(line.to_string());
        }
        restore_generated_modes_after(&mut lines, &config.gcode_prefix);
    }

    let mut active_source_id: Option<&str> = None;
    if let Some(sources) = &resolved_sources {
        let initial_source = if frame_only {
            Some(sources.frame_source)
        } else {
            plan.segments
                .iter()
                .find_map(|segment| sources.resolve_segment(segment))
        };
        if let Some(source) = initial_source {
            emit_gcode_source_select(&mut lines, source);
            active_source_id = Some(source.id.as_str());
        }
    }

    let air_assist_cut_entry_ids: HashSet<&str> = config
        .air_assist_cut_entry_ids
        .iter()
        .map(String::as_str)
        .collect();
    let z_offsets: HashMap<&str, f64> = config
        .z_offset_cut_entry_ids
        .iter()
        .map(|(id, z)| (id.as_str(), *z))
        .collect();
    let z_steps: HashMap<&str, f64> = config
        .z_step_per_pass_cut_entry_ids
        .iter()
        .map(|(id, step)| (id.as_str(), *step))
        .collect();
    let power_modes: HashMap<&str, LayerPowerMode> = config
        .power_mode_cut_entry_ids
        .iter()
        .map(|(id, mode)| (id.as_str(), *mode))
        .collect();
    let mut air_assist_active = false;
    let mut current_absolute_z: Option<f64> = None;
    let mut current_relative_z_offset = 0.0;
    let mut last_z_cut_entry_id: Option<&str> = None;
    let mut lumos_mode = None;
    let mut segment_first_line = Vec::with_capacity(plan.segments.len());
    let mut segment_air_assist = Vec::with_capacity(plan.segments.len());

    for (index, segment) in plan.segments.iter().enumerate() {
        // Frame emits its own controlled approach. The planner's initial
        // Travel only describes that same endpoint for preview and bounds.
        if frame_only
            && index == 0
            && let PlanSegment::Travel { end, .. } = segment
            && matches!(plan.segments.get(1), Some(PlanSegment::Frame { path, .. }) if path.first() == Some(end))
        {
            segment_first_line.push(lines.count);
            segment_air_assist.push(false);
            continue;
        }
        let segment_source = resolved_sources.as_ref().and_then(|sources| {
            if frame_only {
                Some(sources.frame_source)
            } else {
                sources.resolve_segment(segment)
            }
        });
        if let Some(source) = segment_source
            && active_source_id != Some(source.id.as_str())
        {
            emit_gcode_source_select(&mut lines, source);
            active_source_id = Some(source.id.as_str());
        }
        let wants_air_assist =
            segment_cut_entry_id(segment).is_some_and(|id| air_assist_cut_entry_ids.contains(id));
        if wants_air_assist && !air_assist_active {
            emit_air_assist_on(
                &mut lines,
                &config.air_assist_on_gcode,
                config.air_assist_on_delay_ms,
                config.dwell_milliseconds,
            );
            air_assist_active = true;
        } else if !wants_air_assist && air_assist_active {
            push_custom_gcode(&mut lines, &config.air_assist_off_gcode);
            restore_generated_modes_after(&mut lines, &config.air_assist_off_gcode);
            air_assist_active = false;
        }
        emit_z_if_needed(
            &mut lines,
            segment,
            config,
            &z_offsets,
            &z_steps,
            &mut current_absolute_z,
            &mut current_relative_z_offset,
            &mut last_z_cut_entry_id,
        );
        lines.check()?;
        segment_first_line.push(lines.count);
        segment_air_assist.push(air_assist_active);
        lines.segment = index;
        lines.air_assist = air_assist_active;
        if let Some(head) = config.lumos_head
            && !frame_only
            && let Some(entry) = segment_cut_entry_id(segment)
        {
            let raster = matches!(segment, PlanSegment::Raster { .. });
            if lumos_mode != Some((entry, raster)) {
                lines.push("M5".into());
                lines.push(if raster { "M1S0" } else { "M1S1" }.into());
                if head == LumosHead::Fiber {
                    lines.push("M38F48".into());
                }
                lumos_mode = Some((entry, raster));
            }
        }
        let s_value_max = segment_source
            .and_then(|source| source.power_scale_max)
            .unwrap_or(config.s_value_max);
        generate_segment(&mut lines, segment, config, &power_modes, s_value_max)?;
        lines.check()?;
    }
    let body_end_line = lines.count;

    if air_assist_active {
        push_custom_gcode(&mut lines, &config.air_assist_off_gcode);
        restore_generated_modes_after(&mut lines, &config.air_assist_off_gcode);
    }

    emit_final_z_return(
        &mut lines,
        config,
        current_absolute_z,
        current_relative_z_offset,
    );

    // Inject user suffix
    if !config.gcode_suffix.is_empty() {
        for line in config.gcode_suffix.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_string());
            }
        }
        restore_generated_modes_after(&mut lines, &config.gcode_suffix);
    }

    // Postamble
    lines.push("M5".to_string()); // Laser off
    match config.finish_position {
        FinishPosition::Origin if frame_only => {
            emit_frame_approach(&mut lines, Point2D::zero(), frame_feed.unwrap(), config);
        }
        FinishPosition::Origin if config.rotary.is_none() => {
            lines.push_rapid("G0 X0 Y0".to_string())
        }
        FinishPosition::Origin => {
            lines.push_rapid(mapped_motion("G0", Point2D::zero(), None, "", config))
        }
        FinishPosition::DontMove => { /* no movement command */ }
        FinishPosition::CustomXY => {
            let x = config.finish_x.unwrap_or(0.0);
            let y = config.finish_y.unwrap_or(0.0);
            if let Some(feed) = lines.frame_travel_feed {
                emit_frame_approach(&mut lines, Point2D::new(x, y), feed, config);
            } else {
                lines.push_rapid(mapped_motion("G0", Point2D::new(x, y), None, "", config));
            }
        }
    }

    // The controller drains queued moves on M99, including finish travel.
    if nano_duo_job {
        lines.push("M99".into());
    }
    lines.check()?;
    Ok(GcodeIndex {
        segment_first_line,
        segment_air_assist,
        body_end_line,
        restart_points: std::mem::take(&mut lines.restart_points),
    })
}

fn dwell_command(ms: u32, milliseconds: bool) -> String {
    if milliseconds {
        format!("G4 P{ms}")
    } else {
        format!("G4 P{:.3}", f64::from(ms) / 1000.)
    }
}

/// The air-assist-on block with its mode restore and optional dwell.
fn emit_air_assist_on(lines: &mut LineSink<'_>, gcode: &str, delay_ms: u32, milliseconds: bool) {
    push_custom_gcode(lines, gcode);
    restore_generated_modes_after(lines, gcode);
    if delay_ms > 0 {
        lines.push(dwell_command(delay_ms, milliseconds));
    }
}

/// The lines the generator writes to turn air assist on, for rebuilding a
/// start from air-assist text saved at job start.
pub(crate) fn air_assist_on_lines(gcode: &str, delay_ms: u32) -> Vec<String> {
    let mut out = Vec::new();
    let mut write = |line: String| -> Result<(), GrblError> {
        out.push(line);
        Ok(())
    };
    let mut lines = LineSink {
        write: &mut write,
        count: 0,
        segment: 0,
        last_line_segment: 0,
        air_assist: false,
        restart_points: Vec::new(),
        error: None,
        last_rapid: None,
        last_line_is_m5: false,
        frame_travel_feed: None,
    };
    emit_air_assist_on(&mut lines, gcode, delay_ms, false);
    drop(lines);
    out
}

fn push_custom_gcode(lines: &mut LineSink<'_>, block: &str) {
    for line in block.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.to_string());
        }
    }
}

/// Generated moves are absolute millimetres. A custom block may switch to
/// relative distances (G91) or inches (G20) for its own commands; switch
/// back afterwards so the job's coordinates keep their meaning.
fn restore_generated_modes_after(lines: &mut LineSink<'_>, block: &str) {
    if custom_block_changes_modes(block) {
        lines.push("G90".into());
        lines.push("G21".into());
    }
}

/// The lines a job's custom start block puts at the top of the job: the
/// block's own lines, then absolute millimetres again if it left them.
pub(crate) fn custom_start_lines(block: &str) -> Vec<String> {
    let mut out: Vec<String> = block
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    if custom_block_changes_modes(block) {
        out.extend(["G90", "G21"].map(String::from));
    }
    out
}

fn custom_block_changes_modes(block: &str) -> bool {
    block.lines().any(|line| {
        let code = line.split([';', '(']).next().unwrap_or("");
        code.split_whitespace()
            .flat_map(split_gcode_words)
            .any(|word| {
                let word = word.to_ascii_uppercase();
                matches!(word.as_str(), "G91" | "G20" | "G91.0" | "G20.0")
            })
    })
}

/// Split "G91G0X5" style run-together words into "G91", "G0", "X5".
pub(crate) fn split_gcode_words(token: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = 0;
    for (index, ch) in token.char_indices().skip(1) {
        if ch.is_ascii_alphabetic() {
            words.push(&token[start..index]);
            start = index;
        }
    }
    words.push(&token[start..]);
    words
}

fn z_values_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.000_5
}

#[allow(clippy::too_many_arguments)]
fn emit_z_if_needed<'a>(
    lines: &mut LineSink<'_>,
    segment: &'a PlanSegment,
    config: &GcodeConfig,
    z_offsets: &HashMap<&str, f64>,
    z_steps: &HashMap<&str, f64>,
    current_absolute_z: &mut Option<f64>,
    current_relative_z_offset: &mut f64,
    last_z_cut_entry_id: &mut Option<&'a str>,
) {
    if !config.z_moves_enabled {
        return;
    }
    let Some(cut_entry_id) = segment_cut_entry_id(segment) else {
        return;
    };
    let base_offset = z_offsets.get(cut_entry_id).copied().unwrap_or(0.0);
    let step_per_pass = z_steps.get(cut_entry_id).copied().unwrap_or(0.0);
    let pass_index = segment.wait().pass;
    let raw_offset = base_offset + f64::from(pass_index) * step_per_pass;
    let target_offset = if config.z_reverse_direction {
        -raw_offset
    } else {
        raw_offset
    };

    // When Optimize Z Moves is off, retract back to starting focus height when
    // switching between distinct cut entries before plunging to the next depth.
    if !config.optimize_z_moves
        && last_z_cut_entry_id.is_some_and(|prev| prev != cut_entry_id)
        && !z_values_equal(target_offset, 0.0)
    {
        match config.z_mode {
            FocusTestZMode::AbsoluteWorkCoord => {
                if current_absolute_z
                    .is_some_and(|current| !z_values_equal(current, config.z_base_mm))
                {
                    push_custom_gcode(
                        lines,
                        &z_offset_command(
                            config.z_base_mm,
                            FocusTestZMode::AbsoluteWorkCoord,
                            config.z_move_feed_mm_min,
                        ),
                    );
                    *current_absolute_z = Some(config.z_base_mm);
                }
            }
            FocusTestZMode::RelativeTemporary => {
                if !z_values_equal(*current_relative_z_offset, 0.0) {
                    push_custom_gcode(
                        lines,
                        &z_offset_command(
                            -*current_relative_z_offset,
                            FocusTestZMode::RelativeTemporary,
                            config.z_move_feed_mm_min,
                        ),
                    );
                    *current_relative_z_offset = 0.0;
                }
            }
        }
    }

    match config.z_mode {
        FocusTestZMode::AbsoluteWorkCoord => {
            if current_absolute_z.is_none() && z_values_equal(target_offset, 0.0) {
                *last_z_cut_entry_id = Some(cut_entry_id);
                return;
            }
            let target_z = config.z_base_mm + target_offset;
            if current_absolute_z.is_none_or(|current| !z_values_equal(current, target_z)) {
                push_custom_gcode(
                    lines,
                    &z_offset_command(
                        target_z,
                        FocusTestZMode::AbsoluteWorkCoord,
                        config.z_move_feed_mm_min,
                    ),
                );
                *current_absolute_z = Some(target_z);
            }
        }
        FocusTestZMode::RelativeTemporary => {
            let delta = target_offset - *current_relative_z_offset;
            if !z_values_equal(delta, 0.0) {
                push_custom_gcode(
                    lines,
                    &z_offset_command(
                        delta,
                        FocusTestZMode::RelativeTemporary,
                        config.z_move_feed_mm_min,
                    ),
                );
                *current_relative_z_offset = target_offset;
            }
        }
    }
    *last_z_cut_entry_id = Some(cut_entry_id);
}

fn emit_final_z_return(
    lines: &mut LineSink<'_>,
    config: &GcodeConfig,
    current_absolute_z: Option<f64>,
    current_relative_z_offset: f64,
) {
    if !config.z_moves_enabled {
        return;
    }
    match config.z_mode {
        FocusTestZMode::AbsoluteWorkCoord => {
            if current_absolute_z.is_some_and(|current| !z_values_equal(current, config.z_base_mm))
            {
                push_custom_gcode(
                    lines,
                    &z_offset_command(
                        config.z_base_mm,
                        FocusTestZMode::AbsoluteWorkCoord,
                        config.z_move_feed_mm_min,
                    ),
                );
            }
        }
        FocusTestZMode::RelativeTemporary => {
            if !z_values_equal(current_relative_z_offset, 0.0) {
                push_custom_gcode(
                    lines,
                    &z_offset_command(
                        -current_relative_z_offset,
                        FocusTestZMode::RelativeTemporary,
                        config.z_move_feed_mm_min,
                    ),
                );
            }
        }
    }
}

fn segment_cut_entry_id(segment: &PlanSegment) -> Option<&str> {
    match segment {
        PlanSegment::Vector { cut_entry_id, .. }
        | PlanSegment::Dot { cut_entry_id, .. }
        | PlanSegment::Raster { cut_entry_id, .. } => Some(cut_entry_id.as_str()),
        _ => None,
    }
}

/// Format stationary dot dwell duration in seconds for `G4 P<secs>`.
/// Uses 3 decimal places for whole milliseconds (matching cut-through pauses)
/// and 4 decimal places for fractional milliseconds (down to 0.1 ms = 0.0001 s).
fn fmt_dot_dwell_secs(dot_time_ms: f64) -> String {
    let secs = dot_time_ms / 1000.0;
    if (dot_time_ms - dot_time_ms.round()).abs() < 1e-6 {
        format!("{secs:.3}")
    } else {
        format!("{secs:.4}")
    }
}

/// Rotate a local-space point to world-space around scan_origin.
fn rotate_to_world(x: f64, y: f64, origin: &Point2D, cos_a: f64, sin_a: f64) -> (f64, f64) {
    (
        origin.x + x * cos_a - y * sin_a,
        origin.y + x * sin_a + y * cos_a,
    )
}

/// Resolve whether constant power (`M3`) or dynamic power (`M4`) applies to a segment.
fn effective_constant_power(
    config: &GcodeConfig,
    power_modes: &HashMap<&str, LayerPowerMode>,
    cut_entry_id: Option<&str>,
) -> bool {
    match cut_entry_id.and_then(|id| power_modes.get(id).copied()) {
        Some(LayerPowerMode::ConstantM3) => true,
        Some(LayerPowerMode::DynamicM4) => false,
        Some(LayerPowerMode::Inherit) | None => config.use_constant_power,
    }
}

/// Return the laser-on command string: M3 or M4.
fn laser_on_command(use_constant_power: bool, s_value: u32) -> String {
    if use_constant_power {
        format!("M3 S{s_value}")
    } else {
        format!("M4 S{s_value}")
    }
}

/// Return the laser-on-at-zero command: "M3 S0" or "M4 S0".
fn laser_on_zero(use_constant_power: bool) -> String {
    if use_constant_power {
        "M3 S0".to_string()
    } else {
        "M4 S0".to_string()
    }
}

fn same_point(a: Point2D, b: Point2D) -> bool {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx * dx + dy * dy <= 1e-18
}

fn vector_points_for_emission(polyline: &[Point2D], closed: bool) -> Cow<'_, [Point2D]> {
    if !closed || polyline.len() < 2 {
        return Cow::Borrowed(polyline);
    }

    let first = polyline[0];
    let last = polyline[polyline.len() - 1];
    if same_point(first, last) {
        Cow::Borrowed(polyline)
    } else {
        let mut points = polyline.to_vec();
        points.push(first);
        Cow::Owned(points)
    }
}

fn percent_to_s_value(percent: f64, s_value_max: u32) -> u32 {
    let max = s_value_max as f64;
    (percent.clamp(0.0, 100.0) / 100.0 * max).round() as u32
}

/// Linearly interpolate scanning offset from a sorted (speed, offset) table.
/// Empty table → 0.0. Clamps to min/max for out-of-range speeds.
/// Interpolate the scanning-offset table at a given speed (mm/min).
/// Public so preflight can validate worst-case raster motion bounds.
pub fn interpolate_scanning_offset(offsets: &[(f64, f64)], speed: f64) -> f64 {
    if offsets.is_empty() {
        return 0.0;
    }
    if offsets.len() == 1 || speed <= offsets[0].0 {
        return offsets[0].1;
    }
    if speed >= offsets[offsets.len() - 1].0 {
        return offsets[offsets.len() - 1].1;
    }
    // Find bracketing entries
    for window in offsets.windows(2) {
        let (s0, o0) = window[0];
        let (s1, o1) = window[1];
        if speed >= s0 && speed <= s1 {
            if (s1 - s0).abs() < f64::EPSILON {
                return o0; // Identical speeds — use first entry's offset
            }
            let t = (speed - s0) / (s1 - s0);
            return o0 + t * (o1 - o0);
        }
    }
    offsets[offsets.len() - 1].1
}

/// Map a raw pixel power (0-255) to an S-value within [min_s, max_s].
fn power_to_s_value(pixel_power: u8, min_s: u32, max_s: u32) -> u32 {
    if min_s >= max_s {
        return max_s;
    }
    let t = pixel_power as f64 / 255.0;
    (min_s as f64 + t * (max_s - min_s) as f64).round() as u32
}

/// Interpolate a ramp power fraction (0.0-1.0) to an S-value within [min_s, max_s].
fn ramp_fraction_to_s(fraction: f64, min_s: u32, max_s: u32) -> u32 {
    if min_s >= max_s {
        return max_s;
    }
    let t = fraction.clamp(0.0, 1.0);
    (min_s as f64 + t * (max_s - min_s) as f64).round() as u32
}

#[derive(Debug, Clone, Copy)]
enum RasterLineGeometry {
    Orthogonal {
        axis: ScanAxis,
        cross_pos: f64,
    },
    Rotated {
        cross_pos: f64,
        cos_a: f64,
        sin_a: f64,
        origin: Point2D,
    },
}

impl RasterLineGeometry {
    fn point(self, run_pos: f64) -> Point2D {
        match self {
            Self::Orthogonal {
                axis: ScanAxis::Horizontal,
                cross_pos,
            } => Point2D::new(run_pos, cross_pos),
            Self::Orthogonal {
                axis: ScanAxis::Vertical,
                cross_pos,
            } => Point2D::new(cross_pos, run_pos),
            Self::Rotated {
                cross_pos,
                cos_a,
                sin_a,
                origin,
            } => {
                let (x, y) = rotate_to_world(run_pos, cross_pos, &origin, cos_a, sin_a);
                Point2D::new(x, y)
            }
        }
    }

    fn rapid_move(self, run_pos: f64, config: &GcodeConfig) -> String {
        if config.rotary.is_none() {
            return match self {
                Self::Orthogonal {
                    axis: ScanAxis::Horizontal,
                    cross_pos,
                } => format!("G0 X{run_pos:.3} Y{cross_pos:.3}"),
                Self::Orthogonal {
                    axis: ScanAxis::Vertical,
                    cross_pos,
                } => format!("G0 X{cross_pos:.3} Y{run_pos:.3}"),
                Self::Rotated { .. } => {
                    let point = self.point(run_pos);
                    format!("G0 X{:.3} Y{:.3}", point.x, point.y)
                }
            };
        }
        mapped_motion("G0", self.point(run_pos), None, "", config)
    }

    fn approach_move(self, run_pos: f64, speed_mm_min: f64, config: &GcodeConfig) -> String {
        if config.rotary.is_none() {
            return match self {
                Self::Orthogonal {
                    axis: ScanAxis::Horizontal,
                    cross_pos,
                } => format!(
                    "G1 X{run_pos:.3} Y{cross_pos:.3} S0 F{}",
                    fmt_feed(speed_mm_min)
                ),
                Self::Orthogonal {
                    axis: ScanAxis::Vertical,
                    cross_pos,
                } => format!(
                    "G1 X{cross_pos:.3} Y{run_pos:.3} S0 F{}",
                    fmt_feed(speed_mm_min)
                ),
                Self::Rotated { .. } => {
                    let point = self.point(run_pos);
                    format!(
                        "G1 X{:.3} Y{:.3} S0 F{}",
                        point.x,
                        point.y,
                        fmt_feed(speed_mm_min)
                    )
                }
            };
        }
        let feed = mapped_feed(self.point(0.0), self.point(1.0), speed_mm_min, config);
        mapped_motion("G1", self.point(run_pos), Some(feed), " S0", config)
    }

    fn feed_move(
        self,
        run_pos: f64,
        speed_mm_min: Option<f64>,
        s_value: u32,
        config: &GcodeConfig,
    ) -> String {
        // Raster power is carried inline on every feed move. This is both
        // compact and required now that the laser mode is selected once per
        // raster segment instead of repeated before every power transition.
        let suffix = format!(" S{s_value}");
        if config.rotary.is_none() {
            return match self {
                Self::Orthogonal {
                    axis: ScanAxis::Horizontal,
                    ..
                } => match speed_mm_min {
                    Some(speed) => format!("G1 X{run_pos:.3} F{}{suffix}", fmt_feed(speed)),
                    None => format!("G1 X{run_pos:.3}{suffix}"),
                },
                Self::Orthogonal {
                    axis: ScanAxis::Vertical,
                    ..
                } => match speed_mm_min {
                    Some(speed) => format!("G1 Y{run_pos:.3} F{}{suffix}", fmt_feed(speed)),
                    None => format!("G1 Y{run_pos:.3}{suffix}"),
                },
                Self::Rotated { .. } => {
                    let point = self.point(run_pos);
                    match speed_mm_min {
                        Some(speed) => {
                            format!(
                                "G1 X{:.3} Y{:.3} F{}{suffix}",
                                point.x,
                                point.y,
                                fmt_feed(speed)
                            )
                        }
                        None => format!("G1 X{:.3} Y{:.3}{suffix}", point.x, point.y),
                    }
                }
            };
        }
        let feed =
            speed_mm_min.map(|speed| mapped_feed(self.point(0.0), self.point(1.0), speed, config));
        mapped_motion("G1", self.point(run_pos), feed, &suffix, config)
    }
}

// Group only adjacent pixels from the same grayscale run. A physical line
// still consumes one acknowledgement and has the normal spool byte budget.
#[allow(clippy::too_many_arguments)]
fn emit_clustered_pixels(
    lines: &mut LineSink<'_>,
    geometry: RasterLineGeometry,
    start: f64,
    step: f64,
    powers: &[u8],
    min_s: u32,
    max_s: u32,
    speed: f64,
    need_feed: &mut bool,
    config: &GcodeConfig,
) -> bool {
    let limit = usize::from(config.raster_cluster_limit);
    let pixel_um = step.abs() * 1000.;
    if !(2..=16).contains(&limit)
        || config.use_relative_coords
        || !config.laser_mode
        || config.use_constant_power
        || powers.len() < 2
        || config.rotary.is_some()
        || !matches!(geometry, RasterLineGeometry::Orthogonal { .. })
        || !(1.0..=1000.0).contains(&pixel_um)
        || (pixel_um - pixel_um.round()).abs() > 1e-7
        || powers.windows(2).all(|w| w[0] == w[1])
    {
        return false;
    }
    let end = |n: usize| start + n as f64 * step;
    let power = |i: usize| power_to_s_value(powers[i], min_s, max_s);
    let mut i = 0;
    while i < powers.len() {
        let mut next = i + 1;
        // Preserve the ordinary single-word encoding for long flat areas.
        while next < powers.len() && power(next) == power(i) {
            next += 1;
        }
        let mut extra = String::new();
        if next == i + 1 && !*need_feed {
            use std::fmt::Write;
            // Reserve space for the longest endpoint, first power and newline.
            let prefix_len = |n| geometry.feed_move(end(n), None, power(i), config).len();
            let prefix = prefix_len((i + limit).min(powers.len())).max(prefix_len(next));
            while next < powers.len() && next - i < limit {
                if next + 1 < powers.len() && power(next + 1) == power(next) {
                    break;
                }
                let prev = extra.len();
                let _ = write!(extra, ":{}", power(next));
                if prefix + extra.len() > 77 {
                    extra.truncate(prev);
                    break;
                }
                next += 1;
            }
        }
        let mut line = geometry.feed_move(end(next), need_feed.then_some(speed), power(i), config);
        line.push_str(&extra);
        lines.push(line);
        *need_feed = false;
        i = next;
    }
    true
}

fn emit_raster_power_move(
    lines: &mut LineSink<'_>,
    geometry: RasterLineGeometry,
    end_pos: f64,
    speed_mm_min: f64,
    need_feed: &mut bool,
    s_value: u32,
    config: &GcodeConfig,
) {
    let feed = need_feed.then_some(speed_mm_min);
    lines.push(geometry.feed_move(end_pos, feed, s_value, config));
    *need_feed = false;
}

#[allow(clippy::too_many_arguments)]
fn emit_raster_scanline(
    lines: &mut LineSink<'_>,
    scanline: &Scanline,
    geometry: RasterLineGeometry,
    power_mode: PowerMode,
    use_constant_power: bool,
    speed_mm_min: f64,
    min_s: u32,
    max_s: u32,
    overscan_mm: f64,
    ramp_length_mm: f64,
    scan_offset: f64,
    config: &GcodeConfig,
) {
    if scanline.runs.is_empty() {
        return;
    }

    let is_ltr = matches!(scanline.direction, ScanDirection::LeftToRight);
    let direction = if is_ltr { 1.0 } else { -1.0 };
    let offset = if is_ltr { -scan_offset } else { scan_offset };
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

    let directed_bounds = |run: &beambench_planner::ScanRun| {
        let min = run.start_x_mm.min(run.end_x_mm) + offset;
        let max = run.start_x_mm.max(run.end_x_mm) + offset;
        if is_ltr { (min, max) } else { (max, min) }
    };

    let (row_start, _) = directed_bounds(&runs[0]);
    let (_, row_end) = directed_bounds(&runs[runs.len() - 1]);
    let overscan_start = row_start - direction * overscan_mm;
    let overscan_end = row_end + direction * overscan_mm;

    let mut need_feed = overscan_mm <= 0.0;
    if overscan_mm > 0.0 {
        if config.use_g0_for_overscan {
            lines.push_rapid(geometry.rapid_move(overscan_start, config));
        } else {
            lines.push(geometry.approach_move(overscan_start, speed_mm_min, config));
        }
        lines.mark_restart(RestartKind::RasterRow);
        lines.push(geometry.feed_move(row_start, Some(speed_mm_min), 0, config));
    } else {
        lines.push_rapid(geometry.rapid_move(row_start, config));
        lines.mark_restart(RestartKind::RasterRow);
    }

    let mut current_pos = row_start;
    for run in runs {
        let (run_start, run_end) = directed_bounds(&run);
        if (run_start - current_pos).abs() > 1e-9 {
            let feed = need_feed.then_some(speed_mm_min);
            lines.push(geometry.feed_move(run_start, feed, 0, config));
            need_feed = false;
        }

        match power_mode {
            PowerMode::Binary => {
                for segment in beambench_planner::ramp::expand_threshold_run(
                    run_start,
                    run_end,
                    ramp_length_mm,
                ) {
                    let s_value = ramp_fraction_to_s(segment.power_fraction, min_s, max_s);
                    emit_raster_power_move(
                        lines,
                        geometry,
                        segment.end_x_mm,
                        speed_mm_min,
                        &mut need_feed,
                        s_value,
                        config,
                    );
                }
            }
            PowerMode::Grayscale if run.power_values.is_empty() => {
                emit_raster_power_move(
                    lines,
                    geometry,
                    run_end,
                    speed_mm_min,
                    &mut need_feed,
                    max_s,
                    config,
                );
            }
            PowerMode::Grayscale => {
                let mut powers = run.power_values.clone();
                if !is_ltr {
                    powers.reverse();
                }
                let pixel_width = (run_end - run_start) / powers.len() as f64;
                if !use_constant_power
                    && emit_clustered_pixels(
                        lines,
                        geometry,
                        run_start,
                        pixel_width,
                        &powers,
                        min_s,
                        max_s,
                        speed_mm_min,
                        &mut need_feed,
                        config,
                    )
                {
                    current_pos = run_end;
                    continue;
                }
                let mut group_power = powers[0];
                for index in 1..=powers.len() {
                    if index == powers.len() || powers[index] != group_power {
                        let end_pos = run_start + index as f64 * pixel_width;
                        let s_value = power_to_s_value(group_power, min_s, max_s);
                        emit_raster_power_move(
                            lines,
                            geometry,
                            end_pos,
                            speed_mm_min,
                            &mut need_feed,
                            s_value,
                            config,
                        );
                        if index < powers.len() {
                            group_power = powers[index];
                        }
                    }
                }
            }
        }
        current_pos = run_end;
    }

    if overscan_mm > 0.0 {
        lines.push(geometry.feed_move(overscan_end, Some(speed_mm_min), 0, config));
    }
}

/// The live starting position is not part of an exported plan. Use a
/// conservative rotary feed for the unknown approach direction as well.
fn emit_frame_approach(lines: &mut LineSink<'_>, end: Point2D, feed: f64, config: &GcodeConfig) {
    let feed = config
        .rotary
        .map_or(feed, |rotary| feed * rotary.command_scale.abs().min(1.0));
    lines.push("M5".into());
    lines.push(mapped_motion("G1", end, Some(feed), " S0", config));
}

pub fn has_stationary_pulses(plan: &ExecutionPlan) -> bool {
    plan.segments.iter().any(|segment| {
        matches!(segment, PlanSegment::Dot { .. })
            || segment.wait().start_pause_ms > 0
            || segment.wait().end_pause_ms > 0
    })
}

fn stationary_feed(speed: f64) -> Result<String, GrblError> {
    if !speed.is_finite() || speed < 0.001 {
        return Err(GrblError::GcodeError(
            "Stationary pulses require a positive, representable feed.".into(),
        ));
    }
    Ok(format!("G1 F{} S0", fmt_feed(speed)))
}

fn generate_segment(
    lines: &mut LineSink<'_>,
    segment: &PlanSegment,
    config: &GcodeConfig,
    power_modes: &HashMap<&str, LayerPowerMode>,
    s_value_max: u32,
) -> Result<(), GrblError> {
    let use_constant_power =
        if config.lumos_head.is_some() && segment_cut_entry_id(segment).is_some() {
            !matches!(segment, PlanSegment::Raster { .. })
        } else {
            effective_constant_power(config, power_modes, segment_cut_entry_id(segment))
        };
    match segment {
        PlanSegment::GalvoPath { .. } => {
            return Err(GrblError::GcodeError(
                "Cannot send a galvo path as G-code.".into(),
            ));
        }
        PlanSegment::Travel { end, .. } => {
            if let Some(feed) = lines.frame_travel_feed {
                emit_frame_approach(lines, *end, feed, config);
            } else {
                lines.push_rapid(mapped_motion("G0", *end, None, "", config));
            }
        }
        PlanSegment::Vector {
            polyline,
            closed,
            power_percent,
            speed_mm_min,
            perforation_enabled,
            perforation_on_ms,
            perforation_off_ms,
            wait,
            ..
        } => {
            if polyline.is_empty() {
                return Ok(());
            }
            let emission_polyline = vector_points_for_emission(polyline, *closed);

            // Rapid move to start
            // When the start move repeats the preceding Travel it is not
            // emitted again, and the marked line is that Travel's rapid. The
            // laser-on line is never marked: with constant power it fires.
            lines.push_rapid(mapped_motion("G0", emission_polyline[0], None, "", config));
            lines.mark_restart(RestartKind::VectorPath);

            // S-value: power_percent scaled to configured max
            let s_value = percent_to_s_value(*power_percent, s_value_max);
            let start_pause_ms = if s_value > 0 { wait.start_pause_ms } else { 0 };
            let end_pause_ms = if s_value > 0 { wait.end_pause_ms } else { 0 };

            if *perforation_enabled && *perforation_on_ms > 0.0 && *perforation_off_ms > 0.0 {
                // Perforation mode: alternating laser on/off pulses along each segment.
                // Convert timing to distance: dist = speed * time
                // speed is mm/min, time is ms, so dist_mm = speed_mm_min / 60_000 * ms
                let on_dist = speed_mm_min / 60_000.0 * perforation_on_ms;
                let off_dist = speed_mm_min / 60_000.0 * perforation_off_ms;

                if config.rotary.is_none() {
                    lines.push(format!("F{}", fmt_feed(*speed_mm_min)));
                }

                let mut laser_on = false;
                if start_pause_ms > 0 {
                    // Leave G0 with a defined feed and zero power before M3.
                    if !config.dwell_milliseconds {
                        lines.push(stationary_feed(*speed_mm_min)?);
                    }
                    lines.push(format!("M3 S{s_value}"));
                    lines.push(dwell_command(start_pause_ms, config.dwell_milliseconds));
                    if use_constant_power {
                        laser_on = true;
                    } else {
                        // The path may contain no nonzero segment to switch to M4.
                        lines.push("M5".to_string());
                    }
                }
                // Track remaining phase distance across segment boundaries
                let mut remaining_on = on_dist;
                let mut remaining_off = 0.0;
                let mut in_on_phase = true;

                for pair in emission_polyline.windows(2) {
                    let (p0, p1) = (&pair[0], &pair[1]);
                    let dx = p1.x - p0.x;
                    let dy = p1.y - p0.y;
                    let seg_len = (dx * dx + dy * dy).sqrt();
                    if seg_len < 1e-9 {
                        continue;
                    }
                    let ux = dx / seg_len;
                    let uy = dy / seg_len;

                    let mut traveled = 0.0;
                    while traveled < seg_len - 1e-9 {
                        if in_on_phase {
                            if !laser_on {
                                lines.push(laser_on_command(use_constant_power, s_value));
                                laser_on = true;
                            }
                            let advance = (seg_len - traveled).min(remaining_on);
                            let start_traveled = traveled;
                            traveled += advance;
                            remaining_on -= advance;
                            let nx = p0.x + ux * traveled;
                            let ny = p0.y + uy * traveled;
                            let start = Point2D::new(
                                p0.x + ux * start_traveled,
                                p0.y + uy * start_traveled,
                            );
                            let end = Point2D::new(nx, ny);
                            let feed = config
                                .rotary
                                .map(|_| mapped_feed(start, end, *speed_mm_min, config));
                            let suffix = if config.emit_s_every_g1 {
                                format!(" S{s_value}")
                            } else {
                                String::new()
                            };
                            lines.push(mapped_motion("G1", end, feed, &suffix, config));

                            if remaining_on < 1e-9 {
                                // Transition to off-phase. The gap is purely
                                // geometric: the head traverses `off_dist`
                                // with the laser off. A G4 dwell here would
                                // add stationary time ON TOP of the traverse,
                                // stretching every gap beyond the configured
                                // off-time. The M5 must fire even when the
                                // phase flips exactly at a polyline corner,
                                // or the laser stays on through the gap.
                                if laser_on {
                                    lines.push("M5".to_string());
                                    laser_on = false;
                                }
                                in_on_phase = false;
                                remaining_off = off_dist;
                            }
                        } else {
                            let advance = (seg_len - traveled).min(remaining_off);
                            traveled += advance;
                            remaining_off -= advance;
                            let nx = p0.x + ux * traveled;
                            let ny = p0.y + uy * traveled;
                            lines.push_rapid(mapped_motion(
                                "G0",
                                Point2D::new(nx, ny),
                                None,
                                "",
                                config,
                            ));

                            if remaining_off < 1e-9 {
                                // Transition to on-phase
                                in_on_phase = true;
                                remaining_on = on_dist;
                            }
                        }
                    }
                }

                if end_pause_ms > 0 {
                    if !laser_on && !config.dwell_milliseconds {
                        lines.push(stationary_feed(*speed_mm_min)?);
                    }
                    if !laser_on || !use_constant_power {
                        lines.push(format!("M3 S{s_value}"));
                    }
                    lines.push(dwell_command(end_pause_ms, config.dwell_milliseconds));
                    laser_on = true;
                }
                if laser_on {
                    lines.push("M5".to_string());
                }
            } else {
                // Continuous cutting mode
                if start_pause_ms > 0 {
                    // Leave G0 with a defined feed and zero power before M3.
                    if !config.dwell_milliseconds {
                        lines.push(stationary_feed(*speed_mm_min)?);
                    }
                    lines.push(format!("M3 S{s_value}"));
                    lines.push(dwell_command(start_pause_ms, config.dwell_milliseconds));
                    if !use_constant_power {
                        lines.push(laser_on_command(false, s_value));
                    }
                } else {
                    lines.push(laser_on_command(use_constant_power, s_value));
                }

                for (index, pair) in emission_polyline.windows(2).enumerate() {
                    let start = pair[0];
                    let end = pair[1];
                    // Skip only a redundant planar vertex within this continuous cut.
                    // Keep the first feed command, small real moves and all rotary axes.
                    if config.rotary.is_none()
                        && !config.use_relative_coords
                        && index > 0
                        && (end.x - start.x).abs() < 0.001
                        && (end.y - start.y).abs() < 0.001
                        && map_point(start, config).words() == map_point(end, config).words()
                    {
                        continue;
                    }
                    let feed = mapped_feed(start, end, *speed_mm_min, config);
                    let suffix = if config.emit_s_every_g1 {
                        format!(" S{s_value}")
                    } else {
                        String::new()
                    };
                    lines.push(mapped_motion("G1", end, Some(feed), &suffix, config));
                }

                if end_pause_ms > 0 {
                    if emission_polyline.len() == 1 && !config.dwell_milliseconds {
                        lines.push(stationary_feed(*speed_mm_min)?);
                        lines.push(format!("M3 S{s_value}"));
                    } else if !use_constant_power {
                        lines.push(format!("M3 S{s_value}"));
                    }
                    lines.push(dwell_command(end_pause_ms, config.dwell_milliseconds));
                }
                lines.push("M5".to_string());
            }
        }
        PlanSegment::Dot {
            points,
            dot_time_ms,
            speed_mm_min,
            power_percent,
            ..
        } => {
            if points.is_empty() {
                return Ok(());
            }
            if !dot_time_ms.is_finite() || *dot_time_ms <= 0.0 {
                return Err(GrblError::GcodeError(
                    "Dot Mode dwell time must be positive and finite.".into(),
                ));
            }
            let s_value = percent_to_s_value(*power_percent, s_value_max);
            let dwell = if config.dwell_milliseconds {
                if dot_time_ms.fract() != 0.0 {
                    return Err(GrblError::GcodeError(
                        "Marlin requires a whole number of milliseconds per dot.".into(),
                    ));
                }
                format!("{dot_time_ms:.0}")
            } else {
                fmt_dot_dwell_secs(*dot_time_ms)
            };

            for (idx, point) in points.iter().enumerate() {
                lines.push_rapid(mapped_motion("G0", *point, None, "", config));
                if idx == 0 {
                    lines.mark_restart(RestartKind::VectorPath);
                }
                if s_value > 0 {
                    // In GRBL laser mode G0 suppresses stationary M3 output.
                    if !config.dwell_milliseconds {
                        lines.push(stationary_feed(*speed_mm_min)?);
                    }
                    lines.push(format!("M3 S{s_value}"));
                    lines.push(format!("G4 P{dwell}"));
                    lines.push("M5".to_string());
                }
            }
            if !use_constant_power && s_value > 0 {
                lines.push("M4 S0".to_string());
            }
        }
        PlanSegment::Frame {
            path,
            power_percent,
            speed_mm_min,
            ..
        } => {
            if path.is_empty() {
                return Ok(());
            }

            emit_frame_approach(lines, path[0], *speed_mm_min, config);

            let laser_on = *power_percent > 0.0;
            let s_value = percent_to_s_value(*power_percent, s_value_max);
            if laser_on {
                lines.push(laser_on_command(use_constant_power, s_value));
            }

            for pair in path.windows(2) {
                let suffix = if laser_on && config.emit_s_every_g1 {
                    format!(" S{s_value}")
                } else {
                    String::new()
                };
                lines.push(mapped_motion(
                    "G1",
                    pair[1],
                    Some(mapped_feed(pair[0], pair[1], *speed_mm_min, config)),
                    &suffix,
                    config,
                ));
            }

            lines.push("M5".to_string());
        }
        PlanSegment::OffsetFill { .. } => {
            tracing::warn!(
                "OffsetFill segment reached G-code generation — should have been resolved earlier"
            );
        }
        PlanSegment::Raster {
            scanlines,
            speed_mm_min,
            power_mode,
            scan_angle_deg,
            scan_origin,
            scan_axis,
            power_max_percent,
            power_min_percent,
            overscan_mm,
            ramp_length_mm,
            ..
        } => {
            let is_orthogonal = scan_angle_deg.abs() < 0.5
                || (scan_angle_deg.abs() - 90.0).abs() < 0.5
                || (scan_angle_deg.abs() - 180.0).abs() < 0.5
                || (scan_angle_deg.abs() - 270.0).abs() < 0.5
                || (scan_angle_deg.abs() - 360.0).abs() < 0.5;
            let max_s = percent_to_s_value(*power_max_percent, s_value_max);
            let min_s = percent_to_s_value(*power_min_percent, s_value_max);
            let scan_offset = if config.enable_scanning_offset {
                interpolate_scanning_offset(&config.scanning_offsets, *speed_mm_min)
            } else {
                0.0
            };
            let rotated = if is_orthogonal {
                None
            } else {
                let radians = scan_angle_deg.to_radians();
                Some((radians.cos(), radians.sin()))
            };

            let has_motion = scanlines.iter().any(|scanline| !scanline.runs.is_empty());
            if has_motion {
                // Select the spindle/laser mode once for the raster segment.
                // Every feed move carries an inline S value, including S0 for
                // acceleration zones and white gaps, so repeating M3/M4 for
                // every power change only wastes serial bandwidth.
                lines.push(laser_on_zero(use_constant_power));
            }
            for scanline in scanlines {
                lines.check()?;
                let geometry = match rotated {
                    None => RasterLineGeometry::Orthogonal {
                        axis: *scan_axis,
                        cross_pos: scanline.y_mm,
                    },
                    Some((cos_a, sin_a)) => RasterLineGeometry::Rotated {
                        cross_pos: scanline.y_mm,
                        cos_a,
                        sin_a,
                        origin: *scan_origin,
                    },
                };
                emit_raster_scanline(
                    lines,
                    scanline,
                    geometry,
                    *power_mode,
                    use_constant_power,
                    *speed_mm_min,
                    min_s,
                    max_s,
                    *overscan_mm,
                    *ramp_length_mm,
                    scan_offset,
                    config,
                );
            }
            if has_motion {
                // One synchronization boundary per raster segment, never per
                // scanline. The job postamble provides the final fail-safe M5.
                lines.push("M5".to_string());
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::*;
    use chrono::Utc;
    use uuid::Uuid;

    #[test]
    fn spool_matches_legacy_output_across_raster_directions_and_power_modes() {
        for power in [PowerMode::Binary, PowerMode::Grayscale] {
            for direction in [ScanDirection::LeftToRight, ScanDirection::RightToLeft] {
                for angle in [0.0, 37.0, 90.0] {
                    let runs = vec![ScanRun {
                        start_x_mm: 10.0,
                        end_x_mm: 10.8,
                        power_values: if power == PowerMode::Binary {
                            vec![]
                        } else {
                            vec![0, 64, 255, 255, 128, 0, 200, 200]
                        },
                    }];
                    let plan = make_plan(vec![raster_segment_with_runs(
                        runs,
                        direction,
                        power,
                        ScanAxis::Horizontal,
                        angle,
                        2.0,
                    )]);
                    let config = GcodeConfig {
                        gcode_prefix: "G4 P0.1".into(),
                        ..Default::default()
                    };
                    let expected = generate_gcode(&plan, &config).unwrap();
                    let mut spool = crate::GcodeSpool::generate(&plan, &config).unwrap();
                    assert_eq!(spool.len(), expected.len());
                    assert_eq!(spool.bytes(), expected.join("\n").len() as u64);
                    for line in &expected {
                        assert_eq!(spool.next_line().unwrap().as_ref(), Some(line));
                    }
                    assert!(spool.next_line().unwrap().is_none());
                    let mut bytes = Vec::new();
                    spool.copy_to(&mut bytes).unwrap();
                    assert_eq!(bytes, expected.join("\n").as_bytes());
                }
            }
        }
    }

    #[test]
    fn spool_copy_reports_write_failure_and_rewinds_for_retry() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig::default();
        let mut spool = crate::GcodeSpool::generate(&plan, &config).unwrap();
        let mut short_output = [0u8; 3];
        let error = spool.copy_to(&mut short_output.as_mut_slice()).unwrap_err();
        assert!(error.to_string().contains("spool I/O failed"));
        let mut complete_output = Vec::new();
        spool.copy_to(&mut complete_output).unwrap();
        assert_eq!(
            complete_output,
            generate_gcode(&plan, &config)
                .unwrap()
                .join("\n")
                .as_bytes()
        );
    }

    #[test]
    fn generation_stops_on_sink_failure_and_rejects_unsendable_spool_lines() {
        let plan = make_plan(vec![]);
        let mut calls = 0;
        let result = generate_gcode_to(&plan, &GcodeConfig::default(), &mut |_| {
            calls += 1;
            Err(GrblError::GcodeError("injected disk failure".into()))
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("injected disk failure")
        );
        assert_eq!(calls, 1);
        let config = GcodeConfig {
            gcode_suffix: "X".repeat(127),
            ..Default::default()
        };
        assert!(
            crate::GcodeSpool::generate(&plan, &config)
                .err()
                .unwrap()
                .to_string()
                .contains("126 bytes")
        );
        // A saved file may be run by other senders, so it keeps long lines.
        let mut file = crate::GcodeSpool::generate_for_file(&plan, &config).unwrap();
        let mut bytes = Vec::new();
        file.copy_to(&mut bytes).unwrap();
        assert!(String::from_utf8(bytes).unwrap().contains(&"X".repeat(127)));
    }

    fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments,
            layer_order: vec![],
            warnings: vec![],
            failed_entries: vec![],
        }
    }

    fn raster_segment_with_runs(
        runs: Vec<ScanRun>,
        direction: ScanDirection,
        power_mode: PowerMode,
        scan_axis: ScanAxis,
        scan_angle_deg: f64,
        overscan_mm: f64,
    ) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: runs.into(),
                direction,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm,
            outlines: vec![],
            scan_axis,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 1.0,
            depth_pass: None,
        }
    }

    fn axis_feed_positions(gcode: &[String], axis: char) -> Vec<f64> {
        let prefix = format!("G1 {axis}");
        gcode
            .iter()
            .filter_map(|line| {
                line.strip_prefix(&prefix)
                    .and_then(|rest| rest.split_whitespace().next())
                    .and_then(|value| value.parse().ok())
            })
            .collect()
    }

    fn has_inline_power(gcode: &[String], value: u32) -> bool {
        let needle = format!(" S{value}");
        gcode
            .iter()
            .any(|line| line.starts_with("G1 ") && line.contains(&needle))
    }

    fn inline_power_count(gcode: &[String], value: u32) -> usize {
        let needle = format!(" S{value}");
        gcode
            .iter()
            .filter(|line| line.starts_with("G1 ") && line.contains(&needle))
            .count()
    }

    fn z_test_vector(entry_id: &str, y: f64) -> PlanSegment {
        PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, y), Point2D::new(10.0, y)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: format!("layer-{entry_id}"),
            cut_entry_id: entry_id.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }
    }

    #[test]
    fn z_axis_rotary_maps_surface_y_and_compensates_feed_rate() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(10.0, 20.0),
                Point2D::new(20.0, 20.0),
                Point2D::new(20.0, 30.0),
            ],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: "layer".to_string(),
            cut_entry_id: "entry".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let config = GcodeConfig {
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::Z,
                command_scale: 2.0,
                surface_origin_x_mm: 10.0,
                surface_origin_y_mm: 20.0,
                axis_origin_mm: 5.0,
            }),
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.iter().any(|line| line == "G0 X10.000 Z5.000"));
        assert!(gcode.iter().any(|line| line == "G1 X20.000 Z5.000 F1000"));
        assert!(gcode.iter().any(|line| line == "G1 X20.000 Z25.000 F2000"));
        assert!(gcode.iter().all(|line| !line.contains(" Y")));
    }

    #[test]
    fn z_axis_rotary_maps_vertical_raster_motion_and_feed_rate() {
        let plan = make_plan(vec![raster_segment_with_runs(
            vec![ScanRun {
                start_x_mm: 5.0,
                end_x_mm: 25.0,
                power_values: vec![],
            }],
            ScanDirection::LeftToRight,
            PowerMode::Binary,
            ScanAxis::Vertical,
            0.0,
            0.0,
        )]);
        let config = GcodeConfig {
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::Z,
                command_scale: 2.0,
                surface_origin_x_mm: 0.0,
                surface_origin_y_mm: 0.0,
                axis_origin_mm: 0.0,
            }),
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.iter().any(|line| line == "G0 X10.000 Z10.000"));
        assert!(
            gcode
                .iter()
                .any(|line| line == "G1 X10.000 Z50.000 F4000 S1000")
        );
        assert!(gcode.iter().all(|line| !line.contains(" Y")));
    }

    #[test]
    fn reversed_y_rotary_maps_around_live_axis_origin() {
        let plan = make_plan(vec![PlanSegment::Travel {
            start: Point2D::new(40.0, 50.0),
            end: Point2D::new(45.0, 60.0),
        }]);
        let config = GcodeConfig {
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::Y,
                command_scale: -0.5,
                surface_origin_x_mm: 40.0,
                surface_origin_y_mm: 50.0,
                axis_origin_mm: 12.0,
            }),
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.iter().any(|line| line == "G0 X45.000 Y7.000"));
    }

    #[test]
    fn z_axis_rotary_rejects_job_z_offsets() {
        let plan = make_plan(vec![z_test_vector("entry", 0.0)]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::Z,
                command_scale: 1.0,
                surface_origin_x_mm: 0.0,
                surface_origin_y_mm: 0.0,
                axis_origin_mm: 0.0,
            }),
            ..GcodeConfig::default()
        };

        let error = generate_gcode(&plan, &config).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cannot be combined with job Z offsets")
        );
    }

    #[test]
    fn empty_plan_generates_preamble_postamble() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig::default();
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert_eq!(gcode[0], "G90");
        assert_eq!(gcode[1], "G21");
        assert_eq!(gcode[2], "M5");
        // Postamble
        assert_eq!(gcode[3], "M5");
        assert_eq!(gcode[4], "G0 X0 Y0"); // FinishPosition::Origin by default
    }

    #[test]
    fn travel_segment_generates_rapid_move() {
        let plan = make_plan(vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(10.0, 20.0),
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"G0 X10.000 Y20.000".to_string()));
    }

    #[test]
    fn travel_between_closed_vectors_emits_one_rapid_and_preserves_cuts() {
        let square = |x| PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(x, 5.0),
                Point2D::new(x + 10.0, 5.0),
                Point2D::new(x + 10.0, 15.0),
                Point2D::new(x, 15.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        let plan = make_plan(vec![
            square(5.0),
            PlanSegment::Travel {
                start: Point2D::new(5.0, 5.0),
                end: Point2D::new(25.0, 5.0),
            },
            square(25.0),
        ]);
        let config = GcodeConfig {
            finish_position: FinishPosition::DontMove,
            ..Default::default()
        };
        let expected = [
            "G90",
            "G21",
            "M5",
            "G0 X5.000 Y5.000",
            "M4 S800",
            "G1 X15.000 Y5.000 F1000",
            "G1 X15.000 Y15.000 F1000",
            "G1 X5.000 Y15.000 F1000",
            "G1 X5.000 Y5.000 F1000",
            "M5",
            "G0 X25.000 Y5.000",
            "M4 S800",
            "G1 X35.000 Y5.000 F1000",
            "G1 X35.000 Y15.000 F1000",
            "G1 X25.000 Y15.000 F1000",
            "G1 X25.000 Y5.000 F1000",
            "M5",
            "M5",
        ];
        assert_eq!(generate_gcode(&plan, &config).unwrap(), expected);
        for mut spool in [
            crate::GcodeSpool::generate(&plan, &config).unwrap(),
            crate::GcodeSpool::generate_for_file(&plan, &config).unwrap(),
        ] {
            let mut bytes = Vec::new();
            spool.copy_to(&mut bytes).unwrap();
            assert_eq!(bytes, expected.join("\n").as_bytes());
        }
    }

    #[test]
    fn vector_keeps_start_rapid_after_travel_to_a_different_point() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::zero(),
                end: Point2D::new(99.0, 99.0),
            },
            z_test_vector("entry", 5.0),
        ]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(
            gcode
                .windows(3)
                .any(|lines| lines == ["G0 X99.000 Y99.000", "G0 X0.000 Y5.000", "M4 S500"])
        );
    }

    #[test]
    fn vector_keeps_start_rapid_after_custom_air_assist_motion() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::zero(),
                end: Point2D::new(0.0, 5.0),
            },
            z_test_vector("entry", 5.0),
        ]);
        for air_on in ["G0 X99 Y99", "G91\nG0 X1\nG0 X1"] {
            let config = GcodeConfig {
                air_assist_cut_entry_ids: vec!["entry".into()],
                air_assist_on_gcode: air_on.into(),
                ..Default::default()
            };
            let gcode = generate_gcode(&plan, &config).unwrap();
            assert_eq!(
                gcode
                    .iter()
                    .filter(|line| *line == "G0 X0.000 Y5.000")
                    .count(),
                2,
                "Custom motion requires repositioning before cutting: {gcode:?}"
            );
            assert!(gcode.join("\n").contains(air_on));
            assert!(
                gcode
                    .windows(2)
                    .any(|lines| lines == ["G0 X0.000 Y5.000", "M4 S500"])
            );
        }
    }

    #[test]
    fn vector_segment_generates_cut_moves() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(5.0, 5.0),
                Point2D::new(15.0, 5.0),
                Point2D::new(15.0, 15.0),
            ],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // Check rapid to start
        assert!(gcode.contains(&"G0 X5.000 Y5.000".to_string()));
        // Check S-value: 80% = 800
        assert!(gcode.contains(&"M4 S800".to_string()));
        // Check cut moves
        assert!(gcode.contains(&"G1 X15.000 Y5.000 F1000".to_string()));
        assert!(gcode.contains(&"G1 X15.000 Y15.000 F1000".to_string()));
    }

    #[test]
    fn absolute_z_offsets_emit_on_target_change_and_return_to_base() {
        let plan = make_plan(vec![
            z_test_vector("entry-a", 0.0),
            z_test_vector("entry-a", 5.0),
            z_test_vector("entry-b", 10.0),
        ]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_move_feed_mm_min: 450.0,
            z_base_mm: 2.0,
            z_offset_cut_entry_ids: vec![("entry-a".to_string(), 5.0)],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let z_lines: Vec<&str> = gcode
            .iter()
            .filter(|line| line.starts_with("G1 Z"))
            .map(String::as_str)
            .collect();

        assert_eq!(z_lines, vec!["G1 Z7.000 F450", "G1 Z2.000 F450"]);
    }

    #[test]
    fn absolute_z_offset_returns_to_base_before_postamble() {
        let plan = make_plan(vec![z_test_vector("entry-a", 0.0)]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_move_feed_mm_min: 300.0,
            z_base_mm: 1.0,
            z_offset_cut_entry_ids: vec![("entry-a".to_string(), 4.0)],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let return_z = gcode
            .iter()
            .rposition(|line| line == "G1 Z1.000 F300")
            .unwrap();
        let postamble = gcode.iter().rposition(|line| line == "M5").unwrap();

        assert!(return_z < postamble);
    }

    #[test]
    fn absolute_zero_z_offsets_do_not_emit_z_moves() {
        let plan = make_plan(vec![
            z_test_vector("entry-a", 0.0),
            z_test_vector("entry-b", 5.0),
        ]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_move_feed_mm_min: 300.0,
            z_base_mm: 7.0,
            z_offset_cut_entry_ids: vec![
                ("entry-a".to_string(), 0.0),
                ("entry-b".to_string(), 0.0),
            ],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();

        assert!(!gcode.iter().any(|line| line.starts_with("G1 Z")));
    }

    #[test]
    fn relative_z_offsets_emit_deltas_and_wrapped_final_return() {
        let plan = make_plan(vec![
            z_test_vector("entry-a", 0.0),
            z_test_vector("entry-b", 5.0),
        ]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_mode: FocusTestZMode::RelativeTemporary,
            z_move_feed_mm_min: 300.0,
            z_offset_cut_entry_ids: vec![
                ("entry-a".to_string(), -2.0),
                ("entry-b".to_string(), 2.0),
            ],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let z_blocks: Vec<&str> = gcode
            .iter()
            .filter(|line| {
                line.as_str() == "G91" || line.starts_with("G1 Z") || line.as_str() == "G90"
            })
            .map(String::as_str)
            .collect();

        assert_eq!(
            z_blocks,
            vec![
                "G90",
                "G91",
                "G1 Z-2.000 F300",
                "G90",
                "G91",
                "G1 Z4.000 F300",
                "G90",
                "G91",
                "G1 Z-2.000 F300",
                "G90",
            ]
        );
    }

    #[test]
    fn air_assist_enabled_cut_entry_wraps_matching_burn_segments() {
        let plan = make_plan(vec![
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(5.0, 5.0), Point2D::new(15.0, 5.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1000.0,
                layer_id: "l1".to_string(),
                cut_entry_id: "entry-air".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(20.0, 5.0), Point2D::new(25.0, 5.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1000.0,
                layer_id: "l2".to_string(),
                cut_entry_id: "entry-no-air".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ]);
        let config = GcodeConfig {
            air_assist_cut_entry_ids: vec!["entry-air".to_string()],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let air_on = gcode.iter().position(|line| line == "M7").unwrap();
        let first_burn = gcode.iter().position(|line| line == "M4 S800").unwrap();
        let air_off = gcode.iter().position(|line| line == "M9").unwrap();
        let second_start = gcode
            .iter()
            .position(|line| line == "G0 X20.000 Y5.000")
            .unwrap();

        assert!(air_on < first_burn);
        assert!(air_off < second_start);
    }

    #[test]
    fn air_assist_uses_configured_commands_and_dwell() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(5.0, 5.0), Point2D::new(15.0, 5.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "entry-air".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let config = GcodeConfig {
            air_assist_cut_entry_ids: vec!["entry-air".to_string()],
            air_assist_on_gcode: "M8".to_string(),
            air_assist_off_gcode: "M9".to_string(),
            air_assist_on_delay_ms: 300,
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();

        let air_on = gcode.iter().position(|line| line == "M8").unwrap();
        let dwell = gcode.iter().position(|line| line == "G4 P0.300").unwrap();
        let first_burn = gcode.iter().position(|line| line == "M4 S800").unwrap();
        assert!(air_on < dwell);
        assert!(dwell < first_burn);
        assert!(gcode.iter().any(|line| line == "M9"));
    }

    #[test]
    fn air_assist_turns_off_before_travel_after_air_segment() {
        let plan = make_plan(vec![
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(5.0, 5.0), Point2D::new(15.0, 5.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1000.0,
                layer_id: "l1".to_string(),
                cut_entry_id: "entry-air".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Travel {
                start: Point2D::new(15.0, 5.0),
                end: Point2D::new(40.0, 40.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(45.0, 40.0), Point2D::new(55.0, 40.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 1000.0,
                layer_id: "l2".to_string(),
                cut_entry_id: "entry-no-air".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ]);
        let config = GcodeConfig {
            air_assist_cut_entry_ids: vec!["entry-air".to_string()],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();

        let air_off = gcode.iter().position(|line| line == "M9").unwrap();
        let travel = gcode
            .iter()
            .position(|line| line == "G0 X40.000 Y40.000")
            .unwrap();
        assert!(air_off < travel);
    }

    #[test]
    fn closed_vector_segment_generates_closing_cut_move() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(5.0, 5.0),
                Point2D::new(15.0, 5.0),
                Point2D::new(15.0, 15.0),
                Point2D::new(5.0, 15.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        assert!(gcode.contains(&"G1 X15.000 Y5.000 F1000".to_string()));
        assert!(gcode.contains(&"G1 X15.000 Y15.000 F1000".to_string()));
        assert!(gcode.contains(&"G1 X5.000 Y15.000 F1000".to_string()));
        assert!(gcode.contains(&"G1 X5.000 Y5.000 F1000".to_string()));
    }

    #[test]
    fn closed_vector_segment_does_not_duplicate_existing_closing_point() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(5.0, 5.0),
                Point2D::new(15.0, 5.0),
                Point2D::new(15.0, 15.0),
                Point2D::new(5.0, 5.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let closing_move_count = gcode
            .iter()
            .filter(|line| line.as_str() == "G1 X5.000 Y5.000 F1000")
            .count();

        assert_eq!(closing_move_count, 1);
    }

    #[test]
    fn raster_binary_segment_uses_max_power() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(has_inline_power(&gcode, 1000));
        assert!(gcode.contains(&"G0 X5.000 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn raster_multi_run_ltr_overscans_once_and_never_reverses() {
        let runs = vec![
            ScanRun {
                start_x_mm: 5.0,
                end_x_mm: 6.0,
                power_values: vec![],
            },
            ScanRun {
                start_x_mm: 8.0,
                end_x_mm: 9.0,
                power_values: vec![],
            },
        ];
        let plan = make_plan(vec![raster_segment_with_runs(
            runs,
            ScanDirection::LeftToRight,
            PowerMode::Binary,
            ScanAxis::Horizontal,
            0.0,
            2.5,
        )]);

        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"G0 X2.500 Y10.000".to_string()));
        assert_eq!(
            axis_feed_positions(&gcode, 'X'),
            vec![5.0, 6.0, 8.0, 9.0, 11.5]
        );
        assert!(!gcode.contains(&"G0 X5.500 Y10.000".to_string()));
        assert_eq!(gcode.iter().filter(|line| line.as_str() == "M5").count(), 3);
    }

    #[test]
    fn raster_multi_run_rtl_vertical_sweep_is_monotonic() {
        let runs = vec![
            ScanRun {
                start_x_mm: 5.0,
                end_x_mm: 6.0,
                power_values: vec![],
            },
            ScanRun {
                start_x_mm: 8.0,
                end_x_mm: 9.0,
                power_values: vec![],
            },
        ];
        let plan = make_plan(vec![raster_segment_with_runs(
            runs,
            ScanDirection::RightToLeft,
            PowerMode::Binary,
            ScanAxis::Vertical,
            90.0,
            2.5,
        )]);

        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"G0 X10.000 Y11.500".to_string()));
        assert_eq!(
            axis_feed_positions(&gcode, 'Y'),
            vec![9.0, 8.0, 6.0, 5.0, 2.5]
        );
        assert!(!gcode.contains(&"G0 X10.000 Y8.500".to_string()));
    }

    #[test]
    fn raster_multi_run_angled_sweep_has_no_inter_run_rapid() {
        let runs = vec![
            ScanRun {
                start_x_mm: 5.0,
                end_x_mm: 6.0,
                power_values: vec![],
            },
            ScanRun {
                start_x_mm: 8.0,
                end_x_mm: 9.0,
                power_values: vec![],
            },
        ];
        let plan = make_plan(vec![raster_segment_with_runs(
            runs,
            ScanDirection::LeftToRight,
            PowerMode::Binary,
            ScanAxis::Horizontal,
            45.0,
            2.5,
        )]);

        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let row_rapids = gcode
            .iter()
            .filter(|line| line.starts_with("G0 X") && line.as_str() != "G0 X0 Y0")
            .count();
        assert_eq!(row_rapids, 1, "one approach rapid per scanline: {gcode:?}");

        let radians = 45.0_f64.to_radians();
        let projected: Vec<f64> = gcode
            .iter()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                if words.next()? != "G1" {
                    return None;
                }
                let x = words.next()?.strip_prefix('X')?.parse::<f64>().ok()?;
                let y = words.next()?.strip_prefix('Y')?.parse::<f64>().ok()?;
                Some(x * radians.cos() + y * radians.sin())
            })
            .collect();
        assert!(
            projected.windows(2).all(|pair| pair[1] + 1e-3 >= pair[0]),
            "angled scanline reversed: {projected:?}"
        );
    }

    #[test]
    fn s_value_max_scales_vector_and_raster_power() {
        let config = GcodeConfig {
            s_value_max: 255,
            ..GcodeConfig::default()
        };
        let vector_plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let vector_gcode = generate_gcode(&vector_plan, &config).unwrap();
        assert!(
            vector_gcode.contains(&"M4 S128".to_string()),
            "50% power should round to S128 when s_value_max is 255"
        );

        let raster_plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let raster_gcode = generate_gcode(&raster_plan, &config).unwrap();
        assert!(
            has_inline_power(&raster_gcode, 255),
            "100% raster power should emit S255 when s_value_max is 255"
        );
    }

    #[test]
    fn raster_binary_respects_power_max() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 80.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(has_inline_power(&gcode, 800));
    }

    #[test]
    fn raster_binary_ramp_length_emits_multiple_g1_segments() {
        // 20mm binary run with 2mm ramp per side → 13 G1 segments with varying S
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 20.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 2.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        // Count G1 X... lines for this raster row (excludes preamble Y move).
        // 6 ramp-in + 1 constant + 6 ramp-out inline-power moves = 13.
        let g1_x = gcode
            .iter()
            .filter(|l| l.starts_with("G1 X") && !l.contains(" Y"))
            .count();
        assert_eq!(g1_x, 13, "expected 13 ramp G1 X segments, got {g1_x}");

        // Final segment should end at X20.000
        assert!(
            gcode.iter().any(|l| l.starts_with("G1 X20.000")),
            "should emit final ramp segment ending at X20.000"
        );
        assert!(has_inline_power(&gcode, 1000));
        // Should include at least one low-power inline S value for each ramp end
        // (first/last ramp step has fraction 1/12 → s ≈ 83)
        let low_s_count = gcode
            .iter()
            .filter(|line| {
                line.starts_with("G1 ")
                    && line.contains(" S")
                    && !line.contains(" S1000")
                    && !line.contains(" S0")
            })
            .count();
        assert!(
            low_s_count >= 2,
            "expected multiple sub-peak inline S values from ramp, got {low_s_count}"
        );
    }

    #[test]
    fn raster_binary_ramp_length_zero_emits_single_g1() {
        // Without ramp, a binary run is a single G1 — sanity that ramp gating
        // works. Confirms zero ramp_length keeps legacy emit path.
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 20.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"G1 X20.000 F2000 S1000".to_string()));
        // Only one G1 X line for this row — ramp expansion should be skipped
        let g1_x = gcode
            .iter()
            .filter(|l| l.starts_with("G1 X") && !l.contains(" Y"))
            .count();
        assert_eq!(g1_x, 1, "non-ramped binary should emit a single G1 X");
        // One M4 S0 mode selection only, no per-power M4 commands.
        let m4_lines = gcode.iter().filter(|l| l.starts_with("M4 ")).count();
        assert_eq!(m4_lines, 1, "non-ramped binary should emit a single M4");
    }

    #[test]
    fn continuous_cut_skips_only_vertices_with_the_same_encoded_endpoint() {
        let mut segment = z_test_vector("tiny", 1.);
        if let PlanSegment::Vector { polyline, .. } = &mut segment {
            *polyline = vec![0., 1., 1.0003, 1.001, 2.]
                .into_iter()
                .map(|x| Point2D::new(x, 1.))
                .collect();
        }
        let lines = generate_gcode(&make_plan(vec![segment]), &GcodeConfig::default()).unwrap();
        let cuts = lines
            .iter()
            .filter(|s| s.starts_with("G1 X"))
            .collect::<Vec<_>>();
        assert_eq!(cuts.len(), 3, "{lines:?}");
        assert!(cuts[1].contains("X1.001"));
    }

    #[test]
    fn clustered_rows_keep_direction_limits_feed_and_endpoints() {
        for direction in [ScanDirection::LeftToRight, ScanDirection::RightToLeft] {
            let plan = make_plan(vec![raster_segment_with_runs(
                vec![ScanRun {
                    start_x_mm: 5.,
                    end_x_mm: 5.5,
                    power_values: vec![0, 51, 102, 153, 255],
                }],
                direction,
                PowerMode::Grayscale,
                ScanAxis::Horizontal,
                0.,
                0.,
            )]);
            let mut config = GcodeConfig::default();
            assert!(
                generate_gcode(&plan, &config)
                    .unwrap()
                    .iter()
                    .all(|s| !s.contains(':'))
            );
            config.raster_cluster_limit = 3;
            let lines = generate_gcode(&plan, &config).unwrap();
            let clustered = lines.iter().filter(|s| s.contains(':')).collect::<Vec<_>>();
            assert_eq!(clustered.len(), 1, "{lines:?}");
            assert_eq!(
                clustered[0],
                if matches!(direction, ScanDirection::LeftToRight) {
                    "G1 X5.400 S200:400:600"
                } else {
                    "G1 X5.100 S600:400:200"
                }
            );
        }
    }

    #[test]
    fn clustering_bounds_serial_lines_and_excludes_constant_power() {
        let plan = make_plan(vec![raster_segment_with_runs(
            vec![ScanRun {
                start_x_mm: 5.,
                end_x_mm: 9.,
                power_values: (80..120).collect(),
            }],
            ScanDirection::LeftToRight,
            PowerMode::Grayscale,
            ScanAxis::Horizontal,
            0.,
            0.,
        )]);
        let mut config = GcodeConfig {
            raster_cluster_limit: 16,
            s_value_max: 1_000_000,
            ..Default::default()
        };
        let rows = generate_gcode(&plan, &config).unwrap();
        let clustered: Vec<_> = rows.iter().filter(|s| s.contains(':')).collect();
        assert!(clustered.len() > 1);
        assert!(clustered.iter().all(|s| s.len() <= 77));
        config.use_constant_power = true;
        assert!(
            generate_gcode(&plan, &config)
                .unwrap()
                .iter()
                .all(|s| !s.contains(':'))
        );
    }

    #[test]
    fn raster_grayscale_uniform_power_single_subrun() {
        // Uniform power [128,128,128] → single sub-run
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![128, 128, 128],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // 128/255 * 1000 ≈ 502
        assert_eq!(inline_power_count(&gcode, 502), 1);
        // Single G1 move to end
        assert!(gcode.contains(&"G1 X25.000 F2000 S502".to_string()));
    }

    #[test]
    fn raster_grayscale_gradient_multiple_subruns() {
        // Gradient [255, 128, 64] → three sub-runs with correct S-values and positions
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 30.0,
                    power_values: vec![255, 128, 64],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 3000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode_str = gcode.join("\n");

        let inline_count = gcode
            .iter()
            .filter(|line| line.starts_with("G1 X") && !line.contains(" S0"))
            .count();
        assert_eq!(inline_count, 3, "Gradient should emit 3 sub-runs");

        // S-values: 255→1000, 128→502, 64→251
        assert!(
            has_inline_power(&gcode, 1000),
            "First sub-run should be S1000"
        );
        assert!(
            has_inline_power(&gcode, 502),
            "Second sub-run should be S502"
        );
        assert!(
            has_inline_power(&gcode, 251),
            "Third sub-run should be S251"
        );

        // Positions: pixel_width = 30/3 = 10mm
        // Sub-run 1 ends at 0 + 1*10 = 10
        // Sub-run 2 ends at 0 + 2*10 = 20
        // Sub-run 3 ends at 0 + 3*10 = 30
        assert!(
            gcode_str.contains("G1 X10.000 F3000 S1000"),
            "First sub-run end at X10"
        );
        assert!(
            gcode_str.contains("G1 X20.000"),
            "Second sub-run end at X20"
        );
        assert!(gcode_str.contains("G1 X30.000"), "Third sub-run end at X30");

        // Only one M5 per run
        let m5_count = gcode.iter().filter(|l| l.as_str() == "M5").count();
        // Preamble M5 + 1 run M5 + postamble M5 = 3
        assert_eq!(m5_count, 3, "Should have preamble M5, run M5, postamble M5");
    }

    #[test]
    fn raster_grayscale_rtl_direction() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 20.0,
                    power_values: vec![255, 128],
                }]
                .into(),
                direction: ScanDirection::RightToLeft,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // RTL: start_pos = end_x_mm = 20, end_pos = start_x_mm = 0
        // pixel_width = (0 - 20) / 2 = -10
        // Pixel powers are stored left-to-right, so RTL emission must reverse
        // them: the right pixel (128) burns first, then the left pixel (255).
        assert!(gcode.contains(&"G0 X20.000 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X10.000 F2000 S502".to_string()));
        assert!(gcode.contains(&"G1 X0.000 S1000".to_string()));
        let first_power = gcode
            .iter()
            .position(|line| line.starts_with("G1 ") && line.contains(" S502"))
            .unwrap();
        let second_power = gcode
            .iter()
            .position(|line| line.starts_with("G1 ") && line.contains(" S1000"))
            .unwrap();
        assert!(
            first_power < second_power,
            "RTL powers were not reversed: {gcode:?}"
        );
    }

    #[test]
    fn multirow_raster_has_no_per_scanline_laser_mode_boundaries() {
        let row = |y_mm, direction| Scanline {
            y_mm,
            runs: vec![ScanRun {
                start_x_mm: 0.0,
                end_x_mm: 10.0,
                power_values: vec![],
            }]
            .into(),
            direction,
        };
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                row(0.0, ScanDirection::LeftToRight),
                row(0.1, ScanDirection::RightToLeft),
                row(0.2, ScanDirection::LeftToRight),
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 3000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::zero(),
            overscan_mm: 1.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
        }]);

        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        assert_eq!(gcode.iter().filter(|line| *line == "M4 S0").count(), 1);
        // Preamble, one raster-segment boundary, and final fail-safe only.
        assert_eq!(gcode.iter().filter(|line| *line == "M5").count(), 3);
        assert!(
            gcode
                .iter()
                .filter(|line| line.starts_with("G1 "))
                .all(|line| line.contains(" S")),
            "every raster feed move must carry inline power: {gcode:?}"
        );
    }

    #[test]
    fn raster_grayscale_empty_power_values_uses_max() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 80.0,
            power_min_percent: 10.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // Empty power_values → max_s = 800
        assert!(has_inline_power(&gcode, 800));
    }

    #[test]
    fn raster_grayscale_position_accuracy_5_pixels() {
        // 5 pixels across 10mm → each sub-run spans exactly 2mm
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 5.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 10.0,
                    power_values: vec![100, 100, 200, 200, 200],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 1500.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // pixel_width = 10/5 = 2mm
        // Sub-run 1 (pv=100, idx 0-1): end = 0 + 2*2 = 4.0
        // Sub-run 2 (pv=200, idx 2-4): end = 0 + 5*2 = 10.0
        assert!(gcode.contains(&"G1 X4.000 F1500 S392".to_string()));
        assert!(gcode.contains(&"G1 X10.000 S784".to_string()));
    }

    #[test]
    fn raster_vertical_axis_subruns() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 15.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![255, 128],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Vertical,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // Vertical: y_mm=15 → X, start_x=5 → Y start
        assert!(gcode.contains(&"G0 X15.000 Y5.000".to_string()));
        // pixel_width = (25-5)/2 = 10; sub-run 1 end = 5+1*10 = 15, sub-run 2 end = 5+2*10 = 25
        assert!(gcode.contains(&"G1 Y15.000 F2000 S1000".to_string()));
        assert!(gcode.contains(&"G1 Y25.000 S502".to_string()));
    }

    #[test]
    fn power_to_s_value_mapping() {
        // Test the helper function
        assert_eq!(super::power_to_s_value(0, 100, 800), 100);
        assert_eq!(super::power_to_s_value(255, 100, 800), 800);
        // 128/255 * 700 + 100 ≈ 451.37 → 451
        assert_eq!(super::power_to_s_value(128, 100, 800), 451);
    }

    #[test]
    fn power_to_s_value_min_zero_max_1000_original_behavior() {
        // min=0, max=1000 reproduces original (pixel/255*1000).round()
        assert_eq!(super::power_to_s_value(0, 0, 1000), 0);
        assert_eq!(super::power_to_s_value(255, 0, 1000), 1000);
        assert_eq!(super::power_to_s_value(128, 0, 1000), 502);
    }

    #[test]
    fn power_to_s_value_degenerate_min_equals_max() {
        assert_eq!(super::power_to_s_value(128, 500, 500), 500);
        assert_eq!(super::power_to_s_value(0, 500, 500), 500);
        assert_eq!(super::power_to_s_value(255, 500, 500), 500);
    }

    #[test]
    fn raster_grayscale_with_min_max_power_mapping() {
        // min=10%, max=80% → min_s=100, max_s=800
        // pixel 128 → power_to_s_value(128, 100, 800) = 451
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![128],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 80.0,
            power_min_percent: 10.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(has_inline_power(&gcode, 451));
    }

    #[test]
    fn raster_binary_unchanged_when_default_power() {
        // Regression: binary with max=100, min=0 should produce S1000 as before
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(has_inline_power(&gcode, 1000));
        assert!(gcode.contains(&"G0 X5.000 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn framing_approach_return_and_finish_use_the_frame_feed_with_laser_off() {
        let bounds =
            beambench_common::Bounds::new(Point2D::new(100.0, 100.0), Point2D::new(300.0, 350.0));
        for constant_power in [false, true] {
            let mut plan = beambench_planner::build_frame_plan(&bounds, 5.0, 1_000.0);
            plan.segments.push(PlanSegment::Travel {
                start: Point2D::new(100.0, 100.0),
                end: Point2D::new(200.0, 200.0),
            });
            let config = GcodeConfig {
                use_constant_power: constant_power,
                gcode_prefix: "G91\nG20\nM3 S1000".into(),
                finish_position: FinishPosition::CustomXY,
                finish_x: Some(25.0),
                finish_y: Some(30.0),
                ..GcodeConfig::default()
            };
            let lines = generate_gcode(&plan, &config).unwrap();
            assert!(
                !lines.iter().any(|line| line.starts_with("G0 ")),
                "{lines:?}"
            );
            for line in lines.iter().filter(|line| line.starts_with("G1 ")) {
                assert!(line.contains(" F1000"), "{line}");
            }
            for expected in [
                "G1 X100.000 Y100.000 F1000 S0",
                "G1 X200.000 Y200.000 F1000 S0",
                "G1 X25.000 Y30.000 F1000 S0",
            ] {
                assert!(
                    lines.windows(2).any(|pair| pair == ["M5", expected]),
                    "{lines:?}"
                );
            }
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.contains("X100.000 Y100.000 F1000 S0"))
                    .count(),
                1
            );
            assert!(lines.contains(&format!("{} S50", if constant_power { "M3" } else { "M4" })));
            let mut streamed = Vec::new();
            generate_gcode_to(&plan, &config, &mut |line| {
                streamed.push(line);
                Ok(())
            })
            .unwrap();
            assert_eq!(streamed, lines);
        }
    }

    #[test]
    fn framing_rejects_invalid_speed_before_emitting_any_commands() {
        for feed in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let plan = make_plan(vec![PlanSegment::Frame {
                path: vec![Point2D::zero(), Point2D::new(10.0, 0.0)],
                power_percent: 0.0,
                speed_mm_min: feed,
            }]);
            let mut lines = Vec::new();
            assert!(
                generate_gcode_to(&plan, &GcodeConfig::default(), &mut |line| {
                    lines.push(line);
                    Ok(())
                })
                .is_err()
            );
            assert!(lines.is_empty());
        }
    }

    #[test]
    fn rotary_frame_approach_conservatively_limits_unknown_travel_direction() {
        let plan = make_plan(vec![PlanSegment::Frame {
            path: vec![Point2D::new(100.0, 100.0), Point2D::new(100.0, 120.0)],
            power_percent: 0.0,
            speed_mm_min: 1_000.0,
        }]);
        let config = GcodeConfig {
            finish_position: FinishPosition::DontMove,
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::Y,
                command_scale: 0.25,
                surface_origin_x_mm: 0.0,
                surface_origin_y_mm: 0.0,
                axis_origin_mm: 0.0,
            }),
            ..GcodeConfig::default()
        };
        let lines = generate_gcode(&plan, &config).unwrap();
        assert!(
            lines.contains(&"G1 X100.000 Y25.000 F250 S0".into()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"G1 X100.000 Y30.000 F250".into()),
            "{lines:?}"
        );
        assert!(!lines.iter().any(|line| line.starts_with("G0 ")));
    }

    #[test]
    fn frame_segment_generates_outline() {
        let plan = make_plan(vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(50.0, 0.0),
                Point2D::new(50.0, 50.0),
                Point2D::new(0.0, 50.0),
                Point2D::new(0.0, 0.0),
            ],
            power_percent: 5.0,
            speed_mm_min: 3000.0,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"G1 X0.000 Y0.000 F3000 S0".to_string()));
        assert!(gcode.contains(&"M4 S50".to_string())); // 5% = 50
        assert!(gcode.contains(&"G1 X50.000 Y0.000 F3000".to_string()));
    }

    #[test]
    fn frame_segment_power_zero_moves_with_laser_off() {
        let plan = make_plan(vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(50.0, 0.0),
                Point2D::new(50.0, 50.0),
            ],
            power_percent: 0.0,
            speed_mm_min: 3000.0,
        }]);
        let config = GcodeConfig {
            emit_s_every_g1: true,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();

        assert!(gcode.contains(&"G1 X0.000 Y0.000 F3000 S0".to_string()));
        assert!(gcode.contains(&"G1 X50.000 Y0.000 F3000".to_string()));
        assert!(
            !gcode
                .iter()
                .any(|line| line.starts_with("M3 ") || line.starts_with("M4 "))
        );
        assert!(!gcode.iter().any(|line| {
            line.starts_with("G1 ")
                && line
                    .split_whitespace()
                    .any(|word| word.starts_with('S') && word != "S0")
        }));
        assert!(
            gcode
                .windows(2)
                .any(|pair| { pair[0] == "M5" && pair[1] == "G1 X0.000 Y0.000 F3000 S0" })
        );
    }

    #[test]
    fn gcode_prefix_injected_after_preamble() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig {
            gcode_prefix: "M106 S255\nG0 Z10".to_string(),
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        // Preamble: G90, G21, M5
        // Then prefix: M106 S255, G0 Z10
        assert_eq!(gcode[3], "M106 S255");
        assert_eq!(gcode[4], "G0 Z10");
        // Then postamble
        assert_eq!(gcode[5], "M5");
        assert_eq!(gcode[6], "G0 X0 Y0");
    }

    #[test]
    fn the_xtool_opening_line_goes_before_the_preamble() {
        let config = GcodeConfig {
            gcode_prefix: "$L\nM109 S1".to_string(),
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&make_plan(vec![]), &config).unwrap();
        assert_eq!(gcode[..5], ["$L", "G90", "G21", "M5", "M109 S1"]);
        assert_eq!(gcode.iter().filter(|line| *line == "$L").count(), 1);
    }

    #[test]
    fn custom_blocks_that_change_modes_do_not_leak_into_generated_moves() {
        let plan = make_plan(vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(10.0, 10.0),
        }]);
        let config = GcodeConfig {
            gcode_prefix: "G91".to_string(),
            gcode_suffix: "G91 G20\nG0 X5".to_string(),
            finish_position: FinishPosition::Origin,
            ..Default::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        let prefix = gcode.iter().position(|line| line == "G91").unwrap();
        assert_eq!(&gcode[prefix + 1..prefix + 3], ["G90", "G21"]);
        let finish = gcode.iter().rposition(|line| line == "G0 X0 Y0").unwrap();
        let last_relative = gcode
            .iter()
            .rposition(|line| line.starts_with("G91"))
            .unwrap();
        let restore = gcode.iter().rposition(|line| line == "G90").unwrap();
        assert!(last_relative < restore && restore < finish, "{gcode:?}");
    }

    #[test]
    fn slow_feeds_never_round_to_f0() {
        assert_eq!(fmt_feed(1000.0), "1000");
        assert_eq!(fmt_feed(1.4), "1");
        assert_eq!(fmt_feed(0.4), "0.4");
        assert_eq!(fmt_feed(0.125), "0.125");
        assert_eq!(fmt_feed(0.0001), "0.001");
        assert_eq!(
            mapped_motion(
                "G1",
                Point2D::new(1.0, 2.0),
                Some(0.4),
                "",
                &GcodeConfig::default()
            ),
            "G1 X1.000 Y2.000 F0.4"
        );
    }

    #[test]
    fn mode_neutral_custom_blocks_add_nothing() {
        let config = GcodeConfig {
            gcode_prefix: "M7".to_string(),
            ..Default::default()
        };
        let gcode = generate_gcode(&make_plan(Vec::new()), &config).unwrap();
        assert_eq!(gcode.iter().filter(|line| *line == "G90").count(), 1);
    }

    #[test]
    fn gcode_prefix_and_suffix_injected() {
        let plan = make_plan(vec![PlanSegment::Travel {
            start: Point2D::new(0.0, 0.0),
            end: Point2D::new(5.0, 5.0),
        }]);
        let config = GcodeConfig {
            gcode_prefix: "M7".to_string(),
            gcode_suffix: "M9\nG0 Z0".to_string(),
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        // Preamble(3) + prefix(1) + travel(1) + suffix(2) + postamble(2) = 9
        assert_eq!(gcode[3], "M7"); // prefix
        assert_eq!(gcode[4], "G0 X5.000 Y5.000"); // travel
        assert_eq!(gcode[5], "M9"); // suffix
        assert_eq!(gcode[6], "G0 Z0"); // suffix
        assert_eq!(gcode[7], "M5"); // postamble
        assert_eq!(gcode[8], "G0 X0 Y0"); // postamble
    }

    #[test]
    fn vector_perforation_generates_on_off_pattern() {
        // A straight horizontal line of 10mm with perforation:
        // on_ms=100, off_ms=50 at speed 6000mm/min = 100mm/s
        // on_dist = 6000/60000 * 100 = 10mm (covers the whole line in one on-pulse)
        // Use smaller on_ms to get multiple pulses
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 6000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: true,
            perforation_on_ms: 20.0,  // on_dist = 6000/60000 * 20 = 2mm
            perforation_off_ms: 10.0, // off_dist = 6000/60000 * 10 = 1mm
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode_str = gcode.join("\n");
        // Should have multiple M4/M5 pairs (perforation pulses)
        let m4_count = gcode.iter().filter(|l| l.starts_with("M4 S")).count();
        let _m5_count = gcode.iter().filter(|l| *l == "M5").count();
        // Preamble M5 + postamble M5 + perforation off pulses
        assert!(m4_count >= 2, "Expected multiple M4 pulses, got {m4_count}");
        // Gaps are geometric: traversed laser-off with motion, never a
        // stationary G4 dwell (which would stretch the gap timing).
        assert!(
            !gcode_str.contains("G4 P"),
            "Perforation must not emit stationary dwells"
        );
        assert!(
            gcode.iter().any(|l| l.starts_with("G0 X")),
            "Expected laser-off G0 traversal through perforation gaps"
        );
        // Should have G0 rapid moves during off-phase
        let g0_during_perf = gcode
            .iter()
            .enumerate()
            .filter(|(i, l)| *i > 4 && l.starts_with("G0 X") && l != &"G0 X0 Y0")
            .count();
        assert!(g0_during_perf >= 1, "Expected rapid moves during off-phase");
        // S-value should be 500 (50%)
        assert!(gcode_str.contains("M4 S500"));
    }

    #[test]
    fn perforation_phase_carries_across_polyline_vertices() {
        // A 3-segment polyline (L-shape): (0,0)->(3,0)->(3,3)->(6,3)
        // Total path length = 3 + 3 + 3 = 9mm
        // Speed 6000 mm/min => on_dist = 6000/60000*20 = 2mm, off_dist = 6000/60000*10 = 1mm
        // Cycle = 3mm. Over 9mm we expect 3 full on-phases.
        // At vertex (3,0): we're 1mm into the on-phase (first on was 0-2, first off 2-3).
        // The on-phase should NOT restart — it should continue the remaining distance.
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(3.0, 0.0),
                Point2D::new(3.0, 3.0),
                Point2D::new(6.0, 3.0),
            ],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 6000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: true,
            perforation_on_ms: 20.0,  // on_dist = 2mm
            perforation_off_ms: 10.0, // off_dist = 1mm
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        // Count M4 activations (laser on) — should be exactly 3 for 9mm path
        // (on 0-2, off 2-3, on 3-5, off 5-6, on 6-8, off 8-9)
        let m4_count = gcode.iter().filter(|l| l.starts_with("M4 S")).count();
        assert_eq!(
            m4_count, 3,
            "Expected 3 on-phases over 9mm path, got {m4_count}"
        );

        // Gaps are geometric (off_dist traversed laser-off): no stationary
        // dwell may be emitted — a G4 would stretch every gap beyond the
        // configured off-time.
        let g4_count = gcode.iter().filter(|l| l.starts_with("G4 P")).count();
        assert_eq!(g4_count, 0, "Perforation gaps must not dwell: {gcode:?}");

        // Every off-phase must switch the laser off, including phase flips
        // that land exactly on a polyline vertex.
        let m5_count = gcode.iter().filter(|l| l.as_str() == "M5").count();
        assert!(
            m5_count >= 3,
            "Expected a laser-off for each of 3 off-phases, got {m5_count}: {gcode:?}"
        );

        // The gap distance is traversed with motion (G0), keeping geometry.
        let g0_gap_moves = gcode.iter().filter(|l| l.starts_with("G0 X")).count();
        assert!(
            g0_gap_moves >= 3,
            "Expected G0 traversal through each gap, got {g0_gap_moves}"
        );
    }

    #[test]
    fn perforation_disabled_produces_continuous_cut() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 20.0,
            perforation_off_ms: 10.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode_str = gcode.join("\n");
        // Should NOT have G4 dwell commands
        assert!(
            !gcode_str.contains("G4 P"),
            "Disabled perforation should not generate dwell"
        );
        // Should have exactly one M4 (cutting) before postamble
        let segment_m4 = gcode.iter().filter(|l| l.starts_with("M4 S")).count();
        assert_eq!(segment_m4, 1);
    }

    #[test]
    fn raster_vertical_scan_axis_emits_y_movement() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 15.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Vertical,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // Vertical: y_mm=15 becomes X, start_x=5 becomes Y
        assert!(
            gcode.contains(&"G0 X15.000 Y5.000".to_string()),
            "Vertical raster should rapid to X={{y_mm}} Y={{start_x}}"
        );
        // Burn along Y axis
        assert!(
            gcode.contains(&"G1 Y25.000 F2000 S1000".to_string()),
            "Vertical raster should burn along Y axis"
        );
        // Should NOT contain horizontal movement (G1 X...)
        let has_g1_x = gcode
            .iter()
            .any(|l| l.starts_with("G1 X") && !l.contains("Y"));
        assert!(!has_g1_x, "Vertical raster should NOT emit G1 X movement");
    }

    #[test]
    fn raster_horizontal_scan_axis_unchanged() {
        // Regression test: horizontal scan axis should work as before
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // Same as existing behavior
        assert!(gcode.contains(&"G0 X5.000 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn s_value_range_0_to_1000() {
        // 0% power
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 0.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"M4 S0".to_string()));

        // 100% power
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 100.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.contains(&"M4 S1000".to_string()));
    }

    #[test]
    fn raster_zero_angle_gcode_unchanged() {
        // Explicitly checking scan_angle_deg: 0.0 goes through orthogonal path
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // Should use direct coordinates (orthogonal fast path)
        assert!(gcode.contains(&"G0 X5.000 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn raster_binary_overscan_emits_s0_acceleration_zones() {
        // Overscan should produce S0 lead-in and lead-out (laser off while accelerating/decelerating)
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode_str = gcode.join("\n");

        // Rapid to overscan start: 5.0 - 2.0 = 3.0
        assert!(
            gcode_str.contains("G0 X3.000 Y10.000"),
            "Should rapid to overscan start"
        );
        // S0 lead-in
        assert!(gcode_str.contains("M4 S0"), "Should have S0 for overscan");
        // G1 to burn start at feed rate
        assert!(
            gcode_str.contains("G1 X5.000 F2000 S0"),
            "Should accelerate to burn start"
        );
        // Actual burn at max power
        assert!(has_inline_power(&gcode, 1000), "Should burn at max power");
        assert!(gcode_str.contains("G1 X25.000"), "Should burn to end");
        // Trailing overscan: 25.0 + 2.0 = 27.0
        assert!(
            gcode_str.contains("G1 X27.000 F2000 S0"),
            "Should decelerate through trailing overscan with explicit feed rate"
        );
    }

    #[test]
    fn raster_grayscale_overscan_does_not_stretch_pixels() {
        // With overscan, pixel_width should be computed from burn-only width (not overscan-inflated)
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 30.0,
                    power_values: vec![255, 128, 64],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 3000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 5.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode_str = gcode.join("\n");

        // pixel_width = 30/3 = 10mm (burn-only, not 40/3 ≈ 13.33mm)
        // Sub-run 1 ends at 0 + 1*10 = 10
        // Sub-run 2 ends at 0 + 2*10 = 20
        // Sub-run 3 ends at 0 + 3*10 = 30
        assert!(
            gcode_str.contains("G1 X10.000"),
            "First sub-run end at X10 (not stretched)"
        );
        assert!(
            gcode_str.contains("G1 X20.000"),
            "Second sub-run end at X20"
        );
        assert!(gcode_str.contains("G1 X30.000"), "Third sub-run end at X30");

        // Should have overscan lead-in at X-5.0 and lead-out at X35.0
        assert!(
            gcode_str.contains("G0 X-5.000 Y10.000"),
            "Should rapid to overscan start"
        );
        assert!(
            gcode_str.contains("G1 X35.000 F3000 S0"),
            "Should have trailing overscan with explicit feed rate"
        );
    }

    #[test]
    fn raster_rtl_overscan_extends_correctly() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::RightToLeft,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 3.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode_str = gcode.join("\n");

        // RTL: start_pos=25, end_pos=5; overscan extends in travel direction
        // os_start = 25 + 3 = 28 (further right, before traveling left)
        // os_end = 5 - 3 = 2 (further left, after traveling left)
        assert!(
            gcode_str.contains("G0 X28.000 Y10.000"),
            "RTL: Should rapid to overscan start (right of burn)"
        );
        assert!(
            gcode_str.contains("G1 X25.000 F2000 S0"),
            "RTL: Should accelerate to burn start"
        );
        assert!(gcode_str.contains("G1 X5.000"), "RTL: Should burn to end");
        assert!(
            gcode_str.contains("G1 X2.000 F2000 S0"),
            "RTL: Should decelerate through trailing overscan with explicit feed rate"
        );
    }

    #[test]
    fn raster_zero_overscan_unchanged() {
        // Regression: zero overscan should produce identical output to before
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        // One S0 command selects the raster laser mode safely even without
        // an overscan acceleration zone.
        let s0_count = gcode.iter().filter(|l| *l == "M4 S0").count();
        assert_eq!(s0_count, 1);
        // Standard behavior
        assert!(gcode.contains(&"G0 X5.000 Y10.000".to_string()));
        assert!(has_inline_power(&gcode, 1000));
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn raster_45_degree_angle_both_xy_change() {
        // At 45deg, a horizontal local scanline becomes diagonal in world space
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -5.0,
                    end_x_mm: 5.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(15.0, 15.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        // The G1 move should have BOTH X and Y coordinates (not axis-aligned)
        // At 45deg: local (-5, 0) rotated around (15,15) -> world coords
        // cos(45) ~ 0.707, sin(45) ~ 0.707
        // world_x = 15 + (-5)*0.707 - 0*0.707 = 15 - 3.536 = 11.464
        // world_y = 15 + (-5)*0.707 + 0*0.707 = 15 - 3.536 = 11.464

        // Check that G1 line has both X and Y (non-orthogonal path)
        let g1_lines: Vec<_> = gcode.iter().filter(|l| l.starts_with("G1 X")).collect();
        assert!(!g1_lines.is_empty(), "Should have G1 moves");
        let g1 = g1_lines[0];
        assert!(
            g1.contains(" Y"),
            "Non-orthogonal raster G1 should have both X and Y coordinates: {}",
            g1
        );
    }

    #[test]
    fn raster_90_degree_uses_orthogonal_path() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 90.0,
            scan_origin: Point2D::new(15.0, 15.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        // 90deg should take the orthogonal fast path (no rotation applied)
        // G1 should have X only, no Y (single-axis movement)
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn finish_position_origin_emits_g0_home() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig {
            finish_position: FinishPosition::Origin,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert_eq!(*gcode.last().unwrap(), "G0 X0 Y0");
    }

    #[test]
    fn finish_position_dont_move_no_movement() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig {
            finish_position: FinishPosition::DontMove,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        // Last line should be M5 (laser off), no G0 after it
        assert_eq!(*gcode.last().unwrap(), "M5");
    }

    #[test]
    fn finish_position_custom_xy_emits_custom_coords() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig {
            finish_position: FinishPosition::CustomXY,
            finish_x: Some(100.0),
            finish_y: Some(50.0),
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert_eq!(*gcode.last().unwrap(), "G0 X100.000 Y50.000");
    }

    #[test]
    fn finish_position_custom_xy_defaults_to_zero() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig {
            finish_position: FinishPosition::CustomXY,
            finish_x: None,
            finish_y: None,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert_eq!(*gcode.last().unwrap(), "G0 X0.000 Y0.000");
    }

    #[test]
    fn preamble_no_longer_has_home_move() {
        let plan = make_plan(vec![]);
        let config = GcodeConfig::default();
        let gcode = generate_gcode(&plan, &config).unwrap();
        // Preamble should be G90, G21, M5 — no G0 X0 Y0
        assert_eq!(gcode[0], "G90");
        assert_eq!(gcode[1], "G21");
        assert_eq!(gcode[2], "M5");
        // Next should be postamble M5 (for empty plan)
        assert_eq!(gcode[3], "M5");
    }

    #[test]
    fn rotated_grayscale_emits_sub_runs() {
        // 45° raster with pixel values [100,100,200,200] → 2 distinct M4 S commands
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -5.0,
                    end_x_mm: 5.0,
                    power_values: vec![100, 100, 200, 200],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(10.0, 10.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let subrun_count = gcode
            .iter()
            .filter(|line| line.starts_with("G1 ") && !line.contains(" S0"))
            .count();
        assert_eq!(subrun_count, 2);

        // S-values: 100/255*1000 ≈ 392, 200/255*1000 ≈ 784
        assert!(has_inline_power(&gcode, 392), "First sub-run S392");
        assert!(has_inline_power(&gcode, 784), "Second sub-run S784");

        // Both X and Y should change (diagonal movement)
        let g1_lines: Vec<_> = gcode.iter().filter(|l| l.starts_with("G1 ")).collect();
        for line in &g1_lines {
            assert!(
                line.contains('X') && line.contains('Y'),
                "Rotated G1 should have both X and Y: {}",
                line
            );
        }
    }

    #[test]
    fn rotated_raster_includes_overscan() {
        // 45° with overscan_mm=2.0 → S0 lead-in/lead-out lines present
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -5.0,
                    end_x_mm: 5.0,
                    power_values: vec![200, 200],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(10.0, 10.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let s0_moves = inline_power_count(&gcode, 0);
        assert!(s0_moves >= 2, "Should have S0 lead-in and lead-out");

        // The burn should still be present
        assert!(has_inline_power(&gcode, 784), "Should have burn sub-run");
    }

    #[test]
    fn rotated_binary_includes_overscan() {
        // 45° binary with overscan_mm=2.0
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -5.0,
                    end_x_mm: 5.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(10.0, 10.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 80.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();

        assert!(inline_power_count(&gcode, 0) >= 2);

        // Burn at 80% → S800
        assert!(has_inline_power(&gcode, 800), "Should have burn at S800");
    }

    #[test]
    fn rotated_binary_overscan_g1_mode_uses_feed_move() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 0.0,
                runs: vec![ScanRun {
                    start_x_mm: -5.0,
                    end_x_mm: 5.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 45.0,
            scan_origin: Point2D::new(10.0, 10.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 80.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let config = GcodeConfig {
            use_g0_for_overscan: false,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();

        assert!(
            gcode
                .iter()
                .any(|line| line.starts_with("G1 X5.050 Y5.050") && line.contains("S0 F2000")),
            "rotated G1 overscan mode should use a laser-off feed move to the overscan start"
        );
    }

    // --- Output-policy and calibration tests ---

    #[test]
    fn m4_default_mode() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.iter().any(|l| l.starts_with("M4 S")));
        assert!(!gcode.iter().any(|l| l.starts_with("M3 S")));
    }

    #[test]
    fn m3_constant_power_mode() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let config = GcodeConfig {
            use_constant_power: true,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.iter().any(|l| l.starts_with("M3 S")));
        assert!(!gcode.iter().any(|l| l.starts_with("M4 S")));
    }

    #[test]
    fn m3_raster_mode() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let config = GcodeConfig {
            use_constant_power: true,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.iter().any(|l| l == "M3 S0"));
        assert!(has_inline_power(&gcode, 1000));
        assert!(!gcode.iter().any(|l| l.starts_with("M4 S")));
    }

    #[test]
    fn m3_perforation_mode() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 6000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: true,
            perforation_on_ms: 20.0,
            perforation_off_ms: 10.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let config = GcodeConfig {
            use_constant_power: true,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.iter().any(|l| l.starts_with("M3 S")));
        assert!(!gcode.iter().any(|l| l.starts_with("M4 S")));
    }

    #[test]
    fn emit_s_every_g1_vector() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
            ],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let config = GcodeConfig {
            emit_s_every_g1: true,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        let g1_lines: Vec<_> = gcode.iter().filter(|l| l.starts_with("G1 ")).collect();
        for line in &g1_lines {
            assert!(line.contains(" S800"), "Every G1 should have S800: {line}");
        }
    }

    #[test]
    fn emit_s_every_g1_raster() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 30.0,
                    power_values: vec![255, 128, 64],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 3000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        // Raster power is always inline so dense grayscale output does not
        // need a redundant M3/M4 command before every pixel group.
        let gcode_default = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let g1_burn_default: Vec<_> = gcode_default
            .iter()
            .filter(|l| l.starts_with("G1 X") && !l.contains("S0"))
            .collect();
        assert!(
            g1_burn_default.iter().all(|l| l.contains(" S")),
            "Raster G1 burn lines must always carry inline power"
        );

        let gcode_with_s = generate_gcode(
            &plan,
            &GcodeConfig {
                emit_s_every_g1: true,
                ..GcodeConfig::default()
            },
        )
        .unwrap();
        let g1_burn_with_s: Vec<_> = gcode_with_s
            .iter()
            .filter(|l| l.starts_with("G1 X") && !l.contains("S0"))
            .collect();
        assert!(
            !g1_burn_with_s.is_empty(),
            "Expected raster burn moves in emit_s_every_g1 path"
        );
        assert!(
            g1_burn_with_s.iter().all(|l| l.contains(" S")),
            "Every raster burn G1 should include S when emit_s_every_g1 is enabled: {:?}",
            g1_burn_with_s
        );
    }

    #[test]
    fn emit_s_every_g1_off_default() {
        let plan = make_plan(vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let g1_lines: Vec<_> = gcode.iter().filter(|l| l.starts_with("G1 ")).collect();
        // Default: G1 lines should NOT have S
        for line in &g1_lines {
            assert!(
                !line.contains(" S"),
                "Default: G1 should not have S: {line}"
            );
        }
    }

    #[test]
    fn overscan_g0_default() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let gcode = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        assert!(gcode.iter().any(|l| l.starts_with("G0 X3.000")));
    }

    #[test]
    fn overscan_g1_mode() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let config = GcodeConfig {
            use_g0_for_overscan: false,
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        // Should NOT have G0 to overscan start
        assert!(!gcode.iter().any(|l| l.starts_with("G0 X3.000")));
        // Should have G1 with S0 and F rate
        assert!(
            gcode
                .iter()
                .any(|l| l.starts_with("G1 X3.000") && l.contains("S0") && l.contains("F2000"))
        );
    }

    #[test]
    fn scanning_offset_empty_table_no_shift() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let config = GcodeConfig {
            enable_scanning_offset: true,
            scanning_offsets: vec![],
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(gcode.contains(&"G0 X5.000 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X25.000 F2000 S1000".to_string()));
    }

    #[test]
    fn scanning_offset_single_entry() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![
                Scanline {
                    y_mm: 10.0,
                    runs: vec![ScanRun {
                        start_x_mm: 5.0,
                        end_x_mm: 25.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 11.0,
                    runs: vec![ScanRun {
                        start_x_mm: 5.0,
                        end_x_mm: 25.0,
                        power_values: vec![],
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
            line_interval_mm: 1.0,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let config = GcodeConfig {
            enable_scanning_offset: true,
            scanning_offsets: vec![(2000.0, 0.1)],
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();
        // LTR: positions shifted by -0.1 → 4.9, 24.9
        assert!(gcode.contains(&"G0 X4.900 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X24.900 F2000 S1000".to_string()));
        // RTL: positions shifted by +0.1 → 25.1, 5.1
        assert!(gcode.contains(&"G0 X25.100 Y11.000".to_string()));
        assert!(gcode.contains(&"G1 X5.100 F2000 S1000".to_string()));
    }

    #[test]
    fn scanning_offset_shifts_overscan_with_burn_positions() {
        let plan = make_plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 25.0,
                    power_values: vec![],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 2000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.0,
            outlines: vec![],
            scan_axis: ScanAxis::default(),
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        }]);
        let config = GcodeConfig {
            enable_scanning_offset: true,
            scanning_offsets: vec![(2000.0, 0.1)],
            ..GcodeConfig::default()
        };
        let gcode = generate_gcode(&plan, &config).unwrap();

        // Burn span shifts negative by 0.1 and the overscan endpoints shift
        // WITH it, so the lead-in is always exactly overscan_mm long. (When
        // overscan was computed from the unshifted span, the lead-in came up
        // short by the offset — laser firing while still accelerating.)
        assert!(gcode.contains(&"G0 X2.900 Y10.000".to_string()));
        assert!(gcode.contains(&"G1 X4.900 F2000 S0".to_string()));
        assert!(gcode.contains(&"G1 X24.900 S1000".to_string()));
        assert!(gcode.contains(&"G1 X26.900 F2000 S0".to_string()));
    }

    #[test]
    fn scanning_offset_interpolated() {
        // speed=1500, between (1000, 0.05) and (2000, 0.15) → 0.10
        let offset = interpolate_scanning_offset(&[(1000.0, 0.05), (2000.0, 0.15)], 1500.0);
        assert!((offset - 0.10).abs() < 1e-9);
    }

    #[test]
    fn scanning_offset_clamp_below_min() {
        let offset = interpolate_scanning_offset(&[(1000.0, 0.05), (2000.0, 0.15)], 500.0);
        assert!((offset - 0.05).abs() < 1e-9);
    }

    #[test]
    fn scanning_offset_clamp_above_max() {
        let offset = interpolate_scanning_offset(&[(1000.0, 0.05), (2000.0, 0.15)], 3000.0);
        assert!((offset - 0.15).abs() < 1e-9);
    }

    #[test]
    fn scanning_offset_rtl_vs_ltr() {
        // Already tested in scanning_offset_single_entry — opposite shift directions verified
    }

    #[test]
    fn gcode_config_requires_current_output_policy_fields() {
        let json = r#"{"laser_mode":true,"use_relative_coords":false}"#;
        let err = serde_json::from_str::<GcodeConfig>(json).unwrap_err();
        assert!(err.to_string().contains("s_value_max"));
    }

    /// Helper: build a raster segment and assert that all overscan-exit G1 lines
    /// (the ones immediately after S0 and before M5) contain an explicit F parameter.
    fn assert_overscan_exit_has_feed(
        power_mode: PowerMode,
        scan_axis: ScanAxis,
        power_values: Vec<u8>,
        label: &str,
    ) {
        let axis_move_char = match scan_axis {
            ScanAxis::Horizontal => 'X',
            ScanAxis::Vertical => 'Y',
        };
        let segment = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                direction: ScanDirection::LeftToRight,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 15.0,
                    power_values,
                }]
                .into(),
            }],
            scan_axis,
            speed_mm_min: 3000.0,
            power_max_percent: 80.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            power_mode,
            direction_mode: DirectionMode::Bidirectional,
            line_interval_mm: 0.1,
            overscan_mm: 2.0,
            layer_id: "L1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(10.0, 10.0),
            outlines: vec![],
            x_pixel_mm: 0.0,
            depth_pass: None,
        };
        let config = GcodeConfig {
            use_g0_for_overscan: true,
            ..GcodeConfig::default()
        };
        let mut lines = Vec::new();
        generate_segment(
            &mut LineSink {
                write: &mut |line| {
                    lines.push(line);
                    Ok(())
                },
                count: 0,
                segment: 0,
                last_line_segment: 0,
                air_assist: false,
                restart_points: Vec::new(),
                error: None,
                last_rapid: None,
                last_line_is_m5: false,
                frame_travel_feed: None,
            },
            &segment,
            &config,
            &HashMap::new(),
            config.s_value_max,
        )
        .unwrap();
        let gcode = lines.join("\n");

        // Find overscan-exit G1 lines: inline S0 immediately before the
        // segment's single M5 boundary.
        let line_vec: Vec<&str> = gcode.lines().collect();
        let mut found = 0;
        for (i, line) in line_vec.iter().enumerate() {
            if line.starts_with("G1") && i + 1 < line_vec.len() {
                let next = line_vec[i + 1];
                if line.contains(" S0") && next == "M5" {
                    assert!(
                        line.contains("F3000"),
                        "[{label}] Overscan exit G1 must include F3000. Got: {line}"
                    );
                    assert!(
                        line.contains(axis_move_char),
                        "[{label}] Overscan exit G1 must move on {axis_move_char} axis. Got: {line}"
                    );
                    found += 1;
                }
            }
        }
        assert!(
            found > 0,
            "[{label}] Expected at least one overscan-exit G1 line in output"
        );
    }

    fn assert_overscan_g1_mode_has_s0_feed(
        power_mode: PowerMode,
        scan_axis: ScanAxis,
        power_values: Vec<u8>,
        label: &str,
    ) {
        let segment = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                direction: ScanDirection::LeftToRight,
                runs: vec![ScanRun {
                    start_x_mm: 5.0,
                    end_x_mm: 15.0,
                    power_values,
                }]
                .into(),
            }],
            scan_axis,
            speed_mm_min: 3000.0,
            power_max_percent: 80.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            power_mode,
            direction_mode: DirectionMode::Bidirectional,
            line_interval_mm: 0.1,
            overscan_mm: 2.0,
            layer_id: "L1".to_string(),
            cut_entry_id: String::new(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(10.0, 10.0),
            outlines: vec![],
            x_pixel_mm: 0.0,
            depth_pass: None,
        };
        let config = GcodeConfig {
            use_g0_for_overscan: false,
            ..GcodeConfig::default()
        };
        let mut lines = Vec::new();
        generate_segment(
            &mut LineSink {
                write: &mut |line| {
                    lines.push(line);
                    Ok(())
                },
                count: 0,
                segment: 0,
                last_line_segment: 0,
                air_assist: false,
                restart_points: Vec::new(),
                error: None,
                last_rapid: None,
                last_line_is_m5: false,
                frame_travel_feed: None,
            },
            &segment,
            &config,
            &HashMap::new(),
            config.s_value_max,
        )
        .unwrap();

        assert!(
            lines.iter().any(|line| line.starts_with("G1")
                && line.contains("S0")
                && line.contains("F3000")),
            "[{label}] G1 overscan mode should emit laser-off feed moves. Got: {lines:?}"
        );
    }

    #[test]
    fn overscan_exit_g1_binary_horizontal() {
        assert_overscan_exit_has_feed(
            PowerMode::Binary,
            ScanAxis::Horizontal,
            vec![200],
            "Binary+Horizontal",
        );
    }

    #[test]
    fn overscan_exit_g1_binary_vertical() {
        assert_overscan_exit_has_feed(
            PowerMode::Binary,
            ScanAxis::Vertical,
            vec![200],
            "Binary+Vertical",
        );
    }

    #[test]
    fn overscan_exit_g1_grayscale_fallback_horizontal() {
        // Empty power_values triggers the grayscale fallback path
        assert_overscan_exit_has_feed(
            PowerMode::Grayscale,
            ScanAxis::Horizontal,
            vec![],
            "GrayscaleFallback+Horizontal",
        );
    }

    #[test]
    fn overscan_exit_g1_grayscale_fallback_vertical() {
        assert_overscan_exit_has_feed(
            PowerMode::Grayscale,
            ScanAxis::Vertical,
            vec![],
            "GrayscaleFallback+Vertical",
        );
    }

    #[test]
    fn overscan_exit_g1_grayscale_subrun_horizontal() {
        // Non-empty power_values triggers the sub-run path
        assert_overscan_exit_has_feed(
            PowerMode::Grayscale,
            ScanAxis::Horizontal,
            vec![200],
            "GrayscaleSubrun+Horizontal",
        );
    }

    #[test]
    fn overscan_exit_g1_grayscale_subrun_vertical() {
        assert_overscan_exit_has_feed(
            PowerMode::Grayscale,
            ScanAxis::Vertical,
            vec![200],
            "GrayscaleSubrun+Vertical",
        );
    }

    #[test]
    fn overscan_g1_mode_binary_vertical() {
        assert_overscan_g1_mode_has_s0_feed(
            PowerMode::Binary,
            ScanAxis::Vertical,
            vec![200],
            "Binary+Vertical",
        );
    }

    #[test]
    fn overscan_g1_mode_grayscale_fallback_vertical() {
        assert_overscan_g1_mode_has_s0_feed(
            PowerMode::Grayscale,
            ScanAxis::Vertical,
            vec![],
            "GrayscaleFallback+Vertical",
        );
    }

    #[test]
    fn overscan_g1_mode_grayscale_subrun_vertical() {
        assert_overscan_g1_mode_has_s0_feed(
            PowerMode::Grayscale,
            ScanAxis::Vertical,
            vec![200],
            "GrayscaleSubrun+Vertical",
        );
    }

    #[test]
    fn interpolate_scanning_offset_duplicate_speeds_no_div_zero() {
        // Two entries with identical speed values — should return first entry's offset, not NaN
        let offsets = vec![(1000.0, 0.05), (1000.0, 0.15)];
        let result = interpolate_scanning_offset(&offsets, 1000.0);
        assert!(result.is_finite(), "Should not produce NaN/Inf");
        assert!(
            (result - 0.05).abs() < f64::EPSILON,
            "Should return first entry's offset"
        );
    }

    fn index_test_vector(entry: &str, x: f64) -> PlanSegment {
        PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(x, 5.0), Point2D::new(x + 10.0, 5.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: entry.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }
    }

    fn index_test_raster(rows: usize) -> PlanSegment {
        let mut segment = raster_segment_with_runs(
            vec![ScanRun {
                start_x_mm: 5.0,
                end_x_mm: 25.0,
                power_values: vec![],
            }],
            ScanDirection::LeftToRight,
            PowerMode::Binary,
            ScanAxis::Horizontal,
            0.0,
            2.0,
        );
        if let PlanSegment::Raster { scanlines, .. } = &mut segment {
            let first = scanlines[0].clone();
            scanlines.clear();
            for row in 0..rows {
                let mut line = first.clone();
                line.y_mm = 10.0 + row as f64 * 0.1;
                line.direction = if row % 2 == 0 {
                    ScanDirection::LeftToRight
                } else {
                    ScanDirection::RightToLeft
                };
                scanlines.push(line);
            }
        }
        segment
    }

    fn index_test_plan() -> ExecutionPlan {
        make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(5.0, 5.0),
            },
            index_test_vector("entry-a", 5.0),
            PlanSegment::Travel {
                start: Point2D::new(15.0, 5.0),
                end: Point2D::new(30.0, 5.0),
            },
            index_test_raster(2),
        ])
    }

    fn collect_indexed(plan: &ExecutionPlan, config: &GcodeConfig) -> (Vec<String>, GcodeIndex) {
        let mut lines = Vec::new();
        let index = generate_gcode_indexed_to(plan, config, &mut |line| {
            lines.push(line);
            Ok(())
        })
        .unwrap();
        (lines, index)
    }

    #[test]
    fn lumos_switches_for_mixed_jobs_only_on_stock_heads() {
        let plan = index_test_plan();
        for head in [None, Some(LumosHead::Fiber), Some(LumosHead::Diode)] {
            let config = GcodeConfig {
                lumos_head: head,
                ..Default::default()
            };
            let lines = generate_gcode(&plan, &config).unwrap();
            let modes = lines
                .iter()
                .filter(|l| l.starts_with("M1S"))
                .map(String::as_str)
                .collect::<Vec<_>>();
            if head.is_some() {
                assert_eq!(modes, ["M1S1", "M1S0"]);
            } else {
                assert!(modes.is_empty());
            }
            assert_eq!(
                lines.iter().any(|l| l == "M38F48"),
                head == Some(LumosHead::Fiber)
            );
        }
    }

    #[test]
    fn indexed_generation_matches_plain_output() {
        let plan = index_test_plan();
        let config = GcodeConfig::default();
        let (lines, _) = collect_indexed(&plan, &config);
        assert_eq!(lines, generate_gcode(&plan, &config).unwrap());
    }

    #[test]
    fn index_points_at_segment_first_lines() {
        let plan = index_test_plan();
        let (lines, index) = collect_indexed(&plan, &GcodeConfig::default());
        assert_eq!(index.segment_first_line.len(), plan.segments.len());
        assert!(lines[index.segment_first_line[0]].starts_with("G0"));
        assert!(
            index
                .segment_first_line
                .windows(2)
                .all(|pair| pair[0] <= pair[1])
        );
        assert_eq!(lines[index.body_end_line], "M5");
        assert_eq!(index.body_end_line, lines.len() - 2);
    }

    #[test]
    fn index_records_air_assist_per_segment() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(5.0, 5.0),
            },
            index_test_vector("entry-plain", 5.0),
            PlanSegment::Travel {
                start: Point2D::new(15.0, 5.0),
                end: Point2D::new(30.0, 5.0),
            },
            index_test_vector("entry-air", 30.0),
        ]);
        let config = GcodeConfig {
            air_assist_cut_entry_ids: vec!["entry-air".to_string()],
            ..GcodeConfig::default()
        };
        let (_, index) = collect_indexed(&plan, &config);
        assert_eq!(index.segment_air_assist, vec![false, false, false, true]);
    }

    /// Replay the X/Y words of the first `upto + 1` lines.
    fn head_after(lines: &[String], upto: usize) -> (f64, f64) {
        let (mut x, mut y) = (0.0, 0.0);
        for line in &lines[..=upto] {
            for word in line.split_whitespace() {
                if let Some(v) = word.strip_prefix('X').and_then(|v| v.parse().ok()) {
                    x = v;
                } else if let Some(v) = word.strip_prefix('Y').and_then(|v| v.parse().ok()) {
                    y = v;
                }
            }
        }
        (x, y)
    }

    fn assert_head(lines: &[String], upto: usize, expected: (f64, f64)) {
        let (x, y) = head_after(lines, upto);
        assert!(
            (x - expected.0).abs() < 1e-6 && (y - expected.1).abs() < 1e-6,
            "head ({x}, {y}) != {expected:?} after line {upto}"
        );
    }

    #[test]
    fn restart_points_mark_every_raster_row() {
        for use_g0_for_overscan in [true, false] {
            let plan = make_plan(vec![index_test_raster(3)]);
            let config = GcodeConfig {
                use_g0_for_overscan,
                ..GcodeConfig::default()
            };
            let (lines, index) = collect_indexed(&plan, &config);
            let points = &index.restart_points;
            assert_eq!(points.len(), 3, "{lines:?}");
            assert!(points.iter().all(|p| p.kind == RestartKind::RasterRow));
            let starts = [(3.0, 10.0), (27.0, 10.1), (3.0, 10.2)];
            for (point, start) in points.iter().zip(starts) {
                assert_head(&lines, point.line, start);
            }
        }
    }

    /// A long engraving that stopped partway: many raster rows, then vector
    /// paths. For every restart point, the rebuilt start followed by the rest
    /// of the saved lines must leave the machine exactly as the original
    /// program would, and the tail must be the original tail.
    #[test]
    fn continuing_a_long_engraving_rebuilds_the_same_machine_state() {
        use crate::resume::{AirAssistOn, rebuilt_start, scan_modal_state};
        let plan = make_plan(vec![
            index_test_raster(60),
            PlanSegment::Travel {
                start: Point2D::new(25.0, 16.0),
                end: Point2D::new(40.0, 5.0),
            },
            index_test_vector("entry-a", 40.0),
            index_test_vector("entry-a", 70.0),
            index_test_vector("entry-b", 100.0),
        ]);
        let (lines, index) = collect_indexed(&plan, &GcodeConfig::default());
        assert!(
            index.restart_points.len() >= 63,
            "{}",
            index.restart_points.len()
        );
        // The job as it is saved for a later continuation.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.gcode");
        let (_, saved) =
            crate::GcodeSpool::generate_recoverable(&plan, &GcodeConfig::default(), &path).unwrap();
        let original_end = scan_modal_state(lines.iter().map(String::as_str));
        let mut chosen = vec![
            0,
            30,
            index.restart_points.len() - 3,
            index.restart_points.len() - 1,
        ];
        chosen.dedup();
        for i in chosen {
            let point = index.restart_points[i];
            let air = point.air_assist_on.then_some(AirAssistOn {
                gcode: "M8",
                delay_ms: 0,
            });
            let preamble = rebuilt_start(&lines, point.line, "", air).expect("a rebuilt start");
            let tail = &lines[point.line + 1..];
            let continued: Vec<&str> = preamble.iter().chain(tail).map(String::as_str).collect();
            // The preamble puts the machine where the original stood at the
            // restart line, with the laser off and the same modes.
            let at_restart = scan_modal_state(lines[..=point.line].iter().map(String::as_str));
            let after_preamble = scan_modal_state(preamble.iter().map(String::as_str));
            assert_eq!(
                (after_preamble.x, after_preamble.y),
                (at_restart.x, at_restart.y),
                "restart point {i}"
            );
            assert_eq!(after_preamble.laser, at_restart.laser, "restart point {i}");
            assert_eq!(after_preamble.f, at_restart.f, "restart point {i}");
            assert!(after_preamble.absolute);
            // Preamble then tail ends exactly where the original program ends.
            assert_eq!(
                scan_modal_state(continued.iter().copied()),
                original_end,
                "restart point {i}"
            );
            // The continuation streams the preamble, then the saved file's
            // tail line for line.
            let mut spool = crate::GcodeSpool::open_continuation(
                &path,
                &saved.sha256,
                &preamble,
                point.line + 1,
            )
            .unwrap();
            let mut streamed = Vec::new();
            while let Some(line) = spool.next_line().unwrap() {
                streamed.push(line);
            }
            let mut expected = preamble.clone();
            expected.extend_from_slice(&lines[point.line + 1..]);
            assert_eq!(streamed, expected, "restart point {i}");
        }
    }

    fn vector_restart_plan() -> ExecutionPlan {
        make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(5.0, 5.0),
            },
            index_test_vector("entry-a", 5.0),
            index_test_vector("entry-a", 40.0),
            PlanSegment::Travel {
                start: Point2D::new(50.0, 5.0),
                end: Point2D::new(60.0, 5.0),
            },
            index_test_vector("entry-b", 60.0),
        ])
    }

    #[test]
    fn restart_points_mark_every_vector_path() {
        let plan = vector_restart_plan();
        let (lines, index) = collect_indexed(&plan, &GcodeConfig::default());
        let points = &index.restart_points;
        assert_eq!(points.len(), 3, "{lines:?}");
        assert!(points.iter().all(|p| p.kind == RestartKind::VectorPath));
        let starts = [(5.0, 5.0), (40.0, 5.0), (60.0, 5.0)];
        let owners = [1, 2, 4];
        for ((point, start), owner) in points.iter().zip(starts).zip(owners) {
            assert_head(&lines, point.line, start);
            for line in &lines[index.segment_first_line[owner]..=point.line] {
                let burns = line.starts_with("G1")
                    && line
                        .split_whitespace()
                        .any(|w| w.starts_with('S') && w != "S0");
                assert!(!burns, "{line} burns before the restart point");
            }
        }
    }

    #[test]
    fn restart_points_record_segment_and_air_assist() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(5.0, 5.0),
            },
            index_test_vector("entry-plain", 5.0),
            PlanSegment::Travel {
                start: Point2D::new(15.0, 5.0),
                end: Point2D::new(30.0, 5.0),
            },
            index_test_vector("entry-air", 30.0),
        ]);
        let config = GcodeConfig {
            air_assist_cut_entry_ids: vec!["entry-air".to_string()],
            ..GcodeConfig::default()
        };
        let (lines, index) = collect_indexed(&plan, &config);
        let points = &index.restart_points;
        assert_eq!(points.len(), 2, "{lines:?}");
        // The first start repeats the Travel's rapid, so the Travel owns that
        // line; the air-assist lines before the second start break the repeat.
        assert_eq!(
            points.iter().map(|p| p.segment).collect::<Vec<_>>(),
            vec![0, 3]
        );
        assert_eq!(
            points.iter().map(|p| p.air_assist_on).collect::<Vec<_>>(),
            vec![false, true]
        );
        // The marked line is at or after its segment's first line and before the next.
        for point in points {
            assert!(point.line >= index.segment_first_line[point.segment]);
            if let Some(next) = index.segment_first_line.get(point.segment + 1) {
                assert!(point.line < *next);
            }
        }
    }

    #[test]
    fn restart_point_never_marks_laser_on_line() {
        let plan = make_plan(vec![
            PlanSegment::Travel {
                start: Point2D::new(0.0, 0.0),
                end: Point2D::new(5.0, 5.0),
            },
            index_test_vector("entry-a", 5.0),
        ]);
        for plain_perforation in [false, true] {
            let mut plan = plan.clone();
            if plain_perforation
                && let PlanSegment::Vector {
                    perforation_enabled,
                    perforation_on_ms,
                    perforation_off_ms,
                    ..
                } = &mut plan.segments[1]
            {
                *perforation_enabled = true;
                *perforation_on_ms = 50.0;
                *perforation_off_ms = 50.0;
            }
            let config = GcodeConfig {
                use_constant_power: true,
                ..GcodeConfig::default()
            };
            let (lines, index) = collect_indexed(&plan, &config);
            assert!(
                lines.iter().any(|line| line.starts_with("M3 S")),
                "{lines:?}"
            );
            assert_eq!(index.restart_points.len(), 1, "{lines:?}");
            let point = index.restart_points[0];
            let line = &lines[point.line];
            assert!(
                line.starts_with("G0 ") || (line.starts_with("G1 ") && line.contains(" S0")),
                "{line}"
            );
            assert_eq!(point.segment, 0);
            assert_head(&lines, point.line, (5.0, 5.0));
        }
    }

    #[test]
    fn top_right_origin_plan_emits_unmirrored_vector_and_grayscale_raster_gcode() {
        use beambench_core::WorkspaceOrigin;
        use beambench_planner::{
            DirectionMode, PlanWait, ScanRun, apply_workspace_origin_transform,
        };

        let bed_w = 400.0;
        let bed_h = 300.0;
        // Canvas asymmetric vector (10,20)->(40,20)->(40,30) + horizontal grayscale run x=[10,12]
        // with low power on canvas left (64 -> S251) and high power on canvas right (255 -> S1000).
        let mut segments = vec![
            PlanSegment::Vector {
                layer_id: "vec".into(),
                source_object_id: None,
                source_subpath_index: None,
                cut_entry_id: "e1".into(),
                polyline: vec![
                    Point2D::new(10.0, 20.0),
                    Point2D::new(40.0, 20.0),
                    Point2D::new(40.0, 30.0),
                ],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1200.0,
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                wait: PlanWait::default(),
            },
            PlanSegment::Raster {
                layer_id: "img".into(),
                cut_entry_id: "e2".into(),
                scanlines: vec![Scanline {
                    y_mm: 50.0,
                    runs: vec![ScanRun {
                        start_x_mm: 10.0,
                        end_x_mm: 12.0,
                        power_values: vec![64, 255],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                speed_mm_min: 3000.0,
                power_mode: PowerMode::Grayscale,
                scan_angle_deg: 0.0,
                scan_origin: Point2D::new(0.0, 0.0),
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 100.0,
                power_min_percent: 0.0,
                overscan_mm: 0.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 0.0,
                depth_pass: None,
                outlines: Vec::new(),
                wait: PlanWait::default(),
            },
        ];

        apply_workspace_origin_transform(&mut segments, WorkspaceOrigin::TopRight, bed_w, bed_h);
        let plan = make_plan(segments);
        let lines = generate_gcode(&plan, &GcodeConfig::default()).unwrap();
        let gcode = lines.join("\n");

        // Vector moves in TopRight machine coordinates: (390,20) -> (360,20) -> (360,30).
        assert!(gcode.contains("G0 X390.000 Y20.000"), "{gcode}");
        assert!(gcode.contains("G1 X360.000 Y20.000"), "{gcode}");
        assert!(gcode.contains("G1 X360.000 Y30.000"), "{gcode}");

        // Grayscale raster spans machine X=388..390 at Y=50.
        // Machine X 388->389 is canvas X 11..12 (power 255 -> S1000).
        // Machine X 389->390 is canvas X 10..11 (power 64 -> S251).
        assert!(gcode.contains("G0 X388.000 Y50.000"), "{gcode}");
        assert!(gcode.contains("G1 X389.000 F3000 S1000"), "{gcode}");
        assert!(gcode.contains("G1 X390.000 S251"), "{gcode}");
    }

    #[test]
    fn z_step_per_pass_emits_incremental_relative_steps_and_returns_to_start() {
        let mut pass0 = z_test_vector("cut-1", 0.0);
        let mut pass1 = z_test_vector("cut-1", 0.0);
        let mut pass2 = z_test_vector("cut-1", 0.0);
        pass0.wait_mut().unwrap().pass = 0;
        pass1.wait_mut().unwrap().pass = 1;
        pass2.wait_mut().unwrap().pass = 2;
        let plan = make_plan(vec![pass0, pass1, pass2]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_mode: FocusTestZMode::RelativeTemporary,
            z_move_feed_mm_min: 300.0,
            z_offset_cut_entry_ids: vec![("cut-1".to_string(), -0.5)],
            z_step_per_pass_cut_entry_ids: vec![("cut-1".to_string(), -1.0)],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let z_lines: Vec<&str> = gcode
            .iter()
            .filter(|line| line.starts_with("G1 Z"))
            .map(String::as_str)
            .collect();
        // Pass 0: -0.5, Pass 1: -1.0 (total -1.5), Pass 2: -1.0 (total -2.5), Return: +2.5.
        assert_eq!(
            z_lines,
            vec![
                "G1 Z-0.500 F300",
                "G1 Z-1.000 F300",
                "G1 Z-1.000 F300",
                "G1 Z2.500 F300",
            ]
        );
    }

    #[test]
    fn z_reverse_direction_inverts_offset_and_step_per_pass() {
        let mut pass0 = z_test_vector("cut-1", 0.0);
        let mut pass1 = z_test_vector("cut-1", 0.0);
        pass0.wait_mut().unwrap().pass = 0;
        pass1.wait_mut().unwrap().pass = 1;
        let plan = make_plan(vec![pass0, pass1]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_mode: FocusTestZMode::RelativeTemporary,
            z_reverse_direction: true,
            z_move_feed_mm_min: 240.0,
            z_offset_cut_entry_ids: vec![("cut-1".to_string(), -1.0)],
            z_step_per_pass_cut_entry_ids: vec![("cut-1".to_string(), -0.5)],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let z_lines: Vec<&str> = gcode
            .iter()
            .filter(|line| line.starts_with("G1 Z"))
            .map(String::as_str)
            .collect();
        assert_eq!(
            z_lines,
            vec!["G1 Z1.000 F240", "G1 Z0.500 F240", "G1 Z-1.500 F240"]
        );
    }

    #[test]
    fn optimize_z_moves_controls_retract_between_distinct_entries() {
        let plan = make_plan(vec![
            z_test_vector("entry-a", 0.0),
            z_test_vector("entry-b", 10.0),
        ]);
        let base_config = GcodeConfig {
            z_moves_enabled: true,
            z_mode: FocusTestZMode::RelativeTemporary,
            z_move_feed_mm_min: 300.0,
            z_offset_cut_entry_ids: vec![
                ("entry-a".to_string(), -2.0),
                ("entry-b".to_string(), -2.0),
            ],
            ..GcodeConfig::default()
        };

        let unoptimized = generate_gcode(
            &plan,
            &GcodeConfig {
                optimize_z_moves: false,
                ..base_config.clone()
            },
        )
        .unwrap();
        let unopt_z: Vec<&str> = unoptimized
            .iter()
            .filter(|line| line.starts_with("G1 Z"))
            .map(String::as_str)
            .collect();
        // Retracts to 0 between distinct entries when optimize_z_moves is false.
        assert_eq!(
            unopt_z,
            vec![
                "G1 Z-2.000 F300",
                "G1 Z2.000 F300",
                "G1 Z-2.000 F300",
                "G1 Z2.000 F300",
            ]
        );

        let optimized = generate_gcode(
            &plan,
            &GcodeConfig {
                optimize_z_moves: true,
                ..base_config
            },
        )
        .unwrap();
        let opt_z: Vec<&str> = optimized
            .iter()
            .filter(|line| line.starts_with("G1 Z"))
            .map(String::as_str)
            .collect();
        // Keeps Z at -2.0 across both entries and retracts once at job end.
        assert_eq!(opt_z, vec!["G1 Z-2.000 F300", "G1 Z2.000 F300"]);
    }

    #[test]
    fn rotary_axis_a_emits_a_coordinates_and_allows_z_moves() {
        let plan = make_plan(vec![z_test_vector("entry-a", 0.0)]);
        let config = GcodeConfig {
            z_moves_enabled: true,
            z_mode: FocusTestZMode::RelativeTemporary,
            z_offset_cut_entry_ids: vec![("entry-a".to_string(), -1.0)],
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::A,
                command_scale: 2.0,
                surface_origin_x_mm: 0.0,
                surface_origin_y_mm: 0.0,
                axis_origin_mm: 0.0,
            }),
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        assert!(
            gcode.iter().any(|line| line.contains("A")),
            "expected A-axis motion in {gcode:?}"
        );
        assert!(
            !gcode
                .iter()
                .any(|line| (line.starts_with("G0 ") || line.starts_with("G1 "))
                    && line.contains(" Y")),
            "Y axis must not be driven when rotary axis A is active: {gcode:?}"
        );
        assert!(
            gcode.iter().any(|line| line == "G1 Z-1.000 F300"),
            "RotaryAxis::A should allow simultaneous Z focus offsets: {gcode:?}"
        );
    }

    #[test]
    fn per_layer_power_mode_switches_between_m4_and_m3_cleanly() {
        let raster_seg = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 5.0,
                direction: ScanDirection::LeftToRight,
                runs: vec![ScanRun {
                    start_x_mm: 2.0,
                    end_x_mm: 8.0,
                    power_values: vec![],
                }]
                .into(),
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 1500.0,
            layer_id: "L1".to_string(),
            cut_entry_id: "fill-entry".to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::zero(),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 60.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.0,
            depth_pass: None,
        };
        let cut_seg = z_test_vector("cut-entry", 0.0);
        let inherit_seg = z_test_vector("inherit-entry", 10.0);
        let plan = make_plan(vec![raster_seg, cut_seg, inherit_seg]);
        let config = GcodeConfig {
            use_constant_power: false,
            power_mode_cut_entry_ids: vec![
                ("fill-entry".to_string(), LayerPowerMode::DynamicM4),
                ("cut-entry".to_string(), LayerPowerMode::ConstantM3),
                ("inherit-entry".to_string(), LayerPowerMode::Inherit),
            ],
            ..GcodeConfig::default()
        };

        let gcode = generate_gcode(&plan, &config).unwrap();
        let laser_modes: Vec<&str> = gcode
            .iter()
            .filter(|line| {
                line.starts_with("M3 ") || line.starts_with("M4 ") || line.as_str() == "M5"
            })
            .map(String::as_str)
            .collect();
        // Preamble M5, raster M4 S0 -> M5, cut M3 S500 -> M5, inherit M4 S500 -> M5, postamble M5.
        assert_eq!(
            laser_modes,
            vec!["M5", "M4 S0", "M5", "M3 S500", "M5", "M4 S500", "M5", "M5"]
        );
    }

    fn dual_source_t1c_sources() -> Vec<GcodeLaserSource> {
        vec![
            GcodeLaserSource {
                id: "diode_450nm".to_string(),
                name: "450 nm Blue Diode".to_string(),
                wavelength_nm: 450,
                kind: beambench_core::GcodeSourceKind::Diode,
                select_gcode: "M500 D12".to_string(),
                visible_for_framing: true,
                power_scale_max: None,
            },
            GcodeLaserSource {
                id: "ir_1030nm".to_string(),
                name: "1030 nm Infrared".to_string(),
                wavelength_nm: 1030,
                kind: beambench_core::GcodeSourceKind::Infrared,
                select_gcode: "M500 D11".to_string(),
                visible_for_framing: false,
                power_scale_max: Some(500),
            },
        ]
    }

    #[test]
    fn multi_source_emits_initial_select_and_m5_before_switching_between_layers() {
        let plan = make_plan(vec![
            index_test_vector("entry-blue-1", 10.0),
            index_test_vector("entry-blue-2", 20.0),
            PlanSegment::Travel {
                start: Point2D::new(20.0, 20.0),
                end: Point2D::new(30.0, 30.0),
            },
            index_test_vector("entry-ir-1", 30.0),
        ]);
        let config = GcodeConfig {
            s_value_max: 1000,
            gcode_sources: dual_source_t1c_sources(),
            gcode_source_cut_entry_ids: vec![
                ("entry-blue-1".to_string(), "diode_450nm".to_string()),
                ("entry-blue-2".to_string(), "diode_450nm".to_string()),
                ("entry-ir-1".to_string(), "ir_1030nm".to_string()),
            ],
            ..GcodeConfig::default()
        };

        let lines = generate_gcode(&plan, &config).unwrap();

        // Blue source selected once at start, preceded immediately by M5.
        let blue_positions: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(idx, line)| (line == "M500 D12").then_some(idx))
            .collect();
        assert_eq!(
            blue_positions.len(),
            1,
            "blue should be selected once: {lines:?}"
        );
        assert_eq!(lines[blue_positions[0] - 1], "M5");

        // Switching to IR emits M5 immediately before M500 D11.
        let ir_positions: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(idx, line)| (line == "M500 D11").then_some(idx))
            .collect();
        assert_eq!(
            ir_positions.len(),
            1,
            "IR should be selected once: {lines:?}"
        );
        assert_eq!(lines[ir_positions[0] - 1], "M5");
        assert!(ir_positions[0] > blue_positions[0]);

        // Blue entry uses global s_value_max (1000 -> 80% = S800); IR entry uses
        // per-source power_scale_max (500 -> 80% = S400).
        let after_blue_before_ir = &lines[blue_positions[0]..ir_positions[0]];
        assert!(after_blue_before_ir.iter().any(|l| l == "M4 S800"));
        let after_ir = &lines[ir_positions[0]..];
        assert!(after_ir.iter().any(|l| l == "M4 S400"));
    }

    #[test]
    fn multi_source_rejects_unknown_entry_and_frame_source_ids_fail_closed() {
        let plan = make_plan(vec![index_test_vector("entry-1", 10.0)]);
        let bad_entry_config = GcodeConfig {
            gcode_sources: dual_source_t1c_sources(),
            gcode_source_cut_entry_ids: vec![(
                "entry-1".to_string(),
                "nonexistent_source".to_string(),
            )],
            ..GcodeConfig::default()
        };
        let err = generate_gcode(&plan, &bad_entry_config).unwrap_err();
        assert!(err.to_string().contains("nonexistent_source"), "{err}");

        let frame_plan = make_plan(vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(10.0, 0.0),
                Point2D::new(10.0, 10.0),
                Point2D::new(0.0, 0.0),
            ],
            power_percent: 1.0,
            speed_mm_min: 1000.0,
        }]);
        let bad_frame_config = GcodeConfig {
            gcode_sources: dual_source_t1c_sources(),
            frame_gcode_source_id: Some("ghost_source".to_string()),
            ..GcodeConfig::default()
        };
        let frame_err = generate_gcode(&frame_plan, &bad_frame_config).unwrap_err();
        assert!(
            frame_err.to_string().contains("ghost_source"),
            "{frame_err}"
        );
    }

    #[test]
    fn visible_source_framing_selects_visible_diode_and_burn_restores_ir() {
        let frame_plan = make_plan(vec![PlanSegment::Frame {
            path: vec![
                Point2D::new(0.0, 0.0),
                Point2D::new(20.0, 0.0),
                Point2D::new(20.0, 20.0),
                Point2D::new(0.0, 0.0),
            ],
            power_percent: 1.0,
            speed_mm_min: 1000.0,
        }]);
        let frame_config = GcodeConfig {
            gcode_prefix: "M3030".to_string(),
            gcode_sources: vec![
                GcodeLaserSource {
                    id: "diode_450nm".to_string(),
                    name: "450 nm Blue Diode".to_string(),
                    wavelength_nm: 450,
                    kind: beambench_core::GcodeSourceKind::Diode,
                    select_gcode: "M3010".to_string(),
                    visible_for_framing: true,
                    power_scale_max: None,
                },
                GcodeLaserSource {
                    id: "ir_1064nm".to_string(),
                    name: "1064 nm Infrared".to_string(),
                    wavelength_nm: 1064,
                    kind: beambench_core::GcodeSourceKind::Infrared,
                    select_gcode: "M3011".to_string(),
                    visible_for_framing: false,
                    power_scale_max: None,
                },
            ],
            frame_gcode_source_id: Some("diode_450nm".to_string()),
            ..GcodeConfig::default()
        };
        let frame_lines = generate_gcode(&frame_plan, &frame_config).unwrap();
        let mode_idx = frame_lines.iter().position(|l| l == "M3030").unwrap();
        let blue_idx = frame_lines.iter().position(|l| l == "M3010").unwrap();
        assert!(
            mode_idx < blue_idx,
            "M3030 must precede M3010: {frame_lines:?}"
        );
        assert_eq!(frame_lines[blue_idx - 1], "M5");
        assert!(!frame_lines.iter().any(|l| l == "M3011"));

        // Burn job for an IR-only layer restores M3011 after M3030 and M5.
        let burn_plan = make_plan(vec![index_test_vector("entry-ir", 10.0)]);
        let burn_config = GcodeConfig {
            frame_gcode_source_id: None,
            gcode_source_cut_entry_ids: vec![("entry-ir".to_string(), "ir_1064nm".to_string())],
            ..frame_config
        };
        let burn_lines = generate_gcode(&burn_plan, &burn_config).unwrap();
        let burn_mode_idx = burn_lines.iter().position(|l| l == "M3030").unwrap();
        let burn_ir_idx = burn_lines.iter().position(|l| l == "M3011").unwrap();
        assert!(burn_mode_idx < burn_ir_idx);
        assert_eq!(burn_lines[burn_ir_idx - 1], "M5");
        assert!(!burn_lines.iter().any(|l| l == "M3010"));
    }

    #[test]
    fn cut_through_pauses_emit_g4_dwell_only_when_nonzero() {
        // Zero pause emits no G4 lines.
        let base_seg = PlanSegment::Vector {
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 600.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
            wait: PlanWait::default(),
        };
        let base_lines =
            generate_gcode(&make_plan(vec![base_seg.clone()]), &GcodeConfig::default()).unwrap();
        assert!(!base_lines.iter().any(|l| l.starts_with("G4 ")));

        // Non-zero start & end pause in dynamic M4 mode switches to M3 for stationary dwell.
        let mut paused_seg = base_seg.clone();
        paused_seg.wait_mut().unwrap().start_pause_ms = 250;
        paused_seg.wait_mut().unwrap().end_pause_ms = 100;
        let m4_lines = generate_gcode(
            &make_plan(vec![paused_seg.clone()]),
            &GcodeConfig::default(),
        )
        .unwrap();
        let mut perforated = paused_seg.clone();
        if let PlanSegment::Vector {
            perforation_enabled,
            perforation_on_ms,
            perforation_off_ms,
            ..
        } = &mut perforated
        {
            *perforation_enabled = true;
            *perforation_on_ms = 200.;
            *perforation_off_ms = 1000.;
        }
        let mut zero = perforated.clone();
        if let PlanSegment::Vector { polyline, wait, .. } = &mut zero {
            polyline[1] = polyline[0];
            wait.end_pause_ms = 0;
        }
        let degenerate =
            generate_gcode(&make_plan(vec![zero, base_seg]), &GcodeConfig::default()).unwrap();
        let dwell = degenerate.iter().position(|l| l == "G4 P0.250").unwrap();
        assert_eq!(degenerate[dwell + 1], "M5");
        let lines = generate_gcode(&make_plan(vec![perforated]), &GcodeConfig::default()).unwrap();
        let end = lines.iter().position(|l| l == "G4 P0.100").unwrap();
        assert_eq!(&lines[end - 2..end], ["G1 F600 S0", "M3 S800"]);
        let g4_start = m4_lines.iter().position(|l| l == "G4 P0.250").unwrap();
        let g4_end = m4_lines.iter().position(|l| l == "G4 P0.100").unwrap();
        let g1_idx = m4_lines.iter().position(|l| l.starts_with("G1 X")).unwrap();
        assert!(m4_lines[g4_start - 2].starts_with("G1 F"));
        assert_eq!(m4_lines[g4_start - 1], "M3 S800");
        assert_eq!(m4_lines[g4_start + 1], "M4 S800");
        assert!(g4_start < g1_idx && g1_idx < g4_end);
        assert_eq!(m4_lines[g4_end - 1], "M3 S800");
        assert_eq!(m4_lines[g4_end + 1], "M5");

        // Constant M3 mode does not emit redundant M3 lines.
        let m3_config = GcodeConfig {
            use_constant_power: true,
            ..GcodeConfig::default()
        };
        let m3_lines = generate_gcode(&make_plan(vec![paused_seg]), &m3_config).unwrap();
        let m3_count = m3_lines.iter().filter(|l| l.starts_with("M3 ")).count();
        assert_eq!(m3_count, 1, "M3 mode should emit one M3 S800: {m3_lines:?}");
        assert!(m3_lines.iter().any(|l| l == "G4 P0.250"));
        assert!(m3_lines.iter().any(|l| l == "G4 P0.100"));
    }

    #[test]
    fn dot_mode_emits_g0_m3_g4_m5_per_dot_and_restores_m4_when_dynamic() {
        let dot_seg = PlanSegment::Dot {
            points: vec![Point2D::new(10.0, 20.0), Point2D::new(10.5, 20.0)],
            dot_time_ms: 2.0,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            source_object_id: None,
            source_subpath_index: None,
            wait: PlanWait::default(),
        };

        let mut invalid = dot_seg.clone();
        if let PlanSegment::Dot { speed_mm_min, .. } = &mut invalid {
            *speed_mm_min = 0.;
        }
        assert!(generate_gcode(&make_plan(vec![invalid]), &GcodeConfig::default()).is_err());
        // Dynamic M4 mode: switches to M3 for each stationary dot pulse and restores M4 afterward.
        let m4_lines = generate_gcode(&make_plan(vec![dot_seg.clone()]), &GcodeConfig::default())
            .expect("dynamic M4 dot gcode");
        let first_dot = m4_lines
            .iter()
            .position(|l| l == "G0 X10.000 Y20.000")
            .unwrap();
        assert_eq!(m4_lines[first_dot + 1], "G1 F1000 S0");
        assert_eq!(m4_lines[first_dot + 6], "G1 F1000 S0");
        assert_eq!(m4_lines[first_dot + 2], "M3 S500");
        assert_eq!(m4_lines[first_dot + 3], "G4 P0.002");
        assert_eq!(m4_lines[first_dot + 4], "M5");
        assert_eq!(m4_lines[first_dot + 5], "G0 X10.500 Y20.000");
        assert_eq!(m4_lines[first_dot + 7], "M3 S500");
        assert_eq!(m4_lines[first_dot + 8], "G4 P0.002");
        assert_eq!(m4_lines[first_dot + 9], "M5");
        assert_eq!(m4_lines[first_dot + 10], "M4 S0");

        // Constant M3 mode does not emit M4 S0.
        let m3_config = GcodeConfig {
            use_constant_power: true,
            ..GcodeConfig::default()
        };
        let m3_lines = generate_gcode(&make_plan(vec![dot_seg]), &m3_config).unwrap();
        assert!(!m3_lines.iter().any(|l| l.starts_with("M4")));

        // Sub-millisecond dot time (0.1 ms) preserves 4-decimal precision (G4 P0.0001).
        let sub_ms = PlanSegment::Dot {
            points: vec![Point2D::new(5.0, 5.0)],
            dot_time_ms: 0.1,
            power_percent: 25.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            source_object_id: None,
            source_subpath_index: None,
            wait: PlanWait::default(),
        };
        let sub_lines = generate_gcode(&make_plan(vec![sub_ms]), &GcodeConfig::default()).unwrap();
        assert!(sub_lines.iter().any(|l| l == "G4 P0.0001"), "{sub_lines:?}");
    }
}
