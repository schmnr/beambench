//! Pure hardware snapshot diffing, triage, and fingerprinting for unsupported
//! laser onboarding. This module never accesses live hardware.

use std::collections::{HashMap, HashSet};

use beambench_common::machine::ControllerModel;
use beambench_common::onboarding::{
    FingerprintTransport, HardwareDiff, HardwareSnapshot, LaserFingerprint,
    MAX_ONBOARDING_DEVICE_STRING_CHARS, ObservedCameraDevice, ObservedNetworkInterface,
    ObservedSerialPort, ObservedUsbDevice, OnboardingTier, OnboardingTriageResult,
};

/// Common USB-to-serial bridge VID/PID pairs. These chips are shared by many
/// unrelated lasers and peripherals, so they must never match a progress table
/// entry by USB ID alone.
const GENERIC_BRIDGE_USB_IDS: &[(u16, u16)] = &[
    // WCH CH340 / CH341 serial / CH9102 (excludes 1a86:5512 CH341 EPP used by Lihuiyu)
    (0x1a86, 0x7523),
    (0x1a86, 0x5523),
    (0x1a86, 0x55d4),
    (0x1a86, 0x55d3),
    (0x1a86, 0x7522),
    (0x1a86, 0x55d2),
    // Silicon Labs CP210x
    (0x10c4, 0xea60),
    (0x10c4, 0xea61),
    (0x10c4, 0xea70),
    (0x10c4, 0xea71),
    (0x10c4, 0xea80),
    // FTDI
    (0x0403, 0x6001),
    (0x0403, 0x6010),
    (0x0403, 0x6011),
    (0x0403, 0x6014),
    (0x0403, 0x6015),
    // Prolific PL2303
    (0x067b, 0x2303),
    (0x067b, 0x23a3),
    (0x067b, 0x23c3),
    (0x067b, 0x23d3),
    (0x067b, 0x23e3),
    (0x067b, 0x23f3),
    // Espressif USB-JTAG / serial
    (0x303a, 0x1001),
];

/// Strip control characters and bound device-supplied strings to 64 chars.
pub fn sanitize_device_string(raw: &str) -> String {
    raw.chars()
        .filter(|character| !character.is_control())
        .take(MAX_ONBOARDING_DEVICE_STRING_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub fn is_generic_bridge_vid_pid(vid: u16, pid: u16) -> bool {
    GENERIC_BRIDGE_USB_IDS.contains(&(vid, pid))
}

/// USB identities many different lasers share: the BSL and JCZ galvo boards.
/// A scan alone cannot tell which laser such a board is in.
pub fn is_shared_board_vid_pid(vid: u16, pid: u16) -> bool {
    matches!((vid, pid), (0x04b4, 0x1004) | (0x9588, 0x9899))
}

pub fn is_generic_usb_serial_bridge(device: &ObservedUsbDevice) -> bool {
    if is_generic_bridge_vid_pid(device.vendor_id, device.product_id) {
        return true;
    }
    // USB CDC-ACM communications device class.
    device.device_class == 0x02
        || device
            .interfaces
            .iter()
            .any(|iface| iface.class == 0x02 && iface.subclass == 0x02)
}

fn known_usb_hint(device: &ObservedUsbDevice) -> Option<&'static str> {
    match (device.vendor_id, device.product_id) {
        (0x1a86, 0x5512) => Some("lihuiyu_ch341"),
        (0x9588, 0x9899) => Some("jcz_lmc"),
        (0x9588, 0x9980) => Some("jcz_lmc_needs_firmware"),
        (0x04b4, 0x1004) if device.product.as_deref() == Some("SEA-LASER") => Some("bsl_sea_laser"),
        (0x04b4, 0x1004) => Some("bsl_unverified"),
        (0x7580, 0x0101) => Some("bsl_identification_only"),
        (0x04b4, 0x8613) => Some("unprogrammed_fx2"),
        _ => None,
    }
}

fn supported_direct_usb_model(device: &ObservedUsbDevice) -> Option<ControllerModel> {
    match (device.vendor_id, device.product_id) {
        (0x1a86, 0x5512) => Some(ControllerModel::LihuiyuM2Nano),
        (0x9588, 0x9899) => Some(ControllerModel::JczLmc),
        // Any name: other lasers with this board may not call it SEA-LASER.
        (0x04b4, 0x1004) => Some(ControllerModel::Bsl),
        _ => None,
    }
}

fn is_firmware_waiting_usb(device: &ObservedUsbDevice) -> bool {
    matches!(
        (device.vendor_id, device.product_id),
        (0x9588, 0x9980) | (0x04b4, 0x8613)
    )
}

/// macOS lists a dial-in and a callout path for the same serial port.
/// Count it once, retaining USB identification from either entry.
fn serial_counts(ports: &[ObservedSerialPort]) -> (usize, usize) {
    let mut distinct = HashMap::new();
    for port in ports {
        let name = port.port_name.as_str();
        let suffix = name
            .strip_prefix("/dev/cu.")
            .or_else(|| name.strip_prefix("/dev/tty."));
        let key = (suffix.is_some(), suffix.unwrap_or(name));
        *distinct.entry(key).or_insert(false) |= port.vid.is_some() && port.pid.is_some();
    }
    (
        distinct.len(),
        distinct.values().filter(|&&usb| usb).count(),
    )
}

/// Compare two read-only hardware snapshots and return only items that appeared
/// in `after`. Items present in `before` or unplugged between scans are never
/// returned.
pub fn diff_snapshots(before: &HardwareSnapshot, after: &HardwareSnapshot) -> HardwareDiff {
    let mut unchanged_count = 0usize;

    let mut before_usb: HashMap<(&str, &[u8], u16, u16), usize> = HashMap::new();
    for dev in &before.usb_devices {
        *before_usb
            .entry((
                dev.bus_id.as_str(),
                dev.port_numbers.as_slice(),
                dev.vendor_id,
                dev.product_id,
            ))
            .or_insert(0) += 1;
    }
    let mut usb_devices = Vec::new();
    for dev in &after.usb_devices {
        let key = (
            dev.bus_id.as_str(),
            dev.port_numbers.as_slice(),
            dev.vendor_id,
            dev.product_id,
        );
        if let Some(count) = before_usb.get_mut(&key)
            && *count > 0
        {
            *count -= 1;
            unchanged_count += 1;
        } else {
            usb_devices.push(dev.clone());
        }
    }

    let before_serial: HashSet<&str> = before
        .serial_ports
        .iter()
        .map(|port| port.port_name.as_str())
        .collect();
    let mut serial_ports = Vec::new();
    for port in &after.serial_ports {
        if before_serial.contains(port.port_name.as_str()) {
            unchanged_count += 1;
        } else {
            serial_ports.push(port.clone());
        }
    }

    let mut before_cameras: HashMap<(&str, &str), usize> = HashMap::new();
    for cam in &before.cameras {
        *before_cameras
            .entry((cam.backend_kind.as_str(), cam.display_name.as_str()))
            .or_insert(0) += 1;
    }
    let mut cameras = Vec::new();
    for cam in &after.cameras {
        let key = (cam.backend_kind.as_str(), cam.display_name.as_str());
        if let Some(count) = before_cameras.get_mut(&key)
            && *count > 0
        {
            *count -= 1;
            unchanged_count += 1;
        } else {
            cameras.push(cam.clone());
        }
    }

    let before_net: HashSet<&str> = before
        .network_interfaces
        .iter()
        .map(|iface| iface.name.as_str())
        .collect();
    let mut network_interfaces = Vec::new();
    for iface in &after.network_interfaces {
        if before_net.contains(iface.name.as_str()) {
            unchanged_count += 1;
        } else {
            network_interfaces.push(iface.clone());
        }
    }

    let mut diff = HardwareDiff {
        usb_devices,
        serial_ports,
        cameras,
        network_interfaces,
        unchanged_count,
        empty_scan: None,
    };
    if diff.is_empty() {
        let (serial_after, usb_serial_after) = serial_counts(&after.serial_ports);
        diff.empty_scan = Some(beambench_common::onboarding::EmptyScanCounts {
            usb_before: before.usb_devices.len(),
            usb_after: after.usb_devices.len(),
            serial_before: serial_counts(&before.serial_ports).0,
            serial_after,
            usb_serial_after,
        });
    }
    diff
}

/// Remove user-excluded items (from the Found screen's checkboxes) so the
/// remaining diff can be re-triaged and re-fingerprinted cleanly.
pub fn filter_diff_excluding(diff: &HardwareDiff, excluded_keys: &HashSet<String>) -> HardwareDiff {
    if excluded_keys.is_empty() {
        return diff.clone();
    }

    let usb_devices: Vec<ObservedUsbDevice> = diff
        .usb_devices
        .iter()
        .filter(|dev| !excluded_keys.contains(&dev.item_key()))
        .cloned()
        .collect();

    let serial_ports: Vec<ObservedSerialPort> = diff
        .serial_ports
        .iter()
        .filter(|port| !excluded_keys.contains(&port.item_key()))
        .cloned()
        .collect();

    let mut camera_counts: HashMap<(&str, &str), usize> = HashMap::new();
    let mut cameras: Vec<ObservedCameraDevice> = Vec::new();
    for cam in &diff.cameras {
        let occurrence = camera_counts
            .entry((cam.backend_kind.as_str(), cam.display_name.as_str()))
            .or_insert(0);
        let key = cam.item_key(*occurrence);
        *occurrence += 1;
        if !excluded_keys.contains(&key) {
            cameras.push(cam.clone());
        }
    }

    let network_interfaces: Vec<ObservedNetworkInterface> = diff
        .network_interfaces
        .iter()
        .filter(|iface| !excluded_keys.contains(&iface.item_key()))
        .cloned()
        .collect();

    HardwareDiff {
        usb_devices,
        serial_ports,
        cameras,
        network_interfaces,
        unchanged_count: diff.unchanged_count,
        empty_scan: None,
    }
}

/// Derive a stable laser fingerprint from the newly attached hardware diff.
/// Prefers a raw USB controller over a serial bridge; hubs and cameras never
/// become the fingerprint.
pub fn fingerprint_from_diff(diff: &HardwareDiff) -> Option<LaserFingerprint> {
    // 1. Prefer a direct (non-hub, non-camera, non-serial-bridge) USB controller.
    if let Some(dev) = diff
        .usb_devices
        .iter()
        .find(|d| !d.is_hub() && !d.is_camera() && !is_generic_usb_serial_bridge(d))
    {
        return Some(LaserFingerprint {
            key: format!("usb:{:04x}:{:04x}", dev.vendor_id, dev.product_id),
            transport: FingerprintTransport::RawUsb,
            vendor_id: Some(dev.vendor_id),
            product_id: Some(dev.product_id),
            generic_bridge: false,
            reply_signature: None,
        });
    }

    // 2. Otherwise check appeared serial ports with USB IDs.
    if let Some(port) = diff
        .serial_ports
        .iter()
        .find(|p| p.vid.is_some() && p.pid.is_some())
    {
        let vid = port.vid?;
        let pid = port.pid?;
        let matching_usb_is_bridge = diff
            .usb_devices
            .iter()
            .any(|d| d.vendor_id == vid && d.product_id == pid && is_generic_usb_serial_bridge(d));
        return Some(LaserFingerprint {
            key: format!("serial:{vid:04x}:{pid:04x}"),
            transport: FingerprintTransport::Serial,
            vendor_id: Some(vid),
            product_id: Some(pid),
            generic_bridge: is_generic_bridge_vid_pid(vid, pid) || matching_usb_is_bridge,
            reply_signature: None,
        });
    }

    // 3. Otherwise check appeared generic USB-to-serial bridge chips (e.g. driver missing).
    if let Some(dev) = diff
        .usb_devices
        .iter()
        .find(|d| !d.is_hub() && !d.is_camera() && is_generic_usb_serial_bridge(d))
    {
        return Some(LaserFingerprint {
            key: format!("serial:{:04x}:{:04x}", dev.vendor_id, dev.product_id),
            transport: FingerprintTransport::Serial,
            vendor_id: Some(dev.vendor_id),
            product_id: Some(dev.product_id),
            generic_bridge: true,
            reply_signature: None,
        });
    }

    None
}

/// Classify a hardware diff into an onboarding tier and initial triage summary.
pub fn classify_hardware_diff(diff: &HardwareDiff) -> OnboardingTriageResult {
    let mut enriched = diff.clone();
    for dev in &mut enriched.usb_devices {
        if dev.known_hint.is_none() {
            dev.known_hint = known_usb_hint(dev).map(str::to_owned);
        }
    }

    let fingerprint = fingerprint_from_diff(&enriched);

    if enriched.is_empty() {
        return OnboardingTriageResult {
            tier: OnboardingTier::NoDeviceDetected,
            summary_code: "onboarding.triage.no_device".to_owned(),
            matched_adapter: None,
            driver_warning_code: None,
            diff: enriched,
            fingerprint: None,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // 1. Directly supported USB controllers (only IDs/products Beam Bench can actually drive).
    if let Some(model) = enriched
        .usb_devices
        .iter()
        .find_map(supported_direct_usb_model)
    {
        return OnboardingTriageResult {
            tier: OnboardingTier::KnownProtocol,
            summary_code: "onboarding.triage.known_protocol".to_owned(),
            matched_adapter: Some(model),
            driver_warning_code: None,
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // Keep this board out of serial probing even when it exposes a CDC interface.
    if enriched
        .usb_devices
        .iter()
        .any(|d| (d.vendor_id, d.product_id) == (0x7580, 0x0101))
    {
        return OnboardingTriageResult {
            tier: OnboardingTier::UnknownProtocol,
            summary_code: "onboarding.triage.usb_identification_only".to_owned(),
            matched_adapter: None,
            driver_warning_code: Some("onboarding.driver.bsl_identification_only".to_owned()),
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // 2. Known USB boards waiting for host firmware upload (unsupported, never KnownProtocol).
    if enriched.usb_devices.iter().any(is_firmware_waiting_usb) {
        return OnboardingTriageResult {
            tier: OnboardingTier::KnownTransportNeedsReview,
            summary_code: "onboarding.triage.needs_firmware".to_owned(),
            matched_adapter: None,
            driver_warning_code: Some("onboarding.driver.firmware_required".to_owned()),
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // 3. Unknown direct USB controller (non-hub, non-camera, non-serial-bridge).
    let has_unknown_raw_usb = enriched
        .usb_devices
        .iter()
        .any(|d| !d.is_hub() && !d.is_camera() && !is_generic_usb_serial_bridge(d));

    // 4. Appeared serial port takes review/probe path unless a separate unknown raw USB controller appeared.
    if !enriched.serial_ports.is_empty() && !has_unknown_raw_usb {
        return OnboardingTriageResult {
            tier: OnboardingTier::KnownTransportNeedsReview,
            summary_code: "onboarding.triage.serial_needs_probe".to_owned(),
            matched_adapter: None,
            driver_warning_code: None,
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    if has_unknown_raw_usb {
        return OnboardingTriageResult {
            tier: OnboardingTier::UnknownProtocol,
            summary_code: "onboarding.triage.unknown_usb".to_owned(),
            matched_adapter: None,
            driver_warning_code: None,
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // 5. Generic USB-serial bridge appeared, but no OS serial port appeared.
    if enriched
        .usb_devices
        .iter()
        .any(|d| !d.is_hub() && !d.is_camera() && is_generic_usb_serial_bridge(d))
    {
        return OnboardingTriageResult {
            tier: OnboardingTier::KnownTransportNeedsReview,
            summary_code: "onboarding.triage.serial_bridge_no_port".to_owned(),
            matched_adapter: None,
            driver_warning_code: Some("onboarding.driver.serial_bridge_missing_port".to_owned()),
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // 6. USB-like network interface appeared (e.g. RNDIS / CDC-ECM laser).
    if enriched
        .network_interfaces
        .iter()
        .any(|iface| iface.is_usb_like)
    {
        return OnboardingTriageResult {
            tier: OnboardingTier::UnknownProtocol,
            summary_code: "onboarding.triage.usb_network".to_owned(),
            matched_adapter: None,
            driver_warning_code: None,
            diff: enriched,
            fingerprint,
            probe_transcript: Vec::new(),
            parsed_grbl_settings: None,
        };
    }

    // 7. Only peripherals (cameras, hubs, non-USB network adapters) appeared.
    OnboardingTriageResult {
        tier: OnboardingTier::KnownTransportNeedsReview,
        summary_code: "onboarding.triage.peripherals_only".to_owned(),
        matched_adapter: None,
        driver_warning_code: None,
        diff: enriched,
        fingerprint,
        probe_transcript: Vec::new(),
        parsed_grbl_settings: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::onboarding::ObservedUsbInterface;

    fn usb(
        vid: u16,
        pid: u16,
        class: u8,
        product: Option<&str>,
        bus: &str,
        ports: Vec<u8>,
    ) -> ObservedUsbDevice {
        ObservedUsbDevice {
            vendor_id: vid,
            product_id: pid,
            device_class: class,
            device_subclass: 0,
            device_protocol: 0,
            manufacturer: None,
            product: product.map(str::to_owned),
            interfaces: vec![ObservedUsbInterface {
                number: 0,
                class,
                subclass: 0,
                protocol: 0,
                name: None,
            }],
            bus_id: bus.to_owned(),
            port_numbers: ports,
            driver: None,
            known_hint: None,
        }
    }

    fn serial(name: &str, vid: Option<u16>, pid: Option<u16>) -> ObservedSerialPort {
        ObservedSerialPort {
            port_name: name.to_owned(),
            vid,
            pid,
            manufacturer: None,
            description: None,
            driver: None,
        }
    }

    fn camera(name: &str) -> ObservedCameraDevice {
        ObservedCameraDevice {
            display_name: name.to_owned(),
            backend_kind: "native".to_owned(),
        }
    }

    #[test]
    fn diff_reports_only_newly_attached_devices() {
        let before = HardwareSnapshot {
            taken_at: "2026-12-13T10:00:00Z".to_owned(),
            usb_devices: vec![usb(0x046d, 0xc52b, 0x03, Some("Mouse"), "1", vec![1])],
            serial_ports: vec![serial("/dev/cu.Bluetooth", None, None)],
            cameras: vec![camera("Built-in Camera")],
            network_interfaces: vec![ObservedNetworkInterface {
                name: "en0".to_owned(),
                ipv4_kind: "private".to_owned(),
                is_usb_like: false,
            }],
        };
        let mut after = before.clone();
        after.taken_at = "2026-12-13T10:00:10Z".to_owned();
        after
            .usb_devices
            .push(usb(0x1234, 0x5678, 0xff, Some("Laser"), "1", vec![2]));
        after
            .serial_ports
            .push(serial("/dev/cu.usbserial-1", Some(0x1a86), Some(0x7523)));

        let diff = diff_snapshots(&before, &after);
        assert_eq!(diff.unchanged_count, 4);
        assert_eq!(diff.usb_devices.len(), 1);
        assert_eq!(diff.usb_devices[0].vendor_id, 0x1234);
        assert_eq!(diff.serial_ports.len(), 1);
        assert_eq!(diff.serial_ports[0].port_name, "/dev/cu.usbserial-1");
        assert!(diff.cameras.is_empty());
        assert!(diff.network_interfaces.is_empty());
    }

    #[test]
    fn diff_ignores_a_device_that_was_unplugged() {
        let before = HardwareSnapshot {
            taken_at: "2026-12-13T10:00:00Z".to_owned(),
            usb_devices: vec![
                usb(0x046d, 0xc52b, 0x03, Some("Mouse"), "1", vec![1]),
                usb(0x05ac, 0x12a8, 0x00, Some("Phone"), "1", vec![3]),
            ],
            serial_ports: Vec::new(),
            cameras: Vec::new(),
            network_interfaces: Vec::new(),
        };
        let after = HardwareSnapshot {
            taken_at: "2026-12-13T10:00:10Z".to_owned(),
            usb_devices: vec![usb(0x046d, 0xc52b, 0x03, Some("Mouse"), "1", vec![1])],
            serial_ports: Vec::new(),
            cameras: Vec::new(),
            network_interfaces: Vec::new(),
        };

        let diff = diff_snapshots(&before, &after);
        assert!(diff.is_empty());
        assert_eq!(diff.unchanged_count, 1);
    }

    #[test]
    fn diff_groups_a_controller_and_its_camera() {
        let before = HardwareSnapshot::default();
        let after = HardwareSnapshot {
            taken_at: "2026-12-13T10:00:10Z".to_owned(),
            usb_devices: vec![
                usb(0x1d6b, 0x0002, 0x09, Some("Internal Hub"), "2", vec![4]),
                usb(0x1234, 0x5678, 0xff, Some("Laser Board"), "2", vec![4, 1]),
                usb(0x0c45, 0x6366, 0x0e, Some("Bed Camera"), "2", vec![4, 2]),
            ],
            serial_ports: Vec::new(),
            cameras: vec![camera("Bed Camera")],
            network_interfaces: Vec::new(),
        };

        let diff = diff_snapshots(&before, &after);
        assert_eq!(diff.usb_devices.len(), 3);
        assert_eq!(diff.cameras.len(), 1);
        let fp = fingerprint_from_diff(&diff).expect("controller becomes fingerprint");
        assert_eq!(fp.key, "usb:1234:5678");
        assert_eq!(fp.transport, FingerprintTransport::RawUsb);
        assert!(!fp.generic_bridge);
    }

    #[test]
    fn e3_board_is_recognized_without_assigning_a_driver() {
        let diff = HardwareDiff {
            usb_devices: vec![usb(0x7580, 0x0101, 0xff, Some("BSL-LASER"), "2", vec![1])],
            ..Default::default()
        };
        let result = classify_hardware_diff(&diff);
        assert_eq!(result.tier, OnboardingTier::UnknownProtocol);
        assert_eq!(
            result.diff.usb_devices[0].known_hint.as_deref(),
            Some("bsl_identification_only")
        );
        assert_eq!(result.fingerprint.unwrap().key, "usb:7580:0101");
        assert!(result.matched_adapter.is_none());
        assert!(result.probe_transcript.is_empty());
    }

    #[test]
    fn classify_marks_supported_galvo_and_k40_usb_ids_as_known_protocol() {
        for (vid, pid, product, expected_model) in [
            (
                0x1a86,
                0x5512,
                Some("CH341"),
                ControllerModel::LihuiyuM2Nano,
            ),
            (0x9588, 0x9899, Some("USBLMCV4"), ControllerModel::JczLmc),
            (0x04b4, 0x1004, Some("SEA-LASER"), ControllerModel::Bsl),
            // Other lasers with this board may give it another name, or none.
            (0x04b4, 0x1004, Some("OTHER-BSL"), ControllerModel::Bsl),
            (0x04b4, 0x1004, None, ControllerModel::Bsl),
        ] {
            let diff = HardwareDiff {
                usb_devices: vec![usb(vid, pid, 0xff, product, "1", vec![2])],
                ..Default::default()
            };
            let result = classify_hardware_diff(&diff);
            assert_eq!(result.tier, OnboardingTier::KnownProtocol);
            assert_eq!(result.matched_adapter, Some(expected_model));
        }
    }

    #[test]
    fn classify_keeps_firmware_waiting_boards_out_of_known_protocol() {
        for (vid, pid, product, expected_tier) in [
            (
                0x9588,
                0x9980,
                Some("USBLMC-BOOT"),
                OnboardingTier::KnownTransportNeedsReview,
            ),
            (
                0x04b4,
                0x8613,
                Some("FX2LP"),
                OnboardingTier::KnownTransportNeedsReview,
            ),
        ] {
            let diff = HardwareDiff {
                usb_devices: vec![usb(vid, pid, 0xff, product, "1", vec![2])],
                ..Default::default()
            };
            let result = classify_hardware_diff(&diff);
            assert_eq!(result.tier, expected_tier);
            assert_eq!(result.matched_adapter, None);
        }
    }

    #[test]
    fn classify_marks_vendor_specific_usb_as_unknown_protocol() {
        let diff = HardwareDiff {
            usb_devices: vec![usb(0x1234, 0x5678, 0xff, Some("Mystery"), "1", vec![2])],
            ..Default::default()
        };
        let result = classify_hardware_diff(&diff);
        assert_eq!(result.tier, OnboardingTier::UnknownProtocol);
        assert_eq!(result.matched_adapter, None);
        assert_eq!(
            result.fingerprint.as_ref().map(|fp| fp.key.as_str()),
            Some("usb:1234:5678")
        );
    }

    #[test]
    fn classify_marks_an_appeared_serial_port_for_review() {
        let diff = HardwareDiff {
            usb_devices: vec![usb(0x1a86, 0x7523, 0xff, Some("USB Serial"), "1", vec![2])],
            serial_ports: vec![serial("COM5", Some(0x1a86), Some(0x7523))],
            ..Default::default()
        };
        let result = classify_hardware_diff(&diff);
        assert_eq!(result.tier, OnboardingTier::KnownTransportNeedsReview);
        assert_eq!(result.summary_code, "onboarding.triage.serial_needs_probe");
    }

    #[test]
    fn mac_serial_aliases_count_once_even_if_only_one_has_usb_ids() {
        let snapshot = HardwareSnapshot {
            serial_ports: vec![
                serial("/dev/cu.usbserial-1", None, None),
                serial("/dev/tty.usbserial-1", Some(0x1a86), Some(0x7523)),
                serial("/dev/cu.usbserial-2", None, None),
            ],
            ..Default::default()
        };
        let counts = diff_snapshots(&snapshot, &snapshot).empty_scan.unwrap();
        assert_eq!(
            (
                counts.serial_before,
                counts.serial_after,
                counts.usb_serial_after
            ),
            (2, 2, 1)
        );
    }

    #[test]
    fn empty_comparison_shares_only_counts_and_never_revives_excluded_ports() {
        let before = HardwareSnapshot {
            usb_devices: vec![usb(
                0x1a86,
                0x7523,
                0xff,
                Some("private device"),
                "1",
                vec![3],
            )],
            serial_ports: vec![
                serial("private port", Some(0x1a86), Some(0x7523)),
                serial("system", None, None),
            ],
            ..Default::default()
        };
        let diff = diff_snapshots(&before, &before);
        let counts = diff.empty_scan.as_ref().unwrap();
        assert_eq!((counts.usb_before, counts.usb_after), (1, 1));
        assert_eq!(
            (
                counts.serial_before,
                counts.serial_after,
                counts.usb_serial_after
            ),
            (2, 2, 1)
        );
        assert!(diff.is_empty());
        let mut after = before.clone();
        after.serial_ports.push(serial("new port", None, None));
        let appeared = diff_snapshots(&before, &after);
        assert!(appeared.empty_scan.is_none());
        let excluded = HashSet::from([appeared.serial_ports[0].item_key()]);
        let filtered = filter_diff_excluding(&appeared, &excluded);
        assert!(filtered.is_empty());
        assert!(filtered.empty_scan.is_none());
    }

    #[test]
    fn classify_reports_no_device_when_nothing_appeared() {
        let result = classify_hardware_diff(&HardwareDiff::default());
        assert_eq!(result.tier, OnboardingTier::NoDeviceDetected);
        assert!(result.fingerprint.is_none());
    }

    #[test]
    fn fingerprint_marks_usb_serial_chips_as_generic_bridge() {
        let diff = HardwareDiff {
            usb_devices: vec![usb(0x1a86, 0x7523, 0xff, Some("CH340"), "1", vec![2])],
            serial_ports: vec![serial("/dev/ttyUSB0", Some(0x1a86), Some(0x7523))],
            ..Default::default()
        };
        let fp = fingerprint_from_diff(&diff).expect("serial fingerprint");
        assert_eq!(fp.key, "serial:1a86:7523");
        assert_eq!(fp.transport, FingerprintTransport::Serial);
        assert!(fp.generic_bridge);
    }

    #[test]
    fn fingerprint_prefers_the_controller_over_a_camera() {
        let diff = HardwareDiff {
            usb_devices: vec![
                usb(0x0c45, 0x6366, 0x0e, Some("Camera"), "1", vec![1]),
                usb(0x1234, 0x5678, 0xff, Some("Controller"), "1", vec![2]),
            ],
            cameras: vec![camera("Camera")],
            ..Default::default()
        };
        let fp = fingerprint_from_diff(&diff).expect("controller fingerprint");
        assert_eq!(fp.key, "usb:1234:5678");

        // Camera alone never becomes a fingerprint.
        let cam_only = HardwareDiff {
            usb_devices: vec![usb(0x0c45, 0x6366, 0x0e, Some("Camera"), "1", vec![1])],
            cameras: vec![camera("Camera")],
            ..Default::default()
        };
        assert!(fingerprint_from_diff(&cam_only).is_none());
    }

    #[test]
    fn observed_usb_and_camera_devices_carry_no_serial_or_hardware_uid_fields() {
        let device = usb(0x1234, 0x5678, 0xff, Some("Laser"), "1", vec![1, 2]);
        let usb_json = serde_json::to_string(&device).unwrap();
        assert!(!usb_json.to_ascii_lowercase().contains("serial"));

        let cam = camera("Overhead Camera");
        let cam_json = serde_json::to_string(&cam).unwrap();
        assert!(!cam_json.contains("camera_id"));
        assert!(!cam_json.contains("width_px"));
        assert!(!cam_json.contains("height_px"));
    }

    #[test]
    fn sanitize_device_string_strips_controls_and_caps_length() {
        let raw = format!("  line1\n\r\t\u{1b}[31m{}  ", "a".repeat(100));
        let cleaned = sanitize_device_string(&raw);
        assert!(cleaned.chars().all(|c| !c.is_control()));
        assert!(cleaned.chars().count() <= MAX_ONBOARDING_DEVICE_STRING_CHARS);
    }

    #[test]
    fn filter_diff_excluding_drops_ticked_off_devices() {
        let phone = usb(0x05ac, 0x12a8, 0x00, Some("Phone"), "1", vec![1]);
        let laser = usb(0x1a86, 0x7523, 0xff, Some("CH340"), "1", vec![2]);
        let diff = HardwareDiff {
            usb_devices: vec![phone.clone(), laser],
            serial_ports: vec![serial("COM4", Some(0x1a86), Some(0x7523))],
            ..Default::default()
        };
        // Phone would otherwise have been chosen as raw USB fingerprint.
        assert_eq!(fingerprint_from_diff(&diff).unwrap().key, "usb:05ac:12a8");
        let excluded = HashSet::from([phone.item_key()]);
        let filtered = filter_diff_excluding(&diff, &excluded);
        assert_eq!(filtered.usb_devices.len(), 1);
        assert_eq!(
            fingerprint_from_diff(&filtered).unwrap().key,
            "serial:1a86:7523"
        );
    }
}
