//! Read-only USB identity of galvo marking boards for bug reports.
//!
//! The entries reuse the existing diagnostic log shape so the report format
//! does not change. Nothing here opens a device or sends a packet.

use beambench_common::feedback::DiagnosticLogEntry;
use beambench_galvo::usb_identity::GalvoUsbIdentity;

#[cfg(not(test))]
pub(super) use beambench_galvo::usb_identity::list_galvo_usb_identities as current_listing;

pub(super) const LOG_TARGET: &str = "usb_identity";
const MAX_ENTRIES: usize = 8;
/// The report intake accepts at most this many log entries.
const MAX_REPORT_LOG_ENTRIES: usize = 200;

pub(super) fn log_entries(
    listing: &Result<Vec<GalvoUsbIdentity>, String>,
    ts: &str,
) -> Vec<DiagnosticLogEntry> {
    let entry = |level: &str, message: String| DiagnosticLogEntry {
        ts: ts.to_owned(),
        level: level.to_owned(),
        target: LOG_TARGET.to_owned(),
        message,
    };
    match listing {
        Ok(identities) => {
            let mut entries = identities
                .iter()
                .take(MAX_ENTRIES)
                .map(|identity| {
                    entry(
                        "info",
                        format!(
                            "Galvo board USB identity (read only, device not opened): {}",
                            identity.summary_line()
                        ),
                    )
                })
                .collect::<Vec<_>>();
            if identities.len() > MAX_ENTRIES {
                entries.truncate(MAX_ENTRIES - 1);
                entries.push(entry(
                    "info",
                    format!(
                        "{} more galvo board USB identities not shown",
                        identities.len() - (MAX_ENTRIES - 1)
                    ),
                ));
            }
            entries
        }
        Err(error) => vec![entry(
            "warn",
            format!(
                "Galvo board USB identity could not be listed: {}",
                error
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(256)
                    .collect::<String>()
            ),
        )],
    }
}

/// Put the identity entries first so they survive the report's entry limit,
/// dropping the oldest other entries only when a board is actually reported.
pub(super) fn prepend(logs: &mut Vec<DiagnosticLogEntry>, mut entries: Vec<DiagnosticLogEntry>) {
    if entries.is_empty() {
        return;
    }
    let over = (logs.len() + entries.len())
        .saturating_sub(MAX_REPORT_LOG_ENTRIES)
        .min(logs.len());
    logs.drain(..over);
    entries.append(logs);
    *logs = entries;
}

/// The diagnostics panel rebuilds the report once a second while it is open.
/// Attached USB devices change on the order of a replug, so a short cache
/// keeps the operating system query rare.
#[cfg(not(test))]
pub(super) fn cached_listing() -> Result<Vec<GalvoUsbIdentity>, String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type Listing = Result<Vec<GalvoUsbIdentity>, String>;
    static CACHE: Mutex<Option<(Instant, Listing)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if cache
        .as_ref()
        .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(5))
    {
        *cache = Some((Instant::now(), current_listing()));
    }
    cache.as_ref().expect("cache was just filled").1.clone()
}

/// Service tests must not depend on what is plugged into the machine running
/// them, so they never query real USB devices.
#[cfg(test)]
pub(super) fn current_listing() -> Result<Vec<GalvoUsbIdentity>, String> {
    Ok(Vec::new())
}

#[cfg(test)]
pub(super) use current_listing as cached_listing;

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_galvo::usb_identity::{GalvoUsbBoardHint, GalvoUsbInterface};

    fn identity(port: u8) -> GalvoUsbIdentity {
        GalvoUsbIdentity {
            vendor_id: 0x9588,
            product_id: 0x9899,
            usb_version: Some(0x0200),
            device_version: Some(0x0102),
            hint: GalvoUsbBoardHint::JczLmc,
            manufacturer: Some("BJJCZ".to_owned()),
            product: Some("USBLMCV4".to_owned()),
            device_class: 0xff,
            device_subclass: 0,
            device_protocol: 0,
            interfaces: vec![GalvoUsbInterface {
                number: 0,
                class: 0xff,
                subclass: 0,
                protocol: 0,
                name: None,
            }],
            bus_id: "1".to_owned(),
            port_numbers: vec![port],
            driver: None,
        }
    }

    fn other(index: usize) -> DiagnosticLogEntry {
        DiagnosticLogEntry {
            ts: "t".to_owned(),
            level: "warn".to_owned(),
            target: "other".to_owned(),
            message: index.to_string(),
        }
    }

    #[test]
    fn usb_identity_entries_use_the_existing_log_shape() {
        let entries = log_entries(&Ok(vec![identity(3)]), "2026-12-02T00:00:00Z");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].ts, "2026-12-02T00:00:00Z");
        assert_eq!(entries[0].level, "info");
        assert_eq!(entries[0].target, "usb_identity");
        assert!(entries[0].message.starts_with(
            "Galvo board USB identity (read only, device not opened): 9588:9899 JCZ LMC board;"
        ));
        assert!(entries[0].message.contains("bcdUSB=0200; bcdDevice=0102"));
        assert!(log_entries(&Ok(Vec::new()), "t").is_empty());
    }

    #[test]
    fn usb_identity_listing_failure_is_reported_once() {
        let entries = log_entries(&Err("denied\nby the system".to_owned()), "t");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].level, "warn");
        assert_eq!(
            entries[0].message,
            "Galvo board USB identity could not be listed: deniedby the system"
        );
    }

    #[test]
    fn usb_identity_entries_are_capped() {
        let many = (0..20).map(identity).collect::<Vec<_>>();
        let entries = log_entries(&Ok(many), "t");
        assert_eq!(entries.len(), 8);
        assert_eq!(
            entries[7].message,
            "13 more galvo board USB identities not shown"
        );
    }

    #[test]
    fn identity_entries_go_first_and_respect_the_report_limit() {
        let mut logs = (0..200).map(other).collect::<Vec<_>>();
        prepend(&mut logs, log_entries(&Ok(vec![identity(1)]), "t"));
        assert_eq!(logs.len(), 200);
        assert_eq!(logs[0].target, "usb_identity");
        // The oldest other entry made room; the newest is still last.
        assert_eq!(logs[1].message, "1");
        assert_eq!(logs[199].message, "199");
    }

    #[test]
    fn reports_without_a_galvo_board_are_left_exactly_as_they_were() {
        let mut logs = (0..250).map(other).collect::<Vec<_>>();
        let before = logs.clone();
        prepend(&mut logs, Vec::new());
        assert_eq!(logs, before);
    }
}
