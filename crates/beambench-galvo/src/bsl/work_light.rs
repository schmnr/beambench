//! The two camera-light transactions observed on a Gweike G3 Ultra running
//! factory software version 2.0.65. The two presets match factory levels 0 and 23 exactly.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BslWorkLight {
    Off,
    On,
}

pub(super) mod protocol {
    use super::BslWorkLight;

    pub(in crate::bsl) type Frame = [u8; 20];
    const SELECT: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0x22, 0, 0, 8, 0, 0, 0, 8, 0, 0, 0, 0, 0xcc,
    ];
    const OFF: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0xc8, 0, 0, 0, 0, 0, 1, 0, 3, 0xa9, 0x80, 0, 0x9b,
    ];
    const ON: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 0, 0xaa, 0xc8, 0, 0, 0, 0, 0xec, 0x8b, 0, 3, 0xa9, 0x80, 0, 0x9b,
    ];
    const SELECT_ACK: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0x22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xcc,
    ];
    const LEVEL_ACK: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0xc8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x72,
    ];

    /// The two requests for `level`, in order, each with the one reply that
    /// acknowledges it.
    pub(in crate::bsl) fn steps(level: BslWorkLight) -> [(Frame, Frame); 2] {
        let command = match level {
            BslWorkLight::Off => OFF,
            BslWorkLight::On => ON,
        };
        [(SELECT, SELECT_ACK), (command, LEVEL_ACK)]
    }
}

/// True where this computer can switch the work light: on the desktop's own
/// USB connection, everywhere.
pub fn configured() -> bool {
    super::native::supported()
}

/// Switch the work light of the laser the desktop is connected to on `port`.
pub fn set_bsl_work_light_at(port: &str, level: BslWorkLight) -> Result<(), String> {
    super::native::set_work_light(Some(port), level)
}

/// Switch the work light of the only connected laser, as a one-off.
pub fn set_bsl_work_light(level: BslWorkLight) -> Result<(), String> {
    super::native::set_work_light(None, level)
}
