//! Loopback TLS-WebSocket virtual xTool V2 controller for offline testing.
//!
//! Portions adapted from MIT-licensed PiLight (`crates/xtool/src/v2.rs`, commit `1aed62f`).
//! Copyright (c) 2026 PiLight Developers.
//!
//! Uses a static self-signed ECDSA P-256 X.509 certificate and PKCS#8 private key fixture
//! (`IP:127.0.0.1, DNS:localhost`) so tests require zero external certificate generation crates
//! and zero network access.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};

use super::framing::{
    BEAT, BEAT_ANSWER, T_BEAT, T_FILE, T_JSON, encode_file_data_reply, encode_file_request, frame,
    is_file_frame_type, md5_hex, parse_file_data_header, parse_file_request, parse_frame_verified,
};
use super::types::{V2DeviceState, V2Error, V2WorkMode};

/// Static self-signed ECDSA P-256 test certificate (DER, SAN: 127.0.0.1 / localhost).
const MOCK_CERT_DER: &[u8] = &[
    0x30, 0x82, 0x01, 0x93, 0x30, 0x82, 0x01, 0x39, 0xA0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x14, 0x1E,
    0xB6, 0x4F, 0x5C, 0x6B, 0xD1, 0x14, 0x26, 0x25, 0x96, 0xB2, 0x37, 0x65, 0xB3, 0x3B, 0xA9, 0xF9,
    0xCF, 0x00, 0x5A, 0x30, 0x0A, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02, 0x30,
    0x22, 0x31, 0x20, 0x30, 0x1E, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0C, 0x17, 0x62, 0x65, 0x61, 0x6D,
    0x62, 0x65, 0x6E, 0x63, 0x68, 0x2D, 0x78, 0x74, 0x6F, 0x6F, 0x6C, 0x2D, 0x76, 0x32, 0x2D, 0x6D,
    0x6F, 0x63, 0x6B, 0x30, 0x20, 0x17, 0x0D, 0x32, 0x36, 0x31, 0x32, 0x32, 0x31, 0x32, 0x32, 0x35,
    0x38, 0x33, 0x35, 0x5A, 0x18, 0x0F, 0x32, 0x31, 0x32, 0x36, 0x31, 0x31, 0x32, 0x37, 0x32, 0x32,
    0x35, 0x38, 0x33, 0x35, 0x5A, 0x30, 0x22, 0x31, 0x20, 0x30, 0x1E, 0x06, 0x03, 0x55, 0x04, 0x03,
    0x0C, 0x17, 0x62, 0x65, 0x61, 0x6D, 0x62, 0x65, 0x6E, 0x63, 0x68, 0x2D, 0x78, 0x74, 0x6F, 0x6F,
    0x6C, 0x2D, 0x76, 0x32, 0x2D, 0x6D, 0x6F, 0x63, 0x6B, 0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2A,
    0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07,
    0x03, 0x42, 0x00, 0x04, 0xDC, 0xC1, 0xAE, 0xE5, 0x9D, 0x83, 0x08, 0x06, 0x1C, 0xDC, 0x56, 0x82,
    0xE0, 0xDB, 0xE5, 0xE1, 0x70, 0xD1, 0x9A, 0xDD, 0x74, 0x66, 0x5B, 0x4F, 0xE5, 0x20, 0x83, 0x44,
    0x24, 0x97, 0x5F, 0x1C, 0x2D, 0x45, 0x4B, 0x64, 0x96, 0xB6, 0x35, 0x59, 0x5E, 0x55, 0x42, 0x9F,
    0x73, 0x1A, 0x80, 0xFB, 0xEE, 0xA8, 0x8B, 0x0C, 0x24, 0xE7, 0xE9, 0x57, 0x60, 0x0A, 0x62, 0x49,
    0x6A, 0x78, 0x8B, 0x66, 0xA3, 0x4B, 0x30, 0x49, 0x30, 0x1A, 0x06, 0x03, 0x55, 0x1D, 0x11, 0x04,
    0x13, 0x30, 0x11, 0x87, 0x04, 0x7F, 0x00, 0x00, 0x01, 0x82, 0x09, 0x6C, 0x6F, 0x63, 0x61, 0x6C,
    0x68, 0x6F, 0x73, 0x74, 0x30, 0x09, 0x06, 0x03, 0x55, 0x1D, 0x13, 0x04, 0x02, 0x30, 0x00, 0x30,
    0x0B, 0x06, 0x03, 0x55, 0x1D, 0x0F, 0x04, 0x04, 0x03, 0x02, 0x07, 0x80, 0x30, 0x13, 0x06, 0x03,
    0x55, 0x1D, 0x25, 0x04, 0x0C, 0x30, 0x0A, 0x06, 0x08, 0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03,
    0x01, 0x30, 0x0A, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02, 0x03, 0x48, 0x00,
    0x30, 0x45, 0x02, 0x20, 0x4F, 0x74, 0x99, 0x1A, 0xAA, 0x6B, 0x09, 0xA1, 0xE9, 0x9C, 0x38, 0xCA,
    0x97, 0x7A, 0xBC, 0x26, 0x44, 0xEF, 0xD9, 0x0E, 0x04, 0x00, 0x49, 0x0D, 0x31, 0x20, 0xDD, 0x55,
    0xC8, 0x74, 0xD3, 0x86, 0x02, 0x21, 0x00, 0xA1, 0x5F, 0x2A, 0x9F, 0x6C, 0x36, 0x2D, 0xA1, 0xFA,
    0x13, 0x57, 0x49, 0xCF, 0x4E, 0x05, 0x39, 0xF3, 0x1F, 0xE3, 0xE5, 0x85, 0x21, 0x1F, 0xAB, 0x6D,
    0xBB, 0x07, 0x13, 0x49, 0x8C, 0x6F, 0xD2,
];

/// Matching PKCS#8 ECDSA P-256 private key (DER) for `MOCK_CERT_DER`.
const MOCK_KEY_PKCS8_DER: &[u8] = &[
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02,
    0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07, 0x04, 0x6D, 0x30, 0x6B, 0x02,
    0x01, 0x01, 0x04, 0x20, 0xDF, 0x3C, 0x19, 0x2D, 0x67, 0x5E, 0x62, 0x95, 0xA9, 0xC4, 0x4A, 0x0D,
    0x21, 0x6A, 0x28, 0x7D, 0xC2, 0x48, 0x3B, 0xE4, 0x51, 0xEB, 0xEF, 0xBF, 0xDF, 0xBA, 0x59, 0x9B,
    0xEB, 0xA6, 0x73, 0x49, 0xA1, 0x44, 0x03, 0x42, 0x00, 0x04, 0xDC, 0xC1, 0xAE, 0xE5, 0x9D, 0x83,
    0x08, 0x06, 0x1C, 0xDC, 0x56, 0x82, 0xE0, 0xDB, 0xE5, 0xE1, 0x70, 0xD1, 0x9A, 0xDD, 0x74, 0x66,
    0x5B, 0x4F, 0xE5, 0x20, 0x83, 0x44, 0x24, 0x97, 0x5F, 0x1C, 0x2D, 0x45, 0x4B, 0x64, 0x96, 0xB6,
    0x35, 0x59, 0x5E, 0x55, 0x42, 0x9F, 0x73, 0x1A, 0x80, 0xFB, 0xEE, 0xA8, 0x8B, 0x0C, 0x24, 0xE7,
    0xE9, 0x57, 0x60, 0x0A, 0x62, 0x49, 0x6A, 0x78, 0x8B, 0x66,
];

/// Minimal valid 1x1 JPEG image returned by default for mock camera snapshots.
const DEFAULT_MOCK_JPEG: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06, 0x07, 0x06, 0x05, 0x08,
    0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D, 0x0C, 0x0B, 0x0B, 0x0C, 0x19, 0x12,
    0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D, 0x1A, 0x1C, 0x1C, 0x20, 0x24, 0x2E, 0x27, 0x20,
    0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28, 0x37, 0x29, 0x2C, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1F, 0x27,
    0x39, 0x3D, 0x38, 0x32, 0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01,
    0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0xFF, 0xC4, 0x00, 0x14,
    0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xD2, 0xCF, 0x20, 0xFF,
    0xD9,
];

/// Emulated xTool V2 model personality for [`VirtualXToolV2`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VirtualXToolV2Model {
    X1,
    P2S,
    P3,
    F1Ultra,
    F2Ultra,
    F2UltraUv,
}

impl VirtualXToolV2Model {
    pub fn machine_type(self) -> &'static str {
        match self {
            Self::X1 => "X1",
            Self::P2S => "P2S",
            Self::P3 => "P3",
            Self::F1Ultra => "F1 Ultra",
            Self::F2Ultra => "F2 Ultra",
            Self::F2UltraUv => "F2 Ultra UV",
        }
    }

    pub fn machine_code(self) -> &'static str {
        match self {
            Self::X1 => "JS001",
            Self::P2S => "ZY013",
            Self::P3 => "P3-001",
            Self::F1Ultra => "GS004",
            Self::F2Ultra => "GS008",
            Self::F2UltraUv => "GS009-4",
        }
    }

    pub fn is_gs(self) -> bool {
        !matches!(self, Self::X1)
    }

    pub fn default_file_frame_type(self) -> u8 {
        match self {
            Self::P2S => T_BEAT,
            _ => T_FILE,
        }
    }
}

/// Pairing behavior of [`VirtualXToolV2`].
#[derive(Debug, Clone)]
pub enum VirtualPairingMode {
    /// Immediately authorizes any connection without a button press (like F2 Ultra UV over USB).
    AutoAuthorize,
    /// Accepts `token` immediately; any other token requires button confirmation.
    PreAuthorized { token: String },
    /// Requires button press; automatically approves after `delay` once `/v1/user/auth-status` is polled.
    RequireButtonPress { delay: Duration },
    /// Requires explicit [`VirtualXToolV2::approve_pairing`] call from the test harness.
    WaitForManualApproval,
}

/// Configuration for [`VirtualXToolV2`].
#[derive(Debug, Clone)]
pub struct VirtualXToolV2Config {
    pub model: VirtualXToolV2Model,
    pub serial_number: String,
    pub firmware_version: String,
    pub pairing_mode: VirtualPairingMode,
    /// Frame type byte sent by the virtual laser on `file_stream` (`0xA1` for X1/P3/F2U, `0x21` for P2S).
    pub file_frame_type: u8,
    /// If true, refuses to pull uploads on `file_stream` until the client has sent a `0x21`/`0x02` beat.
    pub require_file_beat_before_upload: bool,
    /// Delay before pulling upload chunks (useful to verify keep-alives).
    pub upload_pull_delay: Duration,
    /// Optional delay before emitting GS `FOCUS_FINISHED` (for slow-measure abort tests).
    pub gs_focus_delay: Duration,
    /// Optional delay before answering P3 `laser_head` `go_to` moves (for slow-measure abort tests).
    pub p3_move_delay: Duration,
    /// Optional delay before answering the request that arms a job or starts a frame. The
    /// machine acts on the request at once (for cancel-during-upload tests).
    pub arm_reply_delay: Duration,
    /// Chunk size requested by the virtual laser when pulling uploaded files.
    pub upload_chunk_size: usize,
    /// Number of initial stop commands to refuse before succeeding (for retry tests).
    pub fail_stop_attempts: u32,
    /// If true, acknowledges stop RPCs but never leaves `WorkPlay` (for `StopNotConfirmed` tests).
    pub refuse_idle_on_stop: bool,
    pub identity_error: Option<i64>,
    /// Refuse one job and still send a prepared event.
    pub reject_next_job: bool,
    pub lid_open: bool,
    pub simulated_p3_surface_distance_mm: f64,
    pub simulated_gs_focus_z_mm: f64,
    pub simulated_x1_surface_v_mm: f64,
    pub simulated_x1_bed_focus_v_mm: f64,
    pub camera_jpeg_bytes: Vec<u8>,
    /// Optional raw `global_calib.json` bytes served for P2S `/v1/file/content` and GS `file_stream`
    /// downloads. When `None`, a minimal 2×2 default grid is used.
    pub camera_grid_json: Option<Vec<u8>>,
}

impl VirtualXToolV2Config {
    pub fn for_model(model: VirtualXToolV2Model) -> Self {
        let pairing_mode = match model {
            VirtualXToolV2Model::F2UltraUv => VirtualPairingMode::AutoAuthorize,
            _ => VirtualPairingMode::PreAuthorized {
                token: "test-pair-token".into(),
            },
        };
        Self {
            model,
            serial_number: format!("MOCK-{}-0001", model.machine_code()),
            firmware_version: "V40.32.001".into(),
            pairing_mode,
            file_frame_type: model.default_file_frame_type(),
            require_file_beat_before_upload: matches!(model, VirtualXToolV2Model::P2S),
            upload_pull_delay: Duration::ZERO,
            gs_focus_delay: Duration::ZERO,
            p3_move_delay: Duration::ZERO,
            arm_reply_delay: Duration::ZERO,
            upload_chunk_size: 65_536,
            fail_stop_attempts: 0,
            refuse_idle_on_stop: false,
            identity_error: None,
            reject_next_job: false,
            lid_open: false,
            simulated_p3_surface_distance_mm: 148.3, // at v=168 -> v+d-142.3 = 174.0 -> ~5.85 mm
            simulated_gs_focus_z_mm: 145.5,
            simulated_x1_surface_v_mm: 147.31, // ~5.9 mm material on X1
            simulated_x1_bed_focus_v_mm: 151.157,
            camera_jpeg_bytes: DEFAULT_MOCK_JPEG.to_vec(),
            camera_grid_json: None,
        }
    }
}

struct UploadTask {
    channel: u8,
    filename: String,
    filesize: usize,
    digest: String,
    conn_id: String,
}

struct SharedState {
    config: VirtualXToolV2Config,
    authorized_tokens: HashSet<String>,
    pairing_approved: bool,
    issued_token: String,
    device_state: V2DeviceState,
    lid_open: bool,
    p3_ir_on: bool,
    p3_coord: (f64, f64, f64),
    x1_coord: (f64, f64, f64),
    x1_dot_offset_hidden: bool,
    uploaded_files: Vec<(String, Vec<u8>)>,
    download_files: HashMap<String, Vec<u8>>,
    pending_uploads: HashMap<String, Vec<UploadTask>>,
    instruction_pushers: HashMap<String, mpsc::Sender<Value>>,
    stop_failures_remaining: u32,
    instruction_transcript: Vec<String>,
}

impl SharedState {
    fn new(config: VirtualXToolV2Config) -> Self {
        let mut authorized_tokens = HashSet::new();
        let issued_token = match &config.pairing_mode {
            VirtualPairingMode::PreAuthorized { token } => {
                authorized_tokens.insert(token.clone());
                token.clone()
            }
            _ => "mock-paired-token-001".into(),
        };

        let mut download_files = HashMap::new();
        let x1_cal = json!({
            "CO2": {
                "a": 1.2149,
                "b": config.simulated_x1_bed_focus_v_mm,
                "c": 1.3534,
                "delta": 0.0
            }
        });
        download_files.insert(
            "laser_force_measure.json".into(),
            x1_cal.to_string().into_bytes(),
        );
        let grid = json!({
            "version": 1,
            "calib_mech": config.model.machine_type(),
            "image_src_w": 4656,
            "image_src_h": 3496,
            "image_dst_w": 2440,
            "image_dst_h": 1220,
            "grid_num_w": 2,
            "grid_num_h": 2,
            "data0": "[100.0,100.0][200.0,100.0][100.0,200.0][200.0,200.0]"
        });
        let grid_bytes = config
            .camera_grid_json
            .clone()
            .unwrap_or_else(|| grid.to_string().into_bytes());
        download_files.insert("global_calib.json".into(), grid_bytes);
        download_files.insert("snap.jpg".into(), config.camera_jpeg_bytes.clone());
        download_files.insert("farAdjust.jpg".into(), config.camera_jpeg_bytes.clone());

        let lid_open = config.lid_open;
        let stop_failures_remaining = config.fail_stop_attempts;
        Self {
            config,
            authorized_tokens,
            pairing_approved: false,
            issued_token,
            device_state: V2DeviceState {
                mode: V2WorkMode::Idle,
                raw_mode: "Idle".into(),
                sub_mode: String::new(),
                desc: String::new(),
                lid_open: Some(lid_open),
                framing: false,
                busy: false,
            },
            lid_open,
            p3_ir_on: false,
            p3_coord: (0.0, 0.0, 168.0),
            x1_coord: (0.0, 0.0, 0.0),
            x1_dot_offset_hidden: false,
            uploaded_files: Vec::new(),
            download_files,
            pending_uploads: HashMap::new(),
            instruction_pushers: HashMap::new(),
            stop_failures_remaining,
            instruction_transcript: Vec::new(),
        }
    }

    fn push_event_all(&mut self, msg: Value) {
        self.instruction_pushers
            .retain(|_, tx| tx.send(msg.clone()).is_ok());
    }

    fn push_event_for(&mut self, conn_id: &str, msg: Value) {
        if let Some(tx) = self.instruction_pushers.get(conn_id)
            && tx.send(msg).is_err()
        {
            self.instruction_pushers.remove(conn_id);
        }
    }
}

/// Loopback TLS-WebSocket virtual xTool V2 server.
pub struct VirtualXToolV2 {
    port: u16,
    shutdown: Arc<AtomicBool>,
    state: Arc<Mutex<SharedState>>,
    beats_received: Arc<AtomicU32>,
    pings_received: Arc<AtomicU32>,
    stop_requests_received: Arc<AtomicU32>,
    accept_thread: Option<JoinHandle<()>>,
}

impl VirtualXToolV2 {
    /// Start a new virtual xTool V2 server listening on `127.0.0.1:<ephemeral-port>`.
    pub fn start(config: VirtualXToolV2Config) -> Result<Self, V2Error> {
        let cert = CertificateDer::from(MOCK_CERT_DER.to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(MOCK_KEY_PKCS8_DER.to_vec()));
        let tls_cfg = Arc::new(
            rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|e| V2Error::Tls(format!("mock TLS setup: {e}")))?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|e| V2Error::Tls(format!("mock cert setup: {e}")))?,
        );

        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(SharedState::new(config)));
        let beats_received = Arc::new(AtomicU32::new(0));
        let pings_received = Arc::new(AtomicU32::new(0));
        let stop_requests_received = Arc::new(AtomicU32::new(0));

        let shutdown_bg = Arc::clone(&shutdown);
        let state_bg = Arc::clone(&state);
        let beats_bg = Arc::clone(&beats_received);
        let pings_bg = Arc::clone(&pings_received);
        let stops_bg = Arc::clone(&stop_requests_received);

        let accept_thread = thread::spawn(move || {
            let mut workers = Vec::new();
            while !shutdown_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_nodelay(true);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(40)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

                        let tls_cfg = Arc::clone(&tls_cfg);
                        let shutdown_c = Arc::clone(&shutdown_bg);
                        let state_c = Arc::clone(&state_bg);
                        let beats_c = Arc::clone(&beats_bg);
                        let pings_c = Arc::clone(&pings_bg);
                        let stops_c = Arc::clone(&stops_bg);
                        workers.push(thread::spawn(move || {
                            handle_client(
                                stream, tls_cfg, shutdown_c, state_c, beats_c, pings_c, stops_c,
                            );
                        }));
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            for w in workers {
                let _ = w.join();
            }
        });

        Ok(Self {
            port,
            shutdown,
            state,
            beats_received,
            pings_received,
            stop_requests_received,
            accept_thread: Some(accept_thread),
        })
    }

    pub fn host(&self) -> &'static str {
        "127.0.0.1"
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Simulate pressing the physical pairing confirm button on the machine.
    pub fn approve_pairing(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.pairing_approved = true;
            let tok = guard.issued_token.clone();
            guard.authorized_tokens.insert(tok);
        }
    }

    pub fn set_lid_open(&self, open: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.lid_open = open;
            guard.device_state.lid_open = Some(open);
            if !guard.config.model.is_gs() {
                guard.push_event_all(json!({
                    "data": { "/v1/project/peripheral/lid": { "state": open } }
                }));
            }
        }
    }

    /// Simulate pressing the physical start button when a job is armed (`WorkReady` -> `WorkPlay`).
    pub fn trigger_start_button(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.device_state.mode = V2WorkMode::WorkPlay;
            guard.device_state.raw_mode = if guard.config.model.is_gs() {
                "Work".into()
            } else {
                "WorkPlay".into()
            };
            guard.device_state.sub_mode = "working".into();
            guard.device_state.busy = true;
            if guard.config.model.is_gs() {
                guard.push_event_all(json!({
                    "url": "/work/status",
                    "data": {"type": "WORK_STARTED"}
                }));
            } else {
                guard.push_event_all(json!({
                    "data": { "/v1/platform/device/state": { "mode": "WorkPlay" } }
                }));
                guard.push_event_all(json!({
                    "data": [{"name": "/v1/platform/device/process", "content": {"action": "start"}}]
                }));
            }
        }
    }

    /// Simulate job completion (`WorkPlay` -> `Idle`).
    pub fn trigger_job_finish(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.device_state.mode = V2WorkMode::Idle;
            guard.device_state.raw_mode = "Idle".into();
            guard.device_state.sub_mode.clear();
            guard.device_state.desc.clear();
            guard.device_state.busy = false;
            guard.device_state.framing = false;
            if guard.config.model.is_gs() {
                guard.push_event_all(json!({
                    "url": "/work/status",
                    "data": {"type": "WORK_FINISHED"}
                }));
            } else {
                guard.push_event_all(json!({
                    "data": { "/v1/platform/device/state": { "mode": "Idle" } }
                }));
                guard.push_event_all(json!({
                    "data": [{"name": "/v1/platform/device/process", "content": {"action": "finish"}}]
                }));
            }
        }
    }

    pub fn current_state(&self) -> V2DeviceState {
        self.state
            .lock()
            .map(|g| g.device_state.clone())
            .unwrap_or_default()
    }

    /// Leave the red dot's offset out of the simulated X1's answers.
    pub fn hide_x1_red_dot_offset(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.x1_dot_offset_hidden = true;
        }
    }

    /// Move the simulated P3 bed, as the laser does by itself when its lid opens.
    pub fn set_p3_bed_lift(&self, v: f64) {
        if let Ok(mut g) = self.state.lock() {
            g.p3_coord.2 = v;
        }
    }

    pub fn uploaded_files(&self) -> Vec<(String, Vec<u8>)> {
        self.state
            .lock()
            .map(|g| g.uploaded_files.clone())
            .unwrap_or_default()
    }

    /// Return the canonicalized instruction-socket request/response transcript recorded so far
    /// (excluding keepalive pings), formatted identically to the xTool V2 golden transcripts.
    pub fn instruction_transcript(&self) -> Vec<String> {
        self.state
            .lock()
            .map(|g| g.instruction_transcript.clone())
            .unwrap_or_default()
    }

    /// Clear the recorded instruction-socket transcript.
    pub fn clear_instruction_transcript(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.instruction_transcript.clear();
        }
    }

    pub fn beats_received(&self) -> u32 {
        self.beats_received.load(Ordering::Acquire)
    }

    pub fn pings_received(&self) -> u32 {
        self.pings_received.load(Ordering::Acquire)
    }

    pub fn stop_requests_received(&self) -> u32 {
        self.stop_requests_received.load(Ordering::Acquire)
    }

    pub fn p3_ir_on(&self) -> bool {
        self.state.lock().map(|g| g.p3_ir_on).unwrap_or(false)
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for VirtualXToolV2 {
    fn drop(&mut self) {
        self.shutdown();
    }
}

type ServerTls = rustls::StreamOwned<rustls::ServerConnection, TcpStream>;

fn server_send_ws(tls: &mut ServerTls, ty: u8, body: &[u8]) -> io::Result<()> {
    let encoded = frame(ty, body);
    let n = encoded.len();
    let mut out = Vec::with_capacity(10 + n);
    out.push(0x82);
    if n < 126 {
        out.push(n as u8);
    } else if n < 65_536 {
        out.push(126);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(n as u64).to_be_bytes());
    }
    out.extend_from_slice(&encoded);
    tls.write_all(&out)?;
    tls.flush()
}

fn server_read_ws(rx: &mut Vec<u8>) -> Option<Vec<u8>> {
    if rx.len() < 2 {
        return None;
    }
    let masked = (rx[1] & 0x80) != 0;
    let len_ind = rx[1] & 0x7F;
    let (n, off): (usize, usize) = match len_ind {
        0..=125 => (usize::from(len_ind), 2),
        126 => {
            if rx.len() < 4 {
                return None;
            }
            (usize::from(u16::from_be_bytes([rx[2], rx[3]])), 4)
        }
        _ => {
            if rx.len() < 10 {
                return None;
            }
            let raw = u64::from_be_bytes([rx[2], rx[3], rx[4], rx[5], rx[6], rx[7], rx[8], rx[9]]);
            (usize::try_from(raw).ok()?, 10)
        }
    };
    let mask_len = if masked { 4 } else { 0 };
    let total = off.checked_add(mask_len)?.checked_add(n)?;
    if rx.len() < total {
        return None;
    }
    let mask = if masked {
        [rx[off], rx[off + 1], rx[off + 2], rx[off + 3]]
    } else {
        [0u8; 4]
    };
    let mut payload = rx[off + mask_len..total].to_vec();
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    rx.drain(..total);
    Some(payload)
}

fn parse_query_param(request_line: &str, key: &str) -> Option<String> {
    let path = request_line.split_whitespace().nth(1)?;
    let query = path.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v.to_string());
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn handle_client(
    stream: TcpStream,
    tls_cfg: Arc<rustls::ServerConfig>,
    shutdown: Arc<AtomicBool>,
    state: Arc<Mutex<SharedState>>,
    beats: Arc<AtomicU32>,
    pings: Arc<AtomicU32>,
    stops: Arc<AtomicU32>,
) {
    let Ok(conn) = rustls::ServerConnection::new(tls_cfg) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(conn, stream);
    let mut rx = Vec::new();
    let mut tmp = [0u8; 8192];

    let head_end = loop {
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        if let Some(pos) = rx.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        match tls.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => rx.extend_from_slice(&tmp[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    };

    let req_head = String::from_utf8_lossy(&rx[..head_end]).into_owned();
    let first_line = req_head.lines().next().unwrap_or("");
    let conn_id = parse_query_param(first_line, "id").unwrap_or_else(|| "default".into());
    let is_file_stream =
        parse_query_param(first_line, "function").as_deref() == Some("file_stream");
    rx.drain(..head_end);

    if tls
        .write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
        .is_err()
        || tls.flush().is_err()
    {
        return;
    }

    if is_file_stream {
        handle_file_stream(&mut tls, &mut rx, &conn_id, &shutdown, &state, &beats);
    } else {
        handle_instruction(
            &mut tls, &mut rx, &conn_id, &shutdown, &state, &pings, &stops,
        );
    }
}

fn handle_file_stream(
    tls: &mut ServerTls,
    rx: &mut Vec<u8>,
    conn_id: &str,
    shutdown: &Arc<AtomicBool>,
    state: &Arc<Mutex<SharedState>>,
    beats: &Arc<AtomicU32>,
) {
    let mut beat_seen = false;
    let mut active_upload: Option<(UploadTask, Vec<u8>, usize, Instant)> = None;
    let mut tmp = [0u8; 8192];

    while !shutdown.load(Ordering::Acquire) {
        match tls.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => rx.extend_from_slice(&tmp[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }

        while let Some(raw_ws) = server_read_ws(rx) {
            let Ok(Some((ty, body, _))) = parse_frame_verified(&raw_ws) else {
                continue;
            };
            let file_frame_ty = state
                .lock()
                .map(|g| g.config.file_frame_type)
                .unwrap_or(T_FILE);

            if ty == T_BEAT && body.as_slice() == [BEAT] {
                beat_seen = true;
                beats.fetch_add(1, Ordering::AcqRel);
                let _ = server_send_ws(tls, file_frame_ty, &[BEAT_ANSWER]);
                continue;
            }

            if is_file_frame_type(ty) {
                if let Some((ch, offset, data_slice)) = parse_file_data_header(&body) {
                    if let Some((task, buf, next_off, _)) = active_upload.as_mut()
                        && task.channel == ch
                    {
                        let end = offset.saturating_add(data_slice.len()).min(task.filesize);
                        if offset < end {
                            buf[offset..end].copy_from_slice(&data_slice[..end - offset]);
                        }
                        *next_off = (*next_off).max(end);
                        if *next_off < task.filesize {
                            let chunk_sz = state
                                .lock()
                                .map(|g| g.config.upload_chunk_size.max(1))
                                .unwrap_or(65_536);
                            let want = (task.filesize - *next_off).min(chunk_sz);
                            let req =
                                encode_file_request(task.channel, *next_off as u64, want as u32);
                            let _ = server_send_ws(tls, file_frame_ty, &req);
                        } else {
                            let (done_task, bytes, _, _) =
                                active_upload.take().expect("active upload present");
                            let actual_md5 = md5_hex(&bytes);
                            let ok = done_task.digest.is_empty()
                                || actual_md5.eq_ignore_ascii_case(&done_task.digest);
                            let code = if ok { 0 } else { -1 };
                            if let Ok(mut guard) = state.lock() {
                                if ok {
                                    guard.uploaded_files.push((done_task.filename, bytes));
                                }
                                guard.push_event_for(
                                    &done_task.conn_id,
                                    json!({
                                        "type": "request",
                                        "url": "/v1/filetransfer/finish",
                                        "data": {"channel": done_task.channel, "code": code}
                                    }),
                                );
                            }
                        }
                    }
                    continue;
                }

                if let Some((ch, offset, req_len)) = parse_file_request(&body) {
                    // Client is downloading a file from us.
                    let payload = state.lock().ok().and_then(|g| {
                        // Look up active download file stored under channel key
                        g.download_files.get(&format!("__ch_{ch}")).cloned()
                    });
                    if let Some(file_bytes) = payload {
                        let start = offset.min(file_bytes.len());
                        let end = start.saturating_add(req_len).min(file_bytes.len());
                        let mut pos = start;
                        let step = 32_768usize;
                        while pos < end {
                            let chunk_end = (pos + step).min(end);
                            let reply =
                                encode_file_data_reply(ch, pos as u64, &file_bytes[pos..chunk_end]);
                            if server_send_ws(tls, file_frame_ty, &reply).is_err() {
                                break;
                            }
                            pos = chunk_end;
                        }
                    }
                }
            }
        }

        // Pull pending upload tasks once ready.
        if active_upload.is_none() {
            let next_task = state.lock().ok().and_then(|mut g| {
                if g.config.require_file_beat_before_upload && !beat_seen {
                    return None;
                }
                let delay = g.config.upload_pull_delay;
                let task = g.pending_uploads.get_mut(conn_id).and_then(|v| {
                    if v.is_empty() {
                        None
                    } else {
                        Some(v.remove(0))
                    }
                })?;
                Some((task, delay))
            });
            if let Some((task, delay)) = next_task {
                if task.filesize == 0 {
                    let ok =
                        task.digest.is_empty() || md5_hex(&[]).eq_ignore_ascii_case(&task.digest);
                    let code = if ok { 0 } else { -1 };
                    if let Ok(mut guard) = state.lock() {
                        if ok {
                            guard.uploaded_files.push((task.filename, Vec::new()));
                        }
                        guard.push_event_for(
                            &task.conn_id,
                            json!({
                                "type": "request",
                                "url": "/v1/filetransfer/finish",
                                "data": {"channel": task.channel, "code": code}
                            }),
                        );
                    }
                } else {
                    let filesize = task.filesize;
                    active_upload = Some((task, vec![0u8; filesize], 0, Instant::now() + delay));
                }
            }
        }

        if let Some((task, _, next_off, ready_at)) = active_upload.as_mut()
            && *next_off == 0
            && Instant::now() >= *ready_at
        {
            let (file_frame_ty, chunk_sz) = state
                .lock()
                .map(|g| (g.config.file_frame_type, g.config.upload_chunk_size.max(1)))
                .unwrap_or((T_FILE, 65_536));
            let want = task.filesize.min(chunk_sz);
            let req = encode_file_request(task.channel, 0, want as u32);
            let _ = server_send_ws(tls, file_frame_ty, &req);
            // Prevent re-requesting offset 0 until data arrives.
            *ready_at = Instant::now() + Duration::from_secs(60);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_instruction(
    tls: &mut ServerTls,
    rx: &mut Vec<u8>,
    conn_id: &str,
    shutdown: &Arc<AtomicBool>,
    state: &Arc<Mutex<SharedState>>,
    pings: &Arc<AtomicU32>,
    stops: &Arc<AtomicU32>,
) {
    let (push_tx, push_rx) = mpsc::channel::<Value>();
    if let Ok(mut guard) = state.lock() {
        guard
            .instruction_pushers
            .insert(conn_id.to_string(), push_tx);
    }

    let mut pending_auth_tid: Option<(u64, Instant)> = None;
    let mut pending_delayed_replies: Vec<(Instant, Vec<Value>)> = Vec::new();
    let mut tmp = [0u8; 8192];

    while !shutdown.load(Ordering::Acquire) {
        while let Ok(msg) = push_rx.try_recv() {
            let body = msg.to_string();
            if server_send_ws(tls, T_JSON, body.as_bytes()).is_err() {
                return;
            }
        }

        // Flush any delayed responses/events whose timer has elapsed.
        let now = Instant::now();
        let mut idx = 0;
        while idx < pending_delayed_replies.len() {
            if pending_delayed_replies[idx].0 <= now {
                let (_, msgs) = pending_delayed_replies.remove(idx);
                for msg in msgs {
                    if server_send_ws(tls, T_JSON, msg.to_string().as_bytes()).is_err() {
                        return;
                    }
                }
            } else {
                idx += 1;
            }
        }

        // Check pending pairing confirmation.
        if let Some((auth_tid, started)) = pending_auth_tid {
            let approved_tok = state.lock().ok().and_then(|mut g| {
                let auto_ready = match g.config.pairing_mode {
                    VirtualPairingMode::RequireButtonPress { delay } => started.elapsed() >= delay,
                    _ => false,
                };
                if g.pairing_approved || auto_ready {
                    g.pairing_approved = true;
                    let tok = g.issued_token.clone();
                    g.authorized_tokens.insert(tok.clone());
                    Some(tok)
                } else {
                    None
                }
            });
            if let Some(tok) = approved_tok {
                pending_auth_tid = None;
                let reply = json!({
                    "type": "response",
                    "code": 0,
                    "transactionId": auth_tid,
                    "message": "user auth success",
                    "data": {
                        "authState": "TOKEN_AUTHORIZED",
                        "sessionToken": "mock-session-token",
                        "token": tok,
                    }
                });
                if let Ok(mut g) = state.lock() {
                    g.instruction_transcript.push(format!(
                        "R /v1/user/auth-status code={} data={}",
                        reply["code"],
                        canonical_json(&reply["data"])
                    ));
                }
                let _ = server_send_ws(tls, T_JSON, reply.to_string().as_bytes());
            }
        }

        match tls.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => rx.extend_from_slice(&tmp[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }

        while let Some(raw_ws) = server_read_ws(rx) {
            let Ok(Some((ty, body, _))) = parse_frame_verified(&raw_ws) else {
                continue;
            };
            if ty != T_JSON {
                continue;
            }
            let Ok(req) = serde_json::from_slice::<Value>(&body) else {
                continue;
            };
            let tid = req
                .get("transactionId")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let url = req.get("url").and_then(Value::as_str).unwrap_or("");
            let method = req.get("method").and_then(Value::as_str).unwrap_or("");

            if url != "/v1/user/ping"
                && let Ok(mut g) = state.lock()
            {
                g.instruction_transcript.push(format!(
                    "W {} {} params={} data={}",
                    method,
                    url,
                    canonical_json(req.get("params").unwrap_or(&Value::Null)),
                    canonical_json(req.get("data").unwrap_or(&Value::Null)),
                ));
            }

            if url == "/v1/user/auth-status" {
                pending_auth_tid = Some((tid, Instant::now()));
                continue;
            }

            let (reply, followups, delay) =
                handle_json_request(conn_id, url, tid, &req, state, pings, stops);
            if url != "/v1/user/ping"
                && let Ok(mut g) = state.lock()
            {
                g.instruction_transcript.push(format!(
                    "R {} code={} data={}",
                    url,
                    reply["code"],
                    canonical_json(reply.get("data").unwrap_or(&Value::Null)),
                ));
            }
            if delay.is_zero() {
                if server_send_ws(tls, T_JSON, reply.to_string().as_bytes()).is_err() {
                    return;
                }
                for ev in followups {
                    if server_send_ws(tls, T_JSON, ev.to_string().as_bytes()).is_err() {
                        return;
                    }
                }
            } else if followups.is_empty() {
                // Delay the response itself (e.g. P3 slow head/lift move).
                pending_delayed_replies.push((Instant::now() + delay, vec![reply]));
            } else {
                // Send immediate RPC ack, delay follow-up notification events (e.g. GS focus).
                if server_send_ws(tls, T_JSON, reply.to_string().as_bytes()).is_err() {
                    return;
                }
                pending_delayed_replies.push((Instant::now() + delay, followups));
            }
        }
    }

    if let Ok(mut guard) = state.lock() {
        guard.instruction_pushers.remove(conn_id);
    }
}

fn canonical_json(v: &Value) -> String {
    fn sort_val(v: &Value) -> Value {
        match v {
            Value::Object(map) => {
                let mut sorted = serde_json::Map::new();
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for k in keys {
                    sorted.insert(k.clone(), sort_val(&map[k]));
                }
                Value::Object(sorted)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(sort_val).collect()),
            other => other.clone(),
        }
    }
    serde_json::to_string(&sort_val(v)).unwrap_or_default()
}

fn handle_json_request(
    conn_id: &str,
    url: &str,
    tid: u64,
    req: &Value,
    state: &Arc<Mutex<SharedState>>,
    pings: &Arc<AtomicU32>,
    stops: &Arc<AtomicU32>,
) -> (Value, Vec<Value>, Duration) {
    let ok = |data: Value| {
        json!({
            "type": "response",
            "code": 0,
            "transactionId": tid,
            "message": "ok",
            "data": data,
        })
    };

    let Ok(mut g) = state.lock() else {
        return (
            json!({"type": "response", "code": -1, "transactionId": tid, "message": "lock poisoned"}),
            vec![],
            Duration::ZERO,
        );
    };

    let mut delay = Duration::ZERO;
    let (reply, followups) = match url {
        "/v1/user/ping" => {
            pings.fetch_add(1, Ordering::AcqRel);
            (
                json!({
                    "type": "response",
                    "code": 0,
                    "transactionId": tid,
                    "message": "pong",
                    "data": {},
                }),
                vec![],
            )
        }
        "/v1/user/parity" => {
            let tok = req
                .pointer("/data/token")
                .and_then(Value::as_str)
                .unwrap_or("");
            if matches!(g.config.pairing_mode, VirtualPairingMode::AutoAuthorize) {
                return (
                    json!({
                        "type": "response",
                        "code": 0,
                        "transactionId": tid,
                        "message": "user auth success",
                        "data": {},
                    }),
                    vec![],
                    Duration::ZERO,
                );
            }
            if !tok.is_empty() && g.authorized_tokens.contains(tok) {
                return (
                    json!({
                        "type": "response",
                        "code": 0,
                        "transactionId": tid,
                        "message": "user auth success",
                        "data": {
                            "authState": "TOKEN_AUTHORIZED",
                            "sessionToken": "mock-session-token",
                            "token": tok,
                        },
                    }),
                    vec![],
                    Duration::ZERO,
                );
            }
            (
                json!({
                    "type": "response",
                    "code": 406,
                    "transactionId": tid,
                    "message": "need button confirm",
                    "data": {
                        "authState": "WAITING_BUTTON_CONFIRM",
                    },
                }),
                vec![],
            )
        }
        "/v1/device/machineInfo" | "/v1/project/peripheral/lid-status"
            if g.config.identity_error.is_some() =>
        {
            return (
                json!({"type":"response","code":g.config.identity_error,"transactionId":tid}),
                vec![],
                Duration::ZERO,
            );
        }
        "/v1/device/machineInfo" => {
            if !g.config.model.is_gs() {
                return (
                    json!({
                        "type": "response",
                        "code": 404,
                        "transactionId": tid,
                        "message": "unsupported on X1",
                    }),
                    vec![],
                    Duration::ZERO,
                );
            }
            (
                ok(json!({
                    "machineType": g.config.model.machine_type(),
                    "sn": g.config.serial_number,
                    "firmwareVersion": g.config.firmware_version,
                    "machineCode": g.config.model.machine_code(),
                })),
                vec![],
            )
        }
        "/v1/device/runtime-infos" => {
            let mode = match g.device_state.mode {
                V2WorkMode::Idle | V2WorkMode::WorkDone => "Idle",
                _ => "Work",
            };
            let sub_mode = match g.device_state.mode {
                V2WorkMode::WorkPlay => "working",
                V2WorkMode::WorkPause => "pause",
                V2WorkMode::WorkReady => "workReady",
                _ => "",
            };
            let desc = if g.device_state.framing { "frame" } else { "" };
            (
                ok(json!({
                    "curMode": {
                        "mode": mode,
                        "subMode": sub_mode,
                        "desc": desc,
                    },
                    "lidClosed": !g.lid_open,
                })),
                vec![],
            )
        }
        "/v1/filetransfer/upload" => {
            let channel = req
                .pointer("/data/channel")
                .and_then(Value::as_u64)
                .unwrap_or(1) as u8;
            let filename = req
                .pointer("/data/filename")
                .and_then(Value::as_str)
                .unwrap_or("upload.bin")
                .to_string();
            let filesize = req
                .pointer("/data/filesize")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let digest = req
                .pointer("/data/digestdata")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            g.pending_uploads
                .entry(conn_id.to_string())
                .or_default()
                .push(UploadTask {
                    channel,
                    filename,
                    filesize,
                    digest,
                    conn_id: conn_id.to_string(),
                });
            (ok(json!({})), vec![])
        }
        "/v1/filetransfer/download" => {
            let channel = req
                .pointer("/data/channel")
                .and_then(Value::as_u64)
                .unwrap_or(1) as u8;
            let filename = req
                .pointer("/data/filename")
                .and_then(Value::as_str)
                .unwrap_or("snap.jpg");
            let data = g
                .download_files
                .get(filename)
                .cloned()
                .unwrap_or_else(|| g.config.camera_jpeg_bytes.clone());
            let digest = md5_hex(&data);
            let len = data.len();
            g.download_files.insert(format!("__ch_{channel}"), data);
            (
                ok(json!({
                    "filesize": len,
                    "digestdata": digest,
                })),
                vec![],
            )
        }
        "/v1/filetransfer/finish" => (ok(json!({})), vec![]),
        "/v1/processing/upload/config" => {
            let is_frame = req
                .pointer("/data/gcodeType")
                .and_then(Value::as_str)
                .is_some_and(|s| s == "frame");
            let auto_start = req
                .pointer("/data/autoStart")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                == 1;
            if !is_frame && std::mem::take(&mut g.config.reject_next_job) {
                return (
                    json!({"type":"response","code":103,"message":"input gcode file error","transactionId":tid}),
                    vec![json!({"url":"/work/status","data":{"type":"WORK_PREPARED"}})],
                    Duration::ZERO,
                );
            }
            g.device_state.framing = is_frame;
            if auto_start {
                g.device_state.mode = V2WorkMode::WorkPlay;
                g.device_state.raw_mode = "Work".into();
                g.device_state.sub_mode = "working".into();
                g.device_state.busy = true;
                (
                    ok(json!({})),
                    vec![json!({
                        "url": "/work/mode",
                        "data": {"info": {"mode": "P_WORKING"}}
                    })],
                )
            } else {
                g.device_state.mode = V2WorkMode::WorkReady;
                g.device_state.raw_mode = "Work".into();
                g.device_state.sub_mode = "workReady".into();
                g.device_state.busy = false;
                (
                    ok(json!({})),
                    vec![json!({
                        "url": "/work/status",
                        "data": {"type": "WORK_PREPARED"}
                    })],
                )
            }
        }
        "/v1/processing/time" => (ok(json!({})), vec![]),
        "/v1/processing/state" => {
            let action = req
                .pointer("/params/action")
                .and_then(Value::as_str)
                .unwrap_or("");
            if action == "stop" {
                stops.fetch_add(1, Ordering::AcqRel);
                if g.stop_failures_remaining > 0 {
                    g.stop_failures_remaining -= 1;
                    return (
                        json!({
                            "type": "response",
                            "code": 503,
                            "transactionId": tid,
                            "message": "controller busy, retry stop",
                        }),
                        vec![],
                        Duration::ZERO,
                    );
                }
                if g.config.refuse_idle_on_stop {
                    return (ok(json!({})), vec![], Duration::ZERO);
                }
                g.device_state.mode = V2WorkMode::Idle;
                g.device_state.raw_mode = "Idle".into();
                g.device_state.sub_mode.clear();
                g.device_state.desc.clear();
                g.device_state.busy = false;
                g.device_state.framing = false;
                return (
                    ok(json!({})),
                    vec![json!({
                        "url": "/work/status",
                        "data": {"type": "WORK_STOPED"}
                    })],
                    Duration::ZERO,
                );
            }
            if action == "pause" {
                g.device_state.mode = V2WorkMode::WorkPause;
                g.device_state.raw_mode = "Work".into();
                g.device_state.sub_mode = "pause".into();
                g.device_state.busy = true;
                return (
                    ok(json!({})),
                    vec![json!({
                        "url": "/work/status",
                        "data": {"type": "WORK_PAUSED"}
                    })],
                    Duration::ZERO,
                );
            }
            (ok(json!({})), vec![])
        }
        "/v1/project/device/control" => {
            let action = req
                .pointer("/params/action")
                .and_then(Value::as_str)
                .unwrap_or("");
            if action == "CANCEL" {
                stops.fetch_add(1, Ordering::AcqRel);
                if g.stop_failures_remaining > 0 {
                    g.stop_failures_remaining -= 1;
                    return (
                        json!({
                            "type": "response",
                            "code": 503,
                            "transactionId": tid,
                            "message": "controller busy, retry cancel",
                        }),
                        vec![],
                        Duration::ZERO,
                    );
                }
                if g.config.refuse_idle_on_stop {
                    return (ok(json!({})), vec![], Duration::ZERO);
                }
                g.device_state.mode = V2WorkMode::Idle;
                g.device_state.raw_mode = "Idle".into();
                g.device_state.busy = false;
                g.device_state.framing = false;
                return (
                    ok(json!({})),
                    vec![
                        json!({"data": [{"name": "/v1/platform/device/process", "content": {"action": "cancel"}}]}),
                        json!({"data": { "/v1/platform/device/state": { "mode": "Idle" } }}),
                    ],
                    Duration::ZERO,
                );
            }
            if action == "PAUSE" {
                g.device_state.mode = V2WorkMode::WorkPause;
                g.device_state.raw_mode = "WorkPause".into();
                g.device_state.busy = true;
                return (
                    ok(json!({})),
                    vec![json!({"data": { "/v1/platform/device/state": { "mode": "WorkPause" } }})],
                    Duration::ZERO,
                );
            }
            (ok(json!({})), vec![])
        }
        "/v1/project/process/parameter" => {
            let is_frame = req.pointer("/data/type").and_then(Value::as_str) == Some("FRAME");
            g.device_state.mode = V2WorkMode::WorkReady;
            g.device_state.raw_mode = "WorkReady".into();
            g.device_state.framing = is_frame;
            g.device_state.busy = false;
            (
                ok(json!({})),
                vec![
                    json!({"data": { "/v1/platform/device/state": { "mode": "WorkReady" } }}),
                    json!({"data": [{"name": "/v1/platform/device/process", "content": {"action": "ready"}}]}),
                ],
            )
        }
        "/v1/project/peripheral/lid-status" => (ok(json!({"lidStatus": g.lid_open})), vec![]),
        "/v1/project/control/home" => (
            ok(json!({})),
            vec![json!({
                "data": [{"name": "/v1/project/device/go-home/result", "info": {"code": 0}}]
            })],
        ),
        "/v1/platform/camera/snap" => (ok(json!({"filename": "snap.jpg"})), vec![]),
        "/v1/camera/algorithm" => (
            ok(json!({"filename": "farAdjust.jpg", "error_code": 0})),
            vec![],
        ),
        "/v1/camera/image" => (ok(json!({"params": {"filename": "snap.jpg"}})), vec![]),
        "/v1/camera/snap" => (ok(json!({"filename": "snap.jpg"})), vec![]),
        "/v1/file/content" => {
            let cal = g
                .download_files
                .get("global_calib.json")
                .and_then(|b| std::str::from_utf8(b).ok())
                .unwrap_or("{}")
                .to_string();
            (ok(Value::String(cal)), vec![])
        }
        "/v1/peripheral/param" => {
            let kind = req
                .pointer("/params/type")
                .and_then(Value::as_str)
                .unwrap_or("");
            match kind {
                "gap" => (ok(Value::Bool(!g.lid_open)), vec![]),
                "laser_head" => {
                    let action = req
                        .pointer("/data/action")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if action == "get_coord" {
                        let (x, y, v) = g.p3_coord;
                        (ok(json!({"x": x, "y": y, "v": v})), vec![])
                    } else if action == "go_to" {
                        if let Some(x) = req.pointer("/data/x").and_then(Value::as_f64) {
                            g.p3_coord.0 = x;
                        }
                        if let Some(y) = req.pointer("/data/y").and_then(Value::as_f64) {
                            g.p3_coord.1 = y;
                        }
                        if let Some(v) = req.pointer("/data/v").and_then(Value::as_f64) {
                            g.p3_coord.2 = v;
                        }
                        delay = g.config.p3_move_delay;
                        (ok(json!({})), vec![])
                    } else {
                        (ok(json!({})), vec![])
                    }
                }
                "ir_measure_distance" => {
                    let action = req
                        .pointer("/data/action")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if action == "ir_light_control" {
                        let on = req.pointer("/data/type").and_then(Value::as_str) == Some("on");
                        g.p3_ir_on = on;
                        (ok(json!({})), vec![])
                    } else if action == "get_distance" {
                        // Simulate a fixed surface height regardless of current lift V:
                        // surface_focus_v = 168.0 + simulated_p3_surface_distance_mm - 142.3.
                        let target_lift_v =
                            168.0 + g.config.simulated_p3_surface_distance_mm - 142.3;
                        let current_v = g.p3_coord.2;
                        let dist = target_lift_v - current_v + 142.3;
                        (ok(json!({"distance": dist})), vec![])
                    } else {
                        (ok(json!({})), vec![])
                    }
                }
                _ => (ok(json!({})), vec![]),
            }
        }
        "/v1/laser-head/focus/control" => {
            let z = g.config.simulated_gs_focus_z_mm;
            delay = g.config.gs_focus_delay;
            (
                ok(json!({})),
                vec![
                    json!({"url": "/laser_head/value", "data": {"info": {"z": z}}}),
                    json!({"url": "/laser_head/status", "data": {"type": "FOCUS_FINISHED"}}),
                ],
            )
        }
        "/v1/platform/device/config" if g.x1_dot_offset_hidden => (ok(json!({})), vec![]),
        "/v1/platform/device/config" => (
            ok(json!({"laserDotCo2OffsetX": 10.0, "laserDotCo2OffsetY": -5.0})),
            vec![],
        ),
        "/v1/project/device/coordinate" => {
            let (x, y, v) = g.x1_coord;
            (ok(json!({"x": x, "y": y, "v": v})), vec![])
        }
        "/v1/project/control/absolute-move" => {
            if let Some(x) = req.pointer("/data/coor/x").and_then(Value::as_f64) {
                g.x1_coord.0 = x;
            }
            if let Some(y) = req.pointer("/data/coor/y").and_then(Value::as_f64) {
                g.x1_coord.1 = y;
            }
            if let Some(v) = req.pointer("/data/coor/v").and_then(Value::as_f64) {
                g.x1_coord.2 = v;
            }
            (
                ok(json!({})),
                vec![json!({
                    "data": [{"name": "/v1/project/device/move/finish", "info": {"code": 0}}]
                })],
            )
        }
        "/v1/project/control/laserdot-measure" => {
            let dist = g.config.simulated_x1_surface_v_mm - g.x1_coord.2;
            (
                ok(json!({})),
                vec![json!({
                    "data": [{
                        "name": "/v1/project/device/measure",
                        "info": {"code": 0, "distance": dist}
                    }]
                })],
            )
        }
        _ => (ok(json!({})), vec![]),
    };
    if matches!(
        url,
        "/v1/processing/upload/config" | "/v1/project/process/parameter"
    ) && !g.config.arm_reply_delay.is_zero()
    {
        return (reply, vec![], g.config.arm_reply_delay);
    }
    (reply, followups, delay)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::transport::{AcceptDeviceSelfSignedCert, V2Client};
    use crate::v2::types::{
        V2CameraKind, V2DeviceEvent, V2Dialect, V2FileSocketMode, V2FrameTarget, V2MeasureRequest,
        V2PairedCredentials, V2ProcessAction, V2StopOptions, V2UploadTarget, X1_BED_BELOW_FOCUS,
    };

    #[test]
    fn static_self_signed_tls_fixture_completes_handshake_in_memory() {
        use rustls::pki_types::ServerName;

        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cert = CertificateDer::from(MOCK_CERT_DER.to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(MOCK_KEY_PKCS8_DER.to_vec()));
        let server_cfg = Arc::new(
            rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
                .with_safe_default_protocol_versions()
                .expect("server TLS versions")
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .expect("server static cert"),
        );
        let client_cfg = Arc::new(
            rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("client TLS versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AcceptDeviceSelfSignedCert))
                .with_no_client_auth(),
        );

        let mut client = rustls::ClientConnection::new(
            client_cfg,
            ServerName::try_from("127.0.0.1".to_string()).expect("IP ServerName"),
        )
        .expect("client conn");
        let mut server = rustls::ServerConnection::new(server_cfg).expect("server conn");

        let mut buf = Vec::new();
        for _ in 0..16 {
            buf.clear();
            client.write_tls(&mut buf).expect("client write_tls");
            if !buf.is_empty() {
                let mut slice = buf.as_slice();
                server.read_tls(&mut slice).expect("server read_tls");
                server.process_new_packets().expect("server process");
            }
            buf.clear();
            server.write_tls(&mut buf).expect("server write_tls");
            if !buf.is_empty() {
                let mut slice = buf.as_slice();
                client.read_tls(&mut slice).expect("client read_tls");
                client.process_new_packets().expect("client process");
            }
            if !client.is_handshaking() && !server.is_handshaking() {
                break;
            }
        }
        assert!(!client.is_handshaking());
        assert!(!server.is_handshaking());

        // Verify encrypted application data round-trip carrying an xTool V2 binary frame.
        let wire = frame(T_JSON, br#"{"url":"/v1/user/ping"}"#);
        client.writer().write_all(&wire).expect("client write app");
        buf.clear();
        client.write_tls(&mut buf).expect("client flush app");
        let mut slice = buf.as_slice();
        server.read_tls(&mut slice).expect("server read app");
        server.process_new_packets().expect("server process app");
        let mut plain = vec![0u8; wire.len()];
        server
            .reader()
            .read_exact(&mut plain)
            .expect("server read plain");
        let (ty, body, used) = parse_frame_verified(&plain)
            .expect("verified")
            .expect("complete");
        assert_eq!(
            (ty, body.as_slice(), used),
            (T_JSON, &br#"{"url":"/v1/user/ping"}"#[..], wire.len())
        );
    }

    #[test]
    fn pairing_flow_cancellation_and_token_reuse() {
        let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
        cfg.pairing_mode = VirtualPairingMode::WaitForManualApproval;
        let server = VirtualXToolV2::start(cfg).expect("start mock P3");

        // Unpaired connect_and_identify must return PairingRequired.
        let err = V2Client::connect_and_identify(server.host(), server.port(), None)
            .err()
            .expect("should require pairing");
        assert!(matches!(err, V2Error::PairingRequired { .. }), "{err}");

        // Cancellation flag must cleanly abort waiting for button press.
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(120));
            cancel_bg.store(true, Ordering::Release);
        });
        let cancelled = V2Client::request_pairing(
            server.host(),
            server.port(),
            Duration::from_secs(5),
            &cancel,
        )
        .err()
        .expect("should cancel");
        let _ = t.join();
        assert!(
            matches!(cancelled, V2Error::PairingCancelled),
            "{cancelled}"
        );

        // Physical button approval returns token & authenticated client.
        let cancel2 = AtomicBool::new(false);
        let state_approve = Arc::clone(&server.state);
        let t2 = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            if let Ok(mut g) = state_approve.lock() {
                g.pairing_approved = true;
            }
        });
        let (client, creds, info) = V2Client::request_pairing(
            server.host(),
            server.port(),
            Duration::from_secs(5),
            &cancel2,
        )
        .expect("pairing should succeed");
        let _ = t2.join();
        assert!(client.is_paired());
        assert_eq!(info.dialect, V2Dialect::Gs);
        assert_eq!(info.device_model.as_deref(), Some("P3"));
        assert!(!creds.token.is_empty());
        drop(client);

        // Subsequent connect_and_identify with saved credentials authenticates without button press.
        let (client2, info2) =
            V2Client::connect_and_identify(server.host(), server.port(), Some(&creds))
                .expect("reconnect with saved token");
        assert!(client2.is_paired());
        assert_eq!(info2.device_sn, creds.device_sn);
    }

    #[test]
    fn failed_identity_never_selects_x1() {
        for code in [404, 503] {
            let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2UltraUv);
            cfg.identity_error = Some(code);
            let server = VirtualXToolV2::start(cfg).unwrap();
            assert!(V2Client::connect_and_identify(server.host(), server.port(), None).is_err());
            assert_eq!(server.stop_requests_received(), 0);
        }
    }

    #[test]
    fn rejected_gs_job_is_not_ready_but_next_upload_can_arm() {
        let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2UltraUv);
        cfg.reject_next_job = true;
        let server = VirtualXToolV2::start(cfg).unwrap();
        let (mut client, _) =
            V2Client::connect_and_identify(server.host(), server.port(), None).unwrap();
        let target = V2UploadTarget::GsXf {
            task_id: "refusal".into(),
        };
        let err = client
            .upload_and_prepare_job(&target, b"rejected")
            .unwrap_err();
        assert!(err.to_string().contains("103"), "{err}");
        for _ in 0..3 {
            for ev in client.next_event(Duration::from_millis(150)).unwrap() {
                assert!(
                    !matches!(ev, V2DeviceEvent::StateChanged(ref state) if state.mode == V2WorkMode::WorkReady)
                );
                assert!(!matches!(
                    ev,
                    V2DeviceEvent::Process {
                        action: V2ProcessAction::Ready
                    }
                ));
            }
        }
        let target = V2UploadTarget::GsXf {
            task_id: "accepted".into(),
        };
        assert_eq!(
            client
                .upload_and_prepare_job(&target, b"accepted")
                .unwrap()
                .mode,
            V2WorkMode::WorkReady
        );
        let ready = (0..5).any(|_| {
            client
                .next_event(Duration::from_millis(150))
                .unwrap()
                .iter()
                .any(|ev| {
                    matches!(
                        ev,
                        V2DeviceEvent::Process {
                            action: V2ProcessAction::Ready
                        }
                    )
                })
        });
        assert!(
            ready,
            "the accepted upload must have its own ready notification"
        );
    }

    #[test]
    fn f2_ultra_uv_auto_auth_xf_upload_frame_measure_and_camera() {
        let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2UltraUv);
        cfg.upload_chunk_size = 7_777; // intentionally non-256-aligned chunk size
        let server = VirtualXToolV2::start(cfg).expect("start mock F2U-UV");

        let (mut client, info) = V2Client::connect_and_identify(server.host(), server.port(), None)
            .expect("F2U-UV auto-auth");
        assert!(info.paired);
        assert_eq!(info.dialect, V2Dialect::Gs);
        assert_eq!(info.device_model.as_deref(), Some("F2 Ultra UV"));
        assert_eq!(info.machine_code.as_deref(), Some("GS009-4"));

        let xf_payload: Vec<u8> = (0..25_000).map(|i| (i % 251) as u8).collect();
        let state = client
            .upload_and_prepare_job(
                &V2UploadTarget::GsXf {
                    task_id: "11111111-2222-4333-8444-555555555555".into(),
                },
                &xf_payload,
            )
            .expect("upload tmp.xf");
        assert_eq!(state.mode, V2WorkMode::WorkReady);
        let uploaded = server.uploaded_files();
        assert_eq!(uploaded.len(), 1);
        assert_eq!(uploaded[0].0, "tmp.xf");
        assert_eq!(uploaded[0].1, xf_payload);

        // GS auto-start frame + Stop confirmation.
        let frame_state = client
            .upload_and_frame(&V2FrameTarget::GsGcode, b"G21\nG0 X10 Y10\n")
            .expect("upload tmpFrame.gcode");
        assert_eq!(frame_state.mode, V2WorkMode::WorkPlay);
        assert!(frame_state.framing);
        let stop_report = client.stop().expect("stop frame");
        assert!(stop_report.confirmed_idle);
        assert!(stop_report.final_state.is_idle());

        // Autofocus measurement.
        let measured = client
            .measure_distance(V2MeasureRequest::GsCenterAutofocus { bed_z_mm: 140.0 })
            .expect("GS autofocus");
        assert!((measured.material_height_mm - 5.5).abs() < 0.05);
        assert_eq!(measured.focus_axis_mm, Some(145.5));

        // Camera snapshot + calibration grid.
        let snap = client
            .capture_camera(V2CameraKind::gs_field())
            .expect("GS field camera");
        assert_eq!(snap.jpeg_bytes, DEFAULT_MOCK_JPEG);
        let grid = client.gs_camera_grid().expect("GS camera grid");
        assert_eq!(grid.grid_size, 2);
        assert_eq!(grid.points.len(), 4);
    }

    #[test]
    fn p2s_mode_uses_0x21_file_frames_and_kept_file_socket() {
        let cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P2S);
        assert_eq!(cfg.file_frame_type, T_BEAT);
        assert!(cfg.require_file_beat_before_upload);
        let server = VirtualXToolV2::start(cfg).expect("start mock P2S");

        let creds = V2PairedCredentials {
            token: "test-pair-token".into(),
            ..Default::default()
        };
        let (mut client, info) =
            V2Client::connect_and_identify(server.host(), server.port(), Some(&creds))
                .expect("connect P2S");
        assert_eq!(info.device_model.as_deref(), Some("P2S"));
        assert_eq!(client.file_socket_mode(), V2FileSocketMode::Kept);

        let a = vec![0xAAu8; 4_096];
        let b = vec![0xBBu8; 2_048];
        client
            .upload_and_prepare_job(
                &V2UploadTarget::P2sBgcode {
                    task_id: "p2s-job-1".into(),
                    check_lid_closed: true,
                },
                &a,
            )
            .expect("first P2S upload");
        client.keepalive().expect("keepalive");
        client
            .upload_and_prepare_job(
                &V2UploadTarget::P2sBgcode {
                    task_id: "p2s-job-2".into(),
                    check_lid_closed: true,
                },
                &b,
            )
            .expect("second P2S upload on kept socket");

        let uploaded = server.uploaded_files();
        assert_eq!(uploaded.len(), 2);
        assert_eq!(uploaded[0].1, a);
        assert_eq!(uploaded[1].1, b);
        assert!(server.beats_received() >= 1);

        // Lid open blocks P2S upload when check_lid_closed is enabled.
        server.set_lid_open(true);
        let blocked = client.upload_and_prepare_job(
            &V2UploadTarget::P2sBgcode {
                task_id: "p2s-job-3".into(),
                check_lid_closed: true,
            },
            &b,
        );
        assert!(matches!(blocked, Err(V2Error::LidBlocked(_))));

        // P2S overview camera & calibration grid over 0x21 file frames.
        let snap = client
            .capture_camera(V2CameraKind::P2sOverview)
            .expect("P2S overview snapshot");
        assert_eq!(snap.jpeg_bytes, DEFAULT_MOCK_JPEG);
        let grid = client.p2s_camera_grid().expect("P2S grid");
        assert_eq!((grid.width, grid.height), (2, 2));
    }

    #[test]
    fn p3_bgcode_measure_camera_and_stop_retry_invariant() {
        let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
        cfg.fail_stop_attempts = 1; // First stop fails with 503; second succeeds!
        let server = VirtualXToolV2::start(cfg).expect("start mock P3");

        let creds = V2PairedCredentials {
            token: "test-pair-token".into(),
            ..Default::default()
        };
        let (mut client, _) =
            V2Client::connect_and_identify(server.host(), server.port(), Some(&creds))
                .expect("connect P3");

        let bgcode = b"BGCODE-P3-TEST".to_vec();
        client
            .upload_and_prepare_job(
                &V2UploadTarget::P3Bgcode {
                    task_id: "p3-task-1".into(),
                    estimated_secs: 45,
                },
                &bgcode,
            )
            .expect("upload P3 tmp.bgcode");
        server.trigger_start_button();

        let report = client
            .stop_with_options(V2StopOptions {
                max_attempts: 3,
                confirm_timeout: Duration::from_secs(3),
                retry_delay: Duration::from_millis(50),
            })
            .expect("stop should succeed on retry");
        assert_eq!(report.attempts, 2);
        assert!(report.confirmed_idle);
        assert_eq!(server.stop_requests_received(), 2);

        // P3 IR measure + lid camera.
        let m = client
            .measure_distance(V2MeasureRequest::P3BedLift {
                x_mm: 200.0,
                y_mm: 150.0,
                bed_width_mm: 915.0,
            })
            .expect("P3 measure");
        assert!((m.material_height_mm - 5.9).abs() < 0.15, "{m:?}");

        let snap = client
            .capture_camera(V2CameraKind::P3Lid { thickness_mm: 5.9 })
            .expect("P3 lid snapshot");
        assert_eq!(snap.filename, "farAdjust.jpg");
        assert_eq!(snap.jpeg_bytes, DEFAULT_MOCK_JPEG);
    }

    #[test]
    fn stop_returns_error_when_controller_refuses_idle() {
        let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::F2Ultra);
        cfg.refuse_idle_on_stop = true;
        let server = VirtualXToolV2::start(cfg).expect("start mock F2U");

        let creds = V2PairedCredentials {
            token: "test-pair-token".into(),
            ..Default::default()
        };
        let (mut client, _) =
            V2Client::connect_and_identify(server.host(), server.port(), Some(&creds))
                .expect("connect F2U");
        client
            .upload_and_frame(&V2FrameTarget::GsGcode, b"G21\nG0 X0 Y0\n")
            .expect("start frame");

        let res = client.stop_with_options(V2StopOptions {
            max_attempts: 2,
            confirm_timeout: Duration::from_millis(800),
            retry_delay: Duration::from_millis(30),
        });
        assert!(
            matches!(res, Err(V2Error::StopNotConfirmed { .. })),
            "expected StopNotConfirmed, got {res:?}"
        );
    }

    #[test]
    fn x1_zip_upload_frame_stop_measure_and_camera() {
        let cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::X1);
        let server = VirtualXToolV2::start(cfg).expect("start mock X1");

        let creds = V2PairedCredentials {
            token: "test-pair-token".into(),
            ..Default::default()
        };
        let (mut client, info) =
            V2Client::connect_and_identify(server.host(), server.port(), Some(&creds))
                .expect("connect X1");
        client.set_camera_settle_delay(Duration::ZERO);
        assert_eq!(info.dialect, V2Dialect::X1);

        let zip_bytes = b"PK\x03\x04mock-x1-processing-zip".to_vec();
        client
            .upload_and_prepare_job(
                &V2UploadTarget::X1Zip {
                    task_id: "uuid_LASER_PLANE_CO2_55W_VECTOR_CUTTING".into(),
                    is_engraving: false,
                    workhead: "CO2".into(),
                    lens_type: 1,
                },
                &zip_bytes,
            )
            .expect("X1 upload");
        assert_eq!(server.uploaded_files()[0].0, "PROCESSING.zip");

        let stop = client.stop().expect("X1 cancel");
        assert!(stop.confirmed_idle);

        let m = client
            .measure_distance(V2MeasureRequest::X1RedDot {
                x_mm: 100.0,
                y_mm: 100.0,
                bed_width_mm: 500.0,
                bed_height_mm: 300.0,
                bed_focus_v_mm: None,
                bed_below_focus_mm: X1_BED_BELOW_FOCUS,
            })
            .expect("X1 measure");
        assert!((m.material_height_mm - 5.9).abs() < 0.15, "{m:?}");

        let snap = client
            .capture_camera(V2CameraKind::x1_lid())
            .expect("X1 lid photo");
        assert_eq!(snap.jpeg_bytes, DEFAULT_MOCK_JPEG);

        server.set_lid_open(true);
        let blocked = client.capture_camera(V2CameraKind::x1_lid());
        assert!(matches!(blocked, Err(V2Error::LidBlocked(_))));
    }

    #[test]
    fn stop_flag_aborts_slow_p3_measure_turns_off_ir_and_allows_confirmed_stop() {
        let mut cfg = VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3);
        cfg.p3_move_delay = Duration::from_secs(15);
        let server = VirtualXToolV2::start(cfg).expect("start slow mock P3");

        let creds = V2PairedCredentials {
            token: "test-pair-token".into(),
            ..Default::default()
        };
        let (mut client, _) =
            V2Client::connect_and_identify(server.host(), server.port(), Some(&creds))
                .expect("connect P3");
        let stop_flag = client.stop_flag();
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(180));
            stop_flag.store(true, Ordering::Release);
        });

        let started = Instant::now();
        let err = client
            .measure_distance(V2MeasureRequest::P3BedLift {
                x_mm: 150.0,
                y_mm: 120.0,
                bed_width_mm: 915.0,
            })
            .expect_err("slow measure must abort when stop_flag is raised");
        let elapsed = started.elapsed();
        stopper.join().expect("stopper thread");

        assert!(
            matches!(err, V2Error::Cancelled),
            "expected V2Error::Cancelled, got {err:?}"
        );
        assert!(
            elapsed < Duration::from_millis(2500),
            "measure abort took {elapsed:?} (must be < 2.5s)"
        );
        assert!(
            !server.p3_ir_on(),
            "P3 IR laser must be turned off on stop abort"
        );

        let report = client
            .stop()
            .expect("stop must clear flag and confirm idle");
        assert!(report.confirmed_idle);
        assert!(!client.is_stop_requested());
    }
}
