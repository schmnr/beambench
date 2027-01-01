//! Device profile importer for `.lbdev`, `.lbzip`, and `.lbvendor` files.
//! No machine or application settings state is changed here.
//!
//! Format field mappings are informed by MIT-licensed PiLight
//! (`src/lib/lbdev.ts` and `src/lib/lbvendor.ts`, commit `1aed62f`), hardened
//! with bounded archive/JSON parsing, strict controller classification, and
//! pre-import review reporting for Beam Bench.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::galvo::GalvoProfileSettings;
use crate::machine_profile::{BSL_MAX_SPEED_MM_MIN, MachineProfile, ScanningOffsetEntry};
use crate::workspace::WorkspaceOrigin;

/// Maximum raw file or archive size accepted by the importer (16 MiB).
pub const MAX_DEVICE_FILE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum number of entries allowed inside a `.lbzip` or `.lbvendor` archive.
pub const MAX_ZIP_ENTRIES: usize = 256;
/// Maximum decompressed size of a single archive entry (4 MiB).
pub const MAX_ZIP_ENTRY_UNCOMPRESSED_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum total decompressed bytes read across an entire archive (16 MiB).
pub const MAX_ZIP_TOTAL_UNCOMPRESSED_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum number of devices parsed across a single import.
pub const MAX_DEVICES_PER_IMPORT: usize = 256;

const MAX_BED_DIMENSION_MM: f64 = 100_000.0;
const MAX_GANTRY_SPEED_MM_MIN: f64 = 600_000.0;
const MIN_BAUD_RATE: u32 = 1_200;
const MAX_BAUD_RATE: u32 = 4_000_000;

/// Detected input container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceFileFormat {
    Lbdev,
    Lbzip,
    Lbvendor,
}

/// Beam Bench controller family inferred from a device entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportedControllerFamily {
    Grbl,
    Marlin,
    Smoothieware,
    Ruida,
    Bsl,
    Jcz,
    Unsupported,
}

/// Support level for the mapped Beam Bench adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportedControllerSupport {
    Supported,
    Experimental,
    Unsupported,
}

/// Optional vendor metadata extracted from `vendor.json` inside `.lbvendor` bundles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceFileVendorMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_url: Option<String>,
}

/// Pre-import review record for one parsed device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedDeviceReview {
    pub source_file: String,
    pub display_name: String,
    pub source_controller: String,
    pub controller_family: ImportedControllerFamily,
    pub firmware_type: String,
    pub support_status: ImportedControllerSupport,
    pub importable: bool,
    /// False when a size or mirror flag was missing or the corner needed a fallback.
    #[serde(default)]
    pub explicit_geometry: bool,
    /// Values present in the source. A safe import default must never be
    /// mistaken for evidence about a device's actual settings.
    #[serde(default)]
    pub source_baud: Option<u32>,
    #[serde(default)]
    pub source_s_scale: Option<u32>,
    #[serde(default)]
    pub source_auto_home: Option<bool>,
    pub found: Vec<String>,
    pub warnings: Vec<String>,
    pub redacted_macro_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<MachineProfile>,
}

/// Structured pre-import review returned to the caller before saving profiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceFileImportReport {
    pub format: DeviceFileFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<DeviceFileVendorMetadata>,
    pub devices: Vec<ImportedDeviceReview>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct ControllerMapping {
    family: ImportedControllerFamily,
    firmware_type: &'static str,
    support: ImportedControllerSupport,
    constant_power_m3: bool,
    custom_gcode_dialect: bool,
    adapter_label: &'static str,
}

/// Parse raw bytes from a `.lbdev`, `.lbzip`, or `.lbvendor` file.
pub fn parse_device_file_bytes(
    bytes: &[u8],
    file_name: Option<&str>,
) -> Result<DeviceFileImportReport, String> {
    if bytes.len() > MAX_DEVICE_FILE_BYTES {
        return Err("Device file exceeds the 16 MiB limit".into());
    }
    if bytes.is_empty() {
        return Err("Device file is empty".into());
    }

    let ext = file_name
        .and_then(|name| name.rsplit('.').next())
        .map(|s| s.to_ascii_lowercase());

    match ext.as_deref() {
        Some("lbvendor") => parse_lbvendor_bytes(bytes),
        Some("lbzip") => parse_lbzip_bytes(bytes),
        Some("lbdev") => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| "Device file is not valid UTF-8 JSON".to_string())?;
            parse_lbdev_json_with_source(text, file_name.unwrap_or("device.lbdev"))
        }
        _ => {
            if is_zip_magic(bytes) {
                parse_zip_auto(bytes)
            } else {
                let text = std::str::from_utf8(bytes).map_err(|_| {
                    "Device file is neither a valid ZIP bundle nor UTF-8 JSON".to_string()
                })?;
                parse_lbdev_json_with_source(text, file_name.unwrap_or("device.lbdev"))
            }
        }
    }
}

/// Parse a standalone `.lbdev` UTF-8 JSON string (optional UTF-8 BOM allowed).
pub fn parse_lbdev_json(json: &str) -> Result<DeviceFileImportReport, String> {
    parse_lbdev_json_with_source(json, "device.lbdev")
}

/// Parse a `.lbzip` ZIP bundle containing one or more `.lbdev` files.
pub fn parse_lbzip_bytes(bytes: &[u8]) -> Result<DeviceFileImportReport, String> {
    parse_zip_bundle(bytes, DeviceFileFormat::Lbzip)
}

/// Parse a `.lbvendor` ZIP bundle containing optional vendor metadata,
/// optional manifest, and one or more `.lbdev` files.
pub fn parse_lbvendor_bytes(bytes: &[u8]) -> Result<DeviceFileImportReport, String> {
    parse_zip_bundle(bytes, DeviceFileFormat::Lbvendor)
}

fn is_zip_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
}

fn parse_lbdev_json_with_source(
    json: &str,
    source_file: &str,
) -> Result<DeviceFileImportReport, String> {
    if json.len() > MAX_DEVICE_FILE_BYTES {
        return Err("Device file exceeds the 16 MiB limit".into());
    }
    let mut devices = Vec::new();
    parse_lbdev_into(json, source_file, &mut devices)?;
    if devices.is_empty() {
        return Err("Device file contains no devices".into());
    }
    Ok(DeviceFileImportReport {
        format: DeviceFileFormat::Lbdev,
        vendor: None,
        devices,
        warnings: Vec::new(),
    })
}

fn parse_zip_auto(bytes: &[u8]) -> Result<DeviceFileImportReport, String> {
    let entries = read_validated_zip_entries(bytes)?;
    let is_vendor = entries.vendor_json.is_some() || entries.manifest_json.is_some();
    let format = if is_vendor {
        DeviceFileFormat::Lbvendor
    } else {
        DeviceFileFormat::Lbzip
    };
    build_report_from_zip(entries, format)
}

fn parse_zip_bundle(
    bytes: &[u8],
    format: DeviceFileFormat,
) -> Result<DeviceFileImportReport, String> {
    if bytes.len() > MAX_DEVICE_FILE_BYTES {
        return Err("Device archive exceeds the 16 MiB limit".into());
    }
    let entries = read_validated_zip_entries(bytes)?;
    build_report_from_zip(entries, format)
}

struct ExtractedZipBundle {
    vendor_json: Option<String>,
    manifest_json: Option<String>,
    lbdev_files: BTreeMap<String, String>,
    ignored_lbprefs: bool,
}

fn read_validated_zip_entries(bytes: &[u8]) -> Result<ExtractedZipBundle, String> {
    if bytes.len() > MAX_DEVICE_FILE_BYTES {
        return Err("Device archive exceeds the 16 MiB limit".into());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Invalid ZIP device archive: {e}"))?;

    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "Device archive exceeds the {MAX_ZIP_ENTRIES} entry limit"
        ));
    }

    let mut total_uncompressed: u64 = 0;
    let mut vendor_json: Option<String> = None;
    let mut manifest_json: Option<String> = None;
    let mut lbdev_files: BTreeMap<String, String> = BTreeMap::new();
    let mut ignored_lbprefs = false;

    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|e| format!("Failed to read archive entry {index}: {e}"))?;
        let raw_name = entry
            .name()
            .map_err(|e| format!("Archive entry {index} has an invalid name: {e}"))?
            .into_owned();

        validate_zip_entry_path(&raw_name, entry.enclosed_name().is_some())?;

        if entry.is_dir() || is_macos_metadata_path(&raw_name) {
            continue;
        }

        let normalized = normalize_archive_path(&raw_name);
        let lower = normalized.to_ascii_lowercase();
        let file_name_lower = lower.rsplit('/').next().unwrap_or(&lower);

        if file_name_lower == "settings.lbprefs" || file_name_lower.ends_with(".lbprefs") {
            ignored_lbprefs = true;
            continue;
        }

        let want_vendor = file_name_lower == "vendor.json";
        let want_manifest = file_name_lower == "lightburnsoftware.json";
        let want_lbdev = file_name_lower.ends_with(".lbdev");

        if !want_vendor && !want_manifest && !want_lbdev {
            continue;
        }

        if entry.size() > MAX_ZIP_ENTRY_UNCOMPRESSED_BYTES {
            return Err(format!(
                "Archive entry '{normalized}' exceeds the 4 MiB decompressed size limit"
            ));
        }

        let text = read_bounded_utf8_entry(entry, &normalized, &mut total_uncompressed)?;

        if want_vendor {
            if vendor_json.is_none() {
                vendor_json = Some(text);
            }
        } else if want_manifest {
            if manifest_json.is_none() {
                manifest_json = Some(text);
            }
        } else if want_lbdev {
            lbdev_files.insert(normalized, text);
        }
    }

    Ok(ExtractedZipBundle {
        vendor_json,
        manifest_json,
        lbdev_files,
        ignored_lbprefs,
    })
}

fn validate_zip_entry_path(raw_name: &str, enclosed_ok: bool) -> Result<(), String> {
    if !enclosed_ok
        || raw_name.is_empty()
        || raw_name.contains('\0')
        || raw_name.starts_with('/')
        || raw_name.starts_with('\\')
    {
        return Err(format!("Archive contains an unsafe path: '{raw_name}'"));
    }
    let normalized = raw_name.replace('\\', "/");
    if normalized.split('/').any(|part| part == "..") {
        return Err(format!("Archive contains path traversal: '{raw_name}'"));
    }
    // Reject Windows drive prefixes such as `C:...`.
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!("Archive contains an absolute path: '{raw_name}'"));
    }
    Ok(())
}

fn is_macos_metadata_path(raw_name: &str) -> bool {
    let normalized = raw_name.replace('\\', "/");
    normalized.starts_with("__MACOSX/")
        || normalized
            .rsplit('/')
            .next()
            .is_some_and(|base| base.starts_with("._"))
}

fn normalize_archive_path(raw_name: &str) -> String {
    let normalized = raw_name.replace('\\', "/");
    normalized
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

fn read_bounded_utf8_entry<R: Read>(
    entry: R,
    entry_name: &str,
    total_uncompressed: &mut u64,
) -> Result<String, String> {
    let mut buf = Vec::new();
    entry
        .take(MAX_ZIP_ENTRY_UNCOMPRESSED_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed to decompress '{entry_name}': {e}"))?;

    if (buf.len() as u64) > MAX_ZIP_ENTRY_UNCOMPRESSED_BYTES {
        return Err(format!(
            "Archive entry '{entry_name}' exceeds the 4 MiB decompressed size limit"
        ));
    }

    *total_uncompressed = total_uncompressed.saturating_add(buf.len() as u64);
    if *total_uncompressed > MAX_ZIP_TOTAL_UNCOMPRESSED_BYTES {
        return Err("Device archive exceeds the 16 MiB total decompressed size limit".into());
    }

    String::from_utf8(buf)
        .map_err(|_| format!("Archive entry '{entry_name}' is not valid UTF-8 text"))
}

fn build_report_from_zip(
    bundle: ExtractedZipBundle,
    format: DeviceFileFormat,
) -> Result<DeviceFileImportReport, String> {
    let mut archive_warnings = Vec::new();
    if bundle.ignored_lbprefs {
        archive_warnings.push(
            "Ignored settings.lbprefs (application preferences are not imported).".to_string(),
        );
    }

    let vendor = match (&format, bundle.vendor_json.as_deref()) {
        (DeviceFileFormat::Lbvendor, Some(raw)) => match parse_vendor_metadata(raw) {
            Ok(meta) => meta,
            Err(err) => {
                archive_warnings.push(format!("Ignored malformed vendor.json: {err}"));
                None
            }
        },
        _ => None,
    };

    let manifest_targets = match (&format, bundle.manifest_json.as_deref()) {
        (DeviceFileFormat::Lbvendor, Some(raw)) => match parse_vendor_manifest_device_paths(raw) {
            Ok(paths) => paths,
            Err(err) => {
                archive_warnings.push(format!("Ignored malformed vendor manifest: {err}"));
                Vec::new()
            }
        },
        _ => Vec::new(),
    };

    let ordered_files: Vec<(String, &str)> = if !manifest_targets.is_empty() {
        let mut selected = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for target in manifest_targets {
            if let Some((matched_key, content)) = find_archive_lbdev(&bundle.lbdev_files, &target) {
                if seen.insert(matched_key.clone()) {
                    selected.push((matched_key, content));
                }
            } else {
                archive_warnings.push(format!(
                    "Vendor manifest referenced device file '{target}', which was not found in the archive."
                ));
            }
        }
        if selected.is_empty() {
            bundle
                .lbdev_files
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str()))
                .collect()
        } else {
            selected
        }
    } else {
        bundle
            .lbdev_files
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str()))
            .collect()
    };

    if ordered_files.is_empty() {
        return Err("Archive contains no .lbdev device files".into());
    }

    let mut devices = Vec::new();
    for (source_file, content) in ordered_files {
        parse_lbdev_into(content, &source_file, &mut devices)?;
    }

    if devices.is_empty() {
        return Err("Archive contains no device entries".into());
    }

    Ok(DeviceFileImportReport {
        format,
        vendor,
        devices,
        warnings: archive_warnings,
    })
}

fn find_archive_lbdev<'a>(
    files: &'a BTreeMap<String, String>,
    target: &str,
) -> Option<(String, &'a str)> {
    let target_norm = normalize_archive_path(target).to_ascii_lowercase();
    if let Some((key, val)) = files
        .iter()
        .find(|(k, _)| k.to_ascii_lowercase() == target_norm)
    {
        return Some((key.clone(), val.as_str()));
    }
    let target_base = target_norm.rsplit('/').next().unwrap_or(&target_norm);
    let matches: Vec<_> = files
        .iter()
        .filter(|(k, _)| {
            k.to_ascii_lowercase()
                .rsplit('/')
                .next()
                .is_some_and(|base| base == target_base)
        })
        .collect();
    if matches.len() == 1 {
        Some((matches[0].0.clone(), matches[0].1.as_str()))
    } else {
        None
    }
}

fn parse_vendor_metadata(raw: &str) -> Result<Option<DeviceFileVendorMetadata>, String> {
    let val: Value =
        serde_json::from_str(strip_bom(raw)).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "expected JSON object".to_string())?;
    let vendor_name = non_empty_string_any(obj, &["vendor_name", "VendorName", "name"]);
    let vendor_url = non_empty_string_any(obj, &["vendor_url", "VendorUrl", "url"]);
    let support_url = non_empty_string_any(obj, &["support_url", "SupportUrl"]);
    if vendor_name.is_none() && vendor_url.is_none() && support_url.is_none() {
        Ok(None)
    } else {
        Ok(Some(DeviceFileVendorMetadata {
            vendor_name,
            vendor_url,
            support_url,
        }))
    }
}

fn parse_vendor_manifest_device_paths(raw: &str) -> Result<Vec<String>, String> {
    let val: Value =
        serde_json::from_str(strip_bom(raw)).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "expected JSON object".to_string())?;

    let manifest_entries = obj
        .get("LightBurnSoftware")
        .and_then(Value::as_object)
        .and_then(|lb| lb.get("manifest"))
        .and_then(Value::as_array)
        .or_else(|| {
            obj.get("LightBurnSoftware.manifest")
                .and_then(Value::as_array)
        })
        .or_else(|| obj.get("manifest").and_then(Value::as_array));

    let Some(entries) = manifest_entries else {
        return Ok(Vec::new());
    };

    let mut targets = Vec::new();
    for entry in entries {
        let Some(item) = entry.as_object() else {
            continue;
        };
        let action = non_empty_string_any(item, &["action", "Action"]).unwrap_or_default();
        if !action.to_ascii_lowercase().contains("device") {
            continue;
        }
        let Some(path) = non_empty_string_any(
            item,
            &[
                "file", "File", "path", "Path", "filename", "Filename", "source", "Source",
            ],
        ) else {
            continue;
        };
        if path.contains("..")
            || path.starts_with('/')
            || path.starts_with('\\')
            || path.contains('\0')
        {
            return Err(format!("unsafe manifest path '{path}'"));
        }
        targets.push(path);
    }
    Ok(targets)
}

fn strip_bom(input: &str) -> &str {
    input.trim_start_matches('\u{feff}')
}

fn parse_lbdev_into(
    json: &str,
    source_file: &str,
    out: &mut Vec<ImportedDeviceReview>,
) -> Result<(), String> {
    let root: Value = serde_json::from_str(strip_bom(json))
        .map_err(|e| format!("Invalid device file JSON in '{source_file}': {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| format!("Device file '{source_file}' must be a JSON object"))?;
    let list = obj
        .get("DeviceList")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("Device file '{source_file}' is missing a 'DeviceList' array"))?;

    for (index, item) in list.iter().enumerate() {
        if out.len() >= MAX_DEVICES_PER_IMPORT {
            return Err(format!(
                "Device file exceeds the {MAX_DEVICES_PER_IMPORT} device limit"
            ));
        }
        let device = item.as_object().ok_or_else(|| {
            format!(
                "Device entry {} in '{source_file}' is not a JSON object",
                index + 1
            )
        })?;
        out.push(convert_device_object(device, source_file));
    }

    Ok(())
}

fn convert_device_object(
    device: &serde_json::Map<String, Value>,
    source_file: &str,
) -> ImportedDeviceReview {
    let raw_display_name = non_empty_string(device, "DisplayName");
    let raw_name = non_empty_string(device, "Name");
    let raw_profile_path = non_empty_string(device, "ProfilePath");

    let display_name = raw_display_name
        .clone()
        .or_else(|| raw_name.clone())
        .or_else(|| raw_profile_path.clone())
        .unwrap_or_else(|| "Imported Device".to_string());

    let source_controller = raw_name
        .clone()
        .or_else(|| raw_profile_path.clone())
        .or_else(|| raw_display_name.clone())
        .unwrap_or_else(|| "Unknown".to_string());

    let mapping = classify_controller(
        raw_name.as_deref(),
        raw_profile_path.as_deref(),
        raw_display_name.as_deref(),
    );

    let settings = device.get("Settings").and_then(Value::as_object);

    let mut found = Vec::new();
    let mut warnings = Vec::new();
    let mut notes_extra = Vec::new();

    // Always report controller classification clearly.
    found.push(format!(
        "Controller: {} ({})",
        mapping.adapter_label, mapping.firmware_type
    ));

    // Check CommPort (both top-level and under Settings) — ALWAYS strip/ignore!
    let comm_port = non_empty_string(device, "CommPort")
        .or_else(|| settings.and_then(|s| non_empty_string(s, "CommPort")));
    if let Some(port) = comm_port {
        warnings.push(format!(
            "Ignored saved port '{port}' — select your active port when connecting."
        ));
    }

    // Check transport type.
    if let Some(transport) = non_empty_string(device, "Type") {
        let lower = transport.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "tcp" | "ethernet" | "network" | "udp" | "packet/usb"
        ) {
            found.push(format!("Transport: {transport}"));
            warnings.push(format!(
                "Saved {transport} connection target is not imported automatically — configure the connection when connecting."
            ));
        } else {
            found.push(format!("Transport: {transport}"));
        }
    }

    // Check AllowComms.
    if settings.and_then(|s| bool_value(s, "AllowComms")) == Some(false) {
        warnings
            .push("Device was configured for file-only output (AllowComms is false).".to_string());
    }

    // Check macros (modern array + legacy Settings.Macro0..9) and ALWAYS redact Wi-Fi secrets.
    let (mut redacted_macro_count, safe_macro_count) = inspect_macros(device, settings);
    if redacted_macro_count > 0 {
        warnings.push(format!(
            "Redacted {redacted_macro_count} macro(s) containing Wi-Fi or password credentials."
        ));
    }
    if safe_macro_count > 0 {
        warnings.push(format!(
            "{safe_macro_count} device macro(s) were not imported into Beam Bench's global macro library."
        ));
    }

    // If controller is unsupported, NEVER silently downgrade to GRBL!
    if mapping.support == ImportedControllerSupport::Unsupported {
        warnings.insert(
            0,
            format!(
                "Controller '{source_controller}' is not supported by Beam Bench and cannot be imported."
            ),
        );
        return ImportedDeviceReview {
            source_file: source_file.to_string(),
            display_name,
            source_controller,
            controller_family: mapping.family,
            firmware_type: mapping.firmware_type.to_string(),
            support_status: mapping.support,
            importable: false,
            explicit_geometry: false,
            source_baud: None,
            source_s_scale: None,
            source_auto_home: None,
            found,
            warnings,
            redacted_macro_count,
            profile: None,
        };
    }

    if mapping.support == ImportedControllerSupport::Experimental {
        warnings.push(format!(
            "Beam Bench's {} adapter is Experimental. Verify all settings carefully before running live jobs.",
            mapping.adapter_label
        ));
    }
    if mapping.custom_gcode_dialect {
        warnings.push(format!(
            "Source used '{source_controller}'; mapped to Beam Bench GRBL. Verify custom G-code commands and power scaling before running jobs."
        ));
    }

    let is_galvo = matches!(
        mapping.family,
        ImportedControllerFamily::Bsl | ImportedControllerFamily::Jcz
    );
    let is_ruida = mapping.family == ImportedControllerFamily::Ruida;

    let mut profile = MachineProfile {
        name: display_name.clone(),
        firmware_type: mapping.firmware_type.to_string(),
        connection_preference: None,
        home_on_connect: false,
        frame_continuously: is_galvo,
        ..MachineProfile::default()
    };

    // Dimensions (mm).
    let default_dim = if is_galvo { 110.0 } else { 200.0 };
    let width = number_value(device, "Width")
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= MAX_BED_DIMENSION_MM);
    let height = number_value(device, "Height")
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= MAX_BED_DIMENSION_MM);
    match (width, height) {
        (Some(w), Some(h)) => {
            profile.bed_width_mm = w;
            profile.bed_height_mm = h;
            found.push(format!(
                "Bed size: {} x {} mm",
                format_num(w),
                format_num(h)
            ));
        }
        _ => {
            let w = width.unwrap_or(default_dim);
            let h = height.unwrap_or(default_dim);
            profile.bed_width_mm = w;
            profile.bed_height_mm = h;
            warnings.push(format!(
                "Missing or invalid bed dimensions; defaulted to {} x {} mm.",
                format_num(w),
                format_num(h)
            ));
        }
    }

    // Origin mapping from MirrorX / MirrorY.
    let mirror_x = bool_value(device, "MirrorX").unwrap_or(false);
    let mirror_y = bool_value(device, "MirrorY").unwrap_or(false);
    match (mirror_x, mirror_y) {
        (false, false) => {
            profile.origin = WorkspaceOrigin::BottomLeft;
            found.push("Origin: Front-left (bottom-left)".to_string());
        }
        (false, true) => {
            profile.origin = WorkspaceOrigin::TopLeft;
            found.push("Origin: Rear-left (top-left)".to_string());
        }
        (true, true) => {
            profile.origin = WorkspaceOrigin::TopRight;
            found.push("Origin: Rear-right (top-right)".to_string());
        }
        (true, false) => {
            profile.origin = WorkspaceOrigin::BottomLeft;
            found.push("Origin: Front-right -> mapped to bottom-left".to_string());
            warnings.push(
                "Source origin was front-right (MirrorX); Beam Bench does not yet support front-right origins (set to bottom-left). Verify workspace orientation before running jobs."
                    .to_string(),
            );
        }
    }

    // HomeOnStartup: enable homing capability, keep home_on_connect false for safety.
    if let Some(home_on_startup) = bool_value(device, "HomeOnStartup") {
        profile.homing_enabled = home_on_startup;
        profile.home_on_connect = false;
        if home_on_startup {
            found.push("Homing: enabled".to_string());
            warnings.push(
                "Home on startup was enabled in the source file; homing is enabled on this profile, while automatic home-on-connect remains off until you enable it."
                    .to_string(),
            );
        } else {
            found.push("Homing: disabled".to_string());
        }
    }

    // EnableProcessOffset warning.
    if bool_value(device, "EnableProcessOffset") == Some(true) {
        warnings.push(
            "Process/pointer offset was enabled in the source file and was not imported automatically."
                .to_string(),
        );
    }

    // Constant power (M3) from GRBL-M3.
    if mapping.constant_power_m3 {
        profile.use_constant_power = true;
        found.push("Constant power mode (M3)".to_string());
    }

    // ReverseIntervalCompensation / ReverseIntervals -> Beam Bench scanning offsets.
    let reverse_enabled = bool_value(device, "ReverseIntervalCompensation")
        .or_else(|| settings.and_then(|s| bool_value(s, "ReverseIntervalCompensation")))
        .unwrap_or(false);
    let reverse_intervals = device
        .get("ReverseIntervals")
        .and_then(Value::as_array)
        .or_else(|| {
            settings
                .and_then(|s| s.get("ReverseIntervals"))
                .and_then(Value::as_array)
        });
    if let Some(intervals) = reverse_intervals {
        let mut mapped_offsets = Vec::new();
        let mut saw_timing_delays = false;
        for entry in intervals {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let speed_mm_s = number_value(obj, "Speed");
            let shift_mm = number_value(obj, "LineShift")
                .or_else(|| number_value(obj, "Shift"))
                .or_else(|| number_value(obj, "Offset"));
            if number_value(obj, "StartDelay").is_some_and(|v| v != 0.0)
                || number_value(obj, "EndDelay").is_some_and(|v| v != 0.0)
            {
                saw_timing_delays = true;
            }
            if let (Some(speed), Some(shift)) = (speed_mm_s, shift_mm)
                && speed.is_finite()
                && speed > 0.0
                && shift.is_finite()
            {
                mapped_offsets.push(ScanningOffsetEntry {
                    speed_mm_min: speed * 60.0,
                    offset_mm: shift,
                });
            }
        }
        if !mapped_offsets.is_empty() {
            profile.enable_scanning_offset = reverse_enabled;
            let count = mapped_offsets.len();
            profile.scanning_offsets = mapped_offsets;
            found.push(format!(
                "Scanning offsets: {count} entry/entries ({})",
                if reverse_enabled {
                    "enabled"
                } else {
                    "disabled"
                }
            ));
            warnings.push(
                "Imported scanning offset entries (converted from mm/s to mm/min); verify on a test pattern before production."
                    .to_string(),
            );
        } else if reverse_enabled || !intervals.is_empty() {
            warnings.push(
                "Reverse interval compensation entries could not be mapped automatically; recalibrate scanning offsets in Beam Bench."
                    .to_string(),
            );
        }
        if saw_timing_delays {
            warnings.push(
                "Scanning start/end timing delays are not mapped; only linear line-shift offsets are imported."
                    .to_string(),
            );
        }
    } else if reverse_enabled {
        warnings.push(
            "Reverse interval compensation was enabled in the source file without an offset table; configure scanning offsets manually."
                .to_string(),
        );
    }

    // Settings object fields.
    if let Some(s) = settings {
        if let Some(baud) = u32_value(s, "BaudRate") {
            if (MIN_BAUD_RATE..=MAX_BAUD_RATE).contains(&baud) {
                profile.default_baud_rate = baud;
                found.push(format!("Baud rate: {baud}"));
            } else {
                warnings.push(format!(
                    "Ignored out-of-range baud rate {baud}; kept default {}.",
                    profile.default_baud_rate
                ));
            }
        }

        if let Some(s_scale) = u32_value(s, "S_Scale") {
            if s_scale > 0 {
                profile.s_value_max = s_scale;
                found.push(format!("S-value max: {s_scale}"));
            } else {
                warnings.push("Ignored zero S_Scale; kept default S-value max 1000.".to_string());
            }
        }

        if bool_value(s, "EnableZ") == Some(true) {
            if is_ruida {
                profile.supports_z_moves = false;
                warnings.push(
                    "EnableZ was set in the source file; Ruida profiles require choosing the Z or U lift-table channel manually."
                        .to_string(),
                );
            } else if is_galvo {
                profile.supports_z_moves = false;
                warnings.push(
                    "EnableZ was set in the source file; configure galvo focus lift through Galvo Setup."
                        .to_string(),
                );
            } else {
                profile.supports_z_moves = true;
                found.push("Z-axis moves: enabled".to_string());
            }
        }

        if bool_value(s, "NegativeZ") == Some(true) {
            warnings.push(
                "Negative Z direction setting is not mapped automatically; verify Z axis polarity before enabling Z moves."
                    .to_string(),
            );
        }

        // Max speed (mm/s -> mm/min).
        let speed_mm_s = number_value(s, "Sim_MaxSpeedX")
            .or_else(|| number_value(s, "Sim_MaxSpeedY"))
            .or_else(|| number_value(s, "Sim_RapidSpeed"));
        if let Some(mm_s) = speed_mm_s {
            let mm_min = mm_s * 60.0;
            let max_allowed = if is_galvo {
                BSL_MAX_SPEED_MM_MIN
            } else {
                MAX_GANTRY_SPEED_MM_MIN
            };
            if mm_min.is_finite() && mm_min > 0.0 && mm_min <= max_allowed {
                profile.max_speed_mm_min = mm_min;
                found.push(format!(
                    "Max speed: {} mm/min ({} mm/s)",
                    format_num(mm_min),
                    format_num(mm_s)
                ));
            } else {
                warnings.push(format!(
                    "Ignored invalid speed value ({mm_s} mm/s); kept default speed."
                ));
            }
        } else if is_galvo {
            profile.max_speed_mm_min = BSL_MAX_SPEED_MM_MIN;
        }

        // Acceleration (mm/s²).
        if let Some(accel) =
            number_value(s, "Sim_MaxAccelX").or_else(|| number_value(s, "Sim_MaxAccelY"))
            && accel.is_finite()
            && accel > 0.0
        {
            profile.acceleration_mm_s2 = accel;
            found.push(format!("Acceleration: {} mm/s²", format_num(accel)));
        }

        // Custom GCodeBlocks.
        if let Some(blocks) = s.get("GCodeBlocks").and_then(Value::as_object) {
            map_gcode_blocks(
                blocks,
                &mut profile,
                &mut found,
                &mut warnings,
                &mut notes_extra,
                &mut redacted_macro_count,
            );
        }
    } else if is_galvo {
        profile.max_speed_mm_min = BSL_MAX_SPEED_MM_MIN;
    }

    // Populate galvo settings skeleton for BSL / JCZ so Beam Bench treats the
    // machine as a galvo profile while warning that calibration is still required.
    if is_galvo {
        profile.galvo = Some(GalvoProfileSettings {
            field_width_mm: profile.bed_width_mm,
            field_height_mm: profile.bed_height_mm,
            other_bsl_machine: mapping.family == ImportedControllerFamily::Bsl,
            ..GalvoProfileSettings::default()
        });
        warnings.push(
            "Galvo lens correction, mirror timing, and laser source limits are not imported from device files and must be configured before marking."
                .to_string(),
        );
    }

    // Build neutral profile notes (never containing redacted macros).
    let mut notes = format!(
        "Imported from device file ({source_file}). Source controller: {source_controller}. Verify dimensions, origin, speeds, and custom G-code before use."
    );
    if !notes_extra.is_empty() {
        notes.push_str("\n\nUnmapped G-code blocks (for reference only, not executed):\n");
        notes.push_str(&notes_extra.join("\n"));
    }
    profile.notes = notes;

    ImportedDeviceReview {
        source_file: source_file.to_string(),
        display_name,
        source_controller,
        controller_family: mapping.family,
        firmware_type: mapping.firmware_type.to_string(),
        support_status: mapping.support,
        importable: true,
        source_baud: settings.and_then(|s| u32_value(s, "BaudRate")),
        source_s_scale: settings.and_then(|s| u32_value(s, "S_Scale")),
        source_auto_home: bool_value(device, "HomeOnStartup"),
        explicit_geometry: width.is_some()
            && height.is_some()
            && bool_value(device, "MirrorX").is_some()
            && bool_value(device, "MirrorY").is_some()
            && (!mirror_x || mirror_y),
        found,
        warnings,
        redacted_macro_count,
        profile: Some(profile),
    }
}

fn map_gcode_blocks(
    blocks: &serde_json::Map<String, Value>,
    profile: &mut MachineProfile,
    found: &mut Vec<String>,
    warnings: &mut Vec<String>,
    notes_extra: &mut Vec<String>,
    redacted_macro_count: &mut usize,
) {
    let mut any_custom = false;

    let mut header_parts = Vec::new();
    for key in ["header", "start_user"] {
        if let Some(val) = non_empty_string(blocks, key) {
            any_custom = true;
            if contains_sensitive_macro_text(&val) {
                *redacted_macro_count += 1;
                warnings.push(format!(
                    "Redacted custom G-code block '{key}' matching Wi-Fi/credential patterns."
                ));
            } else {
                header_parts.push(val);
            }
        }
    }

    let mut footer_parts = Vec::new();
    for key in ["end_user", "end_cmd"] {
        if let Some(val) = non_empty_string(blocks, key) {
            any_custom = true;
            if contains_sensitive_macro_text(&val) {
                *redacted_macro_count += 1;
                warnings.push(format!(
                    "Redacted custom G-code block '{key}' matching Wi-Fi/credential patterns."
                ));
            } else {
                footer_parts.push(val);
            }
        }
    }

    let mut air_on = None;
    if let Some(val) = non_empty_string(blocks, "air_on") {
        any_custom = true;
        if contains_sensitive_macro_text(&val) {
            *redacted_macro_count += 1;
            warnings.push(
                "Redacted custom G-code block 'air_on' matching Wi-Fi/credential patterns."
                    .to_string(),
            );
        } else {
            air_on = Some(val);
        }
    }

    let mut air_off = None;
    if let Some(val) = non_empty_string(blocks, "air_off") {
        any_custom = true;
        if contains_sensitive_macro_text(&val) {
            *redacted_macro_count += 1;
            warnings.push(
                "Redacted custom G-code block 'air_off' matching Wi-Fi/credential patterns."
                    .to_string(),
            );
        } else {
            air_off = Some(val);
        }
    }

    if !header_parts.is_empty() {
        profile.job_header_gcode = header_parts.join("\n");
        found.push("Start G-code imported".to_string());
    }
    if !footer_parts.is_empty() {
        profile.job_footer_gcode = footer_parts.join("\n");
        found.push("End G-code imported".to_string());
    }
    if let Some(cmd) = air_on {
        profile.air_assist_on_gcode = cmd.clone();
        found.push(format!("Air assist on G-code: {cmd}"));
    }
    if let Some(cmd) = air_off {
        profile.air_assist_off_gcode = cmd.clone();
        found.push(format!("Air assist off G-code: {cmd}"));
    }

    let mut unmapped_keys = Vec::new();
    for key in ["fire_on", "move_rapid", "print_progress"] {
        if let Some(val) = non_empty_string(blocks, key) {
            if contains_sensitive_macro_text(&val) {
                *redacted_macro_count += 1;
                warnings.push(format!(
                    "Redacted custom G-code block '{key}' matching Wi-Fi/credential patterns."
                ));
            } else {
                notes_extra.push(format!("{key}:\n{val}"));
                unmapped_keys.push(key);
            }
            any_custom = true;
        }
    }

    if !unmapped_keys.is_empty() {
        warnings.push(format!(
            "Unmapped custom G-code blocks ({}) were saved to profile notes for manual review.",
            unmapped_keys.join(", ")
        ));
    }
    if any_custom {
        warnings.push(
            "Custom G-code blocks were found; review Start/End G-code and Air Assist commands carefully before running a job."
                .to_string(),
        );
    }
}

fn inspect_macros(
    device: &serde_json::Map<String, Value>,
    settings: Option<&serde_json::Map<String, Value>>,
) -> (usize, usize) {
    let mut redacted = 0usize;
    let mut safe = 0usize;

    // Modern `Macros`: [{ "Content": "...", "Label": "..." }]
    if let Some(macros) = device.get("Macros").and_then(Value::as_array) {
        for item in macros {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let content = non_empty_string_any(obj, &["Content", "content"]);
            let label = non_empty_string_any(obj, &["Label", "label"]);
            if content.is_none() && label.is_none() {
                continue;
            }
            let is_sensitive = content
                .as_deref()
                .is_some_and(contains_sensitive_macro_text)
                || label.as_deref().is_some_and(contains_sensitive_macro_text);
            if is_sensitive {
                redacted += 1;
            } else if content.is_some() {
                safe += 1;
            }
        }
    }

    // Legacy `Settings.Macro0_Content`..`Macro9_Content` & `Macro0_Label`..`Macro9_Label`
    if let Some(s) = settings {
        for i in 0..10 {
            let content_key = format!("Macro{i}_Content");
            let label_key = format!("Macro{i}_Label");
            let content = non_empty_string(s, &content_key);
            let label = non_empty_string(s, &label_key);
            if content.is_none() && label.is_none() {
                continue;
            }
            let is_sensitive = content
                .as_deref()
                .is_some_and(contains_sensitive_macro_text)
                || label.as_deref().is_some_and(contains_sensitive_macro_text);
            if is_sensitive {
                redacted += 1;
            } else if content.is_some() {
                safe += 1;
            }
        }
    }

    (redacted, safe)
}

fn has_word_boundary_token(lower: &str, needle: &str, require_trailing_boundary: bool) -> bool {
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = lower[start..].find(needle) {
        let abs = start + pos;
        let leading_ok =
            abs == 0 || !(bytes[abs - 1].is_ascii_alphanumeric() || bytes[abs - 1] == b'_');
        let end = abs + needle.len();
        let trailing_ok = !require_trailing_boundary
            || end == bytes.len()
            || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if leading_ok && trailing_ok {
            return true;
        }
        start = abs + needle.len();
    }
    false
}

fn has_grbl_wifi_setting(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    for code in ["$73", "$74", "$75"] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(code) {
            let abs = start + pos;
            let mut cursor = abs + code.len();
            while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                cursor += 1;
            }
            if bytes.get(cursor) == Some(&b'=') {
                return true;
            }
            start = abs + code.len();
        }
    }
    false
}

/// Returns true if `text` matches Wi-Fi or credential macro patterns:
/// `password`, `passwd`, `passphrase`, `ssid`, Wi-Fi aliases, word-boundary `sta/` / `ap/`,
/// GRBL `$73=`/`$74=`/`$75=`, ESP3D `[ESP100]`/`[ESP101]`/`[ESP105]`/`[ESP106]`,
/// RepRap/Marlin `M587`/`M588`/`M589`, or `AT+CWJAP`/`AT+CWSAP` (case-insensitive).
pub fn contains_sensitive_macro_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "password",
        "passwd",
        "passphrase",
        "ssid",
        "wifipass",
        "wifikey",
        "wifi_pass",
        "wifi_pwd",
        "sta_pass",
        "ap_pass",
        "[esp100]",
        "[esp101]",
        "[esp105]",
        "[esp106]",
        "at+cwjap",
        "at+cwsap",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return true;
    }
    if has_grbl_wifi_setting(&lower) {
        return true;
    }
    if has_word_boundary_token(&lower, "sta/", false)
        || has_word_boundary_token(&lower, "ap/", false)
    {
        return true;
    }
    ["m587", "m588", "m589"]
        .iter()
        .any(|cmd| has_word_boundary_token(&lower, cmd, true))
}

fn classify_controller(
    name: Option<&str>,
    profile_path: Option<&str>,
    display_name: Option<&str>,
) -> ControllerMapping {
    // Only the most explicit field counts. When the controller is named but not
    // recognized, a user-chosen display name like "Workshop GRBL laser" must not
    // turn it into a supported machine.
    if let Some(mapping) = name
        .or(profile_path)
        .or(display_name)
        .and_then(classify_controller_token)
    {
        return mapping;
    }

    ControllerMapping {
        family: ImportedControllerFamily::Unsupported,
        firmware_type: "unknown",
        support: ImportedControllerSupport::Unsupported,
        constant_power_m3: false,
        custom_gcode_dialect: false,
        adapter_label: "Unsupported",
    }
}

fn classify_controller_token(raw: &str) -> Option<ControllerMapping> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    // Unsupported DSP controllers MUST be flagged rather than downgraded to GRBL.
    if lower.contains("topwisdom") || lower.contains("tl-") || lower.contains("tl4") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Unsupported,
            firmware_type: "topwisdom",
            support: ImportedControllerSupport::Unsupported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "TopWisdom",
        });
    }
    if lower.contains("trocen") || lower.contains("awc") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Unsupported,
            firmware_type: "trocen",
            support: ImportedControllerSupport::Unsupported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Trocen",
        });
    }

    // Supported / Beta / Experimental Beam Bench controllers.
    if lower.contains("ruida") || lower.contains("rdc") || lower.contains("rd644") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Ruida,
            firmware_type: "ruida",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Ruida",
        });
    }
    if lower.contains("smoothie") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Smoothieware,
            firmware_type: "smoothieware",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Smoothieware",
        });
    }
    if lower.contains("marlin") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Marlin,
            firmware_type: "marlin",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Marlin",
        });
    }
    if lower.contains("snapmaker") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Marlin,
            firmware_type: "snapmaker",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Snapmaker (Marlin)",
        });
    }
    if lower.contains("bsl") || lower.contains("seacad") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Bsl,
            firmware_type: "bsl",
            support: ImportedControllerSupport::Experimental,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "BSL Galvo",
        });
    }
    if lower.contains("ezcad")
        || lower.contains("jcz")
        || lower.contains("galvo")
        || lower.contains("lmc")
    {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Jcz,
            firmware_type: "jcz_lmc",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "JCZ Galvo",
        });
    }
    if lower.contains("grbl-m3") || lower.contains("grbl_m3") || lower.contains("grbl m3") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Grbl,
            firmware_type: "grbl",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: true,
            custom_gcode_dialect: false,
            adapter_label: "GRBL",
        });
    }
    if lower.contains("grblhal") || lower.contains("grbl-hal") || lower.contains("grbl_hal") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Grbl,
            firmware_type: "grbl_hal",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "grblHAL",
        });
    }
    if lower.contains("fluidnc") || lower.contains("fluid-nc") || lower.contains("fluid_nc") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Grbl,
            firmware_type: "fluid_nc",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "FluidNC",
        });
    }
    if lower.contains("grbl-lpc") || lower.contains("grbl_lpc") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Grbl,
            firmware_type: "grbl",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: true,
            adapter_label: "GRBL",
        });
    }
    // Explicitly unsupported G-code dialects MUST NOT fall back to GRBL.
    if lower.contains("custom gcode") || lower.contains("custom g-code") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Unsupported,
            firmware_type: "custom_gcode",
            support: ImportedControllerSupport::Unsupported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Unsupported",
        });
    }
    if lower.contains("linuxcnc") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Unsupported,
            firmware_type: "linuxcnc",
            support: ImportedControllerSupport::Unsupported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "Unsupported",
        });
    }
    if lower.contains("grbl") {
        return Some(ControllerMapping {
            family: ImportedControllerFamily::Grbl,
            firmware_type: "grbl",
            support: ImportedControllerSupport::Supported,
            constant_power_m3: false,
            custom_gcode_dialect: false,
            adapter_label: "GRBL",
        });
    }

    None
}

fn non_empty_string(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn non_empty_string_any(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| non_empty_string(map, key))
}

fn bool_value(map: &serde_json::Map<String, Value>, key: &str) -> Option<bool> {
    match map.get(key)? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|v| v != 0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn number_value(map: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    match map.get(key)? {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn u32_value(map: &serde_json::Map<String, Value>, key: &str) -> Option<u32> {
    let val = number_value(map, key)?;
    if val >= 0.0 && val <= u32::MAX as f64 && val.fract() == 0.0 {
        Some(val as u32)
    } else {
        None
    }
}

fn format_num(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, content) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(content).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn parses_grbl_device_with_settings_gcode_blocks_scanning_offsets_and_bom() {
        let json = "\u{feff}{
            \"DeviceList\": [
                {
                    \"DisplayName\": \"Sculpfun S30 Pro\",
                    \"Name\": \"GRBL\",
                    \"ProfilePath\": \"GRBL\",
                    \"Width\": 380,
                    \"Height\": 385,
                    \"MirrorX\": false,
                    \"MirrorY\": false,
                    \"Type\": \"Serial\",
                    \"CommPort\": \"COM7\",
                    \"HomeOnStartup\": true,
                    \"EnableProcessOffset\": true,
                    \"ReverseIntervalCompensation\": true,
                    \"ReverseIntervals\": [
                        { \"Speed\": 50, \"LineShift\": 0.12 },
                        { \"Speed\": 100, \"LineShift\": 0.24, \"StartDelay\": 2 }
                    ],
                    \"Settings\": {
                        \"BaudRate\": 250000,
                        \"AllowComms\": false,
                        \"S_Scale\": 1000,
                        \"EnableZ\": true,
                        \"NegativeZ\": true,
                        \"Sim_MaxSpeedX\": 100,
                        \"Sim_MaxAccelX\": 1500,
                        \"GCodeBlocks\": {
                            \"header\": \"G90\",
                            \"start_user\": \"M8\",
                            \"end_user\": \"M9\",
                            \"end_cmd\": \"G0 X0 Y0\",
                            \"air_on\": \"M8\",
                            \"air_off\": \"M9\",
                            \"fire_on\": \"M3 S10\"
                        }
                    }
                }
            ]
        }";

        let report = parse_lbdev_json(json).unwrap();
        assert_eq!(report.format, DeviceFileFormat::Lbdev);
        assert_eq!(report.devices.len(), 1);
        let dev = &report.devices[0];
        assert!(dev.importable);
        assert_eq!(dev.display_name, "Sculpfun S30 Pro");
        assert_eq!(dev.controller_family, ImportedControllerFamily::Grbl);
        assert_eq!(dev.firmware_type, "grbl");
        assert_eq!(dev.support_status, ImportedControllerSupport::Supported);

        let profile = dev.profile.as_ref().unwrap();
        assert_eq!(profile.bed_width_mm, 380.0);
        assert_eq!(profile.bed_height_mm, 385.0);
        assert_eq!(profile.origin, WorkspaceOrigin::BottomLeft);
        assert_eq!(profile.default_baud_rate, 250000);
        assert_eq!(profile.s_value_max, 1000);
        assert_eq!(profile.max_speed_mm_min, 6000.0);
        assert_eq!(profile.acceleration_mm_s2, 1500.0);
        assert!(profile.homing_enabled);
        assert!(!profile.home_on_connect);
        assert!(profile.supports_z_moves);
        assert!(profile.connection_preference.is_none());
        assert_eq!(profile.job_header_gcode, "G90\nM8");
        assert_eq!(profile.job_footer_gcode, "M9\nG0 X0 Y0");
        assert_eq!(profile.air_assist_on_gcode, "M8");
        assert_eq!(profile.air_assist_off_gcode, "M9");
        assert!(profile.enable_scanning_offset);
        assert_eq!(profile.scanning_offsets.len(), 2);
        assert_eq!(profile.scanning_offsets[0].speed_mm_min, 3000.0);
        assert_eq!(profile.scanning_offsets[0].offset_mm, 0.12);
        assert!(profile.notes.contains("fire_on:"));
        assert!(profile.notes.contains("M3 S10"));

        assert!(dev.warnings.iter().any(|w| w.contains("COM7")));
        assert!(dev.warnings.iter().any(|w| w.contains("AllowComms")));
        assert!(
            dev.warnings
                .iter()
                .any(|w| w.contains("Process/pointer offset"))
        );
        assert!(dev.warnings.iter().any(|w| w.contains("Negative Z")));
        assert!(dev.warnings.iter().any(|w| w.contains("Custom G-code")));
        assert!(
            dev.warnings
                .iter()
                .any(|w| w.contains("start/end timing delays"))
        );
    }

    #[test]
    fn device_review_keeps_explicit_settings_separate_from_import_defaults() {
        let report = parse_lbdev_json(
            r#"{"DeviceList":[
            {"Name":"GRBL","Settings":{"BaudRate":"921600","S_Scale":1000},"HomeOnStartup":false},
            {"Name":"GRBL"},
            {"Name":"GRBL","Settings":{"BaudRate":0,"S_Scale":0},"HomeOnStartup":true}
        ]}"#,
        )
        .unwrap();
        let observed = report
            .devices
            .iter()
            .map(|d| (d.source_baud, d.source_s_scale, d.source_auto_home))
            .collect::<Vec<_>>();
        assert_eq!(
            observed,
            [
                (Some(921600), Some(1000), Some(false)),
                (None, None, None),
                (Some(0), Some(0), Some(true))
            ]
        );
        assert!(!report.devices[2].profile.as_ref().unwrap().home_on_connect);
    }

    #[test]
    fn comparing_device_geometry_distinguishes_a_missing_mirror_flag_from_false() {
        let report = parse_lbdev_json(
            r#"{"DeviceList":[
            {"Name":"GRBL","Width":300,"Height":300,"MirrorX":false,"MirrorY":false},
            {"Name":"GRBL","Width":300,"Height":300,"MirrorX":false},
            {"Name":"GRBL","Width":300,"Height":300,"MirrorX":false,"MirrorY":true},
            {"Name":"GRBL","Width":300,"MirrorX":false,"MirrorY":true},
            {"Name":"GRBL","Width":300,"Height":300,"MirrorX":true,"MirrorY":false}
        ]}"#,
        )
        .unwrap();
        assert_eq!(
            report
                .devices
                .iter()
                .map(|d| d.explicit_geometry)
                .collect::<Vec<_>>(),
            [true, false, true, false, false]
        );
    }

    #[test]
    fn maps_grbl_m3_constant_power_and_all_origins() {
        let json = r#"{
            "DeviceList": [
                { "DisplayName": "FrontLeft", "Name": "GRBL-M3", "Width": 300, "Height": 200, "MirrorX": false, "MirrorY": false },
                { "DisplayName": "RearLeft", "Name": "GRBL", "Width": 300, "Height": 200, "MirrorX": false, "MirrorY": true },
                { "DisplayName": "RearRight", "Name": "GRBL", "Width": 300, "Height": 200, "MirrorX": true, "MirrorY": true },
                { "DisplayName": "FrontRight", "Name": "GRBL", "Width": 300, "Height": 200, "MirrorX": true, "MirrorY": false }
            ]
        }"#;
        let report = parse_lbdev_json(json).unwrap();
        assert_eq!(report.devices.len(), 4);
        assert!(
            report.devices[0]
                .profile
                .as_ref()
                .unwrap()
                .use_constant_power
        );
        assert_eq!(
            report.devices[0].profile.as_ref().unwrap().origin,
            WorkspaceOrigin::BottomLeft
        );
        assert_eq!(
            report.devices[1].profile.as_ref().unwrap().origin,
            WorkspaceOrigin::TopLeft
        );
        assert_eq!(
            report.devices[2].profile.as_ref().unwrap().origin,
            WorkspaceOrigin::TopRight
        );
        assert!(
            !report.devices[2]
                .warnings
                .iter()
                .any(|w| w.contains("rear-right") || w.contains("origin")),
            "rear-right should import cleanly without an origin fallback warning: {:?}",
            report.devices[2].warnings
        );
        assert_eq!(
            report.devices[3].profile.as_ref().unwrap().origin,
            WorkspaceOrigin::BottomLeft
        );
        assert!(
            report.devices[3]
                .warnings
                .iter()
                .any(|w| w.contains("front-right"))
        );
    }

    #[test]
    fn preserves_real_controllers_without_downgrading_to_grbl() {
        let json = r#"{
            "DeviceList": [
                { "DisplayName": "OMTech 60W", "Name": "Ruida", "Width": 700, "Height": 500, "Type": "Ethernet", "Settings": { "EnableZ": true } },
                { "DisplayName": "Prusa Laser", "Name": "Marlin", "Width": 250, "Height": 210 },
                { "DisplayName": "K40 Smoothie", "Name": "Smoothieware", "Width": 300, "Height": 200 },
                { "DisplayName": "Gweike G3", "Name": "BSL", "Width": 150, "Height": 150 },
                { "DisplayName": "Fiber 30W", "Name": "JCZFiber", "ProfilePath": "EZCAD2", "Width": 110, "Height": 110 }
            ]
        }"#;

        let report = parse_lbdev_json(json).unwrap();
        assert_eq!(report.devices.len(), 5);

        let expected = [
            (ImportedControllerFamily::Ruida, "ruida", false),
            (ImportedControllerFamily::Marlin, "marlin", false),
            (
                ImportedControllerFamily::Smoothieware,
                "smoothieware",
                false,
            ),
            (ImportedControllerFamily::Bsl, "bsl", true),
            (ImportedControllerFamily::Jcz, "jcz_lmc", true),
        ];

        for (dev, (family, firmware, expect_galvo)) in report.devices.iter().zip(expected) {
            assert!(dev.importable, "{}", dev.display_name);
            assert_eq!(dev.controller_family, family, "{}", dev.display_name);
            assert_eq!(dev.firmware_type, firmware, "{}", dev.display_name);
            let expect_experimental = family == ImportedControllerFamily::Bsl;
            let expected_support = if expect_experimental {
                ImportedControllerSupport::Experimental
            } else {
                ImportedControllerSupport::Supported
            };
            assert_eq!(dev.support_status, expected_support, "{}", dev.display_name);
            let profile = dev.profile.as_ref().unwrap();
            assert_eq!(profile.firmware_type, firmware);
            assert_eq!(profile.galvo.is_some(), expect_galvo);
            assert_eq!(
                dev.warnings.iter().any(|w| w.contains("Experimental")),
                expect_experimental,
                "{}",
                dev.display_name
            );
        }

        // Ruida must not auto-enable automated Z moves.
        assert!(!report.devices[0].profile.as_ref().unwrap().supports_z_moves);
        assert!(
            report.devices[3]
                .profile
                .as_ref()
                .unwrap()
                .galvo
                .as_ref()
                .unwrap()
                .other_bsl_machine
        );
    }

    #[test]
    fn flags_unsupported_controllers_instead_of_pretending_grbl() {
        let json = r#"{
            "DeviceList": [
                { "DisplayName": "TW Machine", "Name": "TopWisdom", "Width": 600, "Height": 400 },
                { "DisplayName": "AWC Machine", "Name": "Trocen", "Width": 900, "Height": 600 },
                { "DisplayName": "Mystery Box", "Name": "ProprietaryXYZ", "Width": 400, "Height": 400 }
            ]
        }"#;

        let report = parse_lbdev_json(json).unwrap();
        assert_eq!(report.devices.len(), 3);
        for dev in &report.devices {
            assert!(!dev.importable, "{}", dev.display_name);
            assert_eq!(dev.controller_family, ImportedControllerFamily::Unsupported);
            assert_eq!(dev.support_status, ImportedControllerSupport::Unsupported);
            assert!(dev.profile.is_none());
            assert!(dev.warnings.iter().any(|w| w.contains("not supported")));
        }
        assert_eq!(report.devices[0].firmware_type, "topwisdom");
        assert_eq!(report.devices[1].firmware_type, "trocen");
        assert_eq!(report.devices[2].firmware_type, "unknown");
    }

    #[test]
    fn redacts_wifi_and_credential_macros_in_modern_and_legacy_formats() {
        let json = r#"{
            "DeviceList": [
                {
                    "DisplayName": "WiFi Laser",
                    "Name": "GRBL",
                    "Width": 400,
                    "Height": 400,
                    "Macros": [
                        { "Label": "Home", "Content": "$H" },
                        { "Label": "Connect WiFi", "Content": "$STA/SSID=MyHomeNet\n$STA/Password=SuperSecret123" },
                        { "Label": "Router Password", "Content": "M587 S\"Office\" P\"TopSecret\"" }
                    ],
                    "Settings": {
                        "Macro0_Label": "STA Setup",
                        "Macro0_Content": "sta/ip=192.168.1.50",
                        "Macro1_Label": "Air Test",
                        "Macro1_Content": "M8\nG4 P1\nM9"
                    }
                }
            ]
        }"#;

        let report = parse_lbdev_json(json).unwrap();
        let dev = &report.devices[0];
        assert_eq!(dev.redacted_macro_count, 3);
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(!serialized.contains("SuperSecret123"));
        assert!(!serialized.contains("TopSecret"));
        assert!(!serialized.contains("MyHomeNet"));
        assert!(dev.warnings.iter().any(|w| w.contains("Redacted 3 macro")));
        assert!(dev.warnings.iter().any(|w| w.contains("2 device macro(s)")));
    }

    #[test]
    fn parses_lbzip_and_ignores_settings_lbprefs() {
        let lbdev = br#"{"DeviceList":[{"DisplayName":"Zip GRBL","Name":"GRBL","Width":400,"Height":400}]}"#;
        let archive = make_zip(&[
            ("devices/my_laser.lbdev", lbdev),
            ("settings.lbprefs", b"{\"ignored\":true}"),
        ]);

        let report = parse_device_file_bytes(&archive, Some("bundle.lbzip")).unwrap();
        assert_eq!(report.format, DeviceFileFormat::Lbzip);
        assert_eq!(report.devices.len(), 1);
        assert_eq!(report.devices[0].display_name, "Zip GRBL");
        assert_eq!(report.devices[0].source_file, "devices/my_laser.lbdev");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("settings.lbprefs"))
        );
    }

    #[test]
    fn parses_lbvendor_with_vendor_metadata_and_manifest() {
        let vendor_json = br#"{"vendor_name":"Acme Lasers","vendor_url":"https://example.com","support_url":"https://support.example.com"}"#;
        let manifest_json = br#"{
            "LightBurnSoftware": {
                "manifest": [
                    { "file": "devices/pro.lbdev", "action": "install_device" },
                    { "file": "materials/wood.clb", "action": "install_library" }
                ]
            }
        }"#;
        let pro_lbdev = br#"{"DeviceList":[{"DisplayName":"Acme Pro 20W","Name":"GRBL","Width":420,"Height":400}]}"#;
        let extra_lbdev = br#"{"DeviceList":[{"DisplayName":"Unlisted","Name":"GRBL","Width":200,"Height":200}]}"#;
        let archive = make_zip(&[
            ("vendor.json", vendor_json),
            ("LightBurnSoftware.json", manifest_json),
            ("devices/pro.lbdev", pro_lbdev),
            ("devices/extra.lbdev", extra_lbdev),
        ]);

        let report = parse_device_file_bytes(&archive, Some("acme.lbvendor")).unwrap();
        assert_eq!(report.format, DeviceFileFormat::Lbvendor);
        let vendor = report.vendor.as_ref().unwrap();
        assert_eq!(vendor.vendor_name.as_deref(), Some("Acme Lasers"));
        assert_eq!(vendor.vendor_url.as_deref(), Some("https://example.com"));
        assert_eq!(
            vendor.support_url.as_deref(),
            Some("https://support.example.com")
        );
        assert_eq!(report.devices.len(), 1);
        assert_eq!(report.devices[0].display_name, "Acme Pro 20W");
    }

    #[test]
    fn rejects_malformed_json_invalid_zip_path_traversal_and_oversized_inputs() {
        assert!(parse_lbdev_json("not json").is_err());
        assert!(parse_lbdev_json("{}").is_err());
        assert!(parse_lbdev_json(r#"{"DeviceList":[]}"#).is_err());
        assert!(parse_lbzip_bytes(b"not a zip").is_err());

        // Path traversal inside ZIP must be rejected.
        let traversal_zip = make_zip(&[("../evil.lbdev", br#"{"DeviceList":[]}"#)]);
        assert!(
            parse_lbzip_bytes(&traversal_zip)
                .unwrap_err()
                .contains("unsafe")
        );

        // Oversized raw input must be rejected.
        let oversized = vec![b' '; MAX_DEVICE_FILE_BYTES + 1];
        assert!(parse_device_file_bytes(&oversized, Some("huge.lbdev")).is_err());

        // Entry exceeding 4 MiB uncompressed limit (zip bomb style highly-compressible payload).
        let huge_entry = vec![b' '; (MAX_ZIP_ENTRY_UNCOMPRESSED_BYTES as usize) + 1024];
        let bomb_zip = make_zip(&[("bomb.lbdev", &huge_entry)]);
        assert!(bomb_zip.len() < 100_000);
        assert!(parse_lbzip_bytes(&bomb_zip).unwrap_err().contains("4 MiB"));

        // Exceeding max ZIP entry count must be rejected.
        let many_entries: Vec<(String, &[u8])> = (0..=MAX_ZIP_ENTRIES)
            .map(|i| (format!("f{i}.txt"), &b"x"[..]))
            .collect();
        let entry_refs: Vec<(&str, &[u8])> =
            many_entries.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let too_many_zip = make_zip(&entry_refs);
        assert!(
            parse_lbzip_bytes(&too_many_zip)
                .unwrap_err()
                .contains("256")
        );
    }

    #[test]
    fn sensitive_macro_matcher_respects_sta_word_boundary() {
        assert!(contains_sensitive_macro_text("$STA/SSID=Net"));
        assert!(contains_sensitive_macro_text("sta/pass=123"));
        assert!(contains_sensitive_macro_text("$AP/Pass=123"));
        assert!(contains_sensitive_macro_text("my password is x"));
        assert!(contains_sensitive_macro_text("SSID=Workshop"));
        assert!(contains_sensitive_macro_text(
            "M587 S\"Home\" P\"Secret123\""
        ));
        assert!(contains_sensitive_macro_text("$73=HomeWifi"));
        assert!(contains_sensitive_macro_text("$74=Secret123"));
        assert!(contains_sensitive_macro_text("$75 = ApSecret"));
        assert!(contains_sensitive_macro_text("[ESP100]HomeWifi"));
        assert!(contains_sensitive_macro_text("[ESP101]Secret123"));
        assert!(contains_sensitive_macro_text("[ESP105]ApName"));
        assert!(contains_sensitive_macro_text("[ESP106]ApPass"));
        assert!(contains_sensitive_macro_text(
            "AT+CWJAP=\"Home\",\"Secret\""
        ));
        assert!(!contains_sensitive_macro_text("restart/ok"));
        assert!(!contains_sensitive_macro_text("snap/ok"));
        assert!(!contains_sensitive_macro_text("G0 X10 Y10"));
        assert!(!contains_sensitive_macro_text("G1 X10 Y20 S500 F1200"));
    }

    #[test]
    fn unknown_and_custom_gcode_controllers_are_rejected_not_imported_as_grbl() {
        let json = r#"{
            "DeviceList": [
                { "DisplayName": "Custom Dialect", "Name": "Custom GCode", "Width": 400, "Height": 400 },
                { "DisplayName": "LinuxCNC Mill", "Name": "LinuxCNC", "Width": 500, "Height": 500 },
                { "DisplayName": "Weird Controller", "Name": "Unknown GCode Controller", "Width": 300, "Height": 300 },
                { "DisplayName": "Workshop GRBL laser", "Name": "MysteryLaser", "ProfilePath": "GRBL", "Width": 300, "Height": 300 },
                { "DisplayName": "Generic G-Code", "Name": "G-Code", "Width": 300, "Height": 300 }
            ]
        }"#;

        let report = parse_lbdev_json(json).unwrap();
        assert_eq!(report.devices.len(), 5);
        for dev in &report.devices {
            assert!(
                !dev.importable,
                "{} must NOT be importable as GRBL",
                dev.display_name
            );
            assert_eq!(
                dev.controller_family,
                ImportedControllerFamily::Unsupported,
                "{}",
                dev.display_name
            );
            assert_eq!(
                dev.support_status,
                ImportedControllerSupport::Unsupported,
                "{}",
                dev.display_name
            );
            assert!(dev.profile.is_none(), "{}", dev.display_name);
            assert_ne!(dev.firmware_type, "grbl", "{}", dev.display_name);
        }
    }

    #[test]
    fn start_end_and_air_gcode_blocks_with_credentials_are_redacted_and_never_copied() {
        let json = r#"{
            "DeviceList": [
                {
                    "DisplayName": "Leaky GRBL",
                    "Name": "GRBL",
                    "Width": 400,
                    "Height": 400,
                    "Settings": {
                        "GCodeBlocks": {
                            "header": "G90\nM587 S\"Home\" P\"Secret123\"",
                            "start_user": "M8",
                            "end_user": "$74=Secret123",
                            "end_cmd": "G0 X0 Y0",
                            "air_on": "[ESP101]SecretAirPass",
                            "air_off": "AT+CWJAP=\"Home\",\"SecretOffPass\""
                        }
                    }
                }
            ]
        }"#;

        let report = parse_lbdev_json(json).unwrap();
        let dev = &report.devices[0];
        assert!(dev.importable);
        assert_eq!(dev.redacted_macro_count, 4);

        let profile = dev.profile.as_ref().unwrap();
        assert_eq!(profile.job_header_gcode, "M8");
        assert_eq!(profile.job_footer_gcode, "G0 X0 Y0");
        assert_eq!(profile.air_assist_on_gcode, "M7");
        assert_eq!(profile.air_assist_off_gcode, "M9");

        let serialized = serde_json::to_string(&report).unwrap();
        for secret in [
            "Secret123",
            "SecretAirPass",
            "SecretOffPass",
            "M587",
            "$74=",
            "[ESP101]",
            "AT+CWJAP",
        ] {
            assert!(
                !serialized.contains(secret),
                "imported review leaked `{secret}`: {serialized}"
            );
        }
        for block in ["header", "end_user", "air_on", "air_off"] {
            assert!(
                dev.warnings
                    .iter()
                    .any(|w| w.contains(block) && w.contains("Redacted")),
                "expected warning for redacted block `{block}` in {:?}",
                dev.warnings
            );
        }
    }
}
