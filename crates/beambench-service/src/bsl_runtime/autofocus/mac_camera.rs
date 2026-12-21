//! WebKit owns the stream. Use only UVC controls on the selected camera's
//! default pipe, without claiming or detaching the streaming interface.
use super::PilotFrame;
use nusb::{
    Device, MaybeFuture,
    transfer::{ControlIn, ControlOut, ControlType, Recipient},
};
use std::{cell::Cell, time::Duration};

const TIMEOUT: Duration = Duration::from_millis(300);
const GET_CUR: u8 = 0x81;
const GET_MIN: u8 = 0x82;
const GET_MAX: u8 = 0x83;
const MANUAL: u8 = 1;

#[derive(Clone, Copy)]
struct Control<const N: usize> {
    index: u16,
    selector: u16,
}

impl<const N: usize> Control<N> {
    fn read(self, device: &Device, request: u8) -> Result<[u8; N], String> {
        device
            .control_in(
                ControlIn {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request,
                    value: self.selector << 8,
                    index: self.index,
                    length: N as u16,
                },
                TIMEOUT,
            )
            .wait()
            .map_err(|e| format!("Reading G3 camera control: {e}"))?
            .try_into()
            .map_err(|_| "Incomplete G3 camera control response.".into())
    }

    fn verify(self, device: &Device, value: [u8; N]) -> Result<(), String> {
        if self.read(device, GET_CUR)? != value {
            return Err("The G3 camera did not hold its focus settings.".into());
        }
        Ok(())
    }

    fn set(self, device: &Device, data: [u8; N]) -> Result<(), String> {
        device
            .control_out(
                ControlOut {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: 1,
                    value: self.selector << 8,
                    index: self.index,
                    data: &data,
                },
                TIMEOUT,
            )
            .wait()
            .map_err(|e| format!("Setting G3 camera control: {e}"))?;
        self.verify(device, data)
    }
}

#[derive(Clone, Copy)]
struct Controls {
    mode: Control<1>,
    time: Control<4>,
    brightness: Control<2>,
}

// UVC camera input terminal (0x0201) and its processing unit. Reject
// ambiguous topologies instead of guessing entity or interface numbers.
fn controls(interface: u8, descriptors: &[&[u8]]) -> Option<Controls> {
    let mut cameras = descriptors.iter().filter_map(|d| match **d {
        [_, 0x24, 2, id, 1, 2, ..]
            if id != 0
                && d.len() >= 16
                && d[14] >= 1
                && usize::from(d[14]) <= d.len() - 15
                && d[15] & 0x0a == 0x0a =>
        {
            Some(id)
        }
        _ => None,
    });
    let camera = cameras.next()?;
    let mut units = descriptors.iter().filter_map(|d| match **d {
        [_, 0x24, 5, id, source, _, _, size, mask, ..]
            if source == camera
                && size > 0
                && usize::from(size) <= d.len() - 8
                && mask & 1 != 0
                && id != 0
                && id != camera =>
        {
            Some(id)
        }
        _ => None,
    });
    let unit = units.next()?;
    if cameras.next().is_some() || units.next().is_some() {
        return None;
    }
    let index = |entity| u16::from_le_bytes([interface, entity]);
    Some(Controls {
        mode: Control {
            index: index(camera),
            selector: 2,
        },
        time: Control {
            index: index(camera),
            selector: 4,
        },
        brightness: Control {
            index: index(unit),
            selector: 2,
        },
    })
}

pub(super) struct MacCamera {
    device: Device,
    controls: Controls,
    mode: [u8; 1],
    time: [u8; 4],
    brightness: [u8; 2],
    midpoint: [u8; 2],
    red_only: Cell<bool>,
}

impl MacCamera {
    pub(super) fn open(id: &str) -> Result<Self, String> {
        let identity = beambench_camera::extract_canonical_uvc_vid_pid(id)
            .ok_or("Select the G3 USB camera again.")?;
        let mut devices = nusb::list_devices()
            .wait()
            .map_err(|e| e.to_string())?
            .filter(|d| (d.vendor_id(), d.product_id()) == identity);
        let info = devices.next().ok_or("G3 camera disconnected.")?;
        if devices.next().is_some() {
            return Err("Connect only one matching G3 camera.".into());
        }
        let device = info
            .open()
            .wait()
            .map_err(|e| format!("Opening G3 camera controls: {e}"))?;
        let controls = {
            let config = device.active_configuration().map_err(|e| e.to_string())?;
            let mut interfaces = config
                .interface_alt_settings()
                .filter(|i| i.class() == 14 && i.subclass() == 1);
            let vc = interfaces
                .next()
                .ok_or("Missing G3 video control interface.")?;
            if interfaces.next().is_some() {
                return Err("Ambiguous G3 camera controls.".into());
            }
            let descriptors = vc.descriptors().collect::<Vec<_>>();
            let bytes = descriptors.iter().map(|d| &d[..]).collect::<Vec<_>>();
            controls(vc.interface_number(), &bytes).ok_or("Unsupported G3 camera controls.")?
        };
        let mode = controls.mode.read(&device, GET_CUR)?;
        let time = controls.time.read(&device, GET_CUR)?;
        let brightness = controls.brightness.read(&device, GET_CUR)?;
        let lo = i16::from_le_bytes(controls.brightness.read(&device, GET_MIN)?);
        let hi = i16::from_le_bytes(controls.brightness.read(&device, GET_MAX)?);
        if !matches!(mode[0], 1 | 2 | 4 | 8)
            || lo >= hi
            || !(lo..=hi).contains(&i16::from_le_bytes(brightness))
        {
            return Err("Invalid G3 camera control range.".into());
        }
        // This camera can retain high brightness even at short exposures.
        // Normalize to the midpoint of its own reported range for blue.
        let midpoint = lo.midpoint(hi).to_le_bytes();
        let camera = Self {
            device,
            controls,
            mode,
            time,
            brightness,
            midpoint,
            red_only: Cell::new(false),
        };
        if mode != [MANUAL] {
            controls.mode.set(&camera.device, [MANUAL])?;
        }
        Ok(camera)
    }

    pub(super) fn capture(
        &self,
        frame: PilotFrame,
        read: impl FnMut() -> Result<image::RgbImage, String>,
    ) -> Result<image::RgbImage, String> {
        let c = self.controls;
        let (time, brightness) = settings(frame, self.brightness, self.midpoint)?;
        c.mode.verify(&self.device, [MANUAL])?;
        c.time.set(&self.device, time)?;
        c.brightness.set(&self.device, brightness)?;
        let image = settled_frame(&self.red_only, frame, read)?;
        c.mode.verify(&self.device, [MANUAL])?;
        c.time.verify(&self.device, time)?;
        c.brightness.verify(&self.device, brightness)?;
        Ok(image)
    }
}

// WebKit already waits six frames per read. After the long red-only exposure,
// the blue spot on coated aluminum was still growing at that point. Discard
// one read on that transition only, keeping the same settings for both reads.
fn settled_frame<T>(
    red_only: &Cell<bool>,
    frame: PilotFrame,
    mut read: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    if red_only.get() && matches!(frame, PilotFrame::Both) {
        drop(read()?);
    }
    let image = read()?;
    red_only.set(matches!(frame, PilotFrame::RedOnly));
    Ok(image)
}

// Match the Windows -4 and -7 log2-second exposures in UVC's 100 µs units.
// A retained minimum brightness can erase the red pilot even at 625.
// Preserve brighter settings for red, but never go below the blue midpoint.
fn settings(
    frame: PilotFrame,
    original: [u8; 2],
    midpoint: [u8; 2],
) -> Result<([u8; 4], [u8; 2]), String> {
    match frame {
        PilotFrame::RedOnly => {
            let brightness = i16::from_le_bytes(original).max(i16::from_le_bytes(midpoint));
            Ok((625_u32.to_le_bytes(), brightness.to_le_bytes()))
        }
        PilotFrame::Both => Ok((78_u32.to_le_bytes(), midpoint)),
        PilotFrame::Normal => Err("Unexpected G3 camera mode.".into()),
    }
}

impl Drop for MacCamera {
    fn drop(&mut self) {
        // Try every restore even after an error, including cancellation.
        let c = self.controls;
        for result in [
            c.brightness.set(&self.device, self.brightness),
            c.time.set(&self.device, self.time),
            c.mode.set(&self.device, self.mode),
        ] {
            if let Err(e) = result {
                tracing::warn!("Restoring G3 camera: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn red_brightness_has_a_signed_midpoint_floor() {
        for (original, midpoint) in [(0_i16, 15_i16), (-32, 0), (-20, -10)] {
            for frame in [PilotFrame::RedOnly, PilotFrame::Both] {
                let (_, brightness) =
                    settings(frame, original.to_le_bytes(), midpoint.to_le_bytes()).unwrap();
                assert_eq!(i16::from_le_bytes(brightness), midpoint);
            }
        }
    }

    #[test]
    fn discard_only_the_first_read_after_restoring_blue() {
        let red = Cell::new(false);
        let mut reads = 0;
        let mut capture = |frame| {
            settled_frame(&red, frame, || {
                reads += 1;
                Ok(reads)
            })
        };
        assert_eq!(capture(PilotFrame::Both).unwrap(), 1);
        assert_eq!(capture(PilotFrame::RedOnly).unwrap(), 2);
        assert_eq!(capture(PilotFrame::Both).unwrap(), 4);
        assert_eq!(capture(PilotFrame::Both).unwrap(), 5);
        assert_eq!(capture(PilotFrame::RedOnly).unwrap(), 6);
        assert_eq!(capture(PilotFrame::Both).unwrap(), 8);
    }

    #[test]
    fn failed_settling_read_aborts_capture() {
        let mut reads = 0;
        let result = settled_frame(&Cell::new(true), PilotFrame::Both, || {
            reads += 1;
            Err::<(), _>("stopped".to_owned())
        });
        assert_eq!(result.unwrap_err(), "stopped");
        assert_eq!(reads, 1);
    }

    #[test]
    fn pilot_controls_only_apply_to_paired_focus() {
        let settings_for = |frame| settings(frame, [27, 0], [14, 0]);
        assert_eq!(
            settings_for(PilotFrame::RedOnly).unwrap(),
            ([113, 2, 0, 0], [27, 0])
        );
        assert_eq!(
            settings_for(PilotFrame::Both).unwrap(),
            ([78, 0, 0, 0], [14, 0])
        );
        assert!(settings_for(PilotFrame::Normal).is_err());
    }

    #[test]
    fn resolves_only_a_unique_camera_and_its_brightness_control() {
        let camera: &[u8] = &[16, 36, 2, 7, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 1, 10];
        let unit: &[u8] = &[9, 36, 5, 9, 7, 0, 0, 1, 1];
        let c = controls(3, &[camera, unit]).unwrap();
        assert_eq!(c.mode.index, 0x0703);
        assert_eq!(c.time.index, 0x0703);
        assert_eq!(c.brightness.index, 0x0903);
        for bad in [
            vec![camera, unit, unit],
            vec![camera, camera, unit],
            vec![camera, &unit[..8]],
            vec![&camera[..15], unit],
            vec![camera, &[9, 36, 5, 9, 1, 0, 0, 1, 1]],
        ] {
            assert!(controls(3, &bad).is_none());
        }
    }
}
