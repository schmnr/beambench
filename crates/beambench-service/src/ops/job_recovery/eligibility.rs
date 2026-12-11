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
    if config.z_moves_enabled || !config.z_offset_cut_entry_ids.is_empty() {
        return Err(ContinueBlocker::ZMoves);
    }
    if config.use_relative_coords {
        return Err(ContinueBlocker::RelativeCoordinates);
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

/// Remove `(...)` and `;` comments from one line of G-code.
fn strip_comments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut depth = 0usize;
    for ch in line.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => break,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

/// G numbers that move the machine, change the coordinate frame, or switch
/// positioning mode, which would break a replay from the middle of a file.
fn forbidden_g_number(number: u32) -> bool {
    matches!(number, 0..=3 | 10 | 28 | 30 | 38 | 53..=59 | 91 | 92)
}

/// True when a block of custom G-code could move the machine or change where
/// the machine thinks it is. Matching ignores case and comments and works on
/// run-together words such as `G0X10`.
pub fn custom_gcode_moves(block: &str) -> bool {
    for line in block.lines() {
        let line = strip_comments(line);
        for token in line.split_whitespace() {
            if let Some(rest) = token.strip_prefix('$') {
                // `$H` homing and `$J` jogging; settings like `$100=80` are fine.
                if matches!(rest.chars().next(), Some('H' | 'h' | 'J' | 'j')) {
                    return true;
                }
                continue;
            }
            let mut chars = token.char_indices().peekable();
            while let Some((start, ch)) = chars.next() {
                if !ch.is_ascii_alphabetic() {
                    continue;
                }
                let digits_start = start + ch.len_utf8();
                let mut end = digits_start;
                while let Some(&(i, next)) = chars.peek() {
                    if next.is_ascii_digit() {
                        end = i + 1;
                        chars.next();
                    } else {
                        break;
                    }
                }
                if ch.eq_ignore_ascii_case(&'g')
                    && let Ok(number) = token[digits_start..end].parse::<u32>()
                    && forbidden_g_number(number)
                {
                    return true;
                }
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
        ] {
            assert!(custom_gcode_moves(bad), "should refuse {bad:?}");
        }
    }
}
