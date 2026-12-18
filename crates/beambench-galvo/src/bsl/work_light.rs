//! Camera illumination presets observed on a G3 Ultra. Never extrapolate a PWM value.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BslWorkLight {
    Off,
    On,
    Level8,
    Level9,
    Level10,
    Level20,
    Level21,
    Level22,
    Level23,
    Level30,
    Level40,
    Level50,
    Level60,
    Level70,
    Level80,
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
    const SELECT_ACK: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0x22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xcc,
    ];
    const LEVEL_ACK: Frame = [
        0xfe, 0xff, 0, 20, 0x80, 1, 0xaa, 0xc8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x72,
    ];

    /// The two requests for `level`, in order, each with the one reply that
    /// acknowledges it.
    pub(in crate::bsl) fn steps(level: BslWorkLight) -> [(Frame, Frame); 2] {
        // All observed levels use the same period, trailer and acknowledgement.
        // The original On command is the factory setting 23.
        let count: u32 = match level {
            BslWorkLight::Off => 1,
            BslWorkLight::Level8 => 21063,
            BslWorkLight::Level9 => 23696,
            BslWorkLight::Level10 => 26329,
            BslWorkLight::Level20 => 52657,
            BslWorkLight::Level21 => 55290,
            BslWorkLight::Level22 => 57922,
            BslWorkLight::On | BslWorkLight::Level23 => 60555,
            BslWorkLight::Level30 => 78985,
            BslWorkLight::Level40 => 105313,
            BslWorkLight::Level50 => 131640,
            BslWorkLight::Level60 => 157968,
            BslWorkLight::Level70 => 184296,
            BslWorkLight::Level80 => 210624,
        };
        let mut command = OFF;
        command[10..14].copy_from_slice(&count.to_be_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_levels_keep_the_camera_period_and_output_mask() {
        let [(select, selected), (off, ack)] = protocol::steps(BslWorkLight::Off);
        let mut expected = off;
        for (label, count) in [
            (8, 21063_u32),
            (9, 23696),
            (10, 26329),
            (20, 52657),
            (21, 55290),
            (22, 57922),
            (23, 60555),
            (30, 78985),
            (40, 105313),
            (50, 131640),
            (60, 157968),
            (70, 184296),
            (80, 210624),
        ] {
            let level = serde_json::from_value(serde_json::json!(format!("level{label}"))).unwrap();
            expected[10..14].copy_from_slice(&count.to_be_bytes());
            assert_eq!(
                protocol::steps(level),
                [(select, selected), (expected, ack)]
            );
            assert_eq!(expected[19], super::super::native::check_byte(&expected));
        }
        assert_eq!(
            protocol::steps(BslWorkLight::On),
            protocol::steps(BslWorkLight::Level23)
        );
        for label in ["level0", "level11", "level81", "level-1"] {
            assert!(serde_json::from_value::<BslWorkLight>(serde_json::json!(label)).is_err());
        }
    }
}
