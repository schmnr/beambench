use crate::protocol::{DEFAULT_MAGIC, KNOWN_MACHINE_STATUS_BITS, RDC6442S_CARD_ID, RUIDA_UDP_PORT};

pub const RUIDA_TRANSPORT_ETHERNET_UDP: &str = "ethernet_udp";
pub const RUIDA_TRANSPORT_USB_SERIAL: &str = "usb_serial";

/// Ruida protocol settings selected after the controller answers the
/// read-only compatibility probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuidaCompatibilityTarget {
    pub model: &'static str,
    pub card_id: u64,
    pub transport: &'static str,
    pub port: u16,
    pub magic: u8,
    pub known_machine_status_bits: u64,
}

impl RuidaCompatibilityTarget {
    pub const fn for_usb_serial(mut self) -> Self {
        self.transport = RUIDA_TRANSPORT_USB_SERIAL;
        self.port = 0;
        self
    }

    pub const fn with_magic(mut self, magic: u8) -> Self {
        self.magic = magic;
        self
    }

    pub fn is_usb_serial(&self) -> bool {
        self.transport == RUIDA_TRANSPORT_USB_SERIAL
    }
}

pub const RDC6442S_ETHERNET_TARGET: RuidaCompatibilityTarget = RuidaCompatibilityTarget {
    model: "RDC6442S",
    card_id: RDC6442S_CARD_ID,
    transport: RUIDA_TRANSPORT_ETHERNET_UDP,
    port: RUIDA_UDP_PORT,
    magic: DEFAULT_MAGIC,
    known_machine_status_bits: KNOWN_MACHINE_STATUS_BITS,
};

pub const RDC6442S_USB_TARGET: RuidaCompatibilityTarget = RDC6442S_ETHERNET_TARGET.for_usb_serial();

/// Hardware fingerprints that have a dedicated compatibility row.
pub const KNOWN_RUIDA_TARGETS: &[RuidaCompatibilityTarget] = &[RDC6442S_ETHERNET_TARGET];

pub fn target_for_card_id(card_id: u64) -> Option<RuidaCompatibilityTarget> {
    KNOWN_RUIDA_TARGETS
        .iter()
        .copied()
        .find(|target| target.card_id == card_id)
}

/// Select a dedicated target when one exists, otherwise create an experimental
/// target after the controller has answered both identity and status queries.
///
/// The Ruida choice in the UI is already explicitly experimental. Requiring a
/// hard-coded card ID as well made real controller testing impossible. Unknown
/// status bits are retained for diagnostics and ignored by the generic target;
/// the runtime still requires the established idle, running, moving, and
/// part-end transitions before it reports success.
pub fn target_for_probe(
    card_id: u64,
    mainboard_version: Option<&str>,
    machine_status: Option<u64>,
) -> Option<RuidaCompatibilityTarget> {
    if let Some(target) = target_for_card_id(card_id) {
        return Some(target);
    }
    machine_status?;
    let model = mainboard_version
        .filter(|version| version.to_ascii_uppercase().contains("6445G"))
        .map_or("Ruida (unverified)", |_| "RDC6445G");
    Some(RuidaCompatibilityTarget {
        model,
        card_id,
        transport: RUIDA_TRANSPORT_ETHERNET_UDP,
        port: RUIDA_UDP_PORT,
        magic: DEFAULT_MAGIC,
        known_machine_status_bits: u64::MAX,
    })
}

/// Select a USB serial target only after BOTH card-ID and machine-status
/// readbacks succeed, ensuring non-Ruida FTDI serial devices (such as GRBL
/// boards) are never misidentified as Ruida controllers.
pub fn target_for_usb_probe(
    card_id: u64,
    mainboard_version: Option<&str>,
    machine_status: Option<u64>,
    magic: u8,
) -> Option<RuidaCompatibilityTarget> {
    machine_status?;
    target_for_probe(card_id, mainboard_version, machine_status)
        .map(|target| target.for_usb_serial().with_magic(magic))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_matches_only_evidence_backed_targets() {
        assert_eq!(
            target_for_card_id(RDC6442S_CARD_ID),
            Some(RDC6442S_ETHERNET_TARGET)
        );
        assert_eq!(target_for_card_id(0x1234_5678), None);
    }

    #[test]
    fn probe_accepts_rdc6445g_as_an_experimental_target() {
        let target = target_for_probe(0x1234_5678, Some("RDC6445G-V1.0"), Some(0)).unwrap();
        assert_eq!(target.model, "RDC6445G");
        assert_eq!(target.card_id, 0x1234_5678);
        assert_eq!(target.transport, RUIDA_TRANSPORT_ETHERNET_UDP);
        assert_eq!(target.known_machine_status_bits, u64::MAX);
    }

    #[test]
    fn probe_requires_a_working_status_query_for_unknown_targets() {
        assert_eq!(target_for_probe(0x1234_5678, None, None), None);
    }

    #[test]
    fn usb_probe_requires_machine_status_even_for_known_card_id() {
        assert_eq!(
            target_for_usb_probe(RDC6442S_CARD_ID, Some("RDC6442S"), None, DEFAULT_MAGIC),
            None
        );
        let target =
            target_for_usb_probe(RDC6442S_CARD_ID, Some("RDC6442S"), Some(0), DEFAULT_MAGIC)
                .unwrap();
        assert_eq!(target, RDC6442S_USB_TARGET);
        assert_eq!(target.transport, RUIDA_TRANSPORT_USB_SERIAL);
        assert_eq!(target.port, 0);
        assert!(target.is_usb_serial());
    }

    #[test]
    fn usb_probe_preserves_configured_magic_key() {
        let target = target_for_usb_probe(0x1234_5678, Some("RDC6445G"), Some(0), 0x11).unwrap();
        assert_eq!(target.transport, RUIDA_TRANSPORT_USB_SERIAL);
        assert_eq!(target.model, "RDC6445G");
        assert_eq!(target.magic, 0x11);
    }
}
