//! Native transport and product-flow tests using local sockets, never a laser.
use crate::{
    ServiceContext,
    ops::{machine, planning},
    runtime::MachineSessionHandle,
    xtool_d1_runtime::{ReqwestD1NetworkIo, XToolD1RuntimeSession},
};
use beambench_common::{
    AnchorPoint, JobState, StartFromMode,
    geometry::{Bounds, Point2D},
};
use beambench_core::{
    AppSettings, MachineProfile, ObjectData, Project, ProjectObject, WorkspaceOrigin,
    object::ShapeKind,
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    working: u8,
    events: VecDeque<String>,
    file: Vec<u8>,
    requests: Vec<String>,
    uploads: Vec<String>,
    close_status: bool,
    ignore_stop: bool,
    upload_hook: Option<Box<dyn FnOnce() + Send>>,
    corrupt_readback: bool,
}
struct Emulator {
    state: Arc<Mutex<State>>,
    stopped: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
    http_port: u16,
    status_port: u16,
}
impl Emulator {
    fn new() -> Self {
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let http_port = http.local_addr().unwrap().port();
        http.set_nonblocking(true).unwrap();
        let ws = TcpListener::bind("127.0.0.1:0").unwrap();
        let status_port = ws.local_addr().unwrap().port();
        ws.set_nonblocking(true).unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let stopped = Arc::new(AtomicBool::new(false));
        let data = state.clone();
        let done = stopped.clone();
        let http_thread = std::thread::spawn(move || {
            while !done.load(Ordering::Acquire) {
                let (mut stream, _) = match http.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 2048];
                let header_end = loop {
                    let n = stream.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(i) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&bytes[..header_end]).to_string();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                assert!(length < 1024 * 1024);
                while bytes.len() < header_end + length {
                    let n = stream.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                }
                let path = headers
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap();
                let mut m = data.lock().unwrap();
                m.requests.push(path.into());
                let body = match path {
                    "/getmachinetype" => br#"{"result":"ok","type":"xTool D1Pro"}"#.to_vec(),
                    "/getlaserpowerinfo" => br#"{"result":"ok","type":0,"power":10}"#.to_vec(),
                    "/system?action=version" => {
                        br#"{"result":"ok","version":"V40.31.006.01 B2"}"#.to_vec()
                    }
                    "/peripherystatus" => br#"{"result":"ok","sdCard":1}"#.to_vec(),
                    "/system?action=get_working_sta" => {
                        format!("{{\"result\":\"ok\",\"working\":\"{}\"}}", m.working).into_bytes()
                    }
                    "/progress" => br#"{"progress":100,"working":1000,"line":0}"#.to_vec(),
                    "/cnc/data?filetype=1" => {
                        let payload =
                            String::from_utf8(bytes[header_end..header_end + length].to_vec())
                                .unwrap();
                        let file = payload
                            .split_once("\r\n\r\n")
                            .unwrap()
                            .1
                            .rsplit_once("\r\n--")
                            .unwrap()
                            .0
                            .to_string();
                        m.file = file.as_bytes().to_vec();
                        m.uploads.push(file);
                        m.events.push_back("ok:WORKING_ONLINE_READY".into());
                        if let Some(hook) = m.upload_hook.take() {
                            hook();
                        }
                        br#"{"result":"ok"}"#.to_vec()
                    }
                    "/tmp.gcode" => {
                        if m.corrupt_readback {
                            m.corrupt_readback = false;
                            b"unverified".to_vec()
                        } else {
                            m.file.clone()
                        }
                    }
                    "/cnc/data?action=stop" => {
                        if !m.ignore_stop {
                            m.working = 0;
                            m.events.push_back("WORK_STOPPED".into());
                            m.events.push_back("ok:IDLE".into());
                        }
                        br#"{"result":"ok"}"#.to_vec()
                    }
                    "/delete?file=/tmp.gcode" => {
                        m.file.clear();
                        br#"{"result":"ok"}"#.to_vec()
                    }
                    "/ping" | "/cmd?cmd=M9+S0+N0" => br#"{"result":"ok"}"#.to_vec(),
                    _ => panic!("Unexpected native request {path}"),
                };
                drop(m);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let data = state.clone();
        let done = stopped.clone();
        let status_thread = std::thread::spawn(move || {
            let stream = loop {
                match ws.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if done.load(Ordering::Acquire) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            // Accepted sockets inherit nonblocking mode on some platforms.
            // The HTTP upgrade must finish before the event loop starts.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket.get_mut().set_nonblocking(true).unwrap();
            while !done.load(Ordering::Acquire) {
                let mut m = data.lock().unwrap();
                if m.close_status {
                    let _ = socket.close(None);
                    return;
                }
                let event = m.events.pop_front();
                drop(m);
                if let Some(event) = event
                    && socket
                        .send(tungstenite::Message::Text(event.into()))
                        .is_err()
                {
                    return;
                }
                match socket.read() {
                    Ok(tungstenite::Message::Ping(_)) => {
                        let _ = socket.flush();
                    }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return,
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Self {
            state,
            stopped,
            threads: vec![http_thread, status_thread],
            http_port,
            status_port,
        }
    }
    fn session(&self) -> XToolD1RuntimeSession {
        let io =
            ReqwestD1NetworkIo::with_status_port("127.0.0.1", self.http_port, self.status_port)
                .unwrap();
        XToolD1RuntimeSession::from_io("127.0.0.1", self.http_port, io).unwrap()
    }
    fn running(&self) {
        let mut m = self.state.lock().unwrap();
        m.working = 2;
        m.events.push_back("ok:WORKING_OFFLINE".into());
    }
    fn complete(&self) {
        let mut m = self.state.lock().unwrap();
        m.working = 0;
        m.events.push_back("ok:IDLE".into());
    }
}
impl Drop for Emulator {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        for t in self.threads.drain(..) {
            let result = t.join();
            if !std::thread::panicking() {
                assert!(result.is_ok(), "D1 emulator worker failed");
            }
        }
    }
}
fn context(emulator: &Emulator) -> ServiceContext {
    context_for_session(emulator.session())
}
pub(crate) fn context_for_session(session: XToolD1RuntimeSession) -> ServiceContext {
    let profile = MachineProfile {
        bed_width_mm: 430.0,
        bed_height_mm: 400.0,
        origin: WorkspaceOrigin::TopLeft,
        firmware_type: "xtool_d1".into(),
        use_g0_for_overscan: false,
        ..Default::default()
    };
    let ctx = ServiceContext::with_settings(AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile],
        ..Default::default()
    });
    let mut project = Project::new("D1 asymmetric frame");
    project.start_from = StartFromMode::CurrentPosition;
    project.job_origin = AnchorPoint::Center;
    project.workspace.origin = WorkspaceOrigin::TopLeft;
    let layer = project.ensure_default_layer();
    project.layers[0].entries[0].power_percent = 25.0;
    project.layers[0].entries[0].speed_mm_min = 1000.0;
    project.add_object(ProjectObject::new(
        "Rectangle",
        layer,
        Bounds::new(Point2D::new(10.0, 20.0), Point2D::new(30.0, 50.0)),
        ObjectData::Shape {
            kind: ShapeKind::Rectangle,
            width: 20.0,
            height: 30.0,
            corner_radius: 0.0,
        },
    ));
    *ctx.project.lock().unwrap() = Some(project);
    *ctx.session.lock().unwrap() = Some(MachineSessionHandle::XToolD1(session));
    ctx
}
pub(crate) fn wait_state(ctx: &ServiceContext, expected: JobState) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let progress = machine::tick_job(ctx)
            .unwrap()
            .expect("job ended before the expected state");
        assert!(
            !matches!(progress.state, JobState::Failed | JobState::Cancelled)
                || progress.state == expected,
            "{progress:?}"
        );
        if progress.state == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "expected {expected:?}, got {progress:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn d1_native_sockets_require_completed_frame_then_upload_real_planner_output() {
    let emulator = Emulator::new();
    let ctx = context(&emulator);
    assert!(
        planning::prepare_gcode_export(&ctx, &planning::SessionJobOptions::default())
            .err()
            .unwrap()
            .message
            .contains("native files")
    );
    assert!(machine::start_job(&ctx).is_err());
    assert!(emulator.state.lock().unwrap().uploads.is_empty());
    let frame = machine::frame_job(&ctx, "rectangular", &[], true, None).unwrap();
    assert_eq!(frame.state, JobState::ReadyToRun);
    let frame_text = emulator.state.lock().unwrap().uploads[0].clone();
    assert!(frame_text.contains("G92 X10.000 Y15.000"), "{frame_text}");
    assert!(
        frame_text
            .lines()
            .filter(|line| line.starts_with("G1"))
            .flat_map(|line| line.split_whitespace())
            .filter_map(|word| word.strip_prefix('S'))
            .all(|s| s == "0")
    );
    emulator.running();
    wait_state(&ctx, JobState::Running);
    assert!(ctx.relative_frame_confirmation.lock().unwrap().is_none());
    emulator.complete();
    wait_state(&ctx, JobState::Completed);
    assert!(ctx.relative_frame_confirmation.lock().unwrap().is_some());
    let job = machine::start_job_with_options_confirming_advisories(
        &ctx,
        &planning::SessionJobOptions::default(),
        true,
    )
    .unwrap();
    assert_eq!(job.state, JobState::ReadyToRun);
    let text = emulator.state.lock().unwrap().uploads[1].clone();
    assert!(text.contains("S250"), "{text}");
    assert!(text.contains("G92 X10.000 Y15.000"), "{text}");
    machine::cancel_job(&ctx).unwrap();
    assert!(emulator.state.lock().unwrap().file.is_empty());
    assert!(ctx.relative_frame_confirmation.lock().unwrap().is_none());
}
#[test]
fn d1_status_close_cancels_pending_owned_file_and_never_confirms_frame() {
    let emulator = Emulator::new();
    let ctx = context(&emulator);
    machine::frame_job(&ctx, "rectangular", &[], false, None).unwrap();
    emulator.state.lock().unwrap().close_status = true;
    wait_state(&ctx, JobState::Failed);
    assert!(ctx.relative_frame_confirmation.lock().unwrap().is_none());
    assert!(emulator.state.lock().unwrap().file.is_empty());
    assert!(
        emulator
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|path| path == "/cmd?cmd=M9+S0+N0")
    );
}
#[test]
fn d1_independent_stop_does_not_need_the_status_socket_or_a_session() {
    let emulator = Emulator::new();
    crate::xtool_d1_runtime::send_independent_stop("127.0.0.1", emulator.http_port).unwrap();
    assert_eq!(
        emulator.state.lock().unwrap().requests,
        vec!["/cnc/data?action=stop", "/cmd?cmd=M9+S0+N0"]
    );
}

#[test]
fn d1_emergency_stop_rechecks_idle_and_rejects_an_ineffective_stop() {
    for ignore_stop in [false, true] {
        let emulator = Emulator::new();
        let mut session = emulator.session();
        let baseline = emulator.state.lock().unwrap().requests.len();
        // Simulate a physical start that has not reached the status reader.
        {
            let mut state = emulator.state.lock().unwrap();
            state.working = 2;
            state.ignore_stop = ignore_stop;
        }
        assert_eq!(session.emergency_stop().is_err(), ignore_stop);
        let state = emulator.state.lock().unwrap();
        let requests = &state.requests[baseline..];
        for path in [
            "/cnc/data?action=stop",
            "/cmd?cmd=M9+S0+N0",
            "/system?action=get_working_sta",
        ] {
            assert!(requests.iter().any(|request| request == path));
        }
    }
}

#[test]
fn d1_interrupted_uploads_never_publish_a_ready_job_or_frame_proof() {
    for actual_job in [false, true] {
        let emulator = Emulator::new();
        let ctx = Arc::new(context(&emulator));
        if actual_job {
            machine::frame_job(&ctx, "rectangular", &[], false, None).unwrap();
            emulator.running();
            wait_state(&ctx, JobState::Running);
            emulator.complete();
            wait_state(&ctx, JobState::Completed);
        }
        let interrupted = Arc::clone(&ctx);
        emulator.state.lock().unwrap().upload_hook = Some(Box::new(move || {
            interrupted
                .emergency_stop_generation
                .fetch_add(1, Ordering::AcqRel);
        }));
        let result = if actual_job {
            machine::start_job_with_options_confirming_advisories(
                &ctx,
                &planning::SessionJobOptions::default(),
                true,
            )
        } else {
            machine::frame_job(&ctx, "rectangular", &[], false, None)
        };
        assert!(result.is_err());
        assert!(ctx.job.lock().unwrap().is_none());
        assert!(ctx.relative_frame_confirmation.lock().unwrap().is_none());
        assert!(emulator.state.lock().unwrap().file.is_empty());
    }
}
#[test]
fn d1_unverified_upload_is_stopped_and_owned_file_is_removed() {
    let emulator = Emulator::new();
    let mut session = emulator.session();
    emulator.state.lock().unwrap().corrupt_readback = true;
    let job = beambench_xtool::D1CompiledJob {
        gcode: "M17 S1\nG1 S0\nM18\n".into(),
        line_count: 3,
    };
    assert!(session.upload_job(&job).is_err());
    let state = emulator.state.lock().unwrap();
    assert_eq!(state.uploads.len(), 1);
    assert!(state.file.is_empty());
    assert!(
        state
            .requests
            .iter()
            .any(|path| path == "/cmd?cmd=M9+S0+N0")
    );
}

#[test]
fn d1_frame_refused_before_upload_does_not_stop_someone_elses_job() {
    let emulator = Emulator::new();
    let ctx = context(&emulator);
    let baseline = emulator.state.lock().unwrap().requests.len();
    emulator.state.lock().unwrap().working = 2;
    assert!(machine::frame_job(&ctx, "rectangular", &[], false, None).is_err());
    assert!(ctx.session.lock().unwrap().is_some());
    let state = emulator.state.lock().unwrap();
    assert!(state.uploads.is_empty());
    assert!(
        !state.requests[baseline..]
            .iter()
            .any(|path| path.starts_with("/cnc/data?action=") || path.starts_with("/cmd?"))
    );
}

/// What the "machine disconnected" event told the user about the stop.
/// The outer `None` means no such event was sent.
fn disconnect_stop_warning(
    events: &mut tokio::sync::broadcast::Receiver<String>,
) -> Option<Option<String>> {
    let mut warning = None;
    while let Ok(raw) = events.try_recv() {
        let event: serde_json::Value = serde_json::from_str(&raw).unwrap();
        if event["type"] == "machine.disconnected" {
            warning = Some(event["payload"]["stop_warning"].as_str().map(str::to_owned));
        }
    }
    warning
}

fn context_with_a_running_job(emulator: &Emulator) -> ServiceContext {
    let ctx = context(emulator);
    machine::frame_job(&ctx, "rectangular", &[], false, None).unwrap();
    emulator.running();
    wait_state(&ctx, JobState::Running);
    ctx
}

#[test]
fn d1_disconnect_during_a_job_stops_the_machine_and_gives_no_warning() {
    let emulator = Emulator::new();
    let ctx = context_with_a_running_job(&emulator);
    let mut events = ctx.events.subscribe();

    machine::disconnect_machine(&ctx).unwrap();

    assert_eq!(emulator.state.lock().unwrap().working, 0);
    assert!(ctx.session.lock().unwrap().is_none());
    // The D1 was stopped, so nothing tells the user it is still running.
    assert_eq!(disconnect_stop_warning(&mut events), Some(None));
}

#[test]
fn d1_disconnect_during_a_job_reports_a_stop_that_did_not_take() {
    let emulator = Emulator::new();
    let ctx = context_with_a_running_job(&emulator);
    emulator.state.lock().unwrap().ignore_stop = true;
    let mut events = ctx.events.subscribe();

    machine::disconnect_machine(&ctx).unwrap();

    // Disconnect still releases the session, and says the machine may be running.
    assert!(ctx.session.lock().unwrap().is_none());
    let warning = disconnect_stop_warning(&mut events)
        .flatten()
        .expect("an unconfirmed stop must be reported");
    assert!(
        warning.starts_with("[emergency_stop_unconfirmed]"),
        "{warning}"
    );
    assert!(warning.contains("still active after stop"), "{warning}");
    assert!(!warning.contains("M1"), "{warning}");
}

#[test]
fn d1_connection_lost_while_the_machine_is_busy_reports_a_stop_that_did_not_take() {
    let emulator = Emulator::new();
    let ctx = context(&emulator);
    // Work started at the machine, not by a job of ours.
    emulator.running();
    let deadline = Instant::now() + Duration::from_secs(3);
    while machine::machine_status(&ctx).unwrap().run_state
        != beambench_common::machine::MachineRunState::Run
    {
        assert!(Instant::now() < deadline, "the D1 never reported busy");
        std::thread::sleep(Duration::from_millis(10));
    }
    {
        let mut state = emulator.state.lock().unwrap();
        state.close_status = true;
        state.ignore_stop = true;
    }
    let mut events = ctx.events.subscribe();
    let deadline = Instant::now() + Duration::from_secs(5);
    while machine::session_state(&ctx).unwrap() != beambench_common::SessionState::Disconnected {
        assert!(Instant::now() < deadline, "the lost link was never noticed");
        std::thread::sleep(Duration::from_millis(10));
    }

    let warning = disconnect_stop_warning(&mut events)
        .flatten()
        .expect("an unconfirmed stop must be reported");
    assert!(
        warning.starts_with("[emergency_stop_unconfirmed]"),
        "{warning}"
    );
    assert!(warning.contains("still active after stop"), "{warning}");
}

#[test]
fn d1_connection_lost_while_idle_gives_no_stop_warning() {
    let emulator = Emulator::new();
    let ctx = context(&emulator);
    machine::machine_status(&ctx).unwrap();
    emulator.state.lock().unwrap().close_status = true;
    let mut events = ctx.events.subscribe();
    let deadline = Instant::now() + Duration::from_secs(5);
    while machine::session_state(&ctx).unwrap() != beambench_common::SessionState::Disconnected {
        assert!(Instant::now() < deadline, "the lost link was never noticed");
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(disconnect_stop_warning(&mut events), Some(None));
}

#[test]
fn d1_crosshair_offset_shifts_burn_relative_to_frame_and_invalidates_changed_offset() {
    for (ox, oy, expected_burn_g92) in [
        (-16.0, 0.0, "G92 X26.000 Y15.000"),
        (0.0, -21.0, "G92 X10.000 Y36.000"),
    ] {
        let emulator = Emulator::new();
        let ctx = context(&emulator);
        {
            let mut settings = ctx.settings.lock().unwrap();
            let profile = &mut settings.machine_profiles[0];
            profile.enable_laser_offset = true;
            profile.laser_offset_x = ox;
            profile.laser_offset_y = oy;
        }

        // Laser-off frame stays anchored at the crosshair pointer origin (0, 0).
        let frame = machine::frame_job(&ctx, "rectangular", &[], false, None).unwrap();
        assert_eq!(frame.state, JobState::ReadyToRun);
        let frame_text = emulator.state.lock().unwrap().uploads[0].clone();
        assert!(frame_text.contains("G92 X10.000 Y15.000"), "{frame_text}");
        assert!(
            frame_text.ends_with("G1 S0\nG0 X10.000 Y15.000\nM18\n"),
            "{frame_text}"
        );
        emulator.running();
        wait_state(&ctx, JobState::Running);
        emulator.complete();
        wait_state(&ctx, JobState::Completed);

        // Burn shifts by (ox, oy) relative to the crosshair framing origin,
        // while keeping file coordinates nonnegative via G92 and returning to crosshair (0, 0).
        let job = machine::start_job_with_options_confirming_advisories(
            &ctx,
            &planning::SessionJobOptions::default(),
            true,
        )
        .unwrap();
        assert_eq!(job.state, JobState::ReadyToRun);
        let burn_text = emulator.state.lock().unwrap().uploads[1].clone();
        assert!(burn_text.contains(expected_burn_g92), "{burn_text}");
        assert!(burn_text.contains("S250"), "{burn_text}");
        assert!(
            burn_text.contains("G0 X0.000 Y0.000"),
            "expected nonnegative burn geometry: {burn_text}"
        );
        // Changing the pointer offset invalidates the frame proof after cancellation.
        machine::cancel_job(&ctx).unwrap();
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.machine_profiles[0].laser_offset_x = ox - 1.0;
        }
        assert!(machine::start_job(&ctx).is_err());
    }
}

#[test]
fn d1_crosshair_offset_fails_closed_when_shifted_motion_exceeds_bed() {
    let emulator = Emulator::new();
    let ctx = context(&emulator);
    {
        let mut project_guard = ctx.project.lock().unwrap();
        let project = project_guard.as_mut().unwrap();
        // Match the D1 Pro stock bed so the 420 mm rectangle fits unshifted
        // ([-420..0] on 430 mm bed), but with -16 mm X crosshair offset burn
        // travel needs [-436..0] = 436 mm > 430 mm.
        project.workspace.bed_width_mm = 430.0;
        project.workspace.bed_height_mm = 400.0;
        project.job_origin = AnchorPoint::TopRight;
        project.objects.clear();
        let layer = project.layers[0].id;
        project.add_object(ProjectObject::new(
            "WideRect",
            layer,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(420.0, 30.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 420.0,
                height: 30.0,
                corner_radius: 0.0,
            },
        ));
    }
    {
        let mut settings = ctx.settings.lock().unwrap();
        let profile = &mut settings.machine_profiles[0];
        profile.enable_laser_offset = true;
        profile.laser_offset_x = -16.0;
        profile.laser_offset_y = 0.0;
    }

    let frame_err = machine::frame_job(&ctx, "rectangular", &[], false, None)
        .err()
        .expect("shifted burn travel exceeding 430 mm bed must fail closed on Frame");
    assert!(
        frame_err.message.contains("exceeds the stock workspace"),
        "{frame_err}"
    );
    let preflight_err =
        machine::run_preflight_check_with_options(&ctx, &planning::SessionJobOptions::default())
            .err()
            .expect("shifted burn travel exceeding 430 mm bed must fail closed on Preflight");
    assert!(
        preflight_err
            .message
            .contains("exceeds the stock workspace"),
        "{preflight_err}"
    );
    assert!(emulator.state.lock().unwrap().uploads.is_empty());
}
