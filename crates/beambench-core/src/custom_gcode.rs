//! Custom G-Code Dialect (Safe Template Mode) schema and fail-closed validator.
//!
//! Lets owners of uncommon G-code controllers customize G-code output templates
//! safely with a mandatory `laser_off` command, strict placeholder allowlisting,
//! Export-Only default behavior, and explicit opt-in synchronous live streaming.

use serde::{Deserialize, Serialize};

/// Allowlisted template placeholder names (without surrounding braces).
pub const ALLOWED_CUSTOM_GCODE_PLACEHOLDERS: &[&str] =
    &["x", "y", "z", "f", "s", "p_sec", "p_ms", "s_max"];

/// Maximum length in bytes for multi-line header and footer templates.
pub const MAX_HEADER_FOOTER_TEMPLATE_BYTES: usize = 2048;

/// Maximum length in bytes for per-command templates.
pub const MAX_COMMAND_TEMPLATE_BYTES: usize = 256;

/// Base G-code flavor used to seed starter templates for a custom dialect.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomGcodeBaseFlavor {
    #[default]
    Grbl,
    Marlin,
    Smoothieware,
}

/// Safe template-based G-code dialect configuration attached to a G-code
/// machine profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomGcodeDialect {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub base_flavor: CustomGcodeBaseFlavor,
    #[serde(default)]
    pub job_header: String,
    #[serde(default)]
    pub job_footer: String,
    #[serde(default)]
    pub laser_on: String,
    #[serde(default)]
    pub laser_off: String,
    #[serde(default)]
    pub rapid_move: String,
    #[serde(default)]
    pub linear_move: String,
    #[serde(default)]
    pub dwell: String,
    #[serde(default)]
    pub air_on: String,
    #[serde(default)]
    pub air_off: String,
    /// Defaults to `false` (Export-Only mode). Must be explicitly opted in to
    /// stream custom-dialect G-code directly to a connected controller.
    #[serde(default)]
    pub allow_live_streaming: bool,
}

impl Default for CustomGcodeDialect {
    fn default() -> Self {
        Self::preset_for_flavor(CustomGcodeBaseFlavor::Grbl)
    }
}

impl CustomGcodeDialect {
    /// Return a validated starter dialect seeded for the given base flavor.
    /// Always starts with `enabled = false` and `allow_live_streaming = false`
    /// (Export-Only default).
    pub fn preset_for_flavor(flavor: CustomGcodeBaseFlavor) -> Self {
        match flavor {
            CustomGcodeBaseFlavor::Grbl => Self {
                enabled: false,
                base_flavor: flavor,
                job_header: "G90\nG21\nM5".to_string(),
                job_footer: "M5".to_string(),
                laser_on: "M4 S{s}".to_string(),
                laser_off: "M5".to_string(),
                rapid_move: "G0 X{x} Y{y}".to_string(),
                linear_move: "G1 X{x} Y{y} S{s} F{f}".to_string(),
                dwell: "G4 P{p_sec}".to_string(),
                air_on: "M8".to_string(),
                air_off: "M9".to_string(),
                allow_live_streaming: false,
            },
            CustomGcodeBaseFlavor::Marlin => Self {
                enabled: false,
                base_flavor: flavor,
                job_header: "G90\nG21\nM5".to_string(),
                job_footer: "M5\nM400".to_string(),
                laser_on: "M3 S{s}".to_string(),
                laser_off: "M5".to_string(),
                rapid_move: "G0 X{x} Y{y}".to_string(),
                linear_move: "G1 X{x} Y{y} S{s} F{f}".to_string(),
                dwell: "G4 P{p_ms}".to_string(),
                air_on: "M8".to_string(),
                air_off: "M9".to_string(),
                allow_live_streaming: false,
            },
            CustomGcodeBaseFlavor::Smoothieware => Self {
                enabled: false,
                base_flavor: flavor,
                job_header: "G90\nG21\nM5".to_string(),
                job_footer: "M5\nM400".to_string(),
                laser_on: "M3".to_string(),
                laser_off: "M5".to_string(),
                rapid_move: "G0 X{x} Y{y}".to_string(),
                linear_move: "G1 X{x} Y{y} S{s} F{f}".to_string(),
                dwell: "G4 P{p_sec}".to_string(),
                air_on: "M8".to_string(),
                air_off: "M9".to_string(),
                allow_live_streaming: false,
            },
        }
    }

    /// Check only structural safety invariants (control characters and length
    /// caps), even when the dialect is disabled.
    pub fn validate_structural_safety(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        for (field, value, max_bytes) in self.template_fields() {
            check_control_chars_and_length(field, value, max_bytes, &mut errors);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Return all validation errors for this custom G-code dialect.
    ///
    /// Fail-closed rules:
    /// - `laser_off`, `rapid_move`, and `linear_move` must be non-empty.
    /// - `rapid_move` and `linear_move` must include both `{x}` and `{y}`.
    /// - Every `{placeholder}` across all template fields must belong to
    ///   [`ALLOWED_CUSTOM_GCODE_PLACEHOLDERS`] and braces must be balanced.
    /// - Control characters (`\0`, `\r`, ESC, etc.; anything `char::is_control()`
    ///   other than `\n`) are rejected, and template lengths are capped.
    pub fn validation_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();

        if !self.laser_off.lines().any(|line| {
            let mut comment = false;
            for ch in line.chars() {
                match ch {
                    '(' => comment = true,
                    ')' => comment = false,
                    ';' if !comment => break,
                    _ if !comment && ch.is_ascii_alphabetic() => return true,
                    _ => {}
                }
            }
            false
        }) {
            errors.push("laser_off template is mandatory and cannot be empty".to_string());
        }
        if self.rapid_move.trim().is_empty() {
            errors.push("rapid_move template cannot be empty".to_string());
        }
        if self.linear_move.trim().is_empty() {
            errors.push("linear_move template cannot be empty".to_string());
        }

        for (field, value, max_bytes) in self.template_fields() {
            check_control_chars_and_length(field, value, max_bytes, &mut errors);
            check_placeholders(field, value, &mut errors);
        }

        if !self.rapid_move.trim().is_empty()
            && (!self.rapid_move.contains("{x}") || !self.rapid_move.contains("{y}"))
        {
            errors.push("rapid_move template must contain both {x} and {y}".to_string());
        }
        if !self.linear_move.trim().is_empty()
            && (!self.linear_move.contains("{x}") || !self.linear_move.contains("{y}"))
        {
            errors.push("linear_move template must contain both {x} and {y}".to_string());
        }

        errors
    }

    /// Strict fail-closed validation of all dialect templates.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let errors = self.validation_errors();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn template_fields(&self) -> [(&'static str, &str, usize); 9] {
        [
            (
                "job_header",
                &self.job_header,
                MAX_HEADER_FOOTER_TEMPLATE_BYTES,
            ),
            (
                "job_footer",
                &self.job_footer,
                MAX_HEADER_FOOTER_TEMPLATE_BYTES,
            ),
            ("laser_on", &self.laser_on, MAX_COMMAND_TEMPLATE_BYTES),
            ("laser_off", &self.laser_off, MAX_COMMAND_TEMPLATE_BYTES),
            ("rapid_move", &self.rapid_move, MAX_COMMAND_TEMPLATE_BYTES),
            ("linear_move", &self.linear_move, MAX_COMMAND_TEMPLATE_BYTES),
            ("dwell", &self.dwell, MAX_COMMAND_TEMPLATE_BYTES),
            ("air_on", &self.air_on, MAX_COMMAND_TEMPLATE_BYTES),
            ("air_off", &self.air_off, MAX_COMMAND_TEMPLATE_BYTES),
        ]
    }
}

fn check_control_chars_and_length(
    field: &str,
    value: &str,
    max_bytes: usize,
    errors: &mut Vec<String>,
) {
    if value.len() > max_bytes {
        errors.push(format!(
            "{field} template exceeds maximum length of {max_bytes} bytes"
        ));
    }
    if let Some(bad) = value.chars().find(|ch| ch.is_control() && *ch != '\n') {
        errors.push(format!(
            "{field} template contains forbidden control character U+{:04X}",
            bad as u32
        ));
    }
}

fn check_placeholders(field: &str, value: &str, errors: &mut Vec<String>) {
    let mut chars = value.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '{' => {
                let name_start = idx + 1;
                let mut closed = None;
                for (end_idx, inner) in chars.by_ref() {
                    if inner == '}' {
                        closed = Some(end_idx);
                        break;
                    }
                    if inner == '{' {
                        errors.push(format!(
                            "{field} template contains nested or unclosed '{{' placeholder"
                        ));
                        return;
                    }
                }
                let Some(name_end) = closed else {
                    errors.push(format!(
                        "{field} template contains unclosed '{{' placeholder"
                    ));
                    return;
                };
                let name = &value[name_start..name_end];
                if name.is_empty() {
                    errors.push(format!(
                        "{field} template contains empty '{{}}' placeholder"
                    ));
                } else if !ALLOWED_CUSTOM_GCODE_PLACEHOLDERS.contains(&name) {
                    errors.push(format!(
                        "{field} template contains unknown placeholder '{{{name}}}'"
                    ));
                }
            }
            '}' => {
                errors.push(format!(
                    "{field} template contains unmatched '}}' character"
                ));
                return;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_base_flavor_presets_validate_and_default_to_export_only() {
        for flavor in [
            CustomGcodeBaseFlavor::Grbl,
            CustomGcodeBaseFlavor::Marlin,
            CustomGcodeBaseFlavor::Smoothieware,
        ] {
            let preset = CustomGcodeDialect::preset_for_flavor(flavor);
            assert_eq!(preset.base_flavor, flavor);
            assert!(!preset.enabled);
            assert!(!preset.allow_live_streaming);
            assert!(!preset.laser_off.trim().is_empty());
            assert!(
                preset.validate().is_ok(),
                "preset {flavor:?} failed validation: {:?}",
                preset.validation_errors()
            );
        }
    }

    #[test]
    fn comments_cannot_turn_off_the_laser() {
        for off in [";M5", "(M5) ; off", "(first)\n;M107"] {
            let dialect = CustomGcodeDialect {
                laser_off: off.into(),
                ..Default::default()
            };
            assert!(dialect.validate().is_err());
        }
    }
    #[test]
    fn rejects_empty_mandatory_templates() {
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.laser_off = "   \n ".to_string();
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("laser_off")));

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.rapid_move.clear();
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("rapid_move")));

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.linear_move = "  ".to_string();
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("linear_move")));
    }

    #[test]
    fn rejects_missing_xy_placeholders_in_motion_templates() {
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.rapid_move = "G0 X{x}".to_string();
        dialect.linear_move = "G1 Y{y} S{s} F{f}".to_string();
        let errs = dialect.validate().unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("rapid_move") && e.contains("{x}"))
        );
        assert!(
            errs.iter()
                .any(|e| e.contains("linear_move") && e.contains("{x}"))
        );
    }

    #[test]
    fn rejects_unknown_or_malformed_placeholders() {
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.laser_on = "M3 S{power}".to_string();
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("{power}")));

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.dwell = "G4 P{p_sec".to_string();
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("unclosed")));

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.job_footer = "M5 }".to_string();
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("unmatched")));
    }

    #[test]
    fn accepts_all_allowlisted_placeholders() {
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.job_header = "; max={s_max}\nG90\nG21".to_string();
        dialect.rapid_move = "G0 X{x} Y{y} Z{z}".to_string();
        dialect.linear_move = "G1 X{x} Y{y} Z{z} S{s} F{f}".to_string();
        dialect.dwell = "G4 P{p_sec} ; {p_ms}ms".to_string();
        assert!(dialect.validate().is_ok());
    }

    #[test]
    fn rejects_control_characters_and_oversized_templates() {
        for bad in ["M5\0", "M5\r", "M5\x1b", "M5\t"] {
            let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
            dialect.laser_off = bad.to_string();
            let errs = dialect.validate().unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("control character")),
                "expected control character error for {bad:?}, got {errs:?}"
            );
        }

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.laser_on = "M".repeat(MAX_COMMAND_TEMPLATE_BYTES + 1);
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("maximum length")));

        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Grbl);
        dialect.job_header = "G".repeat(MAX_HEADER_FOOTER_TEMPLATE_BYTES + 1);
        let errs = dialect.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("maximum length")));
    }

    #[test]
    fn serde_roundtrip_preserves_all_fields() {
        let mut dialect = CustomGcodeDialect::preset_for_flavor(CustomGcodeBaseFlavor::Marlin);
        dialect.enabled = true;
        dialect.laser_off = "M107".to_string();
        dialect.allow_live_streaming = true;
        let json = serde_json::to_string(&dialect).unwrap();
        let restored: CustomGcodeDialect = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, dialect);
    }
}
