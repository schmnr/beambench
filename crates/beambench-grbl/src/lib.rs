//! GRBL protocol adapter for Beam Bench.
//! Parses and generates GRBL commands, manages session state.

pub mod adapter;
pub mod commands;
pub mod custom_dialect;
pub mod error;
pub mod gcode;
pub mod identity;
mod identity_probe;
pub mod modal;
pub mod parser;
pub mod resume;
pub mod session;
pub mod settings;
pub mod state;

pub use adapter::{
    FluidNcNetworkAdapter, FluidNcSerialAdapter, GrblFamilyAdapter, GrblFamilyAdapterDescriptor,
    GrblFamilyAdapterError, GrblFamilySerialAdapter, GrblHalNetworkAdapter, GrblHalSerialAdapter,
};
pub use beambench_common::{
    GrblFamilyDialect, GrblFamilyIdentity, GrblFamilyIdentityEvidence, GrblFamilyIdentityStatus,
};
pub use commands::firmware_requires_g91_jog_fallback;
pub use custom_dialect::{
    CustomGcodePreview, TemplateValues, generate_custom_dialect_indexed_to,
    preview_custom_gcode_dialect, render_template_lines,
};
pub use error::GrblError;
pub use gcode::{
    GcodeConfig, GcodeIndex, RestartKind, RestartPoint, RotaryGcodeConfig, generate_gcode,
    generate_gcode_indexed_to, generate_gcode_to, interpolate_scanning_offset,
};
pub use identity::{GrblFamilyIdentityDetector, MAX_IDENTITY_LINE_BYTES};
pub use identity_probe::{
    DEFAULT_IDENTITY_PROBE_COMMAND_TIMEOUT, DEFAULT_IDENTITY_PROBE_POLL_INTERVAL,
    GrblFamilyIdentityProbeConfig, GrblFamilyIdentityProbeOutcome, GrblFamilyIdentityProbeResult,
};
pub use parser::{GrblResponse, parse_response};
pub use session::{GrblJogStrategy, GrblSession};
pub use settings::{GrblSettingId, GrblSettings, parse_setting_id, parse_setting_line};
pub use state::SessionStateMachine;

mod spool;
pub use spool::{GcodeSpool, RecoverableGcode};
