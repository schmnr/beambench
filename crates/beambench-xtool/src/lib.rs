//! xTool network-appliance protocols supported by Beam Bench.
//!
//! The original xTool M1 uses an HTTP service over Wi-Fi or its USB network
//! interface. It does not expose the serial GRBL stream used by most diode
//! controllers.

mod compiler;
mod d1_compiler;
mod d1_protocol;
mod d1_runtime;
mod d1_serial;
mod protocol;
mod runtime;
pub mod v2;
pub mod v2_bgcode;
pub mod v2_compiler;
#[cfg(any(test, feature = "test-center"))]
pub mod v2_focus;
pub mod v2_galvo_xf;
pub mod v2_pseries;
#[cfg(any(test, feature = "test-center"))]
pub mod v2_verify;
pub mod v2_x1_zip;

pub use compiler::{
    M1CompileConfig, M1CompileError, M1CompiledJob, compile_m1_job, package_m1_gcode,
};
#[cfg(any(test, feature = "test-center"))]
pub use d1_compiler::compile_d1_chuck_job;
pub use d1_compiler::{D1_MAX_JOB_BYTES, D1CompileConfig, D1CompiledJob, compile_d1_job};
pub use d1_protocol::{
    D1_FRAME_UPLOAD_PATH, D1_HTTP_PORT, D1_JOB_UPLOAD_PATH, D1_STATUS_PORT, D1Model, D1Progress,
    D1ProtocolError, D1StatusEvent, D1WorkingState, encode_d1_upload, parse_d1_model,
    parse_d1_progress, parse_d1_status_event, parse_d1_working_state, require_d1_ack,
};
pub use d1_runtime::{D1Identity, D1NetworkIo, D1Runtime, D1RuntimeError, D1RuntimePhase};
pub use d1_serial::{D1_SERIAL_BAUD, D1SerialIo, D1SerialRuntime, D1SerialSnapshot};
pub use protocol::{M1HttpIo as XToolHttpIo, M1HttpResponse as XToolHttpResponse};
pub use protocol::{
    M1HttpIo, M1HttpResponse, M1Identity, M1IdentityConfidence, M1ProtocolError, M1Status,
    parse_m1_status, probe_m1_identity,
};
pub use runtime::{M1Runtime, M1RuntimeError, M1RuntimePhase, M1RuntimeSnapshot};
pub use v2_bgcode::{decode_bgcode, encode_bgcode, format_gcode_num};
pub use v2_compiler::{
    XTOOL_V2_S_MAX, XToolV2CompileConfig, XToolV2CompileError, XToolV2CompiledJob,
    XToolV2JobFormat, XToolV2LaserSource, XToolV2LayerSettings, XToolV2Model, compile_v2_frame,
    compile_v2_job,
};
pub use v2_x1_zip::X1Focus;

pub const M1_DEFAULT_PORT: u16 = 8080;
pub const M1_WORKSPACE_WIDTH_MM: f64 = 385.0;
pub const M1_WORKSPACE_HEIGHT_MM: f64 = 300.0;
pub const M1_POWER_MAXIMUM: u32 = 1_000;
