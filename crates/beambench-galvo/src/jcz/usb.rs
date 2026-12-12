//! Direct USB access to a JCZ LMC board.
//!
//! The board is a vendor-specific USB device with one bulk OUT endpoint for
//! commands and list packets and one bulk IN endpoint for replies. This is
//! not a serial port: there is no baud rate and no reset line.
//!
//! LMC compatible boards that show up as `9588:9980` wait for the host to
//! load firmware into them. Beam Bench does not load firmware and refuses
//! them here, before anything is opened.
//!
//! This path has not been run against a physical board.

use std::{fmt, io, time::Duration};

#[cfg(target_os = "windows")]
use nusb::ErrorKind;
use nusb::{
    Device, DeviceInfo, Endpoint, Interface, MaybeFuture,
    descriptors::TransferType,
    transfer::{Buffer, Bulk, In, Out, TransferError},
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::io::JczUsbIo;
use super::protocol::{
    BULK_READ_ENDPOINT, BULK_WRITE_ENDPOINT, REPLY_SIZE, USB_PRODUCT_ID,
    USB_PRODUCT_ID_NEEDS_FIRMWARE, USB_VENDOR_ID,
};

/// What a USB vendor and product ID means for this backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JczUsbIdClass {
    /// A board this backend can talk to.
    Board,
    /// A compatible board that needs firmware loaded by the host. Refused.
    NeedsFirmware,
    /// Not a JCZ board.
    Other,
}

pub fn classify_usb_id(vendor_id: u16, product_id: u16) -> JczUsbIdClass {
    match (vendor_id, product_id) {
        (USB_VENDOR_ID, USB_PRODUCT_ID) => JczUsbIdClass::Board,
        (USB_VENDOR_ID, USB_PRODUCT_ID_NEEDS_FIRMWARE) => JczUsbIdClass::NeedsFirmware,
        _ => JczUsbIdClass::Other,
    }
}

/// Read-only information about an attached board. The USB descriptor is a
/// hint: the board must still answer the identity questions after opening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JczUsbDeviceInfo {
    pub bus_id: String,
    pub device_address: u8,
    pub port_numbers: Vec<u8>,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// The board is waiting for firmware and cannot be used.
    pub needs_firmware: bool,
    /// Populated on Windows when the operating system reports the bound USB
    /// driver. Other platforms leave it unset.
    pub driver: Option<String>,
    /// `Some(false)` means Windows has bound a driver this backend cannot
    /// claim the device through. Other platforms leave it unset.
    pub windows_driver_compatible: Option<bool>,
}

impl JczUsbDeviceInfo {
    pub fn selector(&self) -> JczUsbSelector {
        JczUsbSelector {
            bus_id: self.bus_id.clone(),
            device_address: self.device_address,
            port_numbers: self.port_numbers.clone(),
        }
    }

    pub fn stable_id(&self) -> String {
        self.selector().to_string()
    }
}

/// Selects one physical USB path. The bus and port chain are preferred
/// because a USB address can change after a reconnect.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JczUsbSelector {
    pub bus_id: String,
    pub device_address: u8,
    #[serde(default)]
    pub port_numbers: Vec<u8>,
}

impl JczUsbSelector {
    pub fn matches(&self, info: &JczUsbDeviceInfo) -> bool {
        self.matches_parts(&info.bus_id, info.device_address, &info.port_numbers)
    }

    fn matches_parts(&self, bus_id: &str, device_address: u8, port_numbers: &[u8]) -> bool {
        if self.bus_id != bus_id {
            return false;
        }
        if self.port_numbers.is_empty() {
            self.device_address == device_address
        } else {
            self.port_numbers == port_numbers
        }
    }
}

impl fmt::Display for JczUsbSelector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.port_numbers.is_empty() {
            write!(
                formatter,
                "usb-bus-{}-address-{}",
                self.bus_id, self.device_address
            )
        } else {
            let ports = self
                .port_numbers
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(".");
            write!(formatter, "usb-bus-{}-ports-{ports}", self.bus_id)
        }
    }
}

#[derive(Debug, Error)]
pub enum JczUsbError {
    #[error("USB device enumeration failed: {0}")]
    Enumeration(#[source] nusb::Error),
    #[error("no JCZ board matched {0}")]
    DeviceNotFound(JczUsbSelector),
    #[error("{count} JCZ boards matched {selector}; choose one physical USB path")]
    AmbiguousDevice {
        selector: JczUsbSelector,
        count: usize,
    },
    #[error(
        "the board at {0} is waiting for firmware to be loaded into it. Beam Bench does not load firmware onto controller boards, so it cannot use this board"
    )]
    NeedsFirmware(JczUsbSelector),
    #[error("opening the JCZ board at {selector} failed: {source}")]
    Open {
        selector: JczUsbSelector,
        #[source]
        source: nusb::Error,
    },
    #[error("the JCZ board at {0} does not expose bulk endpoints 0x02 and 0x88 together")]
    RequiredBulkInterfaceMissing(JczUsbSelector),
    #[error("the JCZ board at {selector} exposes {count} possible command interfaces")]
    AmbiguousBulkInterface {
        selector: JczUsbSelector,
        count: usize,
    },
    #[error("configuring the JCZ board at {selector} failed: {source}")]
    Configure {
        selector: JczUsbSelector,
        #[source]
        source: nusb::Error,
    },
    #[error(
        "claiming interface {interface_number} of the JCZ board at {selector} failed: {source}"
    )]
    ClaimInterface {
        selector: JczUsbSelector,
        interface_number: u8,
        #[source]
        source: nusb::Error,
    },
    #[error(
        "the JCZ board at {selector} uses Windows driver {driver}, which Beam Bench cannot claim it through; Beam Bench requires WinUSB for USB device 9588:9899"
    )]
    IncompatibleWindowsDriver {
        selector: JczUsbSelector,
        driver: String,
    },
    #[error(
        "selecting interface {interface_number} alternate setting {alternate_setting} of the JCZ board at {selector} failed: {source}"
    )]
    AlternateSetting {
        selector: JczUsbSelector,
        interface_number: u8,
        alternate_setting: u8,
        #[source]
        source: nusb::Error,
    },
    #[error(
        "opening bulk endpoint {endpoint:#04x} of the JCZ board at {selector} failed: {source}"
    )]
    Endpoint {
        selector: JczUsbSelector,
        endpoint: u8,
        #[source]
        source: nusb::Error,
    },
    #[error("read endpoint {endpoint:#04x} of the JCZ board at {selector} has a zero packet size")]
    InvalidReadPacketSize {
        selector: JczUsbSelector,
        endpoint: u8,
    },
}

/// List attached JCZ boards, including ones that need firmware so the
/// caller can explain why they cannot be used. Enumeration only: no device
/// is opened.
pub fn enumerate_jcz_usb_devices() -> Result<Vec<JczUsbDeviceInfo>, JczUsbError> {
    let listed = nusb::list_devices()
        .wait()
        .map_err(JczUsbError::Enumeration)?;
    let mut found = listed
        .filter(|info| classify_usb_id(info.vendor_id(), info.product_id()) != JczUsbIdClass::Other)
        .map(|info| native_device_info(&info))
        .collect::<Vec<_>>();
    found.sort_by(|left, right| {
        left.bus_id
            .cmp(&right.bus_id)
            .then_with(|| left.port_numbers.cmp(&right.port_numbers))
            .then_with(|| left.device_address.cmp(&right.device_address))
    });
    Ok(found)
}

/// The real USB channel. Opening claims the command interface and sends
/// nothing; [`super::session::JczSession::connect`] asks the identity
/// questions.
#[derive(Debug)]
pub struct NativeJczUsbIo {
    _interface: Interface,
    write_endpoint: Endpoint<Bulk, Out>,
    read_endpoint: Endpoint<Bulk, In>,
    device_info: JczUsbDeviceInfo,
}

impl NativeJczUsbIo {
    pub fn open(selector: &JczUsbSelector) -> Result<Self, JczUsbError> {
        let listed = nusb::list_devices()
            .wait()
            .map_err(JczUsbError::Enumeration)?;
        let mut matches = listed
            .filter(|info| {
                classify_usb_id(info.vendor_id(), info.product_id()) != JczUsbIdClass::Other
                    && selector.matches_parts(
                        &native_bus_id(info),
                        native_device_address(info),
                        &native_port_numbers(info),
                    )
            })
            .collect::<Vec<_>>();
        if matches.is_empty() {
            return Err(JczUsbError::DeviceNotFound(selector.clone()));
        }
        if matches.len() != 1 {
            return Err(JczUsbError::AmbiguousDevice {
                selector: selector.clone(),
                count: matches.len(),
            });
        }
        let listed_info = matches.pop().expect("one matched device remains");
        // Refuse a board that needs firmware before opening it.
        if classify_usb_id(listed_info.vendor_id(), listed_info.product_id())
            == JczUsbIdClass::NeedsFirmware
        {
            return Err(JczUsbError::NeedsFirmware(selector.clone()));
        }
        if native_windows_driver_compatible(&listed_info) == Some(false) {
            return Err(JczUsbError::IncompatibleWindowsDriver {
                selector: selector.clone(),
                driver: native_driver(&listed_info).unwrap_or_else(|| "(not reported)".to_owned()),
            });
        }
        let device = listed_info
            .open()
            .wait()
            .map_err(|source| JczUsbError::Open {
                selector: selector.clone(),
                source,
            })?;
        let bulk_interface = select_bulk_interface(&device, selector)?;

        let active_configuration = device
            .active_configuration()
            .map(|configuration| configuration.configuration_value())
            .ok();
        if active_configuration != Some(bulk_interface.configuration_number) {
            device
                .set_configuration(bulk_interface.configuration_number)
                .wait()
                .map_err(|source| JczUsbError::Configure {
                    selector: selector.clone(),
                    source,
                })?;
        }

        let interface = device
            .detach_and_claim_interface(bulk_interface.interface_number)
            .wait()
            .map_err(|source| {
                map_claim_interface_error(
                    selector,
                    &listed_info,
                    bulk_interface.interface_number,
                    source,
                )
            })?;
        if bulk_interface.alternate_setting != 0 {
            interface
                .set_alt_setting(bulk_interface.alternate_setting)
                .wait()
                .map_err(|source| JczUsbError::AlternateSetting {
                    selector: selector.clone(),
                    interface_number: bulk_interface.interface_number,
                    alternate_setting: bulk_interface.alternate_setting,
                    source,
                })?;
        }

        let write_endpoint = interface
            .endpoint::<Bulk, Out>(BULK_WRITE_ENDPOINT)
            .map_err(|source| JczUsbError::Endpoint {
                selector: selector.clone(),
                endpoint: BULK_WRITE_ENDPOINT,
                source,
            })?;
        let read_endpoint =
            interface
                .endpoint::<Bulk, In>(BULK_READ_ENDPOINT)
                .map_err(|source| JczUsbError::Endpoint {
                    selector: selector.clone(),
                    endpoint: BULK_READ_ENDPOINT,
                    source,
                })?;
        if read_endpoint.max_packet_size() == 0 {
            return Err(JczUsbError::InvalidReadPacketSize {
                selector: selector.clone(),
                endpoint: BULK_READ_ENDPOINT,
            });
        }

        Ok(Self {
            _interface: interface,
            write_endpoint,
            read_endpoint,
            device_info: native_device_info(&listed_info),
        })
    }

    pub const fn device_info(&self) -> &JczUsbDeviceInfo {
        &self.device_info
    }
}

impl JczUsbIo for NativeJczUsbIo {
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<()> {
        validate_timeout(timeout)?;
        let completion = self
            .write_endpoint
            .transfer_blocking(Buffer::from(data), timeout);
        let actual_len = completion.actual_len;
        completion
            .status
            .map_err(|error| map_transfer_error("write", actual_len, error))?;
        check_full_write(actual_len, data.len())
    }

    fn read_reply(&mut self, timeout: Duration) -> io::Result<[u8; REPLY_SIZE]> {
        validate_timeout(timeout)?;
        // An IN transfer must ask for a whole number of USB packets.
        let requested = self.read_endpoint.max_packet_size().max(REPLY_SIZE);
        let completion = self
            .read_endpoint
            .transfer_blocking(Buffer::new(requested), timeout);
        let actual_len = completion.actual_len;
        completion
            .status
            .map_err(|error| map_transfer_error("read", actual_len, error))?;
        reply_from(&completion.buffer.into_vec()[..actual_len])
    }
}

fn check_full_write(actual_len: usize, expected_len: usize) -> io::Result<()> {
    if actual_len == expected_len {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::WriteZero,
            format!("JCZ USB write sent {actual_len} of {expected_len} bytes"),
        ))
    }
}

fn reply_from(received: &[u8]) -> io::Result<[u8; REPLY_SIZE]> {
    received
        .get(..REPLY_SIZE)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "JCZ USB reply was {} bytes, expected {REPLY_SIZE}",
                    received.len()
                ),
            )
        })
}

fn native_device_info(info: &DeviceInfo) -> JczUsbDeviceInfo {
    JczUsbDeviceInfo {
        bus_id: native_bus_id(info),
        device_address: native_device_address(info),
        port_numbers: native_port_numbers(info),
        vendor_id: info.vendor_id(),
        product_id: info.product_id(),
        manufacturer: info.manufacturer_string().map(str::to_owned),
        product: info.product_string().map(str::to_owned),
        needs_firmware: classify_usb_id(info.vendor_id(), info.product_id())
            == JczUsbIdClass::NeedsFirmware,
        driver: native_driver(info),
        windows_driver_compatible: native_windows_driver_compatible(info),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn native_bus_id(info: &DeviceInfo) -> String {
    info.bus_id().to_owned()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn native_bus_id(_info: &DeviceInfo) -> String {
    "unsupported-platform".to_owned()
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn native_device_address(info: &DeviceInfo) -> u8 {
    info.device_address()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn native_device_address(_info: &DeviceInfo) -> u8 {
    0
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn native_port_numbers(info: &DeviceInfo) -> Vec<u8> {
    info.port_chain().to_vec()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn native_port_numbers(_info: &DeviceInfo) -> Vec<u8> {
    Vec::new()
}

#[cfg(target_os = "windows")]
fn native_driver(info: &DeviceInfo) -> Option<String> {
    info.driver().map(str::to_owned)
}

#[cfg(not(target_os = "windows"))]
fn native_driver(_info: &DeviceInfo) -> Option<String> {
    None
}

#[cfg(target_os = "windows")]
fn native_windows_driver_compatible(info: &DeviceInfo) -> Option<bool> {
    Some(windows_driver_name_compatible(info.driver()))
}

#[cfg(not(target_os = "windows"))]
fn native_windows_driver_compatible(_info: &DeviceInfo) -> Option<bool> {
    None
}

#[cfg(any(target_os = "windows", test))]
fn windows_driver_name_compatible(driver: Option<&str>) -> bool {
    driver.is_some_and(|driver| {
        driver.eq_ignore_ascii_case("winusb") || driver.eq_ignore_ascii_case("usbccgp")
    })
}

impl JczUsbError {
    /// Whether Linux refused this program the board.
    pub fn access_refused(&self) -> bool {
        matches!(
            self,
            Self::Open { source, .. } | Self::ClaimInterface { source, .. }
                if crate::usb_identity::usb_access_refused(source)
        )
    }
}

fn map_claim_interface_error(
    selector: &JczUsbSelector,
    info: &DeviceInfo,
    interface_number: u8,
    source: nusb::Error,
) -> JczUsbError {
    #[cfg(target_os = "windows")]
    if source.kind() == ErrorKind::Unsupported {
        return JczUsbError::IncompatibleWindowsDriver {
            selector: selector.clone(),
            driver: native_driver(info).unwrap_or_else(|| "(not reported)".to_owned()),
        };
    }

    let _ = info;
    JczUsbError::ClaimInterface {
        selector: selector.clone(),
        interface_number,
        source,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BulkInterface {
    configuration_number: u8,
    interface_number: u8,
    alternate_setting: u8,
}

fn select_bulk_interface(
    device: &Device,
    selector: &JczUsbSelector,
) -> Result<BulkInterface, JczUsbError> {
    let mut interfaces = Vec::new();
    for configuration in device.configurations() {
        for setting in configuration.interface_alt_settings() {
            if has_required_bulk_endpoints(
                setting
                    .endpoints()
                    .map(|endpoint| (endpoint.address(), endpoint.transfer_type())),
            ) {
                interfaces.push(BulkInterface {
                    configuration_number: configuration.configuration_value(),
                    interface_number: setting.interface_number(),
                    alternate_setting: setting.alternate_setting(),
                });
            }
        }
    }
    match interfaces.as_slice() {
        [] => Err(JczUsbError::RequiredBulkInterfaceMissing(selector.clone())),
        [interface] => Ok(*interface),
        _ => Err(JczUsbError::AmbiguousBulkInterface {
            selector: selector.clone(),
            count: interfaces.len(),
        }),
    }
}

fn has_required_bulk_endpoints(endpoints: impl IntoIterator<Item = (u8, TransferType)>) -> bool {
    let mut write_bulk = false;
    let mut read_bulk = false;
    for (address, transfer_type) in endpoints {
        if transfer_type != TransferType::Bulk {
            continue;
        }
        match address {
            BULK_WRITE_ENDPOINT => write_bulk = true,
            BULK_READ_ENDPOINT => read_bulk = true,
            _ => {}
        }
    }
    write_bulk && read_bulk
}

fn validate_timeout(timeout: Duration) -> io::Result<()> {
    if timeout.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "JCZ USB timeout must be greater than zero",
        ));
    }
    Ok(())
}

fn map_transfer_error(
    operation: &'static str,
    actual_len: usize,
    error: TransferError,
) -> io::Error {
    let kind = match error {
        TransferError::Cancelled => io::ErrorKind::TimedOut,
        TransferError::Stall => io::ErrorKind::BrokenPipe,
        TransferError::Disconnected => io::ErrorKind::NotConnected,
        TransferError::InvalidArgument => io::ErrorKind::InvalidInput,
        TransferError::Fault | TransferError::Unknown(_) => io::ErrorKind::Other,
    };
    let suffix = if actual_len == 0 {
        String::new()
    } else {
        format!(" after transferring {actual_len} bytes")
    };
    io::Error::new(kind, format!("JCZ USB {operation} failed{suffix}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(bus: &str, address: u8, ports: &[u8]) -> JczUsbDeviceInfo {
        JczUsbDeviceInfo {
            bus_id: bus.to_owned(),
            device_address: address,
            port_numbers: ports.to_vec(),
            vendor_id: USB_VENDOR_ID,
            product_id: USB_PRODUCT_ID,
            manufacturer: None,
            product: None,
            needs_firmware: false,
            driver: None,
            windows_driver_compatible: None,
        }
    }

    #[test]
    fn only_the_documented_board_id_is_usable() {
        assert_eq!(classify_usb_id(0x9588, 0x9899), JczUsbIdClass::Board);
        assert_eq!(
            classify_usb_id(0x9588, 0x9980),
            JczUsbIdClass::NeedsFirmware
        );
        for (vendor, product) in [
            (0x9588, 0x9898),
            (0x04b4, 0x1004),
            (0x04b4, 0x8613),
            (0x1a86, 0x5512),
            (0, 0),
        ] {
            assert_eq!(classify_usb_id(vendor, product), JczUsbIdClass::Other);
        }
    }

    #[test]
    fn the_firmware_refusal_says_why_in_plain_words() {
        let message = JczUsbError::NeedsFirmware(info("1", 4, &[2]).selector()).to_string();
        assert!(message.contains("waiting for firmware"));
        assert!(message.contains("does not load firmware"));
        assert!(message.contains("usb-bus-1-ports-2"));
    }

    /// This backend must never carry or load board firmware. Opening a board
    /// that needs it is refused before the device is opened.
    #[test]
    fn a_board_that_needs_firmware_is_refused_before_it_is_opened() {
        let source = include_str!("usb.rs");
        let open = source
            .split("pub fn open(selector: &JczUsbSelector)")
            .nth(1)
            .expect("open function exists");
        let refusal = open
            .find("JczUsbError::NeedsFirmware")
            .expect("open refuses boards that need firmware");
        let device_open = open.find(".open()").expect("open opens the device");
        assert!(refusal < device_open);
        let production = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in ["control_out", "control_in", "ControlOut", "ControlIn"] {
            assert!(
                !production.contains(forbidden),
                "the JCZ USB path must not issue control transfers (`{forbidden}`)"
            );
        }
    }

    #[test]
    fn selector_prefers_physical_port_chain_over_ephemeral_address() {
        let selector = info("3", 7, &[2, 4]).selector();
        assert!(selector.matches(&info("3", 19, &[2, 4])));
        assert!(!selector.matches(&info("3", 7, &[2, 5])));
        assert!(!selector.matches(&info("4", 7, &[2, 4])));
        assert_eq!(selector.to_string(), "usb-bus-3-ports-2.4");
        assert_eq!(info("3", 7, &[2, 4]).stable_id(), "usb-bus-3-ports-2.4");
    }

    #[test]
    fn selector_uses_address_when_port_chain_is_unavailable() {
        let selector = info("3", 7, &[]).selector();
        assert!(selector.matches(&info("3", 7, &[])));
        assert!(!selector.matches(&info("3", 8, &[])));
        assert_eq!(selector.to_string(), "usb-bus-3-address-7");
    }

    #[test]
    fn the_command_interface_needs_both_bulk_endpoints() {
        assert!(has_required_bulk_endpoints([
            (0x02, TransferType::Bulk),
            (0x88, TransferType::Bulk)
        ]));
        assert!(!has_required_bulk_endpoints([(0x02, TransferType::Bulk)]));
        assert!(!has_required_bulk_endpoints([
            (0x02, TransferType::Bulk),
            (0x82, TransferType::Bulk)
        ]));
        assert!(!has_required_bulk_endpoints([
            (0x02, TransferType::Interrupt),
            (0x88, TransferType::Bulk)
        ]));
    }

    #[test]
    fn short_writes_and_short_replies_are_errors() {
        assert!(check_full_write(12, 12).is_ok());
        assert_eq!(
            check_full_write(8, 12).unwrap_err().kind(),
            io::ErrorKind::WriteZero
        );
        assert_eq!(
            reply_from(&[1, 2, 3, 4, 5, 6, 7, 8, 9]).unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert_eq!(
            reply_from(&[1, 2, 3]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert!(validate_timeout(Duration::ZERO).is_err());
        assert!(validate_timeout(Duration::from_millis(1)).is_ok());
    }

    #[test]
    fn windows_driver_compatibility_matches_the_claim_policy() {
        assert!(windows_driver_name_compatible(Some("WinUSB")));
        assert!(windows_driver_name_compatible(Some("usbccgp")));
        assert!(!windows_driver_name_compatible(Some("lmcv2u")));
        assert!(!windows_driver_name_compatible(None));
    }

    #[test]
    fn enumeration_runs_without_hardware() {
        if let Ok(found) = enumerate_jcz_usb_devices() {
            for device in found {
                assert_ne!(
                    classify_usb_id(device.vendor_id, device.product_id),
                    JczUsbIdClass::Other
                );
            }
        }
    }
}
