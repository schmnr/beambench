//! Marlin G-code generation from Beam Bench execution plans.
//!
//! Geometry emission stays on the established execution-plan path. This
//! adapter changes only Beam Bench-generated laser commands and job boundaries;
//! operator-provided Start/End G-code is inserted separately and never rewritten.

use beambench_grbl::{GcodeConfig, GrblError, generate_gcode};
use beambench_planner::ExecutionPlan;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    MARLIN_FAN_LASER_OFF_COMMAND, MARLIN_FINISH_MOVES_COMMAND, MarlinLaserCommandError,
    MarlinLaserCommands, MarlinLaserMode, MarlinPowerScale,
};

/// Marlin-specific output settings layered over the established plan emitter.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MarlinGcodeConfig {
    pub gcode: GcodeConfig,
    #[serde(default)]
    pub laser_mode: MarlinLaserMode,
    #[serde(default)]
    pub power_scale: MarlinPowerScale,
}

#[derive(Debug, Error)]
pub enum MarlinGcodeError {
    #[error(transparent)]
    LaserCommand(#[from] MarlinLaserCommandError),
    #[error("execution-plan G-code generation failed: {0}")]
    PlanGeneration(#[from] GrblError),
    #[error("execution-plan emitter returned an unexpected layout: {0}")]
    UnexpectedEmitterLayout(&'static str),
}

/// Emit a complete Marlin job from an execution plan.
///
/// Standard mode uses synchronized `M3 S…` changes. Continuous and dynamic
/// inline modes select `M3 I S…` or `M4 I S…` once, then repeat `S` values on
/// burn moves so power remains attached to Marlin's motion blocks without
/// synchronizing the planner for every power change.
pub fn generate_marlin_gcode(
    plan: &ExecutionPlan,
    config: &MarlinGcodeConfig,
) -> Result<Vec<String>, MarlinGcodeError> {
    let laser = MarlinLaserCommands::new(config.laser_mode, config.power_scale)?;
    if matches!(
        config.laser_mode,
        MarlinLaserMode::ContinuousInline | MarlinLaserMode::DynamicInline
    ) && beambench_grbl::gcode::has_stationary_pulses(plan)
    {
        return Err(GrblError::GcodeError("Motion-only power cannot produce stationary pulses. Disable Dot Mode and Cut Through pauses.".into()).into());
    }
    let mut base = config.gcode.clone();
    let prefix = std::mem::take(&mut base.gcode_prefix);
    let suffix = std::mem::take(&mut base.gcode_suffix);

    // The adapter owns power commands. GRBL layer modes would bypass it.
    base.power_mode_cut_entry_ids.clear();
    base.dwell_milliseconds = true;
    base.s_value_max = laser.power_scale().maximum();
    base.use_constant_power = !matches!(config.laser_mode, MarlinLaserMode::DynamicInline);
    if matches!(
        config.laser_mode,
        MarlinLaserMode::ContinuousInline | MarlinLaserMode::DynamicInline
    ) {
        base.emit_s_every_g1 = true;
    }

    let generated = generate_gcode(plan, &base)?;
    validate_base_layout(&generated)?;
    let final_off_index = generated.iter().rposition(|line| line == "M5").ok_or(
        MarlinGcodeError::UnexpectedEmitterLayout("missing final laser-off command"),
    )?;
    if final_off_index <= 2 {
        return Err(MarlinGcodeError::UnexpectedEmitterLayout(
            "final laser-off command overlaps the preamble",
        ));
    }

    let boundary = laser.boundary_commands();
    let mut lines = Vec::with_capacity(generated.len() + 5);
    let mut inline_mode_selected = false;
    for (index, line) in generated.into_iter().enumerate() {
        if index == 2 {
            lines.extend(boundary.map(str::to_string));
            push_custom_gcode(&mut lines, &prefix);
        } else if index == final_off_index {
            push_custom_gcode(&mut lines, &suffix);
            lines.push(boundary[0].to_string());
        } else {
            lines.extend(adapt_generated_laser_commands(
                line,
                config.laser_mode,
                &mut inline_mode_selected,
            ));
        }
    }
    // The established emitter may place a configured finish-position move
    // after its final M5. Keep the laser-off command before that travel, then
    // make M400 the actual final command so its acknowledgement proves every
    // queued move has completed.
    lines.push(MARLIN_FINISH_MOVES_COMMAND.to_string());

    Ok(lines)
}

fn validate_base_layout(lines: &[String]) -> Result<(), MarlinGcodeError> {
    let expected = ["G90", "G21", "M5"];
    if lines.len() < expected.len()
        || lines
            .iter()
            .take(expected.len())
            .map(String::as_str)
            .ne(expected)
    {
        return Err(MarlinGcodeError::UnexpectedEmitterLayout(
            "expected G90, G21, M5 preamble",
        ));
    }
    Ok(())
}

fn adapt_generated_laser_commands(
    line: String,
    mode: MarlinLaserMode,
    inline_mode_selected: &mut bool,
) -> Vec<String> {
    if mode == MarlinLaserMode::Standard {
        // The shared raster emitter carries power on motion blocks for GRBL
        // and inline-capable dialects. Standard Marlin deliberately uses its
        // synchronizing M3 contract instead, so restore a power command before
        // each generated powered/unpowered raster move and remove inline S.
        if line == "M3 S0" {
            return Vec::new();
        }
        if let Some((motion, power)) = separate_inline_power(&line) {
            return vec![format!("M3 S{power}"), motion];
        }
        return vec![line];
    }

    if mode == MarlinLaserMode::FanPwm {
        if line == "M3 S0" {
            return Vec::new();
        }
        if line == "M5" {
            return vec![MARLIN_FAN_LASER_OFF_COMMAND.to_string()];
        }
        if let Some(power) = line.strip_prefix("M3 S") {
            return vec![format!("M106 S{power}")];
        }
        if let Some((motion, power)) = separate_inline_power(&line) {
            return vec![format!("M106 S{power}"), motion];
        }
        return vec![line];
    }

    let (source, replacement) = match mode {
        MarlinLaserMode::Standard | MarlinLaserMode::FanPwm => unreachable!(),
        MarlinLaserMode::ContinuousInline => ("M3 S", "M3 I S"),
        MarlinLaserMode::DynamicInline => ("M4 S", "M4 I S"),
    };

    let Some(power) = line.strip_prefix(source) else {
        return vec![line];
    };
    if *inline_mode_selected {
        return Vec::new();
    }
    *inline_mode_selected = true;
    vec![format!("{replacement}{power}")]
}

fn separate_inline_power(line: &str) -> Option<(String, String)> {
    if !(line.starts_with("G1 ") || line.starts_with("G2 ") || line.starts_with("G3 ")) {
        return None;
    }
    let mut power = None;
    let motion = line
        .split_ascii_whitespace()
        .filter(|token| {
            if let Some(value) = token.strip_prefix('S') {
                power = Some(value.to_string());
                false
            } else {
                true
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    power.map(|power| (motion, power))
}

fn push_custom_gcode(lines: &mut Vec<String>, block: &str) {
    lines.extend(
        block
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string),
    );
}

#[cfg(test)]
mod tests {
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_planner::{
        DirectionMode, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
    };

    use super::*;

    fn plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Default::default(),
            project_id: Default::default(),
            revision_hash: "marlin-test".to_string(),
            created_at: Default::default(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments,
            layer_order: vec![],
            warnings: vec![],
            failed_entries: vec![],
        }
    }

    #[test]
    fn empty_standard_job_has_explicit_boundaries() {
        let lines = generate_marlin_gcode(&plan(vec![]), &MarlinGcodeConfig::default()).unwrap();
        assert_eq!(
            lines,
            ["G90", "G21", "M5", "M400", "M5", "G0 X0 Y0", "M400"]
        );
    }

    #[test]
    fn custom_gcode_is_not_rewritten_as_generated_marlin_commands() {
        let mut config = MarlinGcodeConfig {
            laser_mode: MarlinLaserMode::DynamicInline,
            ..MarlinGcodeConfig::default()
        };
        config.gcode.gcode_prefix = "M4 S77\nG4 P0.1".to_string();
        config.gcode.gcode_suffix = "M3 S12".to_string();

        let lines = generate_marlin_gcode(&plan(vec![]), &config).unwrap();
        assert!(lines.iter().any(|line| line == "G4 P0.1"));
        assert!(lines.iter().any(|line| line == "M4 S77"));
        assert!(lines.iter().any(|line| line == "M3 S12"));
        assert!(!lines.iter().any(|line| line == "M4 I S77"));
    }

    #[test]
    fn dot_duration_is_in_whole_milliseconds() {
        let dot = |ms| PlanSegment::Dot {
            points: vec![Point2D::new(10., 20.)],
            dot_time_ms: ms,
            speed_mm_min: 1000.,
            power_percent: 50.,
            layer_id: "l".into(),
            cut_entry_id: "e".into(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        };
        let config = MarlinGcodeConfig::default();
        let output = plan(vec![dot(250.)]);
        for mode in [
            MarlinLaserMode::ContinuousInline,
            MarlinLaserMode::DynamicInline,
        ] {
            assert!(
                generate_marlin_gcode(
                    &output,
                    &MarlinGcodeConfig {
                        laser_mode: mode,
                        ..Default::default()
                    }
                )
                .is_err()
            );
        }
        let snap = crate::generate_snapmaker_gcode(&output, &Default::default()).unwrap();
        assert!(snap.iter().any(|l| l == "G4 P250"));
        let lines = generate_marlin_gcode(&output, &config).unwrap();
        assert!(lines.iter().any(|l| l == "G4 P250"));
        assert!(generate_marlin_gcode(&plan(vec![dot(0.1)]), &config).is_err());
    }
    #[test]
    fn invalid_power_scale_fails_before_plan_emission() {
        let config = MarlinGcodeConfig {
            power_scale: MarlinPowerScale::Custom { maximum: 0 },
            ..MarlinGcodeConfig::default()
        };
        assert!(matches!(
            generate_marlin_gcode(&plan(vec![]), &config),
            Err(MarlinGcodeError::LaserCommand(
                MarlinLaserCommandError::ZeroPowerMaximum
            ))
        ));
    }

    #[test]
    fn established_air_assist_z_and_finish_features_survive_adaptation() {
        let segment = PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(1.0, 2.0), Point2D::new(3.0, 4.0)],
            closed: false,
            power_percent: 50.0,
            speed_mm_min: 1_000.0,
            layer_id: "layer".to_string(),
            cut_entry_id: "air-z".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        let mut config = MarlinGcodeConfig {
            laser_mode: MarlinLaserMode::ContinuousInline,
            ..MarlinGcodeConfig::default()
        };
        config.gcode.air_assist_cut_entry_ids = vec!["air-z".to_string()];
        config.gcode.air_assist_on_gcode = "M8".to_string();
        config.gcode.air_assist_off_gcode = "M9".to_string();
        config.gcode.air_assist_on_delay_ms = 250;
        config.gcode.z_moves_enabled = true;
        config.gcode.z_base_mm = 1.0;
        config.gcode.z_move_feed_mm_min = 300.0;
        config.gcode.z_offset_cut_entry_ids = vec![("air-z".to_string(), 2.0)];
        config.gcode.finish_position = beambench_core::FinishPosition::CustomXY;
        config.gcode.finish_x = Some(9.0);
        config.gcode.finish_y = Some(8.0);

        let lines = generate_marlin_gcode(&plan(vec![segment]), &config).unwrap();
        for expected in [
            "M8",
            "G4 P250",
            "G1 Z3.000 F300",
            "M3 I S128",
            "M9",
            "G1 Z1.000 F300",
            "G0 X9.000 Y8.000",
        ] {
            assert!(lines.iter().any(|line| line == expected), "{expected}");
        }
    }

    #[test]
    fn inline_raster_selects_mode_once_and_changes_power_on_motion() {
        let segment = PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 10.0,
                runs: vec![ScanRun {
                    start_x_mm: 0.0,
                    end_x_mm: 2.0,
                    power_values: vec![64, 192],
                }]
                .into(),
                direction: ScanDirection::LeftToRight,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Grayscale,
            speed_mm_min: 2_000.0,
            layer_id: "raster".to_string(),
            cut_entry_id: "raster".to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(1.0, 10.0),
            overscan_mm: 0.0,
            outlines: vec![],
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 1.0,
            depth_pass: None,
        };
        let config = MarlinGcodeConfig {
            laser_mode: MarlinLaserMode::DynamicInline,
            ..MarlinGcodeConfig::default()
        };

        let lines = generate_marlin_gcode(&plan(vec![segment.clone()]), &config).unwrap();
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("M4 I S"))
                .count(),
            1
        );
        assert!(lines.iter().any(|line| line == "G1 X1.000 F2000 S64"));
        assert!(lines.iter().any(|line| line == "G1 X2.000 S192"));

        let standard =
            generate_marlin_gcode(&plan(vec![segment]), &MarlinGcodeConfig::default()).unwrap();
        assert!(standard.iter().any(|line| line == "M3 S64"));
        assert!(standard.iter().any(|line| line == "M3 S192"));
        assert!(standard.iter().any(|line| line == "G1 X1.000 F2000"));
        assert!(standard.iter().any(|line| line == "G1 X2.000"));
        assert!(
            !standard
                .iter()
                .any(|line| line.starts_with("G1 ") && line.contains(" S"))
        );
    }

    #[test]
    fn fan_pwm_mode_emits_m106_and_m107_for_vector_and_raster_jobs() {
        let segments = vec![
            PlanSegment::Vector {
                wait: Default::default(),
                polyline: vec![Point2D::new(1.0, 2.0), Point2D::new(5.0, 2.0)],
                closed: false,
                power_percent: 50.0,
                speed_mm_min: 1_000.0,
                layer_id: "vector".to_string(),
                cut_entry_id: "vector".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            },
            PlanSegment::Raster {
                wait: Default::default(),
                scanlines: vec![Scanline {
                    y_mm: 10.0,
                    runs: vec![ScanRun {
                        start_x_mm: 0.0,
                        end_x_mm: 2.0,
                        power_values: vec![64, 192],
                    }]
                    .into(),
                    direction: ScanDirection::LeftToRight,
                }],
                line_interval_mm: 0.1,
                direction_mode: DirectionMode::Bidirectional,
                power_mode: PowerMode::Grayscale,
                speed_mm_min: 2_000.0,
                layer_id: "raster".to_string(),
                cut_entry_id: "raster".to_string(),
                scan_angle_deg: 0.0,
                scan_origin: Point2D::new(1.0, 10.0),
                overscan_mm: 0.0,
                outlines: vec![],
                scan_axis: ScanAxis::Horizontal,
                power_max_percent: 100.0,
                power_min_percent: 0.0,
                dot_width_correction_mm: 0.0,
                ramp_length_mm: 0.0,
                x_pixel_mm: 1.0,
                depth_pass: None,
            },
        ];
        let config = MarlinGcodeConfig {
            laser_mode: MarlinLaserMode::FanPwm,
            power_scale: MarlinPowerScale::Pwm255,
            ..MarlinGcodeConfig::default()
        };

        let mut config = config;
        config
            .gcode
            .power_mode_cut_entry_ids
            .push(("vector".into(), beambench_core::LayerPowerMode::DynamicM4));
        let lines = generate_marlin_gcode(&plan(segments), &config).unwrap();
        assert!(!lines.iter().any(|line| line.starts_with("M4 ")));
        assert_eq!(lines[0..4], ["G90", "G21", "M107", "M400"]);
        assert!(lines.iter().any(|line| line == "M106 S128"));
        assert!(lines.iter().any(|line| line == "M106 S64"));
        assert!(lines.iter().any(|line| line == "M106 S192"));
        assert!(!lines.iter().any(|line| line.starts_with("M3")));
        assert!(!lines.iter().any(|line| line == "M5"));
        assert_eq!(lines.last().map(String::as_str), Some("M400"));
        assert!(lines[..lines.len() - 1].iter().any(|line| line == "M107"));
    }

    #[test]
    fn rotary_math_is_applied_at_emission_time_without_eeprom_commands() {
        let segment = PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![Point2D::new(0.0, 0.0), Point2D::new(0.0, 10.0)],
            closed: false,
            power_percent: 40.0,
            speed_mm_min: 1_000.0,
            layer_id: "rotary".to_string(),
            cut_entry_id: "rotary".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        };
        let mut config = MarlinGcodeConfig::default();
        config.gcode.rotary = Some(beambench_grbl::RotaryGcodeConfig {
            axis: beambench_core::RotaryAxis::Y,
            command_scale: 2.0,
            surface_origin_x_mm: 0.0,
            surface_origin_y_mm: 0.0,
            axis_origin_mm: 0.0,
        });

        let lines = generate_marlin_gcode(&plan(vec![segment]), &config).unwrap();
        assert!(lines.iter().any(|line| line == "G1 X0.000 Y20.000 F2000"));
        assert!(!lines.iter().any(|line| line.starts_with("M92")));
        assert!(!lines.iter().any(|line| line.starts_with("M500")));
    }
}
