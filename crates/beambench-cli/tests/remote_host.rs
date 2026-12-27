//! Launch the actual headless executable with isolated settings. Runs on Windows
//! and Linux CI as well as macOS; no Beam Bench desktop window is involved.
use beambench_core::{AppSettings, MachineProfile};
use beambench_service::{ServiceContext, ops::profiles};
use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Host(Child);
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn headless_host_uses_imported_profile_and_requires_network_authentication() {
    let directory = tempfile::Builder::new()
        .prefix("Beam Bench remote host ")
        .tempdir()
        .unwrap();
    std::fs::write(
        directory.path().join("automation-permissions.json"),
        r#"{"level":"setup","overrides":{"profiles":"allow"}}"#,
    )
    .unwrap();
    let path = directory.path().join("laser.bbprofile");
    let profile = MachineProfile {
        name: "Stationary laser".into(),
        ..Default::default()
    };
    let ctx = ServiceContext::with_settings(AppSettings {
        machine_profiles: vec![profile.clone()],
        ..Default::default()
    });
    profiles::export_machine_profile_to_path(&ctx, profile.id, &path).unwrap();
    let exe = env!("CARGO_BIN_EXE_beambench-cli");
    let import = Command::new(exe)
        .env_remove("NEXTEST_EXECUTION_MODE")
        .args(["host", "import-profile"])
        .arg(path)
        .env("BEAMBENCH_CONFIG_DIR", directory.path())
        .output()
        .unwrap();
    assert!(
        import.status.success(),
        "{}",
        String::from_utf8_lossy(&import.stderr)
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    // A targeted Windows console event must never hit cargo or the CI runner.
    #[cfg(windows)]
    let _console = windows_console::Console::ensure();
    let mut host_command = Command::new(exe);
    host_command
        .env_remove("NEXTEST_EXECUTION_MODE")
        .args(["host", "serve", "--network", "--port", &port.to_string()])
        .env("BEAMBENCH_CONFIG_DIR", directory.path())
        .env(
            "BEAMBENCH_API_TOKEN",
            "headless-test-token-at-least-32-characters",
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        host_command
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP);
    }
    let mut host = Host(host_command.spawn().unwrap());
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("http://127.0.0.1:{port}/api/v1/remote/status");
    let deadline = Instant::now() + Duration::from_secs(15);
    let response = loop {
        if let Ok(response) = client
            .get(&url)
            .bearer_auth("headless-test-token-at-least-32-characters")
            .send()
        {
            break response;
        }
        assert!(
            host.0.try_wait().unwrap().is_none(),
            "Headless host exited during startup"
        );
        assert!(Instant::now() < deadline, "Headless host did not start");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(response.status().is_success());
    let snapshot: serde_json::Value = response.json().unwrap();
    assert_eq!(snapshot["protocol_version"], 1);
    assert_eq!(snapshot["profiles"][0]["name"], "Stationary laser");
    assert_eq!(client.get(&url).send().unwrap().status().as_u16(), 401);
    #[cfg(unix)]
    assert!(
        Command::new("kill")
            .args(["-TERM", &host.0.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    #[cfg(windows)]
    windows_console::stop_group(host.0.id());
    #[cfg(any(unix, windows))]
    {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = host.0.try_wait().unwrap() {
                assert!(
                    status.success(),
                    "Host did not exit cleanly after its stop signal: {status}"
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Host did not handle its stop signal"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
/// A closed terminal or a dropped SSH session sends the host a hang-up. Left
/// unhandled, that kills the process before it can stop the laser.
#[cfg(unix)]
#[test]
fn headless_host_shuts_down_cleanly_when_its_terminal_hangs_up() {
    let directory = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut host = Host(
        Command::new(env!("CARGO_BIN_EXE_beambench-cli"))
            .env_remove("NEXTEST_EXECUTION_MODE")
            .args(["host", "serve", "--port", &port.to_string()])
            .env("BEAMBENCH_CONFIG_DIR", directory.path())
            .env_remove("BEAMBENCH_API_TOKEN")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("http://127.0.0.1:{port}/api/v1/remote/status");
    let deadline = Instant::now() + Duration::from_secs(15);
    while client.get(&url).send().is_err() {
        assert!(
            host.0.try_wait().unwrap().is_none(),
            "Headless host exited during startup"
        );
        assert!(Instant::now() < deadline, "Headless host did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        Command::new("kill")
            .args(["-HUP", &host.0.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = host.0.try_wait().unwrap() {
            // A clean exit means the machine shutdown ran to the end. A
            // process killed by the signal reports no exit code at all.
            assert!(
                status.success(),
                "Host was killed by the hang-up instead of shutting down: {status}"
            );
            break;
        }
        assert!(Instant::now() < deadline, "Host did not handle the hang-up");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The documented SSH tunnel setup: a host on its loopback listener with a
/// token, reached through a forwarded port on the laptop.
#[test]
fn local_host_with_a_token_requires_it_and_accepts_a_forwarded_port() {
    const TOKEN: &str = "tunnel-test-token-at-least-32-characters";
    let directory = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let _host = Host(
        Command::new(env!("CARGO_BIN_EXE_beambench-cli"))
            .env_remove("NEXTEST_EXECUTION_MODE")
            .args(["host", "serve", "--port", &port.to_string()])
            .env("BEAMBENCH_CONFIG_DIR", directory.path())
            .env("BEAMBENCH_API_TOKEN", TOKEN)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("http://127.0.0.1:{port}/api/v1/remote/status");
    let deadline = Instant::now() + Duration::from_secs(30);
    let without_token = loop {
        if let Ok(response) = client.get(&url).send() {
            break response;
        }
        assert!(Instant::now() < deadline, "Headless host did not start");
        std::thread::sleep(Duration::from_millis(50));
    };
    // Another program on the host computer, without the token.
    assert_eq!(without_token.status().as_u16(), 401);
    // The laptop's request through the tunnel names the forwarded port.
    let through_tunnel = client
        .get(&url)
        .header("Host", "127.0.0.1:5901")
        .bearer_auth(TOKEN);
    assert!(through_tunnel.send().unwrap().status().is_success());
    // The forwarded port alone, without the token, is not enough.
    let forwarded_without_token = client.get(&url).header("Host", "127.0.0.1:5901");
    assert_eq!(
        forwarded_without_token.send().unwrap().status().as_u16(),
        401
    );
}

#[test]
fn numbered_host_rebinds_without_resetting_or_enabling_network_access() {
    let directory = tempfile::tempdir().unwrap();
    let token = "host-listener-test-at-least-32-characters";
    std::fs::write(
        directory.path().join("automation-permissions.json"),
        r#"{"level":"design","overrides":{"settings":"allow"}}"#,
    )
    .unwrap();
    let mut child = Host(
        Command::new(env!("CARGO_BIN_EXE_beambench-cli"))
            .env_remove("NEXTEST_EXECUTION_MODE")
            .args(["host", "serve", "--instance", "2", "--port", "0"])
            .env("BEAMBENCH_CONFIG_DIR", directory.path())
            .env("BEAMBENCH_API_TOKEN", token)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    use std::io::BufRead;
    let out = std::io::BufReader::new(child.0.stdout.take().unwrap());
    let line = out
        .lines()
        .map(Result::unwrap)
        .find(|s| s.contains("host listening on"))
        .unwrap();
    let addr = line
        .split_whitespace()
        .nth(5)
        .unwrap()
        .trim_end_matches('.');
    let base = format!("http://{addr}/api/v1");
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let update = |patch: serde_json::Value| {
        client
            .post(format!("{base}/app/settings"))
            .bearer_auth(token)
            .json(&patch)
            .send()
            .unwrap()
            .status()
    };
    assert!(
        client
            .post(format!("{base}/projects"))
            .bearer_auth(token)
            .json(&serde_json::json!({"name":"Portable"}))
            .send()
            .unwrap()
            .status()
            .is_success()
    );
    assert!(!update(serde_json::json!({"api_localhost_only":false})).is_success());
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let next = reservation.local_addr().unwrap();
    assert!(!update(serde_json::json!({"api_port":next.port()})).is_success());
    drop(reservation);
    assert!(update(serde_json::json!({"api_port":next.port()})).is_success());
    let status = format!("http://{next}/api/v1/app/status");
    assert_eq!(client.get(&status).send().unwrap().status().as_u16(), 401);
    let result: serde_json::Value = client
        .get(&status)
        .bearer_auth(token)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(result["instance"], 2);
    assert_eq!(result["has_project"], true);
    assert!(directory.path().join("instances/2/settings.json").exists());
    assert!(!directory.path().join("settings.json").exists());
}

#[test]
fn network_host_refuses_to_start_without_authentication() {
    let directory = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_beambench-cli"))
        .env_remove("NEXTEST_EXECUTION_MODE")
        .args(["host", "serve", "--network"])
        .env("BEAMBENCH_CONFIG_DIR", directory.path())
        .env_remove("BEAMBENCH_API_TOKEN")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("BEAMBENCH_API_TOKEN"));
}

#[cfg(windows)]
mod windows_console {
    use windows_sys::Win32::System::Console::{
        AllocConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent,
        GetConsoleProcessList, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };

    pub struct Console {
        allocated: bool,
    }
    impl Console {
        pub fn ensure() -> Self {
            // Hosted runners can have piped stdio and no attached console.
            // Allocate one only for this test, preserving the harness's pipes.
            let mut pid = 0;
            let allocated = unsafe { GetConsoleProcessList(&mut pid, 1) } == 0;
            if allocated {
                let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                    .map(|kind| (kind, unsafe { GetStdHandle(kind) }));
                assert_ne!(
                    unsafe { AllocConsole() },
                    0,
                    "AllocConsole: {}",
                    std::io::Error::last_os_error()
                );
                for (kind, handle) in handles {
                    assert_ne!(
                        unsafe { SetStdHandle(kind, handle) },
                        0,
                        "SetStdHandle: {}",
                        std::io::Error::last_os_error()
                    );
                }
            }
            Self { allocated }
        }
    }
    impl Drop for Console {
        fn drop(&mut self) {
            if self.allocated {
                unsafe {
                    FreeConsole();
                }
            }
        }
    }
    pub fn stop_group(pid: u32) {
        assert_ne!(pid, 0, "Never broadcast a stop event to the runner console");
        // Microsoft: Ctrl+C cannot target a process group, but Ctrl+Break can.
        // https://learn.microsoft.com/en-us/windows/console/generateconsolectrlevent
        assert_ne!(
            unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) },
            0,
            "GenerateConsoleCtrlEvent: {}",
            std::io::Error::last_os_error()
        );
    }
}
