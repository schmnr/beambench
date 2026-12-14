//! Serial port enumeration.

use crate::error::SerialError;
use beambench_common::machine::PortInfo;

/// List all available serial ports on the system.
pub fn list_available_ports() -> Result<Vec<PortInfo>, SerialError> {
    describe_ports(serialport::available_ports())
}

/// Metadata only. A passive before/after scan must never test-open a port.
pub fn port_metadata() -> Result<Vec<PortInfo>, SerialError> {
    describe_ports(serialport::port_metadata())
}

fn describe_ports(
    listing: serialport::Result<Vec<serialport::SerialPortInfo>>,
) -> Result<Vec<PortInfo>, SerialError> {
    let ports = listing.map_err(|e| SerialError::ConnectionFailed(e.to_string()))?;

    Ok(ports
        .into_iter()
        .map(|p| {
            let (description, manufacturer, vid, pid) = match p.port_type {
                serialport::SerialPortType::UsbPort(info) => (
                    info.product.unwrap_or_default(),
                    info.manufacturer.unwrap_or_default(),
                    Some(info.vid),
                    Some(info.pid),
                ),
                serialport::SerialPortType::PciPort => {
                    ("PCI Serial".to_string(), String::new(), None, None)
                }
                serialport::SerialPortType::BluetoothPort => {
                    ("Bluetooth Serial".to_string(), String::new(), None, None)
                }
                serialport::SerialPortType::Unknown => (String::new(), String::new(), None, None),
            };

            PortInfo {
                port_name: p.port_name,
                description,
                manufacturer,
                vid,
                pid,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_failure_is_distinct_from_no_ports() {
        let failure = serialport::Error::new(serialport::ErrorKind::Unknown, "listing failed");
        assert!(describe_ports(Err(failure)).is_err());
        assert!(describe_ports(Ok(vec![])).unwrap().is_empty());
    }

    // This contract must also run on non-Linux builders without opening host devices.
    #[test]
    fn linux_metadata_enumeration_does_not_test_open_legacy_uarts() {
        let source = include_str!("../../../vendor/serialport/src/posix/enumerate.rs");
        let metadata = source
            .split_once("pub fn port_metadata()")
            .unwrap()
            .1
            .split_once("} else if #[cfg")
            .unwrap()
            .0;
        assert!(metadata.contains("enumerate_tty(|_| false)"));
        assert!(metadata.contains("legacy_uart_available(devnode)"));
        assert!(!metadata.contains(".open()"));
    }
}
