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
        /// Owner-exported permissions for initializing this host.
        #[arg(long)]
        permissions: Option<PathBuf>,
    },
    /// Serve the machine API until stopped. Laptop disconnects do not stop jobs.
    Serve {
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
        let ctx = Arc::new(ServiceContext::new());
        match self {
            Self::ImportProfile { path, .. } => {
                let profile = profiles::import_machine_profile_from_path(&ctx, &path)?;
                println!("Imported host profile '{}' ({})", profile.name, profile.id);
                Ok(())
            }
            Self::Serve {
                port,
                network,
                network_automation,
                permissions,
            } => {
                let token = std::env::var("BEAMBENCH_API_TOKEN").ok();
                let token_required = token.as_deref().is_some_and(|token| !token.is_empty());
                let server = ApiServer::new(
                    ApiConfig {
                        port,
                        localhost_only: !network,
                        bearer_token: token,
                    },
                    ctx.clone(),
                );
                let network_automation = network_automation
                    || std::env::var("BEAMBENCH_NETWORK_AUTOMATION").as_deref() == Ok("1");
                let policy = match permissions {
                    Some(file) => beambench_api::permissions::Policy::parse(&std::fs::read(file)?)?,
                    None => beambench_api::permissions::Policy::load(),
                };
                println!(
                    "Agent permissions: {:?}. The operator is responsible for safe operation and must monitor the laser at all times.",
                    policy.level
                );
                let server = server
                    .with_network_automation(network_automation)
                    .with_permissions(beambench_api::permissions::Owner::new(policy));
                server.validate_config()?;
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
                beambench_service::watch_for_system_sleep(&ctx);
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async move {
                    // Poll idle controller state even with no connected desktop.
                    let poll_ctx = ctx.clone();
                    let poller = tokio::spawn(async move {
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                            let ctx = poll_ctx.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                if !ctx.job_tick_loop_running.load(std::sync::atomic::Ordering::Acquire) { let _ = machine::machine_status(&ctx); }
                            }).await;
                        }
                    });
                    println!("Beam Bench host listening on {}. Keep this process running; no job resumes after a host restart.", server.listen_addr());
                    println!("{}", if token_required {
                        "Every request needs the token in BEAMBENCH_API_TOKEN."
                    } else {
                        "No token is set: any program on this computer can use this host. Set BEAMBENCH_API_TOKEN to require one."
                    });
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

/// Resolves on every signal that would otherwise end the process, so the
/// caller can stop the machine first.
pub(crate) async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        // A closed terminal or a dropped SSH session sends a hang-up. Its
        // default action kills the process with no stop sent to the laser.
        let mut hangup = signal(SignalKind::hangup())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
            _ = hangup.recv() => Ok(()),
        }
    }
    #[cfg(windows)]
    {
        // Launchers stop an isolated Windows process group with Ctrl+Break.
        // Handle it through the same controller shutdown path as Ctrl+C.
        let mut interrupt = tokio::signal::windows::ctrl_c()?;
        let mut terminate = tokio::signal::windows::ctrl_break()?;
        // Closing the console window, logging off and shutting down end the
        // process within seconds. Use that time to stop the laser.
        let mut close = tokio::signal::windows::ctrl_close()?;
        let mut logoff = tokio::signal::windows::ctrl_logoff()?;
        let mut shutdown = tokio::signal::windows::ctrl_shutdown()?;
        tokio::select! {
            _ = interrupt.recv() => Ok(()),
            _ = terminate.recv() => Ok(()),
            _ = close.recv() => Ok(()),
            _ = logoff.recv() => Ok(()),
            _ = shutdown.recv() => Ok(()),
        }
    }
    #[cfg(not(any(unix, windows)))]
    tokio::signal::ctrl_c().await
}
