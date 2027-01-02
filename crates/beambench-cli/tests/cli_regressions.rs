//! Exercise the shipped command parser, HTTP client, files, JSON and exit codes.
//! Every API listener and settings directory is private to its test.
use beambench_common::geometry::{Bounds, Point2D};
use beambench_common::machine::{JobProgress, PreflightOutcome, PreflightReport};
use beambench_core::{
    AppSettings, Layer, MachineProfile, ObjectData, OperationType, Project, ProjectObject,
    ShapeKind,
};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

struct Sandbox(tempfile::TempDir);

#[test]
fn bsl_height_lookup_reads_the_local_calibration_without_an_api_host() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.path().join("hcalib.cfg");
    std::fs::write(
        path,
        "[HCALIB]\nPoint2=23,10,6\nPoint0=19,40,0\nPointCount=3\nPoint1=20,30,2\n",
    )
    .unwrap();
    let args = ["camera", "inspect-bsl-height", "hcalib.cfg", "--json"];
    let summary = json_output(&sandbox.run(&args), 0);
    assert_eq!(summary["point_count"], 3);
    assert_eq!(summary["image_row_range_px"], json!([10.0, 40.0]));
    assert_eq!(summary["table_height_range_mm"], json!([0.0, 6.0]));
    assert!(summary["row_lookup"].is_null());
    for (y, x, h) in [("40", 19.0, 0.0), ("20", 21.5, 4.0), ("10", 23.0, 6.0)] {
        let mut args = args.to_vec();
        args.extend(["--row-px", y]);
        let row = &json_output(&sandbox.run(&args), 0)["row_lookup"];
        assert_eq!(row["reference_x_px"], x);
        assert_eq!(row["table_height_mm"], h);
    }
    let mut outside = args.to_vec();
    outside.extend(["--row-px", "41"]);
    assert!(!sandbox.run(&outside).status.success());
}

#[test]
fn bsl_frame_rehearsal_uses_workspace_origin_and_ends_at_center_offline() {
    let sandbox = Sandbox::new();
    let (mut project, _) = sandbox.project();
    project.start_from = beambench_common::StartFromMode::AbsoluteCoords;
    project.workspace.bed_width_mm = 100.0;
    project.workspace.bed_height_mm = 100.0;
    project.workspace.origin = beambench_core::WorkspaceOrigin::BottomLeft;
    let args = ["machine", "rehearse-bsl-frame", "input.lzrproj", "--json"];
    sandbox.save_project(&project);
    let frame = json_output(&sandbox.run(&args), 0);
    assert_eq!(frame["width_mm"], 20.0);
    assert_eq!(frame["height_mm"], 20.0);
    assert_eq!(frame["outline_center_mm"], json!({"x":-30., "y":30.}));
    assert_eq!(frame["speed_mm_min"], 600.0);
    let jumps = frame["jumps_from_center_mm"].as_array().unwrap();
    assert_eq!(jumps.len(), 6);
    assert_eq!(jumps[0], json!({"x": -40.0, "y": 40.0}));
    assert_eq!(jumps[4], jumps[0]);
    assert_eq!(jumps[5], json!({"x": 0.0, "y": 0.0}));
    let calls = frame["sdk_calls"].as_array().unwrap();
    let move_count = frame["mirror_move_count"].as_u64().unwrap() as usize;
    assert_eq!(move_count, 388);
    assert_eq!(calls.len(), move_count + 4);
    assert_eq!(calls[0], json!({"operation":"disable_output"}));
    assert_eq!(calls[1], json!({"operation":"begin_list"}));
    assert_eq!(
        calls[2],
        json!({"operation":"set_jump_speed","mm_per_second":10.0})
    );
    let mut previous = Point2D::zero();
    let mut corners = jumps.iter();
    let mut corner = corners.next();
    for call in &calls[3..3 + move_count] {
        assert_eq!(call["operation"], "jump_absolute");
        let point = Point2D::new(
            call["x_mm"].as_f64().unwrap(),
            call["y_mm"].as_f64().unwrap(),
        );
        assert!(previous.distance_to(&point) <= 0.5 + 1e-10);
        if corner.is_some_and(|c| c["x"] == call["x_mm"] && c["y"] == call["y_mm"]) {
            corner = corners.next();
        }
        previous = point;
    }
    assert!(corner.is_none());
    assert_eq!(previous, Point2D::zero());
    assert_eq!(calls.last().unwrap(), &json!({"operation":"end_list"}));
    project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
    sandbox.save_project(&project);
    assert_eq!(
        json_output(&sandbox.run(&args), 0)["jumps_from_center_mm"][0]["y"],
        -40.0
    );
    project.workspace.bed_width_mm = 15.0;
    sandbox.save_project(&project);
    assert!(!sandbox.run(&args).status.success());
    project.workspace.bed_width_mm = 100.0;
    project.layers[0].enabled = false;
    sandbox.save_project(&project);
    assert!(!sandbox.run(&args).status.success());
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("automation-permissions.json"),
            r#"{"level":"full","overrides":{"record":"confirm","submit":"confirm"}}"#,
        )
        .unwrap();
        Self(dir)
    }

    fn settings(&self, settings: &AppSettings) {
        std::fs::write(
            self.0.path().join("settings.json"),
            serde_json::to_vec(settings).unwrap(),
        )
        .unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with_token(args, "")
    }

    fn run_with_token(&self, args: &[&str], token: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_beambench-cli"))
            .args(args)
            // This is the shipped CLI, not a nextest test process. It must use
            // the deliberately supplied application sandbox below.
            .env_remove("NEXTEST_EXECUTION_MODE")
            .env_remove("BEAMBENCH_API_URL")
            .current_dir(self.0.path())
            .env("BEAMBENCH_CONFIG_DIR", self.0.path())
            .env("BEAMBENCH_DATA_DIR", self.0.path().join("data"))
            .env("BEAMBENCH_API_TOKEN", token)
            // A local API request must bypass inherited proxy configuration.
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("ALL_PROXY", "http://127.0.0.1:1")
            .env("NO_PROXY", "")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Schema output exceeds a pipe buffer. Drain both streams while the
        // child is running so the deadline measures the CLI itself.
        fn drain(mut stream: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                stream.read_to_end(&mut bytes).unwrap();
                bytes
            })
        }
        let stdout = drain(child.stdout.take().unwrap());
        let stderr = drain(child.stderr.take().unwrap());
        let deadline = Instant::now() + Duration::from_secs(15);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!(
                    "CLI did not finish: {args:?}: {}",
                    String::from_utf8_lossy(&stderr.join().unwrap())
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Output {
            status: child.wait().unwrap(),
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    }

    fn project(&self) -> (Project, MachineProfile) {
        let profile = MachineProfile {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            s_value_max: 200,
            use_constant_power: true,
            ..Default::default()
        };
        let mut project = Project::new("CLI regression");
        project.machine_profile_id = Some(profile.id);
        let mut layer = Layer::new("Cut", OperationType::Line);
        layer.entries[0].power_percent = 50.0;
        project.add_object(ProjectObject::new(
            "rectangle",
            layer.id,
            Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(30.0, 30.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 20.0,
                height: 20.0,
                corner_radius: 0.0,
            },
        ));
        project.layers.push(layer);
        self.save_project(&project);
        self.settings(&AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile.clone()],
            ..Default::default()
        });
        (project, profile)
    }

    fn save_project(&self, project: &Project) {
        beambench_project::save_project(project, &self.0.path().join("input.lzrproj")).unwrap();
    }
}

#[derive(Clone, Debug)]
struct Request {
    method: String,
    path: String,
    body: Value,
    authorization: Option<String>,
}
struct Reply {
    status: u16,
    body: String,
    truncate: bool,
}
fn reply(status: u16, body: Value) -> Reply {
    Reply {
        status,
        body: body.to_string(),
        truncate: false,
    }
}

#[test]
fn shipped_cli_edits_previews_exports_and_undoes_against_real_api() {
    let sandbox = Sandbox::new();
    let (project, profile) = sandbox.project();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let settings = AppSettings {
        api_port: listener.local_addr().unwrap().port(),
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile],
        ..Default::default()
    };
    sandbox.settings(&settings);
    let api_config = beambench_api::ApiConfig::from_settings(&settings);
    let ctx = Arc::new(beambench_service::ServiceContext::with_settings(settings));
    *ctx.project.lock().unwrap() = Some(project.clone());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let api = beambench_api::server::ApiServer::new(api_config, ctx.clone()).with_permissions(
        beambench_api::permissions::Owner::new(beambench_api::permissions::Policy {
            level: beambench_api::permissions::Level::Full,
            ..Default::default()
        }),
    );
    let server = runtime.spawn(async move {
        api.run_with_listener(listener).await.unwrap();
    });
    let state = json_output(&sandbox.run(&["agent", "state", "--compact", "--json"]), 0);
    let catalog = json_output(&sandbox.run(&["agent", "capabilities", "--json"]), 0);
    assert_eq!(state["client"]["features"], catalog["client"]["features"]);
    assert_eq!(state["client"]["warnings"], json!([]));
    assert_eq!(state["client"]["git_sha"], state["client"]["host_git_sha"]);
    std::fs::write(sandbox.0.path().join("height.json"), r#"{"value":3}"#).unwrap();
    json_output(
        &sandbox.run(&[
            "project",
            "edit",
            "set-material-height",
            "--input",
            "height.json",
            "--json",
        ]),
        0,
    );
    assert_eq!(
        ctx.project
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .material_height_mm,
        Some(3.0)
    );
    let preview = json_output(&sandbox.run(&["preview", "current", "--json"]), 0);
    assert!(preview["preview"].is_object());
    json_output(
        &sandbox.run(&["export", "gcode-current", "live.gcode", "--json"]),
        0,
    );
    assert!(
        std::fs::read_to_string(sandbox.0.path().join("live.gcode"))
            .unwrap()
            .contains("M5")
    );
    json_output(&sandbox.run(&["project", "undo", "--json"]), 0);
    assert_eq!(
        ctx.project
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .material_height_mm,
        None
    );
    assert_eq!(
        ctx.project.lock().unwrap().as_ref().unwrap().objects,
        project.objects
    );
    let schema = json_output(
        &sandbox.run(&["actions", "schema", "pin_point", "--json"]),
        0,
    );
    assert_eq!(schema["desktop"], false);
    assert!(
        schema["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["name"] == "apply_pin_point_boundary")
    );
    std::fs::write(
        sandbox.0.path().join("guide.json"),
        r#"{"mode":"rectangle","points":[[5,5],[50,50]]}"#,
    )
    .unwrap();
    for verb in ["validate", "run"] {
        let result = json_output(
            &sandbox.run(&[
                "desktop",
                verb,
                "apply_pin_point_boundary",
                "--input",
                "guide.json",
                "--json",
            ]),
            0,
        );
        if verb == "validate" {
            assert_eq!(result["valid"], true);
            assert_eq!(
                ctx.project.lock().unwrap().as_ref().unwrap().objects,
                project.objects
            );
        } else {
            assert!(result["layer_id"].is_string());
            assert_eq!(
                ctx.project.lock().unwrap().as_ref().unwrap().objects.len(),
                project.objects.len() + 1
            );
        }
    }
    server.abort();
}

#[test]
fn connections_only_forward_motion_on_the_command_that_authorized_it() {
    let sandbox = Sandbox::new();
    let connected = json!({"status":"connected"});
    let skipped = json!({"status":"connected","home_on_connect_skipped":true});
    let api = MockApi::new(
        &sandbox,
        vec![
            reply(200, skipped.clone()),
            reply(200, connected.clone()),
            reply(200, skipped.clone()),
            reply(200, connected),
            reply(200, skipped),
        ],
    );
    for (args, confirmed) in [
        (vec!["connect", "--port", "test"], false),
        (vec!["connect-serial", "--port", "test"], true),
        (vec!["connect-network", "--host", "test"], false),
        (
            vec!["continue-controller", "attempt", "--controller", "grbl"],
            true,
        ),
        (vec!["connect-candidate", "id"], false),
    ] {
        let mut command = vec!["machine"];
        command.extend(args);
        if confirmed {
            command.push("--confirm-motion");
        }
        let output = sandbox.run(&command);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).contains("machine home --confirm-motion"),
            !confirmed
        );
        assert_eq!(
            api.requests().last().unwrap().body["confirm_motion"],
            confirmed
        );
    }
}

#[test]
fn current_session_start_uses_no_reconnect_and_forwards_selection_and_advisories() {
    let sandbox = Sandbox::new();
    let api = MockApi::new(&sandbox, vec![reply(200, json!({"started":true}))]);
    json_output(
        &sandbox.run(&[
            "job",
            "start",
            "--selected-ids",
            "one,two",
            "--use-selection-origin",
            "--confirm-advisories",
            "--confirm-motion",
            "--confirm-laser-on",
            "--json",
        ]),
        0,
    );
    let requests = api.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/v1/jobs/start");
    assert_eq!(
        requests[0].body,
        json!({"cut_selected_graphics":true,"use_selection_origin":true,"selected_object_ids":["one","two"],"confirm_motion":true,"confirm_laser_on":true,"confirm_advisories":true})
    );
}

#[test]
fn current_session_start_requires_both_hardware_confirmations_before_start() {
    let sandbox = Sandbox::new();
    let api = MockApi::new(&sandbox, vec![]);
    let missing = json_output(&sandbox.run(&["job", "start", "--json"]), 4);
    assert_eq!(
        missing["missing"],
        json!(["confirm_motion", "confirm_laser_on"])
    );
    json_output(
        &sandbox.run(&["job", "start", "--confirm-motion", "--json"]),
        4,
    );
    assert!(api.requests().is_empty());
}

#[test]
fn z_jog_and_overrides_forward_native_options() {
    let sandbox = Sandbox::new();
    let api = MockApi::new(
        &sandbox,
        (0..3)
            .map(|_| reply(200, json!({"success":true})))
            .collect(),
    );
    json_output(
        &sandbox.run(&[
            "machine",
            "jog",
            "0",
            "0",
            "--z-mm",
            "-2",
            "--confirm-motion",
            "--json",
        ]),
        0,
    );
    json_output(
        &sandbox.run(&["machine", "feed-override", "increase10", "--json"]),
        0,
    );
    json_output(
        &sandbox.run(&["machine", "power-override", "decrease1", "--json"]),
        0,
    );
    let requests = api.requests();
    assert_eq!(requests[0].body["z_mm"], -2.0);
    assert_eq!(requests[1].body["action"], "increase_10");
    assert_eq!(requests[2].body["action"], "decrease_1");
}

#[test]
fn native_cli_keeps_paths_relative_to_caller_and_confirms_only_through_flags() {
    let sandbox = Sandbox::new();
    std::fs::write(
        sandbox.0.path().join("request.json"),
        r#"{"path":"art.bbart","name":"Art"}"#,
    )
    .unwrap();
    let api = MockApi::new(&sandbox, vec![reply(200, json!({"id":"library"}))]);
    json_output(
        &sandbox.run(&[
            "art-library",
            "create-art-library",
            "--input",
            "request.json",
            "--json",
        ]),
        0,
    );
    let request = &api.requests()[0];
    assert_eq!(request.path, "/api/v1/workflows/art_library");
    assert_eq!(request.body["command"], "create_art_library");
    assert_eq!(
        request.body["path"],
        sandbox
            .0
            .path()
            .canonicalize()
            .unwrap()
            .join("art.bbart")
            .to_str()
            .unwrap()
    );
    std::fs::write(
        sandbox.0.path().join("request.json"),
        r#"{"confirm_laser_on":true}"#,
    )
    .unwrap();
    let output = sandbox.run(&[
        "quality-test",
        "quality-test-start",
        "--input",
        "request.json",
        "--json",
    ]);
    assert!(!output.status.success());
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn live_preview_and_export_never_open_or_replace_the_project() {
    let sandbox = Sandbox::new();
    let api = MockApi::new(
        &sandbox,
        (0..2)
            .map(|_| reply(200, json!({"success":true})))
            .collect(),
    );
    json_output(
        &sandbox.run(&["preview", "current", "--selected-ids", "one", "--json"]),
        0,
    );
    json_output(
        &sandbox.run(&["export", "gcode-current", "out.gcode", "--json"]),
        0,
    );
    let requests = api.requests();
    assert_eq!(requests[0].path, "/api/v1/preview/generate");
    assert_eq!(requests[0].body["selected_object_ids"], json!(["one"]));
    assert_eq!(requests[1].path, "/api/v1/preview/export/gcode");
    assert_eq!(
        requests[1].body["output_path"],
        sandbox
            .0
            .path()
            .canonicalize()
            .unwrap()
            .join("out.gcode")
            .to_str()
            .unwrap()
    );
}

struct MockApi {
    requests: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MockApi {
    fn new(sandbox: &Sandbox, replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        sandbox.settings(&AppSettings {
            api_port: listener.local_addr().unwrap().port(),
            api_localhost_only: false,
            ..Default::default()
        });
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let captured = requests.clone();
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            while !stopped.load(Ordering::Acquire) {
                let (mut stream, _) = match listener.accept() {
                    Ok(value) => value,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("mock listener: {e}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut buffer = [0; 4096];
                    let size = stream.read(&mut buffer).unwrap();
                    assert!(size > 0, "request ended before headers");
                    bytes.extend_from_slice(&buffer[..size]);
                    if let Some(index) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                        break index + 4;
                    }
                };
                let headers = String::from_utf8(bytes[..header_end].to_vec()).unwrap();
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                while bytes.len() < header_end + content_length {
                    let mut buffer = [0; 4096];
                    let size = stream.read(&mut buffer).unwrap();
                    assert!(size > 0, "request ended before body");
                    bytes.extend_from_slice(&buffer[..size]);
                }
                let mut line = headers.lines().next().unwrap().split_whitespace();
                captured.lock().unwrap().push(Request {
                    authorization: headers.lines().find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("authorization")
                            .then(|| value.trim().to_owned())
                    }),
                    method: line.next().unwrap().to_string(),
                    path: line.next().unwrap().to_string(),
                    body: if content_length == 0 {
                        Value::Null
                    } else {
                        serde_json::from_slice(&bytes[header_end..header_end + content_length])
                            .unwrap()
                    },
                });
                let response = if headers.starts_with("GET /api/v1/agent/permissions ") {
                    captured.lock().unwrap().pop();
                    reply(
                        200,
                        json!({"policy":{"level":"full","overrides":{"jobs":"confirm","move":"confirm","laser":"confirm","frame":"confirm","advisories":"confirm","air":"confirm"}}}),
                    )
                } else {
                    replies
                        .next()
                        .unwrap_or_else(|| reply(500, json!({"error":"Unexpected request"})))
                };
                let length = response.body.len() + if response.truncate { 100 } else { 0 };
                write!(stream, "HTTP/1.1 {} Test\r\nContent-Type: application/json\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{}", response.status, response.body).unwrap();
            }
        });
        Self {
            requests,
            stop,
            thread: Some(thread),
        }
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockApi {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
            && !std::thread::panicking()
        {
            panic!("Mock API thread failed");
        }
    }
}

fn json_output(output: &Output, code: i32) -> Value {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("stdout must be one complete JSON document")
}

#[test]
fn feedback_report_loading_a_project_does_not_rewrite_settings() {
    let sandbox = Sandbox::new();
    sandbox.project();
    let settings_path = sandbox.0.path().join("settings.json");
    let original = std::fs::read(&settings_path).unwrap();
    let response = sandbox.run(&[
        "--json",
        "feedback",
        "save",
        "--project",
        "input.lzrproj",
        "--description",
        "CLI audit regression",
        "--output",
        "report.json",
    ]);
    json_output(&response, 0);
    assert!(sandbox.0.path().join("report.json").is_file());
    assert_eq!(std::fs::read(settings_path).unwrap(), original);
}

#[test]
fn camera_doctor_reports_live_api_despite_stale_disabled_setting() {
    let sandbox = Sandbox::new();
    let api = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({})),
            reply(200, json!({"frontend_bridge_connected":true})),
            reply(200, json!({"devices":[]})),
        ],
    );
    let settings_path = sandbox.0.path().join("settings.json");
    let mut settings: AppSettings =
        serde_json::from_slice(&std::fs::read(&settings_path).unwrap()).unwrap();
    settings.api_enabled = false;
    sandbox.settings(&settings);
    let report = json_output(&sandbox.run(&["--json", "camera", "doctor"]), 0);
    assert_eq!(report["ok"], true);
    assert_eq!(report["api"]["reachable"], true);
    assert_eq!(report["connection_ok"], true);
    assert_eq!(report["placement_ready"], false);
    assert!(report["next_steps"].to_string().contains("camera capture"));
    assert_eq!(
        report["api"]["base_url"],
        format!("http://127.0.0.1:{}", settings.api_port)
    );
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn offline_output_migrates_legacy_tool_layers_before_planning() {
    let sandbox = Sandbox::new();
    let (mut project, _) = sandbox.project();
    let object_layer = project.objects[0].layer_id;
    project
        .layers
        .iter_mut()
        .find(|layer| layer.id == object_layer)
        .unwrap()
        .color_tag
        .0 = "#DA0B3F".into();
    sandbox.save_project(&project);
    let response = json_output(
        &sandbox.run(&["--json", "export", "gcode", "input.lzrproj", "output.gcode"]),
        1,
    );
    assert!(response.to_string().contains("empty"), "{response}");
    assert!(!sandbox.0.path().join("output.gcode").exists());
}

fn preflight(outcome: PreflightOutcome) -> Value {
    serde_json::to_value(PreflightReport {
        outcome,
        checks: vec![],
        advisories: vec![],
    })
    .unwrap()
}

#[test]
fn local_api_uses_shared_config_and_bypasses_proxies() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(
        &sandbox,
        vec![reply(200, json!({"project":{"name":"live"}}))],
    );
    assert_eq!(
        json_output(&sandbox.run(&["agent", "state", "--json"]), 0)["project"]["name"],
        "live"
    );
    assert_eq!(server.requests()[0].path, "/api/v1/agent/state");
}

#[test]
fn api_resolves_input_and_output_paths_from_cli_directory() {
    let sandbox = Sandbox::new();
    std::fs::write(sandbox.0.path().join("input.lzrproj"), b"mock").unwrap();
    std::fs::create_dir(sandbox.0.path().join("sub")).unwrap();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({})),
            reply(200, json!({})),
            reply(200, json!({})),
        ],
    );
    json_output(
        &sandbox.run(&["project", "open", "sub/../input.lzrproj", "--json"]),
        0,
    );
    json_output(
        &sandbox.run(&["project", "save-as", "sub/../copy.lzrproj", "--json"]),
        0,
    );
    json_output(
        &sandbox.run(&["export", "svg", "--path", "drawing.svg", "--json"]),
        0,
    );
    let requests = server.requests();
    let root = sandbox.0.path().canonicalize().unwrap();
    for (request, filename) in requests
        .iter()
        .zip(["input.lzrproj", "copy.lzrproj", "drawing.svg"])
    {
        assert_eq!(request.body["path"], root.join(filename).to_str().unwrap());
    }
}

#[test]
fn design_apply_retries_busy_but_never_retries_stale_revision() {
    let sandbox = Sandbox::new();
    std::fs::write(
        sandbox.0.path().join("plan.json"),
        r#"{"schema_version":1}"#,
    )
    .unwrap();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(
                409,
                json!({"error":{"code":"busy","message":"In progress"}}),
            ),
            reply(200, json!({"applied":true})),
            reply(
                412,
                json!({"error":{"code":"stale_revision","message":"Changed"}}),
            ),
        ],
    );
    assert_eq!(
        json_output(
            &sandbox.run(&[
                "design",
                "apply",
                "plan.json",
                "--wait-ms",
                "1000",
                "--json"
            ]),
            0
        )["applied"],
        true
    );
    assert_eq!(
        json_output(
            &sandbox.run(&[
                "design",
                "apply",
                "plan.json",
                "--wait-ms",
                "1000",
                "--json"
            ]),
            1
        )["error"]["code"],
        "stale_revision"
    );
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn truncated_success_response_is_an_error() {
    let sandbox = Sandbox::new();
    let _server = MockApi::new(
        &sandbox,
        vec![Reply {
            status: 200,
            body: "{}".into(),
            truncate: true,
        }],
    );
    let value = json_output(&sandbox.run(&["project", "save", "--json"]), 2);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Failed to read")
    );
}

#[test]
fn human_errors_preserve_legacy_api_error_strings() {
    let sandbox = Sandbox::new();
    let _server = MockApi::new(
        &sandbox,
        vec![reply(400, json!({"error":"Cannot send while paused"}))],
    );
    let output = sandbox.run(&["console", "send", "M5", "--confirm-raw-gcode"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Cannot send while paused"));
}

#[test]
fn profile_update_uses_live_profile_and_sends_only_requested_fields() {
    let sandbox = Sandbox::new();
    let profile = MachineProfile {
        name: "Live machine".into(),
        ..Default::default()
    };
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(
                200,
                json!({"profiles":[profile],"active_profile_id":profile.id}),
            ),
            reply(200, json!(profile)),
            reply(200, json!(profile)),
        ],
    );
    let before = std::fs::read(sandbox.0.path().join("settings.json")).unwrap();
    json_output(
        &sandbox.run(&[
            "profile",
            "update",
            "Live machine",
            "--max-speed-mm-min",
            "2500",
            "--homing-enabled",
            "false",
            "--json",
        ]),
        0,
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2].method, "PATCH");
    assert_eq!(
        requests[2].body,
        json!({"max_speed_mm_min":2500.0,"homing_enabled":false})
    );
    assert_eq!(
        before,
        std::fs::read(sandbox.0.path().join("settings.json")).unwrap()
    );
}

#[test]
fn job_run_does_not_reuse_an_unverified_machine_connection() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(
        &sandbox,
        vec![reply(
            409,
            json!({"error":{"code":"conflict","message":"Already connected. Disconnect first."}}),
        )],
    );
    json_output(
        &sandbox.run(&[
            "job",
            "run",
            "input.lzrproj",
            "--port",
            "other-machine",
            "--confirm-motion",
            "--confirm-laser-on",
            "--json",
        ]),
        1,
    );
    let requests = server.requests();
    assert_eq!(
        requests.len(),
        1,
        "must not open a project or start on the other machine"
    );
    assert_eq!(requests[0].body["port"], "other-machine");
}

#[test]
fn same_release_can_have_different_revisions_and_features() {
    let sandbox = Sandbox::new();
    let local = beambench_service::ops::app::get_build_info();
    let older = json!({"app_version":local.version});
    let registry = json!({
        "app_version": local.version,
        "capabilities": [
            {"id":"job.start","status":"supported"}, {"id":"job.review","status":"unavailable"}
        ]
    });
    let mut current = beambench_service::agent::capabilities_response();
    current["git_sha"] = "000000000000".into();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, older),
            reply(200, registry),
            reply(200, current),
            reply(
                200,
                json!({
                    "app_version": local.version,
                    "git_sha": local.git_sha,
                    "job_setup_features": beambench_service::agent::JOB_SETUP_FEATURES
                }),
            ),
        ],
    );
    let state = || json_output(&sandbox.run(&["agent", "state", "--compact", "--json"]), 0);
    let client = &state()["client"];
    assert_eq!(client["versions_match"], true);
    assert!(client["builds_match"].is_null());
    assert_eq!(client["features"]["job.start_reviewed"], false);
    assert_eq!(client["features"]["job.review"], false);
    assert!(client["features"]["machine.bsl_cover"].is_null());
    assert!(client["warnings"].to_string().contains("job.review"));
    assert_eq!(server.requests()[1].path, "/api/v1/agent/capabilities");
    let data = json_output(&sandbox.run(&["agent", "capabilities", "--json"]), 0);
    if local.git_sha != "unknown-git-sha" {
        assert_eq!(data["client"]["builds_match"], false);
        assert!(data["client"]["warnings"].to_string().contains("revisions"));
    }
    let client = &state()["client"];
    assert_eq!(client["features"]["camera.overlay_frame"], true);
    assert_eq!(client["warnings"], json!([]));
    assert_eq!(server.requests().len(), 4);
}

#[test]
fn legacy_unknown_review_route_is_diagnosed_without_retrying_a_start() {
    let sandbox = Sandbox::new();
    let denial = json!({"error_code":"PERMISSION_DENIED","permission":"unclassified",
        "message":"The owner has disabled 'unclassified'."});
    let named = json!({"error_code":"PERMISSION_DENIED","permission":"laser","message":"Blocked"});
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(403, denial.clone()),
            reply(
                200,
                json!({"capabilities":[{"id":"job.start","status":"supported"}]}),
            ),
            reply(403, denial),
            reply(
                200,
                json!({"capabilities":[{"id":"job.start_reviewed","status":"supported"}]}),
            ),
            reply(403, named.clone()),
        ],
    );
    let id = "00000000-0000-4000-a000-000000000123";
    let result = json_output(
        &sandbox.run(&["job", "check", "--include-disabled", id, "--json"]),
        1,
    );
    assert_eq!(result["error_code"], "UNSUPPORTED_ENDPOINT");
    assert_eq!(result["host_error"]["permission"], "unclassified");
    assert_eq!(result["http_status"], 403);
    assert_eq!(result["endpoint"], "/api/v1/jobs/review");
    let start = [
        "job",
        "start",
        "--review-id",
        id,
        "--confirm-motion",
        "--confirm-laser-on",
        "--json",
    ];
    let result = json_output(&sandbox.run(&start), 1);
    assert_eq!(result["error_code"], "UNCLASSIFIED_OPERATION");
    assert_eq!(json_output(&sandbox.run(&start), 1), named);
    let paths: Vec<_> = server.requests().into_iter().map(|req| req.path).collect();
    assert_eq!(
        paths,
        [
            "/api/v1/jobs/review",
            "/api/v1/agent/capabilities",
            "/api/v1/jobs/start-reviewed",
            "/api/v1/agent/capabilities",
            "/api/v1/jobs/start-reviewed"
        ]
    );
}

#[test]
fn empty_http_errors_keep_status_endpoint_and_actionable_message() {
    let sandbox = Sandbox::new();
    let _server = MockApi::new(
        &sandbox,
        vec![
            Reply {
                status: 404,
                body: String::new(),
                truncate: false,
            },
            reply(503, json!({})),
            reply(
                404,
                json!({"error":{"code":"not_found","message":"No saved result"}}),
            ),
        ],
    );
    let result = json_output(&sandbox.run(&["machine", "read-bsl-cover", "--json"]), 1);
    assert_eq!(result["http_status"], 404);
    assert_eq!(result["endpoint"], "/api/v1/machine/bsl/cover");
    assert_eq!(result["error_code"], "UNSUPPORTED_ENDPOINT");
    assert!(result["message"].as_str().unwrap().contains("capabilities"));
    let result = json_output(&sandbox.run(&["machine", "status", "--json"]), 1);
    assert_eq!(result["http_status"], 503);
    assert_eq!(result["error_code"], "HTTP_ERROR");
    let result = json_output(
        &sandbox.run(&[
            "job",
            "result",
            "00000000-0000-4000-a000-000000000123",
            "--json",
        ]),
        1,
    );
    assert_eq!(result["error"]["code"], "not_found");
}

#[test]
fn overlay_distinguishes_unreported_hidden_and_verified_frames() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({"path":"legacy.png"})),
            reply(200, json!({"frame_id":null,"camera_drawn":false})),
            reply(200, json!({"frame_id":"expected"})),
            reply(200, json!({"frame_id":"expected","camera_drawn":true})),
            reply(200, json!({})),
            reply(200, json!({"frame_id":"other"})),
            reply(200, json!({"frame_id":"expected","camera_drawn":false})),
        ],
    );
    let mut args = vec![
        "camera",
        "overlay",
        "render",
        "--output",
        "preview.png",
        "--json",
    ];
    let legacy = json_output(&sandbox.run(&args), 0);
    assert_eq!(legacy.get("camera_drawn"), Some(&Value::Null));
    assert_eq!(legacy["frame_verified"], false);
    assert_eq!(json_output(&sandbox.run(&args), 0)["camera_drawn"], false);
    let drawn = json_output(&sandbox.run(&args), 0);
    assert_eq!(drawn["camera_drawn"], true);
    assert_eq!(drawn["frame_verified"], false);
    args.extend(["--frame-id", "expected"]);
    assert_eq!(json_output(&sandbox.run(&args), 0)["frame_verified"], true);
    for _ in 0..3 {
        assert!(
            json_output(&sandbox.run(&args), 1)["error"]["message"]
                .as_str()
                .unwrap()
                .contains("verify")
        );
    }
    assert_eq!(server.requests().len(), 7);
}

#[test]
fn live_cover_and_review_commands_only_use_their_dedicated_routes() {
    let sandbox = Sandbox::new();
    let id = "00000000-0000-4000-a000-000000000123";
    let mut report = preflight(PreflightOutcome::Pass);
    report["review"] = json!({"review_only":true});
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({"door_alarm_active":false})),
            reply(200, report),
            reply(200, json!({"started":true,"run_id":id})),
            reply(200, json!({"run_id":id,"progress":{"state":"completed"}})),
        ],
    );
    let run = |args: &[&str]| json_output(&sandbox.run(args), 0);
    assert_eq!(
        run(&["machine", "read-bsl-cover", "--json"])["door_alarm_active"],
        false
    );
    assert_eq!(
        run(&["job", "check", "--include-disabled", id, "--json"])["review"]["review_only"],
        true
    );
    assert_eq!(
        run(&[
            "job",
            "start",
            "--review-id",
            id,
            "--confirm-motion",
            "--confirm-laser-on",
            "--json"
        ])["run_id"],
        id
    );
    assert_eq!(
        run(&["job", "result", id, "--json"])["progress"]["state"],
        "completed"
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/api/v1/machine/bsl/cover");
    assert_eq!(requests[1].path, "/api/v1/jobs/review");
    assert_eq!(requests[1].body["include_disabled"], json!([id]));
    assert_eq!(requests[2].path, "/api/v1/jobs/start-reviewed");
    assert_eq!(requests[2].body["review_id"], id);
    assert_eq!(requests[3].path, format!("/api/v1/jobs/result/{id}"));
}

#[test]
fn first_time_discovery_leads_from_help_to_task_steps_and_inputs() {
    let sandbox = Sandbox::new();
    let help = sandbox.run(&["--help"]);
    assert!(String::from_utf8_lossy(&help.stdout).contains("agent guide --markdown"));
    let guide = sandbox.run(&["agent", "guide", "--markdown"]);
    let guide = String::from_utf8(guide.stdout).unwrap();
    for task in beambench_service::agent::tasks::TASKS {
        assert!(guide.contains(task.discover));
        let result = json_output(
            &sandbox.run(&["agent", "commands", task.aliases[0], "--json"]),
            0,
        );
        assert_eq!(result["task"]["title"], task.title);
        let actions = result["actions"].as_array().unwrap();
        assert_eq!(actions[0]["operation"], task.operations[0]);
        assert!(actions[0]["example_inputs"][0].is_object());
        for command in task.commands {
            assert!(
                result["commands"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["command"] == format!("beambench-cli {command}")),
                "{command}"
            );
        }
        if let Some(provider) = task.provider {
            for input in actions
                .iter()
                .filter_map(|op| op["example_inputs"].as_array())
                .flatten()
            {
                if let Some(actual) = input.get("provider") {
                    assert_eq!(actual, provider);
                }
            }
        }
    }
    for filter in ["PrintCutCarve", "Print Cut Carve", "search in PCC"] {
        let result = json_output(&sandbox.run(&["agent", "commands", filter, "--json"]), 0);
        assert_eq!(
            result["actions"][0]["operation"],
            "connected_library_search"
        );
    }
}

#[test]
fn every_desktop_example_validates_on_a_read_only_host() {
    let sandbox = Sandbox::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let settings = AppSettings {
        api_port: address.port(),
        ..Default::default()
    };
    sandbox.settings(&settings);
    let config = beambench_api::ApiConfig::from_settings(&settings);
    let ctx = Arc::new(beambench_service::ServiceContext::with_settings(settings));
    let api = beambench_api::server::ApiServer::new(config, ctx.clone())
        .with_permissions(beambench_api::permissions::Owner::new(Default::default()));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let server = runtime.spawn(async move {
        api.run_with_listener(tokio::net::TcpListener::from_std(listener).unwrap())
            .await
            .unwrap();
    });
    let schema = json_output(&sandbox.run(&["desktop", "schema", "--json"]), 0);
    let help = sandbox.run(&["desktop", "run", "--help"]);
    let help = String::from_utf8(help.stdout).unwrap();
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap();
    for op in schema["operations"].as_array().unwrap() {
        let name = op["name"].as_str().unwrap();
        for flag in op["confirmation_flags"].as_array().unwrap() {
            assert!(help.contains(flag.as_str().unwrap()), "{name} {flag}");
        }
        for field in op["fields"].as_array().unwrap() {
            if field["file"] == true {
                assert!(
                    field["type"].as_str().unwrap().contains("String"),
                    "{name} {field}"
                );
            }
        }
        let inputs = op["example_inputs"].as_array().unwrap();
        assert!(!inputs.is_empty(), "{name}");
        for input in inputs {
            let response: Value = client
                .post(format!("http://{address}/api/v1/desktop/run"))
                .json(&json!({"operation":name,"validate_only":true,"input":input}))
                .send()
                .unwrap()
                .json()
                .unwrap();
            assert_eq!(response["valid"], true, "{name} {input} {response}");
            if response["effects"]["laser"] == true || response["effects"]["motion"] == true {
                assert_eq!(response["allowed"], false, "{name}");
            }
        }
    }
    assert!(ctx.project.lock().unwrap().is_none());
    server.abort();
}

#[test]
fn workspace_refresh_repeats_only_the_state_read() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(
                200,
                json!({"busy_reason":"refresh","object_count":0,"retry_after_ms":50}),
            ),
            reply(200, json!({"busy_reason":null,"object_count":1})),
        ],
    );
    let result = json_output(
        &sandbox.run(&["desktop", "run", "workspace_state", "--json"]),
        0,
    );
    assert_eq!(result["object_count"], 1);
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn host_feature_gaps_are_not_treated_as_client_support() {
    let sandbox = Sandbox::new();
    let host =
        json!({"version":"0.1","host_mode":"desktop","operations":[],"job_setup_features":[]});
    let _server = MockApi::new(&sandbox, vec![reply(200, host)]);
    let index = json_output(
        &sandbox.run(&["agent", "commands", "burn", "--live", "--json"]),
        0,
    );
    assert_eq!(index["commands"][0]["command"], "beambench-cli job check");
    assert_eq!(
        index["commands"][0]["option_support"]["--include-disabled"],
        "unavailable"
    );
    assert_eq!(
        index["unavailable_commands"][0]["command"],
        "beambench-cli job result"
    );
    assert!(
        index["commands"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["command"] != "beambench-cli job result")
    );
}

#[test]
fn live_task_search_respects_older_catalogs_across_both_entry_points() {
    let sandbox = Sandbox::new();
    let catalog = json!({"host_mode":"desktop","operations":[
        {"name":"connected_library_search"}, {"name":"connected_library_files"},
        {"name":"trace_image", "fields":[{"name":"object_id"},{"name":"threshold"}]}
    ],"desktop_only":["trace_image"]});
    let _server = MockApi::new(
        &sandbox,
        vec![
            reply(200, catalog.clone()),
            reply(200, catalog.clone()),
            reply(200, catalog),
            reply(200, json!({"bootstrap":[]})),
        ],
    );
    let result = json_output(
        &sandbox.run(&["agent", "commands", "Craftgineer", "--live", "--json"]),
        0,
    );
    assert_eq!(result["actions"].as_array().unwrap().len(), 1);
    assert_eq!(
        result["task"]["unavailable_operations"][0],
        "connected_library_status"
    );
    assert_eq!(
        result["actions"][0]["example_inputs"][0],
        json!({"provider":"craftgineer","q":""})
    );
    let result = json_output(
        &sandbox.run(&["desktop", "schema", "print-cut-carve", "--json"]),
        0,
    );
    assert_eq!(result["operations"].as_array().unwrap().len(), 2);
    assert_eq!(result["desktop_only"], json!([]));
    assert_eq!(result["task"]["provider"], "printcutcarve");
    let result = json_output(
        &sandbox.run(&["agent", "commands", "vectorizer", "--live", "--json"]),
        0,
    );
    assert_eq!(result["actions"].as_array().unwrap().len(), 1);
    assert_eq!(
        result["actions"][0]["example_inputs"][0],
        json!({"object_id":"<raster object UUID>","threshold":128})
    );
    let result = json_output(&sandbox.run(&["agent", "guide", "--json"]), 0);
    assert!(result["tasks"].to_string().contains("image-prep"));
}

#[test]
fn invalid_provider_queries_fail_before_contacting_a_host() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(&sandbox, vec![]);
    for (provider, collection) in [
        ("printcutcarve", Value::Null),
        ("craftgineer", json!("pack")),
    ] {
        std::fs::write(
            sandbox.0.path().join("input.json"),
            json!({"provider":provider,"q":"","collection":collection}).to_string(),
        )
        .unwrap();
        for verb in ["validate", "run"] {
            let result = json_output(
                &sandbox.run(&[
                    "desktop",
                    verb,
                    "connected-library-files",
                    "--input",
                    "input.json",
                    "--json",
                ]),
                1,
            );
            assert_eq!(result["error"]["details"]["field"], "collection");
            assert_eq!(result["error"]["details"]["provider"], provider);
        }
    }
    assert!(server.requests.lock().unwrap().is_empty());
}

#[test]
fn offline_search_includes_shared_actions_and_usb_connection_commands() {
    let sandbox = Sandbox::new();
    for name in ["trace_image", "autofocus_bsl"] {
        let result = json_output(&sandbox.run(&["agent", "commands", name, "--json"]), 0);
        assert!(
            result["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["operation"] == name)
        );
    }
    let result = json_output(
        &sandbox.run(&["agent", "commands", "connect_bsl", "--json"]),
        0,
    );
    assert!(result["commands"].to_string().contains("connect-candidate"));
}

#[test]
fn failed_preflight_has_nonzero_exit_and_one_json_report() {
    let sandbox = Sandbox::new();
    std::fs::write(sandbox.0.path().join("input.lzrproj"), b"mock").unwrap();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({})),
            reply(200, preflight(PreflightOutcome::Fail)),
        ],
    );
    assert_eq!(
        json_output(
            &sandbox.run(&["job", "preflight", "input.lzrproj", "--json"]),
            1
        )["outcome"],
        "fail"
    );
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn standard_checks_require_explicit_flags_before_connecting_or_testing_air() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(&sandbox, vec![]);
    for (args, missing) in [
        (
            vec!["job", "run", "missing.lzrproj", "--port", "mock", "--json"],
            "confirm_motion",
        ),
        (
            vec![
                "job",
                "run",
                "missing.lzrproj",
                "--port",
                "mock",
                "--confirm-motion",
                "--json",
            ],
            "confirm_laser_on",
        ),
        (vec!["machine", "test-air", "--json"], "confirm_air_assist"),
    ] {
        let body = json_output(&sandbox.run(&args), 4);
        assert_eq!(body["error_code"], "CONFIRMATION_REQUIRED");
        assert_eq!(body["missing"][0], missing);
    }
    assert!(server.requests().is_empty());
}

#[test]
fn job_run_confirms_reviewed_warnings_but_never_failures() {
    for outcome in [PreflightOutcome::Fail, PreflightOutcome::PassWithWarnings] {
        let sandbox = Sandbox::new();
        std::fs::write(sandbox.0.path().join("input.lzrproj"), b"mock").unwrap();
        let failed = outcome == PreflightOutcome::Fail;
        let server = MockApi::new(
            &sandbox,
            vec![
                reply(200, json!({})),
                reply(200, json!({})),
                reply(200, preflight(outcome)),
                reply(409, json!({"message":"mock stop"})),
            ],
        );
        json_output(
            &sandbox.run(&[
                "job",
                "run",
                "input.lzrproj",
                "--port",
                "mock",
                "--confirm-motion",
                "--confirm-laser-on",
                "--confirm-advisories",
                "--json",
            ]),
            1,
        );
        let calls = server.requests();
        assert_eq!(calls.len(), if failed { 3 } else { 4 });
        if !failed {
            assert_eq!(calls[3].body["confirm_advisories"], true);
        }
    }
}

#[test]
fn job_run_preflight_failures_and_warnings_preserve_report() {
    for outcome in [PreflightOutcome::Fail, PreflightOutcome::PassWithWarnings] {
        let sandbox = Sandbox::new();
        std::fs::write(sandbox.0.path().join("input.lzrproj"), b"mock").unwrap();
        let expected = preflight(outcome);
        let server = MockApi::new(
            &sandbox,
            vec![
                reply(200, json!({})),
                reply(200, json!({})),
                reply(200, expected.clone()),
            ],
        );
        assert_eq!(
            json_output(
                &sandbox.run(&[
                    "job",
                    "run",
                    "input.lzrproj",
                    "--port",
                    "mock",
                    "--confirm-motion",
                    "--confirm-laser-on",
                    "--json"
                ]),
                1
            ),
            expected
        );
        assert_eq!(server.requests().len(), 3, "preflight must block start");
    }
}

#[test]
fn job_run_resolves_a_short_job_from_its_own_receipt_without_retrying() {
    let sandbox = Sandbox::new();
    let id = "00000000-0000-4000-a000-000000000321";
    std::fs::write(sandbox.0.path().join("input.lzrproj"), b"mock").unwrap();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({})),
            reply(200, json!({})),
            reply(200, preflight(PreflightOutcome::Pass)),
            reply(200, json!({"started":true,"run_id":id})),
            reply(200, json!(JobProgress::default())),
            reply(
                200,
                json!({"run_id":id,"progress":{"state":"completed","total_lines":8}}),
            ),
        ],
    );
    let report = json_output(
        &sandbox.run(&[
            "job",
            "run",
            "input.lzrproj",
            "--port",
            "mock",
            "--confirm-motion",
            "--confirm-laser-on",
            "--json",
        ]),
        0,
    );
    assert_eq!(report["total_lines"], 8);
    assert_eq!(server.requests().len(), 6);
    assert_eq!(
        server.requests()[5].path,
        format!("/api/v1/jobs/result/{id}")
    );
}

#[test]
fn job_run_reports_a_job_that_disappears_before_first_poll() {
    let sandbox = Sandbox::new();
    std::fs::write(sandbox.0.path().join("input.lzrproj"), b"mock").unwrap();
    let server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({})),
            reply(200, json!({})),
            reply(200, preflight(PreflightOutcome::Pass)),
            reply(200, json!({"started":true})),
            reply(200, json!(JobProgress::default())),
        ],
    );
    let value = json_output(
        &sandbox.run(&[
            "job",
            "run",
            "input.lzrproj",
            "--port",
            "mock",
            "--confirm-motion",
            "--confirm-laser-on",
            "--json",
        ]),
        1,
    );
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("stopped before completion")
    );
    assert_eq!(server.requests().len(), 5);
}

#[test]
fn frame_without_confirmation_does_not_open_the_input_project() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(&sandbox, vec![]);
    assert_eq!(
        json_output(
            &sandbox.run(&["job", "frame", "--input", "missing.lzrproj", "--json"]),
            4
        )["error_code"],
        "CONFIRMATION_REQUIRED"
    );
    assert!(server.requests().is_empty());
}

#[test]
fn macro_passes_confirmation_flags_to_api() {
    let sandbox = Sandbox::new();
    let server = MockApi::new(&sandbox, vec![reply(200, json!({"commands_sent":1}))]);
    json_output(
        &sandbox.run(&[
            "macro",
            "run",
            "test",
            "--confirm-raw-gcode",
            "--confirm-laser-on",
            "--json",
        ]),
        0,
    );
    assert_eq!(
        server.requests()[0].body,
        json!({"confirm_air_assist":false,"confirm_raw_gcode":true,"confirm_laser_on":true,"confirm_motion":false,"confirm_device_write":false,"confirm_destructive":false})
    );
}

fn export_test_galvo_profile(sandbox: &Sandbox, profile: &MachineProfile) {
    let context = beambench_service::ServiceContext::with_settings(AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile.clone()],
        ..Default::default()
    });
    beambench_service::ops::profiles::export_machine_profile_to_path(
        &context,
        profile.id,
        &sandbox.0.path().join("offline.bbprofile"),
    )
    .unwrap();
}

fn bsl_artwork_fixture() -> (Sandbox, Project, MachineProfile) {
    use beambench_core::galvo::{
        GalvoEntrySettings, GalvoProfileSettings, GalvoSource, GalvoSourceKind,
    };
    let sandbox = Sandbox::new();
    let (mut project, mut profile) = sandbox.project();
    project.workspace.bed_width_mm = 100.;
    project.workspace.bed_height_mm = 100.;
    project.start_from = beambench_common::StartFromMode::AbsoluteCoords;
    profile.galvo = Some(GalvoProfileSettings {
        sources: [
            ("blue", GalvoSourceKind::Diode),
            ("ir", GalvoSourceKind::Fiber),
        ]
        .map(|(id, kind)| GalvoSource {
            id: id.into(),
            kind,
            ..Default::default()
        })
        .to_vec(),
        ..Default::default()
    });
    let entries = &mut project.layers.last_mut().unwrap().entries;
    entries.clear();
    for (source, passes) in [("ir", 1), ("blue", 2), ("ir", 1)] {
        let mut entry = beambench_core::layer::CutEntry::new(OperationType::Line);
        entry.power_percent = 1.;
        entry.vector_settings.as_mut().unwrap().passes = passes;
        entry.galvo = Some(GalvoEntrySettings {
            source_id: Some(source.into()),
            ..Default::default()
        });
        entries.push(entry);
    }
    sandbox.save_project(&project);
    export_test_galvo_profile(&sandbox, &profile);
    let mut grid = [0u8; 256];
    grid[..7].copy_from_slice(b"BSLCLDT");
    grid[10..18].copy_from_slice(&185f64.to_le_bytes());
    grid[18..26].copy_from_slice(&170f64.to_le_bytes());
    std::fs::write(sandbox.0.path().join("test.cor"), grid).unwrap();
    let red = json!({"work_area_mm":170., "galvo_size_mm":185., "swap_xy":false, "reverse_x":false,
        "reverse_y":true, "rotation_deg":0., "offset_x_mm":0., "offset_y_mm":0.1, "grid_file":"test.cor",
        "grid_sha256":"9057be38c4593b374a603f097b8426be5d92365acd2c1b27efb0070362978fd3"});
    let mut blue = red.clone();
    blue["offset_y_mm"] = json!(0.);
    std::fs::write(
        sandbox.0.path().join("area.json"),
        json!({"red":red,"blue":blue}).to_string(),
    )
    .unwrap();
    (sandbox, project, profile)
}

#[test]
fn bsl_focus_groups_preserve_offsets_passes_and_return_to_the_project_reference() {
    let (sandbox, mut project, _) = bsl_artwork_fixture();
    let groups = |command| {
        json_output(
            &sandbox.run(&[
                "machine",
                command,
                "input.lzrproj",
                "--galvo-profile",
                "offline.bbprofile",
                "--area-profile",
                "area.json",
                "--json",
            ]),
            0,
        )["groups"]
            .as_array()
            .unwrap()
            .clone()
    };
    let entries = &mut project.layers.last_mut().unwrap().entries;
    for entry in &mut *entries {
        entry.galvo.as_mut().unwrap().source_id = Some("ir".into());
    }
    entries[1].z_offset_mm = -1.25;
    for height in [None, Some(4.0)] {
        project.material_height_mm = height;
        sandbox.save_project(&project);
        for command in ["prepare-bsl-job", "rehearse-bsl-artwork"] {
            let result = groups(command);
            assert_eq!(result.len(), 3);
            for (group, (offset, strokes)) in result.iter().zip([(0., 1), (-1.25, 2), (0., 1)]) {
                assert_eq!(group["source_id"], "ir");
                assert_eq!(group["focus"]["z_offset_mm"], offset);
                assert_eq!(group["focus"]["material_height_mm"].as_f64(), height);
                if command == "prepare-bsl-job" {
                    let marks = group["operations"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|op| op["operation"] == "mark_absolute")
                        .count();
                    assert_eq!(marks, 4 * strokes);
                } else {
                    assert_eq!(group["stroke_point_counts"], json!(vec![5; strokes]));
                }
            }
        }
    }
    project.material_height_mm = None;
    project.layers.last_mut().unwrap().entries[1].power_percent = 0.;
    sandbox.save_project(&project);
    let flat = groups("prepare-bsl-job");
    assert_eq!(flat.len(), 1);
    assert!(flat[0].get("focus").is_none());
}

#[test]
fn bsl_artwork_rehearses_ordered_source_changes_and_parks_each_dark_list() {
    let (sandbox, mut project, _) = bsl_artwork_fixture();
    let args = [
        "machine",
        "rehearse-bsl-artwork",
        "input.lzrproj",
        "--galvo-profile",
        "offline.bbprofile",
        "--area-profile",
        "area.json",
        "--json",
    ];
    let report = json_output(&sandbox.run(&args), 0);
    let groups = report["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    for (group, (source, strokes, dy)) in
        groups
            .iter()
            .zip([("ir", 1, 0.1), ("blue", 2, 0.), ("ir", 1, 0.1)])
    {
        assert_eq!(group["source_id"], source);
        assert_eq!(group["stroke_point_counts"], json!(vec![5; strokes]));
        assert_eq!(group["calibration"]["scanner"]["offset_y_mm"], dy);
        let calls = group["sdk_calls"].as_array().unwrap();
        assert_eq!(calls.len(), 5 * strokes + 5);
        assert_eq!(calls[0]["operation"], "disable_output");
        assert_eq!(calls[1]["operation"], "begin_list");
        assert_eq!(calls[2]["operation"], "set_jump_speed");
        assert!(
            calls[3..calls.len() - 1]
                .iter()
                .all(|c| c["operation"] == "jump_absolute")
        );
        assert_eq!(
            calls[calls.len() - 2],
            json!({"operation":"jump_absolute","x_mm":0.,"y_mm":0.})
        );
        assert_eq!(calls.last().unwrap()["operation"], "end_list");
    }
    for entry in &mut project.layers.last_mut().unwrap().entries {
        entry.power_percent = 0.;
    }
    sandbox.save_project(&project);
    assert_eq!(json_output(&sandbox.run(&args), 0)["groups"], json!([]));
}

#[test]
fn bsl_job_prepares_oriented_marking_strokes_and_preserves_parameter_changes() {
    let (sandbox, mut project, mut profile) = bsl_artwork_fixture();
    let galvo = profile.galvo.as_mut().unwrap();
    galvo.field_width_mm = 100.;
    galvo.field_height_mm = 200.;
    galvo.swap_xy = true;
    galvo.flip_x = true;
    galvo.sources[0].pulse_widths_ns = vec![80, 120];
    export_test_galvo_profile(&sandbox, &profile);
    let entries = &mut project.layers.last_mut().unwrap().entries;
    let mut extra = beambench_core::layer::CutEntry::new(OperationType::Line);
    extra.power_percent = 0.75;
    extra.speed_mm_min = 240.;
    extra.galvo = Some(beambench_core::galvo::GalvoEntrySettings {
        wait_after_s: None,
        wait_before_s: None,
        source_id: Some("blue".into()),
        frequency_khz: Some(50.),
        pulse_width_ns: Some(120),
        timing: Some(beambench_core::galvo::GalvoTiming {
            jump_speed_mm_min: 1200.,
            jump_delay_short_us: 0,
            jump_delay_long_us: 610,
            laser_on_delay_us: 65_535,
            ..Default::default()
        }),
        wobble: None,
    });
    entries.insert(2, extra);
    sandbox.save_project(&project);
    let args = [
        "machine",
        "prepare-bsl-job",
        "input.lzrproj",
        "--galvo-profile",
        "offline.bbprofile",
        "--area-profile",
        "area.json",
        "--json",
    ];
    let report = json_output(&sandbox.run(&args), 0);
    let groups = report["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    for (group, (source, passes, offset)) in
        groups
            .iter()
            .zip([("ir", 1, 0.1), ("blue", 3, 0.), ("ir", 1, 0.1)])
    {
        assert_eq!(group["source_id"], source);
        assert_eq!(group["calibration"]["scanner"]["offset_y_mm"], offset);
        assert_eq!(
            group["delay_mode"],
            json!({
                "variable_polygon_delay": false, "min_jump_delay_us": 0,
                "max_jump_delay_us": 0, "jump_length_limit_mm": 0.0
            })
        );
        let ops = group["operations"].as_array().unwrap();
        let waits: Vec<_> = ops
            .windows(2)
            .filter(|pair| pair[1]["operation"] == "long_delay")
            .map(|pair| {
                assert_eq!(pair[0]["operation"], "jump_absolute");
                pair[1]["microseconds"].as_u64().unwrap()
            })
            .collect();
        // First jump has an unknown origin. The blue group repeats a closed
        // shape, then changes timing. No settling wait at coincident endpoints.
        let expected = if source == "blue" {
            vec![200, 610]
        } else {
            vec![200, 200]
        };
        assert_eq!(waits, expected);
        assert_eq!(ops[0]["operation"], "begin_list");
        assert_eq!(ops.last().unwrap()["operation"], "end_list");
        let travel: Vec<_> = ops
            .iter()
            .filter(|o| o["operation"] == "jump_absolute" || o["operation"] == "mark_absolute")
            .collect();
        for rect in travel[..5 * passes].chunks_exact(5) {
            assert_eq!(rect[0]["operation"], "jump_absolute");
            assert!(
                rect[1..]
                    .iter()
                    .all(|op| op["operation"] == "mark_absolute")
            );
            assert_eq!(rect[0]["x_mm"], rect[4]["x_mm"]);
            assert_eq!(rect[0]["y_mm"], rect[4]["y_mm"]);
            for (x, y) in [(-20., -80.), (-20., -40.), (-10., -80.), (-10., -40.)] {
                assert!(
                    rect[1..]
                        .iter()
                        .any(|op| op["x_mm"] == x && op["y_mm"] == y),
                    "{rect:?}"
                );
            }
        }
        let last_mark = travel[5 * passes - 1];
        let x = last_mark["x_mm"].as_f64().unwrap();
        let y = last_mark["y_mm"].as_f64().unwrap();
        let speed = ops
            .iter()
            .rev()
            .find(|op| op["operation"] == "set_jump_speed")
            .unwrap()["mm_per_second"]
            .as_f64()
            .unwrap();
        let park = &travel[5 * passes..];
        let sections = (x.hypot(y) / (speed * 0.050)).ceil() as usize;
        assert_eq!(park.len(), sections.max(1));
        for (i, op) in park.iter().enumerate() {
            assert_eq!(op["operation"], "jump_absolute");
            let remaining = 1.0 - (i + 1) as f64 / park.len() as f64;
            assert!((op["x_mm"].as_f64().unwrap() - x * remaining).abs() < 1e-10);
            assert!((op["y_mm"].as_f64().unwrap() - y * remaining).abs() < 1e-10);
        }
        assert_eq!(
            **travel.last().unwrap(),
            json!({"operation":"jump_absolute","x_mm":0.,"y_mm":0.})
        );
    }
    let blue = groups[1]["operations"].as_array().unwrap();
    let selections: Vec<_> = blue
        .iter()
        .enumerate()
        .filter(|(_, op)| op["operation"] == "require_source_settings")
        .collect();
    assert_eq!(selections.len(), 2);
    let (i, params) = selections[1];
    assert_eq!(params["power_percent"], 0.75);
    assert_eq!(params["frequency_khz"], 50.);
    assert_eq!(params["pulse_width_ns"], 120);
    assert_eq!(
        blue[i + 1],
        json!({"operation":"set_jump_speed","mm_per_second":20.})
    );
    assert_eq!(
        blue[i + 2],
        json!({"operation":"set_mark_speed","mm_per_second":4.})
    );
    assert_eq!(blue[i + 3]["on_us"], 65_535);
    assert_eq!(blue[i + 5]["operation"], "jump_absolute");
    assert_eq!(blue[i + 6]["operation"], "mark_absolute");
    let summary = sandbox.run(&args[..args.len() - 1]);
    assert!(summary.status.success());
    assert!(
        String::from_utf8_lossy(&summary.stdout)
            .contains("3 strokes (12 marking segments) for blue")
    );
    for entry in &mut project.layers.last_mut().unwrap().entries {
        entry.power_percent = 0.;
    }
    sandbox.save_project(&project);
    assert_eq!(json_output(&sandbox.run(&args), 0)["groups"], json!([]));
}

#[test]
fn bsl_frame_uses_the_same_oriented_machine_field_as_the_artwork() {
    let (sandbox, mut project, mut profile) = bsl_artwork_fixture();
    project.workspace.origin = beambench_core::WorkspaceOrigin::TopLeft;
    sandbox.save_project(&project);
    let axes = profile.galvo.as_mut().unwrap();
    axes.field_width_mm = 100.;
    axes.field_height_mm = 200.;
    axes.swap_xy = true;
    axes.flip_x = true;
    export_test_galvo_profile(&sandbox, &profile);
    let args = ["machine", "rehearse-bsl-frame", "input.lzrproj", "--json"];
    let frame = json_output(
        &sandbox.run(&[args.as_slice(), &["--galvo-profile", "offline.bbprofile"]].concat()),
        0,
    );
    // Workspace diagonal (-40,-40) to (-20,-20), then swap in a 1:2 field and flip X.
    assert_eq!(frame["jumps_from_center_mm"][0], json!({"x":20., "y":-80.}));
    assert_eq!(frame["jumps_from_center_mm"][2], json!({"x":10., "y":-40.}));
    assert_eq!(frame["outline_center_mm"], json!({"x":15., "y":-60.}));
    assert_eq!(frame["width_mm"], 10.);
    assert_eq!(frame["height_mm"], 40.);
    let job = json_output(
        &sandbox.run(&[
            "machine",
            "prepare-bsl-job",
            "input.lzrproj",
            "--galvo-profile",
            "offline.bbprofile",
            "--area-profile",
            "area.json",
            "--json",
        ]),
        0,
    );
    let operations = job["groups"][0]["operations"].as_array().unwrap();
    for vertex in &frame["jumps_from_center_mm"].as_array().unwrap()[..4] {
        assert!(
            operations
                .iter()
                .any(|op| op["operation"] == "mark_absolute"
                    && op["x_mm"] == vertex["x"]
                    && op["y_mm"] == vertex["y"])
        );
    }
    sandbox.settings(&AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile.clone()],
        ..Default::default()
    });
    assert_eq!(json_output(&sandbox.run(&args), 0), frame);
    profile.galvo.as_mut().unwrap().field_width_mm = 40.;
    export_test_galvo_profile(&sandbox, &profile);
    let rejected =
        sandbox.run(&[args.as_slice(), &["--galvo-profile", "offline.bbprofile"]].concat());
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("outside the"));
}

#[test]
fn bsl_job_and_mirror_rehearsal_resolve_the_active_profile_without_a_portable_file() {
    let (sandbox, _, mut profile) = bsl_artwork_fixture();
    profile.galvo.as_mut().unwrap().sources[1].pulse_widths_ns = vec![180];
    sandbox.settings(&AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![MachineProfile::default(), profile],
        ..Default::default()
    });
    let run = |cmd: &str| {
        json_output(
            &sandbox.run(&[
                "machine",
                cmd,
                "input.lzrproj",
                "--area-profile",
                "area.json",
                "--json",
            ]),
            0,
        )
    };
    let plan = run("prepare-bsl-job");
    let params = &plan["groups"][0]["operations"][1];
    assert_eq!(params["pulse_width_ns"], 180);
    assert_eq!(run("rehearse-bsl-artwork")["groups"][0]["source_id"], "ir");
}

#[test]
fn bsl_native_job_trace_uses_each_saved_pen_and_rejects_unrepresentable_groups() {
    use beambench_core::galvo::{BslMasterOscillatorTiming, BslPenPulseDefaults};
    let (sandbox, mut project, mut profile) = bsl_artwork_fixture();
    let standard = [
        "machine",
        "prepare-bsl-job",
        "input.lzrproj",
        "--galvo-profile",
        "offline.bbprofile",
        "--area-profile",
        "area.json",
        "--json",
    ];
    let mut exact = standard.to_vec();
    exact.push("--sdk-calls");
    let reject = |reason: &str| {
        let output = sandbox.run(&exact);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout).contains(reason),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    };
    // Old profiles still produce their original plan.
    assert_eq!(
        json_output(&sandbox.run(&standard), 0)["groups"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    reject("saved factory pen");
    profile.galvo.as_mut().unwrap().g3_source_selector =
        Some(beambench_core::galvo::BslSourceSelector {
            output_bit: 4,
            active_high: true,
        });
    let sources = &mut profile.galvo.as_mut().unwrap().sources;
    sources[0].g3_laser_mode = Some(0);
    sources[1].g3_laser_mode = Some(3);
    // the factory software's diode configuration also stores inactive MOPA defaults.
    for source in sources.iter_mut() {
        source.g3_mo_timing = Some(BslMasterOscillatorTiming {
            open_us: 8000,
            close_us: 0,
            leak_type: None,
        });
    }
    let map = Some(std::array::from_fn(|i| (i * 10) as f64));
    sources[0].pwm_duty_map_percent = map;
    sources[0].g3_pen_pulses = Some(BslPenPulseDefaults {
        pulse_width_us: 2.5,
        mopa_width_ns: 19,
    });
    sources[1].fiber_power_map_percent = map;
    sources[1].g3_pen_pulses = Some(BslPenPulseDefaults {
        pulse_width_us: 1.25,
        mopa_width_ns: 10,
    });
    sources[1].pulse_widths_ns = vec![200];
    export_test_galvo_profile(&sandbox, &profile);
    let planned = json_output(&sandbox.run(&standard), 0);
    let native = json_output(&sandbox.run(&exact), 0);
    let groups = native["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    for (index, group) in groups.iter().enumerate() {
        let group_number = (index + 1).to_string();
        let mut selected = standard.to_vec();
        selected.extend(["--staging-group", &group_number]);
        let staging = json_output(&sandbox.run(&selected), 0);
        assert_eq!(staging["group"], index + 1);
        assert_eq!(&staging["plan"], group);
        let original = &planned["groups"][index];
        assert_eq!(group["g3_laser_mode"], if index == 1 { 0 } else { 3 });
        assert_eq!(group["g3_laser_mode"], original["g3_laser_mode"]);
        let timing = json!({"open_us": 8000, "close_us": 0});
        let expected_timing = (group["source_kind"] == "fiber").then_some(&timing);
        assert_eq!(group.get("g3_mo_timing"), expected_timing);
        assert_eq!(original.get("g3_mo_timing"), expected_timing);
        let steps = original["operations"].as_array().unwrap();
        let calls = group["operations"].as_array().unwrap();
        for key in [
            "source_id",
            "source_kind",
            "source_output",
            "calibration",
            "delay_mode",
            "focus",
        ] {
            assert_eq!(group[key], original[key]);
        }
        assert_eq!(
            calls.first().unwrap(),
            &json!({"function":"n_set_start_list","slot":1})
        );
        assert_eq!(
            calls.last().unwrap(),
            &json!({"function":"n_set_end_of_list"})
        );
        assert_eq!(calls[1]["function"], "n_set_laser_pulses");
        let settings = &steps[1];
        if index == 1 {
            let timing = &settings["lcs2_pwm_timing"];
            assert_eq!(calls[1]["period_us"], timing["period_us"]);
            assert_eq!(calls[1]["pulse_length_us"], timing["pulse_length_us"]);
            assert_eq!(calls[1]["mopa_width_ns"], 19);
            assert!(!calls.iter().any(|s| s["function"] == "n_set_laser_power"));
        } else {
            assert_eq!(calls[1]["period_us"], settings["lcs2"]["period_us"]);
            assert_eq!(calls[1]["pulse_length_us"], 1.25);
            assert_eq!(calls[1]["mopa_width_ns"], 200);
            assert_eq!(
                calls[2],
                json!({"function":"n_set_laser_power","percent":1})
            );
        }
        let geometry = |items: &[Value], key: &str, jump: &str, mark: &str| {
            items
                .iter()
                .filter(|s| s[key] == jump || s[key] == mark)
                .map(|s| (s[key] == mark, s["x_mm"].clone(), s["y_mm"].clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            geometry(steps, "operation", "jump_absolute", "mark_absolute"),
            geometry(calls, "function", "n_jump_abs", "n_mark_abs")
        );
    }
    profile.galvo.as_mut().unwrap().sources[1].fiber_power_map_percent = Some([0.; 11]);
    export_test_galvo_profile(&sandbox, &profile);
    reject("saved curve");
    profile.galvo.as_mut().unwrap().sources[1].fiber_power_map_percent = map;
    export_test_galvo_profile(&sandbox, &profile);
    project.layers.last_mut().unwrap().entries[2].power_percent = 0.84;
    sandbox.save_project(&project);
    let rounded = json_output(&sandbox.run(&exact), 0);
    assert_eq!(
        rounded["groups"][2]["operations"][2],
        json!({"function":"n_set_laser_power","percent":1})
    );
    assert!(rounded["warnings"].as_array().unwrap().iter().any(|w| {
        w["message"]
            .as_str()
            .unwrap()
            .contains("nearest whole percent")
    }));
    let mut selected = standard.to_vec();
    selected.extend(["--staging-group", "2"]);
    assert_eq!(
        json_output(&sandbox.run(&selected), 0)["plan"]["g3_laser_mode"],
        0
    );
    *selected.last_mut().unwrap() = "4";
    assert!(String::from_utf8_lossy(&sandbox.run(&selected).stdout).contains("contains 3 groups"));
    project.layers.last_mut().unwrap().entries[2].power_percent = 1.;
    project.layers.last_mut().unwrap().entries[1].power_percent = 0.001;
    sandbox.save_project(&project);
    reject("PWM waveform");
    for entry in &mut project.layers.last_mut().unwrap().entries {
        entry.power_percent = 0.;
    }
    sandbox.save_project(&project);
    assert_eq!(json_output(&sandbox.run(&exact), 0)["groups"], json!([]));
}

#[test]
fn bsl_fiber_oscillator_reference_requires_a_single_group_and_verified_mode() {
    use beambench_core::galvo::BslMasterOscillatorTiming;
    let (sandbox, mut project, mut profile) = bsl_artwork_fixture();
    let plan = |profile: &MachineProfile| {
        export_test_galvo_profile(&sandbox, profile);
        json_output(
            &sandbox.run(&[
                "machine",
                "prepare-bsl-job",
                "input.lzrproj",
                "--galvo-profile",
                "offline.bbprofile",
                "--area-profile",
                "area.json",
                "--json",
            ]),
            0,
        )
    };
    profile.galvo.as_mut().unwrap().sources[1].g3_laser_mode = Some(3);
    let timing = BslMasterOscillatorTiming {
        open_us: 8000,
        close_us: 123,
        leak_type: Some(0),
    };
    profile.galvo.as_mut().unwrap().sources[1].g3_mo_timing = Some(timing);
    assert!(plan(&profile).get("fiber_oscillator").is_none());
    project.layers.last_mut().unwrap().entries.truncate(1);
    sandbox.save_project(&project);
    let single = plan(&profile);
    assert_eq!(single["groups"].as_array().unwrap().len(), 1);
    assert_eq!(
        single["fiber_oscillator"]["job_ready"],
        json!({"function":"n_enable_laser","delay_us":8000})
    );
    let off = json!({"function":"n_disable_laser","delay_us":0});
    assert_eq!(single["fiber_oscillator"]["job_exit"], off);
    assert_eq!(single["fiber_oscillator"]["stopped_job_cleanup"], off);
    for mode in [None, Some(1), Some(2)] {
        profile.galvo.as_mut().unwrap().sources[1].g3_mo_timing = Some(BslMasterOscillatorTiming {
            leak_type: mode,
            ..timing
        });
        assert!(plan(&profile).get("fiber_oscillator").is_none());
    }
    profile.galvo.as_mut().unwrap().sources[1].g3_mo_timing = Some(BslMasterOscillatorTiming {
        open_us: 65536,
        ..timing
    });
    let oversized = plan(&profile);
    assert!(oversized.get("fiber_oscillator").is_none());
    assert!(oversized["warnings"].to_string().contains("65535"));
}

#[test]
fn bsl_job_translates_source_units_and_warns_once_per_fractional_fiber() {
    let (sandbox, mut project, mut profile) = bsl_artwork_fixture();
    profile.galvo.as_mut().unwrap().g3_source_selector =
        Some(beambench_core::galvo::BslSourceSelector {
            output_bit: 4,
            active_high: true,
        });
    profile.galvo.as_mut().unwrap().sources[0].pwm_duty_map_percent =
        Some(std::array::from_fn(|point| (point * 10) as f64));
    profile.galvo.as_mut().unwrap().sources[1].pulse_widths_ns = vec![200];
    profile.galvo.as_mut().unwrap().sources[1].fiber_power_map_percent =
        Some(std::array::from_fn(|point| (point * 10) as f64));
    export_test_galvo_profile(&sandbox, &profile);
    for (i, entry) in project
        .layers
        .last_mut()
        .unwrap()
        .entries
        .iter_mut()
        .enumerate()
    {
        entry.power_percent = if i == 1 { 0.5 } else { 0.84 };
        entry.galvo.as_mut().unwrap().frequency_khz = Some(30.1);
    }
    sandbox.save_project(&project);
    let args = [
        "machine",
        "prepare-bsl-job",
        "input.lzrproj",
        "--galvo-profile",
        "offline.bbprofile",
        "--area-profile",
        "area.json",
        "--json",
    ];
    let plan = json_output(&sandbox.run(&args), 0);
    let groups = plan["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    for (group, source) in groups.iter().zip(["ir", "blue", "ir"]) {
        assert_eq!(group["source_id"], source);
        let settings = &group["operations"][1];
        assert_eq!(settings["operation"], "require_source_settings");
        assert_eq!(settings["frequency_khz"], 30.1);
        let native = &settings["lcs2"];
        assert_eq!(group["source_output"]["output_bit"], 4);
        assert_eq!(group["source_output"]["mask"], 16);
        assert_eq!(
            group["source_output"]["value"],
            if source == "ir" { 0 } else { 16 }
        );
        assert!((native["period_us"].as_f64().unwrap() - 1000.0 / 30.1).abs() < 1e-12);
        if source == "ir" {
            assert!(settings.get("pwm_estimate").is_none());
            assert!(settings.get("lcs2_pwm_timing").is_none());
            assert_eq!(settings["power_percent"], 1.0);
            assert_eq!(
                settings["controller_power"],
                serde_json::json!({"source":"fiber","level_2_0_61":655,"level_2_0_65":2})
            );
            assert_eq!(native["source"], "fiber");
            assert_eq!(native["mopa_width_ns"], 200);
            assert_eq!(native["power_percent_u8"], 1);
        } else {
            assert_eq!(settings["power_percent"], 0.5);
            assert_eq!(settings["pwm_estimate"]["duty_percent"], 0.5);
            assert_eq!(
                settings["controller_power"],
                serde_json::json!({
                    "source":"diode_pwm","period_ticks":1595,"high_ticks":8
                })
            );
            let high = settings["pwm_estimate"]["high_time_us"].as_f64().unwrap();
            assert!((high - (1000. / 30.1) * 0.005).abs() < 1e-12);
            assert_eq!(
                settings["lcs2_pwm_timing"],
                serde_json::json!({
                    "period_us": native["period_us"], "pulse_length_us": high
                })
            );
            assert_eq!(native["source"], "diode_pwm");
            assert!(native.get("mopa_width_ns").is_none());
            assert!(native.get("power_percent_u8").is_none());
        }
    }
    let count_warnings = |plan: &serde_json::Value| {
        plan["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| {
                w["message"]
                    .as_str()
                    .unwrap()
                    .contains("nearest whole percent")
            })
            .count()
    };
    assert_eq!(count_warnings(&plan), 1);
    for entry in &mut project.layers.last_mut().unwrap().entries {
        entry.power_percent = 1.;
    }
    sandbox.save_project(&project);
    let whole = json_output(&sandbox.run(&args), 0);
    assert_eq!(count_warnings(&whole), 0);
    assert_eq!(
        whole["groups"][0]["operations"][1]["lcs2"]["power_percent_u8"],
        1
    );
    profile.galvo.as_mut().unwrap().sources[1].pulse_widths_ns = vec![70000];
    export_test_galvo_profile(&sandbox, &profile);
    let invalid = sandbox.run(&args);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stdout).contains("70000 ns"));
}

#[test]
fn bsl_job_rejects_unrepresentable_timing_and_excess_machine_power() {
    let (sandbox, mut project, mut profile) = bsl_artwork_fixture();
    let args = [
        "machine",
        "prepare-bsl-job",
        "input.lzrproj",
        "--galvo-profile",
        "offline.bbprofile",
        "--area-profile",
        "area.json",
        "--json",
    ];
    profile.max_power_percent = 0.5;
    export_test_galvo_profile(&sandbox, &profile);
    let err = sandbox.run(&args);
    assert!(!err.status.success());
    assert!(String::from_utf8_lossy(&err.stdout).contains("machine profile limit"));
    profile.max_power_percent = 1.;
    export_test_galvo_profile(&sandbox, &profile);
    for (delay, jump_speed, error) in [
        (-1, 600., "instruction range"),
        (65_536, 600., "instruction range"),
        (0, -1., "jump_speed_mm_min"),
    ] {
        project.layers.last_mut().unwrap().entries[0]
            .galvo
            .as_mut()
            .unwrap()
            .timing = Some(beambench_core::galvo::GalvoTiming {
            laser_on_delay_us: delay,
            jump_speed_mm_min: jump_speed,
            ..Default::default()
        });
        sandbox.save_project(&project);
        let result = sandbox.run(&args);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stdout).contains(error),
            "{result:?}"
        );
    }
}

#[test]
fn galvo_dry_run_counts_virtual_marks_per_named_source_without_installing_profile() {
    use beambench_core::galvo::{
        GalvoEntrySettings, GalvoProfileSettings, GalvoSource, GalvoSourceKind,
    };
    let sandbox = Sandbox::new();
    let (mut project, _) = sandbox.project();
    let layer = project.layers.last_mut().unwrap();
    layer.primary_entry_mut().galvo = Some(GalvoEntrySettings {
        source_id: Some("fiber".into()),
        ..Default::default()
    });
    let mut diode = beambench_core::layer::CutEntry::new(OperationType::Line);
    diode.galvo = Some(GalvoEntrySettings {
        source_id: Some("diode".into()),
        ..Default::default()
    });
    diode.vector_settings.as_mut().unwrap().passes = 2;
    diode.power_percent = 1.0;
    layer.entries.push(diode);
    sandbox.save_project(&project);
    let mut profile = MachineProfile {
        galvo: Some(GalvoProfileSettings {
            field_width_mm: 400.0,
            field_height_mm: 400.0,
            sources: [
                ("diode", GalvoSourceKind::Diode),
                ("fiber", GalvoSourceKind::Fiber),
            ]
            .into_iter()
            .map(|(id, kind)| GalvoSource {
                id: id.into(),
                kind,
                ..Default::default()
            })
            .collect(),
            ..Default::default()
        }),
        ..Default::default()
    };
    export_test_galvo_profile(&sandbox, &profile);
    let settings_path = sandbox.0.path().join("settings.json");
    std::fs::remove_file(&settings_path).unwrap();
    let args = [
        "job",
        "dry-run",
        "input.lzrproj",
        "--galvo-profile",
        "offline.bbprofile",
        "--json",
    ];
    let result = json_output(&sandbox.run(&args), 0);
    assert_eq!(result["mode"], "offline_galvo");
    assert_eq!(result["sources"][0]["id"], "diode");
    assert_eq!(result["sources"][0]["mark_segments"], 8);
    assert_eq!(result["sources"][1]["id"], "fiber");
    assert_eq!(result["sources"][1]["mark_segments"], 4);
    assert_eq!(result["mark_segments"], 12);
    assert!(result.get("gcode_lines").is_none());

    profile.galvo.as_mut().unwrap().field_width_mm = 1.0;
    export_test_galvo_profile(&sandbox, &profile);
    let error = json_output(&sandbox.run(&args), 1);
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("outside")
    );
    let settings = profile.galvo.as_mut().unwrap();
    settings.field_width_mm = 400.0;
    settings.sources.remove(0);
    export_test_galvo_profile(&sandbox, &profile);
    let error = json_output(&sandbox.run(&args), 1);
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("diode")
    );

    for entry in &mut project.layers.last_mut().unwrap().entries {
        entry.power_percent = 0.0;
    }
    sandbox.save_project(&project);
    let result = json_output(&sandbox.run(&args), 0);
    assert_eq!(result["mark_segments"], 0);
    assert!(!settings_path.exists());
}

/// The regression project plus a 20 mm black picture set to four sliced
/// depth passes at 0.1 mm.
fn save_sliced_depth_project(sandbox: &Sandbox) -> (Project, MachineProfile) {
    use beambench_common::raster_types::RasterMode;
    use beambench_core::{Asset, AssetMediaType};
    let (mut project, profile) = sandbox.project();
    // A 10 x 10 px picture that is black all over.
    let png = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 10, 0, 0, 0, 10, 8,
        0, 0, 0, 0, 168, 89, 144, 97, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 160, 39, 0, 0,
        0, 110, 0, 1, 72, 93, 122, 99, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let asset = Asset::new(
        "relief.png",
        AssetMediaType::Png,
        png.len() as u64,
        Some(10),
        Some(10),
    );
    let asset_key = asset.id.to_string();
    project.add_asset(asset, png);
    let mut layer = Layer::new("Relief", OperationType::Image);
    {
        let entry = layer.primary_entry_mut();
        entry.power_percent = 5.0;
        let raster = entry.raster_settings.as_mut().unwrap();
        raster.mode = RasterMode::DepthMap;
        raster.line_interval_mm = 0.1;
        raster.dpi = 254;
        raster.depth_layers = 4;
    }
    project.add_object(ProjectObject::new(
        "relief",
        layer.id,
        Bounds::new(Point2D::new(40.0, 40.0), Point2D::new(60.0, 60.0)),
        ObjectData::RasterImage {
            asset_key,
            original_width_px: 10,
            original_height_px: 10,
            adjustments: None,
            masks: Vec::new(),
        },
    ));
    project.layers.push(layer);
    sandbox.save_project(&project);
    (project, profile)
}

#[test]
fn galvo_dry_run_marks_a_sliced_depth_image() {
    use beambench_core::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind};
    let sandbox = Sandbox::new();
    save_sliced_depth_project(&sandbox);
    export_test_galvo_profile(
        &sandbox,
        &MachineProfile {
            galvo: Some(GalvoProfileSettings {
                field_width_mm: 400.0,
                field_height_mm: 400.0,
                sources: vec![GalvoSource {
                    id: "fiber".into(),
                    kind: GalvoSourceKind::Fiber,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let result = json_output(
        &sandbox.run(&[
            "job",
            "dry-run",
            "input.lzrproj",
            "--galvo-profile",
            "offline.bbprofile",
            "--json",
        ]),
        0,
    );
    assert_eq!(result["mode"], "offline_galvo");
    // The rectangle's four sides, then four passes of 200 hatch lines.
    assert_eq!(result["mark_segments"], 4 + 4 * 200);
}

#[test]
fn grbl_dry_run_and_export_keep_all_four_slices() {
    let sandbox = Sandbox::new();
    save_sliced_depth_project(&sandbox);
    json_output(
        &sandbox.run(&["job", "dry-run", "input.lzrproj", "--json"]),
        0,
    );
    json_output(
        &sandbox.run(&["export", "gcode", "input.lzrproj", "out.gcode", "--json"]),
        0,
    );
    let text = std::fs::read_to_string(sandbox.0.path().join("out.gcode")).unwrap();
    // 200 rows per slice at 5% of the saved S200 range. The outline uses S100.
    assert_eq!(
        text.lines()
            .filter(|l| l.starts_with("G1 ") && l.split_whitespace().any(|word| word == "S10"))
            .count(),
        800
    );
    assert!(
        text.lines()
            .any(|l| l.starts_with("G1 ") && l.contains("S0"))
    );
}

#[test]
fn grbl_depth_resume_keeps_cleanup_and_dynamic_power_and_checks_overscan() {
    let sandbox = Sandbox::new();
    let (mut project, mut profile) = save_sliced_depth_project(&sandbox);
    profile.use_constant_power = false;
    sandbox.settings(&AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile],
        ..Default::default()
    });
    let settings = project
        .layers
        .last_mut()
        .unwrap()
        .primary_entry_mut()
        .raster_settings
        .as_mut()
        .unwrap();
    settings.depth_start_layer = 3;
    settings.overscan_mm = 2.;
    settings.depth_cleanup = Some(beambench_core::DepthCleanup {
        every_n_passes: 2,
        line_interval_mm: 0.1,
        power_percent: 3.,
        speed_mm_min: 750.,
        ..Default::default()
    });
    sandbox.save_project(&project);
    let export = ["export", "gcode", "input.lzrproj", "out.gcode", "--json"];
    json_output(&sandbox.run(&export), 0);
    let output = sandbox.0.path().join("out.gcode");
    let text = std::fs::read_to_string(&output).unwrap();
    let mut powers = Vec::new();
    for line in text.lines().filter(|l| l.starts_with("G1 ")) {
        for word in line.split_whitespace() {
            if matches!(word, "S10" | "S6") {
                powers.push(word);
            }
        }
    }
    // Two main slices and one cleanup, with no rerun of passes 1 and 2.
    assert_eq!(powers.len(), 600);
    assert!(powers[..400].iter().all(|&p| p == "S10"));
    assert!(powers[400..].iter().all(|&p| p == "S6"));
    assert!(text.contains("M4 S0"));
    assert!(text.contains("F750"));
    assert!(!text.split_whitespace().any(|word| word.starts_with('Z')));
    // The image fits, but the lead-in of the horizontal pass does not.
    project.objects.last_mut().unwrap().bounds =
        Bounds::new(Point2D::new(1., 40.), Point2D::new(21., 60.));
    sandbox.save_project(&project);
    let error = json_output(&sandbox.run(&export), 1);
    let message = error["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("raster_motion_off_bed") || message.contains("bounds_exceeded"),
        "{message}"
    );
    assert_eq!(std::fs::read_to_string(output).unwrap(), text);
}

#[test]
fn an_unsupported_controller_refuses_a_sliced_depth_image() {
    let sandbox = Sandbox::new();
    let (_, mut profile) = save_sliced_depth_project(&sandbox);
    profile.firmware_type = "marlin".into();
    sandbox.settings(&AppSettings {
        active_profile_id: Some(profile.id),
        machine_profiles: vec![profile],
        ..Default::default()
    });
    std::fs::write(sandbox.0.path().join("out.gcode"), "original").unwrap();
    for args in [
        vec!["job", "dry-run", "input.lzrproj", "--json"],
        vec!["export", "gcode", "input.lzrproj", "out.gcode", "--json"],
    ] {
        let error = json_output(&sandbox.run(&args), 1);
        assert_eq!(
            error["error"]["message"],
            "3D Sliced engraving needs a GRBL gantry or a galvo machine.",
            "{args:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(sandbox.0.path().join("out.gcode")).unwrap(),
        "original"
    );
}

#[test]
fn offline_export_uses_saved_profile_power_scaling_and_mode() {
    let sandbox = Sandbox::new();
    sandbox.project();
    json_output(
        &sandbox.run(&["export", "gcode", "input.lzrproj", "out.gcode", "--json"]),
        0,
    );
    let gcode = std::fs::read_to_string(sandbox.0.path().join("out.gcode")).unwrap();
    assert!(
        gcode.contains("M3"),
        "configured constant power missing: {gcode}"
    );
    assert!(
        gcode.split_whitespace().any(|word| word == "S100"),
        "50% of S200 missing: {gcode}"
    );
    assert!(
        !gcode.contains("S500"),
        "default S1000 scaling must not leak into output"
    );
}

#[test]
fn offline_output_rejects_runtime_dependent_or_missing_profile_jobs() {
    for mode in [
        beambench_common::StartFromMode::CurrentPosition,
        beambench_common::StartFromMode::UserOrigin,
    ] {
        let sandbox = Sandbox::new();
        let (mut project, _) = sandbox.project();
        project.start_from = mode;
        project.user_origin = None;
        sandbox.save_project(&project);
        std::fs::write(sandbox.0.path().join("out.gcode"), "original").unwrap();
        json_output(
            &sandbox.run(&["export", "gcode", "input.lzrproj", "out.gcode", "--json"]),
            1,
        );
        assert_eq!(
            std::fs::read_to_string(sandbox.0.path().join("out.gcode")).unwrap(),
            "original"
        );
        json_output(
            &sandbox.run(&["job", "dry-run", "input.lzrproj", "--json"]),
            1,
        );
        json_output(
            &sandbox.run(&["preview", "generate", "input.lzrproj", "--json"]),
            1,
        );
    }
    let sandbox = Sandbox::new();
    sandbox.project();
    sandbox.settings(&AppSettings::default());
    let value = json_output(
        &sandbox.run(&["export", "gcode", "input.lzrproj", "out.gcode", "--json"]),
        1,
    );
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not configured")
    );
    assert!(!sandbox.0.path().join("out.gcode").exists());
}

#[test]
fn offline_export_rejects_empty_and_out_of_machine_bounds_output() {
    for empty in [true, false] {
        let sandbox = Sandbox::new();
        let (mut project, mut profile) = sandbox.project();
        if empty {
            project.objects.clear();
            sandbox.save_project(&project);
        } else {
            profile.bed_width_mm = 15.0;
            sandbox.settings(&AppSettings {
                active_profile_id: Some(profile.id),
                machine_profiles: vec![profile],
                ..Default::default()
            });
        }
        std::fs::write(sandbox.0.path().join("out.gcode"), "original").unwrap();
        json_output(
            &sandbox.run(&["export", "gcode", "input.lzrproj", "out.gcode", "--json"]),
            1,
        );
        assert_eq!(
            std::fs::read_to_string(sandbox.0.path().join("out.gcode")).unwrap(),
            "original"
        );
    }
}

#[test]
fn export_cannot_overwrite_its_input_project() {
    let sandbox = Sandbox::new();
    sandbox.project();
    let original = std::fs::read(sandbox.0.path().join("input.lzrproj")).unwrap();
    json_output(
        &sandbox.run(&[
            "export",
            "gcode",
            "input.lzrproj",
            "./input.lzrproj",
            "--json",
        ]),
        1,
    );
    assert_eq!(
        original,
        std::fs::read(sandbox.0.path().join("input.lzrproj")).unwrap()
    );
}

#[test]
fn exports_without_paths_write_file_contents_to_stdout() {
    let sandbox = Sandbox::new();
    let _server = MockApi::new(
        &sandbox,
        vec![
            reply(200, json!({"format":"svg","content":"<svg/>"})),
            reply(200, json!({"format":"pdf","content_base64":"JVBERg=="})),
        ],
    );
    let svg = sandbox.run(&["export", "svg"]);
    assert!(svg.status.success());
    assert_eq!(svg.stdout, b"<svg/>");
    let pdf = sandbox.run(&["export", "pdf"]);
    assert!(pdf.status.success());
    assert_eq!(pdf.stdout, b"%PDF");
}

#[test]
fn incomplete_masked_image_plan_cannot_be_exported_or_reported_as_a_dry_run() {
    use beambench_core::object::{ImageMaskPolarity, ImageMaskRef};
    use beambench_core::{Asset, AssetMediaType};
    let sandbox = Sandbox::new();
    let (mut project, _) = sandbox.project();
    let mask_id = project.objects[0].id;
    project.objects[0].data = ObjectData::VectorPath {
        path_data: "M10 10 L30 30".into(),
        closed: false,
        ruler_guide_axis: None,
    };
    let png = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 10, 0, 0, 0, 10, 8,
        0, 0, 0, 0, 168, 89, 144, 97, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 160, 39, 0, 0,
        0, 110, 0, 1, 72, 93, 122, 99, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let asset = Asset::new(
        "black.png",
        AssetMediaType::Png,
        png.len() as u64,
        Some(10),
        Some(10),
    );
    let asset_key = asset.id.to_string();
    project.add_asset(asset, png);
    let layer = Layer::new("Image", OperationType::Image);
    project.add_object(ProjectObject::new(
        "image",
        layer.id,
        Bounds::new(Point2D::new(10.0, 10.0), Point2D::new(30.0, 30.0)),
        ObjectData::RasterImage {
            asset_key,
            original_width_px: 10,
            original_height_px: 10,
            adjustments: None,
            masks: vec![ImageMaskRef {
                object_id: mask_id,
                polarity: ImageMaskPolarity::KeepInside,
            }],
        },
    ));
    project.layers.push(layer);
    sandbox.save_project(&project);
    let plan = beambench_planner::build_plan(&project).unwrap();
    assert!(
        !plan.segments.is_empty(),
        "fixture must include successful output too"
    );
    assert!(
        !plan.failed_entries.is_empty(),
        "fixture must expose a partial plan"
    );
    std::fs::write(sandbox.0.path().join("out.gcode"), "original").unwrap();
    export_test_galvo_profile(
        &sandbox,
        &MachineProfile {
            galvo: Some(Default::default()),
            ..Default::default()
        },
    );
    for args in [
        vec!["export", "gcode", "input.lzrproj", "out.gcode", "--json"],
        vec!["job", "dry-run", "input.lzrproj", "--json"],
        vec![
            "job",
            "dry-run",
            "input.lzrproj",
            "--galvo-profile",
            "offline.bbprofile",
            "--json",
        ],
        vec!["preview", "stats", "input.lzrproj", "--json"],
    ] {
        let error = json_output(&sandbox.run(&args), 1);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("failed planning")
        );
    }
    assert_eq!(
        std::fs::read_to_string(sandbox.0.path().join("out.gcode")).unwrap(),
        "original"
    );
}

#[test]
fn cli_sends_network_api_token_as_bearer_header() {
    let sandbox = Sandbox::new();
    let api = MockApi::new(&sandbox, vec![reply(200, json!({"project":null}))]);
    let token = "0123456789abcdef0123456789abcdef";
    json_output(
        &sandbox.run_with_token(&["agent", "state", "--json"], token),
        0,
    );
    assert_eq!(
        api.requests()[0].authorization.as_deref(),
        Some("Bearer 0123456789abcdef0123456789abcdef")
    );
}

/// The signed test catalog and its key, shared with the service tests.
fn catalog_fixture(name: &str) -> String {
    format!(
        "{}/../beambench-service/assets/test/laser-catalog/{name}",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[test]
fn a_catalog_with_a_skipped_entry_fails_the_check() {
    let sandbox = Sandbox::new();
    let catalog = json!({
        "schema": 1, "serial": 5, "published": "2026-12-15", "min_app_version": "0.2.53",
        "galvo_facts": [{ "id": "power", "matches": { "laser_type": 3 }, "effect": { "kind": "set_power" } }],
    });
    std::fs::write(sandbox.0.path().join("catalog.json"), catalog.to_string()).unwrap();
    let output = sandbox.run(&["laser-catalog", "check", "catalog.json"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("galvo_facts[0]"),
        "{output:?}"
    );
    let good = json!({
        "schema": 1, "serial": 5, "published": "2026-12-15", "min_app_version": "0.2.53",
    });
    std::fs::write(sandbox.0.path().join("catalog.json"), good.to_string()).unwrap();
    let checked = json_output(
        &sandbox.run(&["laser-catalog", "check", "catalog.json", "--json"]),
        0,
    );
    assert_eq!(checked["serial"], 5);
}

#[test]
fn a_serial_not_above_the_live_one_fails_the_check() {
    let sandbox = Sandbox::new();
    let path = catalog_fixture("catalog.json");
    let same = sandbox.run(&["laser-catalog", "check", &path, "--live-serial", "2"]);
    assert!(!same.status.success());
    assert!(
        String::from_utf8_lossy(&same.stderr).contains("serial"),
        "{same:?}"
    );
    let newer = sandbox.run(&["laser-catalog", "check", &path, "--live-serial", "1"]);
    assert!(newer.status.success(), "{newer:?}");
}

#[test]
fn verify_accepts_the_test_catalog() {
    let sandbox = Sandbox::new();
    let key = std::fs::read_to_string(catalog_fixture("test.pub")).unwrap();
    let output = sandbox.run(&[
        "laser-catalog",
        "verify",
        &catalog_fixture("catalog.json"),
        &catalog_fixture("catalog.json.sig"),
        "--pubkey",
        key.trim(),
    ]);
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn verify_rejects_a_changed_catalog() {
    let sandbox = Sandbox::new();
    let key = std::fs::read_to_string(catalog_fixture("test.pub")).unwrap();
    let changed = std::fs::read_to_string(catalog_fixture("catalog.json"))
        .unwrap()
        .replace("\"serial\": 2", "\"serial\": 3");
    std::fs::write(sandbox.0.path().join("catalog.json"), changed).unwrap();
    let output = sandbox.run(&[
        "laser-catalog",
        "verify",
        "catalog.json",
        &catalog_fixture("catalog.json.sig"),
        "--pubkey",
        key.trim(),
    ]);
    assert!(!output.status.success());
}

fn sample_declarative_profile_json(id: &str) -> serde_json::Value {
    json!({
        "id": id,
        "version": 1,
        "name": "Example Diode 20W",
        "manufacturer": "Example Laser",
        "model": "Diode 20W",
        "description": { "en": "Documentation-based GRBL diode profile." },
        "advisory": { "en": "400 x 400 mm, front-left origin, S1000." },
        "controller_family": "grbl",
        "default_baud_rate": 115200,
        "bed_width_mm": 400.0,
        "bed_height_mm": 400.0,
        "max_speed_mm_min": 12000.0,
        "max_power_percent": 100.0,
        "s_value_max": 1000,
        "homing_enabled": false,
        "origin": "bottom_left",
        "preferred_default_origin": "bottom_left",
        "transfer_mode": "buffered",
        "gcode": {
            "air_assist_on": "M8",
            "air_assist_off": "M9",
            "air_assist_on_delay_ms": 200,
            "job_header": "G21\nG90",
            "job_footer": "M5"
        },
        "source_capabilities": {
            "source_kind": "diode"
        },
        "evidence": {
            "level": "documentation_based",
            "sources": ["https://example.invalid/diode-20w"],
            "firmware_scope": "GRBL 1.1h"
        }
    })
}

#[test]
fn laser_catalog_check_reports_declarative_profiles_and_rejects_duplicate_ids() {
    let sandbox = Sandbox::new();
    let ok_catalog = json!({
        "schema": 1,
        "serial": 6,
        "published": "2026-12-20",
        "min_app_version": "0.2.53",
        "declarative_profiles": [sample_declarative_profile_json("example_diode_20w")]
    });
    std::fs::write(sandbox.0.path().join("ok.json"), ok_catalog.to_string()).unwrap();
    let checked = json_output(
        &sandbox.run(&["laser-catalog", "check", "ok.json", "--json"]),
        0,
    );
    assert_eq!(checked["declarative_profiles"], 1);

    let dup_catalog = json!({
        "schema": 1,
        "serial": 6,
        "published": "2026-12-20",
        "min_app_version": "0.2.53",
        "declarative_profiles": [
            sample_declarative_profile_json("example_diode_20w"),
            sample_declarative_profile_json("example_diode_20w")
        ]
    });
    std::fs::write(sandbox.0.path().join("dup.json"), dup_catalog.to_string()).unwrap();
    let dup = sandbox.run(&["laser-catalog", "check", "dup.json"]);
    assert!(!dup.status.success());
    assert!(
        String::from_utf8_lossy(&dup.stderr).contains("duplicate declarative_profiles ids"),
        "{dup:?}"
    );
}

#[test]
fn laser_catalog_validate_profile_accepts_valid_and_rejects_unsafe_profiles() {
    let sandbox = Sandbox::new();
    let valid = sample_declarative_profile_json("example_diode_20w");
    std::fs::write(sandbox.0.path().join("valid.json"), valid.to_string()).unwrap();

    let human = sandbox.run(&["laser-catalog", "validate-profile", "valid.json"]);
    assert!(human.status.success(), "{human:?}");
    assert!(
        String::from_utf8_lossy(&human.stdout).contains("example_diode_20w"),
        "{human:?}"
    );

    let structured = json_output(
        &sandbox.run(&["laser-catalog", "validate-profile", "valid.json", "--json"]),
        0,
    );
    assert_eq!(structured["valid"], true);
    assert_eq!(structured["id"], "example_diode_20w");
    assert_eq!(structured["evidence_level"], "documentation_based");

    let mut unsafe_gcode = sample_declarative_profile_json("unsafe_diode");
    unsafe_gcode["gcode"]["job_header"] = json!("$32=1");
    std::fs::write(
        sandbox.0.path().join("unsafe.json"),
        unsafe_gcode.to_string(),
    )
    .unwrap();
    let rejected = sandbox.run(&["laser-catalog", "validate-profile", "unsafe.json"]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("gcode.job_header"),
        "{rejected:?}"
    );

    let mut supported = sample_declarative_profile_json("bad_evidence");
    supported["evidence"]["level"] = json!("supported");
    std::fs::write(
        sandbox.0.path().join("supported.json"),
        supported.to_string(),
    )
    .unwrap();
    let rejected_evidence = sandbox.run(&["laser-catalog", "validate-profile", "supported.json"]);
    assert!(!rejected_evidence.status.success());
}

#[test]
fn recording_and_report_submission_are_separate_confirmations() {
    let sandbox = Sandbox::new();
    for (args, expected) in [
        (
            vec![
                "capture",
                "tcp",
                "--target",
                "127.0.0.1:1",
                "--output",
                "recording.zip",
                "--json",
            ],
            "confirm_recording",
        ),
        (
            vec![
                "feedback",
                "submit",
                "--description",
                "example",
                "--endpoint",
                "http://127.0.0.1:1",
                "--json",
            ],
            "confirm_submit",
        ),
    ] {
        assert_eq!(
            json_output(&sandbox.run(&args), 4)["missing"],
            json!([expected])
        );
    }
}

#[test]
fn offline_agent_reference_and_validation_use_wire_field_names() {
    let sandbox = Sandbox::new();
    let result = json_output(
        &sandbox.run(&["agent", "types", "PdfPageSelection", "--json"]),
        0,
    );
    assert!(
        result["types"][0]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "documentEpoch")
    );
    let input = sandbox.0.path().join("height.json");
    let args = [
        "agent",
        "validate",
        "project",
        "set-material-height",
        "--input",
        "height.json",
        "--json",
    ];
    std::fs::write(&input, r#"{"value":3}"#).unwrap();
    assert_eq!(json_output(&sandbox.run(&args), 0)["valid"], true);
    std::fs::write(input, r#"{"value":"wrong"}"#).unwrap();
    json_output(&sandbox.run(&args), 3);
}
