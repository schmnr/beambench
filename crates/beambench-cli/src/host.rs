//! A stationary host needs no webview or desktop login to own a USB job.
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
        #[arg(long, default_value_t = 5900)]
        port: u16,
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
                port,
                network,
                network_automation,
                permissions,
            } => {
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
                let ctx = Arc::new(ServiceContext::new());
                let sync_light = policy.allows("profiles");
                let server = ApiServer::new(config, ctx.clone())
                    .with_network_automation(network_automation)
                    .with_permissions(beambench_api::permissions::Owner::new(policy));
                beambench_service::watch_for_system_sleep(&ctx);
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async move {
                    // Poll idle controller state even with no connected desktop.
                    let poll_ctx = ctx.clone();
                    let poller = tokio::spawn(async move {
                        let mut previous=None;
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                            let ctx = poll_ctx.clone();
                            previous = tokio::task::spawn_blocking(move || {
                                if !ctx.job_tick_loop_running.load(std::sync::atomic::Ordering::Acquire) {
                                    let _ = machine::machine_status(&ctx);
                                    if sync_light {return beambench_api::commands::agent::sync_light(&ctx,previous)}
                                }
                                previous
                            }).await.unwrap_or(previous);
                        }
                    });
                    println!("Beam Bench host listening on {}. Keep this process running; no job resumes after a host restart.", server.listen_addr());
                    // Install stop handlers before the listener can accept requests.
                    let result = tokio::select! {
                        biased;
                        signal = shutdown_signal() => signal.map_err(Into::into),
                        result = server.run() => result,
                    };
                    poller.abort();
                    // A host shutdown is distinct from a laptop disconnect.
                    let shutdown = tokio::task::spawn_blocking(move || machine::prepare_shutdown(&ctx)).await?;
                    shutdown?;
                    result
                })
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
