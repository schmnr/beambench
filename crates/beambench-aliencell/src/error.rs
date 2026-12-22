//! Error types for the Aliencell Wi-Fi controller adapter.
//!
//! Provenance: Error boundaries and safety constraints adapted from MIT-licensed PiLight
//! (`src-tauri/src/aliencell.rs` and `src-tauri/src/session/aliencell.rs`, commit `1aed62f`).

use thiserror::Error;

/// Convenience result alias for Aliencell Wi-Fi operations.
pub type AliencellResult<T> = Result<T, AliencellError>;

/// Errors returned by Aliencell Wi-Fi transport, protocol, and session operations.
#[derive(Debug, Error)]
pub enum AliencellError {
    #[error("Aliencell host address cannot be empty")]
    EmptyHost,

    #[error("could not resolve Aliencell address '{host}:{port}': {source}")]
    Resolve {
        host: String,
        port: u16,
        #[source]
        source: std::io::Error,
    },

    #[error("no Aliencell response on {host}:{port}: {source}")]
    Connect {
        host: String,
        port: u16,
        #[source]
        source: std::io::Error,
    },

    #[error("Aliencell controller timed out waiting for a response")]
    Timeout,

    #[error("Aliencell controller closed the network connection")]
    ConnectionClosed,

    #[error("Aliencell network I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Aliencell ZMTP frame exceeded the 64 MiB safety limit ({size} bytes)")]
    FrameTooLarge { size: u64 },

    #[error("Aliencell protocol error: {0}")]
    Protocol(String),

    #[error("Aliencell refused {command} (code {code}{detail})")]
    DeviceRefused {
        command: String,
        code: i32,
        detail: String,
    },

    #[error("Aliencell HTTP error (status {status}): {message}")]
    Http { status: u16, message: String },

    #[error("Aliencell returned invalid JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Aliencell photo response is not a valid JPEG image")]
    InvalidPhoto,

    #[error("Aliencell is not ready: {0}")]
    NotReady(String),

    #[error(
        "Aliencell Wi-Fi does not support software Stop while a job is running. Stop the laser directly using its physical button or power switch."
    )]
    PhysicalStopRequired,

    #[error(
        "Aliencell Wi-Fi does not support software {0}. Use the physical button on the laser instead."
    )]
    UnsupportedOverWifi(&'static str),
}
