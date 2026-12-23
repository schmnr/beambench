//! Read-only, fail-closed importers for EZCad2 (`markcfg7` / `markcfg0`) and
//! SeaCAD (`BslCAD.cfg`) INI-style galvo configuration files.
//!
//! No machine settings or application state are modified during parsing.
//! Referenced `.cor` files are never loaded or copied automatically; only the
//! sanitized filename is returned in the review report so the user can choose
//! the local `.cor` file explicitly.
//!
//! EZCad2 `markcfg` key mappings reference MIT-licensed PiLight
//! (`crates/core/src/jcz.rs`, commit `1aed62f`), hardened with strict file
//! size bounds, fail-closed numeric validation, timing/source extraction, and
//! SeaCAD `BslCAD.cfg` key coverage.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::galvo::{GalvoSource, GalvoSourceKind};
use crate::machine_profile::MachineProfile;

/// Maximum raw config file size accepted by the importer (512 KiB).
pub const MAX_GALVO_CFG_BYTES: usize = 512 * 1024;

/// Sanity bounds for imported numeric values.
pub const MIN_FIELD_SIZE_MM: f64 = 10.0;
pub const MAX_FIELD_SIZE_MM: f64 = 1_000.0;
pub const MIN_JUMP_SPEED_MM_S: f64 = 10.0;
pub const MAX_JUMP_SPEED_MM_S: f64 = 30_000.0;
pub const MAX_DELAY_US: u32 = 50_000;
pub const MIN_SIGNED_DELAY_US: i32 = -10_000;
pub const MAX_SIGNED_DELAY_US: i32 = 50_000;
pub const MAX_JUMP_DISTANCE_MM: f64 = 1_000.0;
pub const MIN_FREQUENCY_KHZ: f64 = 0.1;
pub const MAX_FREQUENCY_KHZ: f64 = 5_000.0;
pub const MAX_POINTER_OFFSET_MM: f64 = crate::galvo::POINTER_OFFSET_MAX_MM;

/// Standard discrete MOPA pulse widths (ns) populated when an imported config
/// indicates MOPA pulse-width capability and the profile has no widths yet.
pub const DEFAULT_MOPA_PULSE_WIDTHS_NS: [u32; 16] = [
    1, 2, 4, 6, 9, 13, 20, 30, 45, 55, 60, 80, 100, 150, 200, 250,
];

/// Detected INI configuration dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GalvoConfigFormat {
    EzcadMarkcfg,
    SeacadBslcfg,
}

/// Optional timing values extracted from a galvo configuration file.
/// Fields absent in the file remain `None` so existing profile values or
/// defaults are preserved on apply.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportedGalvoTiming {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_speed_mm_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_delay_short_us: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_delay_long_us: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_delay_long_distance_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub laser_on_delay_us: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub laser_off_delay_us: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_end_delay_us: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polygon_delay_us: Option<u32>,
}

impl ImportedGalvoTiming {
    pub fn is_empty(&self) -> bool {
        self.jump_speed_mm_min.is_none()
            && self.jump_delay_short_us.is_none()
            && self.jump_delay_long_us.is_none()
            && self.jump_delay_long_distance_mm.is_none()
            && self.laser_on_delay_us.is_none()
            && self.laser_off_delay_us.is_none()
            && self.mark_end_delay_us.is_none()
            && self.polygon_delay_us.is_none()
    }
}

/// Structured galvo settings parsed from an EZCad2 or SeaCAD configuration file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportedGalvoConfig {
    pub field_width_mm: f64,
    pub field_height_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap_xy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flip_x: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flip_y: Option<bool>,
    pub timing: ImportedGalvoTiming,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_kind: Option<GalvoSourceKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mopa_pulse_width_capable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_khz_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_khz_max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_frequency_khz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer_offset_x_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer_offset_y_mm: Option<f64>,
    /// Sanitized basename of the referenced `.cor` lens correction file, when
    /// enabled in the config. Never contains directory components.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referenced_cor_file: Option<String>,
}

impl Default for ImportedGalvoConfig {
    fn default() -> Self {
        Self {
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            swap_xy: None,
            flip_x: None,
            flip_y: None,
            timing: ImportedGalvoTiming::default(),
            source_kind: None,
            mopa_pulse_width_capable: None,
            frequency_khz_min: None,
            frequency_khz_max: None,
            default_frequency_khz: None,
            pointer_offset_x_mm: None,
            pointer_offset_y_mm: None,
            referenced_cor_file: None,
        }
    }
}

/// One imported value and the INI key it was read from, for pre-apply review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalvoConfigImportedField {
    pub field: String,
    pub source_key: String,
    pub display_value: String,
}

/// Read-only preview/review payload returned before mutating any profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalvoConfigImportReport {
    pub format: GalvoConfigFormat,
    pub file_name: String,
    pub config: ImportedGalvoConfig,
    #[serde(default)]
    pub fields: Vec<GalvoConfigImportedField>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

struct ParsedIni {
    sections: Vec<String>,
    /// Uppercased key -> (original key spelling, raw value string).
    /// First occurrence wins if duplicate keys exist in different sections,
    /// except non-empty values overwrite empty placeholders.
    entries: BTreeMap<String, (String, String)>,
}

fn decode_ini_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("The selected galvo config file is empty.".to_owned());
    }
    if bytes.len() > MAX_GALVO_CFG_BYTES {
        return Err(format!(
            "The selected galvo config file exceeds the maximum allowed size of {} KiB.",
            MAX_GALVO_CFG_BYTES / 1024
        ));
    }
    if bytes.contains(&0) {
        return Err(
            "The selected file appears to be binary rather than an INI text config.".to_owned(),
        );
    }
    let bad_control_count = bytes
        .iter()
        .filter(|&&b| b < 0x09 || (b > 0x0D && b < 0x20))
        .count();
    if bad_control_count > 0 {
        return Err(
            "The selected file contains non-text control characters and cannot be parsed as an INI config."
                .to_owned(),
        );
    }
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    Ok(String::from_utf8_lossy(trimmed).into_owned())
}

fn parse_ini(text: &str) -> Result<ParsedIni, String> {
    let mut sections = Vec::new();
    let mut entries: BTreeMap<String, (String, String)> = BTreeMap::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with(';')
            || line.starts_with('#')
            || line.starts_with("//")
        {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
            let section = line[1..line.len() - 1].trim().to_ascii_uppercase();
            if !section.is_empty() {
                sections.push(section);
            }
            continue;
        }
        if let Some((raw_key, raw_val)) = line.split_once('=') {
            let key_clean = raw_key.trim();
            if key_clean.is_empty() {
                continue;
            }
            let val_clean = raw_val.trim();
            let upper_key = key_clean.to_ascii_uppercase();
            entries
                .entry(upper_key)
                .and_modify(|existing| {
                    if existing.1.is_empty() && !val_clean.is_empty() {
                        *existing = (key_clean.to_owned(), val_clean.to_owned());
                    }
                })
                .or_insert_with(|| (key_clean.to_owned(), val_clean.to_owned()));
        }
    }

    if entries.is_empty() {
        return Err(
            "No INI key=value settings were found in the selected galvo config file.".to_owned(),
        );
    }

    Ok(ParsedIni { sections, entries })
}

fn detect_format(ini: &ParsedIni, file_name: &str) -> GalvoConfigFormat {
    let lower_name = file_name.to_ascii_lowercase();
    let has_bsl_section = ini.sections.iter().any(|section| {
        section.contains("BSL") || section.contains("SEACAD") || section.contains("CARD_")
    });
    let has_ezcad_section = ini
        .sections
        .iter()
        .any(|section| section == "LMC_CFG" || section.contains("EZCAD") || section == "MARKCFG");

    if has_bsl_section
        || lower_name.contains("bslcad")
        || lower_name.contains("seacad")
        || lower_name.contains("lmcpar")
        || lower_name.starts_with("bsl")
    {
        return GalvoConfigFormat::SeacadBslcfg;
    }
    if has_ezcad_section || lower_name.starts_with("markcfg") {
        return GalvoConfigFormat::EzcadMarkcfg;
    }
    GalvoConfigFormat::EzcadMarkcfg
}

fn lookup<'a>(ini: &'a ParsedIni, keys: &[&str]) -> Option<(&'a str, &'a str)> {
    for key in keys {
        if let Some((orig, val)) = ini.entries.get(*key)
            && !val.is_empty()
        {
            return Some((orig.as_str(), val.as_str()));
        }
    }
    None
}

fn parse_f64_strict(key: &str, raw: &str) -> Result<f64, String> {
    let parsed = raw
        .parse::<f64>()
        .map_err(|_| format!("Invalid numeric value for `{key}`: `{raw}`."))?;
    if !parsed.is_finite() {
        return Err(format!("Non-finite numeric value for `{key}`: `{raw}`."));
    }
    Ok(parsed)
}

fn parse_bool_flag(key: &str, raw: &str) -> Result<bool, String> {
    match raw.to_ascii_lowercase().as_str() {
        "0" | "false" | "no" | "off" => Ok(false),
        "1" | "true" | "yes" | "on" => Ok(true),
        _ => {
            if let Ok(num) = raw.parse::<f64>()
                && num.is_finite()
            {
                if (num - 0.0).abs() < 1e-9 {
                    return Ok(false);
                }
                if (num - 1.0).abs() < 1e-9 {
                    return Ok(true);
                }
            }
            Err(format!(
                "Invalid boolean flag for `{key}`: `{raw}` (expected 0/1 or false/true)."
            ))
        }
    }
}

fn parse_u32_delay(key: &str, raw: &str) -> Result<u32, String> {
    let val = parse_f64_strict(key, raw)?;
    let rounded = val.round();
    if rounded < 0.0 || rounded > f64::from(MAX_DELAY_US) {
        return Err(format!(
            "`{key}` ({val} µs) is outside the allowed range 0..={MAX_DELAY_US} µs."
        ));
    }
    Ok(rounded as u32)
}

fn parse_i32_delay(key: &str, raw: &str) -> Result<i32, String> {
    let val = parse_f64_strict(key, raw)?;
    let rounded = val.round();
    if rounded < f64::from(MIN_SIGNED_DELAY_US) || rounded > f64::from(MAX_SIGNED_DELAY_US) {
        return Err(format!(
            "`{key}` ({val} µs) is outside the allowed range {MIN_SIGNED_DELAY_US}..={MAX_SIGNED_DELAY_US} µs."
        ));
    }
    Ok(rounded as i32)
}

fn parse_frequency_khz(
    key: &str,
    raw: &str,
    format: GalvoConfigFormat,
    explicit_khz_key: bool,
) -> Result<f64, String> {
    let val = parse_f64_strict(key, raw)?;
    if val <= 0.0 {
        return Err(format!("`{key}` ({val}) must be a positive frequency."));
    }
    let khz = if explicit_khz_key {
        val
    } else if format == GalvoConfigFormat::SeacadBslcfg && val <= 500.0 {
        // SeaCAD configs occasionally store frequencies directly in kHz (e.g. 20..200)
        // while EZCad2/LMC configs store PWM frequencies in Hz (e.g. 1000..4000000).
        val
    } else {
        val / 1000.0
    };
    if !(MIN_FREQUENCY_KHZ..=MAX_FREQUENCY_KHZ).contains(&khz) {
        return Err(format!(
            "`{key}` resolves to {khz:.3} kHz, outside the allowed range {MIN_FREQUENCY_KHZ}..={MAX_FREQUENCY_KHZ} kHz."
        ));
    }
    Ok(khz)
}

fn sanitize_cor_filename(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    let basename = trimmed.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if basename.is_empty()
        || basename == "."
        || basename == ".."
        || basename.contains("..")
        || basename.chars().any(|c| c.is_control())
    {
        return None;
    }
    Some(basename.to_owned())
}

fn parse_source_kind(
    raw: &str,
    warnings: &mut Vec<String>,
) -> (Option<GalvoSourceKind>, Option<bool>) {
    let normalized = raw.trim().to_ascii_uppercase();
    match normalized.as_str() {
        "0" | "CO2" | "CO2_RF" | "RF" => (Some(GalvoSourceKind::Co2), None),
        "1" | "YAG" => {
            warnings.push(
                "Config specifies LASERTYPE=YAG (1); choose the matching laser source manually before connecting."
                    .to_owned(),
            );
            (None, None)
        }
        "2" | "3" | "4" | "FIBER" | "SPI" | "IPG" | "RAYCUS" | "MAX" | "JPT" => {
            (Some(GalvoSourceKind::Fiber), None)
        }
        "MOPA" | "IPG_YLPM" | "YLPM" | "JPT_MOPA" => (Some(GalvoSourceKind::Fiber), Some(true)),
        "5" | "6" | "UV" | "UV_355" => (Some(GalvoSourceKind::Uv), None),
        _ => {
            if normalized.contains("MOPA") || normalized.contains("YLPM") {
                (Some(GalvoSourceKind::Fiber), Some(true))
            } else if normalized.contains("FIBER")
                || normalized.contains("JPT")
                || normalized.contains("RAYCUS")
                || normalized.contains("IPG")
                || normalized.contains("SPI")
            {
                (Some(GalvoSourceKind::Fiber), None)
            } else if normalized.contains("CO2") {
                (Some(GalvoSourceKind::Co2), None)
            } else if normalized.contains("UV") {
                (Some(GalvoSourceKind::Uv), None)
            } else {
                warnings.push(format!(
                    "Unrecognized laser source type `{raw}`; choose the laser source manually."
                ));
                (None, None)
            }
        }
    }
}

fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v.round())
    } else {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn source_kind_label(kind: GalvoSourceKind) -> &'static str {
    match kind {
        GalvoSourceKind::Fiber => "Fiber",
        GalvoSourceKind::Co2 => "CO2",
        GalvoSourceKind::Uv => "UV",
        GalvoSourceKind::Diode => "Diode",
    }
}

/// Parse raw bytes of an EZCad2 (`markcfg7` / `markcfg0`) or SeaCAD
/// (`BslCAD.cfg`) file into a read-only preview report.
pub fn parse_galvo_config_bytes(
    bytes: &[u8],
    file_name: Option<&str>,
) -> Result<GalvoConfigImportReport, String> {
    let text = decode_ini_text(bytes)?;
    let ini = parse_ini(&text)?;
    let display_name = file_name
        .and_then(|name| name.rsplit(['/', '\\']).next())
        .filter(|name| !name.is_empty())
        .unwrap_or("galvo.cfg")
        .to_owned();
    let format = detect_format(&ini, &display_name);

    let mut fields = Vec::new();
    let mut warnings = Vec::new();

    // 1. Field size (required — fail closed if missing or out of bounds)
    let (field_width_mm, field_height_mm) = if let Some((key, val)) =
        lookup(&ini, &["FIELDSIZE", "FIELD_SIZE", "LENSSIZE", "LENS_SIZE"])
    {
        let size = parse_f64_strict(key, val)?;
        if !(MIN_FIELD_SIZE_MM..=MAX_FIELD_SIZE_MM).contains(&size) {
            return Err(format!(
                "`{key}` ({size} mm) is outside the allowed field range {MIN_FIELD_SIZE_MM}..={MAX_FIELD_SIZE_MM} mm."
            ));
        }
        fields.push(GalvoConfigImportedField {
            field: "field_size_mm".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} x {} mm", format_num(size), format_num(size)),
        });
        (size, size)
    } else {
        let w = lookup(
            &ini,
            &[
                "FIELDSIZEX",
                "FIELDWIDTH",
                "FIELD_WIDTH",
                "WORKSPACEWIDTH",
                "WORKAREAWIDTH",
            ],
        );
        let h = lookup(
            &ini,
            &[
                "FIELDSIZEY",
                "FIELDHEIGHT",
                "FIELD_HEIGHT",
                "WORKSPACEHEIGHT",
                "WORKAREAHEIGHT",
            ],
        );
        match (w, h) {
            (Some((wk, wv)), Some((hk, hv))) => {
                let width = parse_f64_strict(wk, wv)?;
                let height = parse_f64_strict(hk, hv)?;
                if !(MIN_FIELD_SIZE_MM..=MAX_FIELD_SIZE_MM).contains(&width)
                    || !(MIN_FIELD_SIZE_MM..=MAX_FIELD_SIZE_MM).contains(&height)
                {
                    return Err(format!(
                        "Field dimensions ({width} x {height} mm) are outside the allowed range {MIN_FIELD_SIZE_MM}..={MAX_FIELD_SIZE_MM} mm."
                    ));
                }
                fields.push(GalvoConfigImportedField {
                    field: "field_size_mm".to_owned(),
                    source_key: format!("{wk} / {hk}"),
                    display_value: format!("{} x {} mm", format_num(width), format_num(height)),
                });
                (width, height)
            }
            _ => {
                return Err(
                    "This file does not look like an EZCad2 markcfg or SeaCAD BslCAD.cfg file (missing FIELDSIZE)."
                        .to_owned(),
                );
            }
        }
    };

    // 2. Axis mapping & negate
    let swap_xy = if let Some((key, val)) = lookup(
        &ini,
        &["GALVOX", "SWAPXY", "SWAP_XY", "EXCHANGEXY", "GALVO2ISX"],
    ) {
        let swapped = parse_bool_flag(key, val)?;
        fields.push(GalvoConfigImportedField {
            field: "swap_xy".to_owned(),
            source_key: key.to_owned(),
            display_value: if swapped { "true" } else { "false" }.to_owned(),
        });
        Some(swapped)
    } else {
        None
    };

    let flip_x = if let Some((key, val)) = lookup(
        &ini,
        &[
            "GALVONEGATE0",
            "GALVO1NEGATE",
            "GALVO1_NEGATE",
            "XNEGATE",
            "FLIPX",
            "FLIP_X",
            "REVERSEX",
            "REVERSE_X",
            "INVERTX",
        ],
    ) {
        let flipped = parse_bool_flag(key, val)?;
        fields.push(GalvoConfigImportedField {
            field: "flip_x".to_owned(),
            source_key: key.to_owned(),
            display_value: if flipped { "true" } else { "false" }.to_owned(),
        });
        Some(flipped)
    } else {
        None
    };

    let flip_y = if let Some((key, val)) = lookup(
        &ini,
        &[
            "GALVONEGATE1",
            "GALVO2NEGATE",
            "GALVO2_NEGATE",
            "YNEGATE",
            "FLIPY",
            "FLIP_Y",
            "REVERSEY",
            "REVERSE_Y",
            "INVERTY",
        ],
    ) {
        let flipped = parse_bool_flag(key, val)?;
        fields.push(GalvoConfigImportedField {
            field: "flip_y".to_owned(),
            source_key: key.to_owned(),
            display_value: if flipped { "true" } else { "false" }.to_owned(),
        });
        Some(flipped)
    } else {
        None
    };

    // 3. Timing delays & jump speed
    let mut timing = ImportedGalvoTiming::default();

    if let Some((key, val)) = lookup(
        &ini,
        &[
            "JUMPSPEED",
            "JUMP_SPEED",
            "DEFAULTJUMPSPEED",
            "MAXJUMPSPEED",
        ],
    ) {
        let speed_mm_s = parse_f64_strict(key, val)?;
        if !(MIN_JUMP_SPEED_MM_S..=MAX_JUMP_SPEED_MM_S).contains(&speed_mm_s) {
            return Err(format!(
                "`{key}` ({speed_mm_s} mm/s) is outside the allowed range {MIN_JUMP_SPEED_MM_S}..={MAX_JUMP_SPEED_MM_S} mm/s."
            ));
        }
        let speed_mm_min = speed_mm_s * 60.0;
        timing.jump_speed_mm_min = Some(speed_mm_min);
        fields.push(GalvoConfigImportedField {
            field: "timing.jump_speed_mm_min".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} mm/s", format_num(speed_mm_s)),
        });
    }

    if let Some((key, val)) = lookup(
        &ini,
        &[
            "MINJUMPDELAY",
            "JUMPMINDELAY",
            "JUMP_DELAY_MIN",
            "JUMPDELAYSHORT",
            "JUMPPOSTDELAYMIN",
        ],
    ) {
        let delay = parse_u32_delay(key, val)?;
        timing.jump_delay_short_us = Some(delay);
        fields.push(GalvoConfigImportedField {
            field: "timing.jump_delay_short_us".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{delay} µs"),
        });
    }

    if let Some((key, val)) = lookup(
        &ini,
        &[
            "MAXJUMPDELAY",
            "JUMPMAXDELAY",
            "JUMP_DELAY_MAX",
            "JUMPDELAYLONG",
            "JUMPPOSTDELAY",
            "JUMPDELAY",
        ],
    ) {
        let delay = parse_u32_delay(key, val)?;
        timing.jump_delay_long_us = Some(delay);
        fields.push(GalvoConfigImportedField {
            field: "timing.jump_delay_long_us".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{delay} µs"),
        });
    }

    if let (Some(short), Some(long)) = (timing.jump_delay_short_us, timing.jump_delay_long_us)
        && short > long
    {
        return Err(format!(
            "Short jump delay ({short} µs) cannot exceed long jump delay ({long} µs)."
        ));
    }

    if let Some((key, val)) = lookup(
        &ini,
        &[
            "JUMPLENGTHLIMIT",
            "JUMPDISTANCELIMIT",
            "JUMPLIMIT",
            "JUMP_LENGTH_LIMIT",
            "JUMP_DISTANCE_LIMIT",
        ],
    ) {
        let dist = parse_f64_strict(key, val)?;
        if !(0.0..=MAX_JUMP_DISTANCE_MM).contains(&dist) {
            return Err(format!(
                "`{key}` ({dist} mm) is outside the allowed range 0..={MAX_JUMP_DISTANCE_MM} mm."
            ));
        }
        timing.jump_delay_long_distance_mm = Some(dist);
        fields.push(GalvoConfigImportedField {
            field: "timing.jump_delay_long_distance_mm".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} mm", format_num(dist)),
        });
    }

    if let Some((key, val)) = lookup(
        &ini,
        &["LASERONDELAY", "ONTC", "LASER_ON_DELAY", "LASERONTC"],
    ) {
        let delay = parse_i32_delay(key, val)?;
        timing.laser_on_delay_us = Some(delay);
        fields.push(GalvoConfigImportedField {
            field: "timing.laser_on_delay_us".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{delay} µs"),
        });
    }

    if let Some((key, val)) = lookup(
        &ini,
        &["LASEROFFDELAY", "OFFTC", "LASER_OFF_DELAY", "LASEROFFTC"],
    ) {
        let delay = parse_u32_delay(key, val)?;
        timing.laser_off_delay_us = Some(delay);
        fields.push(GalvoConfigImportedField {
            field: "timing.laser_off_delay_us".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{delay} µs"),
        });
    }

    if let Some((key, val)) = lookup(
        &ini,
        &[
            "ENDTC",
            "ENDDELAY",
            "MARKENDDELAY",
            "END_DELAY",
            "MARK_END_DELAY",
        ],
    ) {
        let signed_delay = parse_i32_delay(key, val)?;
        let delay = if signed_delay < 0 {
            warnings.push(format!(
                "`{key}` was negative ({signed_delay} µs) and was clamped to 0 µs."
            ));
            0
        } else {
            signed_delay as u32
        };
        timing.mark_end_delay_us = Some(delay);
        fields.push(GalvoConfigImportedField {
            field: "timing.mark_end_delay_us".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{delay} µs"),
        });
    }

    if let Some((key, val)) = lookup(
        &ini,
        &["POLYTC", "POLYGONDELAY", "POLYGON_DELAY", "CORNERDELAY"],
    ) {
        let delay = parse_u32_delay(key, val)?;
        timing.polygon_delay_us = Some(delay);
        fields.push(GalvoConfigImportedField {
            field: "timing.polygon_delay_us".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{delay} µs"),
        });
    }

    // 4. Source kind, MOPA pulse-width capability, and frequency limits
    let mut source_kind: Option<GalvoSourceKind> = None;
    let mut mopa_pulse_width_capable: Option<bool> = None;

    if let Some((key, val)) = lookup(&ini, &["LASERTYPE", "LASER_TYPE"]) {
        let (parsed_kind, implied_mopa) = parse_source_kind(val, &mut warnings);
        if let Some(kind) = parsed_kind {
            source_kind = Some(kind);
            fields.push(GalvoConfigImportedField {
                field: "source_kind".to_owned(),
                source_key: key.to_owned(),
                display_value: source_kind_label(kind).to_owned(),
            });
        }
        if implied_mopa.is_some() {
            mopa_pulse_width_capable = implied_mopa;
        }
    }

    if let Some((key, val)) = lookup(
        &ini,
        &[
            "ENABLEMOPA",
            "ENMOPA",
            "ENABLEQPULSE",
            "ENABLEPULSEWIDTH",
            "ENABLE_MOPA",
            "ENABLE_QPULSE",
            "QPULSE",
            "MOPA",
        ],
    ) {
        let mopa = parse_bool_flag(key, val)?;
        mopa_pulse_width_capable = Some(mopa);
        fields.push(GalvoConfigImportedField {
            field: "mopa_pulse_width_capable".to_owned(),
            source_key: key.to_owned(),
            display_value: if mopa { "true" } else { "false" }.to_owned(),
        });
    } else if let Some((key, val)) = lookup(
        &ini,
        &["FIBERLASERTYPE", "FIBERTYPE", "FIBER_TYPE", "FIBERBRAND"],
    ) {
        let upper = val.to_ascii_uppercase();
        if upper.contains("MOPA") || upper.contains("YLPM") {
            mopa_pulse_width_capable = Some(true);
            fields.push(GalvoConfigImportedField {
                field: "mopa_pulse_width_capable".to_owned(),
                source_key: key.to_owned(),
                display_value: "true".to_owned(),
            });
            if source_kind.is_none() {
                source_kind = Some(GalvoSourceKind::Fiber);
                fields.push(GalvoConfigImportedField {
                    field: "source_kind".to_owned(),
                    source_key: key.to_owned(),
                    display_value: "Fiber".to_owned(),
                });
            }
        }
    }

    if mopa_pulse_width_capable == Some(true)
        && source_kind.is_some_and(|kind| kind != GalvoSourceKind::Fiber)
    {
        warnings.push(
            "MOPA pulse-width capability only applies to fiber sources and will be ignored for the detected source type."
                .to_owned(),
        );
        mopa_pulse_width_capable = Some(false);
    }

    let frequency_khz_min =
        if let Some((key, val)) = lookup(&ini, &["MINFREQKHZ", "MIN_FREQ_KHZ", "FMINPWMFREQ"]) {
            let khz = parse_frequency_khz(key, val, format, true)?;
            fields.push(GalvoConfigImportedField {
                field: "frequency_khz_min".to_owned(),
                source_key: key.to_owned(),
                display_value: format!("{} kHz", format_num(khz)),
            });
            Some(khz)
        } else if let Some((key, val)) =
            lookup(&ini, &["MINPWMFREQ", "MINFREQ", "MIN_FREQ", "MINFREQUENCY"])
        {
            let khz = parse_frequency_khz(key, val, format, false)?;
            fields.push(GalvoConfigImportedField {
                field: "frequency_khz_min".to_owned(),
                source_key: key.to_owned(),
                display_value: format!("{} kHz", format_num(khz)),
            });
            Some(khz)
        } else {
            None
        };

    let frequency_khz_max =
        if let Some((key, val)) = lookup(&ini, &["MAXFREQKHZ", "MAX_FREQ_KHZ", "FMAXPWMFREQ"]) {
            let khz = parse_frequency_khz(key, val, format, true)?;
            fields.push(GalvoConfigImportedField {
                field: "frequency_khz_max".to_owned(),
                source_key: key.to_owned(),
                display_value: format!("{} kHz", format_num(khz)),
            });
            Some(khz)
        } else if let Some((key, val)) =
            lookup(&ini, &["MAXPWMFREQ", "MAXFREQ", "MAX_FREQ", "MAXFREQUENCY"])
        {
            let khz = parse_frequency_khz(key, val, format, false)?;
            fields.push(GalvoConfigImportedField {
                field: "frequency_khz_max".to_owned(),
                source_key: key.to_owned(),
                display_value: format!("{} kHz", format_num(khz)),
            });
            Some(khz)
        } else {
            None
        };

    if let (Some(min_khz), Some(max_khz)) = (frequency_khz_min, frequency_khz_max)
        && min_khz > max_khz
    {
        return Err(format!(
            "Minimum frequency ({min_khz} kHz) cannot exceed maximum frequency ({max_khz} kHz)."
        ));
    }

    let default_frequency_khz = if let Some((key, val)) =
        lookup(&ini, &["DEFAULTFREQKHZ", "DEFAULT_FREQ_KHZ"])
    {
        let khz = parse_frequency_khz(key, val, format, true)?;
        fields.push(GalvoConfigImportedField {
            field: "default_frequency_khz".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} kHz", format_num(khz)),
        });
        Some(khz)
    } else if let Some((key, val)) = lookup(&ini, &["DEFAULTFREQ", "DEFAULTPWMFREQ", "PWMFREQ"]) {
        let khz = parse_frequency_khz(key, val, format, false)?;
        fields.push(GalvoConfigImportedField {
            field: "default_frequency_khz".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} kHz", format_num(khz)),
        });
        Some(khz)
    } else {
        None
    };

    // 5. Red-dot pointer offset
    let pointer_offset_x_mm = if let Some((key, val)) = lookup(
        &ini,
        &[
            "REDLIGHTOFFSETX",
            "RED_OFFSET_X",
            "REDOFFSETX",
            "POINTEROFFSETX",
            "REDLIGHT_OFFSET_X",
        ],
    ) {
        let mm = parse_f64_strict(key, val)?;
        if !(-MAX_POINTER_OFFSET_MM..=MAX_POINTER_OFFSET_MM).contains(&mm) {
            return Err(format!(
                "`{key}` ({mm} mm) is outside the allowed pointer offset range ±{MAX_POINTER_OFFSET_MM} mm."
            ));
        }
        fields.push(GalvoConfigImportedField {
            field: "pointer_offset_x_mm".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} mm", format_num(mm)),
        });
        Some(mm)
    } else {
        None
    };

    let pointer_offset_y_mm = if let Some((key, val)) = lookup(
        &ini,
        &[
            "REDLIGHTOFFSETY",
            "RED_OFFSET_Y",
            "REDOFFSETY",
            "POINTEROFFSETY",
            "REDLIGHT_OFFSET_Y",
        ],
    ) {
        let mm = parse_f64_strict(key, val)?;
        if !(-MAX_POINTER_OFFSET_MM..=MAX_POINTER_OFFSET_MM).contains(&mm) {
            return Err(format!(
                "`{key}` ({mm} mm) is outside the allowed pointer offset range ±{MAX_POINTER_OFFSET_MM} mm."
            ));
        }
        fields.push(GalvoConfigImportedField {
            field: "pointer_offset_y_mm".to_owned(),
            source_key: key.to_owned(),
            display_value: format!("{} mm", format_num(mm)),
        });
        Some(mm)
    } else {
        None
    };

    // 6. Referenced `.cor` filename (sanitized basename only — never auto-loaded)
    let cor_enabled = match lookup(&ini, &["ENABLECORFILE", "USECORFILE", "ENABLE_COR_FILE"]) {
        Some((key, val)) => Some(parse_bool_flag(key, val)?),
        None => None,
    };

    let referenced_cor_file = if cor_enabled == Some(false) {
        None
    } else if let Some((key, val)) = lookup(
        &ini,
        &[
            "CORFILE",
            "COR_FILE",
            "CORRECTIONFILE",
            "CORRECTION_FILE",
            "LENSFILE",
            "CALFILE",
        ],
    ) {
        match sanitize_cor_filename(val) {
            Some(name) => {
                if !name.to_ascii_lowercase().ends_with(".cor") {
                    warnings.push(format!(
                        "Referenced correction file `{name}` does not have a `.cor` extension."
                    ));
                }
                fields.push(GalvoConfigImportedField {
                    field: "referenced_cor_file".to_owned(),
                    source_key: key.to_owned(),
                    display_value: name.clone(),
                });
                Some(name)
            }
            None => {
                warnings.push(format!(
                    "`{key}` did not contain a valid correction filename and was ignored."
                ));
                None
            }
        }
    } else {
        None
    };

    if source_kind.is_none() {
        warnings.push(
            "Laser source type was not specified in this config; verify your Fiber, CO2, or UV source selection."
                .to_owned(),
        );
    }

    let config = ImportedGalvoConfig {
        field_width_mm,
        field_height_mm,
        swap_xy,
        flip_x,
        flip_y,
        timing,
        source_kind,
        mopa_pulse_width_capable,
        frequency_khz_min,
        frequency_khz_max,
        default_frequency_khz,
        pointer_offset_x_mm,
        pointer_offset_y_mm,
        referenced_cor_file,
    };

    validate_imported_galvo_config(&config)?;

    Ok(GalvoConfigImportReport {
        format,
        file_name: display_name,
        config,
        fields,
        warnings,
    })
}

/// Fail-closed validation of an [`ImportedGalvoConfig`] before applying it to a profile.
pub fn validate_imported_galvo_config(config: &ImportedGalvoConfig) -> Result<(), String> {
    if !(config.field_width_mm.is_finite()
        && (MIN_FIELD_SIZE_MM..=MAX_FIELD_SIZE_MM).contains(&config.field_width_mm))
    {
        return Err(format!(
            "Field width must be between {MIN_FIELD_SIZE_MM} and {MAX_FIELD_SIZE_MM} mm."
        ));
    }
    if !(config.field_height_mm.is_finite()
        && (MIN_FIELD_SIZE_MM..=MAX_FIELD_SIZE_MM).contains(&config.field_height_mm))
    {
        return Err(format!(
            "Field height must be between {MIN_FIELD_SIZE_MM} and {MAX_FIELD_SIZE_MM} mm."
        ));
    }
    if let Some(speed) = config.timing.jump_speed_mm_min {
        let min_mm_min = MIN_JUMP_SPEED_MM_S * 60.0;
        let max_mm_min = MAX_JUMP_SPEED_MM_S * 60.0;
        if !(speed.is_finite() && (min_mm_min..=max_mm_min).contains(&speed)) {
            return Err("Imported jump speed is outside the allowed range.".to_owned());
        }
    }
    if let Some(short) = config.timing.jump_delay_short_us
        && short > MAX_DELAY_US
    {
        return Err("Imported short jump delay is outside the allowed range.".to_owned());
    }
    if let Some(long) = config.timing.jump_delay_long_us
        && long > MAX_DELAY_US
    {
        return Err("Imported long jump delay is outside the allowed range.".to_owned());
    }
    if let (Some(short), Some(long)) = (
        config.timing.jump_delay_short_us,
        config.timing.jump_delay_long_us,
    ) && short > long
    {
        return Err("Short jump delay cannot exceed long jump delay.".to_owned());
    }
    if let Some(dist) = config.timing.jump_delay_long_distance_mm
        && !(dist.is_finite() && (0.0..=MAX_JUMP_DISTANCE_MM).contains(&dist))
    {
        return Err("Imported jump distance threshold is outside the allowed range.".to_owned());
    }
    if let Some(on_us) = config.timing.laser_on_delay_us
        && !(MIN_SIGNED_DELAY_US..=MAX_SIGNED_DELAY_US).contains(&on_us)
    {
        return Err("Imported laser-on delay is outside the allowed range.".to_owned());
    }
    if let Some(off_us) = config.timing.laser_off_delay_us
        && off_us > MAX_DELAY_US
    {
        return Err("Imported laser-off delay is outside the allowed range.".to_owned());
    }
    if let Some(end_us) = config.timing.mark_end_delay_us
        && end_us > MAX_DELAY_US
    {
        return Err("Imported mark-end delay is outside the allowed range.".to_owned());
    }
    if let Some(poly_us) = config.timing.polygon_delay_us
        && poly_us > MAX_DELAY_US
    {
        return Err("Imported polygon delay is outside the allowed range.".to_owned());
    }
    if let Some(min_khz) = config.frequency_khz_min
        && !(min_khz.is_finite() && (MIN_FREQUENCY_KHZ..=MAX_FREQUENCY_KHZ).contains(&min_khz))
    {
        return Err("Imported minimum frequency is outside the allowed range.".to_owned());
    }
    if let Some(max_khz) = config.frequency_khz_max
        && !(max_khz.is_finite() && (MIN_FREQUENCY_KHZ..=MAX_FREQUENCY_KHZ).contains(&max_khz))
    {
        return Err("Imported maximum frequency is outside the allowed range.".to_owned());
    }
    if let (Some(min_khz), Some(max_khz)) = (config.frequency_khz_min, config.frequency_khz_max)
        && min_khz > max_khz
    {
        return Err("Imported minimum frequency cannot exceed maximum frequency.".to_owned());
    }
    if let Some(default_khz) = config.default_frequency_khz
        && !(default_khz.is_finite()
            && (MIN_FREQUENCY_KHZ..=MAX_FREQUENCY_KHZ).contains(&default_khz))
    {
        return Err("Imported default frequency is outside the allowed range.".to_owned());
    }
    for offset in [config.pointer_offset_x_mm, config.pointer_offset_y_mm]
        .into_iter()
        .flatten()
    {
        if !(offset.is_finite()
            && (-MAX_POINTER_OFFSET_MM..=MAX_POINTER_OFFSET_MM).contains(&offset))
        {
            return Err(format!(
                "Imported pointer offset must be within ±{MAX_POINTER_OFFSET_MM} mm."
            ));
        }
    }
    if let Some(cor_name) = &config.referenced_cor_file
        && sanitize_cor_filename(cor_name).as_deref() != Some(cor_name.as_str())
    {
        return Err(
            "Referenced `.cor` filename must be a plain filename without paths.".to_owned(),
        );
    }
    Ok(())
}

fn default_source_for_kind(kind: GalvoSourceKind) -> GalvoSource {
    match kind {
        GalvoSourceKind::Co2 => GalvoSource {
            name: "CO2".to_owned(),
            kind,
            frequency_khz_min: 1.0,
            frequency_khz_max: 100.0,
            default_frequency_khz: 20.0,
            ..GalvoSource::default()
        },
        GalvoSourceKind::Uv => GalvoSource {
            name: "UV".to_owned(),
            kind,
            frequency_khz_min: 1.0,
            frequency_khz_max: 200.0,
            default_frequency_khz: 30.0,
            ..GalvoSource::default()
        },
        GalvoSourceKind::Diode => GalvoSource {
            name: "Diode".to_owned(),
            kind,
            ..GalvoSource::default()
        },
        GalvoSourceKind::Fiber => GalvoSource {
            name: "Fiber".to_owned(),
            kind,
            ..GalvoSource::default()
        },
    }
}

fn apply_source_overrides(source: &mut GalvoSource, config: &ImportedGalvoConfig) {
    if let Some(min_khz) = config.frequency_khz_min {
        source.frequency_khz_min = min_khz;
        if source.frequency_khz_max < min_khz {
            source.frequency_khz_max = min_khz;
        }
    }
    if let Some(max_khz) = config.frequency_khz_max {
        source.frequency_khz_max = max_khz;
        if source.frequency_khz_min > max_khz {
            source.frequency_khz_min = max_khz;
        }
    }
    if let Some(default_khz) = config.default_frequency_khz {
        source.default_frequency_khz =
            default_khz.clamp(source.frequency_khz_min, source.frequency_khz_max);
    } else {
        source.default_frequency_khz = source
            .default_frequency_khz
            .clamp(source.frequency_khz_min, source.frequency_khz_max);
    }
    if source.kind == GalvoSourceKind::Fiber {
        match config.mopa_pulse_width_capable {
            Some(true) if source.pulse_widths_ns.is_empty() => {
                source.pulse_widths_ns = DEFAULT_MOPA_PULSE_WIDTHS_NS.to_vec();
            }
            Some(false) => {
                source.pulse_widths_ns.clear();
            }
            _ => {}
        }
    }
}

/// Apply validated imported galvo configuration settings onto a machine profile.
///
/// The referenced `.cor` filename is intentionally NOT copied into
/// `galvo.correction_file` because config files store paths from another machine.
pub fn apply_imported_galvo_config_to_profile(
    profile: &mut MachineProfile,
    config: &ImportedGalvoConfig,
) -> Result<(), String> {
    validate_imported_galvo_config(config)?;

    let mut galvo = profile.galvo.clone().unwrap_or_default();

    galvo.field_width_mm = config.field_width_mm;
    galvo.field_height_mm = config.field_height_mm;

    if let Some(swap_xy) = config.swap_xy {
        galvo.swap_xy = swap_xy;
    }
    if let Some(flip_x) = config.flip_x {
        galvo.flip_x = flip_x;
    }
    if let Some(flip_y) = config.flip_y {
        galvo.flip_y = flip_y;
    }

    if let Some(jump_speed) = config.timing.jump_speed_mm_min {
        galvo.timing.jump_speed_mm_min = jump_speed;
    }
    if let Some(short_us) = config.timing.jump_delay_short_us {
        galvo.timing.jump_delay_short_us = short_us;
        if galvo.timing.jump_delay_long_us < short_us && config.timing.jump_delay_long_us.is_none()
        {
            galvo.timing.jump_delay_long_us = short_us;
        }
    }
    if let Some(long_us) = config.timing.jump_delay_long_us {
        galvo.timing.jump_delay_long_us = long_us;
        if galvo.timing.jump_delay_short_us > long_us && config.timing.jump_delay_short_us.is_none()
        {
            galvo.timing.jump_delay_short_us = long_us;
        }
    }
    if let Some(dist_mm) = config.timing.jump_delay_long_distance_mm {
        galvo.timing.jump_delay_long_distance_mm = dist_mm;
    }
    if let Some(on_us) = config.timing.laser_on_delay_us {
        galvo.timing.laser_on_delay_us = on_us;
    }
    if let Some(off_us) = config.timing.laser_off_delay_us {
        galvo.timing.laser_off_delay_us = off_us;
    }
    if let Some(end_us) = config.timing.mark_end_delay_us {
        galvo.timing.mark_end_delay_us = end_us;
    }
    if let Some(poly_us) = config.timing.polygon_delay_us {
        galvo.timing.polygon_delay_us = poly_us;
    }

    if let Some(x_mm) = config.pointer_offset_x_mm {
        galvo.pointer_offset_x_mm = x_mm;
    }
    if let Some(y_mm) = config.pointer_offset_y_mm {
        galvo.pointer_offset_y_mm = y_mm;
    }

    if let Some(kind) = config.source_kind {
        if let Some(existing) = galvo.sources.iter_mut().find(|s| s.kind == kind) {
            apply_source_overrides(existing, config);
        } else if galvo.sources.len() <= 1 {
            let mut source = default_source_for_kind(kind);
            apply_source_overrides(&mut source, config);
            galvo.sources = vec![source];
        } else {
            let mut source = default_source_for_kind(kind);
            source.id = format!("source-{}", galvo.sources.len() + 1);
            apply_source_overrides(&mut source, config);
            galvo.sources.push(source);
        }
    } else if galvo.sources.len() == 1 {
        apply_source_overrides(&mut galvo.sources[0], config);
    }

    galvo.validate().map_err(|e| e.to_string())?;

    if profile.galvo.is_none() {
        profile.frame_continuously = true;
    }
    profile.bed_width_mm = config.field_width_mm;
    profile.bed_height_mm = config.field_height_mm;
    profile.galvo = Some(galvo);

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_ezcad2_markcfg7_mopa_fiber() {
        let cfg = "\
[LMC_CFG]\r\n\
FIELDSIZE=1.650000e+002\r\n\
GALVOX=1\r\n\
GALVONEGATE0=0\r\n\
GALVONEGATE1=1\r\n\
JUMPSPEED=4000\r\n\
MINJUMPDELAY=150\r\n\
MAXJUMPDELAY=450\r\n\
JUMPLENGTHLIMIT=12.5\r\n\
LASERONDELAY=-25\r\n\
LASEROFFDELAY=180\r\n\
ENDTC=300\r\n\
POLYTC=120\r\n\
LASERTYPE=3\r\n\
ENABLEMOPA=1\r\n\
MINPWMFREQ=1000\r\n\
MAXPWMFREQ=4000000\r\n\
REDLIGHTOFFSETX=-1.25\r\n\
REDLIGHTOFFSETY=0.75\r\n\
ENABLECORFILE=1\r\n\
CORFILE=E:\\Factory\\Lens165\\jcz165.cor\r\n";

        let report = parse_galvo_config_bytes(cfg.as_bytes(), Some("markcfg7")).unwrap();
        assert_eq!(report.format, GalvoConfigFormat::EzcadMarkcfg);
        assert_eq!(report.file_name, "markcfg7");
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let c = &report.config;
        assert_eq!(c.field_width_mm, 165.0);
        assert_eq!(c.field_height_mm, 165.0);
        assert_eq!(c.swap_xy, Some(true));
        assert_eq!(c.flip_x, Some(false));
        assert_eq!(c.flip_y, Some(true));
        assert_eq!(c.timing.jump_speed_mm_min, Some(240_000.0));
        assert_eq!(c.timing.jump_delay_short_us, Some(150));
        assert_eq!(c.timing.jump_delay_long_us, Some(450));
        assert_eq!(c.timing.jump_delay_long_distance_mm, Some(12.5));
        assert_eq!(c.timing.laser_on_delay_us, Some(-25));
        assert_eq!(c.timing.laser_off_delay_us, Some(180));
        assert_eq!(c.timing.mark_end_delay_us, Some(300));
        assert_eq!(c.timing.polygon_delay_us, Some(120));
        assert_eq!(c.source_kind, Some(GalvoSourceKind::Fiber));
        assert_eq!(c.mopa_pulse_width_capable, Some(true));
        assert_eq!(c.frequency_khz_min, Some(1.0));
        assert_eq!(c.frequency_khz_max, Some(4000.0));
        assert_eq!(c.pointer_offset_x_mm, Some(-1.25));
        assert_eq!(c.pointer_offset_y_mm, Some(0.75));
        assert_eq!(c.referenced_cor_file.as_deref(), Some("jcz165.cor"));
    }

    #[test]
    fn parses_synthetic_ezcad2_markcfg0_co2_and_uv() {
        let co2_cfg = "\
[LMC_CFG]\n\
FIELDSIZE=110\n\
GALVOX=0\n\
GALVONEGATE0=1\n\
GALVONEGATE1=0\n\
LASERTYPE=0\n\
MINPWMFREQ=1000\n\
MAXPWMFREQ=50000\n\
ENDTC=-300\n";
        let report = parse_galvo_config_bytes(co2_cfg.as_bytes(), Some("markcfg0")).unwrap();
        assert_eq!(report.format, GalvoConfigFormat::EzcadMarkcfg);
        assert_eq!(report.config.source_kind, Some(GalvoSourceKind::Co2));
        assert_eq!(report.config.timing.mark_end_delay_us, Some(0));
        assert_eq!(report.config.frequency_khz_min, Some(1.0));
        assert_eq!(report.config.frequency_khz_max, Some(50.0));
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("clamped to 0 µs")),
            "{:?}",
            report.warnings
        );

        let uv_cfg = "\
[LMC_CFG]\n\
FIELDSIZE=150\n\
LASERTYPE=5\n\
MINPWMFREQ=20000\n\
MAXPWMFREQ=200000\n\
ENABLECORFILE=0\n\
CORFILE=C:\\ignored\\should_not_appear.cor\n";
        let uv_report = parse_galvo_config_bytes(uv_cfg.as_bytes(), Some("markcfg7")).unwrap();
        assert_eq!(uv_report.config.source_kind, Some(GalvoSourceKind::Uv));
        assert_eq!(uv_report.config.frequency_khz_min, Some(20.0));
        assert_eq!(uv_report.config.frequency_khz_max, Some(200.0));
        assert_eq!(uv_report.config.referenced_cor_file, None);
    }

    #[test]
    fn parses_synthetic_seacad_bslcad_cfg() {
        let bsl_cfg = "\
[BSLCAD]\n\
FIELD_WIDTH=175\n\
FIELD_HEIGHT=175\n\
SWAP_XY=0\n\
FLIP_X=1\n\
FLIP_Y=1\n\
JUMP_SPEED=5000\n\
JUMP_DELAY_MIN=50\n\
JUMP_DELAY_MAX=350\n\
JUMP_LENGTH_LIMIT=10\n\
LASER_ON_DELAY=80\n\
LASER_OFF_DELAY=120\n\
MARK_END_DELAY=250\n\
POLYGON_DELAY=90\n\
LASER_TYPE=UV\n\
MINFREQKHZ=20\n\
MAXFREQKHZ=150\n\
RED_OFFSET_X=0.5\n\
RED_OFFSET_Y=-0.25\n\
COR_FILE=D:/SeaCAD/Cal/uv175.cor\n";

        let report = parse_galvo_config_bytes(bsl_cfg.as_bytes(), Some("BslCAD.cfg")).unwrap();
        assert_eq!(report.format, GalvoConfigFormat::SeacadBslcfg);
        assert_eq!(report.file_name, "BslCAD.cfg");
        assert_eq!(report.config.field_width_mm, 175.0);
        assert_eq!(report.config.field_height_mm, 175.0);
        assert_eq!(report.config.swap_xy, Some(false));
        assert_eq!(report.config.flip_x, Some(true));
        assert_eq!(report.config.flip_y, Some(true));
        assert_eq!(report.config.timing.jump_speed_mm_min, Some(300_000.0));
        assert_eq!(report.config.timing.jump_delay_short_us, Some(50));
        assert_eq!(report.config.timing.jump_delay_long_us, Some(350));
        assert_eq!(report.config.timing.jump_delay_long_distance_mm, Some(10.0));
        assert_eq!(report.config.timing.laser_on_delay_us, Some(80));
        assert_eq!(report.config.timing.laser_off_delay_us, Some(120));
        assert_eq!(report.config.timing.mark_end_delay_us, Some(250));
        assert_eq!(report.config.timing.polygon_delay_us, Some(90));
        assert_eq!(report.config.source_kind, Some(GalvoSourceKind::Uv));
        assert_eq!(report.config.frequency_khz_min, Some(20.0));
        assert_eq!(report.config.frequency_khz_max, Some(150.0));
        assert_eq!(report.config.pointer_offset_x_mm, Some(0.5));
        assert_eq!(report.config.pointer_offset_y_mm, Some(-0.25));
        assert_eq!(
            report.config.referenced_cor_file.as_deref(),
            Some("uv175.cor")
        );
    }

    #[test]
    fn fails_closed_on_invalid_or_out_of_bounds_inputs() {
        // Empty
        assert!(parse_galvo_config_bytes(b"", Some("markcfg7")).is_err());

        // Oversized
        let huge = vec![b'A'; MAX_GALVO_CFG_BYTES + 1];
        assert!(parse_galvo_config_bytes(&huge, Some("markcfg7")).is_err());

        // Binary (NUL byte)
        assert!(parse_galvo_config_bytes(b"FIELDSIZE=110\0\x01", Some("markcfg7")).is_err());

        // Missing FIELDSIZE
        assert!(parse_galvo_config_bytes(b"[LMC_CFG]\nGALVOX=1\n", Some("markcfg7")).is_err());

        // Out-of-bounds field size
        assert!(parse_galvo_config_bytes(b"FIELDSIZE=5\n", Some("markcfg7")).is_err());
        assert!(parse_galvo_config_bytes(b"FIELDSIZE=5000\n", Some("markcfg7")).is_err());

        // Out-of-bounds jump speed
        assert!(
            parse_galvo_config_bytes(b"FIELDSIZE=110\nJUMPSPEED=999999\n", Some("markcfg7"))
                .is_err()
        );

        // Short delay > long delay
        assert!(
            parse_galvo_config_bytes(
                b"FIELDSIZE=110\nMINJUMPDELAY=500\nMAXJUMPDELAY=100\n",
                Some("markcfg7")
            )
            .is_err()
        );

        // Min freq > max freq
        assert!(
            parse_galvo_config_bytes(
                b"FIELDSIZE=110\nMINPWMFREQ=100000\nMAXPWMFREQ=20000\n",
                Some("markcfg7")
            )
            .is_err()
        );

        // Pointer offset out of bounds
        assert!(
            parse_galvo_config_bytes(b"FIELDSIZE=110\nREDLIGHTOFFSETX=25.1\n", Some("markcfg7"))
                .is_err()
        );

        // Invalid boolean flag
        assert!(parse_galvo_config_bytes(b"FIELDSIZE=110\nGALVOX=2\n", Some("markcfg7")).is_err());
    }

    #[test]
    fn applies_imported_config_to_profile_without_auto_loading_cor() {
        let cfg = "\
[LMC_CFG]\n\
FIELDSIZE=200\n\
GALVOX=1\n\
GALVONEGATE0=1\n\
GALVONEGATE1=0\n\
JUMPSPEED=3500\n\
MINJUMPDELAY=100\n\
MAXJUMPDELAY=400\n\
JUMPLENGTHLIMIT=8\n\
LASERONDELAY=-15\n\
LASEROFFDELAY=160\n\
ENDTC=220\n\
POLYTC=110\n\
LASERTYPE=3\n\
ENABLEMOPA=1\n\
MINPWMFREQ=1000\n\
MAXPWMFREQ=2000000\n\
REDLIGHTOFFSETX=1.5\n\
REDLIGHTOFFSETY=-0.5\n\
ENABLECORFILE=1\n\
CORFILE=C:\\Vendor\\200mm.cor\n";
        let report = parse_galvo_config_bytes(cfg.as_bytes(), Some("markcfg7")).unwrap();
        let mut profile = MachineProfile::default();
        apply_imported_galvo_config_to_profile(&mut profile, &report.config).unwrap();

        assert_eq!(profile.bed_width_mm, 200.0);
        assert_eq!(profile.bed_height_mm, 200.0);
        let galvo = profile.galvo.as_ref().unwrap();
        assert_eq!(galvo.field_width_mm, 200.0);
        assert_eq!(galvo.field_height_mm, 200.0);
        assert!(galvo.swap_xy);
        assert!(galvo.flip_x);
        assert!(!galvo.flip_y);
        assert_eq!(galvo.timing.jump_speed_mm_min, 210_000.0);
        assert_eq!(galvo.timing.jump_delay_short_us, 100);
        assert_eq!(galvo.timing.jump_delay_long_us, 400);
        assert_eq!(galvo.timing.jump_delay_long_distance_mm, 8.0);
        assert_eq!(galvo.timing.laser_on_delay_us, -15);
        assert_eq!(galvo.timing.laser_off_delay_us, 160);
        assert_eq!(galvo.timing.mark_end_delay_us, 220);
        assert_eq!(galvo.timing.polygon_delay_us, 110);
        assert_eq!(galvo.pointer_offset_x_mm, 1.5);
        assert_eq!(galvo.pointer_offset_y_mm, -0.5);
        assert_eq!(galvo.correction_file, None);
        assert_eq!(galvo.sources.len(), 1);
        assert_eq!(galvo.sources[0].kind, GalvoSourceKind::Fiber);
        assert_eq!(galvo.sources[0].frequency_khz_min, 1.0);
        assert_eq!(galvo.sources[0].frequency_khz_max, 2000.0);
        assert_eq!(
            galvo.sources[0].pulse_widths_ns,
            DEFAULT_MOPA_PULSE_WIDTHS_NS.to_vec()
        );
    }
}
