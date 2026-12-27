pub mod camera_fit;
mod live;
pub use live::stream_frames;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod network_source;
pub mod pattern;
pub mod pattern_alignment;
pub mod pattern_detect;
#[cfg(any(test, feature = "test-render"))]
pub mod test_render;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::{Mutex, OnceLock};
#[cfg(any(windows, test, target_os = "macos"))]
use std::time::Duration;
#[cfg(any(windows, target_os = "macos"))]
use std::time::Instant;

use beambench_common::camera::LensModel;
use beambench_common::{
    AlignmentPointSet, CalibrationPointSet, CalibrationSolveResult, CameraAlignment,
    CameraAlignmentSource, CameraBackendKind, CameraCalibration, CameraDeviceInfo,
    CameraFrameHandle, CameraImageWarp, SimilarityTransform,
};
use chrono::Utc;
use image::{ImageBuffer, Rgba, RgbaImage};
#[cfg(not(target_os = "macos"))]
use nokhwa::{
    Camera,
    pixel_format::RgbFormat,
    utils::{RequestedFormat, RequestedFormatType},
};
use tracing::warn;
use uuid::Uuid;

pub use network_source::{
    NETWORK_CAMERA_PREFIX, NetworkFrameBytes, capture_network_frame, fetch_network_frame,
    network_camera_device_info, network_camera_id, redact_url, validate_network_camera_url,
};

pub const NATIVE_CAMERA_PREFIX: &str = "camera-native:";
pub(crate) const MAX_CAMERA_SUFFIX_LEN: usize = 64;
/// The laser's own camera name (BSL factory camera).
pub const BSL_FOCUS_CAMERA: &str = "LP-OCM-G160U2C-J";
#[cfg(target_os = "macos")]
const MACOS_NATIVE_DEVICE_CACHE_TTL: Duration = Duration::from_secs(2);
const DEFAULT_CAMERAS: [(&str, &str, u32, u32); 2] = [
    ("camera-mock-overhead", "Mock Overhead Camera", 1920, 1080),
    ("camera-mock-closeup", "Mock Closeup Camera", 1280, 720),
];

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct MacosNativeDeviceCache {
    devices: Vec<CameraDeviceInfo>,
    updated_at: Instant,
}

#[cfg(target_os = "macos")]
static MACOS_NATIVE_DEVICE_CACHE: OnceLock<Mutex<Option<MacosNativeDeviceCache>>> = OnceLock::new();

fn default_devices() -> Vec<CameraDeviceInfo> {
    DEFAULT_CAMERAS
        .into_iter()
        .map(
            |(camera_id, display_name, width_px, height_px)| CameraDeviceInfo {
                camera_id: camera_id.to_string(),
                display_name: display_name.to_string(),
                backend_kind: CameraBackendKind::MockSnapshot,
                available: true,
                width_px,
                height_px,
                status_text: "Ready".to_string(),
                legacy_camera_ids: Vec::new(),
            },
        )
        .collect()
}

fn mock_cameras_enabled() -> bool {
    cfg!(debug_assertions)
        || std::env::var("BEAMBENCH_ENABLE_MOCK_CAMERAS")
            .ok()
            .is_some_and(|value| {
                matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes")
            })
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn native_camera_slug(raw: &str) -> String {
    let mut slug = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }

    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "camera".to_string()
    } else {
        slug.to_string()
    }
}

fn sanitize_serial_slug(raw: &str) -> Option<String> {
    let mut slug = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    (!slug.is_empty()).then(|| slug.to_string())
}

fn sanitize_alnum_token(raw: &str) -> Option<String> {
    let token: String = raw
        .trim()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (!token.is_empty()).then_some(token)
}

pub(crate) fn cap_camera_suffix(raw_suffix: &str, max_len: usize) -> String {
    let normalized = native_camera_slug(raw_suffix);
    if normalized.len() <= max_len {
        return normalized;
    }
    let hash = format!("{:08x}", fnv1a_32(normalized.as_bytes()));
    if max_len <= hash.len() {
        return hash[..max_len].to_string();
    }
    let prefix_limit = max_len - hash.len() - 1;
    let prefix = normalized[..prefix_limit].trim_end_matches('-');
    if prefix.is_empty() {
        hash
    } else {
        format!("{prefix}-{hash}")
    }
}

fn deduplicate_suffix(base_suffix: &str, counts: &mut HashMap<String, usize>) -> String {
    let base = cap_camera_suffix(base_suffix, MAX_CAMERA_SUFFIX_LEN);
    let count = counts.entry(base.clone()).or_insert(0);
    *count += 1;
    if *count == 1 {
        return base;
    }
    let dup_tag = format!("-{count}");
    if base.len() + dup_tag.len() <= MAX_CAMERA_SUFFIX_LEN {
        format!("{base}{dup_tag}")
    } else {
        let trimmed = cap_camera_suffix(&base, MAX_CAMERA_SUFFIX_LEN - dup_tag.len());
        format!("{trimmed}{dup_tag}")
    }
}

/// Returns `true` when a USB serial / Windows instance ID is empty, port-dependent
/// (contains `&`), or a known generic factory placeholder rather than a per-unit serial.
pub fn is_placeholder_serial(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('&') {
        return true;
    }
    let compact: String = trimmed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if compact.is_empty() {
        return true;
    }
    if let Some(first) = compact.chars().next()
        && compact.chars().all(|c| c == first)
    {
        return true;
    }
    if matches!(
        compact.as_str(),
        "0001"
            | "000001"
            | "00000001"
            | "000000000001"
            | "1234"
            | "12345"
            | "123456"
            | "1234567"
            | "12345678"
            | "123456789"
            | "1234567890"
            | "01234567"
            | "0123456789"
            | "0123456789ab"
            | "0123456789abcdef"
            | "sn0000"
            | "sn0001"
            | "sn000001"
            | "sn1234"
            | "sn123456"
            | "sn12345678"
            | "serial"
            | "serialnumber"
            | "none"
            | "null"
            | "na"
            | "unknown"
            | "default"
            | "generic"
            | "usb"
            | "camera"
            | "webcam"
            | "uvc"
    ) {
        return true;
    }
    if let Some(rest) = compact.strip_prefix("sn")
        && !rest.is_empty()
        && rest.bytes().all(|b| b == b'0')
    {
        return true;
    }
    false
}

fn parse_u16_dec_or_hex(token: &str) -> Option<u16> {
    let token = token.trim();
    if let Some(hex) = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
    {
        u16::from_str_radix(hex, 16).ok()
    } else {
        token.parse::<u16>().ok()
    }
}

/// Parse UVC USB VID/PID from macOS `spcamera_model-id`, such as
/// `"UVC Camera VendorID_3141 ProductID_25453"`.
pub fn parse_macos_model_id_uvc_vid_pid(model_id: &str) -> Option<(u16, u16)> {
    let mut vid = None;
    let mut pid = None;
    for token in model_id.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("vendorid_") {
            vid = parse_u16_dec_or_hex(rest);
        } else if let Some(rest) = lower.strip_prefix("productid_") {
            pid = parse_u16_dec_or_hex(rest);
        }
    }
    match (vid, pid) {
        (Some(v), Some(p)) if !(v == 0 && p == 0) => Some((v, p)),
        _ => None,
    }
}

/// Extract `(vid, pid)` from a macOS legacy USB UVC camera ID or `spcamera_unique-id`
/// shaped like `camera-native:0x<location><4-hex-vid><4-hex-pid>` (optionally with a
/// trailing `-<N>` deduplication suffix) or raw `0x<location><vid><pid>`.
pub fn extract_macos_legacy_uvc_vid_pid(camera_id: &str) -> Option<(u16, u16)> {
    let raw = camera_id
        .strip_prefix(NATIVE_CAMERA_PREFIX)
        .unwrap_or(camera_id)
        .trim();
    let without_dup = match raw.rsplit_once('-') {
        Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => raw,
    };
    let hex = without_dup
        .strip_prefix("0x")
        .or_else(|| without_dup.strip_prefix("0X"))?;
    // At least 1 USB location hex digit + 4 VID hex digits + 4 PID hex digits.
    if hex.len() < 9 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let split = hex.len() - 8;
    let vid = u16::from_str_radix(&hex[split..split + 4], 16).ok()?;
    let pid = u16::from_str_radix(&hex[split + 4..], 16).ok()?;
    (!(vid == 0 && pid == 0)).then_some((vid, pid))
}

/// Extract `(vid, pid)` from a canonical `camera-native:uvc-<vid>-<pid>` (or `-<N>`) ID.
pub fn extract_canonical_uvc_vid_pid(camera_id: &str) -> Option<(u16, u16)> {
    let suffix = camera_id.strip_prefix(NATIVE_CAMERA_PREFIX)?;
    let rest = suffix.strip_prefix("uvc-")?;
    let mut parts = rest.split('-');
    let vid_str = parts.next()?;
    let pid_str = parts.next()?;
    if vid_str.len() != 4 || pid_str.len() != 4 {
        return None;
    }
    if let Some(extra) = parts.next()
        && (extra.is_empty()
            || !extra.bytes().all(|b| b.is_ascii_digit())
            || parts.next().is_some())
    {
        return None;
    }
    let vid = u16::from_str_radix(vid_str, 16).ok()?;
    let pid = u16::from_str_radix(pid_str, 16).ok()?;
    (!(vid == 0 && pid == 0)).then_some((vid, pid))
}

/// Extract `(vid, pid)` from either a canonical `uvc-<vid>-<pid>*` or `usb-<vid>-<pid>*`
/// camera ID or suffix.
pub fn extract_canonical_usb_vid_pid(camera_id_or_suffix: &str) -> Option<(u16, u16)> {
    let suffix = camera_id_or_suffix
        .strip_prefix(NATIVE_CAMERA_PREFIX)
        .unwrap_or(camera_id_or_suffix);
    let rest = suffix
        .strip_prefix("uvc-")
        .or_else(|| suffix.strip_prefix("usb-"))?;
    let mut parts = rest.split('-');
    let vid_str = parts.next()?;
    let pid_str = parts.next()?;
    if vid_str.len() != 4 || pid_str.len() != 4 {
        return None;
    }
    let vid = u16::from_str_radix(vid_str, 16).ok()?;
    let pid = u16::from_str_radix(pid_str, 16).ok()?;
    (!(vid == 0 && pid == 0)).then_some((vid, pid))
}

/// Returns `true` for legacy Windows/Linux numeric IDs like `camera-native:0` or `camera-native:2`.
pub fn is_legacy_numeric_camera_id(camera_id: &str) -> bool {
    camera_id
        .strip_prefix(NATIVE_CAMERA_PREFIX)
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

/// Pure macOS `system_profiler -json SPCameraDataType` parser, compiled on all platforms
/// so macOS camera ID derivation and legacy matching are tested everywhere.
pub fn parse_macos_system_profiler_cameras(
    value: &serde_json::Value,
) -> Option<Vec<CameraDeviceInfo>> {
    let devices = value
        .get("SPCameraDataType")
        .and_then(serde_json::Value::as_array)?;

    let mut canonical_counts = HashMap::<String, usize>::new();
    let mut legacy_counts = HashMap::<String, usize>::new();
    Some(
        devices
            .iter()
            .filter_map(|info| {
                let display_name = info.get("_name")?.as_str()?.trim().to_string();
                if display_name.is_empty() {
                    return None;
                }
                let unique_id = info
                    .get("spcamera_unique-id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                let model_id = info
                    .get("spcamera_model-id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty());

                let legacy_source = unique_id.unwrap_or(&display_name);
                let legacy_suffix =
                    deduplicate_suffix(&native_camera_slug(legacy_source), &mut legacy_counts);
                let legacy_id = format!("{NATIVE_CAMERA_PREFIX}{legacy_suffix}");

                let uvc_vid_pid = model_id
                    .and_then(parse_macos_model_id_uvc_vid_pid)
                    .or_else(|| unique_id.and_then(extract_macos_legacy_uvc_vid_pid));
                let canonical_base = match uvc_vid_pid {
                    Some((vid, pid)) => format!("uvc-{vid:04x}-{pid:04x}"),
                    None => native_camera_slug(legacy_source),
                };
                let canonical_suffix = deduplicate_suffix(&canonical_base, &mut canonical_counts);
                let camera_id = format!("{NATIVE_CAMERA_PREFIX}{canonical_suffix}");

                let legacy_camera_ids = if legacy_id != camera_id {
                    vec![legacy_id]
                } else {
                    Vec::new()
                };

                Some(CameraDeviceInfo {
                    camera_id,
                    display_name,
                    backend_kind: CameraBackendKind::Native,
                    available: true,
                    width_px: 0,
                    height_px: 0,
                    status_text: "Ready".to_string(),
                    legacy_camera_ids,
                })
            })
            .collect(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsCameraDescriptor {
    pub human_name: String,
    pub misc: String,
    pub index_str: String,
}

/// Derive a stable, port-independent base suffix from a Windows Media Foundation
/// symbolic link (`info.misc()`) and friendly name.
pub fn windows_camera_base_suffix(misc: &str, human_name: &str) -> String {
    let trimmed = misc.trim();
    let parts: Vec<&str> = trimmed.split('#').collect();
    if parts.len() >= 2 {
        let prefix = parts[0].trim_start_matches(r"\\?\").to_ascii_lowercase();
        let hw_id = parts[1];
        if prefix == "usb" || prefix.ends_with("\\usb") {
            let mut vid = None;
            let mut pid = None;
            let mut mi = None;
            for token in hw_id.split('&') {
                let lower = token.to_ascii_lowercase();
                if let Some(hex) = lower.strip_prefix("vid_") {
                    vid = u16::from_str_radix(hex, 16).ok();
                } else if let Some(hex) = lower.strip_prefix("pid_") {
                    pid = u16::from_str_radix(hex, 16).ok();
                } else if let Some(iface) = lower.strip_prefix("mi_") {
                    mi = sanitize_alnum_token(iface);
                }
            }
            if let (Some(vid), Some(pid)) = (vid, pid)
                && !(vid == 0 && pid == 0)
            {
                let mut suffix = format!("usb-{vid:04x}-{pid:04x}");
                if let Some(mi) = mi {
                    suffix.push_str("-mi");
                    suffix.push_str(&mi);
                }
                if let Some(instance) = parts.get(2).copied()
                    && !is_placeholder_serial(instance)
                    && let Some(serial_slug) = sanitize_serial_slug(instance)
                {
                    suffix.push('-');
                    suffix.push_str(&serial_slug);
                }
                return cap_camera_suffix(&suffix, MAX_CAMERA_SUFFIX_LEN);
            }
        }

        // Non-USB Media Foundation symbolic link: keep only the non-volatile bus/hardware prefix
        // combined with the display name, avoiding port-dependent instance IDs or GUIDs.
        let mut tokens = Vec::new();
        if let Some(bus) = sanitize_serial_slug(&prefix) {
            tokens.push(bus);
        }
        if let Some(hw) = sanitize_serial_slug(hw_id) {
            tokens.push(hw);
        }
        let cleaned_name = camera_display_name(human_name);
        if let Some(name_slug) = sanitize_serial_slug(&cleaned_name)
            && !tokens.contains(&name_slug)
        {
            tokens.push(name_slug);
        }
        if !tokens.is_empty() {
            return cap_camera_suffix(&format!("win-{}", tokens.join("-")), MAX_CAMERA_SUFFIX_LEN);
        }
    }

    let cleaned_name = camera_display_name(human_name);
    cap_camera_suffix(
        &format!("win-{}", native_camera_slug(&cleaned_name)),
        MAX_CAMERA_SUFFIX_LEN,
    )
}

/// Pure Windows camera device list builder, compiled on all platforms for cross-OS testing.
pub fn build_windows_camera_devices(entries: &[WindowsCameraDescriptor]) -> Vec<CameraDeviceInfo> {
    let mut counts = HashMap::<String, usize>::new();
    entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let human_name = camera_display_name(&entry.human_name);
            let display_name = if human_name.is_empty() {
                format!("Camera {}", idx + 1)
            } else {
                human_name
            };
            let base_suffix = windows_camera_base_suffix(&entry.misc, &display_name);
            let suffix = deduplicate_suffix(&base_suffix, &mut counts);
            let camera_id = format!("{NATIVE_CAMERA_PREFIX}{suffix}");
            let index_trimmed = entry.index_str.trim();
            let legacy_id = format!("{NATIVE_CAMERA_PREFIX}{index_trimmed}");
            let legacy_camera_ids = if !index_trimmed.is_empty() && legacy_id != camera_id {
                vec![legacy_id]
            } else {
                Vec::new()
            };
            CameraDeviceInfo {
                camera_id,
                display_name,
                backend_kind: CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinuxV4lSysfsInfo {
    pub video_index: u32,
    pub node_index: Option<u32>,
    pub usb_vid: Option<u16>,
    pub usb_pid: Option<u16>,
    pub usb_interface: Option<String>,
    pub usb_serial: Option<String>,
    pub modalias: Option<String>,
}

fn read_trimmed_file(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Read V4L2 and ancestor USB sysfs attributes from `<sysfs_video4linux_root>/video<N>/`.
/// Takes the root directory as a parameter so sysfs traversal is unit-tested on all platforms.
pub fn read_linux_v4l_sysfs_from(
    sysfs_video4linux_root: &Path,
    video_index: u32,
) -> LinuxV4lSysfsInfo {
    let mut info = LinuxV4lSysfsInfo {
        video_index,
        ..Default::default()
    };
    let base = sysfs_video4linux_root.join(format!("video{video_index}"));
    info.node_index = read_trimmed_file(&base.join("index")).and_then(|s| s.parse::<u32>().ok());
    let device_dir = base.join("device");
    info.usb_interface = read_trimmed_file(&device_dir.join("bInterfaceNumber"));
    info.modalias = read_trimmed_file(&device_dir.join("modalias"));

    let canonical_device = fs::canonicalize(&device_dir).unwrap_or(device_dir);
    let mut current: Option<&Path> = Some(canonical_device.as_path());
    for _ in 0..8 {
        let Some(dir) = current else {
            break;
        };
        if let (Some(vid_str), Some(pid_str)) = (
            read_trimmed_file(&dir.join("idVendor")),
            read_trimmed_file(&dir.join("idProduct")),
        ) && let (Ok(vid), Ok(pid)) = (
            u16::from_str_radix(&vid_str, 16),
            u16::from_str_radix(&pid_str, 16),
        ) && !(vid == 0 && pid == 0)
        {
            info.usb_vid = Some(vid);
            info.usb_pid = Some(pid);
            info.usb_serial = read_trimmed_file(&dir.join("serial"));
            break;
        }
        let parent = dir.parent();
        if parent.is_none_or(|p| p == Path::new("/sys/devices") || p == Path::new("/sys")) {
            break;
        }
        current = parent;
    }

    info
}

/// Derive a stable, port-independent base suffix from Linux V4L2/USB sysfs attributes.
pub fn linux_camera_base_suffix(sysfs: &LinuxV4lSysfsInfo, human_name: &str) -> String {
    if let (Some(vid), Some(pid)) = (sysfs.usb_vid, sysfs.usb_pid)
        && !(vid == 0 && pid == 0)
    {
        let mut suffix = format!("usb-{vid:04x}-{pid:04x}");
        if let Some(iface) = sysfs
            .usb_interface
            .as_deref()
            .and_then(sanitize_alnum_token)
        {
            suffix.push_str("-if");
            suffix.push_str(&iface);
        }
        if let Some(node_idx) = sysfs.node_index {
            suffix.push_str(&format!("-v{node_idx}"));
        }
        if let Some(serial) = sysfs.usb_serial.as_deref()
            && !is_placeholder_serial(serial)
            && let Some(serial_slug) = sanitize_serial_slug(serial)
        {
            suffix.push('-');
            suffix.push_str(&serial_slug);
        }
        return cap_camera_suffix(&suffix, MAX_CAMERA_SUFFIX_LEN);
    }

    let fallback_source = sysfs
        .modalias
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| camera_display_name(human_name));
    let mut suffix = format!("v4l-{}", native_camera_slug(&fallback_source));
    if let Some(node_idx) = sysfs.node_index {
        suffix.push_str(&format!("-v{node_idx}"));
    }
    cap_camera_suffix(&suffix, MAX_CAMERA_SUFFIX_LEN)
}

/// Pure Linux camera device list builder, sorting by V4L2 video index ascending before
/// assigning deterministic `-2`, `-3`, ... deduplication suffixes.
pub fn build_linux_camera_devices(
    entries: &[(LinuxV4lSysfsInfo, String)],
) -> Vec<CameraDeviceInfo> {
    let mut ordered: Vec<usize> = (0..entries.len()).collect();
    ordered.sort_by_key(|&idx| entries[idx].0.video_index);

    let mut counts = HashMap::<String, usize>::new();
    ordered
        .into_iter()
        .enumerate()
        .map(|(pos, idx)| {
            let (sysfs, raw_name) = &entries[idx];
            let human_name = camera_display_name(raw_name);
            let display_name = if human_name.is_empty() {
                format!("Camera {}", pos + 1)
            } else {
                human_name
            };
            let base_suffix = linux_camera_base_suffix(sysfs, &display_name);
            let suffix = deduplicate_suffix(&base_suffix, &mut counts);
            let camera_id = format!("{NATIVE_CAMERA_PREFIX}{suffix}");
            let legacy_id = format!("{NATIVE_CAMERA_PREFIX}{}", sysfs.video_index);
            let legacy_camera_ids = if legacy_id != camera_id {
                vec![legacy_id]
            } else {
                Vec::new()
            };
            CameraDeviceInfo {
                camera_id,
                display_name,
                backend_kind: CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids,
            }
        })
        .collect()
}

/// Resolve a saved camera ID against the currently available camera devices, supporting
/// exact matches, direct legacy ID aliases, macOS legacy UVC port-encoded IDs, and
/// shifted Windows/Linux numeric indices.
pub fn match_camera_device<'a>(
    saved_id: &str,
    saved_name: Option<&str>,
    prefer_bsl_factory: bool,
    devices: &'a [CameraDeviceInfo],
) -> Option<&'a CameraDeviceInfo> {
    let normalized_name = saved_name.map(str::trim).filter(|name| !name.is_empty());

    // 1. Exact canonical camera_id match.
    if let Some(exact) = devices.iter().find(|device| device.camera_id == saved_id) {
        return Some(exact);
    }

    // A USB port or enumeration index can be reused by another camera.
    // Even a direct legacy alias must pass the same uniqueness check.
    if is_legacy_numeric_camera_id(saved_id) {
        let name = normalized_name.or_else(|| prefer_bsl_factory.then_some(BSL_FOCUS_CAMERA))?;
        let mut matching = devices.iter().filter(|device| {
            device.backend_kind == CameraBackendKind::Native && device.display_name == name
        });
        let unique = matching.next()?;
        return matching.next().is_none().then_some(unique);
    }

    // macOS legacy UVC camera-native:0x<loc><vid><pid> matched against canonical uvc-<vid>-<pid>.
    if let Some((vid, pid)) = extract_macos_legacy_uvc_vid_pid(saved_id) {
        let vid_pid_matches: Vec<&'a CameraDeviceInfo> = devices
            .iter()
            .filter(|device| extract_canonical_uvc_vid_pid(&device.camera_id) == Some((vid, pid)))
            .collect();
        if vid_pid_matches.len() == 1 {
            return Some(vid_pid_matches[0]);
        }
        if vid_pid_matches.len() > 1 {
            if let Some(name) = normalized_name {
                let named: Vec<&'a CameraDeviceInfo> = vid_pid_matches
                    .iter()
                    .copied()
                    .filter(|device| device.display_name == name)
                    .collect();
                if named.len() == 1 {
                    return Some(named[0]);
                }
            }
            if prefer_bsl_factory {
                let bsl: Vec<&'a CameraDeviceInfo> = vid_pid_matches
                    .iter()
                    .copied()
                    .filter(|device| device.display_name == BSL_FOCUS_CAMERA)
                    .collect();
                if bsl.len() == 1 {
                    return Some(bsl[0]);
                }
            }
        }
        return None;
    }

    // Other legacy aliases carry a hardware identity.
    let mut aliases = devices
        .iter()
        .filter(|device| device.legacy_camera_ids.iter().any(|id| id == saved_id));
    let unique = aliases.next()?;
    aliases.next().is_none().then_some(unique)
}

#[cfg(target_os = "macos")]
fn query_macos_camera_data() -> Option<serde_json::Value> {
    let output = match std::process::Command::new("system_profiler")
        .args(["-json", "SPCameraDataType"])
        .output()
    {
        Ok(output) => output,
        Err(err) => {
            warn!("Failed to run system_profiler SPCameraDataType for camera discovery: {err}");
            return None;
        }
    };
    if !output.status.success() {
        warn!(
            status = ?output.status,
            stderr = %String::from_utf8_lossy(&output.stderr),
            "system_profiler SPCameraDataType failed during camera discovery",
        );
        return None;
    }

    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        warn!("system_profiler SPCameraDataType returned invalid JSON during camera discovery");
        return None;
    };
    Some(value)
}
#[cfg(target_os = "macos")]
fn query_macos_native_devices() -> Option<Vec<CameraDeviceInfo>> {
    let value = query_macos_camera_data()?;
    let parsed = parse_macos_system_profiler_cameras(&value);
    if parsed.is_none() {
        warn!("system_profiler SPCameraDataType JSON did not contain a camera device array");
    }
    parsed
}

#[cfg(target_os = "macos")]
fn native_devices() -> Vec<CameraDeviceInfo> {
    let cache = MACOS_NATIVE_DEVICE_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.as_ref()
        && cached.updated_at.elapsed() < MACOS_NATIVE_DEVICE_CACHE_TTL
    {
        return cached.devices.clone();
    }

    let devices = query_macos_native_devices().unwrap_or_default();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(MacosNativeDeviceCache {
            devices: devices.clone(),
            updated_at: Instant::now(),
        });
    }
    devices
}

#[cfg(not(target_os = "macos"))]
fn native_devices() -> Vec<CameraDeviceInfo> {
    query_native_devices().unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn linux_video_index_from_camera_index(index: &nokhwa::utils::CameraIndex) -> Option<u32> {
    match index {
        nokhwa::utils::CameraIndex::Index(n) => Some(*n),
        nokhwa::utils::CameraIndex::String(path) => path
            .rsplit("video")
            .next()
            .and_then(|digits| digits.parse::<u32>().ok()),
    }
}

#[cfg(not(target_os = "macos"))]
fn resolve_native_camera_entries(
    infos: Vec<nokhwa::utils::CameraInfo>,
) -> Vec<(CameraDeviceInfo, nokhwa::utils::CameraInfo)> {
    #[cfg(target_os = "linux")]
    {
        let sysfs_root = Path::new("/sys/class/video4linux");
        let mut indexed: Vec<(LinuxV4lSysfsInfo, String, nokhwa::utils::CameraInfo)> = infos
            .into_iter()
            .enumerate()
            .map(|(fallback_idx, info)| {
                let video_index = linux_video_index_from_camera_index(info.index())
                    .unwrap_or(fallback_idx as u32);
                let sysfs = read_linux_v4l_sysfs_from(sysfs_root, video_index);
                let human_name = info.human_name();
                (sysfs, human_name, info)
            })
            .collect();
        indexed.sort_by_key(|(sysfs, _, _)| sysfs.video_index);
        let pure_entries: Vec<(LinuxV4lSysfsInfo, String)> = indexed
            .iter()
            .map(|(sysfs, name, _)| (sysfs.clone(), name.clone()))
            .collect();
        let devices = build_linux_camera_devices(&pure_entries);
        devices
            .into_iter()
            .zip(indexed.into_iter().map(|(_, _, info)| info))
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let descriptors: Vec<WindowsCameraDescriptor> = infos
            .iter()
            .map(|info| WindowsCameraDescriptor {
                human_name: info.human_name(),
                misc: info.misc(),
                index_str: info.index().as_string(),
            })
            .collect();
        let devices = build_windows_camera_devices(&descriptors);
        devices.into_iter().zip(infos).collect()
    }
}

#[cfg(not(target_os = "macos"))]
fn query_native_devices() -> Option<Vec<CameraDeviceInfo>> {
    let Some(backend) = nokhwa::native_api_backend() else {
        warn!("No native camera backend is available");
        return None;
    };
    let devices = match nokhwa::query(backend) {
        Ok(devices) => devices,
        Err(err) => {
            warn!("Failed to query native cameras: {err}");
            return None;
        }
    };

    Some(
        resolve_native_camera_entries(devices)
            .into_iter()
            .map(|(device, _)| device)
            .collect(),
    )
}

pub fn list_cameras() -> Vec<CameraDeviceInfo> {
    let mut devices = native_devices();
    if mock_cameras_enabled() {
        devices.extend(default_devices());
    }
    devices
}

/// List native OS cameras without debug mock cameras and without returning a
/// stale macOS cache entry, so before/after hardware diffs see newly plugged
/// cameras immediately. Never opens a camera stream.
pub fn list_native_cameras_fresh() -> Option<Vec<CameraDeviceInfo>> {
    #[cfg(target_os = "macos")]
    {
        query_macos_native_devices()
    }
    #[cfg(not(target_os = "macos"))]
    {
        query_native_devices()
    }
}

pub fn get_camera(camera_id: &str) -> Result<CameraDeviceInfo, String> {
    let devices = list_cameras();
    match_camera_device(camera_id, None, false, &devices)
        .cloned()
        .ok_or_else(|| format!("Camera '{camera_id}' not found"))
}

#[cfg(not(target_os = "macos"))]
fn native_camera_info_for_id(
    camera_id: &str,
    prefer_bsl_factory: bool,
) -> Result<nokhwa::utils::CameraInfo, String> {
    let Some(backend) = nokhwa::native_api_backend() else {
        return Err("Native camera capture is not supported on this platform".to_string());
    };
    let infos =
        nokhwa::query(backend).map_err(|e| format!("Failed to list native cameras: {e}"))?;
    let entries = resolve_native_camera_entries(infos);
    let devices: Vec<CameraDeviceInfo> = entries.iter().map(|(device, _)| device.clone()).collect();
    let matched_id = match_camera_device(camera_id, None, prefer_bsl_factory, &devices)
        .map(|device| device.camera_id.clone())
        .ok_or_else(|| format!("Camera '{camera_id}' not found"))?;
    entries
        .into_iter()
        .find(|(device, _)| device.camera_id == matched_id)
        .map(|(_, info)| info)
        .ok_or_else(|| format!("Camera '{camera_id}' not found"))
}

pub fn frame_dir() -> PathBuf {
    beambench_common::desktop_instance::storage_dir(std::env::temp_dir().join("beam-bench-camera"))
}

fn draw_mock_frame(camera: &CameraDeviceInfo) -> RgbaImage {
    let mut img: RgbaImage = ImageBuffer::from_pixel(
        camera.width_px,
        camera.height_px,
        Rgba([245, 248, 252, 255]),
    );

    let major_color = Rgba([64, 122, 201, 255]);
    let minor_color = Rgba([210, 219, 234, 255]);
    let accent = Rgba([241, 93, 57, 255]);

    for x in 0..camera.width_px {
        for y in 0..camera.height_px {
            if x % 160 == 0 || y % 160 == 0 {
                img.put_pixel(x, y, major_color);
            } else if x % 40 == 0 || y % 40 == 0 {
                img.put_pixel(x, y, minor_color);
            }
        }
    }

    let center_x = camera.width_px / 2;
    let center_y = camera.height_px / 2;
    let cross_half = (camera.width_px.min(camera.height_px) / 8).max(20);
    for dx in 0..=cross_half {
        if center_x + dx < camera.width_px {
            img.put_pixel(center_x + dx, center_y, accent);
        }
        if center_x >= dx {
            img.put_pixel(center_x - dx, center_y, accent);
        }
    }
    for dy in 0..=cross_half {
        if center_y + dy < camera.height_px {
            img.put_pixel(center_x, center_y + dy, accent);
        }
        if center_y >= dy {
            img.put_pixel(center_x, center_y - dy, accent);
        }
    }

    img
}

fn capture_mock_frame(camera: &CameraDeviceInfo) -> Result<CameraFrameHandle, String> {
    let dir = frame_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create frame directory: {e}"))?;
    let handle_id = Uuid::new_v4().to_string();
    let file_path = dir.join(format!("{handle_id}.png"));
    let img = draw_mock_frame(camera);
    img.save(&file_path)
        .map_err(|e| format!("Failed to save camera frame: {e}"))?;

    Ok(CameraFrameHandle {
        handle_id,
        file_path: file_path.to_string_lossy().to_string(),
        width_px: camera.width_px,
        height_px: camera.height_px,
        media_type: "image/png".to_string(),
        captured_at: Utc::now().to_rfc3339(),
    })
}

/// Ordered list of native capture resolution requests: try the saved
/// calibration/alignment resolution first when valid, then fall back to the
/// camera's highest available resolution (`None`).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn native_capture_resolution_plan(
    preferred_resolution: Option<(u32, u32)>,
) -> Vec<Option<(u32, u32)>> {
    match preferred_resolution {
        Some((width, height)) if width > 0 && height > 0 => vec![Some((width, height)), None],
        _ => vec![None],
    }
}

fn capture_native_frame(
    camera: &CameraDeviceInfo,
    preferred_resolution: Option<(u32, u32)>,
) -> Result<CameraFrameHandle, String> {
    #[cfg(target_os = "macos")]
    let img = macos::snapshot(camera, preferred_resolution)?;
    #[cfg(not(target_os = "macos"))]
    let img = {
        use nokhwa::utils::Resolution;
        #[cfg(windows)]
        let _lease = claim_camera_stream()?;
        let info = native_camera_info_for_id(&camera.camera_id, false)?;
        let Some(backend) = nokhwa::native_api_backend() else {
            return Err("Native camera capture is not supported on this platform".to_string());
        };
        let plan = native_capture_resolution_plan(preferred_resolution);
        let mut last_err = None;
        let mut decoded_img = None;
        for candidate in plan {
            let requested = match candidate {
                Some((width, height)) => RequestedFormat::new::<RgbFormat>(
                    RequestedFormatType::HighestResolution(Resolution::new(width, height)),
                ),
                None => RequestedFormat::new::<RgbFormat>(
                    RequestedFormatType::AbsoluteHighestResolution,
                ),
            };
            let native_camera = match Camera::with_backend(info.index().clone(), requested, backend)
            {
                Ok(cam) => cam,
                Err(e) => {
                    if let Some((width, height)) = candidate {
                        warn!(
                            camera = %camera.display_name,
                            width,
                            height,
                            error = %e,
                            "Saved capture resolution unavailable on native camera; falling back to highest resolution",
                        );
                    }
                    last_err = Some(format!(
                        "Failed to open native camera '{}': {e}",
                        camera.display_name
                    ));
                    continue;
                }
            };
            #[cfg(target_os = "linux")]
            let frame_res = capture_linux_frame(native_camera);
            #[cfg(not(target_os = "linux"))]
            let frame_res = {
                let mut native_camera = native_camera;
                native_camera
                    .open_stream()
                    .map_err(|e| {
                        format!(
                            "Failed to start native camera '{}': {e}",
                            camera.display_name
                        )
                    })
                    .and_then(|()| {
                        native_camera
                            .frame()
                            .map_err(|e| format!("Failed to capture native camera frame: {e}"))
                    })
            };
            let frame = match frame_res {
                Ok(frame) => frame,
                Err(e) => {
                    if let Some((width, height)) = candidate {
                        warn!(
                            camera = %camera.display_name,
                            width,
                            height,
                            error = %e,
                            "Capture at saved resolution failed; falling back to highest resolution",
                        );
                    }
                    last_err = Some(e);
                    continue;
                }
            };
            match frame.decode_image::<RgbFormat>() {
                Ok(img) => {
                    decoded_img = Some(img);
                    break;
                }
                Err(e) => {
                    if let Some((width, height)) = candidate {
                        warn!(
                            camera = %camera.display_name,
                            width,
                            height,
                            error = %e,
                            "Failed to decode frame at saved resolution; falling back to highest resolution",
                        );
                    }
                    last_err = Some(format!("Failed to decode native camera frame: {e}"));
                }
            }
        }
        decoded_img.ok_or_else(|| {
            last_err.unwrap_or_else(|| "Failed to capture native camera frame".to_string())
        })?
    };
    let dir = frame_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create frame directory: {e}"))?;
    let handle_id = Uuid::new_v4().to_string();
    let file_path = dir.join(format!("{handle_id}.png"));
    img.save(&file_path)
        .map_err(|e| format!("Failed to save camera frame: {e}"))?;

    Ok(CameraFrameHandle {
        handle_id,
        file_path: file_path.to_string_lossy().to_string(),
        width_px: img.width(),
        height_px: img.height(),
        media_type: "image/png".to_string(),
        captured_at: Utc::now().to_rfc3339(),
    })
}

#[cfg(target_os = "linux")]
fn capture_linux_frame(camera: Camera) -> Result<nokhwa::Buffer, String> {
    let mut capture = None;
    linux_stream(camera, |buffer| {
        capture = Some(buffer);
        Ok(false)
    })?;
    capture.ok_or_else(|| "Camera returned no frame".into())
}

#[cfg(target_os = "linux")]
fn linux_stream(
    camera: Camera,
    mut consume: impl FnMut(nokhwa::Buffer) -> Result<bool, String>,
) -> Result<(), String> {
    use nokhwa::utils::{CameraIndex, FrameFormat};
    use v4l::io::traits::CaptureStream;
    use v4l::video::Capture;

    let index = camera.index().clone();
    let format = camera.camera_format();
    // Nokhwa negotiates a decodable format. Its Linux stream has no timeout;
    // read the configured device with a bounded V4L2 stream instead.
    drop(camera);
    let device = match index {
        CameraIndex::Index(index) => v4l::Device::new(index as usize),
        CameraIndex::String(path) => v4l::Device::with_path(path),
    }
    .map_err(|error| format!("Failed to open native camera: {error}"))?;
    let fourcc = v4l::FourCC::new(match format.format() {
        FrameFormat::MJPEG => b"MJPG",
        FrameFormat::YUYV => b"YUYV",
        FrameFormat::GRAY => b"GRAY",
        FrameFormat::RAWRGB => b"RGB3",
        FrameFormat::RAWBGR => b"BGR3",
        FrameFormat::NV12 => b"NV12",
    });
    let configured = device
        .set_format(&v4l::Format::new(format.width(), format.height(), fourcc))
        .map_err(|error| format!("Failed to configure native camera: {error}"))?;
    if configured.width != format.width()
        || configured.height != format.height()
        || configured.fourcc != fourcc
    {
        return Err("Native camera did not accept the selected capture format".to_string());
    }
    let mut stream =
        v4l::io::mmap::Stream::with_buffers(&device, v4l::buffer::Type::VideoCapture, 4)
            .map_err(|error| format!("Failed to start native camera: {error}"))?;
    stream.set_timeout(std::time::Duration::from_secs(8));
    // Let auto-exposure settle, matching the browser path's warm-up frames.
    for _ in 0..2 {
        stream
            .next()
            .map_err(|error| format!("Failed to warm up native camera: {error}"))?;
    }
    loop {
        let (bytes, _) = stream
            .next()
            .map_err(|error| format!("Failed to capture native camera frame: {error}"))?;
        if !consume(nokhwa::Buffer::new(
            format.resolution(),
            bytes,
            format.format(),
        ))? {
            return Ok(());
        }
    }
}

pub fn capture_frame_for_device(camera: &CameraDeviceInfo) -> Result<CameraFrameHandle, String> {
    capture_frame_for_device_with_resolution(camera, None)
}

pub fn capture_frame_for_device_with_resolution(
    camera: &CameraDeviceInfo,
    preferred_resolution: Option<(u32, u32)>,
) -> Result<CameraFrameHandle, String> {
    match camera.backend_kind {
        CameraBackendKind::MockSnapshot => capture_mock_frame(camera),
        CameraBackendKind::Native => capture_native_frame(camera, preferred_resolution),
        CameraBackendKind::NetworkHttp => {
            Err("Network camera capture requires the configured camera URL".to_string())
        }
    }
}

pub fn capture_frame(camera_id: &str) -> Result<CameraFrameHandle, String> {
    let camera = get_camera(camera_id)?;
    capture_frame_for_device(&camera)
}

/// The sensor mode the laser's height table was made in.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
const BSL_FOCUS_SIZE: (u32, u32) = (3264, 2448);

/// The name a camera is listed under. Linux reports many USB cameras as
/// "Name: Name", with the second copy cut short. Show the name once, so a
/// camera has the same name on every system.
pub fn camera_display_name(reported: &str) -> String {
    let reported = reported.trim();
    if let Some((name, repeat)) = reported.split_once(": ") {
        let repeat = repeat.trim();
        if !repeat.is_empty() && name.starts_with(repeat) {
            return name.to_owned();
        }
    }
    reported.to_owned()
}

/// Acquire a fresh image in the height table's native sensor mode.
/// Opening a new stream keeps a buffered pre-movement frame out of autofocus.
pub fn capture_bsl_focus_image(camera_id: &str) -> Result<image::RgbImage, String> {
    #[cfg(target_os = "macos")]
    {
        macos::Stream::focus(camera_id)?.read()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = camera_id;
        Err("Focus capture is taken by the app window on this system.".into())
    }
    #[cfg(target_os = "linux")]
    {
        use nokhwa::utils::CameraIndex;
        use v4l::io::traits::CaptureStream;
        use v4l::video::Capture;
        let info = native_camera_info_for_id(camera_id, true)?;
        if camera_display_name(&info.human_name()) != BSL_FOCUS_CAMERA {
            return Err("Select the laser's factory camera to autofocus.".into());
        }
        let device = match info.index().clone() {
            CameraIndex::Index(index) => v4l::Device::new(index as usize),
            CameraIndex::String(path) => v4l::Device::with_path(path),
        }
        .map_err(|error| format!("Cannot open the focus camera: {error}"))?;
        let (width, height) = BSL_FOCUS_SIZE;
        let fourcc = v4l::FourCC::new(b"MJPG");
        let configured = device
            .set_format(&v4l::Format::new(width, height, fourcc))
            .map_err(|error| format!("Cannot set up the focus camera: {error}"))?;
        if (configured.width, configured.height, configured.fourcc) != (width, height, fourcc) {
            return Err("The camera did not provide the calibration mode.".into());
        }
        // A new stream each time keeps a picture from before the lift moved
        // out, and the time limit keeps a silent camera from hanging autofocus.
        let mut stream =
            v4l::io::mmap::Stream::with_buffers(&device, v4l::buffer::Type::VideoCapture, 4)
                .map_err(|error| format!("Cannot start the focus camera: {error}"))?;
        stream.set_timeout(std::time::Duration::from_secs(8));
        for _ in 0..7 {
            stream.next().map_err(|e| e.to_string())?;
        }
        let (bytes, _) = stream.next().map_err(|e| e.to_string())?;
        image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
            .map(|im| im.into_rgb8())
            .map_err(|e| format!("Invalid camera frame: {e}"))
    }
    #[cfg(windows)]
    {
        let mut camera = FocusCamera::open(camera_id)?;
        camera.read_after_settle()
    }
}

// A cancelled native read can still be finishing on the capture
// thread. Keep the lease until exposure restoration and stream teardown finish.
#[cfg(any(windows, target_os = "macos"))]
static CAMERA_STREAM: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(any(windows, target_os = "macos"))]
fn claim_camera_stream() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    CAMERA_STREAM
        .try_lock()
        .map_err(|_| "The camera is busy. Try again in a moment.".into())
}

#[cfg(any(windows, test))]
const FOCUS_SETTLE: Duration = Duration::from_millis(400);

#[cfg(any(windows, test))]
fn focus_frame_ready(elapsed: Duration, first: Option<Duration>, next: Option<Duration>) -> bool {
    elapsed >= FOCUS_SETTLE
        && first.is_none_or(|initial| {
            next.is_some_and(|end| end.saturating_sub(initial) >= FOCUS_SETTLE)
        })
}

/// Kept on its capture thread for one focus operation. The stream is never
/// shared between runs, profiles or controllers.
#[cfg(windows)]
pub struct FocusCamera {
    camera: Camera,
    previous_exposure: Option<i64>,
    _lease: std::sync::MutexGuard<'static, ()>,
}
#[cfg(windows)]
impl Drop for FocusCamera {
    fn drop(&mut self) {
        use nokhwa::utils::{ControlValueSetter, KnownCameraControl};
        if let Some(prev) = self.previous_exposure.take()
            && let Err(err) = self.camera.set_camera_control(
                KnownCameraControl::Exposure,
                ControlValueSetter::Integer(prev),
            )
        {
            tracing::warn!("Failed to restore camera exposure: {err}");
        }
    }
}

#[cfg(windows)]
impl FocusCamera {
    pub fn open(camera_id: &str) -> Result<Self, String> {
        use nokhwa::utils::{ApiBackend, CameraFormat, FrameFormat, Resolution};
        let lease = claim_camera_stream()?;
        let info = native_camera_info_for_id(camera_id, true)?;
        if camera_display_name(&info.human_name()) != BSL_FOCUS_CAMERA {
            return Err("Select the laser's factory camera to autofocus.".into());
        }
        let mode = CameraFormat::new(
            Resolution::new(BSL_FOCUS_SIZE.0, BSL_FOCUS_SIZE.1),
            FrameFormat::MJPEG,
            15,
        );
        let requested = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Exact(mode));
        let mut camera =
            Camera::with_backend(info.index().clone(), requested, ApiBackend::MediaFoundation)
                .map_err(|error| format!("Cannot open the focus camera: {error}"))?;
        camera.open_stream().map_err(|e| e.to_string())?;
        Ok(Self {
            camera,
            previous_exposure: None,
            _lease: lease,
        })
    }

    pub fn set_pilot_exposure(&mut self, red_only: bool) -> Result<(), String> {
        use nokhwa::utils::{ControlValueSetter, KnownCameraControl, KnownCameraControlFlag};
        let key = KnownCameraControl::Exposure;
        let current = self
            .camera
            .camera_control(key)
            .map_err(|e| format!("Reading exposure: {e}"))?;
        let ControlValueSetter::Integer(previous) = current.value() else {
            return Err("Expected a manual exposure value.".into());
        };
        if !current.flag().contains(&KnownCameraControlFlag::Manual) {
            return Err("The pilot camera is not in manual exposure mode.".into());
        }
        // Retain the pre-run value across every switch and restore it on drop.
        self.previous_exposure.get_or_insert(previous);
        let exposure = if red_only { -4 } else { -7 };
        self.camera
            .set_camera_control(key, ControlValueSetter::Integer(exposure))
            .map_err(|e| format!("Short exposure: {e}"))?;
        if self
            .camera
            .camera_control(key)
            .map_err(|e| e.to_string())?
            .value()
            != ControlValueSetter::Integer(exposure)
        {
            return Err("Camera did not confirm pilot exposure.".into());
        }
        Ok(())
    }

    pub fn discard(&mut self) -> Result<(), String> {
        self.camera
            .frame_raw()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Start measuring only after the service verified stationary axes.
    /// Discard at least seven frames AND wait for live camera time to pass,
    /// even if the driver returns several buffered frames immediately.
    pub fn read_after_settle(&mut self) -> Result<image::RgbImage, String> {
        let camera = &mut self.camera;
        let first = camera
            .frame()
            .map_err(|e| e.to_string())?
            .capture_timestamp();
        // The first frame can block during startup. Both clocks start here.
        let start = Instant::now();
        for _ in 0..6 {
            camera.frame_raw().map_err(|e| e.to_string())?;
        }
        while start.elapsed() < FOCUS_SETTLE {
            camera.frame_raw().map_err(|e| e.to_string())?;
        }
        let frame = loop {
            let frame = camera.frame().map_err(|e| e.to_string())?;
            if focus_frame_ready(start.elapsed(), first, frame.capture_timestamp()) {
                break frame;
            }
            if start.elapsed() >= Duration::from_secs(2) {
                return Err("Focus camera did not deliver a fresh image.".into());
            }
        };
        if frame.resolution() != nokhwa::utils::Resolution::new(BSL_FOCUS_SIZE.0, BSL_FOCUS_SIZE.1)
            || frame.source_frame_format() != nokhwa::utils::FrameFormat::MJPEG
        {
            return Err("The camera did not provide the calibration mode.".into());
        }
        image::load_from_memory_with_format(frame.buffer(), image::ImageFormat::Jpeg)
            .map(|im| im.into_rgb8())
            .map_err(|e| format!("Invalid camera frame: {e}"))
    }
}

#[derive(Debug, Clone, Copy)]
struct SimilaritySolution {
    scale: f64,
    rotation_rad: f64,
    tx: f64,
    ty: f64,
    rmse: f64,
}

pub(crate) fn quality_score(rmse: f64) -> f64 {
    (1.0 / (1.0 + rmse.max(0.0))).clamp(0.0, 1.0)
}

fn solve_similarity(src: &[(f64, f64)], dst: &[(f64, f64)]) -> Result<SimilaritySolution, String> {
    if src.len() != dst.len() {
        return Err("Point counts do not match".to_string());
    }
    if src.len() < 3 {
        return Err("At least three point pairs are required".to_string());
    }
    if src
        .iter()
        .chain(dst.iter())
        .any(|(x, y)| !x.is_finite() || !y.is_finite())
    {
        return Err("Calibration points must contain finite coordinates".to_string());
    }
    if !points_span_area(src) {
        return Err("Source points must span a non-zero area".to_string());
    }
    if !points_span_area(dst) {
        return Err("Destination points must span a non-zero area".to_string());
    }

    let count = src.len() as f64;
    let (src_cx, src_cy) = src
        .iter()
        .fold((0.0, 0.0), |(ax, ay), (x, y)| (ax + x, ay + y));
    let (dst_cx, dst_cy) = dst
        .iter()
        .fold((0.0, 0.0), |(ax, ay), (x, y)| (ax + x, ay + y));
    let src_cx = src_cx / count;
    let src_cy = src_cy / count;
    let dst_cx = dst_cx / count;
    let dst_cy = dst_cy / count;

    let mut a = 0.0;
    let mut b = 0.0;
    let mut denom = 0.0;
    for ((sx, sy), (dx, dy)) in src.iter().zip(dst.iter()) {
        let sx = sx - src_cx;
        let sy = sy - src_cy;
        let dx = dx - dst_cx;
        let dy = dy - dst_cy;
        a += sx * dx + sy * dy;
        b += sx * dy - sy * dx;
        denom += sx * sx + sy * sy;
    }
    if denom.abs() < f64::EPSILON {
        return Err("Source points are degenerate".to_string());
    }

    let scale = (a.hypot(b)) / denom;
    if !scale.is_finite() || scale <= f64::EPSILON {
        return Err("Calibration produced an invalid scale".to_string());
    }
    let rotation_rad = b.atan2(a);
    let cos_r = rotation_rad.cos();
    let sin_r = rotation_rad.sin();
    let tx = dst_cx - scale * (cos_r * src_cx - sin_r * src_cy);
    let ty = dst_cy - scale * (sin_r * src_cx + cos_r * src_cy);

    let rmse = (src
        .iter()
        .zip(dst.iter())
        .map(|((sx, sy), (dx, dy))| {
            let x = scale * (cos_r * sx - sin_r * sy) + tx;
            let y = scale * (sin_r * sx + cos_r * sy) + ty;
            let ex = x - dx;
            let ey = y - dy;
            ex * ex + ey * ey
        })
        .sum::<f64>()
        / count)
        .sqrt();

    Ok(SimilaritySolution {
        scale,
        rotation_rad,
        tx,
        ty,
        rmse,
    })
}

fn points_span_area(points: &[(f64, f64)]) -> bool {
    let mut max_distance_squared = 0.0_f64;
    for (index, first) in points.iter().enumerate() {
        for second in points.iter().skip(index + 1) {
            max_distance_squared = max_distance_squared
                .max((first.0 - second.0).powi(2) + (first.1 - second.1).powi(2));
        }
    }
    if max_distance_squared <= f64::EPSILON {
        return false;
    }

    for first_index in 0..points.len() {
        for second_index in (first_index + 1)..points.len() {
            for third_index in (second_index + 1)..points.len() {
                let first = points[first_index];
                let second = points[second_index];
                let third = points[third_index];
                let twice_area = (second.0 - first.0) * (third.1 - first.1)
                    - (second.1 - first.1) * (third.0 - first.0);
                if twice_area.abs() > max_distance_squared * 1e-9 {
                    return true;
                }
            }
        }
    }
    false
}

fn solve_linear_8(mut matrix: [[f64; 8]; 8], mut rhs: [f64; 8]) -> Option<[f64; 8]> {
    for column in 0..8 {
        let mut pivot = column;
        for row in (column + 1)..8 {
            if matrix[row][column].abs() > matrix[pivot][column].abs() {
                pivot = row;
            }
        }
        if !matrix[pivot][column].is_finite() || matrix[pivot][column].abs() < 1e-10 {
            return None;
        }
        if pivot != column {
            matrix.swap(pivot, column);
            rhs.swap(pivot, column);
        }

        let divisor = matrix[column][column];
        for value in &mut matrix[column][column..] {
            *value /= divisor;
        }
        rhs[column] /= divisor;

        for row in 0..8 {
            if row == column {
                continue;
            }
            let factor = matrix[row][column];
            if factor.abs() < f64::EPSILON {
                continue;
            }
            let pivot_values = matrix[column];
            for (value, pivot_value) in matrix[row][column..]
                .iter_mut()
                .zip(&pivot_values[column..])
            {
                *value -= factor * pivot_value;
            }
            rhs[row] -= factor * rhs[column];
        }
    }
    rhs.iter().all(|value| value.is_finite()).then_some(rhs)
}

fn solve_homography(src: &[(f64, f64)], dst: &[(f64, f64)]) -> Option<[f64; 9]> {
    if src.len() != dst.len() || src.len() < 4 {
        return None;
    }

    let mut normal = [[0.0_f64; 8]; 8];
    let mut rhs = [0.0_f64; 8];
    let mut accumulate = |row: [f64; 8], target: f64| {
        for i in 0..8 {
            rhs[i] += row[i] * target;
            for j in 0..8 {
                normal[i][j] += row[i] * row[j];
            }
        }
    };

    for ((x, y), (u, v)) in src.iter().zip(dst.iter()) {
        accumulate([*x, *y, 1.0, 0.0, 0.0, 0.0, -*u * *x, -*u * *y], *u);
        accumulate([0.0, 0.0, 0.0, *x, *y, 1.0, -*v * *x, -*v * *y], *v);
    }

    let solved = solve_linear_8(normal, rhs)?;
    Some([
        solved[0], solved[1], solved[2], solved[3], solved[4], solved[5], solved[6], solved[7], 1.0,
    ])
}

fn apply_homography(point: (f64, f64), homography: &[f64; 9]) -> Option<(f64, f64)> {
    let denominator = homography[6] * point.0 + homography[7] * point.1 + homography[8];
    if !denominator.is_finite() || denominator.abs() < 1e-8 {
        return None;
    }
    let x = (homography[0] * point.0 + homography[1] * point.1 + homography[2]) / denominator;
    let y = (homography[3] * point.0 + homography[4] * point.1 + homography[5]) / denominator;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn normalize_image_point(x: f64, y: f64, width_px: u32, height_px: u32) -> (f64, f64) {
    (
        x * 2.0 / f64::from(width_px) - 1.0,
        y * 2.0 / f64::from(height_px) - 1.0,
    )
}

fn correct_radial(point: (f64, f64), coefficient: f64) -> Option<(f64, f64)> {
    let radius_squared = point.0 * point.0 + point.1 * point.1;
    let denominator = 1.0 + coefficient * radius_squared;
    if !denominator.is_finite() || denominator <= 0.1 {
        return None;
    }
    Some((point.0 / denominator, point.1 / denominator))
}

fn inverse_similarity_point(point: (f64, f64), transform: &SimilarityTransform) -> (f64, f64) {
    let translated_x = point.0 - transform.translation_x;
    let translated_y = point.1 - transform.translation_y;
    let rotation = -transform.rotation_deg.to_radians();
    let cos = rotation.cos();
    let sin = rotation.sin();
    (
        (cos * translated_x - sin * translated_y) / transform.scale,
        (sin * translated_x + cos * translated_y) / transform.scale,
    )
}

fn normalized_output_point(
    workspace_point: (f64, f64),
    output_width_px: u32,
    output_height_px: u32,
    transform: &SimilarityTransform,
) -> (f64, f64) {
    let output = inverse_similarity_point(workspace_point, transform);
    (
        output.0 * 2.0 / f64::from(output_width_px) - 1.0,
        output.1 * 2.0 / f64::from(output_height_px) - 1.0,
    )
}

fn warp_rmse_mm(
    src: &[(f64, f64)],
    workspace_dst: &[(f64, f64)],
    homography: &[f64; 9],
    radial_coefficient: f64,
    output_width_px: u32,
    output_height_px: u32,
    transform: &SimilarityTransform,
) -> Option<f64> {
    let mut squared_error = 0.0;
    for (source, expected) in src.iter().zip(workspace_dst.iter()) {
        let corrected = correct_radial(*source, radial_coefficient)?;
        let normalized_output = apply_homography(corrected, homography)?;
        let output_x = (normalized_output.0 + 1.0) * f64::from(output_width_px) / 2.0;
        let output_y = (normalized_output.1 + 1.0) * f64::from(output_height_px) / 2.0;
        let actual = {
            let rotation = transform.rotation_deg.to_radians();
            let cos = rotation.cos();
            let sin = rotation.sin();
            (
                transform.scale * (cos * output_x - sin * output_y) + transform.translation_x,
                transform.scale * (sin * output_x + cos * output_y) + transform.translation_y,
            )
        };
        squared_error += (actual.0 - expected.0).powi(2) + (actual.1 - expected.1).powi(2);
    }
    Some((squared_error / src.len() as f64).sqrt())
}

fn fit_warp(
    src: &[(f64, f64)],
    normalized_dst: &[(f64, f64)],
    workspace_dst: &[(f64, f64)],
    radial_coefficient: f64,
    output_width_px: u32,
    output_height_px: u32,
    transform: &SimilarityTransform,
) -> Option<([f64; 9], f64)> {
    let corrected = src
        .iter()
        .map(|point| correct_radial(*point, radial_coefficient))
        .collect::<Option<Vec<_>>>()?;
    let homography = solve_homography(&corrected, normalized_dst)?;
    let rmse = warp_rmse_mm(
        src,
        workspace_dst,
        &homography,
        radial_coefficient,
        output_width_px,
        output_height_px,
        transform,
    )?;
    Some((homography, rmse))
}

/// Solve an installed-camera alignment that can correct perspective and, with
/// six or more well-spread points, radial wide-angle distortion.
pub fn solve_warped_alignment(
    points: &AlignmentPointSet,
    image_width_px: u32,
    image_height_px: u32,
    workspace_width_mm: f64,
    workspace_height_mm: f64,
) -> Result<CameraAlignment, String> {
    solve_warped_alignment_with_lens(
        points,
        image_width_px,
        image_height_px,
        workspace_width_mm,
        workspace_height_mm,
        None,
    )
}

pub fn solve_warped_alignment_with_lens(
    points: &AlignmentPointSet,
    image_width_px: u32,
    image_height_px: u32,
    workspace_width_mm: f64,
    workspace_height_mm: f64,
    lens: Option<LensModel>,
) -> Result<CameraAlignment, String> {
    if image_width_px == 0 || image_height_px == 0 {
        return Err("Camera frame dimensions must be greater than zero".to_string());
    }
    if !workspace_width_mm.is_finite()
        || !workspace_height_mm.is_finite()
        || workspace_width_mm <= 0.0
        || workspace_height_mm <= 0.0
    {
        return Err("Workspace dimensions must be greater than zero".to_string());
    }
    if points.points.len() < 4 {
        return Err("At least four point pairs are required for corrected alignment".to_string());
    }
    if points.points.iter().any(|point| {
        !point.camera_x.is_finite()
            || !point.camera_y.is_finite()
            || !point.workspace_x_mm.is_finite()
            || !point.workspace_y_mm.is_finite()
            || point.camera_x < 0.0
            || point.camera_y < 0.0
            || point.camera_x > f64::from(image_width_px)
            || point.camera_y > f64::from(image_height_px)
            || point.workspace_x_mm < 0.0
            || point.workspace_y_mm < 0.0
            || point.workspace_x_mm > workspace_width_mm
            || point.workspace_y_mm > workspace_height_mm
    }) {
        return Err(
            "Alignment points must fall within the captured frame and workspace".to_string(),
        );
    }

    let source_pixels = points
        .points
        .iter()
        .map(|point| (point.camera_x, point.camera_y))
        .collect::<Vec<_>>();
    let workspace_dst = points
        .points
        .iter()
        .map(|point| (point.workspace_x_mm, point.workspace_y_mm))
        .collect::<Vec<_>>();
    if !points_span_area(&source_pixels) {
        return Err("Camera points must span a non-zero area".to_string());
    }
    if !points_span_area(&workspace_dst) {
        return Err("Workspace points must span a non-zero area".to_string());
    }

    let pixels_per_mm = (f64::from(image_width_px) / workspace_width_mm)
        .min(f64::from(image_height_px) / workspace_height_mm)
        .max(1.0);
    let output_width_px = (workspace_width_mm * pixels_per_mm)
        .round()
        .clamp(1.0, f64::from(image_width_px)) as u32;
    let output_height_px = (workspace_height_mm * pixels_per_mm)
        .round()
        .clamp(1.0, f64::from(image_height_px)) as u32;
    let transform = {
        let scale = (workspace_width_mm / f64::from(output_width_px))
            .min(workspace_height_mm / f64::from(output_height_px));
        SimilarityTransform {
            scale,
            rotation_deg: 0.0,
            translation_x: (workspace_width_mm - f64::from(output_width_px) * scale) / 2.0,
            translation_y: (workspace_height_mm - f64::from(output_height_px) * scale) / 2.0,
        }
    };
    let src = source_pixels
        .iter()
        .map(|&pixel| {
            let (x, y) = match lens {
                Some(model) => model
                    .undistort_pixel(pixel)
                    .ok_or("The camera lens correction is unstable at an alignment point.")?,
                None => pixel,
            };
            Ok::<_, &str>(normalize_image_point(x, y, image_width_px, image_height_px))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let normalized_dst = workspace_dst
        .iter()
        .map(|point| normalized_output_point(*point, output_width_px, output_height_px, &transform))
        .collect::<Vec<_>>();

    let (zero_homography, zero_rmse) = fit_warp(
        &src,
        &normalized_dst,
        &workspace_dst,
        0.0,
        output_width_px,
        output_height_px,
        &transform,
    )
    .ok_or_else(|| {
        "Camera alignment points could not produce a stable perspective correction".to_string()
    })?;

    let mut best = (0.0, zero_homography, zero_rmse);
    if lens.is_none() && points.points.len() >= 6 {
        let mut coefficient = -0.38;
        while coefficient <= 0.800_001 {
            if let Some((homography, rmse)) = fit_warp(
                &src,
                &normalized_dst,
                &workspace_dst,
                coefficient,
                output_width_px,
                output_height_px,
                &transform,
            ) && rmse < best.2
            {
                best = (coefficient, homography, rmse);
            }
            coefficient += 0.02;
        }

        let mut low = (best.0 - 0.03).max(-0.38);
        let mut high = (best.0 + 0.03).min(0.8);
        for _ in 0..24 {
            let left = low + (high - low) / 3.0;
            let right = high - (high - low) / 3.0;
            let left_fit = fit_warp(
                &src,
                &normalized_dst,
                &workspace_dst,
                left,
                output_width_px,
                output_height_px,
                &transform,
            );
            let right_fit = fit_warp(
                &src,
                &normalized_dst,
                &workspace_dst,
                right,
                output_width_px,
                output_height_px,
                &transform,
            );
            match (left_fit, right_fit) {
                (Some((left_h, left_rmse)), Some((right_h, right_rmse))) => {
                    if left_rmse <= right_rmse {
                        high = right;
                        if left_rmse < best.2 {
                            best = (left, left_h, left_rmse);
                        }
                    } else {
                        low = left;
                        if right_rmse < best.2 {
                            best = (right, right_h, right_rmse);
                        }
                    }
                }
                (Some((left_h, left_rmse)), None) => {
                    high = right;
                    if left_rmse < best.2 {
                        best = (left, left_h, left_rmse);
                    }
                }
                (None, Some((right_h, right_rmse))) => {
                    low = left;
                    if right_rmse < best.2 {
                        best = (right, right_h, right_rmse);
                    }
                }
                (None, None) => break,
            }
        }

        let meaningful_improvement = zero_rmse - best.2 > zero_rmse.mul_add(0.05, 0.05);
        if !meaningful_improvement {
            best = (0.0, zero_homography, zero_rmse);
        }
    }

    Ok(CameraAlignment {
        transform,
        image_warp: Some(CameraImageWarp {
            output_width_px,
            output_height_px,
            homography: best.1,
            radial_coefficient: best.0,
            pinhole_lens: match lens {
                Some(LensModel::Pinhole(model)) => Some(model),
                _ => None,
            },
            fisheye_lens: match lens {
                Some(LensModel::Fisheye(model)) => Some(model),
                _ => None,
            },
        }),
        image_width_px: Some(image_width_px),
        image_height_px: Some(image_height_px),
        rmse_mm: best.2,
        quality_score: quality_score(best.2),
        solved_at: Utc::now().to_rfc3339(),
        centered_bed_mm: None,
        source: CameraAlignmentSource::SolvedPoints,
        pattern_fit: None,
    })
}

pub fn solve_calibration(points: &CalibrationPointSet) -> Result<CalibrationSolveResult, String> {
    if points.image_width_px == 0 || points.image_height_px == 0 {
        return Err("Camera frame dimensions must be greater than zero".to_string());
    }
    if points.points.iter().any(|point| {
        point.image_x < 0.0
            || point.image_y < 0.0
            || point.image_x > f64::from(points.image_width_px)
            || point.image_y > f64::from(points.image_height_px)
    }) {
        return Err("Image calibration points must fall within the captured frame".to_string());
    }
    let src = points
        .points
        .iter()
        .map(|point| (point.image_x, point.image_y))
        .collect::<Vec<_>>();
    let dst = points
        .points
        .iter()
        .map(|point| (point.reference_x, point.reference_y))
        .collect::<Vec<_>>();
    let solution = solve_similarity(&src, &dst)?;
    let calibration = CameraCalibration {
        image_width_px: points.image_width_px,
        image_height_px: points.image_height_px,
        transform: SimilarityTransform {
            scale: solution.scale,
            rotation_deg: solution.rotation_rad * 180.0 / PI,
            translation_x: solution.tx,
            translation_y: solution.ty,
        },
        rmse_px: solution.rmse,
        quality_score: quality_score(solution.rmse),
        solved_at: Utc::now().to_rfc3339(),
    };
    Ok(CalibrationSolveResult {
        calibration,
        point_count: points.points.len(),
    })
}

pub fn solve_alignment(points: &AlignmentPointSet) -> Result<CameraAlignment, String> {
    let src = points
        .points
        .iter()
        .map(|point| (point.camera_x, point.camera_y))
        .collect::<Vec<_>>();
    let dst = points
        .points
        .iter()
        .map(|point| (point.workspace_x_mm, point.workspace_y_mm))
        .collect::<Vec<_>>();
    let solution = solve_similarity(&src, &dst)?;
    Ok(CameraAlignment {
        transform: SimilarityTransform {
            scale: solution.scale,
            rotation_deg: solution.rotation_rad * 180.0 / PI,
            translation_x: solution.tx,
            translation_y: solution.ty,
        },
        image_warp: None,
        image_width_px: None,
        image_height_px: None,
        rmse_mm: solution.rmse,
        quality_score: quality_score(solution.rmse),
        solved_at: Utc::now().to_rfc3339(),
        centered_bed_mm: None,
        source: CameraAlignmentSource::SolvedPoints,
        pattern_fit: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::{AlignmentPoint, CalibrationPoint};

    #[test]
    fn focus_settling_requires_live_time_after_the_first_frame() {
        let ms = Duration::from_millis;
        // A slow first frame at 250 ms cannot count towards the 400 ms window.
        assert!(!focus_frame_ready(ms(150), Some(ms(250)), Some(ms(400))));
        assert!(!focus_frame_ready(ms(400), Some(ms(250)), Some(ms(640))));
        assert!(!focus_frame_ready(ms(430), Some(ms(250)), None));
        assert!(focus_frame_ready(ms(430), Some(ms(250)), Some(ms(660))));
        assert!(!focus_frame_ready(ms(399), None, None));
        assert!(focus_frame_ready(ms(400), None, None));
    }

    #[test]
    fn a_camera_linux_names_twice_is_listed_once() {
        for (reported, shown) in [
            ("LP-OCM-G160U2C-J: LP-OCM-G160U2", "LP-OCM-G160U2C-J"),
            ("Integrated Camera: Integrated C", "Integrated Camera"),
            ("LP-OCM-G160U2C-J", "LP-OCM-G160U2C-J"),
            ("Scope: left eye", "Scope: left eye"),
            ("  ", ""),
        ] {
            assert_eq!(camera_display_name(reported), shown);
        }
    }

    #[test]
    fn list_cameras_returns_devices() {
        let devices = list_cameras();
        assert_eq!(
            devices
                .iter()
                .any(|device| device.backend_kind == CameraBackendKind::MockSnapshot),
            mock_cameras_enabled()
        );
    }

    fn assert_valid_native_suffix(camera_id: &str) {
        let suffix = camera_id
            .strip_prefix(NATIVE_CAMERA_PREFIX)
            .expect("native camera id must start with camera-native:");
        assert!(
            (1..=MAX_CAMERA_SUFFIX_LEN).contains(&suffix.len()),
            "suffix length out of bounds: {suffix}"
        );
        assert!(
            suffix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "suffix contains invalid characters: {suffix}"
        );
    }

    #[test]
    fn native_camera_slug_preserves_stable_unique_ids() {
        assert_eq!(
            native_camera_slug("6C707041-05AC-0010-0008-000000000001"),
            "6c707041-05ac-0010-0008-000000000001"
        );
    }

    #[test]
    fn macos_uvc_id_survives_usb_port_move_and_preserves_non_uvc_uuids() {
        let port_a = serde_json::json!({
            "SPCameraDataType": [
                {
                    "_name": "LP-OCM-G160U2C-J",
                    "spcamera_model-id": "UVC Camera VendorID_3141 ProductID_25453",
                    "spcamera_unique-id": "0x1422200c45636d"
                },
                {
                    "_name": "FaceTime HD Camera",
                    "spcamera_model-id": "Apple Camera",
                    "spcamera_unique-id": "6C707041-05AC-0010-0008-000000000001"
                }
            ]
        });
        let port_b = serde_json::json!({
            "SPCameraDataType": [
                {
                    "_name": "LP-OCM-G160U2C-J",
                    "spcamera_model-id": "UVC Camera VendorID_3141 ProductID_25453",
                    "spcamera_unique-id": "0x11422200c45636d"
                },
                {
                    "_name": "FaceTime HD Camera",
                    "spcamera_model-id": "Apple Camera",
                    "spcamera_unique-id": "6C707041-05AC-0010-0008-000000000001"
                }
            ]
        });

        let devices_a = parse_macos_system_profiler_cameras(&port_a).unwrap();
        let devices_b = parse_macos_system_profiler_cameras(&port_b).unwrap();
        assert_eq!(devices_a[0].camera_id, "camera-native:uvc-0c45-636d");
        assert_eq!(devices_b[0].camera_id, "camera-native:uvc-0c45-636d");
        assert_eq!(
            devices_a[0].legacy_camera_ids,
            vec!["camera-native:0x1422200c45636d"]
        );
        assert_eq!(
            devices_b[0].legacy_camera_ids,
            vec!["camera-native:0x11422200c45636d"]
        );
        assert_eq!(
            devices_a[1].camera_id,
            "camera-native:6c707041-05ac-0010-0008-000000000001"
        );
        assert!(devices_a[1].legacy_camera_ids.is_empty());
        for device in devices_a.iter().chain(devices_b.iter()) {
            assert_valid_native_suffix(&device.camera_id);
        }

        // Even when spcamera_model-id is absent, trailing 8 hex chars of 0x... unique-id yield VID/PID.
        let unique_only = serde_json::json!({
            "SPCameraDataType": [{
                "_name": "USB Camera",
                "spcamera_unique-id": "0x1422200c45636d"
            }]
        });
        let parsed = parse_macos_system_profiler_cameras(&unique_only).unwrap();
        assert_eq!(parsed[0].camera_id, "camera-native:uvc-0c45-636d");
        assert_eq!(
            parsed[0].legacy_camera_ids,
            vec!["camera-native:0x1422200c45636d"]
        );
    }

    #[test]
    fn windows_symbolic_link_ids_omit_port_parent_prefix_and_keep_real_serials() {
        let port_a = build_windows_camera_devices(&[
            WindowsCameraDescriptor {
                human_name: "LP-OCM-G160U2C-J".to_string(),
                misc: r"\\?\usb#vid_0c45&pid_636d&mi_00#7&2b4a1c3d&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".to_string(),
                index_str: "0".to_string(),
            },
            WindowsCameraDescriptor {
                human_name: "Logitech Brio".to_string(),
                misc: r"\\?\usb#vid_046d&pid_085e&mi_00#A1B2C3D4#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".to_string(),
                index_str: "1".to_string(),
            },
            WindowsCameraDescriptor {
                human_name: "Placeholder Cam".to_string(),
                misc: r"\\?\usb#vid_1bcf&pid_28c4#SN0001#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".to_string(),
                index_str: "2".to_string(),
            },
            WindowsCameraDescriptor {
                human_name: "Integrated IR Camera".to_string(),
                misc: r"\\?\acpi#int3470#0#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".to_string(),
                index_str: "3".to_string(),
            },
        ]);
        let port_b = build_windows_camera_devices(&[WindowsCameraDescriptor {
            human_name: "LP-OCM-G160U2C-J".to_string(),
            misc: r"\\?\USB#VID_0C45&PID_636D&MI_00#8&99aabbcc&1&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".to_string(),
            index_str: "2".to_string(),
        }]);

        assert_eq!(port_a[0].camera_id, "camera-native:usb-0c45-636d-mi00");
        assert_eq!(port_b[0].camera_id, "camera-native:usb-0c45-636d-mi00");
        assert_eq!(port_a[0].legacy_camera_ids, vec!["camera-native:0"]);
        assert_eq!(port_b[0].legacy_camera_ids, vec!["camera-native:2"]);

        assert_eq!(
            port_a[1].camera_id,
            "camera-native:usb-046d-085e-mi00-a1b2c3d4"
        );
        assert_eq!(port_a[2].camera_id, "camera-native:usb-1bcf-28c4");
        assert_eq!(
            port_a[3].camera_id,
            "camera-native:win-acpi-int3470-integrated-ir-camera"
        );

        // Long serials are capped <= 64 chars with deterministic hash suffix.
        let long_serial = build_windows_camera_devices(&[WindowsCameraDescriptor {
            human_name: "Long Serial Cam".to_string(),
            misc: format!(
                r"\\?\usb#vid_0c45&pid_636d&mi_00#{}#{{guid}}\global",
                "serialsegment9876543210".repeat(4)
            ),
            index_str: "0".to_string(),
        }]);
        assert_valid_native_suffix(&long_serial[0].camera_id);

        for device in port_a.iter().chain(port_b.iter()) {
            assert_valid_native_suffix(&device.camera_id);
        }
    }

    #[test]
    fn linux_sysfs_traversal_and_id_derivation_survive_video_index_reordering() {
        let root = std::env::temp_dir().join(format!("beambench-linux-sysfs-{}", Uuid::new_v4()));
        let usb_device = root.join("devices/pci0/usb1/1-2");
        let usb_iface = usb_device.join("1-2:1.0");
        let video2 = root.join("video4linux/video2");
        fs::create_dir_all(&usb_iface).unwrap();
        fs::create_dir_all(&video2).unwrap();
        fs::write(usb_device.join("idVendor"), "0c45\n").unwrap();
        fs::write(usb_device.join("idProduct"), "636d\n").unwrap();
        fs::write(usb_device.join("serial"), "00000000\n").unwrap();
        fs::write(usb_iface.join("bInterfaceNumber"), "00\n").unwrap();
        fs::write(usb_iface.join("modalias"), "usb:v0C45p636Dd0100\n").unwrap();
        fs::write(video2.join("index"), "0\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&usb_iface, video2.join("device")).unwrap();
        #[cfg(not(unix))]
        let _ = &usb_iface;

        #[cfg(unix)]
        {
            let sysfs = read_linux_v4l_sysfs_from(&root.join("video4linux"), 2);
            assert_eq!(sysfs.video_index, 2);
            assert_eq!(sysfs.node_index, Some(0));
            assert_eq!(sysfs.usb_vid, Some(0x0c45));
            assert_eq!(sysfs.usb_pid, Some(0x636d));
            assert_eq!(sysfs.usb_interface.as_deref(), Some("00"));
            assert_eq!(sysfs.usb_serial.as_deref(), Some("00000000"));
            assert_eq!(
                linux_camera_base_suffix(&sysfs, "LP-OCM-G160U2C-J: LP-OCM-G160U2"),
                "usb-0c45-636d-if00-v0"
            );
        }
        let _ = fs::remove_dir_all(&root);

        // Pure Linux builder tests: USB with real serial, placeholder serial, modalias fallback, name fallback.
        let devices = build_linux_camera_devices(&[
            (
                LinuxV4lSysfsInfo {
                    video_index: 4,
                    node_index: Some(0),
                    usb_vid: Some(0x046d),
                    usb_pid: Some(0x085e),
                    usb_interface: Some("00".to_string()),
                    usb_serial: Some("REALSN9988".to_string()),
                    modalias: None,
                },
                "Logitech Brio".to_string(),
            ),
            (
                LinuxV4lSysfsInfo {
                    video_index: 2,
                    node_index: Some(0),
                    usb_vid: Some(0x0c45),
                    usb_pid: Some(0x636d),
                    usb_interface: Some("00".to_string()),
                    usb_serial: Some("12345678".to_string()),
                    modalias: None,
                },
                "LP-OCM-G160U2C-J: LP-OCM-G160U2".to_string(),
            ),
            (
                LinuxV4lSysfsInfo {
                    video_index: 6,
                    node_index: Some(1),
                    modalias: Some("of:NcameraT<NULL>Covti,ov5647".to_string()),
                    ..Default::default()
                },
                "CSI Camera".to_string(),
            ),
            (
                LinuxV4lSysfsInfo {
                    video_index: 8,
                    node_index: Some(0),
                    ..Default::default()
                },
                "Virtual Cam: Virtual C".to_string(),
            ),
        ]);

        // Sorted by video_index ascending: 2, 4, 6, 8.
        assert_eq!(devices[0].camera_id, "camera-native:usb-0c45-636d-if00-v0");
        assert_eq!(devices[0].display_name, "LP-OCM-G160U2C-J");
        assert_eq!(devices[0].legacy_camera_ids, vec!["camera-native:2"]);

        assert_eq!(
            devices[1].camera_id,
            "camera-native:usb-046d-085e-if00-v0-realsn9988"
        );
        assert_eq!(devices[1].legacy_camera_ids, vec!["camera-native:4"]);

        assert_eq!(
            devices[2].camera_id,
            "camera-native:v4l-of-ncamerat-null-covti-ov5647-v1"
        );
        assert_eq!(devices[3].camera_id, "camera-native:v4l-virtual-cam-v0");
        for device in &devices {
            assert_valid_native_suffix(&device.camera_id);
        }
    }

    #[test]
    fn duplicate_identical_cameras_are_deduplicated_deterministically() {
        let macos = parse_macos_system_profiler_cameras(&serde_json::json!({
            "SPCameraDataType": [
                {
                    "_name": "USB Camera",
                    "spcamera_model-id": "UVC Camera VendorID_3141 ProductID_25453",
                    "spcamera_unique-id": "0x1422200c45636d"
                },
                {
                    "_name": "USB Camera",
                    "spcamera_model-id": "UVC Camera VendorID_3141 ProductID_25453",
                    "spcamera_unique-id": "0x11422200c45636d"
                },
                {
                    "_name": "USB Camera",
                    "spcamera_model-id": "UVC Camera VendorID_3141 ProductID_25453",
                    "spcamera_unique-id": "0x12422200c45636d"
                }
            ]
        }))
        .unwrap();
        assert_eq!(macos[0].camera_id, "camera-native:uvc-0c45-636d");
        assert_eq!(macos[1].camera_id, "camera-native:uvc-0c45-636d-2");
        assert_eq!(macos[2].camera_id, "camera-native:uvc-0c45-636d-3");

        let windows = build_windows_camera_devices(&[
            WindowsCameraDescriptor {
                human_name: "USB Camera".to_string(),
                misc: r"\\?\usb#vid_0c45&pid_636d&mi_00#7&1111&0&0000#{guid}\global".to_string(),
                index_str: "0".to_string(),
            },
            WindowsCameraDescriptor {
                human_name: "USB Camera".to_string(),
                misc: r"\\?\usb#vid_0c45&pid_636d&mi_00#7&2222&0&0000#{guid}\global".to_string(),
                index_str: "1".to_string(),
            },
        ]);
        assert_eq!(windows[0].camera_id, "camera-native:usb-0c45-636d-mi00");
        assert_eq!(windows[1].camera_id, "camera-native:usb-0c45-636d-mi00-2");

        // Linux sorts by video_index ascending before numbering -2, -3.
        let linux_a = build_linux_camera_devices(&[
            (
                LinuxV4lSysfsInfo {
                    video_index: 6,
                    node_index: Some(0),
                    usb_vid: Some(0x0c45),
                    usb_pid: Some(0x636d),
                    usb_interface: Some("00".to_string()),
                    ..Default::default()
                },
                "USB Camera".to_string(),
            ),
            (
                LinuxV4lSysfsInfo {
                    video_index: 2,
                    node_index: Some(0),
                    usb_vid: Some(0x0c45),
                    usb_pid: Some(0x636d),
                    usb_interface: Some("00".to_string()),
                    ..Default::default()
                },
                "USB Camera".to_string(),
            ),
        ]);
        assert_eq!(linux_a[0].camera_id, "camera-native:usb-0c45-636d-if00-v0");
        assert_eq!(linux_a[0].legacy_camera_ids, vec!["camera-native:2"]);
        assert_eq!(
            linux_a[1].camera_id,
            "camera-native:usb-0c45-636d-if00-v0-2"
        );
        assert_eq!(linux_a[1].legacy_camera_ids, vec!["camera-native:6"]);
    }

    #[test]
    fn extract_macos_legacy_uvc_vid_pid_and_match_camera_device_cover_all_fallbacks() {
        assert_eq!(
            extract_macos_legacy_uvc_vid_pid("camera-native:0x1422200c45636d"),
            Some((0x0c45, 0x636d))
        );
        assert_eq!(
            extract_macos_legacy_uvc_vid_pid("camera-native:0x11422200c45636d-2"),
            Some((0x0c45, 0x636d))
        );
        assert_eq!(
            extract_macos_legacy_uvc_vid_pid("camera-native:6c707041-05ac-0010-0008-000000000001"),
            None
        );

        let devices = vec![
            CameraDeviceInfo {
                camera_id: "camera-native:uvc-0c45-636d".to_string(),
                display_name: "LP-OCM-G160U2C-J".to_string(),
                backend_kind: CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids: vec!["camera-native:0x9999990c45636d".to_string()],
            },
            CameraDeviceInfo {
                camera_id: "camera-native:usb-046d-085e-mi00".to_string(),
                display_name: "Logitech Brio".to_string(),
                backend_kind: CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids: vec!["camera-native:0".to_string()],
            },
            CameraDeviceInfo {
                camera_id: "camera-native:usb-0c45-636d-mi00".to_string(),
                display_name: "LP-OCM-G160U2C-J".to_string(),
                backend_kind: CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids: vec!["camera-native:1".to_string()],
            },
        ];

        // macOS port moved: old 0x1422200c45636d matches canonical uvc-0c45-636d.
        let matched =
            match_camera_device("camera-native:0x1422200c45636d", None, false, &devices).unwrap();
        assert_eq!(matched.camera_id, "camera-native:uvc-0c45-636d");

        // Windows/Linux index shifted: saved camera-native:0 with name LP-OCM-G160U2C-J
        // must NOT bind to Logitech Brio at index 0; it matches when unique.
        let win_devices = &devices[1..];
        let shifted_by_name = match_camera_device(
            "camera-native:0",
            Some("LP-OCM-G160U2C-J"),
            false,
            win_devices,
        )
        .unwrap();
        assert_eq!(
            shifted_by_name.camera_id,
            "camera-native:usb-0c45-636d-mi00"
        );

        // BSL profile upgrading from legacy numeric index without saved name still finds BSL camera.
        let shifted_bsl = match_camera_device("camera-native:0", None, true, win_devices).unwrap();
        assert_eq!(shifted_bsl.camera_id, "camera-native:usb-0c45-636d-mi00");

        // The reused index cannot distinguish two physical cameras of the
        // same model. A stable ID still selects the requested device.
        let first = shifted_bsl.clone();
        let mut second = first.clone();
        second.camera_id.push_str("-2");
        second.legacy_camera_ids = vec!["camera-native:2".to_owned()];
        let pair = [first, second];
        for name in [None, Some(BSL_FOCUS_CAMERA)] {
            assert!(match_camera_device("camera-native:1", name, true, &pair).is_none());
        }
        assert_eq!(
            match_camera_device(&pair[1].camera_id, None, true, &pair),
            Some(&pair[1])
        );

        // When the BSL factory camera is disconnected and a Logitech webcam occupies index 0,
        // the webcam must NOT inherit the saved legacy numeric camera ID.
        let only_webcam = &devices[1..2];
        assert!(match_camera_device("camera-native:0", None, true, only_webcam).is_none());

        // Non-BSL profile with only a bare numeric index and no saved display name also requires
        // reliable identity rather than blindly binding to whatever webcam is at index 0.
        assert!(match_camera_device("camera-native:0", None, false, win_devices).is_none());
    }

    #[test]
    fn native_capture_resolution_plan_prefers_saved_resolution_then_falls_back_to_highest() {
        assert_eq!(
            native_capture_resolution_plan(Some((1920, 1080))),
            vec![Some((1920, 1080)), None]
        );
        assert_eq!(native_capture_resolution_plan(None), vec![None]);
        assert_eq!(native_capture_resolution_plan(Some((0, 1080))), vec![None]);
        assert_eq!(native_capture_resolution_plan(Some((1920, 0))), vec![None]);
    }

    #[test]
    fn capture_frame_writes_png() {
        let handle = capture_frame_for_device(&default_devices()[0]).unwrap();
        assert!(handle.file_path.ends_with(".png"));
        assert!(std::path::Path::new(&handle.file_path).exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_capture_on_macos_rejects_unknown_camera_before_opening() {
        assert!(
            macos::unique_id(
                &serde_json::json!({}),
                &CameraDeviceInfo {
                    camera_id: "unknown".into(),
                    display_name: "Unknown".into(),
                    backend_kind: CameraBackendKind::Native,
                    available: true,
                    width_px: 0,
                    height_px: 0,
                    status_text: String::new(),
                    legacy_camera_ids: vec![]
                }
            )
            .is_none()
        );
    }

    #[test]
    fn solve_calibration_returns_quality() {
        let result = solve_calibration(&CalibrationPointSet {
            image_width_px: 1000,
            image_height_px: 1000,
            points: vec![
                CalibrationPoint {
                    image_x: 0.0,
                    image_y: 0.0,
                    reference_x: 10.0,
                    reference_y: 20.0,
                },
                CalibrationPoint {
                    image_x: 100.0,
                    image_y: 0.0,
                    reference_x: 20.0,
                    reference_y: 20.0,
                },
                CalibrationPoint {
                    image_x: 0.0,
                    image_y: 100.0,
                    reference_x: 10.0,
                    reference_y: 30.0,
                },
            ],
        })
        .unwrap();
        assert_eq!(result.point_count, 3);
        assert!(result.calibration.quality_score > 0.0);
    }

    #[test]
    fn solve_alignment_returns_transform() {
        let alignment = solve_alignment(&AlignmentPointSet {
            points: vec![
                AlignmentPoint {
                    camera_x: 0.0,
                    camera_y: 0.0,
                    workspace_x_mm: 5.0,
                    workspace_y_mm: 8.0,
                },
                AlignmentPoint {
                    camera_x: 10.0,
                    camera_y: 0.0,
                    workspace_x_mm: 15.0,
                    workspace_y_mm: 8.0,
                },
                AlignmentPoint {
                    camera_x: 0.0,
                    camera_y: 10.0,
                    workspace_x_mm: 5.0,
                    workspace_y_mm: 18.0,
                },
            ],
        })
        .unwrap();
        assert!((alignment.transform.translation_x - 5.0).abs() < 0.001);
        assert!((alignment.transform.translation_y - 8.0).abs() < 0.001);
        assert!(alignment.image_warp.is_none());
    }

    #[test]
    fn warped_alignment_corrects_perspective_from_four_points() {
        let alignment = solve_warped_alignment(
            &AlignmentPointSet {
                points: vec![
                    AlignmentPoint {
                        camera_x: 140.0,
                        camera_y: 90.0,
                        workspace_x_mm: 0.0,
                        workspace_y_mm: 0.0,
                    },
                    AlignmentPoint {
                        camera_x: 900.0,
                        camera_y: 130.0,
                        workspace_x_mm: 200.0,
                        workspace_y_mm: 0.0,
                    },
                    AlignmentPoint {
                        camera_x: 820.0,
                        camera_y: 700.0,
                        workspace_x_mm: 200.0,
                        workspace_y_mm: 100.0,
                    },
                    AlignmentPoint {
                        camera_x: 210.0,
                        camera_y: 660.0,
                        workspace_x_mm: 0.0,
                        workspace_y_mm: 100.0,
                    },
                ],
            },
            1000,
            800,
            200.0,
            100.0,
        )
        .unwrap();

        let warp = alignment.image_warp.as_ref().unwrap();
        assert_eq!(warp.radial_coefficient, 0.0);
        assert!(alignment.rmse_mm < 1e-6);
        assert_eq!(warp.output_width_px, 1000);
        assert_eq!(warp.output_height_px, 500);
    }

    #[test]
    fn warped_alignment_estimates_wide_angle_radial_correction() {
        let expected_coefficient = 0.28;
        let mut points = Vec::new();
        for y in [-0.82, 0.0, 0.82] {
            for x in [-0.82, 0.0, 0.82] {
                let corrected = correct_radial((x, y), expected_coefficient).unwrap();
                points.push(AlignmentPoint {
                    camera_x: (x + 1.0) * 500.0,
                    camera_y: (y + 1.0) * 500.0,
                    workspace_x_mm: (corrected.0 + 1.0) * 100.0,
                    workspace_y_mm: (corrected.1 + 1.0) * 100.0,
                });
            }
        }

        let alignment =
            solve_warped_alignment(&AlignmentPointSet { points }, 1000, 1000, 200.0, 200.0)
                .unwrap();
        let warp = alignment.image_warp.as_ref().unwrap();

        assert!((warp.radial_coefficient - expected_coefficient).abs() < 0.01);
        assert!(alignment.rmse_mm < 0.01);
    }

    #[test]
    fn solve_alignment_rejects_two_or_degenerate_point_sets() {
        let two_points = solve_alignment(&AlignmentPointSet {
            points: vec![
                AlignmentPoint {
                    camera_x: 0.0,
                    camera_y: 0.0,
                    workspace_x_mm: 0.0,
                    workspace_y_mm: 0.0,
                },
                AlignmentPoint {
                    camera_x: 10.0,
                    camera_y: 0.0,
                    workspace_x_mm: 10.0,
                    workspace_y_mm: 0.0,
                },
            ],
        })
        .unwrap_err();
        assert_eq!(two_points, "At least three point pairs are required");

        let degenerate = solve_alignment(&AlignmentPointSet {
            points: vec![
                AlignmentPoint {
                    camera_x: 0.0,
                    camera_y: 0.0,
                    workspace_x_mm: 5.0,
                    workspace_y_mm: 5.0,
                },
                AlignmentPoint {
                    camera_x: 10.0,
                    camera_y: 0.0,
                    workspace_x_mm: 5.0,
                    workspace_y_mm: 5.0,
                },
                AlignmentPoint {
                    camera_x: 0.0,
                    camera_y: 10.0,
                    workspace_x_mm: 5.0,
                    workspace_y_mm: 5.0,
                },
            ],
        })
        .unwrap_err();
        assert_eq!(degenerate, "Destination points must span a non-zero area");
    }

    #[test]
    fn existing_bsl_alignment_solves_the_same_as_before() {
        use beambench_common::camera::{CameraPose, PinholeLens, project_bed_point};
        // Results recorded from the solver before it took a `LensModel`.
        let lens = PinholeLens {
            focal_px: [1700.0, 1620.0],
            center_px: [1684.0, 1222.0],
            distortion: [-0.12, 0.04, 0.0008, -0.0005, -0.005],
        };
        let tilt = 12.0_f64.to_radians();
        let mut pose = CameraPose {
            rotation: [std::f64::consts::PI + tilt, 0.0, 0.0],
            translation_mm: [0.0; 3],
        };
        let r = pose.rotation_matrix();
        let c = [150.0, 100.0, 420.0];
        for row in 0..3 {
            pose.translation_mm[row] = -(r[row][0] * c[0] + r[row][1] * c[1] + r[row][2] * c[2]);
        }
        let mut points = Vec::new();
        for i in 0..5 {
            for j in 0..5 {
                let bed = (20.0 + 65.0 * i as f64, 15.0 + 42.0 * j as f64);
                let px = project_bed_point(&LensModel::Pinhole(lens), &pose, bed).unwrap();
                points.push(AlignmentPoint {
                    camera_x: px.0,
                    camera_y: px.1,
                    workspace_x_mm: bed.0,
                    workspace_y_mm: bed.1,
                });
            }
        }
        let set = AlignmentPointSet { points };
        let bits = |a: &CameraAlignment| {
            let w = a.image_warp.as_ref().unwrap();
            (
                [
                    a.transform.scale.to_bits(),
                    a.transform.rotation_deg.to_bits(),
                    a.transform.translation_x.to_bits(),
                    a.transform.translation_y.to_bits(),
                ],
                w.homography.map(f64::to_bits),
                w.radial_coefficient.to_bits(),
                (w.output_width_px, w.output_height_px),
                a.rmse_mm.to_bits(),
                a.quality_score.to_bits(),
            )
        };

        let none = solve_warped_alignment_with_lens(&set, 3264, 2448, 300.0, 200.0, None).unwrap();
        assert_eq!(
            bits(&none),
            (
                [4591287361291650952, 0, 0, 0],
                [
                    4613392948350642509,
                    4571492991471276483,
                    13814360476527534782,
                    13795031123693144368,
                    13837693097487678428,
                    13829635191266203207,
                    4573472058151865046,
                    13818953689384203390,
                    4607182418800017408
                ],
                13814737966461610121,
                (3264, 2176),
                4594312458897408131,
                4606057003639378257,
            )
        );
        assert!(none.image_warp.as_ref().unwrap().pinhole_lens.is_none());

        let pinhole = solve_warped_alignment_with_lens(
            &set,
            3264,
            2448,
            300.0,
            200.0,
            Some(LensModel::Pinhole(lens)),
        )
        .unwrap();
        assert_eq!(
            bits(&pinhole),
            (
                [4591287361291650952, 0, 0, 0],
                [
                    4613372105003363572,
                    13676605433249005568,
                    13814347510127576320,
                    13701089417415032832,
                    13837702042741292131,
                    13829637148381894089,
                    4473384365279674368,
                    13818327739342879753,
                    4607182418800017408
                ],
                0,
                (3264, 2176),
                4513359774180905691,
                4607182413786986156,
            )
        );
        let warp = pinhole.image_warp.as_ref().unwrap();
        assert_eq!(warp.pinhole_lens, Some(lens));
        assert!(warp.fisheye_lens.is_none());
    }
}
