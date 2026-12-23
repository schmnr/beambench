//! Custom G-Code Dialect (Safe Template Mode) emitter and live sample preview.
//!
//! Translates an [`ExecutionPlan`] into G-code using validated user templates
//! while enforcing fail-closed laser safety:
//! - Every template is validated before any line is emitted.
//! - `laser_off` is ALWAYS emitted at startup, before rapids, at layer
//!   boundaries, and during job shutdown.
//! - Supports Vector (continuous & perforation), Travel, Dot, Raster
//!   (line-by-line / S-value modulated), Frame, Air Assist, Z moves, and
//!   Cut-Through dwells.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use beambench_common::geometry::{Bounds, Point2D};
use beambench_core::{CustomGcodeDialect, FocusTestZMode};
use beambench_planner::{
    ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, Scanline, z_offset_command,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::GrblError;
use crate::gcode::{
    GcodeConfig, GcodeIndex, RestartKind, RestartPoint, fmt_feed, interpolate_scanning_offset,
};

/// Result of generating a live sample preview for a [`CustomGcodeDialect`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomGcodePreview {
    pub valid: bool,
    pub lines: Vec<String>,
    pub errors: Vec<String>,
}

/// Values available for substituting allowlisted template placeholders.
#[derive(Debug, Clone, Copy, Default)]
pub struct TemplateValues {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
    pub f: Option<f64>,
    pub s: Option<u32>,
    pub p_sec: Option<f64>,
    pub p_ms: Option<f64>,
    pub s_max: u32,
}

fn fmt_coord(value: f64) -> String {
    format!("{value:.3}")
}

fn fmt_p_sec(secs: f64) -> String {
    let ms = secs * 1000.0;
    if (ms - ms.round()).abs() < 1e-6 {
        format!("{secs:.3}")
    } else {
        format!("{secs:.4}")
    }
}

fn fmt_p_ms(ms: f64) -> String {
    if (ms - ms.round()).abs() < 1e-6 {
        format!("{:.0}", ms.round())
    } else {
        let text = format!("{ms:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Render a validated template string using `values` into zero or more trimmed
/// non-empty G-code lines.
pub fn render_template_lines(template: &str, values: &TemplateValues) -> Vec<String> {
    if template.trim().is_empty() {
        return Vec::new();
    }
    let mut rendered = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        rendered.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            rendered.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let key = &after_open[..close];
        match key {
            "x" => rendered.push_str(&fmt_coord(values.x.unwrap_or(0.0))),
            "y" => rendered.push_str(&fmt_coord(values.y.unwrap_or(0.0))),
            "z" => rendered.push_str(&fmt_coord(values.z.unwrap_or(0.0))),
            "f" => rendered.push_str(&fmt_feed(values.f.unwrap_or(0.0))),
            "s" => rendered.push_str(&values.s.unwrap_or(0).to_string()),
            "p_sec" => rendered.push_str(&fmt_p_sec(values.p_sec.unwrap_or(0.0))),
            "p_ms" => rendered.push_str(&fmt_p_ms(values.p_ms.unwrap_or(0.0))),
            "s_max" => rendered.push_str(&values.s_max.to_string()),
            _ => {
                rendered.push('{');
                rendered.push_str(key);
                rendered.push('}');
            }
        }
        rest = &after_open[close + 1..];
    }
    rendered.push_str(rest);

    rendered
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

struct DialectSink<'a> {
    write: &'a mut dyn FnMut(String) -> Result<(), GrblError>,
    count: usize,
    segment: usize,
    last_line_segment: usize,
    air_assist: bool,
    restart_points: Vec<RestartPoint>,
    error: Option<GrblError>,
    laser_active: bool,
    last_emitted: Option<String>,
}

impl DialectSink<'_> {
    fn push(&mut self, line: String) {
        self.count += 1;
        self.last_line_segment = self.segment;
        self.last_emitted = Some(line.clone());
        if self.error.is_none() {
            self.error = (self.write)(line).err();
        }
    }

    fn push_block(&mut self, lines: Vec<String>) {
        for line in lines {
            self.push(line);
        }
    }

    fn emit_laser_off(
        &mut self,
        dialect: &CustomGcodeDialect,
        s_max: u32,
        current_z: f64,
        force: bool,
    ) {
        let off_lines = render_template_lines(
            &dialect.laser_off,
            &TemplateValues {
                z: Some(current_z),
                s: Some(0),
                s_max,
                ..TemplateValues::default()
            },
        );
        if off_lines.is_empty() {
            self.laser_active = false;
            return;
        }
        let already_last = !self.laser_active
            && off_lines.len() == 1
            && self.last_emitted.as_deref() == Some(off_lines[0].as_str());
        if force || self.laser_active || !already_last {
            self.push_block(off_lines);
        }
        self.laser_active = false;
    }

    fn emit_laser_on(&mut self, dialect: &CustomGcodeDialect, values: &TemplateValues) {
        let on_lines = render_template_lines(&dialect.laser_on, values);
        if !on_lines.is_empty() {
            self.push_block(on_lines);
        }
        self.laser_active = true;
    }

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

fn percent_to_s_value(percent: f64, s_value_max: u32) -> u32 {
    let max = s_value_max as f64;
    (percent.clamp(0.0, 100.0) / 100.0 * max).round() as u32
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

fn segment_cut_entry_id(segment: &PlanSegment) -> Option<&str> {
    match segment {
        PlanSegment::Vector { cut_entry_id, .. }
        | PlanSegment::Dot { cut_entry_id, .. }
        | PlanSegment::Raster { cut_entry_id, .. } => Some(cut_entry_id.as_str()),
        _ => None,
    }
}

fn segment_layer_id(segment: &PlanSegment) -> Option<&str> {
    match segment {
        PlanSegment::Vector { layer_id, .. }
        | PlanSegment::Dot { layer_id, .. }
        | PlanSegment::Raster { layer_id, .. } => Some(layer_id.as_str()),
        _ => None,
    }
}

fn z_values_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.000_5
}

fn push_z_lines(sink: &mut DialectSink<'_>, block: &str) {
    for line in block.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("G1 ") {
            sink.push(format!("{trimmed} S0"));
        } else if !trimmed.is_empty() {
            sink.push(trimmed.to_string());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_z_if_needed<'a>(
    sink: &mut DialectSink<'_>,
    segment: &'a PlanSegment,
    config: &GcodeConfig,
    dialect: &CustomGcodeDialect,
    z_offsets: &HashMap<&str, f64>,
    z_steps: &HashMap<&str, f64>,
    current_absolute_z: &mut Option<f64>,
    current_relative_z_offset: &mut f64,
    last_z_cut_entry_id: &mut Option<&'a str>,
    current_z: &mut f64,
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

    if !config.optimize_z_moves
        && last_z_cut_entry_id.is_some_and(|prev| prev != cut_entry_id)
        && !z_values_equal(target_offset, 0.0)
    {
        match config.z_mode {
            FocusTestZMode::AbsoluteWorkCoord => {
                if current_absolute_z
                    .is_some_and(|current| !z_values_equal(current, config.z_base_mm))
                {
                    sink.emit_laser_off(dialect, config.s_value_max, *current_z, false);
                    push_z_lines(
                        sink,
                        &z_offset_command(
                            config.z_base_mm,
                            FocusTestZMode::AbsoluteWorkCoord,
                            config.z_move_feed_mm_min,
                        ),
                    );
                    *current_absolute_z = Some(config.z_base_mm);
                    *current_z = config.z_base_mm;
                }
            }
            FocusTestZMode::RelativeTemporary => {
                if !z_values_equal(*current_relative_z_offset, 0.0) {
                    sink.emit_laser_off(dialect, config.s_value_max, *current_z, false);
                    push_z_lines(
                        sink,
                        &z_offset_command(
                            -*current_relative_z_offset,
                            FocusTestZMode::RelativeTemporary,
                            config.z_move_feed_mm_min,
                        ),
                    );
                    *current_relative_z_offset = 0.0;
                    *current_z = config.z_base_mm;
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
                sink.emit_laser_off(dialect, config.s_value_max, *current_z, false);
                push_z_lines(
                    sink,
                    &z_offset_command(
                        target_z,
                        FocusTestZMode::AbsoluteWorkCoord,
                        config.z_move_feed_mm_min,
                    ),
                );
                *current_absolute_z = Some(target_z);
                *current_z = target_z;
            }
        }
        FocusTestZMode::RelativeTemporary => {
            let delta = target_offset - *current_relative_z_offset;
            if !z_values_equal(delta, 0.0) {
                sink.emit_laser_off(dialect, config.s_value_max, *current_z, false);
                push_z_lines(
                    sink,
                    &z_offset_command(
                        delta,
                        FocusTestZMode::RelativeTemporary,
                        config.z_move_feed_mm_min,
                    ),
                );
                *current_relative_z_offset = target_offset;
                *current_z = config.z_base_mm + target_offset;
            }
        }
    }
    *last_z_cut_entry_id = Some(cut_entry_id);
}

fn emit_final_z_return(
    sink: &mut DialectSink<'_>,
    config: &GcodeConfig,
    dialect: &CustomGcodeDialect,
    current_absolute_z: Option<f64>,
    current_relative_z_offset: f64,
    current_z: &mut f64,
) {
    if !config.z_moves_enabled {
        return;
    }
    match config.z_mode {
        FocusTestZMode::AbsoluteWorkCoord => {
            if current_absolute_z.is_some_and(|current| !z_values_equal(current, config.z_base_mm))
            {
                sink.emit_laser_off(dialect, config.s_value_max, *current_z, false);
                push_z_lines(
                    sink,
                    &z_offset_command(
                        config.z_base_mm,
                        FocusTestZMode::AbsoluteWorkCoord,
                        config.z_move_feed_mm_min,
                    ),
                );
                *current_z = config.z_base_mm;
            }
        }
        FocusTestZMode::RelativeTemporary => {
            if !z_values_equal(current_relative_z_offset, 0.0) {
                sink.emit_laser_off(dialect, config.s_value_max, *current_z, false);
                push_z_lines(
                    sink,
                    &z_offset_command(
                        -current_relative_z_offset,
                        FocusTestZMode::RelativeTemporary,
                        config.z_move_feed_mm_min,
                    ),
                );
                *current_z = config.z_base_mm;
            }
        }
    }
}

fn emit_dwell(
    sink: &mut DialectSink<'_>,
    dialect: &CustomGcodeDialect,
    ms: f64,
    s_value: u32,
    s_max: u32,
    current_z: f64,
) -> Result<(), GrblError> {
    if dialect.dwell.trim().is_empty() {
        return Err(GrblError::GcodeError(
            "Custom G-Code Dialect requires a non-empty dwell template for Dot Mode or Cut Through pauses."
                .to_string(),
        ));
    }
    let lines = render_template_lines(
        &dialect.dwell,
        &TemplateValues {
            z: Some(current_z),
            s: Some(s_value),
            p_sec: Some(ms / 1000.0),
            p_ms: Some(ms),
            s_max,
            ..TemplateValues::default()
        },
    );
    sink.push_block(lines);
    Ok(())
}

fn rotate_to_world(x: f64, y: f64, origin: &Point2D, cos_a: f64, sin_a: f64) -> Point2D {
    Point2D::new(
        origin.x + x * cos_a - y * sin_a,
        origin.y + x * sin_a + y * cos_a,
    )
}

#[derive(Debug, Clone, Copy)]
enum RasterGeometry {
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

impl RasterGeometry {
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
            } => rotate_to_world(run_pos, cross_pos, &origin, cos_a, sin_a),
        }
    }
}

fn power_to_s_value(pixel_power: u8, min_s: u32, max_s: u32) -> u32 {
    if min_s >= max_s {
        return max_s;
    }
    let t = pixel_power as f64 / 255.0;
    (min_s as f64 + t * (max_s - min_s) as f64).round() as u32
}

fn ramp_fraction_to_s(fraction: f64, min_s: u32, max_s: u32) -> u32 {
    if min_s >= max_s {
        return max_s;
    }
    let t = fraction.clamp(0.0, 1.0);
    (min_s as f64 + t * (max_s - min_s) as f64).round() as u32
}

#[allow(clippy::too_many_arguments)]
fn emit_raster_step(
    sink: &mut DialectSink<'_>,
    dialect: &CustomGcodeDialect,
    inline_s: bool,
    point: Point2D,
    speed_mm_min: f64,
    s_value: u32,
    s_max: u32,
    current_z: f64,
    active_modal_s: &mut Option<u32>,
) {
    let values = TemplateValues {
        x: Some(point.x),
        y: Some(point.y),
        z: Some(current_z),
        f: Some(speed_mm_min),
        s: Some(s_value),
        s_max,
        ..TemplateValues::default()
    };
    if !inline_s {
        if s_value == 0 {
            if sink.laser_active || *active_modal_s != Some(0) {
                sink.emit_laser_off(dialect, s_max, current_z, false);
                *active_modal_s = Some(0);
            }
        } else if !sink.laser_active || *active_modal_s != Some(s_value) {
            sink.emit_laser_on(dialect, &values);
            *active_modal_s = Some(s_value);
        }
    }
    let move_lines = render_template_lines(&dialect.linear_move, &values);
    sink.push_block(move_lines);
    if inline_s && s_value > 0 {
        sink.laser_active = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_raster_scanline(
    sink: &mut DialectSink<'_>,
    scanline: &Scanline,
    geometry: RasterGeometry,
    power_mode: PowerMode,
    speed_mm_min: f64,
    min_s: u32,
    max_s: u32,
    overscan_mm: f64,
    ramp_length_mm: f64,
    scan_offset: f64,
    s_max: u32,
    current_z: f64,
    dialect: &CustomGcodeDialect,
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

    let inline_s = dialect.linear_move.contains("{s}");
    let start_pos = if overscan_mm > 0.0 {
        overscan_start
    } else {
        row_start
    };
    let start_point = geometry.point(start_pos);

    // Always turn laser off before rapid positioning to the scanline start.
    sink.emit_laser_off(dialect, s_max, current_z, false);
    let rapid_lines = render_template_lines(
        &dialect.rapid_move,
        &TemplateValues {
            x: Some(start_point.x),
            y: Some(start_point.y),
            z: Some(current_z),
            f: Some(speed_mm_min),
            s: Some(0),
            s_max,
            ..TemplateValues::default()
        },
    );
    sink.push_block(rapid_lines);
    sink.mark_restart(RestartKind::RasterRow);

    let mut active_modal_s: Option<u32> = None;
    if inline_s {
        sink.emit_laser_on(
            dialect,
            &TemplateValues {
                x: Some(start_point.x),
                y: Some(start_point.y),
                z: Some(current_z),
                f: Some(speed_mm_min),
                s: Some(0),
                s_max,
                ..TemplateValues::default()
            },
        );
    }

    if overscan_mm > 0.0 {
        emit_raster_step(
            sink,
            dialect,
            inline_s,
            geometry.point(row_start),
            speed_mm_min,
            0,
            s_max,
            current_z,
            &mut active_modal_s,
        );
    }

    let mut current_pos = row_start;
    for run in runs {
        let (run_start, run_end) = directed_bounds(&run);
        if (run_start - current_pos).abs() > 1e-9 {
            emit_raster_step(
                sink,
                dialect,
                inline_s,
                geometry.point(run_start),
                speed_mm_min,
                0,
                s_max,
                current_z,
                &mut active_modal_s,
            );
        }

        match power_mode {
            PowerMode::Binary => {
                for segment in beambench_planner::ramp::expand_threshold_run(
                    run_start,
                    run_end,
                    ramp_length_mm,
                ) {
                    let s_value = ramp_fraction_to_s(segment.power_fraction, min_s, max_s);
                    emit_raster_step(
                        sink,
                        dialect,
                        inline_s,
                        geometry.point(segment.end_x_mm),
                        speed_mm_min,
                        s_value,
                        s_max,
                        current_z,
                        &mut active_modal_s,
                    );
                }
            }
            PowerMode::Grayscale if run.power_values.is_empty() => {
                emit_raster_step(
                    sink,
                    dialect,
                    inline_s,
                    geometry.point(run_end),
                    speed_mm_min,
                    max_s,
                    s_max,
                    current_z,
                    &mut active_modal_s,
                );
            }
            PowerMode::Grayscale => {
                let mut powers = run.power_values.clone();
                if !is_ltr {
                    powers.reverse();
                }
                let pixel_width = (run_end - run_start) / powers.len() as f64;
                let mut group_power = powers[0];
                for index in 1..=powers.len() {
                    if index == powers.len() || powers[index] != group_power {
                        let end_pos = run_start + index as f64 * pixel_width;
                        let s_value = power_to_s_value(group_power, min_s, max_s);
                        emit_raster_step(
                            sink,
                            dialect,
                            inline_s,
                            geometry.point(end_pos),
                            speed_mm_min,
                            s_value,
                            s_max,
                            current_z,
                            &mut active_modal_s,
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
        emit_raster_step(
            sink,
            dialect,
            inline_s,
            geometry.point(overscan_end),
            speed_mm_min,
            0,
            s_max,
            current_z,
            &mut active_modal_s,
        );
    }

    // Guarantee laser is off at the end of every scanline before the next rapid.
    sink.emit_laser_off(dialect, s_max, current_z, false);
}

#[allow(clippy::too_many_arguments)]
fn emit_segment(
    sink: &mut DialectSink<'_>,
    segment: &PlanSegment,
    config: &GcodeConfig,
    dialect: &CustomGcodeDialect,
    s_value_max: u32,
    current_z: f64,
) -> Result<(), GrblError> {
    match segment {
        PlanSegment::GalvoPath { .. } => {
            return Err(GrblError::GcodeError(
                "Cannot send a galvo path as G-code.".into(),
            ));
        }
        PlanSegment::Travel { end, .. } => {
            sink.emit_laser_off(dialect, s_value_max, current_z, false);
            let lines = render_template_lines(
                &dialect.rapid_move,
                &TemplateValues {
                    x: Some(end.x),
                    y: Some(end.y),
                    z: Some(current_z),
                    s: Some(0),
                    s_max: s_value_max,
                    ..TemplateValues::default()
                },
            );
            sink.push_block(lines);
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
            let start = emission_polyline[0];

            // Always guarantee laser off before rapid to start.
            sink.emit_laser_off(dialect, s_value_max, current_z, false);
            let rapid = render_template_lines(
                &dialect.rapid_move,
                &TemplateValues {
                    x: Some(start.x),
                    y: Some(start.y),
                    z: Some(current_z),
                    f: Some(*speed_mm_min),
                    s: Some(0),
                    s_max: s_value_max,
                    ..TemplateValues::default()
                },
            );
            sink.push_block(rapid);
            sink.mark_restart(RestartKind::VectorPath);

            let s_value = percent_to_s_value(*power_percent, s_value_max);
            let start_pause_ms = if s_value > 0 { wait.start_pause_ms } else { 0 };
            let end_pause_ms = if s_value > 0 { wait.end_pause_ms } else { 0 };

            if *perforation_enabled && *perforation_on_ms > 0.0 && *perforation_off_ms > 0.0 {
                let on_dist = speed_mm_min / 60_000.0 * perforation_on_ms;
                let off_dist = speed_mm_min / 60_000.0 * perforation_off_ms;

                if start_pause_ms > 0 {
                    sink.emit_laser_on(
                        dialect,
                        &TemplateValues {
                            x: Some(start.x),
                            y: Some(start.y),
                            z: Some(current_z),
                            f: Some(*speed_mm_min),
                            s: Some(s_value),
                            s_max: s_value_max,
                            ..TemplateValues::default()
                        },
                    );
                    emit_dwell(
                        sink,
                        dialect,
                        f64::from(start_pause_ms),
                        s_value,
                        s_value_max,
                        current_z,
                    )?;
                }

                let mut remaining_on = on_dist;
                let mut remaining_off = 0.0;
                let mut in_on_phase = true;

                for pair in emission_polyline.windows(2) {
                    let (p0, p1) = (&pair[0], &pair[1]);
                    let dx = p1.x - p0.x;
                    let dy = p1.y - p0.y;
                    let seg_len = dx.hypot(dy);
                    if seg_len < 1e-9 {
                        continue;
                    }
                    let ux = dx / seg_len;
                    let uy = dy / seg_len;
                    let mut traveled = 0.0;

                    while traveled < seg_len - 1e-9 {
                        if in_on_phase {
                            if !sink.laser_active {
                                sink.emit_laser_on(
                                    dialect,
                                    &TemplateValues {
                                        x: Some(p0.x + ux * traveled),
                                        y: Some(p0.y + uy * traveled),
                                        z: Some(current_z),
                                        f: Some(*speed_mm_min),
                                        s: Some(s_value),
                                        s_max: s_value_max,
                                        ..TemplateValues::default()
                                    },
                                );
                            }
                            let advance = (seg_len - traveled).min(remaining_on);
                            traveled += advance;
                            remaining_on -= advance;
                            let end = Point2D::new(p0.x + ux * traveled, p0.y + uy * traveled);
                            let cut = render_template_lines(
                                &dialect.linear_move,
                                &TemplateValues {
                                    x: Some(end.x),
                                    y: Some(end.y),
                                    z: Some(current_z),
                                    f: Some(*speed_mm_min),
                                    s: Some(s_value),
                                    s_max: s_value_max,
                                    ..TemplateValues::default()
                                },
                            );
                            sink.push_block(cut);
                            sink.laser_active = true;

                            if remaining_on < 1e-9 {
                                sink.emit_laser_off(dialect, s_value_max, current_z, false);
                                in_on_phase = false;
                                remaining_off = off_dist;
                            }
                        } else {
                            sink.emit_laser_off(dialect, s_value_max, current_z, false);
                            let advance = (seg_len - traveled).min(remaining_off);
                            traveled += advance;
                            remaining_off -= advance;
                            let end = Point2D::new(p0.x + ux * traveled, p0.y + uy * traveled);
                            let rapid = render_template_lines(
                                &dialect.rapid_move,
                                &TemplateValues {
                                    x: Some(end.x),
                                    y: Some(end.y),
                                    z: Some(current_z),
                                    f: Some(*speed_mm_min),
                                    s: Some(0),
                                    s_max: s_value_max,
                                    ..TemplateValues::default()
                                },
                            );
                            sink.push_block(rapid);
                            if remaining_off < 1e-9 {
                                in_on_phase = true;
                                remaining_on = on_dist;
                            }
                        }
                    }
                }

                if end_pause_ms > 0 {
                    if !sink.laser_active {
                        let last = *emission_polyline.last().unwrap_or(&start);
                        sink.emit_laser_on(
                            dialect,
                            &TemplateValues {
                                x: Some(last.x),
                                y: Some(last.y),
                                z: Some(current_z),
                                f: Some(*speed_mm_min),
                                s: Some(s_value),
                                s_max: s_value_max,
                                ..TemplateValues::default()
                            },
                        );
                    }
                    emit_dwell(
                        sink,
                        dialect,
                        f64::from(end_pause_ms),
                        s_value,
                        s_value_max,
                        current_z,
                    )?;
                }
                sink.emit_laser_off(dialect, s_value_max, current_z, false);
            } else {
                sink.emit_laser_on(
                    dialect,
                    &TemplateValues {
                        x: Some(start.x),
                        y: Some(start.y),
                        z: Some(current_z),
                        f: Some(*speed_mm_min),
                        s: Some(s_value),
                        s_max: s_value_max,
                        ..TemplateValues::default()
                    },
                );

                if start_pause_ms > 0 {
                    emit_dwell(
                        sink,
                        dialect,
                        f64::from(start_pause_ms),
                        s_value,
                        s_value_max,
                        current_z,
                    )?;
                }

                for pair in emission_polyline.windows(2) {
                    let end = pair[1];
                    let cut = render_template_lines(
                        &dialect.linear_move,
                        &TemplateValues {
                            x: Some(end.x),
                            y: Some(end.y),
                            z: Some(current_z),
                            f: Some(*speed_mm_min),
                            s: Some(s_value),
                            s_max: s_value_max,
                            ..TemplateValues::default()
                        },
                    );
                    sink.push_block(cut);
                    sink.laser_active = true;
                }

                if end_pause_ms > 0 {
                    emit_dwell(
                        sink,
                        dialect,
                        f64::from(end_pause_ms),
                        s_value,
                        s_value_max,
                        current_z,
                    )?;
                }

                sink.emit_laser_off(dialect, s_value_max, current_z, true);
            }
        }
        PlanSegment::Dot {
            points,
            dot_time_ms,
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
            for (idx, point) in points.iter().enumerate() {
                sink.emit_laser_off(dialect, s_value_max, current_z, false);
                let rapid = render_template_lines(
                    &dialect.rapid_move,
                    &TemplateValues {
                        x: Some(point.x),
                        y: Some(point.y),
                        z: Some(current_z),
                        s: Some(0),
                        s_max: s_value_max,
                        ..TemplateValues::default()
                    },
                );
                sink.push_block(rapid);
                if idx == 0 {
                    sink.mark_restart(RestartKind::VectorPath);
                }
                if s_value > 0 {
                    sink.emit_laser_on(
                        dialect,
                        &TemplateValues {
                            x: Some(point.x),
                            y: Some(point.y),
                            z: Some(current_z),
                            s: Some(s_value),
                            s_max: s_value_max,
                            ..TemplateValues::default()
                        },
                    );
                    emit_dwell(sink, dialect, *dot_time_ms, s_value, s_value_max, current_z)?;
                    sink.emit_laser_off(dialect, s_value_max, current_z, true);
                }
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
            if !speed_mm_min.is_finite() || *speed_mm_min <= 0.0 {
                return Err(GrblError::GcodeError(
                    "Framing speed must be positive and finite".into(),
                ));
            }
            let start = path[0];
            sink.emit_laser_off(dialect, s_value_max, current_z, false);
            let approach = render_template_lines(
                &dialect.rapid_move,
                &TemplateValues {
                    x: Some(start.x),
                    y: Some(start.y),
                    z: Some(current_z),
                    f: Some(*speed_mm_min),
                    s: Some(0),
                    s_max: s_value_max,
                    ..TemplateValues::default()
                },
            );
            sink.push_block(approach);

            let laser_on = *power_percent > 0.0;
            let s_value = if laser_on {
                percent_to_s_value(*power_percent, s_value_max)
            } else {
                0
            };
            if laser_on && s_value > 0 {
                sink.emit_laser_on(
                    dialect,
                    &TemplateValues {
                        x: Some(start.x),
                        y: Some(start.y),
                        z: Some(current_z),
                        f: Some(*speed_mm_min),
                        s: Some(s_value),
                        s_max: s_value_max,
                        ..TemplateValues::default()
                    },
                );
            }

            for pair in path.windows(2) {
                let end = pair[1];
                let step = render_template_lines(
                    &dialect.linear_move,
                    &TemplateValues {
                        x: Some(end.x),
                        y: Some(end.y),
                        z: Some(current_z),
                        f: Some(*speed_mm_min),
                        s: Some(s_value),
                        s_max: s_value_max,
                        ..TemplateValues::default()
                    },
                );
                sink.push_block(step);
                if laser_on && s_value > 0 {
                    sink.laser_active = true;
                }
            }
            sink.emit_laser_off(dialect, s_value_max, current_z, true);
        }
        PlanSegment::OffsetFill { .. } => {
            tracing::warn!(
                "OffsetFill segment reached custom dialect G-code generation — should have been resolved earlier"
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

            for scanline in scanlines {
                sink.check()?;
                let geometry = match rotated {
                    None => RasterGeometry::Orthogonal {
                        axis: *scan_axis,
                        cross_pos: scanline.y_mm,
                    },
                    Some((cos_a, sin_a)) => RasterGeometry::Rotated {
                        cross_pos: scanline.y_mm,
                        cos_a,
                        sin_a,
                        origin: *scan_origin,
                    },
                };
                emit_raster_scanline(
                    sink,
                    scanline,
                    geometry,
                    *power_mode,
                    *speed_mm_min,
                    min_s,
                    max_s,
                    *overscan_mm,
                    *ramp_length_mm,
                    scan_offset,
                    s_value_max,
                    current_z,
                    dialect,
                );
            }
            sink.emit_laser_off(dialect, s_value_max, current_z, false);
        }
    }
    Ok(())
}

pub fn validate_custom_mapping(config: &GcodeConfig, rotary: bool) -> Result<(), GrblError> {
    // XY-only templates cannot safely represent rotary mapping, source
    // selection or a source-specific power scale. Reject before any output.
    if rotary
        || config.rotary.is_some()
        || !config.gcode_sources.is_empty()
        || !config.gcode_source_cut_entry_ids.is_empty()
        || config.frame_gcode_source_id.is_some()
    {
        return Err(GrblError::GcodeError("Custom G-code templates cannot use rotary or laser source selection. Disable the custom dialect for this job.".into()));
    }
    Ok(())
}

/// Emit an [`ExecutionPlan`] using a validated [`CustomGcodeDialect`], writing
/// each line to `write` and returning its [`GcodeIndex`].
pub fn generate_custom_dialect_indexed_to(
    plan: &ExecutionPlan,
    config: &GcodeConfig,
    dialect: &CustomGcodeDialect,
    write: &mut dyn FnMut(String) -> Result<(), GrblError>,
) -> Result<GcodeIndex, GrblError> {
    validate_custom_mapping(config, false)?;
    if dialect.linear_move.contains("{s}")
        && plan
            .segments
            .iter()
            .any(|s| matches!(s, PlanSegment::Raster { .. }))
        && !matches!(
            dialect.laser_on.trim(),
            "M3 S{s}" | "M4 S{s}" | "M3 I S{s}" | "M4 I S{s}" | "M3 S0" | "M4 S0" | ""
        )
        && !(dialect.base_flavor == beambench_core::CustomGcodeBaseFlavor::Smoothieware
            && dialect.laser_on.trim() == "M3")
    {
        return Err(GrblError::GcodeError(
            "Inline raster power requires a zero-power start before overscan.".into(),
        ));
    }
    if crate::gcode::has_stationary_pulses(plan) {
        // A Marlin flavor label alone does not rule out inline power.
        let stationary = match (dialect.laser_on.trim(), dialect.laser_off.trim()) {
            ("M3 S{s}", "M5") => true,
            ("M106 S{s}", "M107") => config.s_value_max <= 255,
            _ => false,
        };
        if !config.dwell_milliseconds
            || dialect.base_flavor != beambench_core::CustomGcodeBaseFlavor::Marlin
            || !stationary
            || dialect.dwell.trim() != "G4 P{p_ms}"
        {
            return Err(GrblError::GcodeError("This custom dialect cannot guarantee powered stationary dwells. Use the standard emitter or disable Dot Mode and Cut Through pauses.".into()));
        }
        if plan.segments.iter().any(|seg| matches!(seg, PlanSegment::Dot { dot_time_ms, .. } if !dot_time_ms.is_finite() || *dot_time_ms <= 0. || dot_time_ms.fract() != 0.)) {
            return Err(GrblError::GcodeError("Marlin requires positive whole milliseconds per dot.".into()));
        }
    }
    if let Err(errors) = dialect.validate() {
        return Err(GrblError::GcodeError(format!(
            "Invalid Custom G-Code Dialect: {}",
            errors.join("; ")
        )));
    }

    let s_max = config.s_value_max.max(1);
    let mut current_z = config.z_base_mm;
    let mut sink = DialectSink {
        write,
        count: 0,
        segment: 0,
        last_line_segment: 0,
        air_assist: false,
        restart_points: Vec::new(),
        error: None,
        laser_active: false,
        last_emitted: None,
    };

    // Header + guaranteed laser off before any motion.
    let header_lines = render_template_lines(
        &dialect.job_header,
        &TemplateValues {
            z: Some(current_z),
            s: Some(0),
            s_max,
            ..TemplateValues::default()
        },
    );
    sink.push_block(header_lines);
    sink.emit_laser_off(dialect, s_max, current_z, false);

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

    let mut air_assist_active = false;
    let mut current_absolute_z: Option<f64> = None;
    let mut current_relative_z_offset = 0.0;
    let mut last_z_cut_entry_id: Option<&str> = None;
    let mut last_layer_id: Option<&str> = None;
    let mut segment_first_line = Vec::with_capacity(plan.segments.len());
    let mut segment_air_assist = Vec::with_capacity(plan.segments.len());

    for (index, segment) in plan.segments.iter().enumerate() {
        // Enforce laser-off boundary whenever switching layers.
        if let Some(layer_id) = segment_layer_id(segment) {
            if last_layer_id.is_some_and(|prev| prev != layer_id) {
                sink.emit_laser_off(dialect, s_max, current_z, true);
            }
            last_layer_id = Some(layer_id);
        }

        let wants_air_assist =
            segment_cut_entry_id(segment).is_some_and(|id| air_assist_cut_entry_ids.contains(id));
        if wants_air_assist && !air_assist_active {
            let air_on_lines = render_template_lines(
                &dialect.air_on,
                &TemplateValues {
                    z: Some(current_z),
                    s: Some(0),
                    s_max,
                    ..TemplateValues::default()
                },
            );
            if !air_on_lines.is_empty() {
                sink.push_block(air_on_lines);
                if config.air_assist_on_delay_ms > 0 && !dialect.dwell.trim().is_empty() {
                    emit_dwell(
                        &mut sink,
                        dialect,
                        f64::from(config.air_assist_on_delay_ms),
                        0,
                        s_max,
                        current_z,
                    )?;
                }
            }
            air_assist_active = true;
        } else if !wants_air_assist && air_assist_active {
            let air_off_lines = render_template_lines(
                &dialect.air_off,
                &TemplateValues {
                    z: Some(current_z),
                    s: Some(0),
                    s_max,
                    ..TemplateValues::default()
                },
            );
            sink.push_block(air_off_lines);
            air_assist_active = false;
        }

        emit_z_if_needed(
            &mut sink,
            segment,
            config,
            dialect,
            &z_offsets,
            &z_steps,
            &mut current_absolute_z,
            &mut current_relative_z_offset,
            &mut last_z_cut_entry_id,
            &mut current_z,
        );

        sink.check()?;
        segment_first_line.push(sink.count);
        segment_air_assist.push(air_assist_active);
        sink.segment = index;
        sink.air_assist = air_assist_active;

        emit_segment(&mut sink, segment, config, dialect, s_max, current_z)?;
        sink.check()?;
    }

    let body_end_line = sink.count;

    // Guaranteed laser off before shutdown sequence.
    sink.emit_laser_off(dialect, s_max, current_z, false);

    if air_assist_active {
        let air_off_lines = render_template_lines(
            &dialect.air_off,
            &TemplateValues {
                z: Some(current_z),
                s: Some(0),
                s_max,
                ..TemplateValues::default()
            },
        );
        sink.push_block(air_off_lines);
    }

    emit_final_z_return(
        &mut sink,
        config,
        dialect,
        current_absolute_z,
        current_relative_z_offset,
        &mut current_z,
    );

    let mut footer_lines = render_template_lines(
        &dialect.job_footer,
        &TemplateValues {
            z: Some(current_z),
            s: Some(0),
            s_max,
            ..TemplateValues::default()
        },
    );
    // The acknowledgement-based drivers require M400 after the final
    // laser-off. Preserve arbitrary suffixes for the driver to validate.
    let finish = footer_lines
        .last()
        .is_some_and(|line| line.trim().eq_ignore_ascii_case("M400"));
    if finish {
        footer_lines.pop();
    }
    sink.push_block(footer_lines);

    // Final safety guarantee: job shutdown always ends with laser_off unless
    // the footer already ended with the exact laser_off command.
    sink.emit_laser_off(dialect, s_max, current_z, false);
    if finish {
        sink.push_block(vec!["M400".into()]);
    }
    sink.check()?;
    Ok(GcodeIndex {
        segment_first_line,
        segment_air_assist,
        body_end_line,
        restart_points: std::mem::take(&mut sink.restart_points),
    })
}

/// Generate a live ~10-line sample G-code preview for a [`CustomGcodeDialect`]
/// along with any validation errors.
pub fn preview_custom_gcode_dialect(
    dialect: &CustomGcodeDialect,
    s_value_max: u32,
) -> CustomGcodePreview {
    let errors = dialect.validation_errors();
    if !errors.is_empty() {
        return CustomGcodePreview {
            valid: false,
            lines: Vec::new(),
            errors,
        };
    }

    let s_max = if s_value_max == 0 { 1000 } else { s_value_max };
    let sample_entry_id = "preview-entry".to_string();
    let sample_plan = ExecutionPlan {
        id: Uuid::nil(),
        project_id: Uuid::nil(),
        revision_hash: "preview".to_string(),
        created_at: Utc::now(),
        bounds: Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(20.0, 20.0)),
        total_distance_mm: 20.0,
        estimated_duration_secs: 1.0,
        segments: vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(10.0, 10.0),
                Point2D::new(20.0, 10.0),
                Point2D::new(20.0, 20.0),
            ],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1200.0,
            layer_id: "preview-layer".to_string(),
            cut_entry_id: sample_entry_id.clone(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }],
        layer_order: vec!["preview-layer".to_string()],
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    };

    let mut config = GcodeConfig {
        s_value_max: s_max,
        ..GcodeConfig::default()
    };
    if !dialect.air_on.trim().is_empty() || !dialect.air_off.trim().is_empty() {
        config.air_assist_cut_entry_ids = vec![sample_entry_id];
    }

    let mut lines = Vec::new();
    match generate_custom_dialect_indexed_to(&sample_plan, &config, dialect, &mut |line| {
        lines.push(line);
        Ok(())
    }) {
        Ok(_) => CustomGcodePreview {
            valid: true,
            lines,
            errors: Vec::new(),
        },
        Err(err) => CustomGcodePreview {
            valid: false,
            lines: Vec::new(),
            errors: vec![err.to_string()],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate_gcode;
    use beambench_core::CustomGcodeBaseFlavor;
    use beambench_planner::{DirectionMode, PlanWait, ScanRun};

    fn make_plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            revision_hash: "test".to_string(),
            created_at: Utc::now(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(50.0, 50.0)),
            total_distance_mm: 50.0,
            estimated_duration_secs: 5.0,
            segments,
            layer_order: vec!["l1".to_string(), "l2".to_string()],
            warnings: vec![],
            failed_entries: vec![],
        }
    }

    fn enabled_dialect(flavor: CustomGcodeBaseFlavor) -> CustomGcodeDialect {
        let mut d = CustomGcodeDialect::preset_for_flavor(flavor);
        d.enabled = true;
        d
    }

    #[test]
    fn preview_emits_clean_sample_and_reports_validation_errors() {
        let dialect = enabled_dialect(CustomGcodeBaseFlavor::Grbl);
        let preview = preview_custom_gcode_dialect(&dialect, 1000);
        assert!(preview.valid);
        assert!(preview.errors.is_empty());
        assert!(
            (8..=14).contains(&preview.lines.len()),
            "expected ~10 lines, got {}: {:?}",
            preview.lines.len(),
            preview.lines
        );
        assert!(preview.lines.contains(&"G0 X10.000 Y10.000".to_string()));
        assert!(preview.lines.contains(&"M4 S500".to_string()));
        assert!(
            preview
                .lines
                .contains(&"G1 X20.000 Y10.000 S500 F1200".to_string())
        );
        assert_eq!(preview.lines.last().map(String::as_str), Some("M5"));

        let mut broken = dialect;
        broken.laser_off.clear();
        let bad_preview = preview_custom_gcode_dialect(&broken, 1000);
        assert!(!bad_preview.valid);
        assert!(bad_preview.lines.is_empty());
        assert!(bad_preview.errors.iter().any(|e| e.contains("laser_off")));
    }

    #[test]
    fn acknowledged_presets_finish_after_laser_off() {
        for flavor in [
            CustomGcodeBaseFlavor::Marlin,
            CustomGcodeBaseFlavor::Smoothieware,
        ] {
            let preview = preview_custom_gcode_dialect(&enabled_dialect(flavor), 1000);
            assert_eq!(&preview.lines[preview.lines.len() - 2..], ["M5", "M400"]);
        }
    }
    #[test]
    fn custom_templates_refuse_unsupported_mapping_before_writing() {
        let dialect = enabled_dialect(CustomGcodeBaseFlavor::Grbl);
        let mut config = GcodeConfig {
            custom_dialect: Some(dialect.clone()),
            ..Default::default()
        };
        let plan = make_plan(vec![]);
        let check = |cfg: &GcodeConfig| {
            assert!(
                generate_custom_dialect_indexed_to(&plan, cfg, &dialect, &mut |_| panic!(
                    "partial output"
                ))
                .is_err()
            );
            assert!(generate_gcode(&plan, cfg).is_err());
        };
        for axis in [beambench_core::RotaryAxis::A, beambench_core::RotaryAxis::Y] {
            config.rotary = Some(crate::RotaryGcodeConfig {
                axis,
                command_scale: 2.,
                surface_origin_x_mm: 10.,
                surface_origin_y_mm: 10.,
                axis_origin_mm: 0.,
            });
            check(&config);
        }
        config.rotary = None;
        config.frame_gcode_source_id = Some("visible".into());
        check(&config);
        config.frame_gcode_source_id = None;
        config
            .gcode_source_cut_entry_ids
            .push(("layer".into(), "ir".into()));
        check(&config);
    }

    #[test]
    fn routes_through_generate_gcode_and_guarantees_laser_off_boundaries() {
        let mut dialect = enabled_dialect(CustomGcodeBaseFlavor::Marlin);
        dialect.laser_on = "M106 S{s}".to_string();
        dialect.laser_off = "M107".to_string();
        dialect.job_header = "G90\nG21".to_string();
        dialect.job_footer = "G0 X0 Y0".to_string();
        dialect.air_on = "M42 P5 S255".to_string();
        dialect.air_off = "M42 P5 S0".to_string();

        let plan = make_plan(vec![
            PlanSegment::Vector {
                wait: PlanWait {
                    start_pause_ms: 250,
                    end_pause_ms: 100,
                    ..Default::default()
                },
                polyline: vec![Point2D::new(5.0, 5.0), Point2D::new(15.0, 5.0)],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 600.0,
                layer_id: "l1".to_string(),
                cut_entry_id: "e1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Travel {
                start: Point2D::new(15.0, 5.0),
                end: Point2D::new(25.0, 25.0),
            },
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(25.0, 25.0), Point2D::new(35.0, 25.0)],
                closed: false,
                power_percent: 100.0,
                speed_mm_min: 1200.0,
                layer_id: "l2".to_string(),
                cut_entry_id: "e2".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
        ]);

        let config = GcodeConfig {
            s_value_max: 255,
            air_assist_cut_entry_ids: vec!["e1".to_string()],
            z_moves_enabled: true,
            dwell_milliseconds: true,
            z_mode: FocusTestZMode::AbsoluteWorkCoord,
            z_move_feed_mm_min: 300.0,
            z_offset_cut_entry_ids: vec![("e2".to_string(), -2.0)],
            custom_dialect: Some(dialect),
            ..GcodeConfig::default()
        };

        let lines = generate_gcode(&plan, &config).unwrap();

        // Startup laser off, air on/off, Marlin ms dwells, Z move, layer boundary laser off, final shutdown laser off.
        assert!(lines.contains(&"M107".to_string()));
        assert!(lines.contains(&"M42 P5 S255".to_string()));
        assert!(lines.contains(&"M42 P5 S0".to_string()));
        assert!(lines.contains(&"G4 P250".to_string()));
        assert!(lines.contains(&"G4 P100".to_string()));
        assert!(lines.contains(&"G1 Z-2.000 F300 S0".to_string()));
        assert_eq!(lines.last().map(String::as_str), Some("M107"));

        // Verify laser is never left active across any rapid move.
        let mut active = false;
        for line in &lines {
            if line.starts_with("M106") {
                active = true;
            } else if line == "M107" {
                active = false;
            } else if line.starts_with("G0 ") {
                assert!(!active, "rapid move emitted while laser active: {lines:?}");
            }
        }
    }

    #[test]
    fn emits_dot_and_modulated_raster_lines_safely() {
        let dialect = enabled_dialect(CustomGcodeBaseFlavor::Grbl);
        let mut plan = make_plan(vec![
            PlanSegment::Dot {
                wait: Default::default(),
                points: vec![Point2D::new(2.0, 3.0), Point2D::new(4.0, 3.0)],
                dot_time_ms: 15.0,
                power_percent: 40.0,
                speed_mm_min: 1000.0,
                layer_id: "l1".to_string(),
                cut_entry_id: "e1".to_string(),
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Raster {
                wait: Default::default(),
                scanlines: vec![Scanline {
                    y_mm: 10.0,
                    direction: ScanDirection::LeftToRight,
                    runs: vec![ScanRun {
                        start_x_mm: 5.0,
                        end_x_mm: 7.0,
                        power_values: vec![128, 255],
                    }]
                    .into(),
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                speed_mm_min: 2000.0,
                power_mode: PowerMode::Grayscale,
                scan_angle_deg: 0.0,
                scan_origin: Point2D::zero(),
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 100.0,
                power_min_percent: 0.0,
                overscan_mm: 1.0,
                outlines: vec![],
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 1.0,
                layer_id: "l2".to_string(),
                cut_entry_id: "e2".to_string(),
                depth_pass: None,
            },
        ]);

        let config = GcodeConfig {
            s_value_max: 1000,
            custom_dialect: Some(dialect),
            ..GcodeConfig::default()
        };

        assert!(generate_gcode(&plan, &config).is_err());
        let mut marlin = GcodeConfig {
            custom_dialect: Some(enabled_dialect(CustomGcodeBaseFlavor::Marlin)),
            ..config.clone()
        };
        assert!(generate_gcode(&plan, &marlin).is_err());
        marlin.dwell_milliseconds = true;
        assert!(
            generate_gcode(&plan, &marlin)
                .unwrap()
                .contains(&"G4 P15".to_string())
        );
        let mut inline = marlin.clone();
        inline.custom_dialect.as_mut().unwrap().laser_on = "M3 I S{s}".into();
        assert!(generate_gcode(&plan, &inline).is_err());
        if let PlanSegment::Dot { dot_time_ms, .. } = &mut plan.segments[0] {
            *dot_time_ms = 0.5;
        }
        assert!(generate_gcode(&plan, &marlin).is_err());
        plan.segments.remove(0);
        let mut unsafe_raster = config.clone();
        unsafe_raster.custom_dialect.as_mut().unwrap().laser_on = "M3 S500".into();
        assert!(generate_gcode(&plan, &unsafe_raster).is_err());
        let lines = generate_gcode(&plan, &config).unwrap();
        assert!(lines.contains(&"G0 X4.000 Y10.000".to_string()));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("X6.000") && l.contains("S502"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("X7.000") && l.contains("S1000"))
        );
        assert_eq!(lines.last().map(String::as_str), Some("M5"));
    }

    #[test]
    fn fails_closed_when_dialect_invalid_or_dwell_missing_for_dot() {
        let mut invalid = enabled_dialect(CustomGcodeBaseFlavor::Grbl);
        invalid.laser_off.clear();
        let config = GcodeConfig {
            custom_dialect: Some(invalid),
            ..GcodeConfig::default()
        };
        let err = generate_gcode(&make_plan(vec![]), &config).unwrap_err();
        assert!(err.to_string().contains("laser_off"));

        let mut no_dwell = enabled_dialect(CustomGcodeBaseFlavor::Grbl);
        no_dwell.dwell.clear();
        let dot_plan = make_plan(vec![PlanSegment::Dot {
            wait: Default::default(),
            points: vec![Point2D::new(1.0, 1.0)],
            dot_time_ms: 10.0,
            power_percent: 50.0,
            speed_mm_min: 1000.0,
            layer_id: "l1".to_string(),
            cut_entry_id: "e1".to_string(),
            source_object_id: None,
            source_subpath_index: None,
        }]);
        let config = GcodeConfig {
            custom_dialect: Some(no_dwell),
            ..GcodeConfig::default()
        };
        let err = generate_gcode(&dot_plan, &config).unwrap_err();
        assert!(err.to_string().contains("dwell"));
    }
}
