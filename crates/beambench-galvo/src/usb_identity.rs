//! Read-only USB identity of galvo marking controller boards.
//!
//! This module only asks the operating system which USB devices are attached.
//! It never opens a device, claims an interface or sends a packet, so it is
//! safe to run while the maker's own software is using the board. Endpoint
//! addresses are not reported because reading them needs an open device.

use nusb::{DeviceInfo, MaybeFuture};
use serde::{Deserialize, Serialize};

const MAX_DEVICE_STRING_CHARS: usize = 64;
const MAX_SUMMARY_CHARS: usize = 512;
const MAX_REPORTED_INTERFACES: usize = 8;

/// What a USB vendor and product ID suggests about the board. A matching ID is
/// a hint for a person reading a report. It is not positive controller
/// identity and never selects a driver by itself: the BSL ID only lets the
/// galvo driver open a board the owner chose to connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GalvoUsbBoardHint {
    /// JCZ LMC board in its normal state (`9588:9899`).
    JczLmc,
    /// JCZ LMC compatible board that waits for the host to load firmware
    /// (`9588:9980`). Beam Bench does not load firmware onto boards.
    JczLmcNeedsFirmware,
    /// BSL board (`04b4:1004`), as in the Gweike G3, whatever name it gives itself.
    Bsl,
    /// Observed on the XLaserlab E3. Diagnostics only, never a job transport.
    BslIdentificationOnly,
    /// Cypress FX2LP chip with no firmware loaded (`04b4:8613`). Several
    /// unrelated products look like this, so it only suggests a galvo board.
    UnprogrammedFx2,
}

impl GalvoUsbBoardHint {
    pub const fn label(self) -> &'static str {
        match self {
            Self::JczLmc => "JCZ LMC board",
            Self::JczLmcNeedsFirmware => "JCZ LMC compatible board waiting for firmware",
            Self::Bsl => "BSL board",
            Self::BslIdentificationOnly => "BSL-family board (diagnostics only)",
            Self::UnprogrammedFx2 => "unprogrammed Cypress FX2LP chip",
        }
    }
}

/// The only USB IDs this listing reports. See `docs/galvo-feasibility.md`.
pub const KNOWN_GALVO_USB_IDS: [(u16, u16, GalvoUsbBoardHint); 5] = [
    (0x9588, 0x9899, GalvoUsbBoardHint::JczLmc),
    (0x9588, 0x9980, GalvoUsbBoardHint::JczLmcNeedsFirmware),
    (0x04b4, 0x1004, GalvoUsbBoardHint::Bsl),
    (0x7580, 0x0101, GalvoUsbBoardHint::BslIdentificationOnly),
    (0x04b4, 0x8613, GalvoUsbBoardHint::UnprogrammedFx2),
];

/// Whether Linux refused this program the USB device. A system rule fixes
/// that; on other systems a refusal means something else has the device.
pub fn usb_access_refused(error: &nusb::Error) -> bool {
    cfg!(target_os = "linux") && error.kind() == nusb::ErrorKind::PermissionDenied
}

pub fn classify_usb_id(vendor_id: u16, product_id: u16) -> Option<GalvoUsbBoardHint> {
    KNOWN_GALVO_USB_IDS
        .iter()
        .find(|(vendor, product, _)| *vendor == vendor_id && *product == product_id)
        .map(|(_, _, hint)| *hint)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalvoUsbInterface {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub name: Option<String>,
}

/// What the operating system reports about one attached board. The USB serial
/// number is left out on purpose: it identifies one physical unit and is not
/// needed to tell board families apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalvoUsbIdentity {
    pub vendor_id: u16,
    pub product_id: u16,
    /// USB specification and device release fields, as encoded in the descriptor.
    /// Older saved identities omit both. Zero is a valid device release.
    pub usb_version: Option<u16>,
    pub device_version: Option<u16>,
    pub hint: GalvoUsbBoardHint,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub device_class: u8,
    pub device_subclass: u8,
    pub device_protocol: u8,
    pub interfaces: Vec<GalvoUsbInterface>,
    pub bus_id: String,
    pub port_numbers: Vec<u8>,
    /// Populated on Windows when the operating system reports the bound USB
    /// driver. Other platforms leave it unset.
    pub driver: Option<String>,
}

impl GalvoUsbIdentity {
    pub fn port_path(&self) -> String {
        let ports = self
            .port_numbers
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>();
        format!("{} / {}", self.bus_id, ports.join("."))
    }

    /// A board eligible for the existing BSL transport. The Gweike G3 names its board
    /// "SEA-LASER", but other lasers with the same board may name it
    /// otherwise, so the name is reported, never required.
    pub fn is_bsl_board(&self) -> bool {
        (self.vendor_id, self.product_id) == (0x04b4, 0x1004)
    }

    /// One bounded line for a diagnostic report. Device strings come from the
    /// attached hardware, so they are cleaned and shortened before use.
    pub fn summary_line(&self) -> String {
        let line = self.summary_body();
        let location = format!(
            "; driver={}; bus {} ports {}",
            quoted(self.driver.as_deref()),
            clean(&self.bus_id),
            if self.port_numbers.is_empty() {
                "not reported".to_owned()
            } else {
                self.port_numbers
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(".")
            },
        );
        // Preserve the port so successive reports can still be compared when
        // a board supplies many interfaces or long interface names.
        let detail_budget = MAX_SUMMARY_CHARS.saturating_sub(location.chars().count());
        line.chars()
            .take(detail_budget)
            .chain(location.chars())
            .take(MAX_SUMMARY_CHARS)
            .collect()
    }

    /// Bounded USB descriptor summary omitting host bus/port topology, for
    /// automatic diagnostic attachments that must not carry identifying USB paths.
    pub fn summary_line_without_location(&self) -> String {
        let mut line = self.summary_body();
        let driver = format!("; driver={}", quoted(self.driver.as_deref()));
        let detail_budget = MAX_SUMMARY_CHARS.saturating_sub(driver.chars().count());
        line = line.chars().take(detail_budget).collect();
        line.push_str(&driver);
        line.chars().take(MAX_SUMMARY_CHARS).collect()
    }

    fn summary_body(&self) -> String {
        let mut line = format!(
            "{:04x}:{:04x} {}; manufacturer={}; product={}; device class {:02x}/{:02x}/{:02x}",
            self.vendor_id,
            self.product_id,
            self.hint.label(),
            quoted(self.manufacturer.as_deref()),
            quoted(self.product.as_deref()),
            self.device_class,
            self.device_subclass,
            self.device_protocol,
        );
        if let Some(version) = self.usb_version {
            line.push_str(&format!("; bcdUSB={version:04x}"));
        }
        if let Some(version) = self.device_version {
            line.push_str(&format!("; bcdDevice={version:04x}"));
        }
        if self.interfaces.is_empty() {
            line.push_str("; interfaces not reported");
        }
        for interface in self.interfaces.iter().take(MAX_REPORTED_INTERFACES) {
            line.push_str(&format!(
                "; interface {} class {:02x}/{:02x}/{:02x}",
                interface.number, interface.class, interface.subclass, interface.protocol
            ));
            if let Some(name) = interface.name.as_deref() {
                line.push_str(&format!(" {}", quoted(Some(name))));
            }
        }
        if self.interfaces.len() > MAX_REPORTED_INTERFACES {
            line.push_str("; more interfaces not shown");
        }
        line
    }
}

fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control() && *character != '"')
        .take(MAX_DEVICE_STRING_CHARS)
        .collect()
}

fn quoted(value: Option<&str>) -> String {
    match value {
        Some(value) => format!("\"{}\"", clean(value)),
        None => "not reported".to_owned(),
    }
}

/// List attached boards whose USB ID is in [`KNOWN_GALVO_USB_IDS`].
/// Enumeration only: no device is opened and nothing is sent.
pub fn list_galvo_usb_identities() -> Result<Vec<GalvoUsbIdentity>, String> {
    let listed = nusb::list_devices()
        .wait()
        .map_err(|error| format!("USB device enumeration failed: {error}"))?;
    let mut found = listed
        .filter_map(|info| {
            classify_usb_id(info.vendor_id(), info.product_id())
                .map(|hint| native_identity(&info, hint))
        })
        .collect::<Vec<_>>();
    found.sort_by(|left, right| {
        left.bus_id
            .cmp(&right.bus_id)
            .then_with(|| left.port_numbers.cmp(&right.port_numbers))
            .then_with(|| left.vendor_id.cmp(&right.vendor_id))
            .then_with(|| left.product_id.cmp(&right.product_id))
    });
    Ok(found)
}

pub(crate) fn native_identity(info: &DeviceInfo, hint: GalvoUsbBoardHint) -> GalvoUsbIdentity {
    GalvoUsbIdentity {
        vendor_id: info.vendor_id(),
        product_id: info.product_id(),
        usb_version: Some(info.usb_version()),
        device_version: Some(info.device_version()),
        hint,
        manufacturer: info.manufacturer_string().map(str::to_owned),
        product: info.product_string().map(str::to_owned),
        device_class: info.class(),
        device_subclass: info.subclass(),
        device_protocol: info.protocol(),
        interfaces: info
            .interfaces()
            .map(|interface| GalvoUsbInterface {
                number: interface.interface_number(),
                class: interface.class(),
                subclass: interface.subclass(),
                protocol: interface.protocol(),
                name: interface.interface_string().map(str::to_owned),
            })
            .collect(),
        bus_id: native_bus_id(info),
        port_numbers: native_port_numbers(info),
        driver: native_driver(info),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bsl_identity() -> GalvoUsbIdentity {
        GalvoUsbIdentity {
            vendor_id: 0x04b4,
            product_id: 0x1004,
            usb_version: Some(0x0200),
            device_version: Some(0),
            hint: GalvoUsbBoardHint::Bsl,
            manufacturer: Some("SEATHINKING".to_owned()),
            product: Some("SEA-LASER".to_owned()),
            device_class: 0xff,
            device_subclass: 0xff,
            device_protocol: 0xff,
            interfaces: vec![GalvoUsbInterface {
                number: 0,
                class: 0xff,
                subclass: 0,
                protocol: 0,
                name: None,
            }],
            bus_id: "20".to_owned(),
            port_numbers: vec![1, 4],
            driver: None,
        }
    }

    #[test]
    fn classify_usb_id_recognizes_only_the_documented_ids() {
        assert_eq!(
            classify_usb_id(0x9588, 0x9899),
            Some(GalvoUsbBoardHint::JczLmc)
        );
        assert_eq!(
            classify_usb_id(0x9588, 0x9980),
            Some(GalvoUsbBoardHint::JczLmcNeedsFirmware)
        );
        assert_eq!(
            classify_usb_id(0x04b4, 0x1004),
            Some(GalvoUsbBoardHint::Bsl)
        );
        assert_eq!(
            classify_usb_id(0x04b4, 0x8613),
            Some(GalvoUsbBoardHint::UnprogrammedFx2)
        );
        // Neighbouring IDs, a serial adapter and the Lihuiyu CH341 are not
        // galvo boards and must not be reported.
        for (vendor, product) in [
            (0x9588, 0x9898),
            (0x04b4, 0x1003),
            (0x04b4, 0x0000),
            (0x1a86, 0x5512),
            (0x1a86, 0x7523),
            (0x0000, 0x0000),
        ] {
            assert_eq!(classify_usb_id(vendor, product), None);
        }
        assert_eq!(KNOWN_GALVO_USB_IDS.len(), 5);
    }

    #[test]
    fn e3_descriptors_are_diagnostic_only_even_with_a_familiar_product_name() {
        let mut board = bsl_identity();
        board.vendor_id = 0x7580;
        board.product_id = 0x0101;
        board.hint = classify_usb_id(board.vendor_id, board.product_id).unwrap();
        assert_eq!(board.hint, GalvoUsbBoardHint::BslIdentificationOnly);
        for name in ["BSL-LASER", "SEA-LASER"] {
            board.product = Some(name.into());
            assert!(!board.is_bsl_board());
            assert_eq!(
                crate::bsl::native::e3::matches(&board, "20 / 1.4"),
                name == "BSL-LASER"
            );
            assert!(!crate::bsl::native::e3::matches(&board, "20 / 1.3"));
            assert!(board.summary_line_without_location().contains("7580:0101"));
        }
        assert_eq!(classify_usb_id(0x7580, 0x0102), None);
    }

    #[test]
    fn any_board_with_the_bsl_usb_id_is_a_bsl_board_whatever_its_name() {
        // A laser maker may name its BSL board something other than the Gweike G3's
        // "SEA-LASER", or give it no name at all.
        for product in [Some("SEA-LASER"), Some("OTHER-BSL"), None] {
            let mut board = bsl_identity();
            board.product = product.map(str::to_owned);
            assert!(board.is_bsl_board(), "{product:?}");
        }
        let mut unprogrammed = bsl_identity();
        unprogrammed.product_id = 0x8613;
        assert!(!unprogrammed.is_bsl_board());
    }

    #[test]
    fn summary_line_is_single_line_bounded_and_names_the_hint() {
        let line = bsl_identity().summary_line();
        assert_eq!(
            line,
            "04b4:1004 BSL board; manufacturer=\"SEATHINKING\"; product=\"SEA-LASER\"; \
             device class ff/ff/ff; bcdUSB=0200; bcdDevice=0000; interface 0 class ff/00/00; driver=not reported; \
             bus 20 ports 1.4"
        );
        let redacted = bsl_identity().summary_line_without_location();
        assert!(!redacted.contains("bus 20"), "{redacted}");
        assert!(!redacted.contains("ports 1.4"), "{redacted}");
        assert!(redacted.contains("04b4:1004 BSL board"), "{redacted}");
        assert!(redacted.contains("driver=not reported"), "{redacted}");

        let mut crowded = bsl_identity();
        crowded.manufacturer = Some("m".repeat(1000));
        crowded.product = Some("p".repeat(1000));
        crowded.interfaces = (0..40)
            .map(|number| GalvoUsbInterface {
                number,
                class: 0xff,
                subclass: 0,
                protocol: 0,
                name: Some("n".repeat(1000)),
            })
            .collect();
        let line = crowded.summary_line();
        assert!(line.chars().count() <= 512);
        assert!(line.ends_with("bus 20 ports 1.4"));
        assert!(!line.contains('\n'));
        assert!(line.contains(&"m".repeat(64)));
        assert!(!line.contains(&"m".repeat(65)));
    }

    #[test]
    fn summary_line_strips_control_characters_from_device_strings() {
        let mut identity = bsl_identity();
        identity.manufacturer = Some("line one\nline \"two\"\r\u{1b}[31m\0".to_owned());
        identity.bus_id = "bus\n1".to_owned();
        let line = identity.summary_line();
        assert!(line.chars().all(|character| !character.is_control()));
        assert!(line.contains("manufacturer=\"line oneline two[31m\""));
        assert!(line.contains("bus bus1 ports 1.4"));
    }

    #[test]
    fn summary_line_says_when_details_are_not_reported() {
        let mut identity = bsl_identity();
        identity.usb_version = None;
        identity.device_version = None;
        identity.manufacturer = None;
        identity.product = None;
        identity.interfaces.clear();
        identity.port_numbers.clear();
        identity.driver = Some("CYUSB3".to_owned());
        let line = identity.summary_line();
        assert!(line.contains("manufacturer=not reported; product=not reported"));
        assert!(!line.contains("bcdUSB"));
        assert!(!line.contains("bcdDevice"));
        assert!(line.contains("interfaces not reported"));
        assert!(line.contains("driver=\"CYUSB3\""));
        assert!(line.ends_with("ports not reported"));
    }

    /// The listing must stay enumeration-only. Opening a board would be the
    /// first step of talking to it, which this module never does.
    #[test]
    fn listing_never_opens_a_device() {
        let source = include_str!("usb_identity.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("module has production code");
        for forbidden in [
            ".open(",
            "claim_interface",
            "control_in",
            "control_out",
            "endpoint::<",
        ] {
            assert!(
                !production.contains(forbidden),
                "usb_identity.rs must not use `{forbidden}`"
            );
        }
    }

    #[test]
    fn listing_runs_without_hardware() {
        // No galvo board is attached on a build machine. The call must still
        // return, and anything it does return must carry a documented ID.
        if let Ok(found) = list_galvo_usb_identities() {
            for identity in found {
                assert_eq!(
                    classify_usb_id(identity.vendor_id, identity.product_id),
                    Some(identity.hint)
                );
            }
        }
    }
}
