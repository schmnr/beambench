//! The optional full background host uses the normal workspace, with a hidden
//! main window and a process-scoped listener. No listener settings are persisted.
use crate::state::{ApiRuntime, FrontendReady};
use beambench_api::{ApiConfig, ApiServer, host::WorkspaceLaunch, permissions::Policy};
use beambench_service::{ServiceContext, ops::machine};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tauri::Manager;

pub fn launch_args() -> Result<Option<WorkspaceLaunch>, String> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--background-workspace")) {
        return Ok(None);
    }
    #[cfg(windows)]
    {
        // A GUI executable needs its launching console for Ctrl+C/Ctrl+Break.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        unsafe {
            AttachConsole(u32::MAX);
        }
    }
    let input = args
        .next()
        .ok_or("Missing background workspace configuration")?;
    serde_json::from_str(input.to_str().ok_or("Invalid workspace configuration")?)
        .map(Some)
        .map_err(|e| e.to_string())
}

pub fn policy(launch: &WorkspaceLaunch) -> Result<Policy, String> {
    match &launch.permissions {
        Some(path) => Policy::parse(&std::fs::read(path).map_err(|e| e.to_string())?),
        None => Ok(Policy::load()),
    }
}

pub fn start(
    app: tauri::AppHandle,
    ctx: Arc<ServiceContext>,
    runtime: &ApiRuntime,
    opts: WorkspaceLaunch,
) -> Result<(), String> {
    let server = ApiServer::new(
        ApiConfig {
            port: opts.port,
            localhost_only: !opts.network,
            bearer_token: std::env::var("BEAMBENCH_API_TOKEN").ok(),
        },
        ctx.clone(),
    )
    .with_permissions(runtime.owner.clone())
    .with_desktop(runtime.desktop.clone())
    .with_network_automation(opts.network_automation);
    server.validate_config().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn(async move {
        let run = async {
            // Don't dispatch into a webview that hasn't registered its RPC listener.
            tokio::time::timeout(Duration::from_secs(60), async {
                while !app.state::<FrontendReady>().0.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .map_err(|_| {
                "Workspace did not start. Check the graphical login and installed webview."
                    .to_owned()
            })?;
            let listener = server
                .bind_std_listener()
                .map_err(|e| format!("Cannot bind workspace: {e}"))?;
            let listener =
                tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
            println!("Beam Bench workspace listening on {}", server.listen_addr());
            server
                .run_with_listener(listener)
                .await
                .map_err(|e| e.to_string())
        };
        let stopped = tokio::select! {
            biased;
            signal = beambench_api::host::shutdown_signal() => signal.map_err(|e| e.to_string()),
            result = run => result,
        };
        if let Err(error) = &stopped {
            eprintln!("Workspace host stopped: {error}");
            tracing::error!(%error, "Workspace host stopped");
        }
        // A process stop must stop the controller even if a project is dirty.
        // Leave recovery data intact, as on interruption of the native host.
        let shutdown =
            tauri::async_runtime::spawn_blocking(move || machine::prepare_shutdown(&ctx)).await;
        let stop_failed = !matches!(shutdown, Ok(Ok(_)));
        if stop_failed {
            tracing::error!(?shutdown, "Machine stop not confirmed");
        }
        if stop_failed || stopped.is_err() {
            // On macOS a successful GUI exit request can still give the
            // launching shell a zero status. Preserve the host failure after
            // the controller shutdown attempt and Tauri resource cleanup.
            app.cleanup_before_exit();
            std::process::exit(1);
        }
        app.exit(0);
    });
    Ok(())
}
