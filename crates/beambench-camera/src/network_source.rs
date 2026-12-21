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

fn canonical_redacted_identity(parsed: &Url) -> String {
    let scheme = parsed.scheme();
    let host = parsed.host_str().unwrap_or("network").to_ascii_lowercase();
    let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = parsed.path().trim_end_matches('/');
    format!("{scheme}://{host}{port_part}{path}")
}

/// Derives a stable, secret-free `camera-net:<suffix>` device ID from a network camera URL.
pub fn network_camera_id(url: &str) -> Result<String, String> {
    let validated = validate_network_camera_url(url)?;
    let parsed = Url::parse(&validated).map_err(|_| "Invalid network camera URL".to_string())?;
    let identity = canonical_redacted_identity(&parsed);
    let suffix = cap_camera_suffix(&identity, MAX_CAMERA_SUFFIX_LEN);
    Ok(format!("{NETWORK_CAMERA_PREFIX}{suffix}"))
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

fn extract_multipart_part(buf: &[u8], marker: &[u8], eof: bool) -> Result<Option<Vec<u8>>, String> {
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
        return Ok(Some(part.to_vec()));
    }

    if eof {
        let part = strip_part_trailing_framing(&buf[payload_start..]);
        if part.is_empty() {
            return Err("Multipart camera stream ended without a complete frame".to_string());
        }
        return Ok(Some(part.to_vec()));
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
) -> Result<NetworkFrameBytes, String> {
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
    decoder
        .decode()
        .map_err(|_| format!("Network camera at '{redacted_url}' returned an undecodable image"))?;

    Ok(NetworkFrameBytes {
        bytes,
        media_type,
        extension,
        width_px,
        height_px,
    })
}

fn fetch_network_frame_with_limits(
    raw_url: &str,
    limits: FetchLimits,
) -> Result<NetworkFrameBytes, String> {
    let validated = validate_network_camera_url(raw_url)?;
    let safe_url = redact_url(&validated);
    let started = Instant::now();

    let client = Client::builder()
        .connect_timeout(limits.connect_timeout)
        .timeout(limits.read_timeout)
        .no_proxy()
        .redirect(same_origin_redirect_policy())
        .user_agent("BeamBench")
        .build()
        .map_err(|err| format!("Failed to initialize HTTP client: {}", err.without_url()))?;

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

    let frame_bytes = if is_multipart_content_type(&content_type) {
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
            if read_len == 0 {
                let Some(part) = extract_multipart_part(&buffer, &marker, true)? else {
                    return Err(format!(
                        "Network camera stream '{safe_url}' ended without a frame"
                    ));
                };
                break part;
            }
            if buffer.len().saturating_add(read_len) > limits.max_image_bytes {
                return Err(format!(
                    "Network camera frame from '{safe_url}' exceeds the {} MiB size limit",
                    (limits.max_image_bytes / (1024 * 1024)).max(1)
                ));
            }
            buffer.extend_from_slice(&chunk[..read_len]);
            if let Some(part) = extract_multipart_part(&buffer, &marker, false)? {
                break part;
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
        buffer
    };

    validate_and_measure_image(frame_bytes, &safe_url)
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

        // Changing only credentials/query keeps the same canonical camera ID.
        let same_cam_new_token =
            "http://otheruser:otherpw@192.168.1.50:8080/mjpg/video.mjpg?token=newtok";
        assert_eq!(
            network_camera_id(raw).unwrap(),
            network_camera_id(same_cam_new_token).unwrap()
        );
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
