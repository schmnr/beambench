//! Clean-room Aliencell X1 / X1 Lite / E1 Wi-Fi controller protocol and session adapter.
//!
//! Provenance: Protocol framing, binary field codec, state-machine lifecycle, HTTP
//! multipart upload format, `.al` job packager, and dual-camera bed stitcher adapted from
//! MIT-licensed PiLight (`crates/core/src/aliencell.rs`, `src-tauri/src/aliencell.rs`, and
//! `src-tauri/src/session/aliencell.rs`, commit `1aed62f`).
//!
//! Safety note: Aliencell's Wi-Fi protocol (ZMTP 3.1 NULL on ports 6688/6699 + HTTP on
//! port 3661) does not provide software Stop, Pause, Resume, or Jog commands once a job
//! is running. This crate enforces fail-closed safety gating: `stop()` can only cancel an
//! armed job waiting for the physical start button (state 4) and MUST return
//! [`AliencellError::PhysicalStopRequired`] while a job is running or paused on the machine.

pub mod camera;
pub mod client;
pub mod error;
pub mod job_file;
pub mod mock;
pub mod protocol;
pub mod runtime;

use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use camera::{
    DEFAULT_BED_PHOTO_PPM, DUAL_CAMERA_MIN_BED_WIDTH_MM, PHOTO_JOIN_X, PHOTO_LEFT, PHOTO_RIGHT,
    bed_to_photo, photo_over_bed, photos_to_bed,
};
pub use client::{AliencellClient, AliencellFeed, AliencellFeedEvent};
pub use error::{AliencellError, AliencellResult};
pub use job_file::{
    AlBounds, AlInstruction, AlJobMeta, AlMove, FRAME_FEED_MM_PER_MIN, al_info, build_al,
    instructions_from_absolute_gcode, job_bounds, work_gcode,
};
pub use protocol::{EVENT_REFUSED, Fields, Val, ZmtpSocket, border_gcode, decode, encode, md5_hex};
pub use runtime::{
    AliencellBedPhoto, AliencellJobPhase, AliencellSession, AliencellSessionEvent,
    AliencellSessionSnapshot, AliencellStopOutcome, PHOTO_CAPTURE_TIMEOUT,
};

/// Default ZMTP 3.1 REQ/ROUTER command port on Aliencell Wi-Fi controllers.
pub const CMD_PORT: u16 = 6688;
/// Default ZMTP 3.1 PUB/SUB telemetry feed port on Aliencell Wi-Fi controllers.
pub const FEED_PORT: u16 = 6699;
/// Default HTTP file upload and bed photo port on Aliencell Wi-Fi controllers.
pub const HTTP_PORT: u16 = 3661;

/// Network ports and timeouts for connecting to an Aliencell Wi-Fi controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AliencellNetConfig {
    pub cmd_port: u16,
    pub feed_port: u16,
    pub http_port: u16,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub feed_poll_timeout: Duration,
    pub http_timeout: Duration,
    /// Delay after HTTP upload before issuing `WalkBorder` or `ExecFile` so the
    /// controller finishes moving the uploaded file into place.
    pub post_upload_delay: Duration,
}

impl Default for AliencellNetConfig {
    fn default() -> Self {
        Self {
            cmd_port: CMD_PORT,
            feed_port: FEED_PORT,
            http_port: HTTP_PORT,
            connect_timeout: Duration::from_secs(4),
            command_timeout: Duration::from_secs(5),
            feed_poll_timeout: Duration::from_millis(40),
            http_timeout: Duration::from_secs(60),
            post_upload_delay: Duration::from_millis(1200),
        }
    }
}

impl AliencellNetConfig {
    /// Creates a config with a custom command port (while keeping default feed/HTTP ports).
    pub fn with_cmd_port(cmd_port: u16) -> Self {
        Self {
            cmd_port,
            ..Self::default()
        }
    }
}

/// Device metadata reported by `GetAllInfo`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AliencellDeviceInfo {
    pub name: String,
    pub firmware_version: String,
    pub laser_model: String,
    /// Offset from beam center to the red cross indicator in mm.
    /// `RealtimeData` reports the red cross position, so beam position is `pos - cross_offset`.
    pub cross_offset: (f64, f64),
    /// Raw machine state reported at query time (`-1` if omitted).
    pub raw_state: i32,
}

impl AliencellDeviceInfo {
    /// Mapped machine state from `raw_state`.
    pub fn machine_state(&self) -> AliencellMachineState {
        AliencellMachineState::from_raw(self.raw_state)
    }
}

/// High-level machine state reported by Aliencell controllers over `GetAllInfo` and `Status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AliencellMachineState {
    /// Raw state `2`: controller is idle and ready for framing or job upload.
    Idle,
    /// Raw state `16`: controller is receiving an uploaded file.
    Uploading,
    /// Raw state `11`: controller is tracing a frame with the red cross.
    Framing,
    /// Raw state `10`: controller is capturing a bed camera photo.
    TakingPhoto,
    /// Raw state `4`: job is armed and waiting for the physical start button.
    ArmedForButton,
    /// Raw state `3` or `5`: physical button pressed; controller is preparing to fire.
    Preparing,
    /// Raw state `6`: laser job is actively running.
    Running,
    /// Raw state `7` or `9`: job paused via the physical button on the machine.
    PausedByButton,
    /// Raw state `8`: controller is finishing up near the end of a job.
    Finishing,
    /// Unrecognized or unreported state code (e.g. `-1`).
    Unknown(i32),
}

impl AliencellMachineState {
    /// Maps a raw Aliencell state code into a typed [`AliencellMachineState`].
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            2 => Self::Idle,
            16 => Self::Uploading,
            11 => Self::Framing,
            10 => Self::TakingPhoto,
            4 => Self::ArmedForButton,
            3 | 5 => Self::Preparing,
            6 => Self::Running,
            7 | 9 => Self::PausedByButton,
            8 => Self::Finishing,
            other => Self::Unknown(other),
        }
    }

    /// Returns whether this state represents an active or paused job that cannot be
    /// stopped over Wi-Fi and requires physical intervention at the laser.
    pub const fn requires_physical_stop(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Running | Self::PausedByButton | Self::Finishing
        )
    }

    /// Returns whether the machine is idle (or has not reported a busy state yet).
    pub const fn is_ready_for_task(self) -> bool {
        matches!(self, Self::Idle | Self::Unknown(-1))
    }
}
