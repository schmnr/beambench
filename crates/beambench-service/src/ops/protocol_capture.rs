//! Opt-in, zero-privilege, auto-redacting protocol capture proxy and bundle writer.
//!
//! Adapted from PiLight `crates/laserlink/src/recorder.rs` (commit `1aed62f`, MIT License).
//!
//! All capture modes bind strictly to `127.0.0.1` (loopback only) without elevated
//! privileges. Every captured frame is redacted in-memory before it is appended to the
//! session buffer or written to the local ZIP archive, and nothing is ever uploaded
//! automatically.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use beambench_common::capture_redact::{
    WsLeadingFrame, inspect_leading_ws_frame, redact_json_value_counting,
    redact_payload_for_bundle_counting, redact_text, redact_text_counting,
};
use beambench_serial::{RealSerialTransport, SerialTransport};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::error::{ServiceError, ServiceResult};

/// Default maximum captured payload bytes per session (16 MiB).
pub const DEFAULT_MAX_CAPTURE_BYTES: usize = 16 * 1024 * 1024;
/// Minimum configurable capture cap to avoid degenerate zero-byte captures.
const MIN_CAPTURE_BYTES: usize = 64;
const PREVIEW_LINE_LIMIT: usize = 25;
const SOCKET_POLL_TIMEOUT: Duration = Duration::from_millis(50);
const SERIAL_POLL_SLEEP: Duration = Duration::from_millis(10);
const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REASSEMBLY_BYTES: usize = 256 * 1024;

/// Joins stream data that spans several `read()` calls, on the recorder side
/// only (never delaying proxy forwarding), so a secret split across two reads is
/// whole when it is redacted. WebSocket data is recorded per frame, text per
/// line, and other binary data as it arrives.
struct StreamReassembler {
    buf: Vec<u8>,
    websocket: bool,
}

/// How much of the text at the front of a stream can be recorded now.
enum LeadingText {
    /// Not text: record all of it.
    Binary,
    /// Record this many bytes.
    Ready(usize),
    /// Wait for the rest of the line.
    Unfinished,
}

impl StreamReassembler {
    /// For TCP connections, which may carry WebSocket frames.
    fn tcp() -> Self {
        Self {
            buf: Vec::new(),
            websocket: true,
        }
    }

    /// For serial ports, which never do.
    fn serial() -> Self {
        Self {
            buf: Vec::new(),
            websocket: false,
        }
    }

    fn push(&mut self, chunk: &[u8], recorder: &RecorderState, conn_id: u64, dir: &str) {
        self.buf.extend_from_slice(chunk);
        while !self.buf.is_empty() {
            let leading = if self.websocket {
                inspect_leading_ws_frame(&self.buf)
            } else {
                WsLeadingFrame::NotWebSocket
            };
            let ready = match leading {
                WsLeadingFrame::Complete(total_len) => Some(total_len),
                WsLeadingFrame::Incomplete(Some(total_len)) if total_len > MAX_REASSEMBLY_BYTES => {
                    Some(self.buf.len())
                }
                WsLeadingFrame::Incomplete(_) => None,
                WsLeadingFrame::NotWebSocket => match leading_text(&self.buf) {
                    LeadingText::Binary => Some(self.buf.len()),
                    LeadingText::Ready(len) => Some(len),
                    LeadingText::Unfinished => None,
                },
            };
            let len = match ready {
                Some(len) => len,
                None if self.buf.len() >= MAX_REASSEMBLY_BYTES => self.buf.len(),
                None => break,
            };
            recorder.record_frame(conn_id, dir, &self.buf[..len]);
            self.buf.drain(..len);
        }
    }

    fn flush(&mut self, recorder: &RecorderState, conn_id: u64, dir: &str) {
        recorder.record_frame(conn_id, dir, &self.buf);
        self.buf.clear();
    }
}

fn leading_text(buf: &[u8]) -> LeadingText {
    // An HTTP upgrade reply can share a read with the first WebSocket frame.
    if (buf.starts_with(b"HTTP/") || buf.starts_with(b"GET "))
        && let Some(end) = buf.windows(4).position(|window| window == b"\r\n\r\n")
    {
        return LeadingText::Ready(end + 4);
    }
    let control = |b: u8| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r') || b == 0x7F;
    let is_text = match std::str::from_utf8(buf) {
        Ok(_) => true,
        // The last character may still be arriving.
        Err(error) => error.error_len().is_none() && error.valid_up_to() > 0,
    } && !buf.iter().any(|&b| control(b));
    if !is_text {
        // A few stray bytes, such as a GRBL real-time command, can arrive with
        // a line of text, and a name can hold characters that are not UTF-8.
        // Keep such a line whole. Real binary data is recorded as it came.
        let stray_count = buf.iter().filter(|&&b| control(b) || !b.is_ascii()).count();
        let after_control = buf.iter().rposition(|&b| control(b)).map_or(0, |i| i + 1);
        let line_start = after_control
            + buf[after_control..]
                .iter()
                .take_while(|b| !b.is_ascii())
                .count();
        let starts_command = stray_count <= 2
            && matches!(
                buf.get(line_start),
                Some(b'$' | b'[' | b'M' | b'm' | b'A' | b'a')
            );
        if stray_count * 4 > buf.len() && !starts_command {
            return LeadingText::Binary;
        }
        if let Some(end) = buf.iter().rposition(|b| matches!(b, b'\n' | b'\r')) {
            return LeadingText::Ready(end + 1);
        }
        return match line_start {
            0 => LeadingText::Unfinished,
            start => LeadingText::Ready(start),
        };
    }
    if let Some(end) = buf.iter().rposition(|b| matches!(b, b'\n' | b'\r')) {
        return LeadingText::Ready(end + 1);
    }
    // GRBL's single-character commands and whole JSON messages have no line end.
    let complete = matches!(buf, b"?" | b"!" | b"~")
        || (matches!(buf[0], b'{' | b'[')
            && matches!(buf[buf.len() - 1], b'}' | b']')
            && serde_json::from_slice::<serde_json::Value>(buf).is_ok());
    if complete {
        LeadingText::Ready(buf.len())
    } else {
        LeadingText::Unfinished
    }
}

static ACTIVE_CAPTURE: Mutex<Option<CaptureSession>> = Mutex::new(None);

/// Supported zero-privilege local loopback capture modes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureMode {
    TcpProxy {
        target_host: String,
        target_port: u16,
        #[serde(default)]
        listen_port: Option<u16>,
    },
    UdpProxy {
        target_host: String,
        target_port: u16,
        #[serde(default)]
        listen_port: Option<u16>,
    },
    SerialBridge {
        port: String,
        baud_rate: u32,
        #[serde(default)]
        listen_port: Option<u16>,
    },
}

impl CaptureMode {
    fn summary_label(&self) -> String {
        match self {
            Self::TcpProxy {
                target_host,
                target_port,
                ..
            } => format!("tcp_proxy -> {target_host}:{target_port}"),
            Self::UdpProxy {
                target_host,
                target_port,
                ..
            } => format!("udp_proxy -> {target_host}:{target_port}"),
            Self::SerialBridge {
                port, baud_rate, ..
            } => format!("serial_bridge -> {} @ {baud_rate}", redact_text(port)),
        }
    }
}

/// Configuration for starting an opt-in protocol capture session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolCaptureConfig {
    pub mode: CaptureMode,
    #[serde(default)]
    pub output_path: Option<PathBuf>,
    #[serde(default)]
    pub max_bytes: Option<usize>,
    #[serde(default)]
    pub label: Option<String>,
}

/// Live status snapshot of the active (or idle) protocol capture session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolCaptureStatus {
    pub active: bool,
    pub listen_addr: Option<String>,
    pub mode: Option<CaptureMode>,
    pub started_at: Option<String>,
    pub bytes_captured: u64,
    pub frames_captured: u64,
    pub connections: u64,
    pub redacted_items_count: u64,
    pub max_bytes: usize,
    pub truncated: bool,
    pub output_path: Option<String>,
}

impl Default for ProtocolCaptureStatus {
    fn default() -> Self {
        Self {
            active: false,
            listen_addr: None,
            mode: None,
            started_at: None,
            bytes_captured: 0,
            frames_captured: 0,
            connections: 0,
            redacted_items_count: 0,
            max_bytes: DEFAULT_MAX_CAPTURE_BYTES,
            truncated: false,
            output_path: None,
        }
    }
}

/// Summary returned when stopping a capture session and saving its redacted ZIP bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolCaptureResult {
    pub output_path: String,
    pub bytes_captured: u64,
    pub frames_captured: u64,
    pub connections: u64,
    pub redacted_items_count: u64,
    pub preview_lines: Vec<String>,
    pub truncated: bool,
}

/// Summary returned by the offline log/JSONL redactor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactFileSummary {
    pub input_path: String,
    pub output_path: String,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub lines_processed: u64,
    pub redacted_items_count: u64,
}

#[derive(Debug, Clone, Serialize)]
struct RedactedFrame {
    seq: u64,
    ts: String,
    offset_ms: u64,
    conn_id: u64,
    dir: String,
    len: usize,
    text: String,
    hex: String,
    redacted_items: usize,
}

struct RecorderState {
    started_instant: Instant,
    started_at: String,
    mode: CaptureMode,
    listen_addr: String,
    output_path: PathBuf,
    label: Option<String>,
    max_bytes: usize,
    frames: Mutex<Vec<RedactedFrame>>,
    bytes_captured: AtomicU64,
    frames_captured: AtomicU64,
    connections: AtomicU64,
    redacted_items_count: AtomicU64,
    next_seq: AtomicU64,
    truncated: AtomicBool,
}

impl RecorderState {
    fn new(
        mode: CaptureMode,
        listen_addr: String,
        output_path: PathBuf,
        label: Option<String>,
        max_bytes: usize,
    ) -> Self {
        Self {
            started_instant: Instant::now(),
            started_at: Utc::now().to_rfc3339(),
            mode,
            listen_addr,
            output_path,
            label,
            max_bytes,
            frames: Mutex::new(Vec::new()),
            bytes_captured: AtomicU64::new(0),
            frames_captured: AtomicU64::new(0),
            connections: AtomicU64::new(0),
            redacted_items_count: AtomicU64::new(0),
            next_seq: AtomicU64::new(1),
            truncated: AtomicBool::new(false),
        }
    }

    fn next_connection_id(&self) -> u64 {
        self.connections.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Redacts `raw` immediately before storing in memory; unredacted payloads are never kept.
    fn record_frame(&self, conn_id: u64, dir: &str, raw: &[u8]) {
        if raw.is_empty() {
            return;
        }
        // Held throughout, so two directions recording at once share one limit.
        let Ok(mut frames) = self.frames.lock() else {
            return;
        };
        // Cutting a message short could hide the key that marks a value as
        // secret, so the recording ends before the first one that does not fit.
        let current_bytes = self.bytes_captured.load(Ordering::Acquire) as usize;
        if self.truncated.load(Ordering::Acquire)
            || raw.len() > self.max_bytes.saturating_sub(current_bytes)
        {
            self.truncated.store(true, Ordering::Release);
            return;
        }

        let (redacted_preview, redacted_hex, redacted_items) =
            redact_payload_for_bundle_counting(raw);
        let seq = self.next_seq.fetch_add(1, Ordering::AcqRel);
        let offset_ms = self.started_instant.elapsed().as_millis() as u64;
        let ts = Utc::now().to_rfc3339();

        let frame = RedactedFrame {
            seq,
            ts,
            offset_ms,
            conn_id,
            dir: dir.to_owned(),
            len: raw.len(),
            text: redacted_preview,
            hex: redacted_hex,
            redacted_items,
        };

        frames.push(frame);
        self.bytes_captured
            .fetch_add(raw.len() as u64, Ordering::AcqRel);
        self.frames_captured.fetch_add(1, Ordering::AcqRel);
        self.redacted_items_count
            .fetch_add(redacted_items as u64, Ordering::AcqRel);
    }

    fn status(&self) -> ProtocolCaptureStatus {
        ProtocolCaptureStatus {
            active: true,
            listen_addr: Some(self.listen_addr.clone()),
            mode: Some(self.mode.clone()),
            started_at: Some(self.started_at.clone()),
            bytes_captured: self.bytes_captured.load(Ordering::Acquire),
            frames_captured: self.frames_captured.load(Ordering::Acquire),
            connections: self.connections.load(Ordering::Acquire),
            redacted_items_count: self.redacted_items_count.load(Ordering::Acquire),
            max_bytes: self.max_bytes,
            truncated: self.truncated.load(Ordering::Acquire),
            output_path: Some(self.output_path.to_string_lossy().into_owned()),
        }
    }

    fn write_bundle(&self) -> ServiceResult<ProtocolCaptureResult> {
        let frames = self
            .frames
            .lock()
            .map_err(|_| ServiceError::internal("Capture frame buffer unavailable"))?
            .clone();

        if let Some(parent) = self.output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let stopped_at = Utc::now().to_rfc3339();
        let bytes_captured = self.bytes_captured.load(Ordering::Acquire);
        let frames_captured = self.frames_captured.load(Ordering::Acquire);
        let connections = self.connections.load(Ordering::Acquire);
        let redacted_items_count = self.redacted_items_count.load(Ordering::Acquire);
        let truncated = self.truncated.load(Ordering::Acquire);

        let sanitized_label = self.label.as_deref().map(redact_text);
        let manifest = serde_json::json!({
            "schema_version": 1,
            "app_version": beambench_buildinfo::APP_VERSION,
            "created_at": stopped_at,
            "started_at": self.started_at,
            "stopped_at": stopped_at,
            "mode": redact_text(&self.mode.summary_label()),
            "listen_addr": self.listen_addr,
            "label": sanitized_label,
            "bytes_captured": bytes_captured,
            "frames_captured": frames_captured,
            "connections": connections,
            "redacted_items_count": redacted_items_count,
            "max_bytes": self.max_bytes,
            "truncated": truncated,
            "redaction_notice": "Captured locally over loopback and auto-redacted before writing to disk. Review the transcript before sharing.",
        });

        let mut jsonl_buf = String::new();
        let mut transcript_buf = String::new();
        let mut preview_lines = Vec::new();

        transcript_buf.push_str("# Beam Bench Redacted Protocol Capture\n");
        transcript_buf.push_str(&format!(
            "# Mode: {} | Listen: {} | Connections: {} | Frames: {} | Bytes: {} | Redacted items: {}\n",
            redact_text(&self.mode.summary_label()),
            self.listen_addr,
            connections,
            frames_captured,
            bytes_captured,
            redacted_items_count,
        ));
        if truncated {
            transcript_buf.push_str(&format!(
                "# Notice: capture reached the {} byte limit and was truncated.\n",
                self.max_bytes
            ));
        }

        for frame in &frames {
            let line = serde_json::to_string(frame)
                .map_err(|e| ServiceError::internal(format!("Failed to serialize frame: {e}")))?;
            jsonl_buf.push_str(&line);
            jsonl_buf.push('\n');

            let arrow = if frame.dir == "c2m" { "C->M" } else { "M->C" };
            let single_line = frame.text.replace('\r', "\\r").replace('\n', "\\n");
            let entry = format!(
                "[+{:06}ms] #{} {} ({}B): {}",
                frame.offset_ms, frame.conn_id, arrow, frame.len, single_line
            );
            if preview_lines.len() < PREVIEW_LINE_LIMIT {
                preview_lines.push(entry.clone());
            }
            transcript_buf.push_str(&entry);
            transcript_buf.push('\n');
        }

        let file = File::create(&self.output_path)?;
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| ServiceError::internal(format!("Failed to encode manifest: {e}")))?;
        zip.start_file("manifest.json", options)
            .map_err(|e| ServiceError::persistence(format!("ZIP write failed: {e}")))?;
        zip.write_all(&manifest_bytes)?;

        zip.start_file("capture.jsonl", options)
            .map_err(|e| ServiceError::persistence(format!("ZIP write failed: {e}")))?;
        zip.write_all(jsonl_buf.as_bytes())?;

        zip.start_file("redacted-transcript.txt", options)
            .map_err(|e| ServiceError::persistence(format!("ZIP write failed: {e}")))?;
        zip.write_all(transcript_buf.as_bytes())?;

        zip.finish()
            .map_err(|e| ServiceError::persistence(format!("ZIP finalize failed: {e}")))?;

        Ok(ProtocolCaptureResult {
            output_path: self.output_path.to_string_lossy().into_owned(),
            bytes_captured,
            frames_captured,
            connections,
            redacted_items_count,
            preview_lines,
            truncated,
        })
    }
}

/// Owned handle to a running zero-privilege loopback capture session.
pub struct CaptureSession {
    recorder: Arc<RecorderState>,
    stop_flag: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl CaptureSession {
    /// Starts an isolated loopback capture session without mutating global state.
    pub fn start(config: ProtocolCaptureConfig) -> ServiceResult<Self> {
        let max_bytes = config
            .max_bytes
            .unwrap_or(DEFAULT_MAX_CAPTURE_BYTES)
            .clamp(MIN_CAPTURE_BYTES, DEFAULT_MAX_CAPTURE_BYTES);
        let output_path = config
            .output_path
            .unwrap_or_else(default_capture_output_path);
        let stop_flag = Arc::new(AtomicBool::new(false));

        match &config.mode {
            CaptureMode::TcpProxy {
                target_host,
                target_port,
                listen_port,
            } => {
                let host = target_host.trim();
                if host.is_empty() || *target_port == 0 {
                    return Err(ServiceError::invalid_input(
                        "TCP capture requires a valid target host and non-zero port.",
                    ));
                }
                let listener =
                    TcpListener::bind(("127.0.0.1", listen_port.unwrap_or(0))).map_err(|e| {
                        ServiceError::machine(format!(
                            "Failed to bind loopback TCP capture listener: {e}"
                        ))
                    })?;
                listener.set_nonblocking(true)?;
                let listen_addr = listener.local_addr()?.to_string();

                let recorder = Arc::new(RecorderState::new(
                    config.mode.clone(),
                    listen_addr,
                    output_path,
                    config.label,
                    max_bytes,
                ));

                let accept_recorder = Arc::clone(&recorder);
                let accept_stop = Arc::clone(&stop_flag);
                let upstream_host = host.to_owned();
                let upstream_port = *target_port;

                let worker = thread::Builder::new()
                    .name("bb-capture-tcp".to_owned())
                    .spawn(move || {
                        run_tcp_proxy_loop(
                            listener,
                            upstream_host,
                            upstream_port,
                            accept_recorder,
                            accept_stop,
                        );
                    })
                    .map_err(|e| {
                        ServiceError::internal(format!("Failed to spawn TCP capture: {e}"))
                    })?;

                Ok(Self {
                    recorder,
                    stop_flag,
                    workers: vec![worker],
                })
            }
            CaptureMode::UdpProxy {
                target_host,
                target_port,
                listen_port,
            } => {
                let host = target_host.trim();
                if host.is_empty() || *target_port == 0 {
                    return Err(ServiceError::invalid_input(
                        "UDP capture requires a valid target host and non-zero port.",
                    ));
                }
                let target_addr = resolve_target_addr(host, *target_port)?;
                let local_sock =
                    UdpSocket::bind(("127.0.0.1", listen_port.unwrap_or(0))).map_err(|e| {
                        ServiceError::machine(format!(
                            "Failed to bind loopback UDP capture socket: {e}"
                        ))
                    })?;
                let upstream_bind = if target_addr.is_ipv6() {
                    "[::]:0"
                } else if target_addr.ip().is_loopback() {
                    "127.0.0.1:0"
                } else {
                    "0.0.0.0:0"
                };
                let upstream_sock = UdpSocket::bind(upstream_bind).map_err(|e| {
                    ServiceError::machine(format!("Failed to bind upstream UDP socket: {e}"))
                })?;
                local_sock.set_read_timeout(Some(SOCKET_POLL_TIMEOUT))?;
                upstream_sock.set_read_timeout(Some(SOCKET_POLL_TIMEOUT))?;

                let listen_addr = local_sock.local_addr()?.to_string();
                let recorder = Arc::new(RecorderState::new(
                    config.mode.clone(),
                    listen_addr,
                    output_path,
                    config.label,
                    max_bytes,
                ));

                let local_tx = local_sock.try_clone()?;
                let upstream_tx = upstream_sock.try_clone()?;
                let last_client: Arc<Mutex<Option<(SocketAddr, u64)>>> = Arc::new(Mutex::new(None));

                let c2m_recorder = Arc::clone(&recorder);
                let c2m_stop = Arc::clone(&stop_flag);
                let c2m_last = Arc::clone(&last_client);
                let c2m_worker = thread::Builder::new()
                    .name("bb-capture-udp-c2m".to_owned())
                    .spawn(move || {
                        run_udp_c2m_loop(
                            local_sock,
                            upstream_tx,
                            target_addr,
                            c2m_last,
                            c2m_recorder,
                            c2m_stop,
                        );
                    })
                    .map_err(|e| ServiceError::internal(format!("Failed to spawn UDP c2m: {e}")))?;

                let m2c_recorder = Arc::clone(&recorder);
                let m2c_stop = Arc::clone(&stop_flag);
                let m2c_last = Arc::clone(&last_client);
                let m2c_worker = thread::Builder::new()
                    .name("bb-capture-udp-m2c".to_owned())
                    .spawn(move || {
                        run_udp_m2c_loop(upstream_sock, local_tx, m2c_last, m2c_recorder, m2c_stop);
                    })
                    .map_err(|e| ServiceError::internal(format!("Failed to spawn UDP m2c: {e}")))?;

                Ok(Self {
                    recorder,
                    stop_flag,
                    workers: vec![c2m_worker, m2c_worker],
                })
            }
            CaptureMode::SerialBridge {
                port,
                baud_rate,
                listen_port,
            } => {
                let port_name = port.trim();
                if port_name.is_empty() || *baud_rate == 0 {
                    return Err(ServiceError::invalid_input(
                        "Serial capture requires a valid serial port name and non-zero baud rate.",
                    ));
                }

                let mut serial = RealSerialTransport::new_private_probe(port_name, *baud_rate);
                serial.open().map_err(|e| {
                    ServiceError::machine(format!("Failed to open serial port {port_name}: {e}"))
                })?;

                let listener =
                    TcpListener::bind(("127.0.0.1", listen_port.unwrap_or(0))).map_err(|e| {
                        let _ = serial.close();
                        ServiceError::machine(format!(
                            "Failed to bind loopback serial bridge listener: {e}"
                        ))
                    })?;
                listener.set_nonblocking(true)?;
                let listen_addr = listener.local_addr()?.to_string();

                let recorder = Arc::new(RecorderState::new(
                    config.mode.clone(),
                    listen_addr,
                    output_path,
                    config.label,
                    max_bytes,
                ));

                let bridge_recorder = Arc::clone(&recorder);
                let bridge_stop = Arc::clone(&stop_flag);
                let worker = thread::Builder::new()
                    .name("bb-capture-serial".to_owned())
                    .spawn(move || {
                        run_serial_bridge_loop(listener, serial, bridge_recorder, bridge_stop);
                    })
                    .map_err(|e| {
                        ServiceError::internal(format!("Failed to spawn serial capture: {e}"))
                    })?;

                Ok(Self {
                    recorder,
                    stop_flag,
                    workers: vec![worker],
                })
            }
        }
    }

    /// Returns a live status snapshot for this session.
    pub fn status(&self) -> ProtocolCaptureStatus {
        self.recorder.status()
    }

    /// Stops relaying, joins worker threads, and writes the redacted ZIP bundle to disk.
    pub fn stop(mut self) -> ServiceResult<ProtocolCaptureResult> {
        self.stop_flag.store(true, Ordering::Release);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        self.recorder.write_bundle()
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// Starts the singleton protocol capture session (used by the Tauri app and CLI).
pub fn start_protocol_capture(
    config: ProtocolCaptureConfig,
) -> ServiceResult<ProtocolCaptureStatus> {
    let mut guard = ACTIVE_CAPTURE
        .lock()
        .map_err(|_| ServiceError::internal("Protocol capture state unavailable"))?;
    if guard.is_some() {
        return Err(ServiceError::busy(
            "A protocol capture session is already running. Stop it before starting another.",
        ));
    }
    let session = CaptureSession::start(config)?;
    let status = session.status();
    *guard = Some(session);
    Ok(status)
}

/// Stops the active singleton protocol capture session and writes its redacted ZIP bundle.
pub fn stop_protocol_capture() -> ServiceResult<ProtocolCaptureResult> {
    let session = {
        let mut guard = ACTIVE_CAPTURE
            .lock()
            .map_err(|_| ServiceError::internal("Protocol capture state unavailable"))?;
        guard.take()
    };
    let Some(session) = session else {
        return Err(ServiceError::invalid_state(
            "No protocol capture session is currently active.",
        ));
    };
    session.stop()
}

/// Returns the current singleton protocol capture session status.
pub fn protocol_capture_status() -> ProtocolCaptureStatus {
    ACTIVE_CAPTURE
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(CaptureSession::status))
        .unwrap_or_default()
}

/// Offline redactor for existing text or JSONL capture logs.
pub fn redact_capture_file(
    input_path: &Path,
    output_path: &Path,
) -> ServiceResult<RedactFileSummary> {
    if !input_path.exists() {
        return Err(ServiceError::not_found(format!(
            "Capture input file not found: {}",
            input_path.display()
        )));
    }
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let infile = File::open(input_path)?;
    let reader = BufReader::new(infile);
    let outfile = File::create(output_path)?;
    let mut writer = BufWriter::new(outfile);

    let mut bytes_read = 0u64;
    let mut bytes_written = 0u64;
    let mut lines_processed = 0u64;
    let mut redacted_items_count = 0u64;

    for line_res in reader.lines() {
        let line = line_res?;
        bytes_read += (line.len() + 1) as u64;
        lines_processed += 1;

        let trimmed = line.trim();
        let (out_line, count) = if (trimmed.starts_with('{') && trimmed.ends_with('}'))
            || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        {
            if let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(trimmed) {
                let json_count = redact_json_value_counting(&mut parsed);
                let serialized = serde_json::to_string(&parsed).unwrap_or_else(|_| line.clone());
                let (text_redacted, text_count) = redact_text_counting(&serialized);
                (text_redacted, json_count + text_count)
            } else {
                redact_text_counting(&line)
            }
        } else {
            redact_text_counting(&line)
        };

        redacted_items_count += count as u64;
        writer.write_all(out_line.as_bytes())?;
        writer.write_all(b"\n")?;
        bytes_written += (out_line.len() + 1) as u64;
    }
    writer.flush()?;

    Ok(RedactFileSummary {
        input_path: input_path.to_string_lossy().into_owned(),
        output_path: output_path.to_string_lossy().into_owned(),
        bytes_read,
        bytes_written,
        lines_processed,
        redacted_items_count,
    })
}

fn default_capture_output_path() -> PathBuf {
    let base = dirs::data_local_dir()
        .map(|d| d.join("beam-bench").join("diagnostics"))
        .unwrap_or_else(|| std::env::temp_dir().join("beam-bench-diagnostics"));
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    base.join(format!("protocol-capture-{stamp}.zip"))
}

fn resolve_target_addr(host: &str, port: u16) -> ServiceResult<SocketAddr> {
    let mut addrs = (host, port).to_socket_addrs().map_err(|e| {
        ServiceError::invalid_input(format!("Could not resolve target {host}:{port}: {e}"))
    })?;
    addrs.next().ok_or_else(|| {
        ServiceError::invalid_input(format!("Target {host}:{port} resolved to no addresses"))
    })
}

fn run_tcp_proxy_loop(
    listener: TcpListener,
    target_host: String,
    target_port: u16,
    recorder: Arc<RecorderState>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut conn_threads: Vec<JoinHandle<()>> = Vec::new();

    while !stop_flag.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((client_stream, peer_addr)) => {
                if !peer_addr.ip().is_loopback() {
                    continue;
                }
                let conn_id = recorder.next_connection_id();
                let host = target_host.clone();
                let rec = Arc::clone(&recorder);
                let stop = Arc::clone(&stop_flag);
                if let Ok(handle) = thread::Builder::new()
                    .name(format!("bb-capture-tcp-conn-{conn_id}"))
                    .spawn(move || {
                        handle_tcp_connection(
                            client_stream,
                            &host,
                            target_port,
                            conn_id,
                            rec,
                            stop,
                        );
                    })
                {
                    conn_threads.push(handle);
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }

    for handle in conn_threads {
        let _ = handle.join();
    }
}

fn handle_tcp_connection(
    client_stream: TcpStream,
    target_host: &str,
    target_port: u16,
    conn_id: u64,
    recorder: Arc<RecorderState>,
    stop_flag: Arc<AtomicBool>,
) {
    let Ok(target_addr) = resolve_target_addr(target_host, target_port) else {
        return;
    };
    let Ok(upstream_stream) = TcpStream::connect_timeout(&target_addr, UPSTREAM_CONNECT_TIMEOUT)
    else {
        return;
    };

    let _ = client_stream.set_nonblocking(false);
    let _ = client_stream.set_read_timeout(Some(SOCKET_POLL_TIMEOUT));
    let _ = upstream_stream.set_read_timeout(Some(SOCKET_POLL_TIMEOUT));

    let (Ok(mut client_read), Ok(mut client_write)) =
        (client_stream.try_clone(), client_stream.try_clone())
    else {
        return;
    };
    let (Ok(mut upstream_read), Ok(mut upstream_write)) =
        (upstream_stream.try_clone(), upstream_stream.try_clone())
    else {
        return;
    };

    let conn_closed = Arc::new(AtomicBool::new(false));
    let c2m_closed = Arc::clone(&conn_closed);
    let c2m_stop = Arc::clone(&stop_flag);
    let c2m_recorder = Arc::clone(&recorder);

    let c2m = thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut reassembler = StreamReassembler::tcp();
        while !c2m_stop.load(Ordering::Acquire) && !c2m_closed.load(Ordering::Acquire) {
            match client_read.read(&mut buf) {
                Ok(0) => {
                    c2m_closed.store(true, Ordering::Release);
                    let _ = upstream_write.shutdown(std::net::Shutdown::Write);
                    break;
                }
                Ok(n) => {
                    reassembler.push(&buf[..n], &c2m_recorder, conn_id, "c2m");
                    if upstream_write.write_all(&buf[..n]).is_err() {
                        c2m_closed.store(true, Ordering::Release);
                        break;
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => {
                    c2m_closed.store(true, Ordering::Release);
                    break;
                }
            }
        }
        reassembler.flush(&c2m_recorder, conn_id, "c2m");
    });

    let m2c_closed = Arc::clone(&conn_closed);
    let mut buf = [0u8; 8192];
    let mut m2c_reassembler = StreamReassembler::tcp();
    while !stop_flag.load(Ordering::Acquire) && !m2c_closed.load(Ordering::Acquire) {
        match upstream_read.read(&mut buf) {
            Ok(0) => {
                m2c_closed.store(true, Ordering::Release);
                let _ = client_write.shutdown(std::net::Shutdown::Write);
                break;
            }
            Ok(n) => {
                m2c_reassembler.push(&buf[..n], &recorder, conn_id, "m2c");
                if client_write.write_all(&buf[..n]).is_err() {
                    m2c_closed.store(true, Ordering::Release);
                    break;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => {
                m2c_closed.store(true, Ordering::Release);
                break;
            }
        }
    }
    m2c_reassembler.flush(&recorder, conn_id, "m2c");

    let _ = client_stream.shutdown(std::net::Shutdown::Both);
    let _ = upstream_stream.shutdown(std::net::Shutdown::Both);
    let _ = c2m.join();
}

fn run_udp_c2m_loop(
    local_sock: UdpSocket,
    upstream_sock: UdpSocket,
    target_addr: SocketAddr,
    last_client: Arc<Mutex<Option<(SocketAddr, u64)>>>,
    recorder: Arc<RecorderState>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut known_clients: HashMap<SocketAddr, u64> = HashMap::new();
    let mut buf = [0u8; 65_535];

    while !stop_flag.load(Ordering::Acquire) {
        match local_sock.recv_from(&mut buf) {
            Ok((n, src)) => {
                if !src.ip().is_loopback() {
                    continue;
                }
                let conn_id = *known_clients
                    .entry(src)
                    .or_insert_with(|| recorder.next_connection_id());
                if let Ok(mut guard) = last_client.lock() {
                    *guard = Some((src, conn_id));
                }
                recorder.record_frame(conn_id, "c2m", &buf[..n]);
                let _ = upstream_sock.send_to(&buf[..n], target_addr);
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }
}

fn run_udp_m2c_loop(
    upstream_sock: UdpSocket,
    local_sock: UdpSocket,
    last_client: Arc<Mutex<Option<(SocketAddr, u64)>>>,
    recorder: Arc<RecorderState>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut buf = [0u8; 65_535];

    while !stop_flag.load(Ordering::Acquire) {
        match upstream_sock.recv_from(&mut buf) {
            Ok((n, _src)) => {
                let target_client = last_client.lock().ok().and_then(|guard| *guard);
                if let Some((client_addr, conn_id)) = target_client {
                    recorder.record_frame(conn_id, "m2c", &buf[..n]);
                    let _ = local_sock.send_to(&buf[..n], client_addr);
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }
}

fn run_serial_bridge_loop(
    listener: TcpListener,
    mut serial: RealSerialTransport,
    recorder: Arc<RecorderState>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut tcp_buf = [0u8; 4096];

    while !stop_flag.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, peer_addr)) => {
                if !peer_addr.ip().is_loopback() {
                    continue;
                }
                let conn_id = recorder.next_connection_id();
                let mut c2m = StreamReassembler::serial();
                let mut m2c = StreamReassembler::serial();
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));

                while !stop_flag.load(Ordering::Acquire) {
                    match stream.read(&mut tcp_buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            c2m.push(&tcp_buf[..n], &recorder, conn_id, "c2m");
                            if serial.write_bytes(&tcp_buf[..n]).is_err() || serial.flush().is_err()
                            {
                                break;
                            }
                        }
                        Err(e)
                            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                        Err(_) => break,
                    }

                    match serial.read_available() {
                        Ok(rx) if !rx.is_empty() => {
                            m2c.push(&rx, &recorder, conn_id, "m2c");
                            if stream.write_all(&rx).is_err() {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                c2m.flush(&recorder, conn_id, "c2m");
                m2c.flush(&recorder, conn_id, "m2c");
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(SERIAL_POLL_SLEEP);
            }
            Err(_) => {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(SERIAL_POLL_SLEEP);
            }
        }
    }

    let _ = serial.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::ZipArchive;

    fn decode_hex_lossy(hex: &str) -> String {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .filter_map(|i| {
                hex.get(i..i + 2)
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            })
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn assert_zip_contains_no_secrets(
        zip_path: &Path,
        secrets: &[&str],
    ) -> (String, String, String) {
        let file = File::open(zip_path).expect("zip file must exist");
        let mut archive = ZipArchive::new(file).expect("valid zip archive");

        let mut manifest = String::new();
        let mut jsonl = String::new();
        let mut transcript = String::new();

        for idx in 0..archive.len() {
            let mut entry = archive.by_index(idx).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();

            for secret in secrets {
                assert!(
                    !content.contains(secret),
                    "ZIP entry `{name}` leaked secret `{secret}`:\n{content}"
                );
            }

            match name.as_str() {
                "manifest.json" => manifest = content,
                "capture.jsonl" => {
                    for line in content.lines() {
                        let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
                        if let Some(hex) = parsed.get("hex").and_then(serde_json::Value::as_str) {
                            let decoded = decode_hex_lossy(hex);
                            for secret in secrets {
                                assert!(
                                    !decoded.contains(secret),
                                    "Decoded hex in capture.jsonl leaked `{secret}`: {decoded}"
                                );
                            }
                        }
                    }
                    jsonl = content;
                }
                "redacted-transcript.txt" => transcript = content,
                other => panic!("unexpected ZIP entry: {other}"),
            }
        }

        assert!(!manifest.is_empty(), "manifest.json missing");
        assert!(!jsonl.is_empty(), "capture.jsonl missing");
        assert!(!transcript.is_empty(), "redacted-transcript.txt missing");
        (manifest, jsonl, transcript)
    }

    #[test]
    fn tcp_loopback_proxy_relays_traffic_and_scrubs_secrets_from_entire_zip() {
        let echo_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        let echo_handle = thread::spawn(move || {
            let (mut sock, _) = echo_listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).unwrap();
            sock.write_all(&buf[..n]).unwrap();
            let n2 = sock.read(&mut buf).unwrap();
            if n2 > 0 {
                sock.write_all(b"<Idle|MPos:0.000,0.000,0.000|FS:0,0>\r\nok\r\n")
                    .unwrap();
            }
        });

        let temp = tempfile::tempdir().unwrap();
        let output_path = temp.path().join("tcp-capture.zip");
        let session = CaptureSession::start(ProtocolCaptureConfig {
            mode: CaptureMode::TcpProxy {
                target_host: "127.0.0.1".to_owned(),
                target_port: echo_port,
                listen_port: None,
            },
            output_path: Some(output_path.clone()),
            max_bytes: None,
            label: Some("tcp-test".to_owned()),
        })
        .unwrap();

        let status = session.status();
        assert!(status.active);
        let listen_addr = status.listen_addr.unwrap();
        assert!(listen_addr.starts_with("127.0.0.1:"));

        let secret_payload =
            br#"{"sessionToken":"super_secret_token_999","ssid":"MyHomeWifi","sn":"SN12345678"}"#;
        let mut client = TcpStream::connect(&listen_addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client.write_all(secret_payload).unwrap();
        let mut echoed = vec![0u8; secret_payload.len()];
        client.read_exact(&mut echoed).unwrap();
        assert_eq!(echoed, secret_payload);

        client.write_all(b"G1X90Y94S10F1200\n").unwrap();
        let mut reply = [0u8; 128];
        let n = client.read(&mut reply).unwrap();
        assert!(
            std::str::from_utf8(&reply[..n])
                .unwrap()
                .contains("<Idle|MPos:0.000,0.000,0.000|FS:0,0>")
        );
        drop(client);
        echo_handle.join().unwrap();

        let result = session.stop().unwrap();
        assert_eq!(result.connections, 1);
        assert!(result.frames_captured >= 4);
        assert!(result.redacted_items_count >= 6);
        assert!(!result.truncated);

        let (_manifest, _jsonl, transcript) = assert_zip_contains_no_secrets(
            &output_path,
            &["super_secret_token_999", "MyHomeWifi", "SN12345678"],
        );
        assert!(transcript.contains("G1X90Y94S10F1200"));
        assert!(transcript.contains("<Idle|MPos:0.000,0.000,0.000|FS:0,0>"));
        assert!(transcript.contains("[REDACTED]"));
    }

    #[test]
    fn udp_loopback_proxy_relays_datagrams_and_scrubs_secrets_from_entire_zip() {
        let echo_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_sock.local_addr().unwrap().port();
        echo_sock
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        let echo_handle = thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let (n, peer) = echo_sock.recv_from(&mut buf).unwrap();
            echo_sock.send_to(&buf[..n], peer).unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let output_path = temp.path().join("udp-capture.zip");
        let session = CaptureSession::start(ProtocolCaptureConfig {
            mode: CaptureMode::UdpProxy {
                target_host: "127.0.0.1".to_owned(),
                target_port: echo_port,
                listen_port: None,
            },
            output_path: Some(output_path.clone()),
            max_bytes: None,
            label: Some("udp-test".to_owned()),
        })
        .unwrap();

        let listen_addr = session.status().listen_addr.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        let payload =
            br#"{"sessionToken":"super_secret_token_999","ssid":"MyHomeWifi","sn":"SN12345678"}"#;
        client.send_to(payload, &listen_addr).unwrap();
        let mut resp = [0u8; 2048];
        let (n, _) = client.recv_from(&mut resp).unwrap();
        assert_eq!(&resp[..n], payload);
        echo_handle.join().unwrap();

        let result = session.stop().unwrap();
        assert_eq!(result.connections, 1);
        assert_eq!(result.frames_captured, 2);
        assert!(result.redacted_items_count >= 6);

        assert_zip_contains_no_secrets(
            &output_path,
            &["super_secret_token_999", "MyHomeWifi", "SN12345678"],
        );
    }

    #[test]
    fn offline_redact_capture_file_scrubs_jsonl_and_text() {
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("raw.jsonl");
        let output = temp.path().join("clean.jsonl");
        fs::write(
            &input,
            concat!(
                "{\"sessionToken\":\"super_secret_token_999\",\"cmd\":\"G1X90Y94S10F1200\"}\n",
                "Authorization: Bearer AbCdEfGhIjKlMnOpQrStUvWxYz0123456789\n",
                "GET /v1/processing/upload/config?ssid=MyHomeWifi&mode=1 HTTP/1.1\n",
                "file=/Users/alice/projects/sign.svg email=alice@example.com\n",
            ),
        )
        .unwrap();

        let summary = redact_capture_file(&input, &output).unwrap();
        assert_eq!(summary.lines_processed, 4);
        assert!(summary.redacted_items_count >= 5);

        let cleaned = fs::read_to_string(&output).unwrap();
        for secret in [
            "super_secret_token_999",
            "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789",
            "MyHomeWifi",
            "alice",
            "alice@example.com",
        ] {
            assert!(!cleaned.contains(secret), "leaked `{secret}`:\n{cleaned}");
        }
        assert!(cleaned.contains("G1X90Y94S10F1200"));
        assert!(cleaned.contains("/v1/processing/upload/config"));
        assert!(cleaned.contains("<userhome>/projects/sign.svg"));
    }

    #[test]
    fn serial_bridge_validates_port_before_starting() {
        let err = CaptureSession::start(ProtocolCaptureConfig {
            mode: CaptureMode::SerialBridge {
                port: "/dev/beambench-nonexistent-serial-port-xyz".to_owned(),
                baud_rate: 115_200,
                listen_port: None,
            },
            output_path: None,
            max_bytes: None,
            label: None,
        })
        .err()
        .expect("missing serial port should fail");
        assert!(err.to_string().contains("Failed to open serial port"));
    }

    #[test]
    fn capture_respects_max_bytes_limit_and_marks_truncated() {
        let echo_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        let echo_handle = thread::spawn(move || {
            let (mut sock, _) = echo_listener.accept().unwrap();
            let mut buf = [0u8; 512];
            let n = sock.read(&mut buf).unwrap();
            sock.write_all(&buf[..n]).unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let output_path = temp.path().join("capped.zip");
        let session = CaptureSession::start(ProtocolCaptureConfig {
            mode: CaptureMode::TcpProxy {
                target_host: "127.0.0.1".to_owned(),
                target_port: echo_port,
                listen_port: None,
            },
            output_path: Some(output_path),
            max_bytes: Some(64),
            label: None,
        })
        .unwrap();

        let listen_addr = session.status().listen_addr.unwrap();
        let mut client = TcpStream::connect(&listen_addr).unwrap();
        let payload = vec![b'A'; 128];
        client.write_all(&payload).unwrap();
        let mut echoed = vec![0u8; 128];
        client.read_exact(&mut echoed).unwrap();
        assert_eq!(echoed, payload);
        drop(client);
        echo_handle.join().unwrap();

        let result = session.stop().unwrap();
        assert!(result.truncated);
        assert!(result.bytes_captured <= 64);
    }

    #[test]
    fn plain_text_split_across_reads_is_joined_before_redaction() {
        for mut reassembler in [StreamReassembler::tcp(), StreamReassembler::serial()] {
            let recorder = RecorderState::new(
                CaptureMode::SerialBridge {
                    port: "test".to_owned(),
                    baud_rate: 115_200,
                    listen_port: None,
                },
                String::new(),
                PathBuf::new(),
                None,
                DEFAULT_MAX_CAPTURE_BYTES,
            );
            for chunk in [
                &b"$Sta/Password=hun"[..],
                b"ter2",
                b"pass\r",
                b"\nok\r\n",
                b"?",
                b"{\"password\":\"hun",
                b"ter2pass\"}",
                b"\xC6",
                b"$75=hun",
                b"ter2pass\n",
                b"\x18$75=hun",
                b"ter2pass\n",
                b"$73=Caf\xE9\r\n$74=hun",
                b"ter2pass\n",
                b"\x18$",
                b"75=hunter2pass\n",
                b"\x18$75=Caf\xC3\xA9hun",
                b"ter2pass\n",
                b"$75=Caf\xE9hun",
                b"ter2pass\n",
                b"\x18M5",
                b"87 S\"HomeNet\" P\"hunter2pass\"\n",
                b"\x18\x90$75=",
                b"hunter2pass\n",
            ] {
                reassembler.push(chunk, &recorder, 1, "m2c");
            }
            reassembler.flush(&recorder, 1, "m2c");
            let frames = recorder.frames.lock().unwrap();
            for frame in frames.iter() {
                let bytes = decode_hex_lossy(&frame.hex);
                for part in ["hun", "ter2", "pass\r"] {
                    assert!(!frame.text.contains(part), "text leaked: {}", frame.text);
                    assert!(!bytes.contains(part), "bytes leaked: {bytes}");
                }
            }
            assert!(frames.iter().any(|frame| frame.text == "?"));
            assert!(frames.iter().any(|frame| frame.text.contains("ok")));
            let recorded: usize = frames.iter().map(|frame| frame.len).sum();
            assert_eq!(
                recorded,
                74 + 1 + 8 + 9 + 18 + 9 + 2 + 14 + 13 + 9 + 11 + 9 + 3 + 29 + 6 + 12
            );
        }
    }

    fn build_masked_ws_text_frame(payload: &[u8], mask_key: [u8; 4]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(0x81);
        let len = payload.len();
        if len <= 125 {
            frame.push(0x80 | (len as u8));
        } else {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        }
        frame.extend_from_slice(&mask_key);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask_key[i & 3]);
        }
        frame
    }

    fn encode_hex(bytes: &[u8]) -> String {
        use std::fmt::Write;
        let mut s = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    #[test]
    fn tcp_loopback_proxy_unmasks_websocket_and_scrubs_wifi_passwords_from_zip() {
        let secret_ws_payload = br#"{"ssid":"HomeWifi","password":"SecretWifiPassword123"}"#;
        let mask_key = [0x5a, 0xa5, 0x3c, 0xc3];
        let masked_ws_frame = build_masked_ws_text_frame(secret_ws_payload, mask_key);
        let masked_ciphertext_hex = encode_hex(&masked_ws_frame[6..]);

        let gcode_wifi_payload = concat!(
            "M587 S\"HomeWifi\" P\"SecretWifiPassword123\"\n",
            "$73=HomeWifi\n",
            "$74=SecretWifiPassword123\n",
            "[ESP101]SecretWifiPassword123\n",
            "G1 X10 Y20 S500 F1200\n",
        );

        let expected_ws_len = masked_ws_frame.len();
        let expected_gcode_len = gcode_wifi_payload.len();
        let echo_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        let echo_handle = thread::spawn(move || {
            let (mut sock, _) = echo_listener.accept().unwrap();
            let mut ws_buf = vec![0u8; expected_ws_len];
            sock.read_exact(&mut ws_buf).unwrap();
            sock.write_all(b"ok\n").unwrap();
            let mut gc_buf = vec![0u8; expected_gcode_len];
            sock.read_exact(&mut gc_buf).unwrap();
            sock.write_all(b"<Idle|MPos:0,0,0>\n").unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let output_path = temp.path().join("ws-wifi-capture.zip");
        let session = CaptureSession::start(ProtocolCaptureConfig {
            mode: CaptureMode::TcpProxy {
                target_host: "127.0.0.1".to_owned(),
                target_port: echo_port,
                listen_port: None,
            },
            output_path: Some(output_path.clone()),
            max_bytes: None,
            label: Some("ws-wifi-test".to_owned()),
        })
        .unwrap();

        let listen_addr = session.status().listen_addr.unwrap();
        let mut client = TcpStream::connect(&listen_addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        // Send the masked WebSocket frame split across two TCP writes to also test reassembly.
        let split_at = 14;
        client.write_all(&masked_ws_frame[..split_at]).unwrap();
        client.flush().unwrap();
        thread::sleep(Duration::from_millis(20));
        client.write_all(&masked_ws_frame[split_at..]).unwrap();
        client.flush().unwrap();

        let mut ack = [0u8; 3];
        client.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, b"ok\n");

        client.write_all(gcode_wifi_payload.as_bytes()).unwrap();
        client.flush().unwrap();
        let mut reply = [0u8; 18];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"<Idle|MPos:0,0,0>\n");

        drop(client);
        echo_handle.join().unwrap();

        let result = session.stop().unwrap();
        assert!(result.redacted_items_count >= 5);

        let (_manifest, jsonl, transcript) = assert_zip_contains_no_secrets(
            &output_path,
            &["HomeWifi", "SecretWifiPassword123", &masked_ciphertext_hex],
        );
        assert!(
            !jsonl.contains(&masked_ciphertext_hex),
            "masked ciphertext leaked in capture.jsonl:\n{jsonl}"
        );
        assert!(transcript.contains("[ws text]"));
        assert!(transcript.contains("G1 X10 Y20 S500 F1200"));
        assert!(transcript.contains("<Idle|MPos:0,0,0>"));
    }
}
