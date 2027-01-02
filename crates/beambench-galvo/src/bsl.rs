//! Read the USB descriptors of BSL-family candidates before implementing a
//! device session. Endpoint addresses and alternate settings vary by board.

use crate::usb_identity::{GalvoUsbBoardHint, GalvoUsbIdentity, classify_usb_id, native_identity};
use nusb::MaybeFuture;
use nusb::descriptors::{ConfigurationDescriptor, TransferType};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt;

pub mod board_files;
pub mod calibration;
pub mod classic;
pub mod cover;
#[cfg(windows)]
mod cypress;
pub mod lens_map;
pub mod lens_model;
pub mod mark_list;
pub mod mirror;
pub mod native;
pub mod pulses;
pub mod rotary;
pub mod sdk;
pub mod settings_file;
pub mod source;
pub mod staging;
pub mod standard_lens;
pub mod work_light;
pub mod z_axis;

#[derive(Debug, Serialize)]
pub struct BslUsbInspection {
    pub identity: GalvoUsbIdentity,
    #[serde(flatten)]
    pub descriptors: DescriptorRead,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DescriptorRead {
    Read {
        configuration: u8,
        interfaces: Vec<InterfaceLayout>,
    },
    Unavailable {
        reason: String,
    },
}

#[derive(Debug, Serialize)]
pub struct InterfaceLayout {
    pub number: u8,
    pub alternate_setting: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoints: Vec<EndpointLayout>,
}

#[derive(Debug, Serialize)]
pub struct EndpointLayout {
    pub address: u8,
    pub direction: &'static str,
    pub transfer_type: &'static str,
    pub max_packet_size: usize,
}

impl fmt::Display for BslUsbInspection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.identity.summary_line())?;
        match &self.descriptors {
            DescriptorRead::Unavailable { reason } => {
                write!(f, "\n  USB descriptors unavailable: {reason}")
            }
            DescriptorRead::Read {
                configuration,
                interfaces,
            } => {
                write!(f, "\n  Active USB configuration {configuration}")?;
                for interface in interfaces {
                    write!(
                        f,
                        "\n  Interface {} alternate {}",
                        interface.number, interface.alternate_setting
                    )?;
                    for ep in &interface.endpoints {
                        write!(
                            f,
                            "\n    0x{:02x} {} {} ({} bytes)",
                            ep.address, ep.direction, ep.transfer_type, ep.max_packet_size
                        )?;
                    }
                }
                Ok(())
            }
        }
    }
}

fn read_layout(config: ConfigurationDescriptor<'_>) -> Result<DescriptorRead, String> {
    let mut numbers = BTreeSet::new();
    let mut interfaces = Vec::new();
    for interface in config.interface_alt_settings() {
        let endpoints: Vec<_> = interface
            .endpoints()
            .map(|ep| EndpointLayout {
                address: ep.address(),
                direction: if ep.address() & 0x80 == 0 {
                    "out"
                } else {
                    "in"
                },
                transfer_type: match ep.transfer_type() {
                    TransferType::Control => "control",
                    TransferType::Isochronous => "isochronous",
                    TransferType::Bulk => "bulk",
                    TransferType::Interrupt => "interrupt",
                },
                max_packet_size: ep.max_packet_size(),
            })
            .collect();
        if endpoints.len() != usize::from(interface.num_endpoints()) {
            return Err(format!(
                "Incomplete endpoint descriptors for interface {} alternate {}",
                interface.interface_number(),
                interface.alternate_setting()
            ));
        }
        numbers.insert(interface.interface_number());
        interfaces.push(InterfaceLayout {
            number: interface.interface_number(),
            alternate_setting: interface.alternate_setting(),
            class: interface.class(),
            subclass: interface.subclass(),
            protocol: interface.protocol(),
            endpoints,
        });
    }
    if numbers.len() != usize::from(config.num_interfaces()) {
        return Err("Incomplete interface descriptors".into());
    }
    Ok(DescriptorRead::Read {
        configuration: config.configuration_value(),
        interfaces,
    })
}

/// Explicit, local inspection. Reads standard descriptors, without claiming
/// an interface, changing alternate settings, or exchanging vendor commands.
/// Keep a candidate visible even when its driver, permissions or a disconnect
/// prevent reading the active configuration.
pub fn inspect_usb() -> Result<Vec<BslUsbInspection>, String> {
    let devices = nusb::list_devices()
        .wait()
        .map_err(|e| format!("USB enumeration failed: {e}"))?;
    let mut reports = Vec::new();
    for info in devices {
        if classify_usb_id(info.vendor_id(), info.product_id()) != Some(GalvoUsbBoardHint::Bsl) {
            continue;
        }
        let identity = native_identity(&info, GalvoUsbBoardHint::Bsl);
        let descriptors = (|| {
            let device = info
                .open()
                .wait()
                .map_err(|e| format!("Opening for descriptor read: {e}"))?;
            let desc = device.device_descriptor();
            if (desc.vendor_id(), desc.product_id(), desc.device_version())
                != (info.vendor_id(), info.product_id(), info.device_version())
            {
                return Err("Device identity changed during inspection".into());
            }
            read_layout(device.active_configuration().map_err(|e| e.to_string())?)
        })()
        .unwrap_or_else(|reason| DescriptorRead::Unavailable { reason });
        reports.push(BslUsbInspection {
            identity,
            descriptors,
        });
    }
    reports.sort_by(|a, b| {
        (&a.identity.bus_id, &a.identity.port_numbers)
            .cmp(&(&b.identity.bus_id, &b.identity.port_numbers))
    });
    Ok(reports)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic USB descriptors. Both alternates belong to interface 2.
    const CONFIG: [u8; 48] = [
        9, 2, 48, 0, 1, 3, 0, 0x80, 50, 9, 4, 2, 0, 2, 0xff, 0, 0, 0, 7, 5, 0x03, 2, 0, 2, 0, 7, 5,
        0x87, 2, 64, 0, 0, 9, 4, 2, 1, 1, 0xff, 0, 0, 0, 7, 5, 0x85, 3, 16, 0, 4,
    ];

    #[test]
    fn reports_advertised_endpoints_in_each_alternate() {
        let config = ConfigurationDescriptor::new(&CONFIG).unwrap();
        let DescriptorRead::Read {
            configuration,
            interfaces,
        } = read_layout(config).unwrap()
        else {
            panic!()
        };
        assert_eq!(configuration, 3);
        assert_eq!(interfaces.len(), 2);
        assert_eq!(
            (interfaces[0].number, interfaces[0].alternate_setting),
            (2, 0)
        );
        let out = &interfaces[0].endpoints[0];
        assert_eq!(
            (
                out.address,
                out.direction,
                out.transfer_type,
                out.max_packet_size
            ),
            (3, "out", "bulk", 512)
        );
        assert_eq!(interfaces[0].endpoints[1].address, 0x87);
        assert_eq!(interfaces[1].alternate_setting, 1);
        let input = &interfaces[1].endpoints[0];
        assert_eq!(
            (input.address, input.direction, input.transfer_type),
            (0x85, "in", "interrupt")
        );
    }

    #[test]
    fn incomplete_descriptor_counts_are_reported_as_errors() {
        for index in [4, 13] {
            let mut data = CONFIG;
            data[index] += 1;
            assert!(read_layout(ConfigurationDescriptor::new(&data).unwrap()).is_err());
        }
    }
}
