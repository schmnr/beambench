//! A laser catalog: data about lasers, published between releases and
//! signed by the project. It carries data only. It cannot change firing
//! power and cannot mark a laser Supported.
//!
//! The catalog is read entry by entry, so one entry a newer app wrote, or
//! one that is wrong, is skipped and the rest still count.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::onboarding::{BslShapeFile, ProgressEntry};

/// The catalog format this app reads.
pub const LASER_CATALOG_SCHEMA: u32 = 1;

/// Supported `controller_family` values accepted by declarative machine profiles.
/// These match Beam Bench's `MachineProfile.firmware_type` strings.
pub const SUPPORTED_CONTROLLER_FAMILIES: &[&str] = &[
    "grbl",
    "marlin",
    "smoothieware",
    "ruida",
    "jcz",
    "bsl",
    "xtool_d1",
    "xtool_v2",
    "xtool_m1",
    "laser_pecker",
    "lihuiyu",
    "aliencell_wifi",
];

/// Supported `source_capabilities.source_kind` values.
pub const SUPPORTED_SOURCE_KINDS: &[&str] = &["diode", "co2", "fiber", "mopa", "uv", "ir"];

const MAX_DECLARATIVE_PROFILE_ID_LEN: usize = 64;
const MAX_BED_DIMENSION_MM: f64 = 10_000.0;
const MAX_SPEED_MM_MIN: f64 = 1_000_000.0;
const MAX_POWER_PERCENT: f64 = 100.0;
const MAX_S_VALUE: u32 = 1_000_000;
const MAX_BAUD_RATE: u32 = 10_000_000;
const MAX_AIR_ASSIST_DELAY_MS: u32 = 60_000;
const MAX_GCODE_SCRIPT_BYTES: usize = 4_096;
const MAX_GCODE_SCRIPT_LINES: usize = 64;
const MAX_DWELL_P_VALUE: f64 = 60_000.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaserCatalog {
    pub schema: u32,
    /// Counts up with every publish. A catalog never replaces a newer one.
    pub serial: u64,
    pub published: String,
    /// The oldest app version this catalog is meant for.
    pub min_app_version: String,
    #[serde(default)]
    pub progress: Vec<ProgressEntry>,
    #[serde(default)]
    pub galvo_facts: Vec<GalvoFact>,
    #[serde(default)]
    pub presets: Vec<CatalogPreset>,
    #[serde(default)]
    pub declarative_profiles: Vec<DeclarativeMachineProfile>,
    /// Entries left out while reading, as `"<list>[<index>]: <reason>"`.
    #[serde(skip)]
    pub skipped: Vec<String>,
}

/// What is known about one kind of galvo laser setup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GalvoFact {
    pub id: String,
    pub matches: GalvoShapeMatch,
    pub effect: GalvoFactEffect,
}

/// Which settings a galvo fact is about, matched on what galvo setup reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GalvoShapeMatch {
    pub laser_type: u32,
    #[serde(default)]
    pub groups_include: Vec<String>,
    #[serde(default)]
    pub serializer_info: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GalvoFactEffect {
    /// Galvo setup saves this laser with its jobs off, and says why. The
    /// note is by language code; English is required.
    Refuse { note: BTreeMap<String, String> },
    /// The pulse frequency range this laser's source accepts.
    FrequencyRange { min_khz: f64, max_khz: f64 },
}

/// A machine preset published between releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogPreset {
    pub id: String,
    pub name: String,
    pub setup: CatalogPresetSetup,
    /// The preset this one is listed after, when it should not go last.
    #[serde(default)]
    pub after: Option<String>,
    /// The description by language code. English is required.
    pub description: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogPresetSetup {
    /// Set up with galvo laser setup.
    Bsl,
}

/// A full declarative machine profile distributed through the signed catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclarativeMachineProfile {
    pub id: String,
    pub version: u32,
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    /// Localized description by language code. English (`"en"`) is required.
    pub description: BTreeMap<String, String>,
    /// Optional localized setup advisory. When non-empty, English (`"en"`) is required.
    #[serde(default)]
    pub advisory: BTreeMap<String, String>,
    pub controller_family: String,
    /// Older clients skip individual entries with unknown fields. Keep
    /// profiles that require a live module check off those clients.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_module_check: bool,
    pub default_baud_rate: u32,
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub max_speed_mm_min: f64,
    pub max_power_percent: f64,
    pub s_value_max: u32,
    #[serde(default)]
    pub homing_enabled: bool,
    pub origin: String,
    #[serde(default)]
    pub preferred_default_origin: Option<String>,
    #[serde(default)]
    pub use_constant_power: bool,
    #[serde(default)]
    pub emit_s_every_g1: bool,
    #[serde(default)]
    pub use_g0_for_overscan: bool,
    #[serde(default)]
    pub transfer_mode: Option<String>,
    #[serde(default)]
    pub gcode: DeclarativeGcodeTemplates,
    #[serde(default)]
    pub source_capabilities: Option<DeclarativeSourceCapabilities>,
    pub evidence: ProfileEvidence,
}

/// Safe G-code templates attached to a declarative machine profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclarativeGcodeTemplates {
    #[serde(default)]
    pub air_assist_on: String,
    #[serde(default)]
    pub air_assist_off: String,
    #[serde(default)]
    pub air_assist_on_delay_ms: u32,
    #[serde(default)]
    pub job_header: String,
    #[serde(default)]
    pub job_footer: String,
}

/// Optional laser-source metadata for a declarative machine profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclarativeSourceCapabilities {
    pub source_kind: String,
    #[serde(default)]
    pub frequency_min_khz: Option<f64>,
    #[serde(default)]
    pub frequency_max_khz: Option<f64>,
}

/// Evidence level for a catalog-distributed machine profile.
///
/// Signed catalog data can never mark a machine or controller as Supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileEvidenceLevel {
    DocumentationBased,
    CommunityTested,
}

impl ProfileEvidenceLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DocumentationBased => "documentation_based",
            Self::CommunityTested => "community_tested",
        }
    }
}

/// Provenance and testing scope recorded with a declarative machine profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileEvidence {
    pub level: ProfileEvidenceLevel,
    #[serde(default)]
    pub tested_operations: Vec<String>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub firmware_scope: Option<String>,
}

/// Read a catalog. The whole file is refused only when it is not a catalog
/// this app can read at all; a bad entry is skipped and noted.
pub fn parse_laser_catalog(bytes: &[u8]) -> Result<LaserCatalog, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("not a catalog: {error}"))?;
    let Value::Object(root) = value else {
        return Err("not a catalog: a catalog is a JSON object".into());
    };
    let schema = root
        .get("schema")
        .and_then(Value::as_u64)
        .ok_or("not a catalog: schema is missing")?;
    if schema != u64::from(LASER_CATALOG_SCHEMA) {
        return Err(format!(
            "catalog schema {schema} is not {LASER_CATALOG_SCHEMA}, which this app reads"
        ));
    }
    let serial = root
        .get("serial")
        .and_then(Value::as_u64)
        .ok_or("not a catalog: serial is missing")?;
    let min_app_version = root
        .get("min_app_version")
        .and_then(Value::as_str)
        .filter(|version| semver::Version::parse(version).is_ok())
        .ok_or("not a catalog: min_app_version is not a version")?
        .to_string();
    let published = root
        .get("published")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let mut skipped = Vec::new();
    let progress = entries(&root, "progress", &mut skipped, |_: &ProgressEntry| Ok(()));
    let galvo_facts = entries(&root, "galvo_facts", &mut skipped, check_fact);
    let presets = entries(&root, "presets", &mut skipped, check_preset);
    let declarative_profiles = entries(
        &root,
        "declarative_profiles",
        &mut skipped,
        check_declarative_profile,
    );
    Ok(LaserCatalog {
        schema: LASER_CATALOG_SCHEMA,
        serial,
        published,
        min_app_version,
        progress,
        galvo_facts,
        presets,
        declarative_profiles,
        skipped,
    })
}

/// Read one list entry by entry, noting each entry left out and why.
fn entries<T: DeserializeOwned>(
    root: &Map<String, Value>,
    list: &str,
    skipped: &mut Vec<String>,
    check: impl Fn(&T) -> Result<(), String>,
) -> Vec<T> {
    let items = match root.get(list) {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(items)) => items,
        Some(_) => {
            skipped.push(format!("{list}: not a list"));
            return Vec::new();
        }
    };
    let mut read = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match T::deserialize(item)
            .map_err(|error| error.to_string())
            .and_then(|entry| check(&entry).map(|()| entry))
        {
            Ok(entry) => read.push(entry),
            Err(reason) => skipped.push(format!("{list}[{index}]: {reason}")),
        }
    }
    read
}

fn named(field: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} is empty"));
    }
    Ok(())
}

/// Whether a galvo fact is about this settings file: the same laser type,
/// every listed settings group, and the same software version when it names one.
pub fn fact_matches_file(fact: &GalvoFact, file: &BslShapeFile) -> bool {
    let wanted = &fact.matches;
    file.laser_type == Some(wanted.laser_type)
        && wanted
            .groups_include
            .iter()
            .all(|group| file.groups.contains(group))
        && wanted
            .serializer_info
            .as_ref()
            .is_none_or(|info| file.serializer_info.as_ref() == Some(info))
}

fn check_fact(fact: &GalvoFact) -> Result<(), String> {
    named("id", &fact.id)?;
    match &fact.effect {
        GalvoFactEffect::Refuse { note } => match note.get("en") {
            Some(text) if !text.trim().is_empty() => Ok(()),
            _ => Err("an English note is required".into()),
        },
        GalvoFactEffect::FrequencyRange { min_khz, max_khz } => {
            if !min_khz.is_finite() || !max_khz.is_finite() || *min_khz <= 0.0 || min_khz > max_khz
            {
                return Err(format!(
                    "{min_khz} to {max_khz} kHz is not a frequency range"
                ));
            }
            Ok(())
        }
    }
}

fn check_preset(preset: &CatalogPreset) -> Result<(), String> {
    named("id", &preset.id)?;
    named("name", &preset.name)?;
    match preset.description.get("en") {
        Some(text) if !text.trim().is_empty() => Ok(()),
        _ => Err("an English description is required".into()),
    }
}

/// Parse and validate a standalone declarative machine profile JSON document.
pub fn parse_declarative_profile(bytes: &[u8]) -> Result<DeclarativeMachineProfile, String> {
    let profile: DeclarativeMachineProfile = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid declarative profile JSON: {error}"))?;
    check_declarative_profile(&profile)?;
    Ok(profile)
}

fn is_network_or_native_usb_controller(family: &str) -> bool {
    matches!(
        family,
        "ruida" | "jcz" | "bsl" | "xtool_v2" | "lihuiyu" | "aliencell_wifi"
    )
}

fn is_valid_origin(origin: &str) -> bool {
    matches!(
        origin,
        "bottom_left" | "top_left" | "top_right" | "front_left" | "rear_left" | "rear_right"
    )
}

fn check_localized_english(field: &str, text: &BTreeMap<String, String>) -> Result<(), String> {
    match text.get("en") {
        Some(en) if !en.trim().is_empty() => Ok(()),
        _ => Err(format!(
            "{field} requires a non-empty English (\"en\") entry"
        )),
    }
}

/// Rear-left work area for each supported Aliencell Wi-Fi head and platform.
/// The platform cannot be queried, so saved profiles may reduce these limits.
pub fn aliencell_wifi_area(id: &str) -> Option<[f64; 2]> {
    Some(match id {
        "aliencell_x1_wifi" | "aliencell_x1_lite_wifi" => [610., 465.],
        "aliencell_x1_base_wifi" | "aliencell_x1_lite_base_wifi" => [593., 465.],
        "aliencell_x1_60w_wifi" | "aliencell_x1_lite_60w_wifi" => [595., 455.],
        "aliencell_x1_60w_base_wifi" | "aliencell_x1_lite_60w_base_wifi" => [581., 455.],
        "aliencell_e1_wifi" => [305., 305.],
        _ => return None,
    })
}

/// Validate a declarative machine profile against all schema, range,
/// evidence, and safe-G-code invariants.
pub fn check_declarative_profile(profile: &DeclarativeMachineProfile) -> Result<(), String> {
    if profile.id.is_empty() || profile.id.len() > MAX_DECLARATIVE_PROFILE_ID_LEN {
        return Err(format!(
            "id must be 1..={MAX_DECLARATIVE_PROFILE_ID_LEN} ASCII characters"
        ));
    }
    if !profile
        .id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err("id must contain only ASCII [a-z0-9_-]".into());
    }
    if profile.version < 1 {
        return Err("version must be at least 1".into());
    }
    named("name", &profile.name)?;
    named("manufacturer", &profile.manufacturer)?;
    named("model", &profile.model)?;
    check_localized_english("description", &profile.description)?;
    if !profile.advisory.is_empty() {
        check_localized_english("advisory", &profile.advisory)?;
    }

    if !SUPPORTED_CONTROLLER_FAMILIES.contains(&profile.controller_family.as_str()) {
        return Err(format!(
            "controller_family '{}' is not a supported Beam Bench firmware type",
            profile.controller_family
        ));
    }

    if profile.requires_module_check
        && (profile.controller_family != "aliencell_wifi"
            || aliencell_wifi_area(&profile.id)
                != Some([profile.bed_width_mm, profile.bed_height_mm])
            || profile.origin != "top_left")
    {
        return Err(
            "requires_module_check needs a matching Aliencell Wi-Fi work area with rear-left origin".into(),
        );
    }

    if profile.default_baud_rate > MAX_BAUD_RATE {
        return Err(format!(
            "default_baud_rate {} exceeds maximum {MAX_BAUD_RATE}",
            profile.default_baud_rate
        ));
    }
    if profile.default_baud_rate == 0
        && !is_network_or_native_usb_controller(&profile.controller_family)
    {
        return Err(format!(
            "default_baud_rate must be greater than 0 for serial controller_family '{}'",
            profile.controller_family
        ));
    }

    for (field, value) in [
        ("bed_width_mm", profile.bed_width_mm),
        ("bed_height_mm", profile.bed_height_mm),
    ] {
        if !value.is_finite() || value <= 0.0 || value > MAX_BED_DIMENSION_MM {
            return Err(format!(
                "{field} must be finite, > 0.0, and <= {MAX_BED_DIMENSION_MM}"
            ));
        }
    }

    if !profile.max_speed_mm_min.is_finite()
        || profile.max_speed_mm_min <= 0.0
        || profile.max_speed_mm_min > MAX_SPEED_MM_MIN
    {
        return Err(format!(
            "max_speed_mm_min must be finite, > 0.0, and <= {MAX_SPEED_MM_MIN}"
        ));
    }

    if !profile.max_power_percent.is_finite()
        || profile.max_power_percent <= 0.0
        || profile.max_power_percent > MAX_POWER_PERCENT
    {
        return Err(format!(
            "max_power_percent must be finite, > 0.0, and <= {MAX_POWER_PERCENT}"
        ));
    }

    if profile.s_value_max > MAX_S_VALUE {
        return Err(format!(
            "s_value_max {} exceeds maximum {MAX_S_VALUE}",
            profile.s_value_max
        ));
    }
    if profile.s_value_max == 0 && !is_network_or_native_usb_controller(&profile.controller_family)
    {
        return Err(format!(
            "s_value_max must be greater than 0 for G-code controller_family '{}'",
            profile.controller_family
        ));
    }

    if !is_valid_origin(&profile.origin) {
        return Err(format!(
            "origin '{}' is not a supported WorkspaceOrigin (use 'bottom_left'/'front_left', 'top_left'/'rear_left', or 'top_right'/'rear_right')",
            profile.origin
        ));
    }
    if let Some(preferred) = profile.preferred_default_origin.as_deref()
        && !is_valid_origin(preferred)
    {
        return Err(format!(
            "preferred_default_origin '{preferred}' is not a supported WorkspaceOrigin (use 'bottom_left'/'front_left', 'top_left'/'rear_left', or 'top_right'/'rear_right')"
        ));
    }

    if let Some(mode) = profile.transfer_mode.as_deref()
        && !matches!(mode, "buffered" | "synchronous")
    {
        return Err(format!(
            "transfer_mode '{mode}' must be 'buffered' or 'synchronous'"
        ));
    }

    validate_safe_profile_gcode("gcode.air_assist_on", &profile.gcode.air_assist_on)?;
    validate_safe_profile_gcode("gcode.air_assist_off", &profile.gcode.air_assist_off)?;
    validate_safe_profile_gcode("gcode.job_header", &profile.gcode.job_header)?;
    validate_safe_profile_gcode("gcode.job_footer", &profile.gcode.job_footer)?;
    if profile.gcode.air_assist_on.trim().is_empty()
        != profile.gcode.air_assist_off.trim().is_empty()
    {
        return Err(
            "gcode.air_assist_on and gcode.air_assist_off must both be set or both be empty".into(),
        );
    }
    if profile.gcode.air_assist_on.trim().is_empty() && profile.gcode.air_assist_on_delay_ms != 0 {
        return Err(
            "gcode.air_assist_on_delay_ms must be 0 when air assist commands are empty".into(),
        );
    }
    if profile.gcode.air_assist_on_delay_ms > MAX_AIR_ASSIST_DELAY_MS {
        return Err(format!(
            "gcode.air_assist_on_delay_ms {} exceeds maximum {MAX_AIR_ASSIST_DELAY_MS}",
            profile.gcode.air_assist_on_delay_ms
        ));
    }

    if let Some(caps) = &profile.source_capabilities {
        if !SUPPORTED_SOURCE_KINDS.contains(&caps.source_kind.as_str()) {
            return Err(format!(
                "source_capabilities.source_kind '{}' is not supported",
                caps.source_kind
            ));
        }
        if let Some(min) = caps.frequency_min_khz
            && (!min.is_finite() || min <= 0.0)
        {
            return Err("source_capabilities.frequency_min_khz must be finite and > 0.0".into());
        }
        if let Some(max) = caps.frequency_max_khz
            && (!max.is_finite() || max <= 0.0)
        {
            return Err("source_capabilities.frequency_max_khz must be finite and > 0.0".into());
        }
        if let (Some(min), Some(max)) = (caps.frequency_min_khz, caps.frequency_max_khz)
            && min > max
        {
            return Err(format!(
                "source_capabilities frequency range {min}..={max} kHz is invalid"
            ));
        }
    }

    for (idx, op) in profile.evidence.tested_operations.iter().enumerate() {
        if op.trim().is_empty() {
            return Err(format!("evidence.tested_operations[{idx}] is empty"));
        }
    }
    for (idx, source) in profile.evidence.sources.iter().enumerate() {
        if source.trim().is_empty() {
            return Err(format!("evidence.sources[{idx}] is empty"));
        }
    }
    if let Some(scope) = profile.evidence.firmware_scope.as_deref()
        && scope.trim().is_empty()
    {
        return Err("evidence.firmware_scope is empty".into());
    }

    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct GcodeWord<'a> {
    letter: char,
    raw_number: &'a str,
    value: f64,
}

fn tokenize_gcode_line<'a>(
    field: &str,
    line_no: usize,
    line: &'a str,
) -> Result<Vec<GcodeWord<'a>>, String> {
    let bytes = line.as_bytes();
    let mut words = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let ch = bytes[i];
        if !ch.is_ascii_alphabetic() {
            return Err(format!(
                "{field} line {line_no}: unexpected token starting with '{}'",
                line[i..].chars().next().unwrap_or('?')
            ));
        }
        let letter = (ch as char).to_ascii_uppercase();
        i += 1;
        let num_start = i;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let mut saw_digit = false;
        let mut saw_dot = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_digit() {
                saw_digit = true;
                i += 1;
            } else if b == b'.' && !saw_dot {
                saw_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if !saw_digit {
            return Err(format!(
                "{field} line {line_no}: command word '{letter}' is missing a numeric value"
            ));
        }
        let raw_number = &line[num_start..i];
        let value = raw_number.parse::<f64>().map_err(|_| {
            format!("{field} line {line_no}: invalid numeric value '{raw_number}' for '{letter}'")
        })?;
        if !value.is_finite() {
            return Err(format!(
                "{field} line {line_no}: non-finite numeric value for '{letter}'"
            ));
        }
        words.push(GcodeWord {
            letter,
            raw_number,
            value,
        });
    }
    Ok(words)
}

fn parse_gcode_command_code(raw_number: &str) -> Option<u32> {
    let stripped = raw_number.strip_prefix('+').unwrap_or(raw_number);
    if stripped.is_empty() || !stripped.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stripped.parse::<u32>().ok()
}

/// Validate a G-code snippet attached to a declarative catalog profile.
///
/// The catalog carries data only: it must never alter controller EEPROM or
/// settings, inject control bytes, or emit positive laser firing power.
pub fn validate_safe_profile_gcode(field: &str, script: &str) -> Result<(), String> {
    if script.len() > MAX_GCODE_SCRIPT_BYTES {
        return Err(format!(
            "{field}: script exceeds maximum length of {MAX_GCODE_SCRIPT_BYTES} bytes"
        ));
    }
    for ch in script.chars() {
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            return Err(format!(
                "{field}: contains disallowed control character U+{:04X}",
                ch as u32
            ));
        }
    }

    let mut line_count = 0usize;
    for (idx, raw_line) in script.lines().enumerate() {
        line_count += 1;
        if line_count > MAX_GCODE_SCRIPT_LINES {
            return Err(format!(
                "{field}: script exceeds maximum of {MAX_GCODE_SCRIPT_LINES} lines"
            ));
        }
        let line_no = idx + 1;
        let code = raw_line.split(';').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        if code.starts_with('$') || code.contains('$') {
            return Err(format!(
                "{field} line {line_no}: GRBL '$' system/EEPROM commands are not allowed"
            ));
        }
        if !code.is_ascii() {
            return Err(format!(
                "{field} line {line_no}: non-ASCII characters are not allowed in G-code commands"
            ));
        }

        let words = tokenize_gcode_line(field, line_no, code)?;
        if words.is_empty() {
            continue;
        }
        if !matches!(words[0].letter, 'G' | 'M') {
            return Err(format!(
                "{field} line {line_no}: line must begin with an allowlisted G or M command"
            ));
        }

        let command_words: Vec<GcodeWord<'_>> = words
            .iter()
            .copied()
            .filter(|w| matches!(w.letter, 'G' | 'M'))
            .collect();
        let param_words: Vec<GcodeWord<'_>> = words
            .iter()
            .copied()
            .filter(|w| !matches!(w.letter, 'G' | 'M'))
            .collect();

        // Check every command word on the line for forbidden EEPROM/reset codes first.
        for cmd in &command_words {
            let Some(num) = parse_gcode_command_code(cmd.raw_number) else {
                return Err(format!(
                    "{field} line {line_no}: invalid command '{}{}'",
                    cmd.letter, cmd.raw_number
                ));
            };
            if cmd.letter == 'M' && matches!(num, 500..=502 | 997 | 999) {
                return Err(format!(
                    "{field} line {line_no}: EEPROM/reset command M{num} is not allowed"
                ));
            }
        }

        // Allow combining pure modal mode-setting G-codes (e.g. `G21 G90`) on one line.
        if command_words.len() > 1 {
            if !param_words.is_empty() {
                return Err(format!(
                    "{field} line {line_no}: multiple commands on one line cannot take parameters"
                ));
            }
            for cmd in &command_words {
                let num = parse_gcode_command_code(cmd.raw_number).unwrap_or(u32::MAX);
                if !(cmd.letter == 'G' && matches!(num, 20 | 21 | 90 | 91)) {
                    return Err(format!(
                        "{field} line {line_no}: command '{}{}' cannot be combined with other commands on the same line",
                        cmd.letter, cmd.raw_number
                    ));
                }
            }
            continue;
        }

        let cmd = command_words[0];
        let num = parse_gcode_command_code(cmd.raw_number).ok_or_else(|| {
            format!(
                "{field} line {line_no}: invalid command '{}{}'",
                cmd.letter, cmd.raw_number
            )
        })?;

        match (cmd.letter, num) {
            // Coolant / air assist on/off
            ('M', 7..=9) => {
                if !param_words.is_empty() {
                    return Err(format!(
                        "{field} line {line_no}: M{num} does not accept parameters"
                    ));
                }
            }
            // Digital output on/off (synchronized / immediate)
            ('M', 62..=65) => {
                for p in &param_words {
                    if p.letter != 'P' || p.value < 0.0 || p.value.fract() != 0.0 {
                        return Err(format!(
                            "{field} line {line_no}: M{num} only allows non-negative integer P parameter"
                        ));
                    }
                }
            }
            // Fan / air-pump PWM on
            ('M', 106) => {
                for p in &param_words {
                    match p.letter {
                        'P' if p.value >= 0.0 && p.value.fract() == 0.0 => {}
                        'S' if (0.0..=255.0).contains(&p.value) => {}
                        _ => {
                            return Err(format!(
                                "{field} line {line_no}: M106 only allows P (integer >= 0) and S (0..=255)"
                            ));
                        }
                    }
                }
            }
            // Fan / air-pump off
            ('M', 107) => {
                for p in &param_words {
                    if p.letter != 'P' || p.value < 0.0 || p.value.fract() != 0.0 {
                        return Err(format!(
                            "{field} line {line_no}: M107 only allows non-negative integer P parameter"
                        ));
                    }
                }
            }
            // Laser / spindle off
            ('M', 5) => {
                for p in &param_words {
                    if p.letter != 'S' || p.value != 0.0 {
                        return Err(format!(
                            "{field} line {line_no}: M5 only allows optional S0"
                        ));
                    }
                }
            }
            // Laser mode selection: strictly zero firing power only
            ('M', 3 | 4) => {
                let mut saw_zero_s = false;
                for p in &param_words {
                    if p.letter == 'S' && p.value == 0.0 {
                        saw_zero_s = true;
                    } else {
                        return Err(format!(
                            "{field} line {line_no}: M{num} is only allowed with S0 (zero firing power)"
                        ));
                    }
                }
                if !saw_zero_s {
                    return Err(format!(
                        "{field} line {line_no}: M{num} must explicitly specify S0 (zero firing power)"
                    ));
                }
            }
            // Benign controller/stepper mode M-codes (never carrying firing power S)
            ('M', 16..=18) => {
                for p in &param_words {
                    if matches!(p.letter, 'S') && p.value != 0.0 {
                        return Err(format!(
                            "{field} line {line_no}: M{num} cannot set non-zero S"
                        ));
                    }
                    if !matches!(p.letter, 'X' | 'Y' | 'Z' | 'P' | 'S') {
                        return Err(format!(
                            "{field} line {line_no}: M{num} does not allow parameter '{}'",
                            p.letter
                        ));
                    }
                }
            }
            // Dwell
            ('G', 4) => {
                if param_words.is_empty() {
                    return Err(format!(
                        "{field} line {line_no}: G4 requires a P dwell parameter"
                    ));
                }
                for p in &param_words {
                    if p.letter != 'P' || !(0.0..=MAX_DWELL_P_VALUE).contains(&p.value) {
                        return Err(format!(
                            "{field} line {line_no}: G4 only allows P in 0..={MAX_DWELL_P_VALUE}"
                        ));
                    }
                }
            }
            // Units and positioning mode
            ('G', 20 | 21 | 90 | 91) => {
                if !param_words.is_empty() {
                    return Err(format!(
                        "{field} line {line_no}: G{num} does not accept parameters"
                    ));
                }
            }
            // Motion without laser firing power
            ('G', 0 | 1) => {
                for p in &param_words {
                    match p.letter {
                        'X' | 'Y' | 'Z' => {}
                        'F' if p.value > 0.0 => {}
                        'S' if p.value == 0.0 => {}
                        'S' => {
                            return Err(format!(
                                "{field} line {line_no}: G{num} cannot set laser power S != 0"
                            ));
                        }
                        _ => {
                            return Err(format!(
                                "{field} line {line_no}: G{num} does not allow parameter '{}'",
                                p.letter
                            ));
                        }
                    }
                }
            }
            _ => {
                return Err(format!(
                    "{field} line {line_no}: command '{}{}' is not in the safe declarative G-code allowlist",
                    cmd.letter, cmd.raw_number
                ));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog(lists: serde_json::Value) -> serde_json::Value {
        let mut root = json!({
            "schema": 1, "serial": 7, "published": "2026-12-15T00:00:00Z", "min_app_version": "0.2.53",
        });
        root.as_object_mut()
            .unwrap()
            .extend(lists.as_object().unwrap().clone());
        root
    }

    fn parse(value: serde_json::Value) -> Result<LaserCatalog, String> {
        parse_laser_catalog(value.to_string().as_bytes())
    }

    fn fact(id: &str, effect: serde_json::Value) -> serde_json::Value {
        json!({ "id": id, "matches": { "laser_type": 3 }, "effect": effect })
    }

    fn preset(id: &str, name: &str, description: serde_json::Value) -> serde_json::Value {
        json!({ "id": id, "name": name, "setup": "bsl", "description": description })
    }

    #[test]
    fn an_entry_with_an_unknown_field_is_skipped_and_the_rest_kept() {
        let mut odd = fact("odd", json!({ "kind": "refuse", "note": { "en": "No." } }));
        odd["extra"] = json!(1);
        let read = parse(catalog(json!({ "galvo_facts": [
            odd,
            fact("ok", json!({ "kind": "frequency_range", "min_khz": 1.0, "max_khz": 4000.0 })),
        ] })))
        .unwrap();
        assert_eq!(read.galvo_facts.len(), 1);
        assert_eq!(read.galvo_facts[0].id, "ok");
        assert_eq!(read.skipped.len(), 1);
        assert!(
            read.skipped[0].starts_with("galvo_facts[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn an_unknown_fact_kind_is_skipped() {
        let read = parse(catalog(json!({ "galvo_facts": [
            fact("power", json!({ "kind": "set_power", "percent": 100 })),
        ] })))
        .unwrap();
        assert!(read.galvo_facts.is_empty());
        assert!(
            read.skipped[0].starts_with("galvo_facts[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let mut newer = catalog(json!({}));
        newer["schema"] = json!(2);
        assert!(parse(newer).is_err());
        assert!(parse_laser_catalog(b"[1, 2]").is_err());
        assert!(parse_laser_catalog(b"not json").is_err());
    }

    #[test]
    fn a_catalog_without_a_serial_or_version_is_refused() {
        let mut no_serial = catalog(json!({}));
        no_serial.as_object_mut().unwrap().remove("serial");
        assert!(parse(no_serial).is_err());
        let mut bad_version = catalog(json!({}));
        bad_version["min_app_version"] = json!("soon");
        assert!(parse(bad_version).is_err());
    }

    #[test]
    fn a_preset_needs_an_english_description() {
        let read = parse(catalog(json!({ "presets": [
            preset("acmer-pm", "ACMER PM", json!({ "de": "Ein Galvo-Laser." })),
            preset("acmer-pm-2", "ACMER PM 2", json!({ "en": "A galvo laser.", "de": "Ein Galvo-Laser." })),
        ] })))
        .unwrap();
        assert_eq!(read.presets.len(), 1);
        assert_eq!(read.presets[0].id, "acmer-pm-2");
        assert!(
            read.skipped[0].starts_with("presets[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn a_refuse_note_is_in_every_language_with_english_required() {
        let read = parse(catalog(json!({ "galvo_facts": [
            fact("german-only", json!({ "kind": "refuse", "note": { "de": "Nein." } })),
            fact("both", json!({ "kind": "refuse", "note": { "en": "No.", "de": "Nein." } })),
        ] })))
        .unwrap();
        assert_eq!(read.galvo_facts.len(), 1, "{:?}", read.skipped);
        assert_eq!(read.galvo_facts[0].id, "both");
        assert!(
            read.skipped[0].starts_with("galvo_facts[0]: "),
            "{:?}",
            read.skipped
        );
    }

    #[test]
    fn empty_names_are_skipped() {
        let read = parse(catalog(json!({
            "galvo_facts": [
                fact("", json!({ "kind": "refuse", "note": { "en": "No." } })),
                fact("quiet", json!({ "kind": "refuse", "note": { "en": " " } })),
            ],
            "presets": [
                preset("", "ACMER PM", json!({ "en": "A galvo laser." })),
                preset("acmer-pm", " ", json!({ "en": "A galvo laser." })),
            ],
        })))
        .unwrap();
        assert!(read.galvo_facts.is_empty());
        assert!(read.presets.is_empty());
        assert_eq!(read.skipped.len(), 4, "{:?}", read.skipped);
    }

    #[test]
    fn a_bad_frequency_range_is_skipped() {
        let range = |min: f64, max: f64| {
            fact(
                "range",
                json!({ "kind": "frequency_range", "min_khz": min, "max_khz": max }),
            )
        };
        let read = parse(catalog(json!({ "galvo_facts": [
            range(0.0, 100.0),
            range(-1.0, 100.0),
            range(200.0, 100.0),
            range(20.0, 20.0),
        ] })))
        .unwrap();
        assert_eq!(read.galvo_facts.len(), 1);
        assert_eq!(read.skipped.len(), 3, "{:?}", read.skipped);
    }

    #[test]
    fn a_catalog_round_trips() {
        let written = LaserCatalog {
            schema: LASER_CATALOG_SCHEMA,
            serial: 12,
            published: "2026-12-15T00:00:00Z".into(),
            min_app_version: "0.2.53".into(),
            progress: vec![ProgressEntry {
                fingerprint_key: "usb:04b4:1004".into(),
                reply_signature: None,
                controller_label: "BSL".into(),
                wave: 1,
                steps: vec![crate::onboarding::OnboardingStepKind::ReadStatus],
                recording_requests: vec![],
            }],
            galvo_facts: vec![GalvoFact {
                id: "mopa".into(),
                matches: GalvoShapeMatch {
                    laser_type: 3,
                    groups_include: vec!["mopaPar".into()],
                    serializer_info: None,
                },
                effect: GalvoFactEffect::FrequencyRange {
                    min_khz: 1.0,
                    max_khz: 4000.0,
                },
            }],
            presets: vec![CatalogPreset {
                id: "acmer-pm".into(),
                name: "ACMER PM".into(),
                setup: CatalogPresetSetup::Bsl,
                after: None,
                description: BTreeMap::from([("en".into(), "A galvo laser.".into())]),
            }],
            declarative_profiles: vec![DeclarativeMachineProfile {
                id: "example_grbl_10w".into(),
                version: 1,
                name: "Example GRBL 10W".into(),
                manufacturer: "Example Laser".into(),
                model: "EL-10W".into(),
                description: BTreeMap::from([(
                    "en".into(),
                    "Documentation-based GRBL 1.1 USB profile.".into(),
                )]),
                advisory: BTreeMap::from([(
                    "en".into(),
                    "400 x 400 mm, front-left origin, S1000.".into(),
                )]),
                controller_family: "grbl".into(),
                requires_module_check: false,
                default_baud_rate: 115_200,
                bed_width_mm: 400.0,
                bed_height_mm: 400.0,
                max_speed_mm_min: 10_000.0,
                max_power_percent: 100.0,
                s_value_max: 1000,
                homing_enabled: false,
                origin: "bottom_left".into(),
                preferred_default_origin: Some("bottom_left".into()),
                use_constant_power: false,
                emit_s_every_g1: false,
                use_g0_for_overscan: true,
                transfer_mode: Some("buffered".into()),
                gcode: DeclarativeGcodeTemplates {
                    air_assist_on: "M8".into(),
                    air_assist_off: "M9".into(),
                    air_assist_on_delay_ms: 250,
                    job_header: "G21\nG90".into(),
                    job_footer: "M5\nG0 X0 Y0 F3000".into(),
                },
                source_capabilities: Some(DeclarativeSourceCapabilities {
                    source_kind: "diode".into(),
                    frequency_min_khz: None,
                    frequency_max_khz: None,
                }),
                evidence: ProfileEvidence {
                    level: ProfileEvidenceLevel::DocumentationBased,
                    tested_operations: vec![],
                    sources: vec!["https://example.invalid/el-10w-manual".into()],
                    firmware_scope: Some("GRBL 1.1h".into()),
                },
            }],
            skipped: vec![],
        };
        let bytes = serde_json::to_vec(&written).unwrap();
        assert_eq!(parse_laser_catalog(&bytes).unwrap(), written);
    }

    fn sample_declarative_profile() -> serde_json::Value {
        json!({
            "id": "acme_diode_20w",
            "version": 1,
            "name": "Acme Diode 20W",
            "manufacturer": "Acme Lasers",
            "model": "Diode 20W",
            "description": { "en": "Documentation-based GRBL diode profile." },
            "advisory": { "en": "400 x 400 mm, front-left origin, S1000." },
            "controller_family": "grbl",
            "default_baud_rate": 115200,
            "bed_width_mm": 400.0,
            "bed_height_mm": 400.0,
            "max_speed_mm_min": 12000.0,
            "max_power_percent": 100.0,
            "s_value_max": 1000,
            "homing_enabled": true,
            "origin": "bottom_left",
            "preferred_default_origin": "bottom_left",
            "transfer_mode": "buffered",
            "gcode": {
                "air_assist_on": "M8",
                "air_assist_off": "M9",
                "air_assist_on_delay_ms": 200,
                "job_header": "G21\nG90\nM4 S0",
                "job_footer": "M5\nG0 X0 Y0 F3000"
            },
            "source_capabilities": {
                "source_kind": "diode"
            },
            "evidence": {
                "level": "documentation_based",
                "sources": ["https://example.invalid/acme-20w"],
                "firmware_scope": "GRBL 1.1h"
            }
        })
    }

    #[test]
    fn schema_1_catalog_without_declarative_profiles_stays_backward_compatible() {
        let read = parse(catalog(json!({ "presets": [] }))).unwrap();
        assert!(read.declarative_profiles.is_empty());
        assert!(read.skipped.is_empty());
    }

    #[test]
    fn declarative_profile_parses_standalone_and_in_catalog() {
        let profile_val = sample_declarative_profile();
        let parsed = parse_declarative_profile(profile_val.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.id, "acme_diode_20w");
        assert_eq!(
            parsed.evidence.level,
            ProfileEvidenceLevel::DocumentationBased
        );

        let read = parse(catalog(json!({
            "declarative_profiles": [profile_val]
        })))
        .unwrap();
        assert!(read.skipped.is_empty(), "{:?}", read.skipped);
        assert_eq!(read.declarative_profiles.len(), 1);
        assert_eq!(read.declarative_profiles[0], parsed);
    }

    #[test]
    fn declarative_profile_supports_zero_baud_for_network_and_galvo_controllers() {
        for family in ["ruida", "jcz", "bsl", "xtool_v2", "lihuiyu"] {
            let mut p = sample_declarative_profile();
            p["controller_family"] = json!(family);
            p["default_baud_rate"] = json!(0);
            p["s_value_max"] = json!(0);
            p["origin"] = json!("top_left");
            p["preferred_default_origin"] = json!("top_left");
            p["gcode"] = json!({});
            p["source_capabilities"] = json!({
                "source_kind": "mopa",
                "frequency_min_khz": 1.0,
                "frequency_max_khz": 4000.0
            });
            parse_declarative_profile(p.to_string().as_bytes())
                .unwrap_or_else(|e| panic!("family {family} should accept 0 baud: {e}"));
        }

        let mut serial_zero = sample_declarative_profile();
        serial_zero["default_baud_rate"] = json!(0);
        assert!(parse_declarative_profile(serial_zero.to_string().as_bytes()).is_err());
    }

    #[test]
    fn declarative_profile_rejects_supported_evidence_level_and_unknown_fields() {
        let mut supported = sample_declarative_profile();
        supported["evidence"]["level"] = json!("supported");
        assert!(parse_declarative_profile(supported.to_string().as_bytes()).is_err());

        let mut supported_cap = sample_declarative_profile();
        supported_cap["evidence"]["level"] = json!("Supported");
        assert!(parse_declarative_profile(supported_cap.to_string().as_bytes()).is_err());

        let mut extra = sample_declarative_profile();
        extra["unexpected_field"] = json!(true);
        let read = parse(catalog(json!({
            "declarative_profiles": [extra, sample_declarative_profile()]
        })))
        .unwrap();
        assert_eq!(read.declarative_profiles.len(), 1);
        assert_eq!(read.skipped.len(), 1);
        assert!(read.skipped[0].starts_with("declarative_profiles[0]: "));
    }

    #[test]
    fn declarative_profile_validates_id_bounds_controller_origin_and_power() {
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("uppercase id", {
                let mut p = sample_declarative_profile();
                p["id"] = json!("Acme_Bad");
                p
            }),
            ("too long id", {
                let mut p = sample_declarative_profile();
                p["id"] = json!("a".repeat(65));
                p
            }),
            ("version zero", {
                let mut p = sample_declarative_profile();
                p["version"] = json!(0);
                p
            }),
            ("unknown controller", {
                let mut p = sample_declarative_profile();
                p["controller_family"] = json!("mystery_board");
                p
            }),
            ("power over 100", {
                let mut p = sample_declarative_profile();
                p["max_power_percent"] = json!(101.0);
                p
            }),
            ("bed over 10000", {
                let mut p = sample_declarative_profile();
                p["bed_width_mm"] = json!(10001.0);
                p
            }),
            ("unsupported origin", {
                let mut p = sample_declarative_profile();
                p["origin"] = json!("center");
                p
            }),
            ("missing english description", {
                let mut p = sample_declarative_profile();
                p["description"] = json!({ "de": "Nur Deutsch" });
                p
            }),
            ("non-empty advisory without english", {
                let mut p = sample_declarative_profile();
                p["advisory"] = json!({ "de": "Hinweis" });
                p
            }),
            ("unpaired air assist", {
                let mut p = sample_declarative_profile();
                p["gcode"]["air_assist_off"] = json!("");
                p
            }),
            ("bad frequency range", {
                let mut p = sample_declarative_profile();
                p["source_capabilities"] = json!({
                    "source_kind": "fiber",
                    "frequency_min_khz": 100.0,
                    "frequency_max_khz": 20.0
                });
                p
            }),
            ("bad transfer mode", {
                let mut p = sample_declarative_profile();
                p["transfer_mode"] = json!("turbo");
                p
            }),
        ];

        for (label, case) in cases {
            assert!(
                parse_declarative_profile(case.to_string().as_bytes()).is_err(),
                "case '{label}' should be rejected"
            );
        }
    }

    #[test]
    fn safe_gcode_validator_allows_safe_commands_and_comments() {
        let script = "; start\n\
            G21 G90\n\
            G20\n\
            G91\n\
            G90\n\
            G4 P0.5 ; dwell\n\
            M7\n\
            M8\n\
            M9\n\
            M62 P0\n\
            M63 P0\n\
            M64 P1\n\
            M65 P1\n\
            M106 P0 S255\n\
            M107 P0\n\
            M16\n\
            M17\n\
            M18 X0 Y0\n\
            M3 S0\n\
            M4 S0\n\
            M5\n\
            G0 X0 Y0 F3000\n\
            G1 X10 Y10 S0 F1500\n";
        validate_safe_profile_gcode("gcode.job_header", script).unwrap();
    }

    #[test]
    fn safe_gcode_validator_rejects_eeprom_firing_power_and_control_bytes() {
        let forbidden = [
            ("$32=1", "GRBL setting write"),
            ("$$", "GRBL settings dump"),
            ("$RST=*", "GRBL EEPROM reset"),
            ("$N0=G21", "GRBL startup block"),
            ("$H", "GRBL homing"),
            ("M500", "EEPROM save"),
            ("M501", "EEPROM load"),
            ("M502", "EEPROM factory reset"),
            ("M997", "firmware reset"),
            ("M999", "restart after stop"),
            ("M3", "M3 without S0"),
            ("M4", "M4 without S0"),
            ("M3 S10", "M3 positive power"),
            ("M4 S0.1", "M4 positive power"),
            ("M3S100", "compact M3 positive power"),
            ("M03 S50", "zero-padded M03 positive power"),
            ("G1 X10 Y10 S100", "G1 firing power"),
            ("G1X10S1", "compact G1 firing power"),
            ("G0 X10 S50", "G0 firing power"),
            ("S500", "bare spindle speed"),
            ("M106 S255 M3", "combined M106 and M3"),
            ("G28", "unallowlisted homing"),
            ("G92 X0 Y0", "coordinate override"),
            ("M5\n\x18", "GRBL soft-reset control byte"),
            ("M8\x00", "NUL byte"),
            ("?", "realtime status byte"),
        ];
        for (script, reason) in forbidden {
            let err = validate_safe_profile_gcode("gcode.job_header", script).unwrap_err();
            assert!(
                err.contains("gcode.job_header"),
                "error for {reason} ({script:?}) should name field: {err}"
            );
        }
    }

    #[test]
    fn module_check_requires_a_supported_wifi_profile() {
        let mut p = sample_declarative_profile();
        p["requires_module_check"] = json!(true);
        assert!(parse_declarative_profile(p.to_string().as_bytes()).is_err());
        p["id"] = json!("aliencell_x1_base_wifi");
        p["bed_width_mm"] = json!(593.);
        p["bed_height_mm"] = json!(465.);
        p["controller_family"] = json!("aliencell_wifi");
        p["origin"] = json!("top_left");
        p["preferred_default_origin"] = json!("top_left");
        assert!(
            parse_declarative_profile(p.to_string().as_bytes())
                .unwrap()
                .requires_module_check
        );
        p["bed_width_mm"] = json!(610.);
        assert!(parse_declarative_profile(p.to_string().as_bytes()).is_err());
        p["bed_width_mm"] = json!(593.);
        p["requires_module_check"] = json!("unknown");
        assert!(parse_declarative_profile(p.to_string().as_bytes()).is_err());
    }

    #[test]
    fn aliencell_wifi_declarative_profile_allows_zero_baud_and_zero_s_value_max() {
        let mut p = sample_declarative_profile();
        p["id"] = json!("aliencell_x1_catalog");
        p["controller_family"] = json!("aliencell_wifi");
        p["default_baud_rate"] = json!(0);
        p["s_value_max"] = json!(0);
        p["origin"] = json!("top_left");
        p["preferred_default_origin"] = json!("top_left");
        let parsed = parse_declarative_profile(p.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.controller_family, "aliencell_wifi");
        assert_eq!(parsed.default_baud_rate, 0);
        assert_eq!(parsed.s_value_max, 0);
    }

    #[test]
    fn declarative_profile_accepts_top_right_and_rear_right_origins() {
        for origin in ["top_right", "rear_right"] {
            let mut p = sample_declarative_profile();
            p["id"] = json!(format!("omtech_ruida_{origin}"));
            p["controller_family"] = json!("ruida");
            p["default_baud_rate"] = json!(0);
            p["s_value_max"] = json!(0);
            p["origin"] = json!(origin);
            p["preferred_default_origin"] = json!(origin);
            let parsed = parse_declarative_profile(p.to_string().as_bytes()).unwrap();
            assert_eq!(parsed.origin, origin);
            assert_eq!(parsed.preferred_default_origin.as_deref(), Some(origin));
        }

        // Front-right / bottom-right remain rejected until supported.
        for unsupported in ["bottom_right", "front_right"] {
            let mut p = sample_declarative_profile();
            p["origin"] = json!(unsupported);
            let err = parse_declarative_profile(p.to_string().as_bytes()).unwrap_err();
            assert!(err.contains("top_right"), "{err}");
        }
    }
}
