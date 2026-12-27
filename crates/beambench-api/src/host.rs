//! Invocation-only settings shared by the CLI and the optional background workspace.
//! The bearer token is inherited through the environment, never an argument.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceLaunch {
    pub port: u16,
    pub network: bool,
    pub network_automation: bool,
    pub permissions: Option<std::path::PathBuf>,
}

/// Resolves on every signal that would otherwise end the process, so the
/// caller can stop the machine first.
pub async fn shutdown_signal() -> std::io::Result<()> {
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
