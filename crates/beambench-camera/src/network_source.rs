// Adapted from PiLight `src-tauri/src/net_camera.rs` (commit `1aed62f`).
// Copyright (c) 2026 PiLight Developers
// Licensed under the MIT License.

use std::fs;
use std::io::Read;
use std::time::{Duration, Instant};

use beambench_common::{CameraBackendKind, CameraDeviceInfo, CameraFrameHandle};
use chrono::Utc;
use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::redirect::Policy;
use uuid::Uuid;

use crate::{MAX_CAMERA_SUFFIX_LEN, cap_camera_suffix, frame_dir};

pub const NETWORK_CAMERA_PREFIX: &str = "camera-net:";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const READ_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_STREAM_DURATION: Duration = Duration::from_secs(40);
const MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 40_000_000;
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
const READ_CHUNK_BYTES: usize = 8 * 1024;

const JPEG_MAGIC: &[u8] = &[0xff, 0xd8, 0xff];
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone)]
pub struct NetworkFrameBytes {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
    pub extension: &'static str,
    pub width_px: u32,
    pub height_px: u32,
}

#[derive(Debug, Clone, Copy)]
struct FetchLimits {
    connect_timeout: Duration,
    read_timeout: Duration,
    max_stream_duration: Duration,
    max_image_bytes: usize,
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            connect_timeout: CONNECT_TIMEOUT,
            read_timeout: READ_TIMEOUT,
            max_stream_duration: MAX_STREAM_DURATION,
            max_image_bytes: MAX_IMAGE_BYTES,
        }
    }
}

/// Redacts credentials (`user:pass@`), query strings, and fragments from a URL
/// so logs, diagnostics, and user-facing errors never leak secrets.
pub fn redact_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(mut parsed) = Url::parse(trimmed) {
        let has_creds = !parsed.username().is_empty() || parsed.password().is_some();
        let has_query = parsed.query().is_some();
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        let mut safe = parsed.to_string();
        if has_creds && let Some(scheme_end) = safe.find("://") {
            let insert_at = scheme_end + 3;
            safe.insert_str(insert_at, "***@");
        }
        if has_query {
            safe.push_str("?<redacted>");
        }
        return safe;
    }

    if let Some((scheme, _)) = trimmed.split_once("://")
        && !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return format!("{scheme}://<redacted>");
    }

    "<invalid URL>".to_string()
}

/// Validates that `raw` is a well-formed `http://` or `https://` URL with a host.
pub fn validate_network_camera_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Network camera URL cannot be empty".to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        format!(
            "Invalid network camera URL '{}': expected http:// or https://",
            redact_url(trimmed)
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "Unsupported network camera URL scheme '{}': only http:// and https:// are allowed",
            parsed.scheme()
        ));
    }
    if !parsed.has_host() {
        return Err(format!(
            "Network camera URL '{}' must include a host",
            redact_url(trimmed)
        ));
    }
    Ok(trimmed.to_string())
}

const NETWORK_ID_HASH_HEX_LEN: usize = 12;

/// Compact pure-Rust FIPS 180-4 SHA-256 implementation so network camera IDs
/// get collision-resistant, secret-safe deterministic suffixes without extra crates.
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9 + 63) & !63);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn canonical_redacted_identity(parsed: &Url) -> String {
    let scheme = parsed.scheme();
    let host = parsed.host_str().unwrap_or("network").to_ascii_lowercase();
    let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = parsed.path().trim_end_matches('/');
    format!("{scheme}://{host}{port_part}{path}")
}

fn canonical_hash_input(parsed: &Url) -> String {
    let mut base = canonical_redacted_identity(parsed);
    let mut non_secret_params: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| !beambench_common::capture_redact::is_sensitive_key(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    non_secret_params.sort();
    if !non_secret_params.is_empty() {
        base.push('?');
        for (idx, (k, v)) in non_secret_params.iter().enumerate() {
            if idx > 0 {
                base.push('&');
            }
            base.push_str(k);
            base.push('=');
            base.push_str(v);
        }
    }
    base
}

/// Derives a stable, secret-free `camera-net:<suffix>` device ID from a network camera URL.
///
/// Always includes a deterministic 12-hex-char SHA-256 suffix computed over the full
/// canonical URL (scheme, host, port, exact path, and non-sensitive query parameters,
/// excluding `user:pass@` credentials and secret query keys like `token`/`password`/`key`/`auth`)
/// so distinct cameras on the same host (long paths or `?cam=1` vs `?cam=2`) never collide
/// and share alignment, while rotating auth credentials preserves the camera ID.
pub fn network_camera_id(url: &str) -> Result<String, String> {
    let validated = validate_network_camera_url(url)?;
    let parsed = Url::parse(&validated).map_err(|_| "Invalid network camera URL".to_string())?;
    let readable_identity = canonical_redacted_identity(&parsed);
    let hash_input = canonical_hash_input(&parsed);
    let digest = sha256_bytes(hash_input.as_bytes());
    let mut hash_hex = String::with_capacity(NETWORK_ID_HASH_HEX_LEN);
    for &b in &digest[..(NETWORK_ID_HASH_HEX_LEN / 2)] {
        use std::fmt::Write;
        let _ = write!(&mut hash_hex, "{b:02x}");
    }
    let prefix_limit = MAX_CAMERA_SUFFIX_LEN.saturating_sub(NETWORK_ID_HASH_HEX_LEN + 1);
    let prefix = cap_camera_suffix(&readable_identity, prefix_limit);
    Ok(format!("{NETWORK_CAMERA_PREFIX}{prefix}-{hash_hex}"))
}

/// Builds a [`CameraDeviceInfo`] entry for a configured network camera URL.
/// Never includes URL credentials or query parameters in the device ID or display name.
pub fn network_camera_device_info(url: &str) -> Result<CameraDeviceInfo, String> {
    let validated = validate_network_camera_url(url)?;
    let parsed = Url::parse(&validated).map_err(|_| "Invalid network camera URL".to_string())?;
    let camera_id = network_camera_id(&validated)?;
    let host = parsed.host_str().unwrap_or("camera");
    let host_label = match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    Ok(CameraDeviceInfo {
        camera_id,
        display_name: format!("Network Camera ({host_label})"),
        backend_kind: CameraBackendKind::NetworkHttp,
        available: true,
        width_px: 0,
        height_px: 0,
        status_text: "Ready".to_string(),
        legacy_camera_ids: Vec::new(),
    })
}

fn detect_image_format(bytes: &[u8]) -> Option<(&'static str, &'static str, image::ImageFormat)> {
    if bytes.starts_with(JPEG_MAGIC) {
        Some(("image/jpeg", "jpg", image::ImageFormat::Jpeg))
    } else if bytes.starts_with(PNG_MAGIC) {
        Some(("image/png", "png", image::ImageFormat::Png))
    } else {
        None
    }
}

fn parse_multipart_boundary(content_type: &str) -> Option<String> {
    let mut parts = content_type.split(';');
    let media_type = parts.next()?.trim().to_ascii_lowercase();
    if !media_type.starts_with("multipart/") {
        return None;
    }
    for param in parts {
        let Some((name, value)) = param.split_once('=') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("boundary") {
            continue;
        }
        let mut boundary = value.trim();
        if boundary.len() >= 2 && boundary.starts_with('"') && boundary.ends_with('"') {
            boundary = &boundary[1..boundary.len() - 1];
        }
        let boundary = boundary.trim().trim_start_matches("--");
        if !boundary.is_empty() {
            return Some(boundary.to_string());
        }
    }
    None
}

fn is_multipart_content_type(content_type: &str) -> bool {
    content_type
        .split(';')
        .next()
        .is_some_and(|media| media.trim().to_ascii_lowercase().starts_with("multipart/"))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn find_header_end(slice: &[u8]) -> Option<(usize, usize)> {
    let crlf = find_subslice(slice, b"\r\n\r\n").map(|pos| (pos, 4));
    let lf = find_subslice(slice, b"\n\n").map(|pos| (pos, 2));
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn strip_part_trailing_framing(slice: &[u8]) -> &[u8] {
    let mut end = slice.len();
    while end > 0 && matches!(slice[end - 1], b'\r' | b'\n' | b'-') {
        end -= 1;
    }
    &slice[..end]
}

fn extract_multipart_part(
    buf: &[u8],
    marker: &[u8],
    eof: bool,
) -> Result<Option<(Vec<u8>, usize)>, String> {
    let Some(first_boundary) = find_subslice(buf, marker) else {
        if eof {
            return Err("Multipart camera stream ended without a boundary marker".to_string());
        }
        return Ok(None);
    };

    let after_first = first_boundary + marker.len();
    let Some((header_rel, sep_len)) = find_header_end(&buf[after_first..]) else {
        if eof {
            return Err("Multipart camera stream ended before frame headers completed".to_string());
        }
        return Ok(None);
    };

    let payload_start = after_first + header_rel + sep_len;
    if let Some(next_boundary_rel) = find_subslice(&buf[payload_start..], marker) {
        let part =
            strip_part_trailing_framing(&buf[payload_start..payload_start + next_boundary_rel]);
        if part.is_empty() {
            return Err("Multipart camera stream contained an empty frame".to_string());
        }
        return Ok(Some((part.to_vec(), payload_start + next_boundary_rel)));
    }

    if eof {
        let part = strip_part_trailing_framing(&buf[payload_start..]);
        if part.is_empty() {
            return Err("Multipart camera stream ended without a complete frame".to_string());
        }
        return Ok(Some((part.to_vec(), buf.len())));
    }

    Ok(None)
}

fn same_origin_redirect_policy() -> Policy {
    Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("Too many redirects from network camera");
        }
        let target = attempt.url();
        if !matches!(target.scheme(), "http" | "https") {
            return attempt.error("Redirect to unsupported URL scheme is not allowed");
        }
        if let Some(origin) = attempt.previous().first() {
            let same_host = origin
                .host_str()
                .zip(target.host_str())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
            let same_port = origin.port_or_known_default() == target.port_or_known_default();
            let downgraded = origin.scheme() == "https" && target.scheme() != "https";
            if !same_host || !same_port || downgraded {
                return attempt.error("Cross-host redirect is not allowed for network cameras");
            }
        }
        attempt.follow()
    })
}

fn validate_and_measure_image(
    bytes: Vec<u8>,
    redacted_url: &str,
) -> Result<(NetworkFrameBytes, image::DynamicImage), String> {
    let Some((media_type, extension, format)) = detect_image_format(&bytes) else {
        return Err(format!(
            "Network camera at '{redacted_url}' did not return a valid JPEG or PNG image"
        ));
    };

    let (width_px, height_px) =
        image::ImageReader::with_format(std::io::Cursor::new(&bytes), format)
            .into_dimensions()
            .map_err(|_| {
                format!("Network camera at '{redacted_url}' returned a corrupted image")
            })?;
    let pixel_count = u64::from(width_px) * u64::from(height_px);
    if width_px == 0
        || height_px == 0
        || width_px > MAX_IMAGE_DIMENSION
        || height_px > MAX_IMAGE_DIMENSION
        || pixel_count > MAX_IMAGE_PIXELS
    {
        return Err(format!(
            "Network camera frame dimensions ({width_px}x{height_px}) exceed supported limits"
        ));
    }

    let mut decoder = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    decoder.limits(limits);
    let decoded = decoder
        .decode()
        .map_err(|_| format!("Network camera at '{redacted_url}' returned an undecodable image"))?;

    Ok((
        NetworkFrameBytes {
            bytes,
            media_type,
            extension,
            width_px,
            height_px,
        },
        decoded,
    ))
}

fn fetch_network_frame_with_limits(
    raw_url: &str,
    limits: FetchLimits,
) -> Result<NetworkFrameBytes, String> {
    let mut result = None;
    visit_frames(raw_url, limits, |frame, _, _| {
        result = Some(frame);
        Ok(false)
    })?;
    result.ok_or_else(|| "Network camera returned no frame".to_owned())
}

/// Keep one connection for multipart sources and reuse the same client
/// for still-image URLs. Limits apply to each frame, not the whole feed.
pub(super) fn stream(
    url: &str,
    mut consume: impl FnMut(image::RgbImage, bool) -> Result<bool, String>,
) -> Result<(), String> {
    visit_frames(url, FetchLimits::default(), |_, image, multipart| {
        consume(image.into_rgb8(), multipart)
    })
}

fn visit_frames(
    raw_url: &str,
    limits: FetchLimits,
    mut consume: impl FnMut(NetworkFrameBytes, image::DynamicImage, bool) -> Result<bool, String>,
) -> Result<(), String> {
    let validated = validate_network_camera_url(raw_url)?;
    let safe_url = redact_url(&validated);

    let client = Client::builder()
        .connect_timeout(limits.connect_timeout)
        // reqwest::blocking::Response applies this to each Read call.
        // The fresh-frame deadline below also bounds trickle responses.
        .timeout(limits.read_timeout)
        .no_proxy()
        .redirect(same_origin_redirect_policy())
        .user_agent("BeamBench")
        .build()
        .map_err(|err| format!("Failed to initialize HTTP client: {}", err.without_url()))?;

    loop {
        let mut started = Instant::now();
        let mut response = client.get(&validated).send().map_err(|err| {
            format!(
                "Failed to connect to network camera '{safe_url}': {}",
                err.without_url()
            )
        })?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!(
                "Network camera '{safe_url}' returned HTTP {status}"
            ));
        }

        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();

        if is_multipart_content_type(&content_type) {
            let boundary = parse_multipart_boundary(&content_type).ok_or_else(|| {
            format!(
                "Network camera '{safe_url}' sent a multipart stream without a boundary parameter"
            )
        })?;
            let marker = format!("--{boundary}").into_bytes();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; READ_CHUNK_BYTES];
            loop {
                if started.elapsed() > limits.max_stream_duration {
                    return Err(format!(
                        "Timed out waiting for a frame from network camera '{safe_url}'"
                    ));
                }
                let read_len = response.read(&mut chunk).map_err(|err| {
                    format!("Failed reading network camera stream '{safe_url}': {err}")
                })?;
                if buffer.len().saturating_add(read_len) > limits.max_image_bytes {
                    return Err(format!(
                        "Network camera frame from '{safe_url}' exceeds the {} MiB size limit",
                        (limits.max_image_bytes / (1024 * 1024)).max(1)
                    ));
                }
                buffer.extend_from_slice(&chunk[..read_len]);
                while let Some((part, used)) =
                    extract_multipart_part(&buffer, &marker, read_len == 0)?
                {
                    let (frame, image) = validate_and_measure_image(part, &safe_url)?;
                    if !consume(frame, image, true)? {
                        return Ok(());
                    }
                    buffer.drain(..used);
                    started = Instant::now();
                    if read_len == 0
                        || buffer
                            .strip_prefix(marker.as_slice())
                            .is_some_and(|b| b.starts_with(b"--"))
                    {
                        break;
                    }
                }
                if read_len == 0
                    || buffer
                        .strip_prefix(marker.as_slice())
                        .is_some_and(|b| b.starts_with(b"--"))
                {
                    break;
                }
            }
        } else {
            if let Some(content_length) = response
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok())
                && content_length > limits.max_image_bytes as u64
            {
                return Err(format!(
                    "Network camera response from '{safe_url}' exceeds the maximum allowed size"
                ));
            }

            let mut buffer = Vec::new();
            let mut chunk = [0u8; READ_CHUNK_BYTES];
            loop {
                if started.elapsed() > limits.max_stream_duration {
                    return Err(format!(
                        "Timed out reading image from network camera '{safe_url}'"
                    ));
                }
                let read_len = response.read(&mut chunk).map_err(|err| {
                    format!("Failed reading network camera response '{safe_url}': {err}")
                })?;
                if read_len == 0 {
                    break;
                }
                if buffer.len().saturating_add(read_len) > limits.max_image_bytes {
                    return Err(format!(
                        "Network camera response from '{safe_url}' exceeds the maximum allowed size"
                    ));
                }
                buffer.extend_from_slice(&chunk[..read_len]);
            }
            let (frame, image) = validate_and_measure_image(buffer, &safe_url)?;
            if !consume(frame, image, false)? {
                return Ok(());
            }
        }
    }
}

/// Fetches and validates a single JPEG or PNG frame from an HTTP/HTTPS snapshot
/// or `multipart/x-mixed-replace` MJPEG camera stream.
pub fn fetch_network_frame(url: &str) -> Result<NetworkFrameBytes, String> {
    fetch_network_frame_with_limits(url, FetchLimits::default())
}

/// Captures a single frame from a network camera URL and stores it in Beam Bench's
/// camera frame directory for use by preview, calibration, alignment, and overlay pipelines.
pub fn capture_network_frame(url: &str) -> Result<CameraFrameHandle, String> {
    let frame = fetch_network_frame(url)?;
    let dir = frame_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create frame directory: {e}"))?;
    let handle_id = Uuid::new_v4().to_string();
    let file_path = dir.join(format!("{handle_id}.{}", frame.extension));
    fs::write(&file_path, &frame.bytes).map_err(|e| format!("Failed to save camera frame: {e}"))?;

    Ok(CameraFrameHandle {
        handle_id,
        file_path: file_path.to_string_lossy().to_string(),
        width_px: frame.width_px,
        height_px: frame.height_px,
        media_type: frame.media_type.to_string(),
        captured_at: Utc::now().to_rfc3339(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    fn sample_image_bytes(format: ImageFormat) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 24, Rgb([40, 120, 200])));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, format).unwrap();
        cursor.into_inner()
    }

    fn spawn_one_shot_server<F>(handler: F) -> (String, thread::JoinHandle<()>)
    where
        F: FnOnce(std::net::TcpStream) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut req_buf = [0u8; 2048];
                        let _ = stream.read(&mut req_buf);
                        handler(stream);
                        break;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            break;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    #[test]
    fn plain_jpeg_capture_succeeds() {
        let jpeg = sample_image_bytes(ImageFormat::Jpeg);
        let expected = jpeg.clone();
        let (base_url, handle) = spawn_one_shot_server(move |mut stream| {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                jpeg.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&jpeg);
        });

        let frame = fetch_network_frame(&format!("{base_url}/snapshot.jpg")).unwrap();
        assert_eq!(frame.media_type, "image/jpeg");
        assert_eq!(frame.extension, "jpg");
        assert_eq!((frame.width_px, frame.height_px), (32, 24));
        assert_eq!(frame.bytes, expected);
        handle.join().unwrap();
    }

    #[test]
    fn plain_png_capture_succeeds() {
        let png = sample_image_bytes(ImageFormat::Png);
        let expected = png.clone();
        let (base_url, handle) = spawn_one_shot_server(move |mut stream| {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&png);
        });

        let frame = fetch_network_frame(&format!("{base_url}/snapshot.png")).unwrap();
        assert_eq!(frame.media_type, "image/png");
        assert_eq!(frame.extension, "png");
        assert_eq!((frame.width_px, frame.height_px), (32, 24));
        assert_eq!(frame.bytes, expected);
        handle.join().unwrap();
    }

    #[test]
    fn blocking_camera_timeout_is_per_read_not_total_lifetime() {
        let (base_url, handle) = spawn_one_shot_server(|mut socket| {
            let jpeg = sample_image_bytes(ImageFormat::Jpeg);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\n\r\n--frame\r\n").unwrap();
            for _ in 0..7 {
                thread::sleep(Duration::from_millis(250));
                socket
                    .write_all(b"Content-Type: image/jpeg\r\n\r\n")
                    .unwrap();
                socket.write_all(&jpeg).unwrap();
                socket.write_all(b"\r\n--frame\r\n").unwrap();
                socket.flush().unwrap();
            }
        });
        let limits = FetchLimits {
            read_timeout: Duration::from_millis(1200),
            ..Default::default()
        };
        let mut count = 0;
        visit_frames(&base_url, limits, |_, _, multipart| {
            assert!(multipart);
            count += 1;
            Ok(count < 7)
        })
        .unwrap();
        handle.join().unwrap();
        assert_eq!(count, 7);
    }

    #[test]
    fn live_mjpeg_keeps_one_connection_for_consecutive_frames() {
        let (base_url, handle) = spawn_one_shot_server(|mut socket| {
            let jpeg = sample_image_bytes(ImageFormat::Jpeg);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\n\r\n").unwrap();
            for _ in 0..3 {
                socket
                    .write_all(b"--frame\r\nContent-Type: image/jpeg\r\n\r\n")
                    .unwrap();
                socket.write_all(&jpeg).unwrap();
                socket.write_all(b"\r\n").unwrap();
            }
            socket.write_all(b"--frame--\r\n").unwrap();
        });
        let mut seen = 0;
        stream(&base_url, |frame, _| {
            assert!(frame.width() > 0);
            seen += 1;
            Ok(seen < 3)
        })
        .unwrap();
        handle.join().unwrap();
        assert_eq!(seen, 3);
    }

    #[test]
    fn multipart_mjpeg_boundaries_return_quickly_while_stream_stays_open() {
        for boundary_header in ["frame", "\"frame\"", "--frame"] {
            let jpeg = sample_image_bytes(ImageFormat::Jpeg);
            let expected = jpeg.clone();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let boundary_owned = boundary_header.to_string();

            let (base_url, handle) = spawn_one_shot_server(move |mut stream| {
                let resp_headers = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary={boundary_owned}\r\nCache-Control: no-cache\r\n\r\n"
                );
                let _ = stream.write_all(resp_headers.as_bytes());
                let _ = stream.write_all(b"--frame\r\nContent-Type: image/jpeg\r\n\r\n");
                let _ = stream.write_all(&jpeg);
                let _ = stream.write_all(b"\r\n--frame\r\n");
                let _ = stream.flush();
                // Keep the stream open like a live MJPEG camera until the test completes.
                let _ = release_rx.recv_timeout(Duration::from_secs(5));
            });

            let started = Instant::now();
            let frame = fetch_network_frame(&format!("{base_url}/stream")).unwrap();
            let elapsed = started.elapsed();

            let _ = release_tx.send(());
            handle.join().unwrap();

            assert!(
                elapsed < Duration::from_secs(2),
                "Expected immediate first-frame return for boundary={boundary_header}, took {elapsed:?}"
            );
            assert_eq!(frame.media_type, "image/jpeg");
            assert_eq!((frame.width_px, frame.height_px), (32, 24));
            assert_eq!(frame.bytes, expected);
        }
    }

    #[test]
    fn non_image_response_is_rejected() {
        let (base_url, handle) = spawn_one_shot_server(|mut stream| {
            let body = b"<html><body>Not a camera image</body></html>";
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        });

        let err = fetch_network_frame(&format!("{base_url}/index.html")).unwrap_err();
        assert!(err.contains("JPEG or PNG"), "unexpected error: {err}");
        handle.join().unwrap();
    }

    #[test]
    fn http_404_is_rejected_with_redacted_url() {
        let (base_url, handle) = spawn_one_shot_server(|mut stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found",
            );
        });

        let authed_url =
            base_url.replace("http://", "http://alice:topsecret@") + "/missing?api_key=superhidden";
        let err = fetch_network_frame(&authed_url).unwrap_err();
        assert!(err.contains("404"), "expected 404 in error: {err}");
        assert!(!err.contains("alice"), "username leaked: {err}");
        assert!(!err.contains("topsecret"), "password leaked: {err}");
        assert!(!err.contains("superhidden"), "query param leaked: {err}");
        handle.join().unwrap();
    }

    #[test]
    fn non_http_schemes_are_rejected() {
        for bad_url in [
            "file:///etc/passwd",
            "ftp://user:secret@192.168.1.50/img.jpg",
            "rtsp://192.168.1.50/live",
            "data:image/png;base64,AAAA",
            "",
            "   ",
        ] {
            let err = validate_network_camera_url(bad_url).unwrap_err();
            assert!(!err.contains("secret"), "secret leaked in error: {err}");
        }
    }

    #[test]
    fn oversized_payload_is_rejected() {
        // 1. Rejected upfront via Content-Length.
        let (base_url, handle) = spawn_one_shot_server(|mut stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: 999999\r\nConnection: close\r\n\r\n",
            );
        });
        let small_limits = FetchLimits {
            max_image_bytes: 1024,
            ..Default::default()
        };
        let err = fetch_network_frame_with_limits(&format!("{base_url}/huge.jpg"), small_limits)
            .unwrap_err();
        assert!(err.contains("exceeds"), "unexpected error: {err}");
        handle.join().unwrap();

        // 2. Rejected during chunked/unbounded streaming without Content-Length.
        let (base_url_stream, handle_stream) = spawn_one_shot_server(|mut stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nConnection: close\r\n\r\n",
            );
            let _ = stream.write_all(&[0xff, 0xd8, 0xff]);
            let _ = stream.write_all(&vec![0xaa; 4096]);
        });
        let err_stream =
            fetch_network_frame_with_limits(&format!("{base_url_stream}/stream.jpg"), small_limits)
                .unwrap_err();
        assert!(
            err_stream.contains("exceeds"),
            "unexpected error: {err_stream}"
        );
        handle_stream.join().unwrap();
    }

    #[test]
    fn credentials_and_query_params_are_redacted_everywhere() {
        let raw = "http://camuser:my_secret_pw@192.168.1.50:8080/mjpg/video.mjpg?token=tok123&fmt=jpg#frag";
        let redacted = redact_url(raw);
        assert_eq!(
            redacted,
            "http://***@192.168.1.50:8080/mjpg/video.mjpg?<redacted>"
        );
        assert!(!redacted.contains("camuser"));
        assert!(!redacted.contains("my_secret_pw"));
        assert!(!redacted.contains("tok123"));

        let info = network_camera_device_info(raw).unwrap();
        assert_eq!(info.backend_kind, CameraBackendKind::NetworkHttp);
        assert_eq!(info.display_name, "Network Camera (192.168.1.50:8080)");
        assert!(info.camera_id.starts_with(NETWORK_CAMERA_PREFIX));
        assert!(!info.camera_id.contains("camuser"));
        assert!(!info.camera_id.contains("my_secret_pw"));
        assert!(!info.camera_id.contains("tok123"));

        // Changing only credentials or auth tokens keeps the same canonical camera ID.
        let same_cam_new_token =
            "http://otheruser:otherpw@192.168.1.50:8080/mjpg/video.mjpg?token=newtok&fmt=jpg";
        assert_eq!(
            network_camera_id(raw).unwrap(),
            network_camera_id(same_cam_new_token).unwrap()
        );
    }

    #[test]
    fn distinct_network_cameras_on_same_host_never_collide() {
        // Distinct query selectors on the same endpoint must get distinct IDs.
        let cam1 = "http://192.168.1.50:8080/stream.mjpg?cam=1";
        let cam2 = "http://192.168.1.50:8080/stream.mjpg?cam=2";
        let id1 = network_camera_id(cam1).unwrap();
        let id2 = network_camera_id(cam2).unwrap();
        assert_ne!(
            id1, id2,
            "different ?cam= parameters must yield distinct IDs"
        );

        // Rotating auth tokens or credentials must keep the same camera ID and stay secret-free.
        let cam1_tok_a =
            "http://alice:pw1@192.168.1.50:8080/stream.mjpg?cam=1&token=secret_a&api_key=k1";
        let cam1_tok_b =
            "http://bob:pw2@192.168.1.50:8080/stream.mjpg?token=secret_b&cam=1&auth=k2";
        let id1_a = network_camera_id(cam1_tok_a).unwrap();
        let id1_b = network_camera_id(cam1_tok_b).unwrap();
        assert_eq!(id1, id1_a);
        assert_eq!(id1_a, id1_b);
        for secret in [
            "alice", "bob", "pw1", "pw2", "secret_a", "secret_b", "k1", "k2",
        ] {
            assert!(
                !id1_a.contains(secret),
                "camera ID leaked `{secret}`: {id1_a}"
            );
        }

        // Long paths exceeding MAX_CAMERA_SUFFIX_LEN with a shared prefix must stay distinct.
        let long_a = "http://192.168.1.50:8080/very/long/shared/prefix/for/workshop/cameras/enclosure/overhead_left/snapshot.jpg";
        let long_b = "http://192.168.1.50:8080/very/long/shared/prefix/for/workshop/cameras/enclosure/overhead_right/snapshot.jpg";
        let id_long_a = network_camera_id(long_a).unwrap();
        let id_long_b = network_camera_id(long_b).unwrap();
        assert_ne!(id_long_a, id_long_b);
        assert!(id_long_a.len() <= NETWORK_CAMERA_PREFIX.len() + MAX_CAMERA_SUFFIX_LEN);
        assert!(id_long_b.len() <= NETWORK_CAMERA_PREFIX.len() + MAX_CAMERA_SUFFIX_LEN);
    }

    #[test]
    fn cross_host_redirect_is_rejected() {
        let (base_url, handle) = spawn_one_shot_server(|mut stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://example.invalid/steal.jpg\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });

        let err = fetch_network_frame(&format!("{base_url}/redirect")).unwrap_err();
        assert!(
            err.contains("Cross-host redirect") || err.contains("redirect"),
            "expected redirect rejection, got: {err}"
        );
        handle.join().unwrap();
    }

    #[test]
    fn capture_network_frame_saves_valid_file_handle() {
        let png = sample_image_bytes(ImageFormat::Png);
        let (base_url, handle) = spawn_one_shot_server(move |mut stream| {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&png);
        });

        let frame_handle = capture_network_frame(&format!("{base_url}/bed.png")).unwrap();
        assert_eq!(frame_handle.media_type, "image/png");
        assert_eq!((frame_handle.width_px, frame_handle.height_px), (32, 24));
        assert!(std::path::Path::new(&frame_handle.file_path).is_file());
        let _ = fs::remove_file(&frame_handle.file_path);
        handle.join().unwrap();
    }
}
