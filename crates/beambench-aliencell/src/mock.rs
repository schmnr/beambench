//! Loopback `VirtualAliencell` mock server (ZMTP 3.1 ROUTER + PUB + HTTP) for deterministic tests.
//!
//! Provenance: Mock wire protocol behavior adapted from MIT-licensed PiLight
//! (`src-tauri/src/aliencell.rs` `fake` module, commit `1aed62f`).

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::AliencellNetConfig;
use crate::protocol::{Val, ZmtpSocket, decode, encode, encode_reply};

/// Recorded HTTP upload received by [`VirtualAliencell`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedFileRecord {
    pub endpoint: String,
    pub body_len: usize,
    pub remote_path: String,
}

/// Shared mutable state of a [`VirtualAliencell`] mock controller.
#[derive(Debug)]
pub struct VirtualAliencellState {
    pub name: String,
    pub firmware_version: String,
    pub laser_model: String,
    pub cross_offset: (f64, f64),
    pub raw_state: i32,
    pub reported_pos: (f64, f64),
    pub task_exec_ms: i64,
    pub asked_commands: Vec<String>,
    pub uploaded_files: Vec<UploadedFileRecord>,
    pub refuse_command: Option<String>,
    pub send_ping_before_reply: bool,
    pub ping_pongs_verified: usize,
    pub photo_jpeg: Vec<u8>,
    /// Optional per-filename JPEG responses for `GET /photo/<name>`. When non-empty,
    /// filenames absent from this map return HTTP 404.
    pub named_photos: HashMap<String, Vec<u8>>,
    /// If `Some(delay)`, `TakePhoto` transitions `10 -> 2` automatically after `delay`.
    pub photo_complete_after: Option<Duration>,
    /// When `true`, the PUB feed stops publishing `Status` updates on state changes
    /// so tests can exercise stale cached client state vs live `GetAllInfo`.
    pub suppress_feed_status: bool,
    /// Optional override for the state entered after `CancelReadyTask` succeeds
    /// (e.g. `Some(6)` to simulate a physical button press race or `Some(4)` if
    /// the controller remains armed). When `None`, `4 -> 2` occurs normally.
    pub cancel_ready_task_next_state: Option<i32>,
}

impl Default for VirtualAliencellState {
    fn default() -> Self {
        Self {
            name: "Virtual Aliencell X1".to_string(),
            firmware_version: "1.7.8-mock".to_string(),
            laser_model: "X1-PW20-01".to_string(),
            cross_offset: (10.5, -4.25),
            raw_state: 2,
            reported_pos: (25.5, 15.75),
            task_exec_ms: 0,
            asked_commands: Vec::new(),
            uploaded_files: Vec::new(),
            refuse_command: None,
            send_ping_before_reply: false,
            ping_pongs_verified: 0,
            photo_jpeg: vec![0xff, 0xd8, 0xff, 0xd9],
            named_photos: HashMap::new(),
            photo_complete_after: Some(Duration::from_millis(60)),
            suppress_feed_status: false,
            cancel_ready_task_next_state: None,
        }
    }
}

/// Loopback Aliencell Wi-Fi server speaking ZMTP 3.1 NULL (CMD + FEED) and HTTP/1.1 upload/photo.
pub struct VirtualAliencell {
    config: AliencellNetConfig,
    state: Arc<Mutex<VirtualAliencellState>>,
    shutdown: Arc<AtomicBool>,
}

impl VirtualAliencell {
    /// Starts a new loopback `VirtualAliencell` bound to ephemeral `127.0.0.1:0` ports.
    pub fn start() -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(VirtualAliencellState::default()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let cmd_port = spawn_listener(Arc::clone(&shutdown), {
            let state = Arc::clone(&state);
            let shutdown = Arc::clone(&shutdown);
            move |stream| {
                let _ = handle_cmd_client(stream, &state, &shutdown);
            }
        })?;

        let feed_port = spawn_listener(Arc::clone(&shutdown), {
            let state = Arc::clone(&state);
            let shutdown = Arc::clone(&shutdown);
            move |stream| {
                let _ = handle_feed_client(stream, &state, &shutdown);
            }
        })?;

        let http_port = spawn_listener(Arc::clone(&shutdown), {
            let state = Arc::clone(&state);
            move |stream| {
                let _ = handle_http_client(stream, &state);
            }
        })?;

        let config = AliencellNetConfig {
            cmd_port,
            feed_port,
            http_port,
            connect_timeout: Duration::from_secs(2),
            command_timeout: Duration::from_secs(2),
            feed_poll_timeout: Duration::from_millis(25),
            http_timeout: Duration::from_secs(5),
            post_upload_delay: Duration::from_millis(0),
        };

        Ok(Self {
            config,
            state,
            shutdown,
        })
    }

    pub const fn config(&self) -> AliencellNetConfig {
        self.config
    }

    pub fn host(&self) -> &'static str {
        "127.0.0.1"
    }

    pub fn state(&self) -> Arc<Mutex<VirtualAliencellState>> {
        Arc::clone(&self.state)
    }

    pub fn set_raw_state(&self, raw_state: i32) {
        if let Ok(mut guard) = self.state.lock() {
            guard.raw_state = raw_state;
        }
    }

    pub fn set_reported_position(&self, x: f64, y: f64) {
        if let Ok(mut guard) = self.state.lock() {
            guard.reported_pos = (x, y);
        }
    }

    pub fn asked_commands(&self) -> Vec<String> {
        self.state
            .lock()
            .map(|guard| guard.asked_commands.clone())
            .unwrap_or_default()
    }

    pub fn uploaded_files(&self) -> Vec<UploadedFileRecord> {
        self.state
            .lock()
            .map(|guard| guard.uploaded_files.clone())
            .unwrap_or_default()
    }
}

impl Drop for VirtualAliencell {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

fn spawn_listener(
    shutdown: Arc<AtomicBool>,
    handler: impl Fn(TcpStream) + Send + Sync + 'static,
) -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        while !shutdown.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let handler = Arc::clone(&handler);
                    std::thread::spawn(move || handler(stream));
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    Ok(port)
}

fn handle_cmd_client(
    stream: TcpStream,
    state: &Arc<Mutex<VirtualAliencellState>>,
    shutdown: &Arc<AtomicBool>,
) -> Result<(), String> {
    let mut socket = ZmtpSocket::accept_server(stream, "ROUTER", Some(Duration::from_millis(100)))
        .map_err(|e| e.to_string())?;

    while !shutdown.load(Ordering::Relaxed) {
        let msg = match socket.read_message() {
            Ok(msg) => msg,
            Err(crate::AliencellError::Timeout) => continue,
            Err(_) => break,
        };
        let Some(body) = msg.last() else {
            continue;
        };
        let Some((name, fields)) = decode(body) else {
            continue;
        };
        let req_id = fields
            .obj("d.base")
            .and_then(|b| b.str("d.req_id"))
            .unwrap_or_default();

        let (send_ping, err_code, reply_fields) = {
            let mut guard = state.lock().map_err(|e| e.to_string())?;
            let refused = guard.refuse_command.as_deref() == Some(name.as_str());
            let code = if refused { 99 } else { 0 };
            if name != "GetAllInfo" {
                guard.asked_commands.push(name.clone());
            }
            if code == 0 {
                match name.as_str() {
                    "ExecFile" => guard.raw_state = 4,
                    "WalkBorder" => guard.raw_state = 11,
                    "CancelReadyTask" => {
                        if let Some(next_state) = guard.cancel_ready_task_next_state {
                            guard.raw_state = next_state;
                        } else if guard.raw_state == 4 {
                            guard.raw_state = 2;
                        }
                    }
                    "TakePhoto" => {
                        guard.raw_state = 10;
                        if let Some(delay) = guard.photo_complete_after {
                            let state = Arc::clone(state);
                            std::thread::spawn(move || {
                                std::thread::sleep(delay);
                                if let Ok(mut g) = state.lock()
                                    && g.raw_state == 10
                                {
                                    g.raw_state = 2;
                                }
                            });
                        }
                    }
                    _ => {}
                }
            }
            let send_ping = guard.send_ping_before_reply;
            let base = vec![
                ("d.err_code".to_string(), Val::I32(code)),
                (
                    "d.err_msg".to_string(),
                    Val::Str(if code == 0 { "" } else { "refused" }.to_string()),
                ),
                ("d.req_id".to_string(), Val::Str(req_id)),
            ];
            let mut reply = vec![
                ("d.base".to_string(), Val::Obj(base)),
                (
                    "d.status".to_string(),
                    Val::Obj(vec![("d.state".to_string(), Val::I32(guard.raw_state))]),
                ),
            ];
            if name == "GetAllInfo" {
                reply.push((
                    "d.basics".to_string(),
                    Val::Obj(vec![
                        ("d.dev_name".to_string(), Val::Str(guard.name.clone())),
                        (
                            "d.firmware_version".to_string(),
                            Val::Str(guard.firmware_version.clone()),
                        ),
                        (
                            "d.laser_info".to_string(),
                            Val::Obj(vec![
                                ("d.model".to_string(), Val::Str(guard.laser_model.clone())),
                                (
                                    "d.indicator_offset_x".to_string(),
                                    Val::F64(guard.cross_offset.0),
                                ),
                                (
                                    "d.indicator_offset_y".to_string(),
                                    Val::F64(guard.cross_offset.1),
                                ),
                            ]),
                        ),
                    ]),
                ));
            }
            (send_ping, code, reply)
        };

        if send_ping {
            socket.send_ping(100, b"hi").map_err(|e| e.to_string())?;
            let (flags, pong) = socket.read_frame().map_err(|e| e.to_string())?;
            if flags & crate::protocol::ZMTP_FLAG_COMMAND != 0
                && pong.get(1..5) == Some(b"PONG")
                && pong.get(5..) == Some(b"hi")
                && let Ok(mut guard) = state.lock()
            {
                guard.ping_pongs_verified += 1;
            }
        }

        let _ = err_code;
        socket
            .send_reply(&encode_reply(&reply_fields))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn handle_feed_client(
    stream: TcpStream,
    state: &Arc<Mutex<VirtualAliencellState>>,
    shutdown: &Arc<AtomicBool>,
) -> Result<(), String> {
    let mut socket = ZmtpSocket::accept_server(stream, "PUB", Some(Duration::from_millis(100)))
        .map_err(|e| e.to_string())?;
    // Consume the client's SUBSCRIBE command frame if sent immediately.
    let _ = socket.read_frame();

    let mut last_state = state.lock().map(|g| g.raw_state).unwrap_or(2);
    while !shutdown.load(Ordering::Relaxed) {
        let (cur_state, (x, y), exec_ms, suppress_status) = {
            let guard = state.lock().map_err(|e| e.to_string())?;
            (
                guard.raw_state,
                guard.reported_pos,
                guard.task_exec_ms,
                guard.suppress_feed_status,
            )
        };
        if !suppress_status && cur_state != last_state {
            last_state = cur_state;
            let status_body = encode("Status", &[("d.state".to_string(), Val::I32(cur_state))]);
            if socket.send_frame(0x00, &status_body).is_err() {
                break;
            }
        }
        let rt_body = encode(
            "RealtimeData",
            &[
                (
                    "d.pos".to_string(),
                    Val::Obj(vec![
                        ("d.x".to_string(), Val::F64(x)),
                        ("d.y".to_string(), Val::F64(y)),
                        ("d.z".to_string(), Val::F64(0.0)),
                    ]),
                ),
                ("d.task_exec_seconds".to_string(), Val::I64(exec_ms)),
            ],
        );
        if socket.send_frame(0x00, &rt_body).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

fn handle_http_client(
    mut stream: TcpStream,
    state: &Arc<Mutex<VirtualAliencellState>>,
) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut tmp).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let first_line = head.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let endpoint = parts.next().unwrap_or("/").to_string();

    let content_length = head
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);

    while buf.len() < header_end + 4 + content_length {
        let n = stream.read(&mut tmp).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    if method == "GET" && endpoint.starts_with("/photo/") {
        let name = endpoint.trim_start_matches("/photo/");
        let maybe_jpg = state.lock().ok().and_then(|g| {
            if g.named_photos.is_empty() {
                Some(g.photo_jpeg.clone())
            } else {
                g.named_photos.get(name).cloned()
            }
        });
        let Some(jpg) = maybe_jpg else {
            let body = "not found";
            let resp = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(resp.as_bytes())
                .map_err(|e| e.to_string())?;
            return Ok(());
        };
        let resp_head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            jpg.len()
        );
        stream
            .write_all(resp_head.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.write_all(&jpg).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let remote_path = if endpoint == "/Gcode/upload" {
        "/mnt/UDISK/al_files/uploaded.gcode".to_string()
    } else {
        "/mnt/UDISK/al_files/uploaded.al".to_string()
    };
    if let Ok(mut guard) = state.lock() {
        guard.raw_state = 16;
        guard.uploaded_files.push(UploadedFileRecord {
            endpoint: endpoint.clone(),
            body_len: content_length,
            remote_path: remote_path.clone(),
        });
        guard.raw_state = 2;
    }

    let json = format!(r#"{{"data":{{"path":"{remote_path}"}},"success":true}}"#);
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{json}",
        json.len()
    );
    stream
        .write_all(resp.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{
        AliencellClient, AliencellError, AliencellJobPhase, AliencellMachineState,
        AliencellSession, AliencellSessionEvent, AliencellStopOutcome, border_gcode, md5_hex,
    };

    fn poll_until(
        session: &mut AliencellSession,
        timeout: Duration,
        mut predicate: impl FnMut(&AliencellSession, &[AliencellSessionEvent]) -> bool,
    ) -> Vec<AliencellSessionEvent> {
        let deadline = Instant::now() + timeout;
        let mut all = Vec::new();
        while Instant::now() < deadline {
            let batch = session.poll().expect("feed poll should succeed");
            all.extend(batch);
            if predicate(session, &all) {
                return all;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "timed out waiting for Aliencell session condition; state={:?} phase={:?} events={all:?}",
            session.machine_state(),
            session.job_phase()
        );
    }

    #[test]
    fn md5_and_border_gcode_match_expected_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            md5_hex(b"The quick brown fox jumps over the lazy dog"),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
        let border = border_gcode(47.03, 36.77, 9000.0);
        assert_eq!(
            border,
            "G00 G17 G40 G21 G54 G90\nG91\nG1X47.03F9000\nG1Y36.77F9000\nG1X-47.03F9000\nG1Y-36.77F9000\nG90\nM2\n"
        );
        assert_eq!(
            md5_hex(border.as_bytes()),
            "1b795c483495f45eed14e0a71af3c251"
        );
    }

    #[test]
    fn zmtp_greeting_ready_ping_pong_and_get_all_info() {
        let mock = VirtualAliencell::start().expect("start mock server");
        mock.state().lock().unwrap().send_ping_before_reply = true;

        let mut client = AliencellClient::connect_with_config(mock.host(), mock.config())
            .expect("connect ZMTP REQ");
        let info = client.get_all_info().expect("GetAllInfo");
        assert_eq!(info.name, "Virtual Aliencell X1");
        assert_eq!(info.firmware_version, "1.7.8-mock");
        assert_eq!(info.laser_model, "X1-PW20-01");
        assert_eq!(info.cross_offset, (10.5, -4.25));
        assert_eq!(info.machine_state(), AliencellMachineState::Idle);
        assert_eq!(mock.state().lock().unwrap().ping_pongs_verified, 1);

        let jpg = client.photo("combined.jpg").expect("photo download");
        assert!(jpg.starts_with(&[0xff, 0xd8]));
    }

    #[test]
    fn a_busy_status_during_border_upload_prevents_walk_border() {
        let mock = VirtualAliencell::start().unwrap();
        let mut config = mock.config();
        config.post_upload_delay = Duration::from_millis(250);
        let mut session = AliencellSession::connect_with_config(mock.host(), config).unwrap();
        let state = mock.state();
        let update = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                {
                    let mut current = state.lock().unwrap();
                    if !current.uploaded_files.is_empty() {
                        current.raw_state = 6;
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("missing border upload");
        });
        let result = session.frame_bounds(20., 30., 40., 25., 9000.);
        update.join().unwrap();
        assert!(matches!(result, Err(AliencellError::NotReady(_))));
        assert_eq!(session.machine_state(), AliencellMachineState::Running);
        assert!(mock.asked_commands().is_empty());
    }

    #[test]
    fn walk_border_framing_and_gcode_job_upload() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");

        let border_path = session
            .frame_bounds(20.0, 30.0, 40.0, 25.0, 9000.0)
            .expect("frame bounds");
        assert_eq!(border_path, "/mnt/UDISK/al_files/uploaded.gcode");
        assert!(mock.asked_commands().contains(&"WalkBorder".to_string()));
        assert_eq!(mock.uploaded_files().len(), 1);
        assert_eq!(mock.uploaded_files()[0].endpoint, "/Gcode/upload");

        // Return mock to idle after framing completes.
        mock.set_raw_state(2);
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.machine_state() == AliencellMachineState::Idle
        });

        let job_path = session
            .start_gcode_job("job.gcode", b"G90\nG1 X10 Y10 S200 F3000\nM2\n")
            .expect("start gcode job");
        assert_eq!(job_path, "/mnt/UDISK/al_files/uploaded.gcode");
        assert_eq!(
            session.machine_state(),
            AliencellMachineState::ArmedForButton
        );
        assert_eq!(session.job_phase(), AliencellJobPhase::ArmedForButton);
        assert!(mock.asked_commands().contains(&"ExecFile".to_string()));
    }

    #[test]
    fn full_lifecycle_state_transitions_and_realtime_position_offset() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");

        // Verify RealtimeData subtracts cross_offset (10.5, -4.25) from (25.5, 15.75) -> (15.0, 20.0).
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.beam_position() == Some((15.0, 20.0))
        });

        // Simulate 2 -> 16 (uploading) -> 4 (armed) -> 5 (auto CancelReadyTask) -> 6 (running) -> 2 (idle).
        mock.set_raw_state(16);
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.machine_state() == AliencellMachineState::Uploading
        });
        assert!(session.not_ready().is_some());

        mock.set_raw_state(2);
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.machine_state() == AliencellMachineState::Idle
        });

        session
            .start_gcode_job("square.gcode", b"G1 X10 F1200\nM2\n")
            .expect("arm job");
        assert_eq!(session.raw_state(), 4);

        // User presses physical button -> state 5 triggers automatic CancelReadyTask.
        mock.set_raw_state(5);
        let events = poll_until(&mut session, Duration::from_secs(2), |s, evs| {
            s.job_phase() == AliencellJobPhase::Preparing
                && evs
                    .iter()
                    .any(|e| matches!(e, AliencellSessionEvent::AutoCancelReadyTaskSent))
        });
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AliencellSessionEvent::AutoCancelReadyTaskSent))
        );
        assert!(
            mock.asked_commands()
                .contains(&"CancelReadyTask".to_string())
        );

        // Controller starts firing -> state 6 (Running), and elapsed task_exec_seconds (i64 ms) updates.
        mock.state().lock().unwrap().task_exec_ms = 17_500;
        mock.set_raw_state(6);
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.machine_state() == AliencellMachineState::Running
                && s.job_phase() == AliencellJobPhase::Running
                && s.task_exec_ms() == 17_500
        });

        // Controller finishes job -> state 2 (Idle).
        mock.set_raw_state(2);
        let done_events = poll_until(&mut session, Duration::from_secs(2), |s, evs| {
            s.machine_state() == AliencellMachineState::Idle
                && s.job_phase() == AliencellJobPhase::None
                && evs
                    .iter()
                    .any(|e| matches!(e, AliencellSessionEvent::JobCompleted { .. }))
        });
        assert!(
            done_events
                .iter()
                .any(|e| matches!(e, AliencellSessionEvent::JobCompleted { .. }))
        );
    }

    #[test]
    fn stop_cancels_armed_job_and_refuses_while_running_or_paused() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");

        // Arm a job (state 4) and cancel it cleanly before firing.
        session
            .start_gcode_job("armed.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm job");
        assert_eq!(
            session.machine_state(),
            AliencellMachineState::ArmedForButton
        );
        assert!(
            session.start_gcode_job("second.gcode", b"G1 X5\n").is_err(),
            "must refuse new job while armed"
        );

        let outcome = session.stop().expect("stop should disarm armed task");
        assert_eq!(outcome, AliencellStopOutcome::CancelledArmedTask);
        assert_eq!(session.machine_state(), AliencellMachineState::Idle);
        assert_eq!(session.job_phase(), AliencellJobPhase::None);
        assert!(
            mock.asked_commands()
                .contains(&"CancelReadyTask".to_string())
        );

        // Arm again and advance to Running (state 6).
        session
            .start_gcode_job("running.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm second job");
        mock.set_raw_state(5);
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.job_phase() == AliencellJobPhase::Preparing
        });
        mock.set_raw_state(6);
        poll_until(&mut session, Duration::from_secs(2), |s, _| {
            s.machine_state() == AliencellMachineState::Running
        });

        // Software stop MUST refuse with PhysicalStopRequired while running!
        let err = session
            .stop()
            .expect_err("stop MUST fail closed while running");
        assert!(matches!(err, AliencellError::PhysicalStopRequired));
        assert!(err.to_string().contains("physical button or power switch"));

        // Software stop MUST also refuse while paused by the machine button (states 7 & 9).
        for paused_state in [7, 9] {
            mock.set_raw_state(paused_state);
            poll_until(&mut session, Duration::from_secs(2), |s, _| {
                s.raw_state() == paused_state
            });
            let paused_err = session
                .stop()
                .expect_err("stop MUST fail closed while paused on machine");
            assert!(matches!(paused_err, AliencellError::PhysicalStopRequired));
        }
    }

    #[test]
    fn pause_resume_and_jog_fail_closed_as_unsupported_over_wifi() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");

        assert!(matches!(
            session.pause(),
            Err(AliencellError::UnsupportedOverWifi("Pause"))
        ));
        assert!(matches!(
            session.resume(),
            Err(AliencellError::UnsupportedOverWifi("Resume"))
        ));
        assert!(matches!(
            session.jog(10.0, 0.0, 3000.0),
            Err(AliencellError::UnsupportedOverWifi("Jog"))
        ));
    }

    #[test]
    fn stop_queries_live_state_when_cached_armed_state_is_stale_running() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");

        session
            .start_gcode_job("armed.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm job");
        assert_eq!(
            session.machine_state(),
            AliencellMachineState::ArmedForButton
        );

        // User presses the physical button and the laser transitions to Running (6),
        // but the PUB feed has not delivered state 6 to the session yet.
        {
            let state = mock.state();
            let mut guard = state.lock().unwrap();
            guard.suppress_feed_status = true;
            guard.raw_state = 6;
        }
        assert_eq!(
            session.machine_state(),
            AliencellMachineState::ArmedForButton
        );

        let err = session
            .stop()
            .expect_err("stop MUST query live GetAllInfo and fail closed while running");
        assert!(matches!(err, AliencellError::PhysicalStopRequired));
        assert_eq!(session.machine_state(), AliencellMachineState::Running);
        assert_eq!(session.job_phase(), AliencellJobPhase::Running);
        assert!(
            !mock
                .asked_commands()
                .contains(&"CancelReadyTask".to_string()),
            "must not send CancelReadyTask when live GetAllInfo reports Running"
        );
    }

    #[test]
    fn stop_fails_closed_when_cancel_ready_task_does_not_confirm_idle() {
        // Case 1: CancelReadyTask succeeds on the wire, but a concurrent button press
        // transitions the laser to Running (6) instead of Idle (2).
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");
        session
            .start_gcode_job("race-running.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm job");
        {
            let state = mock.state();
            let mut guard = state.lock().unwrap();
            guard.suppress_feed_status = true;
            guard.cancel_ready_task_next_state = Some(6);
        }

        let err = session
            .stop()
            .expect_err("stop MUST fail closed when CancelReadyTask races into Running");
        assert!(matches!(err, AliencellError::PhysicalStopRequired));
        assert_eq!(session.machine_state(), AliencellMachineState::Running);
        assert_eq!(session.job_phase(), AliencellJobPhase::Running);

        // Case 2: CancelReadyTask succeeds on the wire, but the controller stays Armed (4).
        let stuck_mock = VirtualAliencell::start().expect("start stuck mock server");
        let mut stuck_session =
            AliencellSession::connect_with_config(stuck_mock.host(), stuck_mock.config())
                .expect("connect stuck session");
        stuck_session
            .start_gcode_job("stuck-armed.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm stuck job");
        stuck_mock
            .state()
            .lock()
            .unwrap()
            .cancel_ready_task_next_state = Some(4);

        let stuck_err = stuck_session
            .stop()
            .expect_err("stop MUST fail closed if controller remains Armed (4)");
        assert!(matches!(stuck_err, AliencellError::PhysicalStopRequired));
        assert_eq!(
            stuck_session.machine_state(),
            AliencellMachineState::ArmedForButton
        );
    }

    #[test]
    fn stop_fails_closed_when_live_get_all_info_fails() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut config = mock.config();
        config.command_timeout = Duration::from_millis(150);
        config.connect_timeout = Duration::from_millis(150);
        let mut session =
            AliencellSession::connect_with_config(mock.host(), config).expect("connect session");
        session
            .start_gcode_job("drop.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm job");

        // Shut down mock so GetAllInfo fails on timeout/disconnect.
        drop(mock);
        std::thread::sleep(Duration::from_millis(120));

        let err = session
            .stop()
            .expect_err("stop MUST fail closed when GetAllInfo cannot confirm live state");
        assert!(matches!(err, AliencellError::PhysicalStopRequired));
    }

    #[test]
    fn stop_confirms_disarm_to_idle_and_reports_already_idle_when_idle() {
        let mock = VirtualAliencell::start().expect("start mock server");
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");

        assert_eq!(
            session
                .stop()
                .expect("idle stop should confirm AlreadyIdle"),
            AliencellStopOutcome::AlreadyIdle
        );

        session
            .start_gcode_job("clean-disarm.gcode", b"G1 X5 F1000\nM2\n")
            .expect("arm job");
        let outcome = session
            .stop()
            .expect("disarming 4 -> 2 should confirm CancelledArmedTask");
        assert_eq!(outcome, AliencellStopOutcome::CancelledArmedTask);
        assert_eq!(session.machine_state(), AliencellMachineState::Idle);
        assert_eq!(session.job_phase(), AliencellJobPhase::None);
    }

    #[test]
    fn capture_bed_photo_stitches_dual_cameras_and_falls_back_to_combined() {
        let mut left_jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut left_jpg)
            .encode_image(&image::RgbImage::from_pixel(
                3200,
                2200,
                image::Rgb([210, 40, 40]),
            ))
            .unwrap();
        let mut right_jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut right_jpg)
            .encode_image(&image::RgbImage::from_pixel(
                3200,
                2200,
                image::Rgb([40, 40, 210]),
            ))
            .unwrap();
        let mut combined_jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut combined_jpg)
            .encode_image(&image::RgbImage::from_pixel(
                64,
                48,
                image::Rgb([40, 200, 40]),
            ))
            .unwrap();

        // Dual-camera wide bed (610 x 465 mm) stitches left_out.jpg + right_out.jpg.
        let mock = VirtualAliencell::start().expect("start mock server");
        {
            let state = mock.state();
            let mut guard = state.lock().unwrap();
            guard.named_photos.insert("left_out.jpg".into(), left_jpg);
            guard.named_photos.insert("right_out.jpg".into(), right_jpg);
            guard
                .named_photos
                .insert("combined.jpg".into(), combined_jpg.clone());
        }
        let mut session = AliencellSession::connect_with_config(mock.host(), mock.config())
            .expect("connect session");
        let photo = session
            .capture_bed_photo(610.0, 465.0, 0.25, Duration::from_secs(5))
            .expect("dual camera capture");
        assert!(photo.stitched_dual_camera);
        assert!(mock.asked_commands().contains(&"TakePhoto".to_string()));
        let img = image::load_from_memory(&photo.jpeg_bytes)
            .expect("valid jpeg")
            .to_rgb8();
        assert_eq!((img.width(), img.height()), (153, 116));

        // Single-camera narrow bed (E1: 305 x 305 mm) uses combined.jpg via photo_over_bed.
        let e1_photo = session
            .capture_bed_photo(305.0, 305.0, 0.5, Duration::from_secs(5))
            .expect("single camera capture");
        assert!(!e1_photo.stitched_dual_camera);
        let e1_img = image::load_from_memory(&e1_photo.jpeg_bytes)
            .expect("valid jpeg")
            .to_rgb8();
        assert_eq!((e1_img.width(), e1_img.height()), (153, 153));

        // Wide bed without left_out/right_out falls back cleanly to combined.jpg.
        {
            let state = mock.state();
            let mut guard = state.lock().unwrap();
            guard.named_photos.clear();
            guard
                .named_photos
                .insert("combined.jpg".into(), combined_jpg);
        }
        let fallback = session
            .capture_bed_photo(610.0, 465.0, 0.25, Duration::from_secs(5))
            .expect("fallback combined capture");
        assert!(!fallback.stitched_dual_camera);
    }
}
