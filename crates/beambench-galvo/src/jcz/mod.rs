//! Backend for JCZ LMC galvo boards (USB `9588:9899`).
//!
//! Written fresh in Rust from reading the MIT-licensed MeerK40t galvo module
//! at commit `76106c5bc54e4a33c9248e9916a0e3009b5bbf5d`. It has been run
//! against a virtual board only. No firmware, loader table, vendor driver or
//! lens correction file is part of it.

pub mod correction;
pub mod io;
pub mod list;
pub mod protocol;
pub mod rotary;
pub mod session;
pub mod usb;
pub mod virtual_board;

pub use correction::{JczCorrectionError, JczCorrectionTable};
pub use io::JczUsbIo;
pub use list::{
    JczJob, JczJobKind, JczListConfig, JczListError, JczSourceMode, MOPA_PULSE_WIDTHS_NS,
    build_jcz_job, build_jcz_job_with_marks,
};
pub use session::{
    JczError, JczIdentity, JczInitParams, JczPhase, JczProgress, JczRecoveryReason, JczSession,
    JczSessionConfig, JczStopOutcome,
};
pub use usb::{
    JczUsbDeviceInfo, JczUsbError, JczUsbSelector, NativeJczUsbIo, enumerate_jcz_usb_devices,
};
pub use virtual_board::{VirtualLmcBoard, VirtualLmcMark};
