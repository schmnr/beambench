//! ZMTP command client, HTTP multipart upload/photo client, and PUB/SUB telemetry feed.
//!
//! Provenance: Request/reply payloads, HTTP multipart fields, and PUB feed decoding adapted
//! from MIT-licensed PiLight (`src-tauri/src/aliencell.rs`, commit `1aed62f`).

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{AliencellError, AliencellResult};
use crate::protocol::{
    EVENT_REFUSED, Fields, Val, ZmtpSocket, decode, encode, event_codes, md5_hex, read_device_info,
};
use crate::{AliencellDeviceInfo, AliencellMachineState, AliencellNetConfig};

const MAX_HTTP_JSON_BYTES: usize = 1 << 20;
const MAX_HTTP_PHOTO_BYTES: usize = 40 << 20;

static SESSION_UUID_COUNTER: AtomicU64 = AtomicU64::new(1);

fn resolve_addr(host: &str, port: u16) -> AliencellResult<SocketAddr> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err(AliencellError::EmptyHost);
    }
    (trimmed, port)
        .to_socket_addrs()
        .map_err(|source| AliencellError::Resolve {
            host: trimmed.to_string(),
            port,
            source,
        })?
        .next()
        .ok_or_else(|| AliencellError::Resolve {
            host: trimmed.to_string(),
            port,
            source: std::io::Error::new(ErrorKind::AddrNotAvailable, "no resolved address"),
        })
}

fn format_host_header(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') && !(trimmed.starts_with('[') && trimmed.ends_with(']')) {
        format!("[{trimmed}]:{port}")
    } else {
        format!("{trimmed}:{port}")
    }
}

fn generate_session_uuid() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = SESSION_UUID_COUNTER.fetch_add(1, Ordering::Relaxed) as u128;
    let pid = u128::from(std::process::id());
    let mixed = nanos ^ (pid << 64) ^ (seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut b = mixed.to_le_bytes();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let mut hex = String::with_capacity(36);
    for (idx, byte) in b.iter().enumerate() {
        if matches!(idx, 4 | 6 | 8 | 10) {
            hex.push('-');
        }
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// ZMTP 3.1 REQ command client (port 6688) and HTTP/1.1 file/photo client (port 3661).
pub struct AliencellClient {
    host: String,
    config: AliencellNetConfig,
    req: ZmtpSocket,
    /// Set after a request is sent without receiving a valid reply so the next request
    /// opens a fresh socket and never confuses a late reply for the next command.
    stale: bool,
    /// True if the last request went out on the wire and no reply was received.
    unanswered: bool,
    session_uuid: String,
    req_counter: u64,
}

impl AliencellClient {
    /// Connects to an Aliencell controller using the default network ports.
    pub fn connect(host: &str) -> AliencellResult<Self> {
        Self::connect_with_config(host, AliencellNetConfig::default())
    }

    /// Connects to an Aliencell controller with explicit ports and timeouts.
    pub fn connect_with_config(host: &str, config: AliencellNetConfig) -> AliencellResult<Self> {
        let host = host.trim().to_string();
        if host.is_empty() {
            return Err(AliencellError::EmptyHost);
        }
        let req = Self::open_req(&host, config)?;
        Ok(Self {
            host,
            config,
            req,
            stale: false,
            unanswered: false,
            session_uuid: generate_session_uuid(),
            req_counter: 0,
        })
    }

    fn open_req(host: &str, config: AliencellNetConfig) -> AliencellResult<ZmtpSocket> {
        let addr = resolve_addr(host, config.cmd_port)?;
        ZmtpSocket::connect(&addr, "REQ", config.connect_timeout, config.command_timeout)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub const fn config(&self) -> AliencellNetConfig {
        self.config
    }

    pub const fn unanswered(&self) -> bool {
        self.unanswered
    }

    pub fn session_uuid(&self) -> &str {
        &self.session_uuid
    }

    fn next_req_id(&mut self) -> String {
        self.req_counter = self.req_counter.wrapping_add(1);
        let micros = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        format!("{micros:016x}{:x}", self.req_counter % 16)
    }

    /// Sends one named ZMTP request and returns the decoded reply fields.
    pub fn request(
        &mut self,
        name: &str,
        from: &str,
        to: &str,
        mut fields: Vec<(String, Val)>,
    ) -> AliencellResult<Fields> {
        let base = Val::Obj(vec![
            ("d.from_who".to_string(), Val::Str(from.to_string())),
            ("d.to_who".to_string(), Val::Str(to.to_string())),
            ("d.req_id".to_string(), Val::Str(self.next_req_id())),
        ]);
        fields.insert(0, ("d.base".to_string(), base));
        self.unanswered = false;

        if self.stale {
            self.req = Self::open_req(&self.host, self.config)?;
        }
        self.stale = true;
        self.unanswered = true;

        self.req.send_request(&encode(name, &fields))?;
        let frames = self.req.read_message()?;
        let body = frames
            .iter()
            .rev()
            .find(|frame| !frame.is_empty())
            .ok_or_else(|| AliencellError::Protocol(format!("{name}: empty reply message")))?;
        let (_, decoded) = decode(body)
            .ok_or_else(|| AliencellError::Protocol(format!("{name}: unreadable reply payload")))?;
        self.stale = false;
        self.unanswered = false;
        Ok(decoded)
    }

    fn task(&mut self, name: &str, to_ui: bool, fields: Vec<(String, Val)>) -> AliencellResult<()> {
        let uuid = self.session_uuid.clone();
        let target = if to_ui { "UI" } else { uuid.as_str() };
        let reply = self.request(name, &uuid, target, fields)?;
        let base = reply.obj("d.base").unwrap_or_default();
        let code = base.i32("d.err_code").unwrap_or(0);
        let msg = base.str("d.err_msg").unwrap_or_default();
        if code != 0 && !msg.eq_ignore_ascii_case("ok") {
            let detail = if msg.is_empty() {
                String::new()
            } else {
                format!(": {msg}")
            };
            return Err(AliencellError::DeviceRefused {
                command: name.to_string(),
                code,
                detail,
            });
        }
        Ok(())
    }

    /// Queries device identity, firmware version, red-cross offset, and current state.
    pub fn get_all_info(&mut self) -> AliencellResult<AliencellDeviceInfo> {
        let fields = self.request("GetAllInfo", "UI", "UI", Vec::new())?;
        Ok(read_device_info(&fields))
    }

    /// Traces a previously uploaded border G-code file starting at `(start_x, start_y)` mm.
    pub fn walk_border(
        &mut self,
        start_x: f64,
        start_y: f64,
        remote_path: &str,
    ) -> AliencellResult<()> {
        self.task(
            "WalkBorder",
            false,
            vec![
                ("d.start_x".to_string(), Val::F64(start_x)),
                ("d.start_y".to_string(), Val::F64(start_y)),
                ("d.store_type".to_string(), Val::I32(0)),
                ("d.file_path".to_string(), Val::Str(remote_path.to_string())),
                ("d.work_mode".to_string(), Val::I32(1)),
            ],
        )
    }

    /// Arms a previously uploaded `.al` or `.gcode` file; the machine waits for its physical button.
    pub fn exec_file(&mut self, remote_path: &str) -> AliencellResult<()> {
        self.task(
            "ExecFile",
            false,
            vec![
                ("d.path".to_string(), Val::Str(remote_path.to_string())),
                ("d.start_xy_type".to_string(), Val::I32(0)),
                ("d.start_x".to_string(), Val::F64(-1.0)),
                ("d.start_y".to_string(), Val::F64(-1.0)),
                ("d.start_z_type".to_string(), Val::I32(0)),
                ("d.start_z".to_string(), Val::F64(0.0)),
                ("d.engrave_factor".to_string(), Val::F64(1.0)),
                ("d.cut_factor".to_string(), Val::F64(1.0)),
                ("d.ls_used_time".to_string(), Val::I32(0)),
                ("d.ls_clear_time".to_string(), Val::I32(0)),
            ],
        )
    }

    /// Sends `CancelReadyTask` (used to clear an armed task or acknowledge state 5 after button press).
    pub fn cancel_ready_task(&mut self) -> AliencellResult<()> {
        self.task("CancelReadyTask", true, Vec::new())
    }

    /// Requests a bed camera photo capture.
    pub fn take_photo(&mut self) -> AliencellResult<()> {
        self.task("TakePhoto", false, Vec::new())
    }

    /// Uploads raw bytes over HTTP/1.1 multipart POST to `/Gcode/upload` or `/ALFile/upload`.
    pub fn upload(&self, endpoint: &str, filename: &str, data: &[u8]) -> AliencellResult<String> {
        let boundary = format!(
            "----BeamBenchAliencellBoundary{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros()
        );
        let safe_filename = filename.replace(['"', '\r', '\n'], "_");
        let mut body = Vec::with_capacity(data.len().saturating_add(512));
        let push_field = |out: &mut Vec<u8>, name: &str, value: &str| {
            out.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .as_bytes(),
            );
        };
        push_field(&mut body, "TotalSize", &data.len().to_string());
        push_field(&mut body, "Uuid", &self.session_uuid);
        push_field(&mut body, "Offset", "0");
        push_field(&mut body, "Check", "1");
        push_field(&mut body, "S-File-MD5", &md5_hex(data));
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"File\"; filename=\"{safe_filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let (status, resp_body) = http_exchange(
            &self.host,
            self.config.http_port,
            "POST",
            endpoint,
            Some((&format!("multipart/form-data; boundary={boundary}"), &body)),
            self.config.connect_timeout,
            self.config.http_timeout,
            MAX_HTTP_JSON_BYTES,
        )?;
        if !(200..300).contains(&status) {
            let preview = String::from_utf8_lossy(&resp_body);
            return Err(AliencellError::Http {
                status,
                message: format!("upload to {endpoint} failed: {preview}"),
            });
        }
        let parsed: serde_json::Value = serde_json::from_slice(&resp_body)?;
        if parsed.get("success") != Some(&serde_json::Value::Bool(true)) {
            return Err(AliencellError::Http {
                status,
                message: format!("controller rejected upload to {endpoint}: {parsed}"),
            });
        }
        parsed
            .get("data")
            .and_then(|d| d.get("path"))
            .and_then(serde_json::Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                AliencellError::Protocol(format!(
                    "upload response missing data.path field: {parsed}"
                ))
            })
    }

    /// Uploads a G-code file to `/Gcode/upload` and returns the controller's remote file path.
    pub fn upload_gcode(&self, filename: &str, gcode: &[u8]) -> AliencellResult<String> {
        self.upload("/Gcode/upload", filename, gcode)
    }

    /// Uploads an `.al` archive to `/ALFile/upload` and returns the controller's remote file path.
    pub fn upload_al_file(&self, filename: &str, al_bytes: &[u8]) -> AliencellResult<String> {
        self.upload("/ALFile/upload", filename, al_bytes)
    }

    /// Downloads a JPEG bed photo from `/photo/{name}` over HTTP/1.1 GET.
    pub fn photo(&self, name: &str) -> AliencellResult<Vec<u8>> {
        let trimmed = name.trim().trim_start_matches('/');
        if trimmed.is_empty() || trimmed.contains(['\r', '\n', ' ']) {
            return Err(AliencellError::Protocol(
                "invalid Aliencell photo filename".to_string(),
            ));
        }
        let endpoint = format!("/photo/{trimmed}");
        let (status, resp_body) = http_exchange(
            &self.host,
            self.config.http_port,
            "GET",
            &endpoint,
            None,
            self.config.connect_timeout,
            self.config.http_timeout,
            MAX_HTTP_PHOTO_BYTES,
        )?;
        if !(200..300).contains(&status) {
            return Err(AliencellError::Http {
                status,
                message: format!("photo download {endpoint} failed"),
            });
        }
        if !resp_body.starts_with(&[0xff, 0xd8]) {
            return Err(AliencellError::InvalidPhoto);
        }
        Ok(resp_body)
    }
}

/// Decoded telemetry event received from the controller's ZMTP PUB feed (port 6699).
#[derive(Debug, Clone, PartialEq)]
pub enum AliencellFeedEvent {
    Realtime {
        /// Beam X position in machine mm (red-cross offset subtracted).
        beam_x: Option<f64>,
        /// Beam Y position in machine mm (red-cross offset subtracted).
        beam_y: Option<f64>,
        /// Raw red-cross X position reported by the controller.
        raw_x: Option<f64>,
        /// Raw red-cross Y position reported by the controller.
        raw_y: Option<f64>,
        /// Elapsed task execution time in milliseconds (despite the wire field name).
        task_exec_ms: Option<u64>,
    },
    Status {
        raw_state: i32,
        state: AliencellMachineState,
    },
    Events {
        codes: Vec<i32>,
        refused: bool,
    },
    Other {
        name: String,
    },
}

/// ZMTP 3.1 SUB telemetry feed connected to port 6699.
pub struct AliencellFeed {
    sub: ZmtpSocket,
}

impl AliencellFeed {
    /// Connects to the default Aliencell telemetry feed port (6699).
    pub fn connect(host: &str) -> AliencellResult<Self> {
        Self::connect_with_config(host, AliencellNetConfig::default())
    }

    /// Connects to the Aliencell telemetry feed with explicit ports and timeouts.
    pub fn connect_with_config(host: &str, config: AliencellNetConfig) -> AliencellResult<Self> {
        let addr = resolve_addr(host, config.feed_port)?;
        let mut sub =
            ZmtpSocket::connect(&addr, "SUB", config.connect_timeout, config.command_timeout)?;
        sub.subscribe_all()?;
        sub.set_read_timeout(Some(config.feed_poll_timeout));
        Ok(Self { sub })
    }

    pub(crate) fn set_poll_timeout(&self, timeout: Duration) {
        self.sub.set_read_timeout(Some(timeout));
    }

    /// Reads the next raw telemetry message, returning `Ok(None)` when the poll timeout elapses.
    pub fn next_raw(&mut self) -> AliencellResult<Option<(String, Fields)>> {
        match self.sub.read_message() {
            Ok(frames) => Ok(frames.last().and_then(|body| decode(body))),
            Err(AliencellError::Timeout) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Reads and decodes the next structured feed event, subtracting `cross_offset` from position.
    pub fn next_event(
        &mut self,
        cross_offset: (f64, f64),
    ) -> AliencellResult<Option<AliencellFeedEvent>> {
        let Some((name, fields)) = self.next_raw()? else {
            return Ok(None);
        };
        let event = match name.as_str() {
            "RealtimeData" => {
                let (raw_x, raw_y) = fields
                    .obj("d.pos")
                    .map(|pos| (pos.f64("d.x"), pos.f64("d.y")))
                    .unwrap_or((None, None));
                let beam_x = raw_x.map(|x| x - cross_offset.0);
                let beam_y = raw_y.map(|y| y - cross_offset.1);
                let task_exec_ms = fields.i64("d.task_exec_seconds").map(|ms| ms.max(0) as u64);
                AliencellFeedEvent::Realtime {
                    beam_x,
                    beam_y,
                    raw_x,
                    raw_y,
                    task_exec_ms,
                }
            }
            "Status" => {
                if let Some(raw_state) = fields.i32("d.state") {
                    AliencellFeedEvent::Status {
                        raw_state,
                        state: AliencellMachineState::from_raw(raw_state),
                    }
                } else {
                    AliencellFeedEvent::Other { name }
                }
            }
            "Events" => {
                let codes = event_codes(&fields);
                let refused = codes.contains(&EVENT_REFUSED);
                AliencellFeedEvent::Events { codes, refused }
            }
            _ => AliencellFeedEvent::Other { name },
        };
        Ok(Some(event))
    }
}

#[allow(clippy::too_many_arguments)]
fn http_exchange(
    host: &str,
    port: u16,
    method: &str,
    endpoint: &str,
    body: Option<(&str, &[u8])>,
    connect_timeout: Duration,
    io_timeout: Duration,
    max_body_bytes: usize,
) -> AliencellResult<(u16, Vec<u8>)> {
    let addr = resolve_addr(host, port)?;
    let mut stream = TcpStream::connect_timeout(&addr, connect_timeout).map_err(|source| {
        AliencellError::Connect {
            host: host.to_string(),
            port,
            source,
        }
    })?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(io_timeout));
    let _ = stream.set_write_timeout(Some(io_timeout));

    let host_header = format_host_header(host, port);
    let mut header =
        format!("{method} {endpoint} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n");
    if let Some((content_type, payload)) = body {
        header.push_str(&format!(
            "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    header.push_str("\r\n");

    stream.write_all(header.as_bytes())?;
    if let Some((_, payload)) = body {
        stream.write_all(payload)?;
    }
    stream.flush()?;

    let mut raw = Vec::new();
    let max_total = max_body_bytes.saturating_add(64 * 1024);
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if raw.len().saturating_add(n) > max_total {
                    return Err(AliencellError::Protocol(format!(
                        "HTTP response exceeded safety limit ({max_body_bytes} bytes)"
                    )));
                }
                raw.extend_from_slice(&buf[..n]);
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                return Err(AliencellError::Timeout);
            }
            Err(err) => return Err(AliencellError::Io(err)),
        }
    }

    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| AliencellError::Protocol("malformed HTTP response headers".to_string()))?;
    let head_text = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head_text.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| AliencellError::Protocol("empty HTTP status line".to_string()))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| {
            AliencellError::Protocol(format!("invalid HTTP status line: {status_line}"))
        })?;

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            let val = value.trim().to_ascii_lowercase();
            if key == "content-length" {
                content_length = val.parse::<usize>().ok();
            } else if key == "transfer-encoding" && val.contains("chunked") {
                is_chunked = true;
            }
        }
    }

    let raw_body = raw.get(header_end + 4..).unwrap_or_default();
    let decoded_body = if is_chunked {
        decode_chunked_body(raw_body, max_body_bytes)?
    } else if let Some(len) = content_length {
        if len > max_body_bytes {
            return Err(AliencellError::Protocol(format!(
                "HTTP Content-Length {len} exceeds safety limit ({max_body_bytes} bytes)"
            )));
        }
        raw_body
            .get(..len)
            .ok_or_else(|| AliencellError::Protocol("truncated HTTP response body".to_string()))?
            .to_vec()
    } else {
        if raw_body.len() > max_body_bytes {
            return Err(AliencellError::Protocol(format!(
                "HTTP response body exceeds safety limit ({max_body_bytes} bytes)"
            )));
        }
        raw_body.to_vec()
    };

    Ok((status, decoded_body))
}

fn decode_chunked_body(raw: &[u8], max_bytes: usize) -> AliencellResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    loop {
        let rest = raw.get(cursor..).unwrap_or_default();
        let line_end = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| AliencellError::Protocol("malformed HTTP chunk header".to_string()))?;
        let size_line = String::from_utf8_lossy(&rest[..line_end]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(size_hex, 16).map_err(|_| {
            AliencellError::Protocol(format!("invalid HTTP chunk size: {size_hex}"))
        })?;
        cursor = cursor.saturating_add(line_end + 2);
        if chunk_len == 0 {
            break;
        }
        let chunk_end = cursor
            .checked_add(chunk_len)
            .ok_or_else(|| AliencellError::Protocol("HTTP chunk size overflow".to_string()))?;
        let chunk = raw
            .get(cursor..chunk_end)
            .ok_or_else(|| AliencellError::Protocol("truncated HTTP chunk body".to_string()))?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AliencellError::Protocol(
                "chunked HTTP response exceeded safety limit".to_string(),
            ));
        }
        out.extend_from_slice(chunk);
        cursor = chunk_end.saturating_add(2);
    }
    Ok(out)
}
