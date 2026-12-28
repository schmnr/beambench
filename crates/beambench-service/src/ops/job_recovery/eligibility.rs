//! Decides whether a stopped job may be continued later.
//!
//! A stopped job can only be resumed when the laser can find exactly the same
//! place again after homing, and the frozen G-code can be replayed from the
//! middle without surprises. This module holds the pure check; it does no I/O.

use beambench_core::MachineProfile;
use beambench_grbl::GcodeConfig;
use serde::{Deserialize, Serialize};

/// Why a job cannot be continued. One enum so the UI maps every reason in one
/// place; the later variants are produced when a stopped job is checked again
/// before it restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContinueBlocker {
    NotGrbl,
    NoHomeSwitches,
    NotHomed,
    Rotary,
    ZMoves,
    RelativeCoordinates,
    CustomGcodeMoves,
    JobContent,
    DifferentMachine,
    PositionMismatch,
    OffsetChanged,
    SettingsChanged,
    FileDamaged,
    UnsupportedVersion,
}

/// Live facts about the connected machine that the profile cannot tell us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EligibilityFacts {
    pub is_grbl: bool,
    /// The controller itself reports homing as enabled.
    pub controller_homing_on: bool,
    /// Machine coordinates are currently trustworthy (homed since power-up).
    pub coordinates_valid: bool,
}

/// Checks run in a fixed order so the reported blocker is stable.
pub fn job_recovery_eligibility(
    profile: &MachineProfile,
    config: &GcodeConfig,
    facts: &EligibilityFacts,
) -> Result<(), ContinueBlocker> {
    if !facts.is_grbl {
        return Err(ContinueBlocker::NotGrbl);
    }
    if !(profile.homing_enabled && facts.controller_homing_on) {
        return Err(ContinueBlocker::NoHomeSwitches);
    }
    if !facts.coordinates_valid {
        return Err(ContinueBlocker::NotHomed);
    }
    if config.rotary.is_some() {
        return Err(ContinueBlocker::Rotary);
    }
    // Every cut entry is listed with its offset, nearly always zero. Anything
    // but zero blocks, including an offset that is not a number.
    let has_z_offset = config
        .z_offset_cut_entry_ids
        .iter()
        .any(|(_, offset)| *offset != 0.0)
        || config
            .z_step_per_pass_cut_entry_ids
            .iter()
            .any(|(_, step)| *step != 0.0);
    if config.z_moves_enabled || has_z_offset {
        return Err(ContinueBlocker::ZMoves);
    }
    if config.use_relative_coords {
        return Err(ContinueBlocker::RelativeCoordinates);
    }
    // A partial restart cannot safely recreate the Nano Duo job state.
    if config.nano_duo_job_boundaries
        || config.lumos_head.is_some()
        || config.gcode_sources.len() > 1
    {
        return Err(ContinueBlocker::JobContent);
    }
    if config.custom_dialect.as_ref().is_some_and(|d| d.enabled) {
        return Err(ContinueBlocker::JobContent);
    }
    let custom = [
        &config.gcode_prefix,
        &config.gcode_suffix,
        &config.air_assist_on_gcode,
        &config.air_assist_off_gcode,
    ];
    if custom.iter().any(|block| custom_gcode_moves(block)) {
        return Err(ContinueBlocker::CustomGcodeMoves);
    }
    Ok(())
}

/// Remove comments and whitespace from one line of G-code. A comment ends at
/// the first `)`, so a `(` inside a comment or one still open at the end of the
/// line is ambiguous and returns `None` (the caller treats that as a move).
/// Whitespace is dropped because the controller ignores it inside words.
fn compact_line(line: &str) -> Option<String> {
    let mut out = String::with_capacity(line.len());
    let mut in_comment = false;
    for ch in line.chars() {
        if in_comment {
            match ch {
                ')' => in_comment = false,
                '(' => return None,
                _ => {}
            }
            continue;
        }
        match ch {
            '(' => in_comment = true,
            ';' => break,
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    if in_comment { None } else { Some(out) }
}

/// G numbers that move the machine, change the coordinate frame, or switch
/// positioning mode, which would break a replay from the middle of a file.
fn forbidden_g_number(number: u32) -> bool {
    matches!(number, 0..=3 | 10 | 28 | 30 | 38 | 53..=59 | 91 | 92)
}

/// True when a block of custom G-code could move the machine or change where
/// the machine thinks it is. Matching ignores case, comments and spaces, and
/// works on run-together words such as `G0X10`. Anything the scanner cannot
/// place counts as a move, so this never fails open.
pub fn custom_gcode_moves(block: &str) -> bool {
    block.lines().any(line_moves)
}

fn line_moves(line: &str) -> bool {
    let Some(line) = compact_line(line) else {
        return true;
    };
    if !line.chars().all(|c| c.is_ascii_graphic()) {
        return true;
    }
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'$' && matches!(bytes.get(i + 1), Some(b'H' | b'h' | b'J' | b'j')) {
            return true;
        }
        if b.eq_ignore_ascii_case(&b'g') {
            let digits: String = line[i + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            match digits.parse::<u32>() {
                Ok(number) if forbidden_g_number(number) => return true,
                Ok(_) => {}
                // No digits, or too many to read: cannot place it.
                Err(_) => return true,
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::{MachineProfile, RotaryAxis};
    use beambench_grbl::{GcodeConfig, RotaryGcodeConfig};

    fn profile() -> MachineProfile {
        MachineProfile {
            homing_enabled: true,
            ..MachineProfile::default()
        }
    }

    fn facts() -> EligibilityFacts {
        EligibilityFacts {
            is_grbl: true,
            controller_homing_on: true,
            coordinates_valid: true,
        }
    }

    fn check(
        profile: &MachineProfile,
        config: &GcodeConfig,
        facts: &EligibilityFacts,
    ) -> Result<(), ContinueBlocker> {
        job_recovery_eligibility(profile, config, facts)
    }

    #[test]
    fn eligible_baseline_passes() {
        assert_eq!(check(&profile(), &GcodeConfig::default(), &facts()), Ok(()));
    }

    #[test]
    fn partial_restart_cannot_skip_nano_duo_initialization() {
        let config = GcodeConfig {
            nano_duo_job_boundaries: true,
            ..Default::default()
        };
        assert_eq!(
            check(&profile(), &config, &facts()),
            Err(ContinueBlocker::JobContent)
        );
    }

    #[test]
    fn blocks_not_grbl() {
        let f = EligibilityFacts {
            is_grbl: false,
            ..facts()
        };
        assert_eq!(
            check(&profile(), &GcodeConfig::default(), &f),
            Err(ContinueBlocker::NotGrbl)
        );
    }

    #[test]
    fn blocks_no_home_switches() {
        let mut p = profile();
        p.homing_enabled = false;
        assert_eq!(
            check(&p, &GcodeConfig::default(), &facts()),
            Err(ContinueBlocker::NoHomeSwitches)
        );
        let f = EligibilityFacts {
            controller_homing_on: false,
            ..facts()
        };
        assert_eq!(
            check(&profile(), &GcodeConfig::default(), &f),
            Err(ContinueBlocker::NoHomeSwitches)
        );
    }

    #[test]
    fn blocks_not_homed() {
        let f = EligibilityFacts {
            coordinates_valid: false,
            ..facts()
        };
        assert_eq!(
            check(&profile(), &GcodeConfig::default(), &f),
            Err(ContinueBlocker::NotHomed)
        );
    }

    #[test]
    fn blocks_rotary() {
        let config = GcodeConfig {
            rotary: Some(RotaryGcodeConfig {
                axis: RotaryAxis::X,
                command_scale: 1.0,
                surface_origin_x_mm: 0.0,
                surface_origin_y_mm: 0.0,
                axis_origin_mm: 0.0,
            }),
            ..GcodeConfig::default()
        };
        assert_eq!(
            check(&profile(), &config, &facts()),
            Err(ContinueBlocker::Rotary)
        );
    }

    #[test]
    fn zero_z_offsets_do_not_block() {
        // Every cut entry is listed, almost always with a zero offset.
        let zero_offsets = GcodeConfig {
            z_offset_cut_entry_ids: vec![("cut".to_string(), 0.0), ("other".to_string(), 0.0)],
            ..GcodeConfig::default()
        };
        assert_eq!(check(&profile(), &zero_offsets, &facts()), Ok(()));
    }

    #[test]
    fn blocks_z_moves() {
        let enabled = GcodeConfig {
            z_moves_enabled: true,
            ..GcodeConfig::default()
        };
        assert_eq!(
            check(&profile(), &enabled, &facts()),
            Err(ContinueBlocker::ZMoves)
        );
        let offsets = GcodeConfig {
            z_offset_cut_entry_ids: vec![("cut".to_string(), 1.0)],
            ..GcodeConfig::default()
        };
        assert_eq!(
            check(&profile(), &offsets, &facts()),
            Err(ContinueBlocker::ZMoves)
        );
    }

    #[test]
    fn a_z_offset_that_is_not_a_number_blocks() {
        for offset in [f64::NAN, f64::INFINITY, 1e-12] {
            let config = GcodeConfig {
                z_offset_cut_entry_ids: vec![("cut".to_string(), offset)],
                ..GcodeConfig::default()
            };
            assert_eq!(
                check(&profile(), &config, &facts()),
                Err(ContinueBlocker::ZMoves),
                "offset {offset}"
            );
        }
        let negative_zero = GcodeConfig {
            z_offset_cut_entry_ids: vec![("cut".to_string(), -0.0)],
            ..GcodeConfig::default()
        };
        assert_eq!(check(&profile(), &negative_zero, &facts()), Ok(()));
    }

    #[test]
    fn blocks_relative_coordinates() {
        let config = GcodeConfig {
            use_relative_coords: true,
            ..GcodeConfig::default()
        };
        assert_eq!(
            check(&profile(), &config, &facts()),
            Err(ContinueBlocker::RelativeCoordinates)
        );
    }

    #[test]
    fn blocks_multi_source_gcode_jobs() {
        let config = GcodeConfig {
            gcode_sources: vec![
                beambench_core::GcodeLaserSource {
                    id: "diode_450nm".to_string(),
                    name: "450 nm Blue Diode".to_string(),
                    wavelength_nm: 450,
                    kind: beambench_core::GcodeSourceKind::Diode,
                    select_gcode: "M500 D12".to_string(),
                    visible_for_framing: true,
                    power_scale_max: None,
                },
                beambench_core::GcodeLaserSource {
                    id: "ir_1030nm".to_string(),
                    name: "1030 nm Infrared".to_string(),
                    wavelength_nm: 1030,
                    kind: beambench_core::GcodeSourceKind::Infrared,
                    select_gcode: "M500 D11".to_string(),
                    visible_for_framing: false,
                    power_scale_max: None,
                },
            ],
            ..GcodeConfig::default()
        };
        assert_eq!(
            check(&profile(), &config, &facts()),
            Err(ContinueBlocker::JobContent)
        );
    }

    #[test]
    fn blocks_custom_gcode_moves() {
        let prefix = GcodeConfig {
            gcode_prefix: "G0 X0 Y0".to_string(),
            ..GcodeConfig::default()
        };
        let suffix = GcodeConfig {
            gcode_suffix: "M5\nG28".to_string(),
            ..GcodeConfig::default()
        };
        let on = GcodeConfig {
            air_assist_on_gcode: "G91".to_string(),
            ..GcodeConfig::default()
        };
        let off = GcodeConfig {
            air_assist_off_gcode: "$H".to_string(),
            ..GcodeConfig::default()
        };
        for config in [prefix, suffix, on, off] {
            assert_eq!(
                check(&profile(), &config, &facts()),
                Err(ContinueBlocker::CustomGcodeMoves)
            );
        }
        let harmless = GcodeConfig {
            gcode_prefix: "M8".to_string(),
            air_assist_on_gcode: "M7".to_string(),
            air_assist_off_gcode: "M9".to_string(),
            ..GcodeConfig::default()
        };
        assert_eq!(check(&profile(), &harmless, &facts()), Ok(()));
    }

    #[test]
    fn check_order_is_stable() {
        let f = EligibilityFacts {
            is_grbl: false,
            controller_homing_on: false,
            coordinates_valid: false,
        };
        assert_eq!(
            check(&profile(), &GcodeConfig::default(), &f),
            Err(ContinueBlocker::NotGrbl)
        );
    }

    #[test]
    fn custom_gcode_word_matching() {
        for ok in [
            "G4 P0.5",
            "M8",
            "M7",
            "M9",
            "(G0 note)",
            "; G1 comment",
            "M3 S0",
            "",
            "G40",
            "G17",
            "G21 G90",
            "G4P0.5",
            "G530",
            "G43",
            "G49",
            "G80",
            "M30",
            "$100=80",
            "(a) M8",
            "M8 (G1 X1) ; G0",
        ] {
            assert!(!custom_gcode_moves(ok), "should allow {ok:?}");
        }
        for bad in [
            "G00 X0",
            "g92 x0",
            "$H",
            "G54",
            "G0X10",
            "g1",
            "G2",
            "G03",
            "G28",
            "G30",
            "G38.2",
            "G53",
            "G59",
            "G91",
            "G92.1",
            "G10 L2",
            "$J=X1",
            "M8\nG1 X1",
            "M8 (x) G0",
            "$h",
            "$HX",
            "$J=G91X1",
            "G 1",
            "G 1 X5",
            "G 0",
            "G 91",
            "g\t9 2",
            "(a (b) G0)",
            "(G0 X1",
            "M8 (note (nested) note)",
            "M8\n(open",
            "G#1",
            "G",
            "G0\u{e9}",
        ] {
            assert!(custom_gcode_moves(bad), "should refuse {bad:?}");
        }
    }
}
