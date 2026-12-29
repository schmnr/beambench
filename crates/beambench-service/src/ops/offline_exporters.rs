//! Offline machine-file exporters (Beta: TopWisdom `.out`, Trocen `.ud5`; Experimental: HPGL `.plt`).
//!
//! **Strictly offline file generation only.** None of these formats are registered as live
//! controllers or machine sessions.
//!
//! MIT provenance: the TopWisdom `.out` and Trocen `.ud5` wire encoders adapt MIT-licensed
//! `crates/core/src/topwisdom_job.rs`, `crates/core/src/trocen_job.rs`, and
//! `crates/core/src/ruida_job.rs` from PiLight (commit `1aed62f`).

#[cfg(any(test, feature = "test-center"))]
pub(super) mod preview;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use beambench_common::geometry::Point2D;
use beambench_core::{MachineProfile, Project, WorkspaceOrigin};
use beambench_planner::{
    DirectionMode, ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection,
    raster_local_to_world,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::planning::{self, SessionJobOptions};

/// Maximum number of distinct parts/layers permitted in TopWisdom `.out` and Trocen `.ud5` jobs.
/// Trocen preview bitmaps store the layer index in 7 bits with `0x7F` reserved for empty pixels.
pub const MAX_PARTS: usize = 120;

/// Tolerance for bed bounds validation, in millimetres (0.01 mm = 10 µm).
const BOUNDS_TOLERANCE_MM: f64 = 0.01;
const BOUNDS_TOLERANCE_UM: i64 = 10;

/// Maximum signed relative move delta in µm (14-bit two's complement).
const REL_MAX_UM: i64 = 8191;

/// TopWisdom bytewise XOR scramble key.
const TOPWISDOM_KEY: u8 = 0x63;
/// TopWisdom embedded job name (padded with zeros to 21 bytes).
const TOPWISDOM_JOB_NAME: &[u8] = b"beambench";
/// TopWisdom default idle/travel speed between cuts (µm/s = 100 mm/s).
const TOPWISDOM_IDLE_SPEED_UM_S: i64 = 100_000;
/// TopWisdom XOR checksum seed byte.
const TOPWISDOM_CHECKSUM_SEED: u8 = 0x2A;

/// Trocen bytewise XOR scramble key.
const TROCEN_KEY: u8 = 0x7D;
/// Trocen default idle speed (`0xE8 0x61`, µm/s = 100 mm/s).
const TROCEN_IDLE_SPEED_UM_S: i64 = 100_000;
/// Trocen preview pixel sentinel indicating no geometry at that pixel.
const TROCEN_EMPTY_PIXEL: u8 = 0x7F;
const _: () = assert!(MAX_PARTS < TROCEN_EMPTY_PIXEL as usize);

/// HPGL standard resolution: 1016 plotter units per inch = 40 plotter units per millimetre.
const HPGL_UNITS_PER_MM: f64 = 40.0;

/// Safety ceiling for perforation dash expansion.
const MAX_PERFORATION_MOTIONS: usize = 1_000_000;
const MIN_PERFORATION_DISTANCE_MM: f64 = 0.001;

/// Supported offline machine-file export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflineMachineFileFormat {
    TopwisdomOut,
    TrocenUd5,
    HpglPlt,
}

impl OfflineMachineFileFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::TopwisdomOut => "out",
            Self::TrocenUd5 => "ud5",
            Self::HpglPlt => "plt",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::TopwisdomOut => "TopWisdom (.out)",
            Self::TrocenUd5 => "Trocen (.ud5)",
            Self::HpglPlt => "HPGL (.plt)",
        }
    }

    /// Whether this offline exporter is still Experimental (as opposed to Beta Offline Export).
    pub const fn is_experimental(self) -> bool {
        match self {
            Self::TopwisdomOut | Self::TrocenUd5 => false,
            Self::HpglPlt => true,
        }
    }

    pub(super) const fn export_warning(self) -> &'static str {
        match self {
            Self::TopwisdomOut => {
                "Beta offline export: TopWisdom (.out) output has not been validated on physical hardware. Verify bounds, speed, and power on the controller panel before running."
            }
            Self::TrocenUd5 => {
                "Beta offline export: Trocen (.ud5) output has not been validated on physical hardware. Verify bounds, speed, and power on the controller panel before running."
            }
            Self::HpglPlt => {
                "Experimental offline export: HPGL (.plt) output is vector-only and ignores laser power modulation. Verify pen assignments and scale before plotting."
            }
        }
    }
}

/// Result returned after writing an offline machine file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineMachineFileExportResult {
    pub path: String,
    pub format: OfflineMachineFileFormat,
    pub bytes: usize,
    pub layers: usize,
    pub warnings: Vec<String>,
    pub experimental: bool,
}

/// Optional project-derived metadata that augments an [`ExecutionPlan`] during offline export.
#[derive(Debug, Clone, Default)]
pub struct OfflineExportMetadata {
    /// Cut entry IDs with air assist enabled.
    pub air_assist_cut_entry_ids: HashSet<String>,
    /// Optional positive minimum corner power override per cut entry (0..=100%).
    /// Absent (or 0.0 in project) preserves constant min=max power.
    pub min_power_cut_entry_ids: HashMap<String, f64>,
    /// Layer ID -> RGB `[r, g, b]` color from `layer.color_tag`.
    pub layer_colors_rgb: HashMap<String, [u8; 3]>,
    /// Cut entry IDs that specify a non-zero Z offset (in mm).
    pub z_offset_cut_entry_ids: HashMap<String, f64>,
    pub z_step_cut_entry_ids: HashSet<String>,
    /// Layer IDs that specify a non-zero focus/Z step (in mm).
    pub focus_step_layer_ids: HashSet<String>,
    /// Non-zero project-level material height (Z base), if configured.
    pub material_height_mm: Option<f64>,
}

impl OfflineExportMetadata {
    pub fn from_project(project: &Project) -> Self {
        let mut metadata = Self {
            material_height_mm: project
                .material_height_mm
                .filter(|height| height.is_finite() && height.abs() > 1e-9),
            ..Self::default()
        };
        for layer in &project.layers {
            let layer_id = layer.id.to_string();
            metadata
                .layer_colors_rgb
                .insert(layer_id.clone(), parse_hex_rgb(&layer.color_tag.0));
            if layer.focus_step_mm.is_finite()
                && layer.focus_step_mm.abs() > 1e-9
                && layer.global_passes > 1
            {
                metadata.focus_step_layer_ids.insert(layer_id.clone());
            }
            for entry in &layer.entries {
                let entry_id = entry.id.to_string();
                if entry.air_assist {
                    metadata.air_assist_cut_entry_ids.insert(entry_id.clone());
                }
                if entry.power_min_percent.is_finite() && entry.power_min_percent > 0.0 {
                    metadata
                        .min_power_cut_entry_ids
                        .insert(entry_id.clone(), entry.power_min_percent);
                }
                if entry.passes_for_operation() > 1 && entry.z_step_per_pass_mm != 0. {
                    metadata.z_step_cut_entry_ids.insert(entry_id.clone());
                }
                if entry.z_offset_mm.is_finite() && entry.z_offset_mm.abs() > 1e-9 {
                    metadata
                        .z_offset_cut_entry_ids
                        .insert(entry_id.clone(), entry.z_offset_mm);
                }
                if entry.raster_settings.as_ref().is_some_and(|rs| {
                    rs.depth_focus_step_mm.is_finite() && rs.depth_focus_step_mm.abs() > 1e-9
                }) {
                    metadata.focus_step_layer_ids.insert(layer_id.clone());
                }
            }
        }
        metadata
    }

    fn layer_color_rgb(&self, layer_id: &str) -> [u8; 3] {
        self.layer_colors_rgb
            .get(layer_id)
            .copied()
            .unwrap_or([0, 0, 0])
    }
}

/// Compiled offline machine file payload alongside layer count and warnings.
#[derive(Debug, Clone)]
pub struct CompiledOfflineMachineFile {
    pub bytes: Vec<u8>,
    pub layers: usize,
    pub warnings: Vec<String>,
}

/// How an offline controller part executes its moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfflineWork {
    Cut,
    ScanX,
    ScanY,
}

/// Moves represented as `(x_um, y_um, laser_on)` in machine micrometres.
type Moves = Vec<(i64, i64, bool)>;

/// One layer/part extracted from an [`ExecutionPlan`] with constant speed, power, and mode.
#[derive(Debug, Clone)]
pub(crate) struct OfflinePart {
    pub layer_id: String,
    pub cut_entry_id: String,
    pub work: OfflineWork,
    /// Speed in µm/s.
    pub speed_um_s: i64,
    /// Speed in mm/min (for HPGL `VS` pen velocity calculation).
    pub speed_mm_min: f64,
    /// Normalized max power in `0.0..=1.0`.
    pub power: f64,
    /// Normalized min (corner) power in `0.0..=1.0`. Defaults to `power`.
    pub min_power: f64,
    pub air: bool,
    pub two_way: bool,
    pub color_rgb: [u8; 3],
    pub moves: Moves,
}

#[derive(Debug, Clone, Copy)]
struct UmBox {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

impl UmBox {
    const EMPTY: Self = Self {
        x0: i64::MAX,
        y0: i64::MAX,
        x1: i64::MIN,
        y1: i64::MIN,
    };

    fn add(&mut self, x: i64, y: i64) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    fn of(moves: &[(i64, i64, bool)]) -> Self {
        moves.iter().fold(Self::EMPTY, |mut b, &(x, y, _)| {
            b.add(x, y);
            b
        })
    }
}

/// Command buffer supporting the 8 shared TopWisdom/Trocen move opcodes
/// (`0x80..=0x83` laser off, `0xA0..=0xA3` laser on).
struct WireOut {
    buf: Vec<u8>,
    move_bases: [u8; 2],
}

impl WireOut {
    fn with_capacity(capacity: usize, move_bases: [u8; 2]) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
            move_bases,
        }
    }

    fn c(&mut self, bytes: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(bytes);
        self
    }

    fn xy(&mut self, cmd: &[u8], x: i64, y: i64) -> &mut Self {
        self.c(cmd).c(&encode_num35(x)).c(&encode_num35(y))
    }

    fn mv(&mut self, from: Option<(i64, i64)>, x: i64, y: i64, on: bool) {
        let delta = from.map(|(px, py)| (x - px, y - py));
        match delta {
            Some((0, 0)) => {}
            Some((dx, dy)) if dx.abs() <= REL_MAX_UM && dy.abs() <= REL_MAX_UM => {
                let base = self.move_bases[usize::from(on)];
                if dy == 0 {
                    self.c(&[base + 2]).c(&encode_rel2(dx));
                } else if dx == 0 {
                    self.c(&[base + 3]).c(&encode_rel2(dy));
                } else {
                    self.c(&[base + 1]).c(&encode_rel2(dx)).c(&encode_rel2(dy));
                }
            }
            _ => {
                self.xy(&[self.move_bases[usize::from(on)]], x, y);
            }
        }
    }
}

/// 35-bit signed integer encoded across 5 bytes (7 bits per byte, big-endian).
fn encode_num35(v: i64) -> [u8; 5] {
    [28, 21, 14, 7, 0].map(|shift| ((v >> shift) as u8) & 0x7F)
}

/// 14-bit signed relative offset encoded across 2 bytes (7 bits per byte, big-endian).
fn encode_rel2(v: i64) -> [u8; 2] {
    let bits = (v as u16) & 0x3FFF;
    [(bits >> 7) as u8, (bits & 0x7F) as u8]
}

/// 14-bit power value (`0..=16383`) encoded across 2 bytes (7 bits per byte, big-endian).
fn encode_power14(power_0_to_1: f64) -> [u8; 2] {
    let v = ((power_0_to_1.clamp(0.0, 1.0) * 16384.0 + 1e-6) as u16).min(16383);
    [(v >> 7) as u8, (v & 0x7F) as u8]
}

fn mm_to_um_i64(mm: f64) -> ServiceResult<i64> {
    if !mm.is_finite() {
        return Err(ServiceError::invalid_state(
            "Offline export failed: coordinate is not a finite number",
        ));
    }
    let um = (mm * 1000.0).round();
    if !um.is_finite() || um < (i32::MIN as f64) || um > (i32::MAX as f64) {
        return Err(ServiceError::invalid_state(
            "Offline export failed: coordinate is outside supported micrometre range",
        ));
    }
    Ok(um as i64)
}

fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() >= 6
        && let Ok(val) = u32::from_str_radix(&trimmed[..6], 16)
    {
        return [
            ((val >> 16) & 0xFF) as u8,
            ((val >> 8) & 0xFF) as u8,
            (val & 0xFF) as u8,
        ];
    }
    [0, 0, 0]
}

fn color_rgb5(rgb: [u8; 3]) -> [u8; 3] {
    [rgb[0] >> 3, rgb[1] >> 3, rgb[2] >> 3]
}

/// Collapse consecutive laser-off moves and drop trailing laser-off moves.
fn tidy_moves(moves: &[(i64, i64, bool)]) -> Moves {
    let mut out: Moves = Vec::with_capacity(moves.len());
    for &m in moves {
        if !m.2 && out.last().is_some_and(|last| !last.2) {
            out.pop();
        }
        out.push(m);
    }
    if out.last().is_some_and(|last| !last.2) {
        out.pop();
    }
    out
}

fn is_orthogonal_angle(angle_deg: f64) -> bool {
    let rem = angle_deg.rem_euclid(90.0);
    rem < 0.5 || (90.0 - rem) < 0.5
}

fn check_finite_point(pt: Point2D) -> ServiceResult<()> {
    if !pt.x.is_finite() || !pt.y.is_finite() {
        return Err(ServiceError::invalid_state(
            "Offline export failed: plan contains a non-finite coordinate",
        ));
    }
    Ok(())
}

fn expand_perforation_moves(
    points: &[Point2D],
    speed_mm_min: f64,
    on_ms: f64,
    off_ms: f64,
) -> ServiceResult<Moves> {
    if !on_ms.is_finite() || !off_ms.is_finite() || on_ms <= 0.0 || off_ms <= 0.0 {
        return Err(ServiceError::invalid_state(
            "Offline export failed: perforation on/off timings must be finite and positive",
        ));
    }
    let on_dist = speed_mm_min / 60_000.0 * on_ms;
    let off_dist = speed_mm_min / 60_000.0 * off_ms;
    if on_dist < MIN_PERFORATION_DISTANCE_MM || off_dist < MIN_PERFORATION_DISTANCE_MM {
        return Err(ServiceError::invalid_state(
            "Offline export failed: perforation dash length is below 1 µm resolution",
        ));
    }

    let mut moves: Moves = Vec::new();
    let start = points[0];
    moves.push((mm_to_um_i64(start.x)?, mm_to_um_i64(start.y)?, false));
    let mut laser_on = true;
    let mut remaining = on_dist;

    for edge in points.windows(2) {
        let (a, b) = (edge[0], edge[1]);
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let edge_len = dx.hypot(dy);
        if edge_len <= 1e-9 {
            continue;
        }
        let mut cursor = 0.0;
        while cursor + 1e-9 < edge_len {
            let step = remaining.min(edge_len - cursor);
            cursor += step;
            let t = (cursor / edge_len).clamp(0.0, 1.0);
            let px = a.x + dx * t;
            let py = a.y + dy * t;
            moves.push((mm_to_um_i64(px)?, mm_to_um_i64(py)?, laser_on));
            if moves.len() > MAX_PERFORATION_MOTIONS {
                return Err(ServiceError::invalid_state(
                    "Offline export failed: perforation expansion exceeded safety motion limit",
                ));
            }
            remaining -= step;
            if remaining <= 1e-9 {
                laser_on = !laser_on;
                remaining = if laser_on { on_dist } else { off_dist };
            }
        }
    }
    Ok(moves)
}

/// Extract validated offline parts from an [`ExecutionPlan`] and [`MachineProfile`].
///
/// Enforces fail-closed safety checks before any wire encoding happens:
/// - Refuses rotary-enabled profiles for all formats.
/// - Refuses failed planning entries, unresolved offset fills, and galvo-only paths.
/// - Refuses non-finite coordinates and invalid speeds.
/// - For TopWisdom `.out` and Trocen `.ud5`:
///   - Refuses Z moves / non-zero Z offsets / focus stepping / sliced depth passes.
///   - Refuses grayscale / variable-power raster modulation.
///   - Refuses empty jobs ("Nothing to export").
///   - Refuses coordinates or extents outside `profile.bed_width_mm × profile.bed_height_mm`
///     (with 0.01 mm tolerance).
///   - Enforces at most [`MAX_PARTS`] (120) parts.
pub(crate) fn extract_offline_parts(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    format: OfflineMachineFileFormat,
    metadata: &OfflineExportMetadata,
) -> ServiceResult<(Vec<OfflinePart>, Vec<String>)> {
    let format_name = format.display_name();
    let strict_dsp = matches!(
        format,
        OfflineMachineFileFormat::TopwisdomOut | OfflineMachineFileFormat::TrocenUd5
    );

    if profile.rotary_enabled {
        return Err(ServiceError::invalid_state(format!(
            "{format_name} offline export does not support rotary-enabled machine profiles. Disable rotary mode before exporting."
        )));
    }
    if !plan.failed_entries.is_empty() {
        return Err(ServiceError::invalid_state(format!(
            "Cannot export {format_name}: one or more operations failed planning."
        ))
        .with_details(json!({ "failed_entries": plan.failed_entries })));
    }
    if strict_dsp {
        if !profile.bed_width_mm.is_finite()
            || !profile.bed_height_mm.is_finite()
            || profile.bed_width_mm <= 0.0
            || profile.bed_height_mm <= 0.0
        {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export requires positive finite bed dimensions on the machine profile."
            )));
        }
        if plan.has_depth_passes() {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export does not support Z-stepping or sliced depth engraving."
            )));
        }
        if let Some(height) = metadata.material_height_mm {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export does not support non-zero Z material height ({height:.2} mm). Set material height to 0."
            )));
        }
    }

    let mut parts: Vec<OfflinePart> = Vec::new();
    let mut warnings: Vec<String> = plan.warnings.iter().map(|w| w.message.clone()).collect();
    let mut warned_hpgl_grayscale = false;

    let check_z_metadata = |layer_id: &str, cut_entry_id: &str| -> ServiceResult<()> {
        if metadata.z_step_cut_entry_ids.contains(cut_entry_id) {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export cannot encode per-pass Z movement."
            )));
        }
        if !strict_dsp {
            return Ok(());
        }
        if let Some(&z_offset) = metadata.z_offset_cut_entry_ids.get(cut_entry_id) {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export does not support non-zero Z offset ({z_offset:.2} mm). Set Z offset to 0 before exporting."
            )));
        }
        if metadata.focus_step_layer_ids.contains(layer_id) {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export does not support per-pass Z / focus stepping. Set focus step to 0 before exporting."
            )));
        }
        Ok(())
    };

    let push_part_moves = |parts: &mut Vec<OfflinePart>,
                           layer_id: &str,
                           cut_entry_id: &str,
                           work: OfflineWork,
                           speed_um_s: i64,
                           speed_mm_min: f64,
                           power: f64,
                           min_power: f64,
                           air: bool,
                           two_way: bool,
                           color_rgb: [u8; 3],
                           mut moves: Moves|
     -> ServiceResult<()> {
        if !moves.iter().any(|m| m.2) {
            return Ok(());
        }
        let can_merge = parts.last().is_some_and(|last| {
            last.layer_id == layer_id
                && last.cut_entry_id == cut_entry_id
                && last.work == work
                && last.speed_um_s == speed_um_s
                && (last.power - power).abs() < 1e-6
                && (last.min_power - min_power).abs() < 1e-6
                && last.air == air
                && last.two_way == two_way
        });
        if can_merge {
            parts.last_mut().unwrap().moves.append(&mut moves);
        } else {
            if strict_dsp && parts.len() >= MAX_PARTS {
                return Err(ServiceError::invalid_state(format!(
                    "{format_name} offline export supports at most {MAX_PARTS} distinct layers/settings; reduce the number of distinct layers or speed/power changes."
                )));
            }
            parts.push(OfflinePart {
                layer_id: layer_id.to_string(),
                cut_entry_id: cut_entry_id.to_string(),
                work,
                speed_um_s,
                speed_mm_min,
                power,
                min_power,
                air,
                two_way,
                color_rgb,
                moves,
            });
        }
        Ok(())
    };

    for segment in &plan.segments {
        if segment.wait().start_pause_ms != 0 || segment.wait().end_pause_ms != 0 {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export cannot encode powered pierce pauses."
            )));
        }
        match segment {
            PlanSegment::Travel { start, end } => {
                check_finite_point(*start)?;
                check_finite_point(*end)?;
            }
            PlanSegment::Dot { .. } => {
                return Err(ServiceError::invalid_state(format!(
                    "{format_name} offline export does not support Dot Mode."
                )));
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
                if !power_percent.is_finite() || !speed_mm_min.is_finite() {
                    return Err(ServiceError::invalid_state(
                        "Offline export failed: vector segment has non-finite speed or power",
                    ));
                }
                for &pt in polyline {
                    check_finite_point(pt)?;
                }
                if polyline.len() < 2 || *power_percent <= 0.0 {
                    continue;
                }
                check_z_metadata(layer_id, cut_entry_id)?;
                let speed_um_s = (*speed_mm_min * 1000.0 / 60.0).round() as i64;
                if speed_um_s <= 0 {
                    return Err(ServiceError::invalid_state(
                        "Offline export failed: vector segment has non-positive speed",
                    ));
                }
                let mut emission = polyline.clone();
                if *closed && emission.last() != emission.first() {
                    emission.push(emission[0]);
                }
                let moves = if *perforation_enabled {
                    expand_perforation_moves(
                        &emission,
                        *speed_mm_min,
                        *perforation_on_ms,
                        *perforation_off_ms,
                    )?
                } else {
                    let mut m = Vec::with_capacity(emission.len());
                    for (idx, &pt) in emission.iter().enumerate() {
                        m.push((mm_to_um_i64(pt.x)?, mm_to_um_i64(pt.y)?, idx > 0));
                    }
                    m
                };
                let air = metadata.air_assist_cut_entry_ids.contains(cut_entry_id);
                let color_rgb = metadata.layer_color_rgb(layer_id);
                let max_power = (*power_percent / 100.0).clamp(0.0, 1.0);
                let min_power = match metadata.min_power_cut_entry_ids.get(cut_entry_id).copied() {
                    Some(raw_min) => {
                        if !raw_min.is_finite() || !(0.0..=100.0).contains(&raw_min) {
                            return Err(ServiceError::invalid_state(
                                "Offline export failed: minimum power must be finite and within 0..=100%",
                            ));
                        }
                        // The minimum belongs to the layer. A shape turned down
                        // below it burns at its own power.
                        (raw_min / 100.0).clamp(0.0, max_power)
                    }
                    None => max_power,
                };
                push_part_moves(
                    &mut parts,
                    layer_id,
                    cut_entry_id,
                    OfflineWork::Cut,
                    speed_um_s,
                    *speed_mm_min,
                    max_power,
                    min_power,
                    air,
                    false,
                    color_rgb,
                    moves,
                )?;
            }
            PlanSegment::Frame {
                path,
                power_percent,
                speed_mm_min,
            } => {
                if !power_percent.is_finite() || !speed_mm_min.is_finite() {
                    return Err(ServiceError::invalid_state(
                        "Offline export failed: frame segment has non-finite speed or power",
                    ));
                }
                for &pt in path {
                    check_finite_point(pt)?;
                }
                if path.len() < 2 || *power_percent <= 0.0 {
                    continue;
                }
                let speed_um_s = (*speed_mm_min * 1000.0 / 60.0).round() as i64;
                if speed_um_s <= 0 {
                    return Err(ServiceError::invalid_state(
                        "Offline export failed: frame segment has non-positive speed",
                    ));
                }
                let mut moves = Vec::with_capacity(path.len());
                for (idx, &pt) in path.iter().enumerate() {
                    moves.push((mm_to_um_i64(pt.x)?, mm_to_um_i64(pt.y)?, idx > 0));
                }
                let frame_power = (*power_percent / 100.0).clamp(0.0, 1.0);
                push_part_moves(
                    &mut parts,
                    "__frame__",
                    "__frame__",
                    OfflineWork::Cut,
                    speed_um_s,
                    *speed_mm_min,
                    frame_power,
                    frame_power,
                    false,
                    false,
                    [0, 0, 0],
                    moves,
                )?;
            }
            PlanSegment::Raster {
                scanlines,
                direction_mode,
                power_mode,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                scan_angle_deg,
                scan_origin,
                scan_axis,
                power_max_percent,
                power_min_percent,
                ramp_length_mm,
                depth_pass,
                ..
            } => {
                if !speed_mm_min.is_finite()
                    || !scan_angle_deg.is_finite()
                    || !power_max_percent.is_finite()
                    || !power_min_percent.is_finite()
                    || !ramp_length_mm.is_finite()
                {
                    return Err(ServiceError::invalid_state(
                        "Offline export failed: raster segment has non-finite parameters",
                    ));
                }
                check_finite_point(*scan_origin)?;
                if strict_dsp && depth_pass.is_some() {
                    return Err(ServiceError::invalid_state(format!(
                        "{format_name} offline export does not support Z-stepping or sliced depth passes."
                    )));
                }
                check_z_metadata(layer_id, cut_entry_id)?;

                let has_variable_power_runs = scanlines.iter().any(|line| {
                    line.runs
                        .iter()
                        .any(|run| run.power_values.windows(2).any(|pair| pair[0] != pair[1]))
                });
                let has_ramp_modulation = *ramp_length_mm > 1e-9
                    && (*power_max_percent - *power_min_percent).abs() > 1e-6;
                let is_grayscale = *power_mode == PowerMode::Grayscale
                    || has_variable_power_runs
                    || has_ramp_modulation;

                if strict_dsp && is_grayscale {
                    return Err(ServiceError::invalid_state(format!(
                        "{format_name} offline export does not support grayscale or variable-power raster modulation. Switch the raster layer to a 1-bit dithered or threshold mode."
                    )));
                }
                if !strict_dsp && is_grayscale && !warned_hpgl_grayscale {
                    warnings.push(
                        "HPGL plotter output does not modulate power; grayscale raster runs were exported as constant pen strokes."
                            .to_string(),
                    );
                    warned_hpgl_grayscale = true;
                }

                if *power_max_percent <= 0.0 {
                    continue;
                }
                let speed_um_s = (*speed_mm_min * 1000.0 / 60.0).round() as i64;
                if speed_um_s <= 0 {
                    return Err(ServiceError::invalid_state(
                        "Offline export failed: raster segment has non-positive speed",
                    ));
                }

                let work = if is_orthogonal_angle(*scan_angle_deg) {
                    match scan_axis {
                        ScanAxis::Horizontal => OfflineWork::ScanX,
                        ScanAxis::Vertical => OfflineWork::ScanY,
                    }
                } else {
                    OfflineWork::Cut
                };
                let two_way = matches!(direction_mode, DirectionMode::Bidirectional);

                let mut moves: Moves = Vec::new();
                for scanline in scanlines {
                    if !scanline.y_mm.is_finite() {
                        return Err(ServiceError::invalid_state(
                            "Offline export failed: raster scanline Y coordinate is not finite",
                        ));
                    }
                    let is_ltr = matches!(scanline.direction, ScanDirection::LeftToRight);
                    let mut runs: Vec<_> = scanline.runs.iter().collect();
                    for run in &runs {
                        if !run.start_x_mm.is_finite() || !run.end_x_mm.is_finite() {
                            return Err(ServiceError::invalid_state(
                                "Offline export failed: raster run X coordinate is not finite",
                            ));
                        }
                    }
                    runs.retain(|run| (run.start_x_mm - run.end_x_mm).abs() > 1e-9);
                    if runs.is_empty() {
                        continue;
                    }
                    runs.sort_by(|a, b| {
                        let a_min = a.start_x_mm.min(a.end_x_mm);
                        let b_min = b.start_x_mm.min(b.end_x_mm);
                        if is_ltr {
                            a_min.total_cmp(&b_min)
                        } else {
                            b_min.total_cmp(&a_min)
                        }
                    });
                    for run in runs {
                        let min_x = run.start_x_mm.min(run.end_x_mm);
                        let max_x = run.start_x_mm.max(run.end_x_mm);
                        let (run_start, run_end) = if is_ltr {
                            (min_x, max_x)
                        } else {
                            (max_x, min_x)
                        };
                        let world_start = raster_local_to_world(
                            Point2D::new(run_start, scanline.y_mm),
                            *scan_axis,
                            *scan_angle_deg,
                            *scan_origin,
                        );
                        let world_end = raster_local_to_world(
                            Point2D::new(run_end, scanline.y_mm),
                            *scan_axis,
                            *scan_angle_deg,
                            *scan_origin,
                        );
                        check_finite_point(world_start)?;
                        check_finite_point(world_end)?;
                        let s = (mm_to_um_i64(world_start.x)?, mm_to_um_i64(world_start.y)?);
                        let e = (mm_to_um_i64(world_end.x)?, mm_to_um_i64(world_end.y)?);
                        if s == e {
                            continue;
                        }
                        moves.push((s.0, s.1, false));
                        moves.push((e.0, e.1, true));
                    }
                }

                let air = metadata.air_assist_cut_entry_ids.contains(cut_entry_id);
                let color_rgb = metadata.layer_color_rgb(layer_id);
                let raster_power = (*power_max_percent / 100.0).clamp(0.0, 1.0);
                push_part_moves(
                    &mut parts,
                    layer_id,
                    cut_entry_id,
                    work,
                    speed_um_s,
                    *speed_mm_min,
                    raster_power,
                    raster_power,
                    air,
                    two_way,
                    color_rgb,
                    moves,
                )?;
            }
            PlanSegment::GalvoPath { .. } => {
                return Err(ServiceError::invalid_state(format!(
                    "{format_name} offline export does not support galvo-only marking paths."
                )));
            }
            PlanSegment::OffsetFill { .. } => {
                return Err(ServiceError::invalid_state(format!(
                    "{format_name} offline export does not support unresolved offset-fill segments."
                )));
            }
        }
    }

    // Tidy moves in each part and ensure every part starts with a laser-off move and burns something.
    parts.retain_mut(|part| {
        part.moves = tidy_moves(&part.moves);
        !part.moves.is_empty() && part.moves.iter().any(|m| m.2)
    });

    if parts.is_empty() {
        return Err(ServiceError::invalid_state(
            "Nothing to export: the execution plan contains no burning paths.",
        ));
    }

    if strict_dsp {
        if parts.len() > MAX_PARTS {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export supports at most {MAX_PARTS} distinct layers/settings."
            )));
        }
        let job_box = parts.iter().fold(UmBox::EMPTY, |mut acc, part| {
            let b = UmBox::of(&part.moves);
            acc.add(b.x0, b.y0);
            acc.add(b.x1, b.y1);
            acc
        });
        let bed_w_um = mm_to_um_i64(profile.bed_width_mm)?;
        let bed_h_um = mm_to_um_i64(profile.bed_height_mm)?;
        let width_um = job_box.x1 - job_box.x0;
        let height_um = job_box.y1 - job_box.y0;
        if job_box.x0 < -BOUNDS_TOLERANCE_UM
            || job_box.y0 < -BOUNDS_TOLERANCE_UM
            || job_box.x1 > bed_w_um + BOUNDS_TOLERANCE_UM
            || job_box.y1 > bed_h_um + BOUNDS_TOLERANCE_UM
            || width_um > bed_w_um + BOUNDS_TOLERANCE_UM
            || height_um > bed_h_um + BOUNDS_TOLERANCE_UM
        {
            return Err(ServiceError::invalid_state(format!(
                "{format_name} offline export refused: job geometry ({:.2} × {:.2} mm) exceeds the machine bed ({:.2} × {:.2} mm, tolerance {:.2} mm).",
                width_um as f64 / 1000.0,
                height_um as f64 / 1000.0,
                profile.bed_width_mm,
                profile.bed_height_mm,
                BOUNDS_TOLERANCE_MM,
            )));
        }
    }

    warnings.push(format.export_warning().to_string());
    Ok((parts, warnings))
}

// ---------------------------------------------------------------------------
// Encoder 1: TopWisdom `.out`
// ---------------------------------------------------------------------------

fn topwisdom_mode(part: &OfflinePart) -> u8 {
    match (part.work, part.two_way) {
        (OfflineWork::Cut, _) => 0,
        (OfflineWork::ScanX, true) => 1,
        (OfflineWork::ScanX, false) => 2,
        (OfflineWork::ScanY, true) => 3,
        (OfflineWork::ScanY, false) => 4,
    }
}

fn write_topwisdom_layer(o: &mut WireOut, part: &OfflinePart, zero: (i64, i64), usb: bool) {
    let rows = part.work != OfflineWork::Cut;
    o.c(&[0xCD, 1, topwisdom_mode(part)]);
    // AutoLaser layer color bytes (black)
    if usb {
        o.c(&[0xe0, 0x11, 0, 0, 0, 40, 0, 0, 0, 40]);
    } else {
        o.c(&[0xE0, 0x11]).c(&[0; 8]);
        o.c(&[0xC3, 1, 0]);
    }
    o.c(&[0xC5, 2]).c(&encode_num35(part.speed_um_s));
    o.c(&[0xC5, 4]).c(&encode_num35(if rows {
        part.speed_um_s
    } else {
        TOPWISDOM_IDLE_SPEED_UM_S
    }));
    let min_pw = encode_power14(part.min_power);
    let max_pw = encode_power14(part.power);
    // Smallest (corner) power on 0xC0 0x01 and largest power on 0xC0 0x02.
    o.c(&[0xC0, 1]).c(&min_pw).c(&[0xC0, 2]).c(&max_pw);
    o.c(&[0xC0, 8, 0, 0]).c(&[0xC0, 3, 0, 0]);
    if !usb {
        for code in 0x15..=0x18 {
            o.c(&[0xC0, code]).c(&max_pw);
        }
    }
    o.c(&[0xC0, 4, u8::from(part.air), 0]);
    for code in [5, 6, 9] {
        o.c(&[0xC0, code, 0, 0]);
    }
    let mut from: Option<(i64, i64)> = None;
    for &(x, y, on) in &part.moves {
        let (rx, ry) = (x - zero.0, y - zero.1);
        if !on && (from.is_none() || !rows) {
            if from.is_some() {
                o.c(&[0xE2, 2]);
            }
            o.c(&[0x80])
                .c(&encode_num35(rx))
                .c(&encode_num35(ry))
                .c(&[0x82])
                .c(&encode_rel2(0));
        } else {
            o.mv(from, rx, ry, on);
        }
        from = Some((rx, ry));
    }
    o.c(&[0xE2, 2]);
}

/// Encode extracted offline parts into a scrambled TopWisdom `.out` binary file.
pub(crate) fn encode_topwisdom_out(
    parts: &[OfflinePart],
    profile: &MachineProfile,
) -> ServiceResult<Vec<u8>> {
    encode_topwisdom(parts, profile, false)
}

/// Read the placement from the final USB file so the operator reviews the
/// coordinates sent to the panel, including any raster overscan.
fn verify_usb_path(mut bytes: &[u8], bounds: [i64; 4]) -> Option<()> {
    // Read independently of the writer. Coordinates in an absolute USB program
    // must stay inside the exact rectangle shown for review, including travel.
    fn take(data: &mut &[u8], n: usize) -> Option<i64> {
        let (part, tail) = data.split_at_checked(n)?;
        *data = tail;
        let raw = part.iter().try_fold(0i64, |v, b| {
            let digit = b ^ TOPWISDOM_KEY;
            (digit < 128).then_some((v << 7) + i64::from(digit))
        })?;
        let shift = 64 - 7 * n;
        Some((raw << shift) >> shift)
    }
    let [left, top, right, bottom] = bounds;
    let mut actual = UmBox::EMPTY;
    let mut point = None;
    let mut powered = false;
    let mut in_layer = false;
    while let Some((&command, rest)) = bytes.split_first() {
        bytes = rest;
        let op = command ^ TOPWISDOM_KEY;
        match op {
            0xcd => {
                if in_layer || take(&mut bytes, 1)? != 1 || !(0..=4).contains(&take(&mut bytes, 1)?)
                {
                    return None;
                }
                // Color, two speed records and eight power / accessory records.
                let layer = bytes.get(..56)?;
                if layer[..10]
                    != [0xe0, 0x11, 0, 0, 0, 40, 0, 0, 0, 40].map(|byte| byte ^ TOPWISDOM_KEY)
                {
                    return None;
                }
                for (i, kind) in [2, 4].into_iter().enumerate() {
                    let start = 10 + 7 * i;
                    if layer[start] ^ TOPWISDOM_KEY != 0xc5
                        || layer[start + 1] ^ TOPWISDOM_KEY != kind
                    {
                        return None;
                    }
                    let speed = take(&mut &layer[start + 2..], 5)?;
                    if !(1..=600_000).contains(&speed) {
                        return None;
                    }
                }
                let mut minimum = 0;
                for (record, index) in layer[24..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip([1, 2, 8, 3, 4, 5, 6, 9])
                {
                    let [op, kind, high, low] = record.map(|b| b ^ TOPWISDOM_KEY);
                    if op != 0xc0 || kind != index || high >= 128 || low >= 128 {
                        return None;
                    }
                    // Power is unsigned 14-bit. Only the air flag can be set
                    // among the remaining accessory records in a USB job.
                    let value = (u16::from(high) << 7) | u16::from(low);
                    match kind {
                        1 => minimum = value,
                        2 if value >= minimum => (),
                        4 if high <= 1 && low == 0 => (),
                        3 | 5 | 6 | 8 | 9 if value == 0 => (),
                        _ => return None,
                    }
                }
                bytes = &bytes[56..];
                in_layer = true;
                continue;
            }
            0xe2 if point.is_some() && take(&mut bytes, 1)? == 2 => {
                in_layer = false;
                point = None;
                continue;
            }
            0x80..=0x83 | 0xa0..=0xa3 if in_layer && (point.is_some() || op == 0x80) => {}
            _ => return None,
        }
        let (x, y) = point.unwrap_or((0, 0));
        let pos = match op & 3 {
            0 => (take(&mut bytes, 5)?, take(&mut bytes, 5)?),
            1 => (x + take(&mut bytes, 2)?, y + take(&mut bytes, 2)?),
            2 => (x + take(&mut bytes, 2)?, y),
            _ => (x, y + take(&mut bytes, 2)?),
        };
        if !(left..=right).contains(&pos.0) || !(top..=bottom).contains(&pos.1) {
            return None;
        }
        powered |= op >= 0xa0 && point != Some(pos);
        actual.add(pos.0, pos.1);
        point = Some(pos);
    }
    (point.is_some() && powered && [actual.x0, actual.y0, actual.x1, actual.y1] == bounds)
        .then_some(())
}

pub(super) fn topwisdom_usb_bounds(file: &[u8], bed: [f64; 2]) -> Result<[f64; 4], String> {
    // Length and name records, program setup, travel, then four E0 registers.
    const SETTINGS: usize = 20 + 45 + 4;
    const MODE: usize = SETTINGS + 63 + 3;
    const EXTENTS: usize = MODE + 4 + 22 + 16;
    const INVALID: &str = "Invalid TopWisdom USB file. Check the job and placement.";
    let mut header = [0u8; EXTENTS + 28];
    if file.len() < header.len() + 7 || !bed.iter().all(|v| v.is_finite() && *v > 0.) {
        return Err(INVALID.into());
    }
    for (out, byte) in header.iter_mut().zip(file) {
        *out = byte ^ TOPWISDOM_KEY;
    }
    let checksum = file[20..file.len() - 4]
        .iter()
        .fold(TOPWISDOM_CHECKSUM_SEED, |acc, b| acc ^ b ^ TOPWISDOM_KEY);
    if header[..2] != [0xe2, 0]
        || header[2..6] != encode_num35(file.len() as i64 - 20)[1..]
        || header[6..8] != [0xe2, 1]
        || &header[8..17] != TOPWISDOM_JOB_NAME
        || header[17..20] != [0xc5, 0, 0]
        || header[SETTINGS..SETTINGS + 5] != [0xe0, 0x12, 0, 0x22, 0x0e]
        || header[MODE..MODE + 4] != [0xd1, 0x19, 0xd1, 0]
        || header[EXTENTS - 16..EXTENTS - 10] != [0xe0, 4, 0, 1, 0, 1]
        || !file.ends_with(
            &[0xe0, 0, 0xd0, 0xe3, 2, checksum >> 7, checksum & 127].map(|b| b ^ TOPWISDOM_KEY),
        )
    {
        return Err(INVALID.into());
    }
    let mut coords = [0.; 4];
    for (i, record) in header[EXTENTS..].as_chunks::<7>().0.iter().enumerate() {
        if record[..2] != [0xe0, 6 + i as u8] || record[2..].iter().any(|b| *b > 127) {
            return Err(INVALID.into());
        }
        let um = record[2..]
            .iter()
            .fold(0u64, |n, b| (n << 7) + u64::from(*b));
        coords[i] = um as f64 / 1000.;
    }
    let [left, right, top, bottom] = coords;
    if left > right || top > bottom || right > bed[0] || bottom > bed[1] {
        return Err(INVALID.into());
    }
    let extent = [left, top, right, bottom].map(|mm| (mm * 1000.).round() as i64);
    let width = encode_num35(extent[2] - extent[0]);
    let height = encode_num35(extent[3] - extent[1]);
    if header[EXTENTS - 10..EXTENTS - 5] != width
        || header[EXTENTS - 5..EXTENTS] != height
        || header[24..29] != width
        || header[33..38] != height
    {
        return Err(INVALID.into());
    }
    let body = file.get(header.len()..file.len() - 7).ok_or(INVALID)?;
    let setup = [0xe0, 0x0a, 0, 0xe0, 0x0b, 2].map(|b| b ^ TOPWISDOM_KEY);
    verify_usb_path(body.strip_prefix(&setup).ok_or(INVALID)?, extent).ok_or(INVALID)?;
    Ok([left, top, right, bottom])
}

pub(super) fn encode_topwisdom(
    parts: &[OfflinePart],
    profile: &MachineProfile,
    usb: bool,
) -> ServiceResult<Vec<u8>> {
    if parts.is_empty() {
        return Err(ServiceError::invalid_state(
            "Nothing to export: no TopWisdom parts provided.",
        ));
    }
    let job_box = parts.iter().fold(UmBox::EMPTY, |mut acc, part| {
        let b = UmBox::of(&part.moves);
        acc.add(b.x0, b.y0);
        acc.add(b.x1, b.y1);
        acc
    });
    let width_um = job_box.x1 - job_box.x0;
    let height_um = job_box.y1 - job_box.y0;
    let bed_w_um = mm_to_um_i64(profile.bed_width_mm)?;
    let bed_h_um = mm_to_um_i64(profile.bed_height_mm)?;
    if width_um > bed_w_um + BOUNDS_TOLERANCE_UM || height_um > bed_h_um + BOUNDS_TOLERANCE_UM {
        return Err(ServiceError::invalid_state(
            "TopWisdom (.out) export refused: job dimensions exceed machine bed.",
        ));
    }

    if usb && (job_box.x0 < 0 || job_box.y0 < 0 || job_box.x1 > bed_w_um || job_box.y1 > bed_h_um) {
        return Err(ServiceError::invalid_state(
            "TopWisdom USB job outside the work area.",
        ));
    }
    let base = if usb {
        (0, 0)
    } else {
        (job_box.x0, job_box.y0)
    };
    let w = encode_num35(width_um);
    let h = encode_num35(height_um);
    let zero = encode_num35(0);
    let back_w = encode_num35(job_box.x0 - job_box.x1);
    let back_h = encode_num35(job_box.y0 - job_box.y1);

    let est_cap = parts.iter().map(|p| p.moves.len() * 5).sum::<usize>() + 1024;
    let mut o = WireOut::with_capacity(est_cap, [0x80, 0xA0]);
    o.c(&[0xC5, 0, 0]);
    o.c(&[0xE3, 1, 0, 2]).c(&w).c(&[0xE3, 1, 1, 2]).c(&h);
    o.c(&[0xE3, 1, 0, 2])
        .c(&back_w)
        .c(&[0xE3, 1, 1, 2])
        .c(&back_h)
        .c(&[0; 9]);
    o.c(&[0xE3, 3, 0, 0]);

    let mut fixed = [0u8; 63];
    fixed[0] = 0xE0;
    fixed[1] = 0x12;
    fixed[3] = if usb { 0x22 } else { 0x3B };
    fixed[4] = 0x0E;
    fixed[24] = 0x0E;
    o.c(&fixed);

    o.c(&[0xDD, 0, 0])
        .c(&[0xD1, if usb { 0x19 } else { 0x11 }])
        .c(&[0xD1, 0]);
    o.c(&[0xE0, 5])
        .c(&[0; 10])
        .c(&[0xE0, 0x0C])
        .c(&[0; 5])
        .c(&[0xE0, 0x0E, 0]);
    // Single pass, not an array
    o.c(&[0xE0, 4, 0, 1, 0, 1]).c(&w).c(&h);
    for (code, value) in [
        (6, job_box.x0 - base.0),
        (7, job_box.x1 - base.0),
        (8, job_box.y0 - base.1),
        (9, job_box.y1 - base.1),
    ] {
        o.c(&[0xe0, code]).c(&encode_num35(value));
    }
    if !usb {
        o.c(&[0xE0, 0x16, 0]).c(&zero).c(&w).c(&zero).c(&h);
        o.c(&[0xE0, 0x16, 1]).c(&[0; 20]);
    }
    o.c(&[0xE0, 0x0A, 0]).c(&[0xE0, 0x0B, 2]);
    if !usb {
        o.c(&[0xE3, 5, 0]).c(&zero).c(&[0xE3, 5, 1]).c(&zero);
    }
    for part in parts {
        write_topwisdom_layer(&mut o, part, base, usb);
    }
    // USB terminates the final path with the program terminator alone.
    if usb {
        if !o.buf.ends_with(&[0xe2, 2]) {
            return Err(ServiceError::invalid_state(
                "Missing TopWisdom path terminator.",
            ));
        }
        o.buf.truncate(o.buf.len() - 2);
    }
    o.c(&[0xE0, 0]).c(&[0xD0]);
    let checksum = o.buf[if usb { 3 } else { 0 }..]
        .iter()
        .fold(TOPWISDOM_CHECKSUM_SEED, |acc, &b| acc ^ b);
    o.c(&[0xE3, 2, checksum >> 7, checksum & 0x7F]);

    const {
        assert!(TOPWISDOM_JOB_NAME.len() <= 9);
    }
    let mut name = vec![0u8; if usb { 9 } else { 21 }];
    name[..TOPWISDOM_JOB_NAME.len()].copy_from_slice(TOPWISDOM_JOB_NAME);
    let total_len = 6 + 2 + name.len() + o.buf.len();
    let mut file = Vec::with_capacity(total_len);
    file.extend_from_slice(&[0xE2, 0]);
    file.extend_from_slice(&encode_num35(total_len as i64 - 20)[1..]);
    file.extend_from_slice(&[0xE2, 1]);
    file.extend_from_slice(&name);
    file.append(&mut o.buf);

    Ok(file.into_iter().map(|b| b ^ TOPWISDOM_KEY).collect())
}

// ---------------------------------------------------------------------------
// Encoder 2: Trocen `.ud5`
// ---------------------------------------------------------------------------

fn trocen_mode(part: &OfflinePart) -> u8 {
    match (part.work, part.two_way) {
        (OfflineWork::Cut, _) => 0,
        (OfflineWork::ScanX, true) => 1,
        (OfflineWork::ScanX, false) => 2,
        (OfflineWork::ScanY, true) => 3,
        (OfflineWork::ScanY, false) => 4,
    }
}

fn write_trocen_layer(o: &mut WireOut, part: &OfflinePart, rel_moves: &Moves, layer_index: u8) {
    let rows = part.work != OfflineWork::Cut;
    o.c(&[0xCB, 1, trocen_mode(part)])
        .c(&[0xCB, 2, 0, layer_index])
        .c(&[0xCB, 1, 0x10]);
    o.c(&[0xCB, 1, 0x12 + u8::from(part.air)]);
    o.c(&[0xC8, 2])
        .c(&encode_num35(part.speed_um_s))
        .c(&[0xC8, 3])
        .c(&encode_num35(0));
    let min_pw = encode_power14(part.min_power);
    let max_pw = encode_power14(part.power);
    o.c(&[0xC9, 1])
        .c(&min_pw)
        .c(&[0xC9, 2])
        .c(&max_pw)
        .c(&[0xCD, 0, 0, 0]);
    o.c(&[0xCC, 0x12])
        .c(&encode_num35(0))
        .c(&[0xCC, 0x13])
        .c(&encode_num35(0));

    let write_shape = |o: &mut WireOut, shape_moves: &[(i64, i64, bool)]| {
        let sb = UmBox::of(shape_moves);
        o.xy(&[0xCC, 0x14], sb.y0, sb.y1)
            .xy(&[0xCC, 0x15], sb.x0, sb.x1);
        let mut from = None;
        for &(x, y, on) in shape_moves {
            o.mv(from, x, y, on);
            from = Some((x, y));
        }
    };

    if rows {
        write_shape(o, rel_moves);
    } else {
        let mut start = 0;
        for i in 1..=rel_moves.len() {
            if i == rel_moves.len() || !rel_moves[i].2 {
                write_shape(o, &rel_moves[start..i]);
                start = i;
            }
        }
    }
    o.c(&[0xE8, 0]);
}

/// Render a square `size × size` layer-index panel preview bitmap, centered and scaled to fit.
fn render_trocen_preview(
    layers: &[Moves],
    (w, h): (i64, i64),
    origin: WorkspaceOrigin,
    size: usize,
) -> Vec<u8> {
    let mut dots = vec![TROCEN_EMPTY_PIXEL; size * size];
    let max = (size - 1) as f64;
    let scale = size as f64 / w.max(h).max(1) as f64;
    let edge = |dim: i64| ((size as f64 - dim as f64 * scale) / 2.0).floor();
    let (ex, ey) = (edge(w), edge(h));
    // BottomLeft puts Y=0 at the front and TopRight puts X=0 at the right;
    // invert flipped axes so the panel preview shows top-down from the front.
    let flip_x = origin.flips_x();
    let flip_y = origin.flips_y();
    let to_dot = |x: i64, y: i64| {
        let px = if flip_x { w - x } else { x };
        let py = if flip_y { h - y } else { y };
        (
            (ex + px as f64 * scale).round().clamp(0.0, max),
            (ey + py as f64 * scale).round().clamp(0.0, max),
        )
    };

    for (layer_idx, moves) in layers.iter().enumerate() {
        let mut from = (0.0, 0.0);
        for &(x, y, on) in moves {
            let to = to_dot(x, y);
            if on {
                let steps = f64::max((to.0 - from.0).abs(), (to.1 - from.1).abs()).max(1.0);
                for step in 0..=steps as usize {
                    let t = step as f64 / steps;
                    let px = (from.0 + (to.0 - from.0) * t).round().clamp(0.0, max) as usize;
                    let py = (from.1 + (to.1 - from.1) * t).round().clamp(0.0, max) as usize;
                    dots[py * size + px] = layer_idx as u8;
                }
            }
            from = to;
        }
    }
    dots
}

fn write_trocen_display_layer(o: &mut WireOut, part: &OfflinePart, layer_index: u8) {
    let two = |v: i64| [((v >> 7) as u8) & 0x7F, (v as u8) & 0x7F];
    let max_pw = two((part.power.clamp(0.0, 1.0) * 1000.0).round() as i64);
    let min_pw = two((part.min_power.clamp(0.0, 1.0) * 1000.0).round() as i64);
    let rows = part.work != OfflineWork::Cut;
    o.c(&[0xDD, 0, 0, layer_index])
        .c(&[0xDD, 7, u8::from(rows)])
        .c(&[0xDD, 1])
        .c(&color_rgb5(part.color_rgb));
    let speed_tenths = part.speed_um_s / 100;
    o.c(&[0xDD, 2])
        .c(&two(speed_tenths))
        .c(&[0xDD, 0x18, ((speed_tenths >> 14) as u8) & 0x7F]);
    o.c(&[0xDD, 3])
        .c(&max_pw)
        .c(&[0xDD, 4])
        .c(&min_pw)
        .c(&[0xDD, 5, 0, 0])
        .c(&[0xDD, 6, 0, 0]);
    let secondary_tubes: &[u8] = if rows {
        &[0x13, 0x15]
    } else {
        &[0x13, 0x15, 0x23, 0x25]
    };
    for &code in secondary_tubes {
        o.c(&[0xDD, code])
            .c(&two(500))
            .c(&[0xDD, code + 1])
            .c(&two(400));
    }
    o.c(&[0xDD, 0x17]).c(&two(500)).c(&[0xDD, 0x7F]);
}

/// Encode extracted offline parts into a scrambled Trocen `.ud5` binary file.
pub(crate) fn encode_trocen_ud5(
    parts: &[OfflinePart],
    profile: &MachineProfile,
) -> ServiceResult<Vec<u8>> {
    if parts.is_empty() {
        return Err(ServiceError::invalid_state(
            "Nothing to export: no Trocen parts provided.",
        ));
    }
    if parts.len() > MAX_PARTS {
        return Err(ServiceError::invalid_state(format!(
            "Trocen (.ud5) offline export supports at most {MAX_PARTS} layers."
        )));
    }

    let job_box = parts.iter().fold(UmBox::EMPTY, |mut acc, part| {
        let b = UmBox::of(&part.moves);
        acc.add(b.x0, b.y0);
        acc.add(b.x1, b.y1);
        acc
    });
    let width_um = job_box.x1 - job_box.x0;
    let height_um = job_box.y1 - job_box.y0;
    let bed_w_um = mm_to_um_i64(profile.bed_width_mm)?;
    let bed_h_um = mm_to_um_i64(profile.bed_height_mm)?;
    if width_um > bed_w_um + BOUNDS_TOLERANCE_UM || height_um > bed_h_um + BOUNDS_TOLERANCE_UM {
        return Err(ServiceError::invalid_state(
            "Trocen (.ud5) export refused: job dimensions exceed machine bed.",
        ));
    }

    let rel_layers: Vec<Moves> = parts
        .iter()
        .map(|part| {
            part.moves
                .iter()
                .map(|&(x, y, on)| (x - job_box.x0, y - job_box.y0, on))
                .collect()
        })
        .collect();
    let burns = rel_layers.iter().flatten().filter(|m| m.2).count();

    let est_cap = rel_layers.iter().map(|l| l.len() * 5).sum::<usize>() + 65_536;
    let mut o = WireOut::with_capacity(est_cap, [0x80, 0xA0]);
    o.c(&[0xD8, 0]).c(&[0xD4, 1]);
    o.c(&[0xE8, 5]).c(&encode_num35(burns as i64));
    o.xy(&[0xE8, 6], 0, 0)
        .c(&[0xE8, 0x10])
        .c(&encode_num35(0))
        .c(&[0xE8, 0x16])
        .c(&encode_num35(0));
    // Design placement on the bed (origin corner in µm)
    o.xy(&[0xE8, 9], job_box.x0, job_box.y0);
    o.xy(&[0xE8, 3], width_um, 0).xy(&[0xE8, 7], 0, height_um);
    o.xy(&[0xE8, 0x11], 0, 0)
        .xy(&[0xE8, 0x12], width_um, height_um);
    // Single pass, not an array
    o.xy(&[0xE8, 4, 0, 1, 0, 1], width_um, height_um)
        .xy(&[0xE8, 0x18], width_um, height_um)
        .xy(&[0xE8, 0x13], 0, 0);
    o.c(&[0xE8, 0x14, 0]).c(&[0xE8, 0x19, 4]);
    o.xy(&[0xE8, 0x15], 0, width_um)
        .xy(&[0xE8, 0x20], 0, height_um);
    o.c(&[0xE8, 0x17, 0x1A])
        .c(&[0xE8, 0x61])
        .c(&encode_num35(TROCEN_IDLE_SPEED_UM_S));

    for (idx, (part, rel_moves)) in parts.iter().zip(&rel_layers).enumerate() {
        write_trocen_layer(&mut o, part, rel_moves, idx as u8);
    }

    // Running byte sum of everything after the initial 0xD8 byte
    let checksum: i64 = o.buf[1..].iter().map(|&b| i64::from(b)).sum();
    o.c(&[0xD8, 0x10]).c(&encode_num35(checksum)).c(&[0xD9]);

    // Layer palette
    o.c(&[0xD1]);
    for part in parts {
        o.c(&color_rgb5(part.color_rgb));
    }

    // Panel preview bitmaps: 208×208 (0xD2) and 136×136 (0xD3)
    o.c(&[0xD2]).c(&render_trocen_preview(
        &rel_layers,
        (width_um, height_um),
        profile.origin,
        208,
    ));
    o.c(&[0xD3]).c(&render_trocen_preview(
        &rel_layers,
        (width_um, height_um),
        profile.origin,
        136,
    ));

    // Trailing panel display layer summary
    o.c(&[0xDE]);
    for (idx, part) in parts.iter().enumerate() {
        write_trocen_display_layer(&mut o, part, idx as u8);
    }
    o.c(&[0xD0]);

    Ok(o.buf.into_iter().map(|b| b ^ TROCEN_KEY).collect())
}

// ---------------------------------------------------------------------------
// Encoder 3: HPGL `.plt`
// ---------------------------------------------------------------------------

/// Encode extracted offline parts into a standard HPGL `.plt` file (40 plotter units / mm).
pub(crate) fn encode_hpgl_plt(
    parts: &[OfflinePart],
    profile: &MachineProfile,
) -> ServiceResult<Vec<u8>> {
    if parts.is_empty() {
        return Err(ServiceError::invalid_state(
            "Nothing to export: no HPGL geometry provided.",
        ));
    }
    let flip_x =
        profile.origin.flips_x() && profile.bed_width_mm.is_finite() && profile.bed_width_mm > 0.0;
    let flip_y = !profile.origin.flips_y()
        && profile.bed_height_mm.is_finite()
        && profile.bed_height_mm > 0.0;
    let to_hpgl = |x_um: i64, y_um: i64| -> (i64, i64) {
        let x_mm = x_um as f64 / 1000.0;
        let y_mm = y_um as f64 / 1000.0;
        let x_hpgl = if flip_x {
            profile.bed_width_mm - x_mm
        } else {
            x_mm
        };
        let y_hpgl = if flip_y {
            profile.bed_height_mm - y_mm
        } else {
            y_mm
        };
        (
            (x_hpgl * HPGL_UNITS_PER_MM).round() as i64,
            (y_hpgl * HPGL_UNITS_PER_MM).round() as i64,
        )
    };

    let mut out =
        String::with_capacity(parts.iter().map(|p| p.moves.len() * 14).sum::<usize>() + 64);
    out.push_str("IN;");

    // Assign distinct pens SP1..SP8 cycling per distinct (layer_id, cut_entry_id).
    let mut pen_map: HashMap<(String, String), usize> = HashMap::new();
    let mut next_pen_index = 0usize;
    let mut active_pen: Option<usize> = None;
    let mut active_speed_cm_s: Option<i64> = None;

    for part in parts {
        let key = (part.layer_id.clone(), part.cut_entry_id.clone());
        let pen = *pen_map.entry(key).or_insert_with(|| {
            let assigned = (next_pen_index % 8) + 1;
            next_pen_index += 1;
            assigned
        });
        if active_pen != Some(pen) {
            out.push_str(&format!("SP{pen};"));
            active_pen = Some(pen);
        }
        let speed_cm_s = ((part.speed_mm_min / 600.0).round() as i64).clamp(1, 127);
        if active_speed_cm_s != Some(speed_cm_s) {
            out.push_str(&format!("VS{speed_cm_s};"));
            active_speed_cm_s = Some(speed_cm_s);
        }

        for &(x_um, y_um, on) in &part.moves {
            let (hx, hy) = to_hpgl(x_um, y_um);
            if on {
                out.push_str(&format!("PD{hx},{hy};"));
            } else {
                out.push_str(&format!("PU{hx},{hy};"));
            }
        }
    }

    out.push_str("PU0,0;SP0;\n");
    Ok(out.into_bytes())
}

// ---------------------------------------------------------------------------
// Public Service & Pure Compilation Entry Points
// ---------------------------------------------------------------------------

/// Pure compilation of an [`ExecutionPlan`] + [`MachineProfile`] into offline machine-file bytes.
pub fn compile_offline_machine_file(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    format: OfflineMachineFileFormat,
) -> ServiceResult<Vec<u8>> {
    compile_offline_machine_file_with_metadata(
        plan,
        profile,
        format,
        &OfflineExportMetadata::default(),
    )
    .map(|compiled| compiled.bytes)
}

/// Pure compilation with full project metadata (air assist, layer colors, Z-offset checks).
pub fn compile_offline_machine_file_with_metadata(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    format: OfflineMachineFileFormat,
    metadata: &OfflineExportMetadata,
) -> ServiceResult<CompiledOfflineMachineFile> {
    let (parts, warnings) = extract_offline_parts(plan, profile, format, metadata)?;
    let layers = parts.len();
    let bytes = match format {
        OfflineMachineFileFormat::TopwisdomOut => encode_topwisdom_out(&parts, profile)?,
        OfflineMachineFileFormat::TrocenUd5 => encode_trocen_ud5(&parts, profile)?,
        OfflineMachineFileFormat::HpglPlt => encode_hpgl_plt(&parts, profile)?,
    };
    Ok(CompiledOfflineMachineFile {
        bytes,
        layers,
        warnings,
    })
}

/// Atomically write offline machine-file bytes to `path` via temp file + persist.
pub fn write_offline_machine_file(path: &Path, bytes: &[u8]) -> ServiceResult<()> {
    let target = crate::persist::resolve_export_target(path);
    let existing = std::fs::metadata(&target).ok();
    let write_in_place = |dest: &Path| -> ServiceResult<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(dest)
            .map_err(|e| ServiceError::persistence(format!("Failed to open export path: {e}")))?;
        file.write_all(bytes)
            .map_err(|e| ServiceError::persistence(format!("Failed to write export file: {e}")))?;
        Ok(())
    };
    if existing.as_ref().is_some_and(|meta| !meta.is_file()) {
        return write_in_place(&target);
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut output = match tempfile::NamedTempFile::new_in(parent) {
        Ok(output) => output,
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied && existing.is_some() =>
        {
            return write_in_place(&target);
        }
        Err(error) => {
            return Err(ServiceError::persistence(format!(
                "Failed to stage offline export file: {error}"
            )));
        }
    };
    output.as_file_mut().write_all(bytes).map_err(|e| {
        ServiceError::persistence(format!("Failed to write staged offline export file: {e}"))
    })?;
    crate::persist::persist_export(output, &target).map_err(|e| {
        ServiceError::persistence(format!("Failed to persist offline export file: {e}"))
    })?;
    Ok(())
}

/// Plan the current open project and atomically export an offline machine file.
pub fn export_offline_machine_file(
    ctx: &ServiceContext,
    path: &Path,
    format: OfflineMachineFileFormat,
    options: &SessionJobOptions,
) -> ServiceResult<OfflineMachineFileExportResult> {
    let (plan, project, profile) = planning::prepare_job_snapshot(ctx, options)?;
    let metadata = OfflineExportMetadata::from_project(&project);
    let compiled = compile_offline_machine_file_with_metadata(&plan, &profile, format, &metadata)?;
    write_offline_machine_file(path, &compiled.bytes)?;

    let path_str = path.to_string_lossy().to_string();
    let experimental = format.is_experimental();
    let result = OfflineMachineFileExportResult {
        path: path_str.clone(),
        format,
        bytes: compiled.bytes.len(),
        layers: compiled.layers,
        warnings: compiled.warnings,
        experimental,
    };

    ctx.emit_event(
        "export.offline_machine_file.exported",
        json!({
            "project_id": plan.project_id,
            "revision_hash": plan.revision_hash,
            "path": path_str,
            "format": format,
            "bytes": result.bytes,
            "layers": result.layers,
            "experimental": experimental,
        }),
    );

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::layer::{Layer, OperationType};
    use beambench_core::object::{ObjectData, ProjectObject, ShapeKind};
    use beambench_planner::{DepthPassTag, ScanRun, Scanline};
    use chrono::Utc;
    use uuid::Uuid;

    fn split_commands(plain: &[u8]) -> Vec<&[u8]> {
        let mut out = Vec::new();
        let mut start = 0;
        for i in 1..=plain.len() {
            if i == plain.len() || plain[i] >= 0x80 {
                out.push(&plain[start..i]);
                start = i;
            }
        }
        out
    }

    fn read_num35_signed(b: &[u8]) -> i64 {
        let mut v: u64 = 0;
        for &byte in b.iter().take(5) {
            v = (v << 7) | u64::from(byte & 0x7F);
        }
        // Sign-extend from bit 34
        if v & (1 << 34) != 0 {
            (v | !((1u64 << 35) - 1)) as i64
        } else {
            v as i64
        }
    }

    fn read_len28(b: &[u8]) -> i64 {
        b.iter()
            .take(4)
            .fold(0i64, |acc, &x| (acc << 7) | i64::from(x & 0x7F))
    }

    fn test_profile(w: f64, h: f64) -> MachineProfile {
        MachineProfile {
            bed_width_mm: w,
            bed_height_mm: h,
            origin: WorkspaceOrigin::BottomLeft,
            ..MachineProfile::default()
        }
    }

    fn plan_with_segments(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test-hash".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(100.0, 100.0)),
            total_distance_mm: 100.0,
            estimated_duration_secs: 5.0,
            segments,
            layer_order: vec!["layer-1".to_string()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    fn rect_vector(
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        power_percent: f64,
        speed_mm_min: f64,
        layer_id: &str,
        cut_entry_id: &str,
    ) -> PlanSegment {
        PlanSegment::Vector {
            polyline: vec![
                Point2D::new(x, y),
                Point2D::new(x + w, y),
                Point2D::new(x + w, y + h),
                Point2D::new(x, y + h),
            ],
            closed: true,
            power_percent,
            speed_mm_min,
            layer_id: layer_id.to_string(),
            cut_entry_id: cut_entry_id.to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        }
    }

    fn binary_raster_segment(layer_id: &str, cut_entry_id: &str) -> PlanSegment {
        PlanSegment::Raster {
            scanlines: vec![
                Scanline {
                    y_mm: 10.0,
                    runs: vec![ScanRun {
                        start_x_mm: 10.0,
                        end_x_mm: 30.0,
                        power_values: Vec::new(),
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                },
                Scanline {
                    y_mm: 10.1,
                    runs: vec![ScanRun {
                        start_x_mm: 10.0,
                        end_x_mm: 30.0,
                        power_values: Vec::new(),
                    }]
                    .into(),
                    direction: ScanDirection::RightToLeft,
                },
            ],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 15_000.0,
            layer_id: layer_id.to_string(),
            cut_entry_id: cut_entry_id.to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 2.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 40.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
            wait: Default::default(),
        }
    }

    #[test]
    fn topwisdom_out_header_checksum_opcodes_and_moves_verify() {
        let profile = test_profile(400.0, 300.0);
        let plan = plan_with_segments(vec![
            rect_vector(10.0, 15.0, 33.0, 12.0, 50.0, 3_720.0, "layer-1", "entry-1"),
            rect_vector(50.0, 20.0, 5.0, 5.0, 80.0, 1_200.0, "layer-2", "entry-2"),
        ]);
        let mut metadata = OfflineExportMetadata::default();
        metadata
            .air_assist_cut_entry_ids
            .insert("entry-1".to_string());

        let compiled = compile_offline_machine_file_with_metadata(
            &plan,
            &profile,
            OfflineMachineFileFormat::TopwisdomOut,
            &metadata,
        )
        .expect("TopWisdom compile should succeed");
        assert_eq!(compiled.layers, 2);
        let (parts, warnings) = extract_offline_parts(
            &plan,
            &profile,
            OfflineMachineFileFormat::TopwisdomOut,
            &metadata,
        )
        .unwrap();
        assert_eq!(
            warnings,
            [OfflineMachineFileFormat::TopwisdomOut.export_warning()]
        );
        let usb = encode_topwisdom(&parts, &profile, true).unwrap();
        assert_ne!(usb, compiled.bytes);
        let raw: Vec<u8> = usb.iter().map(|b| b ^ TOPWISDOM_KEY).collect();
        assert_eq!(&raw[8..17], b"beambench");
        let tail = raw.len() - 4;
        let sum = raw[20..tail]
            .iter()
            .fold(TOPWISDOM_CHECKSUM_SEED, |acc, b| acc ^ b);
        assert_eq!(&raw[tail..], &[0xe3, 2, sum >> 7, sum & 127]);
        assert!(encode_topwisdom(&parts, &test_profile(50., 30.), true).is_err());

        let plain: Vec<u8> = compiled.bytes.iter().map(|&b| b ^ TOPWISDOM_KEY).collect();
        // Verify 0xE2 0x00 length header
        assert_eq!(&plain[0..2], &[0xE2, 0x00]);
        let encoded_len = read_len28(&plain[2..6]);
        assert_eq!(encoded_len, plain.len() as i64 - 20);

        // Verify 0xE2 0x01 21-byte zero-padded job name "beambench"
        assert_eq!(&plain[6..8], &[0xE2, 0x01]);
        let mut expected_name = [0u8; 21];
        expected_name[..9].copy_from_slice(b"beambench");
        assert_eq!(&plain[8..29], &expected_name);

        // Verify 0xE3 0x02 XOR checksum seeded at 0x2A over payload after name
        let checksum_cmd = &plain[plain.len() - 4..];
        assert_eq!(&checksum_cmd[0..2], &[0xE3, 0x02]);
        let payload = &plain[29..plain.len() - 4];
        let expected_sum = payload
            .iter()
            .fold(TOPWISDOM_CHECKSUM_SEED, |acc, &b| acc ^ b);
        assert_eq!(checksum_cmd[2], expected_sum >> 7);
        assert_eq!(checksum_cmd[3], expected_sum & 0x7F);

        // Parse commands and verify layer speed, power, air, and move coordinates
        let cmds = split_commands(&plain);
        assert!(cmds.iter().all(|c| c[1..].iter().all(|&b| b < 0x80)));

        let speeds: Vec<i64> = cmds
            .iter()
            .filter(|c| c.starts_with(&[0xC5, 0x02]))
            .map(|c| read_num35_signed(&c[2..]))
            .collect();
        assert_eq!(speeds, vec![62_000, 20_000]);

        let airs: Vec<u8> = cmds
            .iter()
            .filter(|c| c.starts_with(&[0xC0, 0x04]))
            .map(|c| c[2])
            .collect();
        assert_eq!(airs, vec![1, 0]);

        let max_powers: Vec<[u8; 2]> = cmds
            .iter()
            .filter(|c| c.starts_with(&[0xC0, 0x02]))
            .map(|c| [c[2], c[3]])
            .collect();
        assert_eq!(max_powers, vec![encode_power14(0.5), encode_power14(0.8)]);

        // First move starts at job corner (0, 0); second layer starts at (50-10, 20-15) = (40mm, 5mm)
        let abs_moves: Vec<(i64, i64)> = cmds
            .iter()
            .filter(|c| c[0] == 0x80)
            .map(|c| (read_num35_signed(&c[1..6]), read_num35_signed(&c[6..11])))
            .collect();
        assert_eq!(abs_moves, vec![(0, 0), (40_000, 5_000)]);

        // Second rectangle is 5×5 mm (< 8.191 mm), so its cuts use relative 2-byte opcodes 0xA2/0xA3
        assert!(cmds.iter().any(|c| c[0] == 0xA2));
        assert!(cmds.iter().any(|c| c[0] == 0xA3));
    }

    #[test]
    fn trocen_ud5_header_bounds_preview_bitmaps_and_summary_verify() {
        let profile = test_profile(400.0, 300.0);
        let plan = plan_with_segments(vec![
            rect_vector(20.0, 30.0, 40.0, 20.0, 60.0, 2_400.0, "layer-1", "entry-1"),
            binary_raster_segment("layer-2", "entry-2"),
        ]);
        let mut metadata = OfflineExportMetadata::default();
        metadata
            .layer_colors_rgb
            .insert("layer-1".to_string(), [0xFF, 0x00, 0x00]);
        metadata
            .layer_colors_rgb
            .insert("layer-2".to_string(), [0x00, 0x00, 0xFF]);
        metadata
            .air_assist_cut_entry_ids
            .insert("entry-2".to_string());

        let compiled = compile_offline_machine_file_with_metadata(
            &plan,
            &profile,
            OfflineMachineFileFormat::TrocenUd5,
            &metadata,
        )
        .expect("Trocen compile should succeed");
        assert_eq!(compiled.layers, 2);

        let plain: Vec<u8> = compiled.bytes.iter().map(|&b| b ^ TROCEN_KEY).collect();
        let cmds = split_commands(&plain);

        // Header starts with 0xD8 0x00, 0xD4 0x01 and ends with 0xD0
        assert_eq!(cmds[0], &[0xD8, 0x00]);
        assert_eq!(cmds[1], &[0xD4, 0x01]);
        assert_eq!(cmds.last().copied(), Some(&[0xD0][..]));

        // Verify checksum at 0xD8 0x10 equals sum of plain bytes from index 1 up to 0xD8 0x10
        let checksum_pos = plain
            .windows(2)
            .position(|w| w == [0xD8, 0x10])
            .expect("0xD8 0x10 checksum command");
        let expected_sum: i64 = plain[1..checksum_pos].iter().map(|&b| i64::from(b)).sum();
        assert_eq!(read_num35_signed(&plain[checksum_pos + 2..]), expected_sum);

        // Verify shape bounding boxes (0xCC 0x14 / 0xCC 0x15)
        assert!(cmds.iter().any(|c| c.starts_with(&[0xCC, 0x14])));
        assert!(cmds.iter().any(|c| c.starts_with(&[0xCC, 0x15])));

        // Verify 208x208 (0xD2) and 136x136 (0xD3) panel preview bitmaps have non-empty pixels for both layers
        let preview_208 = cmds
            .iter()
            .find(|c| c[0] == 0xD2)
            .expect("208x208 preview bitmap");
        assert_eq!(preview_208.len(), 1 + 208 * 208);
        assert!(preview_208[1..].contains(&0u8));
        assert!(preview_208[1..].contains(&1u8));
        assert!(preview_208[1..].contains(&TROCEN_EMPTY_PIXEL));

        let preview_136 = cmds
            .iter()
            .find(|c| c[0] == 0xD3)
            .expect("136x136 preview bitmap");
        assert_eq!(preview_136.len(), 1 + 136 * 136);
        assert!(preview_136[1..].contains(&0u8));
        assert!(preview_136[1..].contains(&1u8));

        // Verify trailing 0xDD display summary for both layers
        let dd_layers: Vec<u8> = cmds
            .iter()
            .filter(|c| c.starts_with(&[0xDD, 0x00]))
            .map(|c| c[3])
            .collect();
        assert_eq!(dd_layers, vec![0, 1]);

        // Layer 0 is cut (mode 0), Layer 1 is bidirectional X scan (mode 1)
        let modes: Vec<u8> = cmds
            .iter()
            .filter(|c| c.starts_with(&[0xCB, 0x01]) && c[2] < 0x10)
            .map(|c| c[2])
            .collect();
        assert_eq!(modes, vec![0, 1]);
    }

    #[test]
    fn hpgl_plt_scaling_multi_layer_pens_and_trailer_verify() {
        let profile = test_profile(400.0, 300.0);
        let plan = plan_with_segments(vec![
            PlanSegment::Vector {
                polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(10.0, 5.0)],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1_200.0,
                layer_id: "layer-a".to_string(),
                cut_entry_id: "entry-a".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
                wait: Default::default(),
            },
            PlanSegment::Vector {
                polyline: vec![Point2D::new(20.0, 0.0), Point2D::new(30.0, 10.0)],
                closed: false,
                power_percent: 80.0,
                speed_mm_min: 2_400.0,
                layer_id: "layer-b".to_string(),
                cut_entry_id: "entry-b".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
                wait: Default::default(),
            },
        ]);

        let bytes =
            compile_offline_machine_file(&plan, &profile, OfflineMachineFileFormat::HpglPlt)
                .expect("HPGL compile should succeed");
        let text = String::from_utf8(bytes).expect("HPGL must be valid UTF-8");

        assert!(text.starts_with("IN;"));
        assert!(text.contains("SP1;"));
        assert!(text.contains("SP2;"));
        // Exact 40 units/mm scaling: 10 mm -> 400, 5 mm -> 200, 20 mm -> 800, 30 mm -> 1200
        assert!(text.contains("PU0,0;PD400,200;"));
        assert!(text.contains("PU800,0;PD1200,400;"));
        assert!(text.ends_with("PU0,0;SP0;\n"));
    }

    #[test]
    fn topwisdom_and_trocen_refuse_bounds_z_rotary_grayscale_empty_and_too_many_parts() {
        let profile = test_profile(200.0, 200.0);

        for format in [
            OfflineMachineFileFormat::TopwisdomOut,
            OfflineMachineFileFormat::TrocenUd5,
        ] {
            // Empty job refused
            let empty_err =
                compile_offline_machine_file(&plan_with_segments(vec![]), &profile, format)
                    .unwrap_err();
            assert!(empty_err.message.contains("Nothing to export"));

            // Bounds overflow refused (> 200.01 mm)
            let over_plan = plan_with_segments(vec![rect_vector(
                0.0, 0.0, 201.0, 10.0, 50.0, 1_200.0, "l1", "e1",
            )]);
            let bounds_err =
                compile_offline_machine_file(&over_plan, &profile, format).unwrap_err();
            assert!(bounds_err.message.contains("exceeds the machine bed"));

            // Rotary-enabled profile refused
            let mut rotary_profile = profile.clone();
            rotary_profile.rotary_enabled = true;
            let ok_plan = plan_with_segments(vec![rect_vector(
                10.0, 10.0, 20.0, 20.0, 50.0, 1_200.0, "l1", "e1",
            )]);
            let rotary_err =
                compile_offline_machine_file(&ok_plan, &rotary_profile, format).unwrap_err();
            assert!(rotary_err.message.contains("rotary"));

            // Z-offset metadata refused
            let mut z_meta = OfflineExportMetadata::default();
            z_meta.z_offset_cut_entry_ids.insert("e1".to_string(), 1.5);
            let z_err =
                compile_offline_machine_file_with_metadata(&ok_plan, &profile, format, &z_meta)
                    .unwrap_err();
            assert!(z_err.message.contains("Z offset"));

            // Depth-pass (Z-stepping) raster refused
            let mut depth_raster = binary_raster_segment("l1", "e1");
            if let PlanSegment::Raster { depth_pass, .. } = &mut depth_raster {
                *depth_pass = Some(DepthPassTag {
                    stack: 0,
                    pass: 1,
                    total: 5,
                    cleanup: false,
                    round: None,
                });
            }
            let depth_err = compile_offline_machine_file(
                &plan_with_segments(vec![depth_raster]),
                &profile,
                format,
            )
            .unwrap_err();
            assert!(depth_err.message.contains("Z-stepping"));

            // Grayscale raster refused
            let mut gray_raster = binary_raster_segment("l1", "e1");
            if let PlanSegment::Raster { power_mode, .. } = &mut gray_raster {
                *power_mode = PowerMode::Grayscale;
            }
            let gray_err = compile_offline_machine_file(
                &plan_with_segments(vec![gray_raster]),
                &profile,
                format,
            )
            .unwrap_err();
            assert!(gray_err.message.contains("grayscale"));

            // Variable-power pixel values in a raster run refused even if power_mode == Binary
            let mut var_power_raster = binary_raster_segment("l1", "e1");
            if let PlanSegment::Raster { scanlines, .. } = &mut var_power_raster {
                scanlines[0].runs = vec![ScanRun {
                    start_x_mm: 10.0,
                    end_x_mm: 20.0,
                    power_values: vec![50, 120, 200],
                }]
                .into();
            }
            let var_err = compile_offline_machine_file(
                &plan_with_segments(vec![var_power_raster]),
                &profile,
                format,
            )
            .unwrap_err();
            assert!(var_err.message.contains("grayscale"));

            // More than MAX_PARTS (120) parts refused
            let many_segments: Vec<PlanSegment> = (0..=MAX_PARTS)
                .map(|i| {
                    rect_vector(
                        10.0,
                        10.0,
                        10.0,
                        10.0,
                        50.0,
                        1_000.0 + i as f64 * 10.0,
                        &format!("layer-{i}"),
                        &format!("entry-{i}"),
                    )
                })
                .collect();
            let many_err =
                compile_offline_machine_file(&plan_with_segments(many_segments), &profile, format)
                    .unwrap_err();
            assert!(many_err.message.contains("120"));
        }
    }

    #[test]
    fn hpgl_refuses_empty_rotary_and_non_finite() {
        let profile = test_profile(200.0, 200.0);

        let empty_err = compile_offline_machine_file(
            &plan_with_segments(vec![]),
            &profile,
            OfflineMachineFileFormat::HpglPlt,
        )
        .unwrap_err();
        assert!(empty_err.message.contains("Nothing to export"));

        let mut rotary_profile = profile.clone();
        rotary_profile.rotary_enabled = true;
        let ok_plan = plan_with_segments(vec![rect_vector(
            10.0, 10.0, 20.0, 20.0, 50.0, 1_200.0, "l1", "e1",
        )]);
        let rotary_err = compile_offline_machine_file(
            &ok_plan,
            &rotary_profile,
            OfflineMachineFileFormat::HpglPlt,
        )
        .unwrap_err();
        assert!(rotary_err.message.contains("rotary"));

        let nan_plan = plan_with_segments(vec![PlanSegment::Vector {
            polyline: vec![Point2D::new(f64::NAN, 0.0), Point2D::new(10.0, 0.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1_200.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        }]);
        let nan_err =
            compile_offline_machine_file(&nan_plan, &profile, OfflineMachineFileFormat::HpglPlt)
                .unwrap_err();
        assert!(nan_err.message.contains("non-finite"));
    }

    #[test]
    fn service_export_offline_machine_file_writes_all_three_formats_from_real_project() {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let settings = beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        let mut project = Project::new("Offline Export Test");
        let layer = Layer::new("Cut Layer", OperationType::Line);
        let layer_id = layer.id;
        project.layers.push(layer);
        project.add_object(ProjectObject::new(
            "Box",
            layer_id,
            Bounds::new(Point2D::new(20.0, 20.0), Point2D::new(60.0, 50.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 40.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));
        *ctx.project.lock().unwrap() = Some(project);

        let dir = tempfile::tempdir().unwrap();
        for (format, file_name) in [
            (OfflineMachineFileFormat::TopwisdomOut, "job.out"),
            (OfflineMachineFileFormat::TrocenUd5, "job.ud5"),
            (OfflineMachineFileFormat::HpglPlt, "job.plt"),
        ] {
            let path = dir.path().join(file_name);
            let result =
                export_offline_machine_file(&ctx, &path, format, &SessionJobOptions::default())
                    .expect("service offline export should succeed");

            assert_eq!(result.experimental, format.is_experimental());
            assert_eq!(result.format, format);
            assert_eq!(result.layers, 1);
            assert!(result.bytes > 0);
            assert!(!result.warnings.is_empty());
            let disk_bytes = std::fs::read(&path).expect("exported file should exist on disk");
            assert_eq!(disk_bytes.len(), result.bytes);

            match format {
                OfflineMachineFileFormat::TopwisdomOut => {
                    let plain: Vec<u8> = disk_bytes.iter().map(|&b| b ^ TOPWISDOM_KEY).collect();
                    assert_eq!(&plain[0..2], &[0xE2, 0x00]);
                    assert_eq!(&plain[8..17], b"beambench");
                }
                OfflineMachineFileFormat::TrocenUd5 => {
                    let plain: Vec<u8> = disk_bytes.iter().map(|&b| b ^ TROCEN_KEY).collect();
                    assert_eq!(&plain[0..2], &[0xD8, 0x00]);
                    assert_eq!(plain.last().copied(), Some(0xD0));
                }
                OfflineMachineFileFormat::HpglPlt => {
                    let text = String::from_utf8(disk_bytes).expect("HPGL UTF-8");
                    assert!(text.starts_with("IN;"));
                    assert!(text.contains("SP1;"));
                    assert!(text.ends_with("PU0,0;SP0;\n"));
                }
            }
        }
    }

    #[test]
    fn offline_dsp_exporters_forward_min_power_up_to_the_power_of_the_shape() {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let plan = plan_with_segments(vec![PlanSegment::Vector {
            polyline: vec![
                Point2D::new(10.0, 10.0),
                Point2D::new(40.0, 10.0),
                Point2D::new(40.0, 30.0),
                Point2D::new(10.0, 30.0),
            ],
            closed: true,
            power_percent: 80.0,
            speed_mm_min: 1200.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        }]);

        let mut meta = OfflineExportMetadata::default();
        meta.min_power_cut_entry_ids.insert("e1".to_string(), 20.0);

        let expected_min = encode_power14(0.20);
        let expected_max = encode_power14(0.80);

        let tw = compile_offline_machine_file_with_metadata(
            &plan,
            &profile,
            OfflineMachineFileFormat::TopwisdomOut,
            &meta,
        )
        .unwrap();
        let tw_plain: Vec<u8> = tw.bytes.iter().map(|&b| b ^ TOPWISDOM_KEY).collect();
        let mut tw_seq = vec![0xC0, 1];
        tw_seq.extend_from_slice(&expected_min);
        tw_seq.extend_from_slice(&[0xC0, 2]);
        tw_seq.extend_from_slice(&expected_max);
        assert!(
            tw_plain
                .windows(tw_seq.len())
                .any(|w| w == tw_seq.as_slice())
        );

        let tr = compile_offline_machine_file_with_metadata(
            &plan,
            &profile,
            OfflineMachineFileFormat::TrocenUd5,
            &meta,
        )
        .unwrap();
        let tr_plain: Vec<u8> = tr.bytes.iter().map(|&b| b ^ TROCEN_KEY).collect();
        let mut tr_seq = vec![0xC9, 1];
        tr_seq.extend_from_slice(&expected_min);
        tr_seq.extend_from_slice(&[0xC9, 2]);
        tr_seq.extend_from_slice(&expected_max);
        assert!(
            tr_plain
                .windows(tr_seq.len())
                .any(|w| w == tr_seq.as_slice())
        );

        // A shape turned down below its layer's minimum burns at its own power.
        meta.min_power_cut_entry_ids.insert("e1".to_string(), 90.0);
        for (format, key, command) in [
            (OfflineMachineFileFormat::TopwisdomOut, TOPWISDOM_KEY, 0xC0),
            (OfflineMachineFileFormat::TrocenUd5, TROCEN_KEY, 0xC9),
        ] {
            let file = compile_offline_machine_file_with_metadata(&plan, &profile, format, &meta)
                .unwrap()
                .bytes;
            let plain: Vec<u8> = file.iter().map(|&b| b ^ key).collect();
            let expected = [
                &[command, 1][..],
                &expected_max,
                &[command, 2],
                &expected_max,
            ]
            .concat();
            assert!(plain.windows(expected.len()).any(|w| w == expected));
        }

        for minimum in [-1.0, 101.0, f64::NAN] {
            meta.min_power_cut_entry_ids
                .insert("e1".to_string(), minimum);
            let err = compile_offline_machine_file_with_metadata(
                &plan,
                &profile,
                OfflineMachineFileFormat::TrocenUd5,
                &meta,
            )
            .unwrap_err();
            assert!(err.message.contains("minimum power"), "{}", err.message);
        }
    }

    #[test]
    fn refused_partial_plans_and_unsupported_pass_metadata() {
        let profile = test_profile(300., 300.);
        let mut project = Project::new("Job");
        let mut layer = Layer::new("two passes", OperationType::Line);
        let entry = layer.primary_entry_mut();
        entry.vector_settings.as_mut().unwrap().passes = 2;
        entry.z_step_per_pass_mm = 1.;
        let mut plan = plan_with_segments(vec![rect_vector(
            1.,
            2.,
            10.,
            12.,
            50.,
            600.,
            "l",
            &entry.id.to_string(),
        )]);
        project.layers.push(layer);
        let meta = OfflineExportMetadata::from_project(&project);
        for format in [
            OfflineMachineFileFormat::TopwisdomOut,
            OfflineMachineFileFormat::TrocenUd5,
            OfflineMachineFileFormat::HpglPlt,
        ] {
            assert!(extract_offline_parts(&plan, &profile, format, &meta).is_err());
            for (start, end) in [(10, 0), (0, 10)] {
                let wait = plan.segments[0].wait_mut().unwrap();
                wait.start_pause_ms = start;
                wait.end_pause_ms = end;
                assert!(
                    extract_offline_parts(&plan, &profile, format, &Default::default()).is_err()
                );
            }
            *plan.segments[0].wait_mut().unwrap() = Default::default();
        }
        plan.failed_entries
            .push(beambench_planner::PlanEntryFailure {
                layer_id: "other".into(),
                cut_entry_id: None,
                operation: OperationType::Image,
                reason: beambench_planner::PlanEntryFailureReason::ImageMaskSkipped {
                    object_id: "image".into(),
                    message: "failed".into(),
                },
            });
        assert!(
            crate::ops::machine::compile_ruida_execution_plan(&plan, &project, &profile)
                .err()
                .unwrap()
                .contains("failed planning")
        );
    }

    #[test]
    fn offline_exporters_reject_dot_mode_fail_closed() {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            ..MachineProfile::default()
        };
        let plan = plan_with_segments(vec![PlanSegment::Dot {
            points: vec![Point2D::new(10.0, 10.0), Point2D::new(12.0, 10.0)],
            dot_time_ms: 2.0,
            power_percent: 50.0,
            speed_mm_min: 1_200.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        }]);
        for format in [
            OfflineMachineFileFormat::TopwisdomOut,
            OfflineMachineFileFormat::TrocenUd5,
            OfflineMachineFileFormat::HpglPlt,
        ] {
            let err = compile_offline_machine_file(&plan, &profile, format).unwrap_err();
            assert!(
                err.message.contains("Dot Mode"),
                "{format:?}: {}",
                err.message
            );
        }
    }
}
