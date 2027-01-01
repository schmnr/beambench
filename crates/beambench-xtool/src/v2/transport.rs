//! xTool V2 dual-TLS-WebSocket transport client (port 28900).
//!
//! Portions adapted from MIT-licensed PiLight (`crates/xtool/src/v2.rs` and
//! `src-tauri/src/session/xtool_v2/{mod,pairing,measure,camera,photos,events,jobs}.rs`,
//! commit `1aed62f`).
//! Copyright (c) 2026 PiLight Developers.
//!
//! Connects to the controller over TLS WebSocket (`function=instruction` plus `function=file_stream`
//! sharing the same UUID connection id). Self-signed device certificates are accepted on LAN and
//! USB-NIC connections.

use std::collections::VecDeque;
use std::io::{self, Read, Seek, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use serde_json::{Value, json};
use uuid::Uuid;

use super::framing::{
    BEAT, BEAT_ANSWER, T_BEAT, T_FILE, T_JSON, encode_file_data_reply, encode_file_request,
    is_file_frame_type, md5_hex, md5_of_reader, parse_file_data_header, parse_file_request,
    parse_frame_verified, try_frame,
};
use super::types::{
    GsEventTranslator, P3_APPROACH_MARGIN, P3_BED_FOCUS_V, P3_MOST_BELOW, V2CameraKind,
    V2CameraSnapshot, V2DeviceEvent, V2DeviceState, V2Dialect, V2Error, V2FileSocketMode,
    V2FrameTarget, V2GsCameraGrid, V2MachineInfo, V2MeasureRequest, V2MeasureResult, V2P2sGrid,
    V2PairedCredentials, V2ProcessAction, V2StopOptions, V2StopReport, V2UploadTarget, V2WorkMode,
    X1_DEFAULT_BED_FOCUS_V, bed_focus_from_calibration, material_height, p3_focus_lift,
    p3_height_for_lift, parse_gs_camera_grid, parse_p2s_grid, parse_x1_events,
};

/// Guest credentials sent in the clear for initial `/v1/user/parity` (base64 of `"makeblock-xtool"`).
const GUEST_USER_KEY: &str = "bWFrZWJsb2NrLXh0b29s";
const GUEST_USER_ID: &str = "mk-guest";

/// Transaction ID conventionally used for keep-alive pings.
const PING_TID: u32 = 65_510;

/// Packet sizes requested in `/v1/filetransfer/upload` and `/v1/filetransfer/download`.
const PACKET_PER_TRANSFER: u32 = 65_536;
const PACKET_KEPT_SOCKET: u32 = 1_048_576;

/// Defensive bounds against malformed or hostile peer frames.
const MAX_HANDSHAKE_BYTES: usize = 64 * 1024;
const MAX_WS_PAYLOAD_BYTES: usize = 32 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: usize = 64 * 1024 * 1024;
const MAX_SERVE_CHUNK_BYTES: usize = 4 * 1024 * 1024;
const MAX_HELD_EVENTS: usize = 200;

/// Maximum blocking socket read / poll slice so out-of-band Emergency Stop aborts within <= 200 ms.
const POLL_SLICE: Duration = Duration::from_millis(100);

/// A seekable reader used for streaming large job files (such as `.xf` relief jobs) without
/// loading the entire file into memory.
pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Pragmatic v1 certificate verifier accepting self-signed device certificates on LAN/USB-NIC
/// xTool V2 connections.
#[derive(Debug)]
pub(super) struct AcceptDeviceSelfSignedCert;

impl rustls::client::danger::ServerCertVerifier for AcceptDeviceSelfSignedCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        use rustls::SignatureScheme::*;
        vec![
            RSA_PKCS1_SHA256,
            RSA_PKCS1_SHA384,
            RSA_PKCS1_SHA512,
            RSA_PKCS1_SHA1,
            ECDSA_NISTP256_SHA256,
            ECDSA_NISTP384_SHA384,
            ED25519,
            RSA_PSS_SHA256,
            RSA_PSS_SHA384,
            RSA_PSS_SHA512,
        ]
    }
}

type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_response_to(v: &Value, tid: u32) -> bool {
    v.get("type").and_then(Value::as_str) == Some("response")
        && v.get("transactionId").and_then(Value::as_u64) == Some(u64::from(tid))
}

/// Returns `Some(session_token)` if `v` indicates authorization succeeded (empty string for
/// devices such as F2 Ultra UV over USB that authorize immediately with no session token).
fn extract_session_token(v: &Value) -> Option<String> {
    if v.get("code").and_then(Value::as_i64) == Some(0)
        && v.get("data")
            .and_then(Value::as_object)
            .is_some_and(|obj| obj.is_empty())
        && v.get("message")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("auth success"))
    {
        return Some(String::new());
    }
    if v.pointer("/data/authState").and_then(Value::as_str) != Some("TOKEN_AUTHORIZED") {
        return None;
    }
    Some(
        v.pointer("/data/sessionToken")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    )
}

/// Low-level TLS WebSocket connection carrying xTool V2 binary frames.
struct WsConn {
    tls: TlsStream,
    rx: Vec<u8>,
    frag_buf: Vec<u8>,
}

impl WsConn {
    fn connect(host: &str, port: u16, function: &str, conn_id: &str) -> Result<Self, V2Error> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| V2Error::Tls(format!("TLS protocol setup: {e}")))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptDeviceSelfSignedCert))
            .with_no_client_auth();
        let server_name = ServerName::try_from(host.to_string())
            .map_err(|_| V2Error::Tls(format!("invalid TLS host name: {host}")))?;
        let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
            .map_err(|e| V2Error::Tls(format!("TLS client init: {e}")))?;

        let addr = (host, port).to_socket_addrs()?.next().ok_or_else(|| {
            V2Error::Io(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                format!("could not resolve {host}:{port}"),
            ))
        })?;
        let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        let _ = sock.set_nodelay(true);
        let _ = sock.set_read_timeout(Some(POLL_SLICE));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(10)));

        let mut ws = Self {
            tls: rustls::StreamOwned::new(conn, sock),
            rx: Vec::new(),
            frag_buf: Vec::new(),
        };
        ws.handshake(host, port, function, conn_id)?;
        Ok(ws)
    }

    fn handshake(
        &mut self,
        host: &str,
        port: u16,
        function: &str,
        conn_id: &str,
    ) -> Result<(), V2Error> {
        let key_bytes = *Uuid::new_v4().as_bytes();
        let ws_key = BASE64_STANDARD.encode(key_bytes);
        let req = format!(
            "GET /websocket?id={conn_id}&function={function} HTTP/1.1\r\n\
             Host: {host}:{port}\r\n\
             Connection: Upgrade\r\n\
             Upgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: {ws_key}\r\n\r\n"
        );
        self.tls.write_all(req.as_bytes())?;
        self.tls.flush()?;

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut head = Vec::new();
        let mut tmp = [0u8; 1024];
        let split = loop {
            if let Some(pos) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if Instant::now() > deadline {
                return Err(V2Error::Handshake("WebSocket handshake timed out".into()));
            }
            match self.tls.read(&mut tmp) {
                Ok(0) => {
                    return Err(V2Error::Handshake(
                        "connection closed during WebSocket handshake".into(),
                    ));
                }
                Ok(n) => {
                    if head.len().saturating_add(n) > MAX_HANDSHAKE_BYTES {
                        return Err(V2Error::Handshake(
                            "HTTP handshake response exceeded 64 KiB limit".into(),
                        ));
                    }
                    head.extend_from_slice(&tmp[..n]);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(V2Error::Io(e)),
            }
        };

        let header_text = String::from_utf8_lossy(&head[..split]);
        let status_line = header_text.lines().next().unwrap_or("");
        if !status_line.starts_with("HTTP/1.1 101") {
            return Err(V2Error::Handshake(format!(
                "unexpected upgrade status: {status_line}"
            )));
        }
        self.rx.extend_from_slice(&head[split + 4..]);
        Ok(())
    }

    fn send(&mut self, type_byte: u8, body: &[u8]) -> Result<(), V2Error> {
        let encoded = try_frame(type_byte, body)?;
        self.send_ws(0x82, &encoded)
    }

    fn send_ws(&mut self, head: u8, payload: &[u8]) -> Result<(), V2Error> {
        let n = payload.len();
        let mut msg = Vec::with_capacity(14 + n);
        msg.push(head);
        if n < 126 {
            msg.push(0x80 | (n as u8));
        } else if n < 65_536 {
            msg.push(0x80 | 126);
            msg.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            msg.push(0x80 | 127);
            msg.extend_from_slice(&(n as u64).to_be_bytes());
        }
        let mask_uuid = Uuid::new_v4();
        let mask_raw = mask_uuid.as_bytes();
        let mask = [mask_raw[0], mask_raw[1], mask_raw[2], mask_raw[3]];
        msg.extend_from_slice(&mask);
        msg.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.tls.write_all(&msg)?;
        self.tls.flush()?;
        Ok(())
    }

    fn recv(&mut self, wait: Duration) -> Result<Option<(u8, Vec<u8>)>, V2Error> {
        self.recv_cancellable(wait, None)
    }

    fn recv_cancellable(
        &mut self,
        wait: Duration,
        stop_flag: Option<&AtomicBool>,
    ) -> Result<Option<(u8, Vec<u8>)>, V2Error> {
        let deadline = Instant::now() + wait;
        loop {
            if stop_flag.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(V2Error::Cancelled);
            }
            if let Some(frame) = self.take_ws_frame()? {
                return Ok(Some(frame));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            let mut tmp = [0u8; 8192];
            match self.tls.read(&mut tmp) {
                Ok(0) => {
                    return Err(V2Error::Closed("connection closed by controller".into()));
                }
                Ok(n) => self.rx.extend_from_slice(&tmp[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    if wait.is_zero() {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(V2Error::Io(e)),
            }
        }
    }

    fn take_ws_frame(&mut self) -> Result<Option<(u8, Vec<u8>)>, V2Error> {
        loop {
            if self.rx.len() < 2 {
                return Ok(None);
            }
            let fin = (self.rx[0] & 0x80) != 0;
            let op = self.rx[0] & 0x0F;
            let masked = (self.rx[1] & 0x80) != 0;
            let len_indicator = self.rx[1] & 0x7F;
            let (payload_len, header_len) = match len_indicator {
                0..=125 => (usize::from(len_indicator), 2usize),
                126 => {
                    if self.rx.len() < 4 {
                        return Ok(None);
                    }
                    (usize::from(u16::from_be_bytes([self.rx[2], self.rx[3]])), 4)
                }
                _ => {
                    if self.rx.len() < 10 {
                        return Ok(None);
                    }
                    let raw_len = u64::from_be_bytes([
                        self.rx[2], self.rx[3], self.rx[4], self.rx[5], self.rx[6], self.rx[7],
                        self.rx[8], self.rx[9],
                    ]);
                    let len = usize::try_from(raw_len).map_err(|_| {
                        V2Error::Protocol(format!("WebSocket frame length overflow: {raw_len}"))
                    })?;
                    (len, 10)
                }
            };
            if payload_len > MAX_WS_PAYLOAD_BYTES {
                return Err(V2Error::Protocol(format!(
                    "WebSocket payload length {payload_len} exceeds {MAX_WS_PAYLOAD_BYTES} byte cap"
                )));
            }
            let mask_len = if masked { 4 } else { 0 };
            let total_len = header_len
                .checked_add(mask_len)
                .and_then(|v| v.checked_add(payload_len))
                .ok_or_else(|| V2Error::Protocol("WebSocket frame size overflow".into()))?;
            if self.rx.len() < total_len {
                return Ok(None);
            }

            let mask = if masked {
                [
                    self.rx[header_len],
                    self.rx[header_len + 1],
                    self.rx[header_len + 2],
                    self.rx[header_len + 3],
                ]
            } else {
                [0u8; 4]
            };
            let data_start = header_len + mask_len;
            let mut payload = self.rx[data_start..total_len].to_vec();
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }
            self.rx.drain(..total_len);

            match op {
                0x8 => {
                    return Err(V2Error::Closed("controller sent WebSocket close".into()));
                }
                0x9 => {
                    // RFC 6455 §5.5.3: reply to server ping with matching pong payload.
                    self.send_ws(0x8A, &payload)?;
                    continue;
                }
                0xA => continue, // pong
                0x0..=0x2 => {
                    if !fin {
                        if self.frag_buf.len().saturating_add(payload.len()) > MAX_WS_PAYLOAD_BYTES
                        {
                            self.frag_buf.clear();
                            return Err(V2Error::Protocol(
                                "fragmented WebSocket message exceeded limit".into(),
                            ));
                        }
                        self.frag_buf.extend_from_slice(&payload);
                        continue;
                    }
                    let full_payload = if self.frag_buf.is_empty() {
                        payload
                    } else {
                        if self.frag_buf.len().saturating_add(payload.len()) > MAX_WS_PAYLOAD_BYTES
                        {
                            self.frag_buf.clear();
                            return Err(V2Error::Protocol(
                                "fragmented WebSocket message exceeded limit".into(),
                            ));
                        }
                        self.frag_buf.extend_from_slice(&payload);
                        std::mem::take(&mut self.frag_buf)
                    };
                    if full_payload.len() >= 2
                        && full_payload[0] == super::framing::MAGIC_0
                        && full_payload[1] == super::framing::MAGIC_1
                        && let Some((ty, body, _)) = parse_frame_verified(&full_payload)?
                    {
                        return Ok(Some((ty, body)));
                    }
                    // Non-xTool WebSocket payload; ignore and continue reading.
                }
                _ => continue,
            }
        }
    }
}

/// High-level client for an xTool V2 controller over TLS WebSocket (port 28900).
pub struct V2Client {
    host: String,
    port: u16,
    conn_id: String,
    channel: u8,
    ws: WsConn,
    session_token: String,
    pairing_token: String,
    paired: bool,
    dialect: V2Dialect,
    tid: u32,
    held: VecDeque<Value>,
    kept_fs: Option<WsConn>,
    file_socket_mode: V2FileSocketMode,
    gs_translator: GsEventTranslator,
    gs_rejection: Option<Instant>,
    last_state: V2DeviceState,
    x1_bed_focus_v: Option<f64>,
    camera_settle_delay: Duration,
    stop_requested: Arc<AtomicBool>,
}

impl V2Client {
    /// Open an unauthenticated instruction socket to `(host, port)`.
    pub fn connect_raw(host: &str, port: u16, client_id: Option<&str>) -> Result<Self, V2Error> {
        let conn_id = client_id
            .filter(|id| !id.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let ws = WsConn::connect(host, port, "instruction", &conn_id)?;
        Ok(Self {
            host: host.to_string(),
            port,
            conn_id,
            channel: 0,
            ws,
            session_token: String::new(),
            pairing_token: String::new(),
            paired: false,
            dialect: V2Dialect::X1,
            tid: 1,
            held: VecDeque::new(),
            kept_fs: None,
            file_socket_mode: V2FileSocketMode::PerTransfer,
            gs_translator: GsEventTranslator::new(),
            gs_rejection: None,
            last_state: V2DeviceState::default(),
            x1_bed_focus_v: None,
            camera_settle_delay: Duration::from_millis(1500),
            stop_requested: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Connect to `(host, port)`, verify liveness with `ping`, authenticate with saved or guest
    /// credentials, detect dialect (`Gs` vs `X1`), enable persistent `file_stream` automatically
    /// on P2/P2S models, and fetch machine identity and initial status.
    ///
    /// Returns [`V2Error::PairingRequired`] when the machine demands a physical button press.
    pub fn connect_and_identify(
        host: &str,
        port: u16,
        credentials: Option<&V2PairedCredentials>,
    ) -> Result<(Self, V2MachineInfo), V2Error> {
        let client_id = credentials.map(|c| c.client_id.as_str());
        let saved_token = credentials.map(|c| c.token.as_str()).unwrap_or("");
        let mut client = Self::connect_raw(host, port, client_id)?;
        client.ping()?;
        client.authenticate_non_blocking(saved_token)?;
        let info = client.identify_after_auth()?;
        Ok((client, info))
    }

    /// Connect and initiate physical button-press pairing, waiting cleanly (and cancellably via
    /// `cancel_flag`) for the controller to return a long-lived pairing token.
    ///
    /// Returns the authenticated live [`V2Client`], the [`V2PairedCredentials`] to persist, and
    /// the identified [`V2MachineInfo`].
    pub fn request_pairing(
        host: &str,
        port: u16,
        timeout: Duration,
        cancel_flag: &AtomicBool,
    ) -> Result<(Self, V2PairedCredentials, V2MachineInfo), V2Error> {
        Self::request_pairing_with_callback(host, port, timeout, cancel_flag, |_| {})
    }

    /// Variant of [`Self::request_pairing`] that invokes `on_wait` once the device asks for a
    /// physical button press.
    pub fn request_pairing_with_callback(
        host: &str,
        port: u16,
        timeout: Duration,
        cancel_flag: &AtomicBool,
        on_wait: impl Fn(&str),
    ) -> Result<(Self, V2PairedCredentials, V2MachineInfo), V2Error> {
        let mut client = Self::connect_raw(host, port, None)?;
        client.ping()?;
        let token = client.pair_with_button("", timeout, cancel_flag, on_wait)?;
        let info = client.identify_after_auth()?;
        let creds = V2PairedCredentials {
            client_id: client.conn_id.clone(),
            token,
            device_sn: info.device_sn.clone(),
            device_model: info.device_model.clone(),
        };
        Ok((client, creds, info))
    }

    /// Override the exposure settle delay used on X1 camera captures (default 1500 ms).
    pub fn set_camera_settle_delay(&mut self, delay: Duration) {
        self.camera_settle_delay = delay;
    }

    /// Return a clone of the shared stop flag checked by all blocking operations so an
    /// out-of-band Emergency Stop can abort an in-flight measure, capture, or upload promptly.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop_requested)
    }

    /// Request immediate cooperative cancellation of any in-flight blocking operation.
    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::Release);
    }

    /// Clear a previously requested stop flag so subsequent operations may proceed.
    pub fn reset_stop_requested(&self) {
        self.stop_requested.store(false, Ordering::Release);
    }

    /// Returns `true` if an out-of-band stop has been requested.
    pub fn is_stop_requested(&self) -> bool {
        self.stop_requested.load(Ordering::Acquire)
    }

    fn check_stop_requested(&self) -> Result<(), V2Error> {
        if self.stop_requested.load(Ordering::Acquire) {
            Err(V2Error::Cancelled)
        } else {
            Ok(())
        }
    }

    fn sleep_cancellable(&self, duration: Duration) -> Result<(), V2Error> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            self.check_stop_requested()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        }
        self.check_stop_requested()
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn client_id(&self) -> &str {
        &self.conn_id
    }

    pub fn dialect(&self) -> V2Dialect {
        self.dialect
    }

    pub fn is_paired(&self) -> bool {
        self.paired
    }

    pub fn session_token(&self) -> &str {
        &self.session_token
    }

    pub fn pairing_token(&self) -> &str {
        &self.pairing_token
    }

    pub fn file_socket_mode(&self) -> V2FileSocketMode {
        self.file_socket_mode
    }

    pub fn last_state(&self) -> &V2DeviceState {
        &self.last_state
    }

    /// Open the `file_stream` socket now and keep it open between transfers (required on P2/P2S).
    pub fn keep_file_socket(&mut self) -> Result<(), V2Error> {
        self.file_socket_mode = V2FileSocketMode::Kept;
        if self.kept_fs.is_none() {
            self.kept_fs = Some(self.open_file_socket()?);
        }
        Ok(())
    }

    fn require_paired(&self) -> Result<(), V2Error> {
        if self.paired {
            Ok(())
        } else {
            Err(V2Error::NotPaired)
        }
    }

    fn next_tid(&mut self) -> u32 {
        let t = self.tid;
        self.tid = self.tid.wrapping_add(1).max(1);
        t
    }

    fn next_channel(&mut self) -> u8 {
        self.channel = self.channel % 250 + 1;
        self.channel
    }

    fn packet_size(&self) -> u32 {
        match self.file_socket_mode {
            V2FileSocketMode::PerTransfer => PACKET_PER_TRANSFER,
            V2FileSocketMode::Kept => PACKET_KEPT_SOCKET,
        }
    }

    fn take_file_socket(&mut self) -> Result<WsConn, V2Error> {
        match self.kept_fs.take() {
            Some(fs) => Ok(fs),
            None => self.open_file_socket(),
        }
    }

    fn return_file_socket(&mut self, fs: WsConn, ok: bool) {
        if self.file_socket_mode == V2FileSocketMode::Kept && ok {
            self.kept_fs = Some(fs);
        }
    }

    fn open_file_socket(&mut self) -> Result<WsConn, V2Error> {
        self.check_stop_requested()?;
        let mut fs = WsConn::connect(&self.host, self.port, "file_stream", &self.conn_id)?;
        fs.send(T_BEAT, &[BEAT])?;
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            self.check_stop_requested()?;
            if matches!(
                fs.recv_cancellable(POLL_SLICE, Some(&self.stop_requested))?,
                Some((ty, body)) if is_file_frame_type(ty) && body.as_slice() == [BEAT_ANSWER]
            ) {
                break;
            }
        }
        Ok(fs)
    }

    fn reject_gs_upload(&mut self) {
        self.held.retain(|event| !Self::is_gs_ready(event));
        self.gs_rejection = Some(Instant::now());
    }

    fn awaiting_stale_ready(&self) -> bool {
        self.gs_rejection
            .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
    }

    fn is_gs_ready(raw: &Value) -> bool {
        GsEventTranslator::new().translate(raw).iter().any(|event| {
            matches!(event, V2DeviceEvent::StateChanged(state) if state.mode == V2WorkMode::WorkReady)
        })
    }

    fn hold_event(&mut self, v: Value) {
        if self.awaiting_stale_ready() && Self::is_gs_ready(&v) {
            return;
        }
        if v.get("type").and_then(Value::as_str) != Some("response") {
            if self.held.len() >= MAX_HELD_EVENTS {
                self.held.pop_front();
            }
            self.held.push_back(v);
        }
    }

    fn send_request_params(
        &mut self,
        method: &str,
        url: &str,
        params: Value,
        data: Value,
        tid: u32,
    ) -> Result<(), V2Error> {
        let mut req = json!({
            "data": data,
            "method": method,
            "params": params,
            "timestamp": now_ms(),
            "transactionId": tid,
            "type": "request",
            "url": url,
        });
        if !self.session_token.is_empty() {
            req["sessionToken"] = json!(self.session_token);
        }
        let body = serde_json::to_vec(&req)?;
        self.ws.send(T_JSON, &body)
    }

    fn send_request(
        &mut self,
        method: &str,
        url: &str,
        data: Value,
        tid: u32,
    ) -> Result<(), V2Error> {
        self.send_request_params(method, url, json!({}), data, tid)
    }

    fn wait_response(&mut self, tid: u32, wait: Duration) -> Result<Option<Value>, V2Error> {
        self.wait_response_inner(tid, wait, true)
    }

    fn wait_response_uncancellable(
        &mut self,
        tid: u32,
        wait: Duration,
    ) -> Result<Option<Value>, V2Error> {
        self.wait_response_inner(tid, wait, false)
    }

    fn wait_response_inner(
        &mut self,
        tid: u32,
        wait: Duration,
        cancellable: bool,
    ) -> Result<Option<Value>, V2Error> {
        let deadline = Instant::now() + wait;
        let mut last_ping = Instant::now();
        while Instant::now() < deadline {
            if cancellable {
                self.check_stop_requested()?;
            }
            if last_ping.elapsed() > Duration::from_secs(3) && tid != PING_TID {
                let _ = self.keepalive();
                last_ping = Instant::now();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let slice = remaining.min(POLL_SLICE);
            let stop_flag = cancellable.then_some(self.stop_requested.as_ref());
            if let Some((_, bytes)) = self.ws.recv_cancellable(slice, stop_flag)? {
                let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                if is_response_to(&v, tid) {
                    return Ok(Some(v));
                }
                self.hold_event(v);
            }
        }
        Ok(None)
    }

    /// Send a raw JSON request on the instruction socket and wait up to 8 seconds for its reply.
    pub fn request(&mut self, method: &str, url: &str, data: Value) -> Result<Value, V2Error> {
        self.check_stop_requested()?;
        let tid = self.next_tid();
        self.send_request(method, url, data, tid)?;
        self.wait_response(tid, Duration::from_secs(8))?
            .ok_or_else(|| V2Error::Timeout {
                operation: format!("{method} {url}"),
            })
    }

    fn request_ok(&mut self, method: &str, url: &str, data: Value) -> Result<Value, V2Error> {
        let v = self.request(method, url, data)?;
        check_code(url, &v)?;
        Ok(v)
    }

    fn request_ok_params(
        &mut self,
        method: &str,
        url: &str,
        params: Value,
        data: Value,
        wait: Duration,
    ) -> Result<Value, V2Error> {
        self.check_stop_requested()?;
        let tid = self.next_tid();
        self.send_request_params(method, url, params, data, tid)?;
        let v = self
            .wait_response(tid, wait)?
            .ok_or_else(|| V2Error::Timeout {
                operation: format!("{method} {url}"),
            })?;
        check_code(url, &v)?;
        Ok(v)
    }

    fn request_ok_params_uncancellable(
        &mut self,
        method: &str,
        url: &str,
        params: Value,
        data: Value,
        wait: Duration,
    ) -> Result<Value, V2Error> {
        let tid = self.next_tid();
        self.send_request_params(method, url, params, data, tid)?;
        let v = self
            .wait_response_uncancellable(tid, wait)?
            .ok_or_else(|| V2Error::Timeout {
                operation: format!("{method} {url}"),
            })?;
        check_code(url, &v)?;
        Ok(v)
    }

    /// Send the request that arms or starts an uploaded file. If its answer never
    /// arrives, the machine may have acted on it anyway, so stop the machine
    /// before reporting the error.
    fn request_arm(
        &mut self,
        method: &str,
        url: &str,
        params: Value,
        data: Value,
        framing: bool,
    ) -> Result<Value, V2Error> {
        // A fresh arm can send its own ready event before the response.
        self.gs_rejection = None;
        self.check_stop_requested()?;
        let tid = self.next_tid();
        let answer = self
            .send_request_params(method, url, params, data, tid)
            .and_then(|()| self.wait_response(tid, Duration::from_secs(10)))
            .and_then(|v| {
                v.ok_or_else(|| V2Error::Timeout {
                    operation: format!("{method} {url}"),
                })
            });
        match answer {
            Ok(v) => {
                let result = check_code(url, &v);
                if self.dialect == V2Dialect::Gs && result.is_err() {
                    self.reject_gs_upload();
                }
                result?;
                Ok(v)
            }
            Err(error) => {
                // Treat the machine as armed so Stop needs proof that it is idle.
                self.last_state = match self.dialect {
                    // These frames can start by themselves; jobs wait for the button.
                    V2Dialect::Gs if framing => {
                        V2DeviceState::from_gs_cur_mode("Work", "working", "frame")
                    }
                    V2Dialect::Gs => V2DeviceState::from_gs_cur_mode("Work", "workReady", ""),
                    V2Dialect::X1 => V2DeviceState::from_x1_mode("WorkReady", framing),
                };
                self.stop()?;
                Err(error)
            }
        }
    }

    fn send_request_best_effort(
        &mut self,
        method: &str,
        url: &str,
        params: Value,
        data: Value,
        wait: Duration,
    ) -> Result<Option<Value>, V2Error> {
        let tid = self.next_tid();
        self.send_request_params(method, url, params, data, tid)?;
        self.wait_response_uncancellable(tid, wait)
    }

    /// Verify link liveness via `GET /v1/user/ping`.
    pub fn ping(&mut self) -> Result<(), V2Error> {
        let v = self.request("GET", "/v1/user/ping", json!({}))?;
        if v.get("message").and_then(Value::as_str) == Some("pong")
            || v.get("code").and_then(Value::as_i64) == Some(0)
        {
            Ok(())
        } else {
            Err(V2Error::Protocol(format!("unexpected ping reply: {v}")))
        }
    }

    /// Send keep-alive frames on the kept `file_stream` socket (if any) and the instruction socket.
    pub fn keepalive(&mut self) -> Result<(), V2Error> {
        if let Some(fs) = self.kept_fs.as_mut() {
            let mut ok =
                fs.send(T_BEAT, &[BEAT]).is_ok() && fs.recv(Duration::from_millis(5)).is_ok();
            while ok {
                match fs.recv(Duration::ZERO) {
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(_) => ok = false,
                }
            }
            if !ok {
                self.kept_fs = None;
            }
        }
        self.send_request("GET", "/v1/user/ping", json!({}), PING_TID)
    }

    fn beat_both(&mut self, fs: &mut WsConn, last_beat: &mut Instant) {
        if last_beat.elapsed() > Duration::from_secs(3) {
            let _ = fs.send(T_BEAT, &[BEAT]);
            let _ = self.keepalive();
            *last_beat = Instant::now();
        }
    }

    /// Non-blocking authentication check via `/v1/user/parity`.
    /// Returns [`V2Error::PairingRequired`] if a physical button press is needed.
    fn authenticate_non_blocking(&mut self, saved_token: &str) -> Result<(), V2Error> {
        let tid = self.next_tid();
        self.send_request(
            "GET",
            "/v1/user/parity",
            json!({
                "timezone": "UTC",
                "token": saved_token,
                "userID": GUEST_USER_ID,
                "userKey": GUEST_USER_KEY,
            }),
            tid,
        )?;
        let v = self
            .wait_response(tid, Duration::from_secs(8))?
            .ok_or_else(|| V2Error::Timeout {
                operation: "GET /v1/user/parity".into(),
            })?;
        if let Some(sess) = extract_session_token(&v) {
            self.session_token = sess;
            self.paired = true;
            let tok = v
                .pointer("/data/token")
                .and_then(Value::as_str)
                .unwrap_or(saved_token);
            self.pairing_token = tok.to_string();
            return Ok(());
        }
        let msg = v
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("pairing confirmation required")
            .to_string();
        if v.pointer("/data/authState").and_then(Value::as_str) == Some("WAITING_BUTTON_CONFIRM") {
            return Err(V2Error::PairingRequired { message: msg });
        }
        Err(V2Error::PairingRefused {
            code: v.get("code").and_then(Value::as_i64),
            message: msg,
        })
    }

    /// Authenticate with `saved_token` or wait for the physical button press on `/v1/user/auth-status`.
    pub fn pair_with_button(
        &mut self,
        saved_token: &str,
        timeout: Duration,
        cancel_flag: &AtomicBool,
        on_wait: impl Fn(&str),
    ) -> Result<String, V2Error> {
        match self.authenticate_non_blocking(saved_token) {
            Ok(()) => return Ok(self.pairing_token.clone()),
            Err(V2Error::PairingRequired { .. }) => {}
            Err(e) => return Err(e),
        }

        let mut wait_tid = self.next_tid();
        self.send_request("GET", "/v1/user/auth-status", json!({}), wait_tid)?;
        on_wait("Press the confirm button on the laser to pair.");

        let deadline = Instant::now() + timeout;
        let mut last_ping = Instant::now();
        while Instant::now() < deadline {
            if cancel_flag.load(Ordering::Acquire) {
                return Err(V2Error::PairingCancelled);
            }
            if let Some((_, bytes)) = self.ws.recv(Duration::from_millis(200))? {
                let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                if is_response_to(&v, wait_tid) {
                    if let Some(sess) = extract_session_token(&v) {
                        self.session_token = sess;
                        self.paired = true;
                        let tok = v
                            .pointer("/data/token")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        self.pairing_token = tok.clone();
                        return Ok(tok);
                    }
                    wait_tid = self.next_tid();
                    self.send_request("GET", "/v1/user/auth-status", json!({}), wait_tid)?;
                } else {
                    self.hold_event(v);
                }
            }
            if last_ping.elapsed() > Duration::from_secs(3) {
                self.send_request("GET", "/v1/user/ping", json!({}), PING_TID)?;
                last_ping = Instant::now();
            }
        }
        Err(V2Error::PairingTimeout)
    }

    fn identify_after_auth(&mut self) -> Result<V2MachineInfo, V2Error> {
        let raw = self.request("GET", "/v1/device/machineInfo", json!({}))?;
        let code = raw.get("code").and_then(Value::as_i64);
        if code == Some(0) {
            self.dialect = V2Dialect::Gs;
            let data = raw.get("data").unwrap_or(&Value::Null);
            let device_model = extract_first_str(data, &["machineType", "model", "deviceModel"]);
            let device_sn = extract_first_str(data, &["sn", "deviceSn", "serialNumber"]);
            let firmware_version =
                extract_first_str(data, &["firmwareVersion", "version", "fwVersion"]);
            let machine_code = extract_first_str(data, &["machineCode", "code", "modelCode"]);

            // P2 / P2S firmware expects the file_stream socket to be opened at connect and kept alive.
            if device_model
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case("P2") || m.eq_ignore_ascii_case("P2S"))
            {
                let _ = self.keep_file_socket();
            }

            let initial_state = self.query_status()?;
            return Ok(V2MachineInfo {
                host: self.host.clone(),
                port: self.port,
                dialect: V2Dialect::Gs,
                device_model,
                device_sn,
                firmware_version,
                machine_code,
                paired: self.paired,
                initial_state,
                raw_machine_info: Some(raw),
            });
        }

        // An unavailable controller must never become a different machine.
        // Only the legacy endpoint combination identifies an X1.
        if code != Some(404) {
            return Err(V2Error::Protocol(
                "Cannot confirm xTool machine identity".into(),
            ));
        }
        let lid = self.request_ok("GET", "/v1/project/peripheral/lid-status", json!({}))?;
        let lid_open = Some(
            lid.pointer("/data/lidStatus")
                .and_then(Value::as_bool)
                .ok_or_else(|| V2Error::Protocol("Missing X1 lid status".into()))?,
        );
        self.dialect = V2Dialect::X1;
        let mut initial_state = V2DeviceState {
            mode: V2WorkMode::Idle,
            raw_mode: "Idle".into(),
            sub_mode: String::new(),
            desc: String::new(),
            lid_open,
            framing: false,
            busy: false,
        };
        // Drain any immediate state push without blocking long.
        if let Ok(events) = self.next_event(Duration::from_millis(50)) {
            for ev in events {
                if let V2DeviceEvent::StateChanged(s) = ev {
                    initial_state = s;
                }
            }
        }
        if initial_state.lid_open.is_none() {
            initial_state.lid_open = lid_open;
        }
        self.last_state = initial_state.clone();

        Ok(V2MachineInfo {
            host: self.host.clone(),
            port: self.port,
            dialect: V2Dialect::X1,
            device_model: Some("X1".into()),
            device_sn: None,
            firmware_version: None,
            machine_code: None,
            paired: self.paired,
            initial_state,
            raw_machine_info: None,
        })
    }

    /// Re-query machine identity & dialect metadata.
    pub fn query_machine_info(&mut self) -> Result<V2MachineInfo, V2Error> {
        self.require_paired()?;
        self.identify_after_auth()
    }

    /// Query current controller runtime state.
    pub fn query_status(&mut self) -> Result<V2DeviceState, V2Error> {
        self.query_status_inner(true)
    }

    fn query_status_inner(&mut self, cancellable: bool) -> Result<V2DeviceState, V2Error> {
        self.require_paired()?;
        match self.dialect {
            V2Dialect::Gs => {
                let v = if cancellable {
                    self.request_ok("GET", "/v1/device/runtime-infos", json!({}))?
                } else {
                    self.request_ok_params_uncancellable(
                        "GET",
                        "/v1/device/runtime-infos",
                        json!({}),
                        json!({}),
                        Duration::from_secs(8),
                    )?
                };
                let mut state = if let Some(cur) = v.pointer("/data/curMode") {
                    let mode = cur.get("mode").and_then(Value::as_str).unwrap_or("");
                    let sub_mode = cur.get("subMode").and_then(Value::as_str).unwrap_or("");
                    let desc = cur.get("desc").and_then(Value::as_str).unwrap_or("");
                    V2DeviceState::from_gs_cur_mode(mode, sub_mode, desc)
                } else {
                    V2DeviceState::from_gs_cur_mode("", "", "")
                };
                if let Some(lid_closed) = v.pointer("/data/lidClosed").and_then(Value::as_bool) {
                    state.lid_open = Some(!lid_closed);
                }
                self.last_state = state.clone();
                Ok(state)
            }
            V2Dialect::X1 => {
                // Drain any pending X1 push events and check lid status.
                for ev in self.next_event(Duration::from_millis(50))? {
                    if let V2DeviceEvent::StateChanged(s) = ev {
                        self.last_state = s;
                    } else if let V2DeviceEvent::LidChanged { open } = ev {
                        self.last_state.lid_open = Some(open);
                    }
                }
                let lid_res = if cancellable {
                    self.request_ok("GET", "/v1/project/peripheral/lid-status", json!({}))
                } else {
                    self.request_ok_params_uncancellable(
                        "GET",
                        "/v1/project/peripheral/lid-status",
                        json!({}),
                        json!({}),
                        Duration::from_secs(8),
                    )
                };
                if let Ok(lid) = lid_res
                    && let Some(open) = lid.pointer("/data/lidStatus").and_then(Value::as_bool)
                {
                    self.last_state.lid_open = Some(open);
                }
                Ok(self.last_state.clone())
            }
        }
    }

    /// Read the next raw JSON message from the instruction socket (or buffered queue).
    pub fn next_raw_event(&mut self, wait: Duration) -> Result<Option<Value>, V2Error> {
        if let Some(v) = self.held.pop_front() {
            return Ok(Some(v));
        }
        if let Some((_, bytes)) = self.ws.recv(wait)? {
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            return Ok(Some(v));
        }
        Ok(None)
    }

    /// Read and translate the next controller event(s) into normalized [`V2DeviceEvent`] items.
    pub fn next_event(&mut self, wait: Duration) -> Result<Vec<V2DeviceEvent>, V2Error> {
        let Some(raw) = self.next_raw_event(wait)? else {
            return Ok(Vec::new());
        };
        let events = match self.dialect {
            V2Dialect::Gs => {
                // Refused jobs can still send prepared notifications. Do not
                // let them change the translator's state for the next job.
                if self.awaiting_stale_ready() && Self::is_gs_ready(&raw) {
                    return Ok(Vec::new());
                }
                let translated = self.gs_translator.translate(&raw);
                if translated.is_empty() {
                    vec![V2DeviceEvent::Raw(raw)]
                } else {
                    translated
                }
            }
            V2Dialect::X1 => {
                let parsed = parse_x1_events(&raw);
                if parsed.is_empty() {
                    vec![V2DeviceEvent::Raw(raw)]
                } else {
                    parsed
                }
            }
        };
        for ev in &events {
            match ev {
                V2DeviceEvent::StateChanged(s) => {
                    let prev_lid = self.last_state.lid_open;
                    let prev_framing = self.last_state.framing;
                    self.last_state = s.clone();
                    if self.last_state.lid_open.is_none() {
                        self.last_state.lid_open = prev_lid;
                    }
                    if matches!(s.mode, V2WorkMode::Idle | V2WorkMode::WorkDone) {
                        self.last_state.framing = false;
                    } else if prev_framing {
                        self.last_state.framing = true;
                    }
                }
                V2DeviceEvent::LidChanged { open } => {
                    self.last_state.lid_open = Some(*open);
                }
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Cancel | V2ProcessAction::Finish,
                } => {
                    self.last_state.framing = false;
                    self.last_state.busy = false;
                }
                _ => {}
            }
        }
        Ok(events)
    }

    // ------------------------------------------------------------------ file transfer

    /// Upload an in-memory buffer over `file_stream` with MD5 digest and `filetransfer/finish`.
    pub fn upload_bytes(&mut self, data: &[u8], filename: &str) -> Result<(), V2Error> {
        let mut cursor = io::Cursor::new(data);
        self.upload_reader(&mut cursor, filename)
    }

    /// Stream-upload a seekable file over `file_stream` as the controller pulls byte ranges.
    pub fn upload_reader(
        &mut self,
        data: &mut dyn ReadSeek,
        filename: &str,
    ) -> Result<(), V2Error> {
        self.check_stop_requested()?;
        let size_u64 = data.seek(io::SeekFrom::End(0))?;
        let size = usize::try_from(size_u64)
            .map_err(|_| V2Error::Upload(format!("file {filename} exceeds addressable size")))?;
        data.rewind()?;
        let digest = md5_of_reader(data)?;
        let channel = self.next_channel();

        let result = (|| -> Result<(), V2Error> {
            let mut fs = self.take_file_socket()?;
            let packet = self.packet_size();
            let served = self
                .request_ok(
                    "PUT",
                    "/v1/filetransfer/upload",
                    json!({
                        "channel": channel,
                        "digestdata": digest,
                        "digesttype": 1,
                        "filename": filename,
                        "filesize": size,
                        "filetype": 1,
                        "packetsize": packet,
                    }),
                )
                .and_then(|_| self.serve_file(&mut fs, channel, data, size));

            if let Err(e) = served {
                self.return_file_socket(fs, false);
                return Err(e);
            }

            let finish_wait = Duration::from_secs(10 + (size as u64) / 20_000);
            let finished = match self.wait_transfer_finish(&mut fs, channel, finish_wait)? {
                Some(0) => Ok(()),
                Some(code) => Err(V2Error::Upload(format!(
                    "controller rejected uploaded file {filename} (code {code})"
                ))),
                None => self
                    .request_ok(
                        "PUT",
                        "/v1/filetransfer/finish",
                        json!({
                            "channel": channel,
                            "code": 0,
                            "message": "file transfer finish",
                        }),
                    )
                    .map(|_| ()),
            };
            self.return_file_socket(fs, finished.is_ok());
            finished
        })();

        if result.is_err() {
            if self.dialect == V2Dialect::Gs {
                self.reject_gs_upload();
            }
            let cancel_payload = json!({
                "channel": channel,
                "code": -1,
                "message": "file transfer cancel",
            });
            if self.is_stop_requested() {
                let _ = self.send_request_best_effort(
                    "PUT",
                    "/v1/filetransfer/finish",
                    json!({}),
                    cancel_payload,
                    Duration::from_millis(200),
                );
            } else {
                let _ = self.request("PUT", "/v1/filetransfer/finish", cancel_payload);
            }
        }
        result
    }

    fn serve_file(
        &mut self,
        fs: &mut WsConn,
        channel: u8,
        data: &mut dyn ReadSeek,
        size: usize,
    ) -> Result<(), V2Error> {
        let mut deadline = Instant::now() + Duration::from_secs(20);
        let mut served = 0usize;
        let mut last_beat = Instant::now();
        while served < size {
            self.check_stop_requested()?;
            if Instant::now() > deadline {
                return Err(V2Error::Upload(if served == 0 {
                    format!(
                        "controller accepted upload request but never pulled bytes ({size} bytes)"
                    )
                } else {
                    format!("controller stopped pulling file ({served} of {size} bytes sent)")
                }));
            }
            self.beat_both(fs, &mut last_beat);
            let Some((ty, body)) = fs.recv_cancellable(POLL_SLICE, Some(&self.stop_requested))?
            else {
                continue;
            };
            if !is_file_frame_type(ty) {
                continue;
            }
            let Some((req_ch, offset, req_len)) = parse_file_request(&body) else {
                continue;
            };
            if req_ch != channel {
                continue;
            }
            self.check_stop_requested()?;
            let clamped_len = req_len.min(MAX_SERVE_CHUNK_BYTES);
            let start = offset.min(size);
            let end = start.saturating_add(clamped_len).min(size);
            let chunk_len = end - start;
            let mut chunk = vec![0u8; chunk_len];
            data.seek(io::SeekFrom::Start(start as u64))?;
            data.read_exact(&mut chunk)?;
            let reply = encode_file_data_reply(channel, offset as u64, &chunk);
            fs.send(T_FILE, &reply)?;
            served = served.max(end);
            deadline = Instant::now() + Duration::from_secs(20);
        }
        Ok(())
    }

    fn wait_transfer_finish(
        &mut self,
        fs: &mut WsConn,
        channel: u8,
        wait: Duration,
    ) -> Result<Option<i64>, V2Error> {
        self.check_stop_requested()?;
        if let Some(pos) = self.held.iter().position(|v| {
            v.get("url").and_then(Value::as_str) == Some("/v1/filetransfer/finish")
                && v.pointer("/data/channel").and_then(Value::as_u64) == Some(u64::from(channel))
        }) && let Some(v) = self.held.remove(pos)
        {
            return Ok(Some(
                v.pointer("/data/code").and_then(Value::as_i64).unwrap_or(0),
            ));
        }

        let deadline = Instant::now() + wait;
        let mut last_beat = Instant::now();
        while Instant::now() < deadline {
            self.check_stop_requested()?;
            self.beat_both(fs, &mut last_beat);
            let slice = deadline
                .saturating_duration_since(Instant::now())
                .min(POLL_SLICE);
            if let Some((_, bytes)) = self
                .ws
                .recv_cancellable(slice, Some(&self.stop_requested))?
            {
                let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                if v.get("url").and_then(Value::as_str) == Some("/v1/filetransfer/finish")
                    && v.pointer("/data/channel").and_then(Value::as_u64)
                        == Some(u64::from(channel))
                {
                    return Ok(Some(
                        v.pointer("/data/code").and_then(Value::as_i64).unwrap_or(0),
                    ));
                }
                self.hold_event(v);
            }
        }
        Ok(None)
    }

    /// Download a file (calibration JSON or camera JPEG) from the controller over `file_stream`,
    /// verifying its MD5 digest when supplied.
    pub fn download_file(&mut self, filename: &str, filetype: u32) -> Result<Vec<u8>, V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        let channel = self.next_channel();
        let mut fs = self.take_file_socket()?;
        let res = self.download_on(&mut fs, channel, filename, filetype);
        self.return_file_socket(fs, res.is_ok());
        res
    }

    fn download_on(
        &mut self,
        fs: &mut WsConn,
        channel: u8,
        filename: &str,
        filetype: u32,
    ) -> Result<Vec<u8>, V2Error> {
        self.check_stop_requested()?;
        let packet = self.packet_size();
        let v = self.request_ok(
            "PUT",
            "/v1/filetransfer/download",
            json!({
                "channel": channel,
                "digesttype": 1,
                "filename": filename,
                "filetype": filetype,
                "packetsize": packet,
            }),
        )?;
        let size_u64 = v
            .pointer("/data/filesize")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                V2Error::Download(format!("{filename}: controller did not report filesize"))
            })?;
        let size = usize::try_from(size_u64).map_err(|_| {
            V2Error::Download(format!("{filename}: filesize overflow ({size_u64})"))
        })?;
        if size > MAX_DOWNLOAD_BYTES {
            return Err(V2Error::Download(format!(
                "{filename}: filesize {size} exceeds maximum allowed {MAX_DOWNLOAD_BYTES} bytes"
            )));
        }

        let mut data = vec![0u8; size];
        let mut have = vec![false; size];
        let mut got = 0usize;
        let deadline = Instant::now() + Duration::from_secs(20 + (size as u64) / 50_000);
        let mut last_beat = Instant::now();

        while got < size {
            if self.is_stop_requested() {
                let _ = self.send_request_best_effort(
                    "PUT",
                    "/v1/filetransfer/finish",
                    json!({}),
                    json!({"channel": channel, "code": -1, "message": "file transfer cancel"}),
                    Duration::from_millis(200),
                );
                return Err(V2Error::Cancelled);
            }
            let req = encode_file_request(channel, 0, size.min(0x00FF_FFFF) as u32);
            fs.send(T_FILE, &req)?;
            let mut idle = Instant::now();
            while got < size {
                if self.is_stop_requested() {
                    let _ = self.send_request_best_effort(
                        "PUT",
                        "/v1/filetransfer/finish",
                        json!({}),
                        json!({"channel": channel, "code": -1, "message": "file transfer cancel"}),
                        Duration::from_millis(200),
                    );
                    return Err(V2Error::Cancelled);
                }
                self.beat_both(fs, &mut last_beat);
                if Instant::now() > deadline {
                    let _ = self.request(
                        "PUT",
                        "/v1/filetransfer/finish",
                        json!({"channel": channel, "code": -1, "message": "file transfer cancel"}),
                    );
                    return Err(V2Error::Download(format!(
                        "{filename}: controller stopped sending ({got} of {size} bytes)"
                    )));
                }
                match fs.recv_cancellable(POLL_SLICE, Some(&self.stop_requested)) {
                    Ok(Some((ty, body))) if is_file_frame_type(ty) => {
                        if let Some((ch, off, part)) = parse_file_data_header(&body)
                            && ch == channel
                        {
                            let end = off.saturating_add(part.len()).min(size);
                            if off < end {
                                data[off..end].copy_from_slice(&part[..end - off]);
                                for slot in &mut have[off..end] {
                                    if !*slot {
                                        *slot = true;
                                        got += 1;
                                    }
                                }
                            }
                            idle = Instant::now();
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) if idle.elapsed() > Duration::from_secs(2) => break,
                    Ok(None) => {}
                    Err(V2Error::Cancelled) => {
                        let _ = self.send_request_best_effort(
                            "PUT",
                            "/v1/filetransfer/finish",
                            json!({}),
                            json!({"channel": channel, "code": -1, "message": "file transfer cancel"}),
                            Duration::from_millis(200),
                        );
                        return Err(V2Error::Cancelled);
                    }
                    Err(e) => return Err(e),
                }
            }
        }

        let _ = self.request(
            "PUT",
            "/v1/filetransfer/finish",
            json!({"channel": channel, "code": 0, "message": "file transfer finish"}),
        );
        if let Some(expected) = v.pointer("/data/digestdata").and_then(Value::as_str)
            && !expected.is_empty()
        {
            let actual = md5_hex(&data);
            if !expected.eq_ignore_ascii_case(&actual) {
                return Err(V2Error::ChecksumMismatch {
                    filename: filename.to_string(),
                    expected: expected.to_string(),
                    actual,
                });
            }
        }
        Ok(data)
    }

    // ------------------------------------------------------------------ jobs & framing

    /// Upload a compiled job payload and arm it for the controller's physical start button.
    pub fn upload_and_prepare_job(
        &mut self,
        target: &V2UploadTarget,
        payload: &[u8],
    ) -> Result<V2DeviceState, V2Error> {
        let mut cursor = io::Cursor::new(payload);
        self.upload_and_prepare_job_from_reader(target, &mut cursor)
    }

    /// Stream-upload a compiled job from a seekable reader and arm it for the machine's button.
    pub fn upload_and_prepare_job_from_reader(
        &mut self,
        target: &V2UploadTarget,
        payload: &mut dyn ReadSeek,
    ) -> Result<V2DeviceState, V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        self.gs_translator.clear_stop_sent();
        match target {
            V2UploadTarget::X1Zip {
                task_id,
                is_engraving,
                workhead,
                lens_type,
            } => {
                self.request_ok(
                    "POST",
                    "/v1/project/process/object-mode",
                    json!({"mode": "plane"}),
                )?;
                self.request_ok(
                    "POST",
                    "/v1/project/control/busy",
                    json!({"business": "DEVICE_OCCUPY", "enabled": true, "timeout": 60}),
                )?;
                let up = self.upload_reader(payload, "PROCESSING.zip");
                let release_busy = json!({"business": "DEVICE_OCCUPY", "enabled": false});
                if self.is_stop_requested() {
                    let _ = self.send_request_best_effort(
                        "POST",
                        "/v1/project/control/busy",
                        json!({}),
                        release_busy,
                        Duration::from_millis(200),
                    );
                } else {
                    let _ = self.request("POST", "/v1/project/control/busy", release_busy);
                }
                up?;
                self.request_arm(
                    "PUT",
                    "/v1/project/process/parameter",
                    json!({}),
                    json!({
                        "filename": "PROCESSING.zip",
                        "filetype": "ZIP",
                        "graveType": if *is_engraving { "GRAVE" } else { "CUTTING" },
                        "lensType": lens_type,
                        "mode": "MOTOR",
                        "taskID": task_id,
                        "type": "PROCESS",
                        "workhead": workhead,
                    }),
                    false,
                )?;
                self.last_state = V2DeviceState::from_x1_mode("WorkReady", false);
                Ok(self.last_state.clone())
            }
            V2UploadTarget::P3Bgcode {
                task_id,
                estimated_secs,
            } => {
                self.upload_reader(payload, "tmp.bgcode")?;
                let tid36 = &task_id[..task_id.len().min(36)];
                self.request_arm(
                    "PUT",
                    "/v1/processing/upload/config",
                    json!({
                        "taskId": tid36,
                        "optCheck": 0,
                        "mode": "LIFTING_PLATFORM_PROCESS",
                        "fileName": "tmp.bgcode",
                    }),
                    json!({
                        "fileType": "bin",
                        "autoStart": 0,
                        "taskId": tid36,
                        "mode": "LIFTING_PLATFORM_PROCESS",
                        "optCheck": 0,
                    }),
                    false,
                )?;
                let _ = self.request(
                    "POST",
                    "/v1/processing/time",
                    json!({
                        "action": "set",
                        "taskId": tid36,
                        "estimatedTime": (*estimated_secs).max(1),
                    }),
                );
                let state = self
                    .query_status()
                    .unwrap_or_else(|_| V2DeviceState::from_gs_cur_mode("Work", "workReady", ""));
                Ok(state)
            }
            V2UploadTarget::P2sBgcode {
                task_id,
                check_lid_closed,
            } => {
                if *check_lid_closed && self.p2s_lid_closed() == Some(false) {
                    return Err(V2Error::LidBlocked(
                        "close the laser's lid before uploading a P2/P2S job".into(),
                    ));
                }
                self.upload_reader(payload, "tmp.bgcode")?;
                let tid36 = &task_id[..task_id.len().min(36)];
                self.request_arm(
                    "PUT",
                    "/v1/processing/upload/config",
                    json!({"fileName": "tmp.bgcode", "taskId": tid36}),
                    json!({"autoStart": 0, "fileType": "bin", "taskId": tid36}),
                    false,
                )?;
                let state = self
                    .query_status()
                    .unwrap_or_else(|_| V2DeviceState::from_gs_cur_mode("Work", "workReady", ""));
                Ok(state)
            }
            V2UploadTarget::GsXf { task_id } => {
                self.upload_reader(payload, "tmp.xf")?;
                let tid36 = &task_id[..task_id.len().min(36)];
                self.request_arm(
                    "PUT",
                    "/v1/processing/upload/config",
                    json!({"autoStart": 0, "taskId": tid36}),
                    json!({"fileType": "xf", "autoStart": 0, "taskId": tid36}),
                    false,
                )?;
                let state = self
                    .query_status()
                    .unwrap_or_else(|_| V2DeviceState::from_gs_cur_mode("Work", "workReady", ""));
                Ok(state)
            }
        }
    }

    /// Upload and arm/start a frame trace (`border.zip` on X1, `tmpFrame.gcode` on P3 and GS).
    pub fn upload_and_frame(
        &mut self,
        target: &V2FrameTarget,
        payload: &[u8],
    ) -> Result<V2DeviceState, V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        self.gs_translator.clear_stop_sent();
        match target {
            V2FrameTarget::X1Zip { workhead } => {
                self.request_ok(
                    "POST",
                    "/v1/project/process/frame-type",
                    json!({"type": "laserdot"}),
                )?;
                self.upload_bytes(payload, "border.zip")?;
                self.request_arm(
                    "PUT",
                    "/v1/project/process/parameter",
                    json!({}),
                    json!({
                        "taskID": now_ms().to_string(),
                        "filetype": "ZIP",
                        "filename": "border.zip",
                        "mode": "MOTOR",
                        "type": "FRAME",
                        "workhead": workhead,
                        "graveType": "GRAVE",
                    }),
                    true,
                )?;
                self.last_state = V2DeviceState::from_x1_mode("WorkReady", true);
                Ok(self.last_state.clone())
            }
            V2FrameTarget::P3Gcode => {
                self.upload_bytes(payload, "tmpFrame.gcode")?;
                self.request_arm(
                    "PUT",
                    "/v1/processing/upload/config",
                    json!({"mode": "LIFTING_PLATFORM_PROCESS"}),
                    json!({
                        "gcodeType": "frame",
                        "fileType": "txt",
                        "loopPrint": 0,
                        "mode": "LIFTING_PLATFORM_PROCESS",
                    }),
                    true,
                )?;
                self.last_state = V2DeviceState::from_gs_cur_mode("Work", "workReady", "frame");
                Ok(self.last_state.clone())
            }
            V2FrameTarget::GsGcode => {
                self.upload_bytes(payload, "tmpFrame.gcode")?;
                self.request_arm(
                    "PUT",
                    "/v1/processing/upload/config",
                    json!({"loopPrint": "1", "gcodeType": "frame"}),
                    json!({
                        "fileType": "txt",
                        "autoStart": 1,
                        "loopPrint": "1",
                        "gcodeType": "frame",
                    }),
                    true,
                )?;
                self.last_state = V2DeviceState::from_gs_cur_mode("Work", "working", "frame");
                Ok(self.last_state.clone())
            }
        }
    }

    // ------------------------------------------------------------------ pause & real Stop invariant

    /// Pause the active job (`PUT /v1/processing/state {action: pause}` on GS,
    /// `POST /v1/project/device/control {action: PAUSE}` on X1).
    pub fn pause(&mut self) -> Result<(), V2Error> {
        self.require_paired()?;
        match self.dialect {
            V2Dialect::Gs => {
                self.request_ok_params(
                    "PUT",
                    "/v1/processing/state",
                    json!({"action": "pause"}),
                    json!({}),
                    Duration::from_secs(8),
                )?;
                Ok(())
            }
            V2Dialect::X1 => {
                self.request_ok_params(
                    "POST",
                    "/v1/project/device/control",
                    json!({"action": "PAUSE"}),
                    json!({}),
                    Duration::from_secs(8),
                )?;
                Ok(())
            }
        }
    }

    /// Stop any running, paused, armed, or framing operation with retry and confirmed-idle check.
    ///
    /// Returns [`V2Error::StopNotConfirmed`] if the controller fails to acknowledge Stop or still
    /// reports an active/armed state after all retries.
    pub fn stop(&mut self) -> Result<V2StopReport, V2Error> {
        self.stop_with_options(V2StopOptions::default())
    }

    /// Stop with custom retry and idle-confirmation timeouts.
    pub fn stop_with_options(&mut self, opts: V2StopOptions) -> Result<V2StopReport, V2Error> {
        self.require_paired()?;
        // Clear any pending cooperative abort flag now that Stop owns the client and is
        // delivering the confirmed stop command over the uncancellable path.
        self.stop_requested.store(false, Ordering::Release);
        let max_attempts = opts.max_attempts.max(1);
        let was_active = !self.last_state.is_idle();
        // Events from before this stop say nothing about whether it worked.
        for _ in 0..MAX_HELD_EVENTS {
            if !matches!(self.ws.recv(Duration::from_millis(1)), Ok(Some(_))) {
                break;
            }
        }
        self.held.clear();
        self.gs_rejection = None;
        let mut last_err: Option<String> = None;
        let mut saw_stop_event = false;

        for attempt in 1..=max_attempts {
            let send_res = match self.dialect {
                V2Dialect::Gs => {
                    self.gs_translator.mark_stop_sent();
                    self.request_ok_params_uncancellable(
                        "PUT",
                        "/v1/processing/state",
                        json!({"action": "stop"}),
                        json!({}),
                        Duration::from_secs(8),
                    )
                    .map(|_| ())
                }
                V2Dialect::X1 => self
                    .request_ok_params_uncancellable(
                        "POST",
                        "/v1/project/device/control",
                        json!({"action": "CANCEL"}),
                        json!({}),
                        Duration::from_secs(8),
                    )
                    .map(|_| ()),
            };

            if let Err(e) = send_res {
                last_err = Some(e.to_string());
                if attempt < max_attempts {
                    std::thread::sleep(opts.retry_delay);
                }
                continue;
            }

            let per_attempt_wait = opts.confirm_timeout / max_attempts;
            let confirm_deadline =
                Instant::now() + per_attempt_wait.max(Duration::from_millis(300));
            let mut confirmed = false;
            let mut attempt_err: Option<String> = None;

            while Instant::now() < confirm_deadline {
                // Drain any buffered events first, then poll the socket briefly.
                let mut wait = Duration::from_millis(120);
                loop {
                    match self.next_event(wait) {
                        Ok(events) if events.is_empty() => break,
                        Ok(events) => {
                            for ev in events {
                                match ev {
                                    V2DeviceEvent::Process {
                                        action: V2ProcessAction::Cancel | V2ProcessAction::Finish,
                                    } => {
                                        saw_stop_event = true;
                                    }
                                    V2DeviceEvent::StateChanged(s) if s.is_idle() => {
                                        confirmed = true;
                                    }
                                    _ => {}
                                }
                            }
                            if self.held.is_empty() {
                                break;
                            }
                            wait = Duration::ZERO;
                        }
                        Err(e) => {
                            attempt_err = Some(e.to_string());
                            break;
                        }
                    }
                }
                if attempt_err.is_some() {
                    break;
                }

                match self.dialect {
                    V2Dialect::Gs => {
                        // Only the machine's own answer counts, not an event.
                        match self.query_status_inner(false) {
                            Ok(state) => {
                                confirmed = state.is_idle();
                                if confirmed {
                                    break;
                                }
                            }
                            Err(e) => {
                                confirmed = false;
                                attempt_err = Some(e.to_string());
                                break;
                            }
                        }
                    }
                    V2Dialect::X1 => {
                        if confirmed || saw_stop_event {
                            // X1 reports `cancel` + `finish` + `Idle`. If we saw cancel/finish,
                            // ensure our local state reflects idle once drained.
                            if self.last_state.is_idle() || saw_stop_event {
                                self.last_state.mode = V2WorkMode::Idle;
                                self.last_state.raw_mode = "Idle".into();
                                self.last_state.busy = false;
                                self.last_state.framing = false;
                                confirmed = true;
                                break;
                            }
                        } else if !was_active {
                            // Controller was already idle before stop and acknowledged CANCEL.
                            confirmed = true;
                            break;
                        }
                    }
                }
            }

            if confirmed {
                self.gs_translator.clear_stop_sent();
                return Ok(V2StopReport {
                    attempts: attempt,
                    confirmed_idle: true,
                    saw_stop_event,
                    final_state: self.last_state.clone(),
                });
            }

            last_err = attempt_err.or_else(|| {
                Some(format!(
                    "controller remained in state {:?} ({})",
                    self.last_state.mode, self.last_state.raw_mode
                ))
            });
            if attempt < max_attempts {
                std::thread::sleep(opts.retry_delay);
            }
        }

        Err(V2Error::StopNotConfirmed {
            reason: last_err.unwrap_or_else(|| "controller did not confirm idle".into()),
        })
    }

    // ------------------------------------------------------------------ measure & focus

    /// Measure material height / autofocus using the controller-appropriate strategy (P3 IR bed
    /// lift, F2 Ultra / GS center autofocus, or X1 red-dot surface measurement).
    pub fn measure_distance(
        &mut self,
        request: V2MeasureRequest,
    ) -> Result<V2MeasureResult, V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        match request {
            V2MeasureRequest::P3BedLift {
                x_mm,
                y_mm,
                bed_width_mm,
            } => {
                let aside = 610.0_f64.min(bed_width_mm * 2.0 / 3.0);
                let mut ir_enabled = false;
                let res = (|| -> Result<(f64, f64), V2Error> {
                    let (_, _, v0) = self.p3_coord()?;
                    self.p3_ir(true)?;
                    ir_enabled = true;
                    self.p3_head_to(x_mm, y_mm)?;
                    let d1 = self.p3_distance()?;
                    let target = p3_focus_lift(v0, d1);
                    if target > P3_BED_FOCUS_V + P3_MOST_BELOW {
                        return Err(V2Error::InvalidMeasurement(format!(
                            "P3 sensor read {d1:.1} mm (below bare bed); refusing to move lift"
                        )));
                    }
                    let v1 = (target - P3_APPROACH_MARGIN).max(0.0);
                    let moved = (v1 - v0).abs() > 0.5;
                    if moved {
                        self.p3_head_to(aside, 0.0)?;
                        self.p3_lift_to(v1)?;
                        self.p3_ir(true)?;
                        self.p3_head_to(x_mm, y_mm)?;
                    }
                    let d2 = self.p3_distance()?;
                    let lift_v = p3_focus_lift(if moved { v1 } else { v0 }, d2);
                    if lift_v > P3_BED_FOCUS_V + P3_MOST_BELOW {
                        return Err(V2Error::InvalidMeasurement(format!(
                            "P3 fine sensor read {d2:.1} mm (below bare bed)"
                        )));
                    }
                    Ok((lift_v, d2))
                })();
                if ir_enabled {
                    if self.is_stop_requested() {
                        let _ = self.send_request_best_effort(
                            "PUT",
                            "/v1/peripheral/param",
                            json!({"type": "ir_measure_distance"}),
                            json!({"action": "ir_light_control", "type": "off"}),
                            Duration::from_millis(300),
                        );
                    } else {
                        let _ = self.p3_ir(false);
                    }
                }
                if !self.is_stop_requested() {
                    let _ = self.p3_head_to(0.0, 0.0);
                }
                let (lift_v, sensor_d) = res?;
                let height_mm = (p3_height_for_lift(lift_v) * 10.0).round() / 10.0;
                Ok(V2MeasureResult {
                    material_height_mm: height_mm,
                    sensor_distance_mm: Some(sensor_d),
                    focus_axis_mm: Some(lift_v),
                    bed_focus_reference_mm: Some(P3_BED_FOCUS_V),
                })
            }
            V2MeasureRequest::GsCenterAutofocus { bed_z_mm } => {
                self.gs_autofocus()?;
                let z = self.gs_wait_focus(Duration::from_secs(60))?;
                let height_mm = ((z - bed_z_mm).max(0.0) * 10.0).round() / 10.0;
                Ok(V2MeasureResult {
                    material_height_mm: height_mm,
                    sensor_distance_mm: None,
                    focus_axis_mm: Some(z),
                    bed_focus_reference_mm: Some(bed_z_mm),
                })
            }
            V2MeasureRequest::X1RedDot {
                x_mm,
                y_mm,
                bed_width_mm,
                bed_height_mm,
                bed_focus_v_mm,
                bed_below_focus_mm,
            } => {
                let focus_v = match bed_focus_v_mm.or(self.x1_bed_focus_v) {
                    Some(v) => v,
                    None => {
                        let v = self.x1_co2_bed_focus_v().unwrap_or(X1_DEFAULT_BED_FOCUS_V);
                        self.x1_bed_focus_v = Some(v);
                        v
                    }
                };
                let surface = self.x1_measure_surface(x_mm, y_mm, bed_width_mm, bed_height_mm)?;
                let raw_height = material_height(focus_v, surface, bed_below_focus_mm);
                if raw_height < -1.0 {
                    return Err(V2Error::InvalidMeasurement(format!(
                        "X1 red dot measured {:.1} mm below bare bed",
                        -raw_height
                    )));
                }
                let height_mm = (raw_height.max(0.0) * 10.0).round() / 10.0;
                Ok(V2MeasureResult {
                    material_height_mm: height_mm,
                    sensor_distance_mm: None,
                    focus_axis_mm: Some(surface),
                    bed_focus_reference_mm: Some(focus_v),
                })
            }
        }
    }

    // ------------------------------------------------------------------ camera snapshot

    /// Capture a JPEG snapshot from the specified camera and download it over `file_stream`.
    pub fn capture_camera(&mut self, kind: V2CameraKind) -> Result<V2CameraSnapshot, V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        let (filename, jpeg_bytes) = match kind {
            V2CameraKind::X1Lid { home_first } => self.x1_snap_photo("far", home_first)?,
            V2CameraKind::X1Head { home_first } => self.x1_snap_photo("near", home_first)?,
            V2CameraKind::P3Lid { thickness_mm } => self.p3_photo(thickness_mm)?,
            V2CameraKind::P2sOverview => self.p2s_photo()?,
            V2CameraKind::GsField { ir_light } => self.gs_snap_ir(ir_light)?,
        };
        let digest = md5_hex(&jpeg_bytes);
        Ok(V2CameraSnapshot {
            kind,
            filename,
            jpeg_bytes,
            md5_hex: digest,
        })
    }

    // ------------------------------------------------------------------ P3 / P2S / GS primitives

    pub fn p3_param(&mut self, kind: &str, data: Value, wait: Duration) -> Result<Value, V2Error> {
        self.request_ok_params(
            "PUT",
            "/v1/peripheral/param",
            json!({"type": kind}),
            data,
            wait,
        )
    }

    pub fn p3_coord(&mut self) -> Result<(f64, f64, f64), V2Error> {
        let v = self.p3_param(
            "laser_head",
            json!({"action": "get_coord", "waitTime": 3000}),
            Duration::from_secs(8),
        )?;
        let coord = |k: &str| {
            v.pointer(&format!("/data/{k}"))
                .and_then(Value::as_f64)
                .ok_or_else(|| V2Error::Protocol(format!("laser_head get_coord missing {k}")))
        };
        Ok((coord("x")?, coord("y")?, coord("v")?))
    }

    pub fn p3_head_to(&mut self, x: f64, y: f64) -> Result<(), V2Error> {
        self.p3_param(
            "laser_head",
            json!({"action": "go_to", "waitTime": 30000, "f": 30000, "x": x, "y": y}),
            Duration::from_secs(35),
        )?;
        Ok(())
    }

    pub fn p3_lift_to(&mut self, v: f64) -> Result<(), V2Error> {
        self.p3_param(
            "laser_head",
            json!({"action": "go_to", "waitTime": 30000, "f": 2400, "v": v}),
            Duration::from_secs(40),
        )?;
        Ok(())
    }

    pub fn p3_ir(&mut self, on: bool) -> Result<(), V2Error> {
        self.p3_param(
            "ir_measure_distance",
            json!({"action": "ir_light_control", "type": if on { "on" } else { "off" }}),
            Duration::from_secs(8),
        )?;
        Ok(())
    }

    pub fn p3_distance(&mut self) -> Result<f64, V2Error> {
        let v = self.p3_param(
            "ir_measure_distance",
            json!({"action": "get_distance", "type": "single"}),
            Duration::from_secs(8),
        )?;
        let d = v
            .pointer("/data/distance")
            .and_then(Value::as_f64)
            .ok_or_else(|| {
                V2Error::InvalidMeasurement("IR distance sensor returned no reading".into())
            })?;
        if !(30.0..450.0).contains(&d) {
            return Err(V2Error::InvalidMeasurement(format!(
                "IR distance reading {d:.1} mm is out of valid sensor range (30..450 mm)"
            )));
        }
        Ok(d)
    }

    pub fn p3_photo(&mut self, thickness_mm: f64) -> Result<(String, Vec<u8>), V2Error> {
        self.require_paired()?;
        let _ = self.p3_head_to(0.0, 0.0);
        let t = (thickness_mm.max(0.0) * 10.0).round() / 10.0;
        let v = self.request_ok_params(
            "GET",
            "/v1/camera/algorithm",
            json!({"function": "farAdjust", "thickness": t}),
            json!({}),
            Duration::from_secs(40),
        )?;
        if v.pointer("/data/error_code")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            != 0
        {
            return Err(V2Error::Protocol(format!(
                "P3 camera farAdjust failed: {}",
                v.get("message").and_then(Value::as_str).unwrap_or("")
            )));
        }
        let file = v
            .pointer("/data/filename")
            .and_then(Value::as_str)
            .unwrap_or("farAdjust.jpg")
            .to_string();
        let bytes = self.download_file(&file, 3)?;
        Ok((file, bytes))
    }

    pub fn p2s_lid_closed(&mut self) -> Option<bool> {
        let v = self
            .request_ok_params(
                "GET",
                "/v1/peripheral/param",
                json!({"type": "gap"}),
                json!({}),
                Duration::from_secs(5),
            )
            .ok()?;
        v.get("data").and_then(|d| {
            d.as_bool()
                .or_else(|| d.get("value").and_then(Value::as_bool))
        })
    }

    pub fn p2s_camera_grid(&mut self) -> Result<V2P2sGrid, V2Error> {
        self.require_paired()?;
        let v = self.request_ok_params(
            "GET",
            "/v1/file/content",
            json!({"type": "global_calib.json"}),
            json!({}),
            Duration::from_secs(15),
        )?;
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        let cal: Value = match data {
            Value::String(s) => serde_json::from_str(&s)?,
            Value::Object(_) => data,
            _ => {
                return Err(V2Error::Protocol(
                    "P2/P2S returned no camera calibration data".into(),
                ));
            }
        };
        parse_p2s_grid(&cal)
    }

    pub fn p2s_photo(&mut self) -> Result<(String, Vec<u8>), V2Error> {
        self.require_paired()?;
        for (idx, value) in [(1, 0), (2, 255), (3, 255)] {
            let _ = self.request_ok_params(
                "PUT",
                "/v1/peripheral/param",
                json!({"type": "fill_light"}),
                json!({"action": "set_bri", "idx": idx, "value": value}),
                Duration::from_secs(5),
            );
        }
        let _ = self.request_ok_params(
            "PUT",
            "/v1/camera/exposure",
            json!({}),
            json!({"stream": "0", "value": 100}),
            Duration::from_secs(5),
        );
        let v = self.request_ok_params(
            "GET",
            "/v1/camera/image",
            json!({}),
            json!({"stream": "0"}),
            Duration::from_secs(20),
        )?;
        let file = [
            "/data/params/filename",
            "/params/filename",
            "/data/filename",
        ]
        .iter()
        .find_map(|p| v.pointer(p).and_then(Value::as_str))
        .ok_or_else(|| {
            V2Error::Protocol("P2/P2S camera did not return a snapshot filename".into())
        })?
        .to_string();
        let bytes = self.download_file(&file, 5)?;
        Ok((file, bytes))
    }

    pub fn gs_camera_grid(&mut self) -> Result<V2GsCameraGrid, V2Error> {
        let raw = self.download_file("global_calib.json", 3)?;
        let v: Value = serde_json::from_slice(&raw)?;
        parse_gs_camera_grid(&v)
    }

    pub fn gs_snap_ir(&mut self, ir: bool) -> Result<(String, Vec<u8>), V2Error> {
        self.require_paired()?;
        let _ = self.request_ok_params(
            "PUT",
            "/v1/peripheral/param",
            json!({"type": "ir_led"}),
            json!({"action": if ir { "on" } else { "off" }, "index": 0}),
            Duration::from_secs(5),
        );
        let _ = self.request_ok_params(
            "PUT",
            "/v1/laser-head/parameter",
            json!({}),
            json!({"action": "power", "ctrl": "set", "value": 0}),
            Duration::from_secs(5),
        );

        let shot = (|| -> Result<(String, Vec<u8>), V2Error> {
            self.request_ok_params(
                "POST",
                "/v1/camera",
                json!({"exp": 0, "stream": "0"}),
                json!({}),
                Duration::from_secs(10),
            )?;
            let v = self.request_ok_params(
                "GET",
                "/v1/camera/snap",
                json!({"timeOut": 30000, "name": "main"}),
                json!({}),
                Duration::from_secs(35),
            )?;
            let file = v
                .pointer("/data/filename")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    V2Error::Protocol("GS camera snap response missing filename".into())
                })?
                .to_string();
            let bytes = self.download_file(&file, 5)?;
            Ok((file, bytes))
        })();

        if self.is_stop_requested() {
            let _ = self.send_request_best_effort(
                "PUT",
                "/v1/peripheral/param",
                json!({"type": "ir_led"}),
                json!({"action": "off", "index": 0}),
                Duration::from_millis(200),
            );
        } else {
            let _ = self.request_ok_params(
                "PUT",
                "/v1/peripheral/param",
                json!({"type": "ir_led"}),
                json!({"action": "on", "index": 0}),
                Duration::from_secs(5),
            );
            let _ = self.request_ok_params(
                "PUT",
                "/v1/laser-head/parameter",
                json!({}),
                json!({"action": "power", "ctrl": "set", "value": 21}),
                Duration::from_secs(5),
            );
        }
        shot
    }

    pub fn gs_autofocus(&mut self) -> Result<(), V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        let _ = self.request_ok_params(
            "PUT",
            "/v1/device/mode",
            json!({}),
            json!({"mode": "P_AUTOFOCUS"}),
            Duration::from_secs(10),
        );
        self.request_ok_params(
            "POST",
            "/v1/laser-head/focus/control",
            json!({}),
            json!({"action": "auto_start"}),
            Duration::from_secs(10),
        )?;
        Ok(())
    }

    pub fn gs_wait_focus(&mut self, wait: Duration) -> Result<f64, V2Error> {
        let deadline = Instant::now() + wait;
        let mut z = None;
        let mut last_ping = Instant::now();
        while Instant::now() < deadline {
            self.check_stop_requested()?;
            if last_ping.elapsed() > Duration::from_secs(3) {
                let _ = self.keepalive();
                last_ping = Instant::now();
            }
            let slice = deadline
                .saturating_duration_since(Instant::now())
                .min(POLL_SLICE);
            let Some(v) = self.next_raw_event(slice)? else {
                continue;
            };
            self.check_stop_requested()?;
            if v.get("url").and_then(Value::as_str) == Some("/laser_head/value")
                && let Some(zz) = v.pointer("/data/info/z").and_then(Value::as_f64)
            {
                z = Some(zz);
            }
            if v.pointer("/data/type").and_then(Value::as_str) == Some("FOCUS_FINISHED") {
                return z.ok_or_else(|| {
                    V2Error::InvalidMeasurement(
                        "autofocus finished without reporting Z lift coordinate".into(),
                    )
                });
            }
        }
        Err(V2Error::Timeout {
            operation: "GS autofocus".into(),
        })
    }

    // ------------------------------------------------------------------ X1 primitives

    pub fn x1_co2_bed_focus_v(&mut self) -> Result<f64, V2Error> {
        let raw = self.download_file("laser_force_measure.json", 3)?;
        let v: Value = serde_json::from_slice(&raw)?;
        bed_focus_from_calibration(&v).ok_or_else(|| {
            V2Error::Protocol("laser_force_measure.json missing CO2 focus calibration".into())
        })
    }

    pub fn x1_red_dot(&mut self, on: bool) -> Result<(), V2Error> {
        self.require_paired()?;
        self.request_ok(
            "POST",
            "/v1/project/control/request-measure",
            json!({"action": if on { "on" } else { "off" }}),
        )?;
        Ok(())
    }

    pub fn x1_red_dot_offset(&mut self) -> Result<(f64, f64), V2Error> {
        self.require_paired()?;
        let cfg = self.request_ok(
            "GET",
            "/v1/platform/device/config",
            json!({"kv": ["laserDotCo2OffsetX", "laserDotCo2OffsetY"]}),
        )?;
        // Without it the dot would be taken for the beam, several centimetres off.
        let offset = |key: &str| {
            cfg.pointer(&format!("/data/{key}"))
                .and_then(Value::as_f64)
                .ok_or_else(|| V2Error::Protocol(format!("device config missing {key}")))
        };
        Ok((offset("laserDotCo2OffsetX")?, offset("laserDotCo2OffsetY")?))
    }

    pub fn x1_move_xy(&mut self, x: f64, y: f64) -> Result<(), V2Error> {
        self.x1_move_abs(json!({"x": x, "y": y}), 30_000)
    }

    pub fn x1_move_v(&mut self, v: f64) -> Result<(), V2Error> {
        self.x1_move_abs(json!({"v": v}), 2_400)
    }

    fn x1_move_abs(&mut self, coor: Value, speed: u32) -> Result<(), V2Error> {
        if let Ok(now) = self.request_ok("GET", "/v1/project/device/coordinate", json!({})) {
            let already_there = coor.as_object().is_some_and(|want| {
                want.iter().all(|(axis, target)| {
                    match (
                        now.pointer(&format!("/data/{axis}"))
                            .and_then(Value::as_f64),
                        target.as_f64(),
                    ) {
                        (Some(a), Some(b)) => (a - b).abs() < 0.01,
                        _ => false,
                    }
                })
            });
            if already_there {
                return Ok(());
            }
        }
        self.request_ok(
            "POST",
            "/v1/project/control/absolute-move",
            json!({"coor": coor, "speed": speed}),
        )?;
        self.wait_notify("/v1/project/device/move/finish", Duration::from_secs(40))?
            .ok_or_else(|| V2Error::Timeout {
                operation: "X1 absolute-move finish".into(),
            })?;
        Ok(())
    }

    fn wait_notify(&mut self, name: &str, wait: Duration) -> Result<Option<Value>, V2Error> {
        self.check_stop_requested()?;
        let extract = |v: &Value| -> Option<Value> {
            v.get("data")?.as_array()?.iter().find_map(|ev| {
                if ev.get("name").and_then(Value::as_str) == Some(name) {
                    Some(ev.get("info").cloned().unwrap_or(Value::Null))
                } else {
                    None
                }
            })
        };

        if let Some(pos) = self.held.iter().position(|v| extract(v).is_some())
            && let Some(v) = self.held.remove(pos)
        {
            return Ok(extract(&v));
        }

        let deadline = Instant::now() + wait;
        let mut last_ping = Instant::now();
        while Instant::now() < deadline {
            self.check_stop_requested()?;
            if last_ping.elapsed() > Duration::from_secs(3) {
                let _ = self.keepalive();
                last_ping = Instant::now();
            }
            let slice = deadline
                .saturating_duration_since(Instant::now())
                .min(POLL_SLICE);
            if let Some((_, bytes)) = self
                .ws
                .recv_cancellable(slice, Some(&self.stop_requested))?
            {
                let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                if let Some(info) = extract(&v) {
                    return Ok(Some(info));
                }
                self.hold_event(v);
            }
        }
        Ok(None)
    }

    fn x1_laserdot_measure(&mut self) -> Result<f64, V2Error> {
        self.request_ok(
            "POST",
            "/v1/project/control/laserdot-measure",
            json!({
                "finish": {"action": "NONE"},
                "measurement": {"axis": "X", "retPos": 0, "retSpeed": 0},
            }),
        )?;
        let info = self
            .wait_notify("/v1/project/device/measure", Duration::from_secs(20))?
            .ok_or_else(|| V2Error::Timeout {
                operation: "X1 laserdot-measure".into(),
            })?;
        if info.get("code").and_then(Value::as_i64).unwrap_or(0) != 0 {
            return Err(V2Error::InvalidMeasurement(format!(
                "X1 red-dot measure failed: {}",
                info.get("message").and_then(Value::as_str).unwrap_or("")
            )));
        }
        info.get("distance")
            .and_then(Value::as_f64)
            .ok_or_else(|| V2Error::InvalidMeasurement("X1 measure event missing distance".into()))
    }

    pub fn x1_measure_surface(
        &mut self,
        x: f64,
        y: f64,
        bed_w: f64,
        bed_h: f64,
    ) -> Result<f64, V2Error> {
        self.require_paired()?;
        let (ox, oy) = self.x1_red_dot_offset()?;
        let coord = self.request_ok("GET", "/v1/project/device/coordinate", json!({}))?;
        let mut v_now = coord
            .pointer("/data/v")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);

        self.x1_red_dot(true)?;
        let res = (|| -> Result<f64, V2Error> {
            let (dx, dy) = ((x + ox).clamp(0.0, bed_w), (y + oy).clamp(0.0, bed_h));
            self.x1_move_xy(dx, dy)?;
            let coarse = v_now + self.x1_laserdot_measure()?;
            let target = coarse - 7.3;
            if target > 0.0 && (target - v_now).abs() > 1.0 {
                self.x1_move_v(target)?;
                v_now = target;
            }
            Ok(v_now + self.x1_laserdot_measure()?)
        })();
        if self.is_stop_requested() {
            let _ = self.send_request_best_effort(
                "POST",
                "/v1/project/control/request-measure",
                json!({}),
                json!({"action": "off"}),
                Duration::from_millis(300),
            );
        } else {
            let _ = self.x1_move_v(0.0);
            let _ = self.x1_red_dot(false);
        }
        res
    }

    pub fn x1_snap_photo(
        &mut self,
        camera: &str,
        home: bool,
    ) -> Result<(String, Vec<u8>), V2Error> {
        self.require_paired()?;
        self.check_stop_requested()?;
        let lid = self.request_ok("GET", "/v1/project/peripheral/lid-status", json!({}))?;
        if lid.pointer("/data/lidStatus").and_then(Value::as_bool) == Some(true) {
            return Err(V2Error::LidBlocked(
                "close the X1 lid before taking a camera snapshot".into(),
            ));
        }
        if home {
            self.request_ok_params(
                "POST",
                "/v1/project/control/home",
                json!({"axis": "ALL"}),
                json!({}),
                Duration::from_secs(20),
            )?;
            let _ =
                self.wait_notify("/v1/project/device/go-home/result", Duration::from_secs(60))?;
        }
        for side in ["left", "right"] {
            let _ = self.request_ok_params(
                "PUT",
                "/v1/project/peripheral/fill-light",
                json!({"name": side}),
                json!({"brightness": 100}),
                Duration::from_secs(10),
            );
        }
        let result = (|| -> Result<(String, Vec<u8>), V2Error> {
            if !self.camera_settle_delay.is_zero() {
                self.sleep_cancellable(self.camera_settle_delay)?;
            }
            let v = self.request_ok_params(
                "POST",
                "/v1/platform/camera/snap",
                json!({"name": camera}),
                json!({}),
                Duration::from_secs(20),
            )?;
            let file = v
                .pointer("/data/filename")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    V2Error::Protocol("X1 camera snap response missing filename".into())
                })?
                .to_string();
            let bytes = self.download_file(&file, 5)?;
            Ok((file, bytes))
        })();
        for side in ["left", "right"] {
            if self.is_stop_requested() {
                let _ = self.send_request_best_effort(
                    "PUT",
                    "/v1/project/peripheral/fill-light",
                    json!({"name": side}),
                    json!({"brightness": 0}),
                    Duration::from_millis(200),
                );
            } else {
                let _ = self.request_ok_params(
                    "PUT",
                    "/v1/project/peripheral/fill-light",
                    json!({"name": side}),
                    json!({"brightness": 0}),
                    Duration::from_secs(10),
                );
            }
        }
        result
    }
}

fn check_code(endpoint: &str, v: &Value) -> Result<(), V2Error> {
    match v.get("code").and_then(Value::as_i64) {
        Some(0) | None => Ok(()),
        Some(code) => Err(V2Error::DeviceRefused {
            endpoint: endpoint.to_string(),
            code,
            message: v
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        }),
    }
}

fn extract_first_str(data: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| data.get(*k).and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::mock::{VirtualXToolV2, VirtualXToolV2Config, VirtualXToolV2Model};

    /// An idle message left over from an earlier job must not pass for proof
    /// that the current one stopped.
    #[test]
    fn stop_ignores_idle_events_from_before_it() {
        for (model, stale) in [
            (
                VirtualXToolV2Model::X1,
                json!({"data": {"/v1/platform/device/state": {"mode": "Idle"}}}),
            ),
            (
                VirtualXToolV2Model::P3,
                json!({"url": "/work/status", "data": {"type": "WORK_FINISHED"}}),
            ),
        ] {
            let mut cfg = VirtualXToolV2Config::for_model(model);
            cfg.refuse_idle_on_stop = true;
            let server = VirtualXToolV2::start(cfg).unwrap();
            let creds = V2PairedCredentials {
                token: "test-pair-token".into(),
                ..Default::default()
            };
            let (mut client, _) =
                V2Client::connect_and_identify(server.host(), server.port(), Some(&creds)).unwrap();
            server.trigger_start_button();
            client.last_state = server.current_state();
            client.held.push_back(stale);
            assert!(
                matches!(client.stop(), Err(V2Error::StopNotConfirmed { .. })),
                "{model:?}"
            );
        }
    }

    #[test]
    fn pairing_reply_extraction_matches_captured_shapes() {
        let waiting = json!({
            "code": 406,
            "data": {"authState": "WAITING_BUTTON_CONFIRM"},
            "message": "need button confirm",
            "transactionId": 1,
            "type": "response"
        });
        let ok = json!({
            "code": 0,
            "data": {"authState": "TOKEN_AUTHORIZED", "sessionToken": "SESS", "token": "PAIR"},
            "message": "user auth success",
            "transactionId": 2,
            "type": "response"
        });
        let f2u_usb_auto = json!({
            "code": 0,
            "data": {},
            "message": "user auth success",
            "transactionId": 3,
            "type": "response"
        });
        let notify = json!({
            "data": [{"info": {"key_type": 4}, "name": "/v1/project/event/key"}],
            "method": "NOTIFY",
            "transactionId": 4005091938u64,
            "type": "request"
        });

        assert_eq!(extract_session_token(&waiting), None);
        assert_eq!(extract_session_token(&ok).as_deref(), Some("SESS"));
        assert_eq!(extract_session_token(&f2u_usb_auto).as_deref(), Some(""));
        assert!(is_response_to(&ok, 2));
        assert!(!is_response_to(&ok, 1));
        assert!(!is_response_to(&notify, 4_005_091_938u32));
    }
}
