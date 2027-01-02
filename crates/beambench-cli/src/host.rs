//! A stationary host needs no webview or desktop login to own a USB job.
mod update;
use beambench_api::{ApiConfig, ApiServer};
use beambench_service::{
    ServiceContext,
    ops::{machine, profiles},
};
use clap::Subcommand;
use std::{path::PathBuf, sync::Arc};

#[derive(Subcommand)]
pub enum HostCmd {
    /// Import a desktop-exported .bbprofile into this host's settings (run before serve)
    ImportProfile {
        /// Path to the input file
        path: PathBuf,
        /// Owner export used to authorize this import only. Does not change saved access.
        #[arg(long)]
        permissions: Option<PathBuf>,
    },
    /// Serve the machine API until stopped. Laptop disconnects do not stop jobs.
    Serve {
        /// Run the full workspace with its main window hidden. Requires a graphical login.
        #[arg(long)]
        workspace: bool,
        /// Path to the matching Beam Bench executable or macOS .app for --workspace.
        #[arg(long, requires = "workspace")]
        app: Option<PathBuf>,
        /// Separate machine settings, recovery files and workspace. Defaults to port 5899 + N.
        #[arg(long, conflicts_with="workspace",value_parser=clap::value_parser!(u32).range(1..=59636))]
        instance: Option<u32>,
        /// TCP port for this host
        #[arg(long)]
        port: Option<u16>,
        /// Listen on the LAN; requires BEAMBENCH_API_TOKEN (32+ ASCII characters)
        #[arg(long)]
        network: bool,
        /// Also allow authenticated network clients to run all automation commands
        #[arg(long, requires = "network")]
        network_automation: bool,
        /// Owner-exported permissions file. Defaults to the local desktop choices.
        #[arg(long)]
        permissions: Option<PathBuf>,
    },
}
impl HostCmd {
    pub fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        match self {
            // main::run has already checked this import against the supplied policy.
            Self::ImportProfile { path, .. } => {
                let profile =
                    profiles::import_machine_profile_from_path(&ServiceContext::new(), &path)?;
                println!("Imported host profile '{}' ({})", profile.name, profile.id);
                Ok(())
            }
            Self::Serve {
                workspace,
                app,
                instance,
                port,
                network,
                network_automation,
                permissions,
            } => {
                let port = port.unwrap_or_else(|| 5899 + instance.unwrap_or(1) as u16);
                let token = std::env::var("BEAMBENCH_API_TOKEN").ok();
                let token_required = token.as_deref().is_some_and(|token| !token.is_empty());
                let config = ApiConfig {
                    port,
                    localhost_only: !network,
                    bearer_token: token,
                };
                ApiServer::validate_listener(&config)?;
                let network_automation = network_automation
                    || std::env::var("BEAMBENCH_NETWORK_AUTOMATION").as_deref() == Ok("1");
                let policy = match &permissions {
                    Some(file) => beambench_api::permissions::Policy::parse(&std::fs::read(file)?)?,
                    None => beambench_api::permissions::Policy::load(),
                };
                println!(
                    "Agent permissions: {:?}. The operator is responsible for safe operation and must monitor the laser at all times.",
                    policy.level
                );
                if network {
                    println!(
                        "Extended automation access is {}",
                        if network_automation {
                            "enabled for authenticated network clients"
                        } else {
                            "local only"
                        }
                    );
                }
                println!(
                    "{}",
                    if token_required {
                        "Every request needs the token in BEAMBENCH_API_TOKEN."
                    } else {
                        "No token is set: any program on this computer can use this host. Set BEAMBENCH_API_TOKEN to require one."
                    }
                );
                if workspace {
                    let launch = beambench_api::host::WorkspaceLaunch {
                        port,
                        network,
                        network_automation,
                        permissions: permissions.map(std::path::absolute).transpose()?,
                    };
                    return launch_workspace(app, &launch);
                }
                // Read the owner policy before selecting a machine slot, just as a hidden desktop does.
                let _slot = instance.map(reserve).transpose()?;
                let ctx = Arc::new(ServiceContext::new());
                #[cfg(target_os = "linux")]
                let original_stderr = {
                    use std::os::fd::AsFd;
                    std::io::stderr().as_fd().try_clone_to_owned().ok()
                };
                #[cfg(windows)]
                update::cleanup();
                beambench_api::logging::start_host(&ctx);
                let sync_light = policy.allows("profiles");
                let autosave = policy.allows("export");
                let server = ApiServer::new(config, ctx.clone())
                    .with_network_automation(network_automation)
                    .with_permissions(beambench_api::permissions::Owner::new(policy));
                beambench_service::watch_for_system_sleep(&ctx);
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()?;
                let (restart, mut requested) = tokio::sync::mpsc::unbounded_channel();
                let exe = std::env::current_exe()?;
                let install_path = exe.clone();
                let prepare: beambench_api::commands::Prepare = Arc::new(move |version| {
                    update::prepare(&install_path, version, restart.clone())
                        .map_err(|e| e.to_string())
                });
                let relaunch = runtime.block_on(async move {
                    // Poll idle controller state even with no connected desktop.
                    let poll_ctx = ctx.clone();
                    let recovery = autosave.then(|| tokio::spawn(autosave_loop(ctx.clone())));
                    let poller = tokio::spawn(async move {
                        let mut previous = None;
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                            let ctx = poll_ctx.clone();
                            previous = tokio::task::spawn_blocking(move || {
                                if !ctx
                                    .job_tick_loop_running
                                    .load(std::sync::atomic::Ordering::Acquire)
                                {
                                    let _ = machine::machine_status(&ctx);
                                    if sync_light {
                                        return beambench_api::commands::agent::sync_light(
                                            &ctx, previous,
                                        );
                                    }
                                }
                                previous
                            })
                            .await
                            .unwrap_or(previous);
                        }
                    });
                    // Install stop handlers before the listener can accept requests.
                    let result = tokio::select! {
                        biased;
                        signal = shutdown_signal() => signal.map_err(Into::into),
                        result = server.run_managed(prepare) => result,
                        Some(next)=requested.recv()=>{
                            // Let the installing client receive the restart response.
                            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                            poller.abort();
                            if let Some(task)=recovery {task.abort();}
                            machine::prepare_shutdown(&ctx)?;
                            return Ok(Some(next))
                        },
                    };
                    poller.abort();
                    if let Some(task) = recovery {
                        task.abort();
                    }
                    // A host shutdown is distinct from a laptop disconnect.
                    let shutdown =
                        tokio::task::spawn_blocking(move || machine::prepare_shutdown(&ctx))
                            .await?;
                    shutdown?;
                    result.map(|_| None)
                })?;
                drop(runtime);
                drop(_slot);
                if let Some((port, local, _retired)) = relaunch {
                    let mut cmd = std::process::Command::new(exe);
                    #[cfg(target_os = "linux")]
                    if let Some(stderr) = original_stderr {
                        cmd.stderr(std::process::Stdio::from(stderr));
                    }
                    #[cfg(windows)]
                    if let Some(id) = _retired {
                        cmd.env("BEAMBENCH_RETIRED_CLI", id.to_string());
                    }
                    cmd.args(["host", "serve", "--port", &port.to_string()]);
                    if !local {
                        cmd.arg("--network");
                        if network_automation {
                            cmd.arg("--network-automation");
                        }
                    }
                    if let Some(number) = instance {
                        cmd.arg("--instance").arg(number.to_string());
                    }
                    if let Some(file) = permissions {
                        cmd.arg("--permissions").arg(file);
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::process::CommandExt;
                        return Err(cmd.exec().into());
                    }
                    #[cfg(not(unix))]
                    {
                        cmd.spawn()?;
                    }
                }
                Ok(())
            }
        }
    }
}

pub(crate) use beambench_api::host::shutdown_signal;

fn desktop_executable(app: Option<PathBuf>) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    if let Some(path) = app {
        #[cfg(target_os = "macos")]
        if path.is_dir() && path.extension().is_some_and(|e| e == "app") {
            return Ok(path.join("Contents/MacOS/beambench-tauri"));
        }
        return Ok(path);
    }
    let sibling = std::env::current_exe()?
        .with_file_name(format!("beambench-tauri{}", std::env::consts::EXE_SUFFIX));
    if sibling.is_file() {
        return Ok(sibling);
    }
    #[cfg(target_os = "macos")]
    {
        let installed =
            PathBuf::from("/Applications/Beam Bench.app/Contents/MacOS/beambench-tauri");
        if installed.is_file() {
            return Ok(installed);
        }
    }
    Err(Error::new(
        ErrorKind::NotFound,
        "Beam Bench desktop not found. Specify --app PATH to its executable or omit --workspace for the windowless host.",
    ))
}

fn launch_workspace(
    app: Option<PathBuf>,
    launch: &beambench_api::host::WorkspaceLaunch,
) -> Result<(), Box<dyn std::error::Error>> {
    let path = desktop_executable(app)?;
    let mut cmd = std::process::Command::new(&path);
    cmd.arg("--background-workspace")
        .arg(serde_json::to_string(launch)?);
    println!(
        "Starting background workspace on port {}. Keep this process running.",
        launch.port
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Keep the PID and let the host handle shutdown signals itself.
        Err(format!("Could not start {}: {}", path.display(), cmd.exec()).into())
    }
    #[cfg(not(unix))]
    {
        #[cfg(windows)]
        let _signals = {
            // Wait for the child to finish its controller shutdown even if the
            // parent receives the same console interrupt.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let (interrupt, terminate) = {
                let _guard = runtime.enter();
                (
                    tokio::signal::windows::ctrl_c()?,
                    tokio::signal::windows::ctrl_break()?,
                )
            };
            (runtime, interrupt, terminate)
        };
        let status = cmd.status()?;
        if !status.success() {
            return Err(format!("Background workspace exited with {status}").into());
        }
        Ok(())
    }
}

/// Honour the same recovery preferences as a desktop even with no client connected.
async fn autosave_loop(ctx: Arc<ServiceContext>) {
    use std::time::{Duration, Instant};
    let mut pending = None;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let settings = ctx
            .settings
            .lock()
            .ok()
            .and_then(|s| s.autosave_enabled.then_some(s.autosave_interval_secs));
        let dirty = ctx.project.lock().ok().and_then(|p| {
            p.as_ref()
                .filter(|p| p.dirty)
                .map(|p| p.metadata.project_id)
        });
        let (Some(seconds), Some(id)) = (settings, dirty) else {
            pending = None;
            continue;
        };
        let (previous, start) = pending.get_or_insert((id, Instant::now()));
        if *previous != id {
            pending = None;
            continue;
        }
        if start.elapsed() < Duration::from_secs(u64::from(seconds)) {
            continue;
        }
        let svc = ctx.clone();
        let saved = tokio::task::spawn_blocking(move || {
            let _guard = svc
                .design_transaction_lock
                .lock()
                .map_err(|e| e.to_string())?;
            if svc.project.lock().is_ok_and(|p| {
                p.as_ref()
                    .is_some_and(|p| p.metadata.project_id == id && p.dirty)
            }) {
                beambench_service::ops::persistence::autosave_project(&svc)
                    .map_err(String::from)?;
            }
            Ok::<_, String>(())
        })
        .await;
        if !matches!(saved, Ok(Ok(()))) {
            let message = format!("Could not save a recovery copy: {saved:?}");
            eprintln!("{message}");
            ctx.emit_event(
                "project.autosave.failed",
                serde_json::json!({"message":message}),
            );
            if let Ok(mut notices) = ctx.pending_notices.lock()
                && !notices.contains(&message)
            {
                notices.push(message);
            }
        }
        pending = None;
    }
}

fn reserve(number: u32) -> std::io::Result<(std::fs::File, std::fs::File)> {
    use beambench_service::persist;
    use std::{
        fs::{self, File},
        io::Error,
    };
    let root = persist::config_dir().ok_or_else(|| Error::other("Missing settings directory"))?;
    let locks = root.join("instances");
    fs::create_dir_all(&locks)?;
    let open = |name: &str| {
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(locks.join(name))
    };
    let gate = open("update.lock")?;
    gate.try_lock_shared()
        .map_err(|e| Error::other(format!("Waiting for an update: {e}")))?;
    let slot = open(&format!("{number}.lock"))?;
    slot.try_lock()
        .map_err(|e| Error::other(format!("Machine instance {number} is unavailable: {e}")))?;
    beambench_common::desktop_instance::initialize(number);
    if number > 1
        && !persist::settings_path()
            .ok_or_else(|| Error::other("Missing settings path"))?
            .try_exists()?
    {
        let mut settings: beambench_core::AppSettings = match fs::read(root.join("settings.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(Error::other)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => return Err(e),
        };
        settings.api_enabled = false;
        settings.api_localhost_only = true;
        settings.active_profile_id = None;
        settings.recent_files.clear();
        persist::save_settings(&settings).map_err(Error::other)?;
    }
    Ok((slot, gate))
}
