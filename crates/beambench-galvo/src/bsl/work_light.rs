//! The two camera-light transactions observed on a Gweike G3 Ultra running
//! factory software version 2.0.65. The two presets match factory levels 0 and 23 exactly.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum G3WorkLight {
    Off,
    On,
}

pub(super) mod protocol {
    use super::G3WorkLight;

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
    pub(in crate::bsl) fn steps(level: G3WorkLight) -> [(Frame, Frame); 2] {
        let command = match level {
            G3WorkLight::Off => OFF,
            G3WorkLight::On => ON,
        };
        [(SELECT, SELECT_ACK), (command, LEVEL_ACK)]
    }

    #[cfg(any(windows, test))]
    pub(super) fn set(
        level: G3WorkLight,
        mut exchange: impl FnMut(Frame) -> std::io::Result<Frame>,
    ) -> std::io::Result<()> {
        use std::io;
        for (request, ack) in steps(level) {
            if exchange(request)? != ack {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "G3 work-light acknowledgement did not match.",
                ));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn only_the_captured_pair_is_sent_and_each_step_requires_its_own_reply() {
            for (level, command) in [(G3WorkLight::Off, OFF), (G3WorkLight::On, ON)] {
                for failure in [None, Some(0), Some(1)] {
                    let mut sent = Vec::new();
                    let result = set(level, |request| {
                        let i = sent.len();
                        sent.push(request);
                        Ok(if failure == Some(i) {
                            [0; 20]
                        } else {
                            [SELECT_ACK, LEVEL_ACK][i]
                        })
                    });
                    assert_eq!(result.is_ok(), failure.is_none());
                    assert_eq!(
                        sent,
                        [SELECT, command][..if failure == Some(0) { 1 } else { 2 }]
                    );
                }
            }
        }
    }
}

/// True where this computer can switch the work light. On Windows the
/// G3-specific launcher names the device. Elsewhere the light is switched on
/// the desktop's own USB connection.
pub fn configured() -> bool {
    if cfg!(windows) {
        std::env::var_os("BEAMBENCH_G3_LIGHT_INSTANCE").is_some_and(|s| !s.is_empty())
    } else {
        super::native::supported()
    }
}

/// Switch the work light of the G3 the desktop is connected to on `port`.
/// This is the path of macOS and Linux, directly over USB.
pub fn set_g3_work_light_at(port: &str, level: G3WorkLight) -> Result<(), String> {
    super::native::set_work_light(Some(port), level)
}

/// On Windows the G3-specific launcher binds this accessory to the PnP
/// instance on which it was commissioned. A shared BSL VID/PID alone cannot
/// identify a G3 lamp. Elsewhere this is a one-off on the only connected G3.
pub fn set_g3_work_light(level: G3WorkLight) -> Result<(), String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use super::{cypress, sdk};
        use crate::usb_identity::{GalvoUsbBoardHint, native_identity};
        use nusb::MaybeFuture;
        let target = std::env::var_os("BEAMBENCH_G3_LIGHT_INSTANCE")
            .ok_or("This Windows installation has no configured G3 work-light device.")?;
        let devices = nusb::list_devices().wait().map_err(|e| e.to_string())?;
        let device = devices
            .into_iter()
            .find(|d| {
                d.instance_id().eq_ignore_ascii_case(&target)
                    && d.driver().is_some_and(|s| s.eq_ignore_ascii_case("CYUSB3"))
            })
            .ok_or("The configured G3 work-light device is unavailable.")?;
        let id = native_identity(&device, GalvoUsbBoardHint::Bsl);
        if !id.is_sea_laser() {
            return Err("The configured device is not a SEA-LASER G3 controller.".into());
        }
        sdk::with_idle_board_released_at(&id.port_path(), || {
            let file =
                cypress::open(&device).map_err(|e| format!("Opening the G3 work light: {e}"))?;
            protocol::set(level, |mut request| {
                cypress::send(&file, &mut request)?;
                let mut reply = [0; 64];
                let size = cypress::receive(&file, &mut reply)?;
                reply[..size].try_into().map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "Unexpected G3 work-light reply length.",
                    )
                })
            })
            .map_err(|e| format!("G3 work-light state is unconfirmed: {e}"))
        })
    }
    #[cfg(all(windows, not(target_arch = "x86_64")))]
    {
        let _ = level;
        Err("Direct G3 work-light control requires 64-bit x86 Windows.".into())
    }
    #[cfg(not(windows))]
    {
        super::native::set_work_light(None, level)
    }
}
