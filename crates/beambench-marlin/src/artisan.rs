//! Snapmaker Artisan USB diagnostics. A report grants no controller capabilities.
use std::time::{Duration, Instant};

use beambench_gcode::LineProtocolEvent;
use beambench_serial::SerialTransport;
use serde::Serialize;

use crate::{MarlinDialect, MarlinIdentityDetector, MarlinIdentityStatus, probe::Replies};

/// Only these values may leave the private probe. Replies include serial
/// numbers, a UUID and sometimes a Bluetooth address.
#[derive(Debug, PartialEq, Serialize)]
pub struct ArtisanStatus {
    pub watts: u8,
    pub safety_state: Option<u32>,
    pub locked: Option<bool>,
    pub emergency_triggered: Option<bool>,
}

/// The caller owns the private serial connection and revalidates the selected
/// USB endpoint before each request. Never fall back to a live Marlin session.
pub fn read_status(
    serial: &mut dyn SerialTransport,
    mut current: impl FnMut() -> bool,
) -> Option<ArtisanStatus> {
    let mut query = |command| {
        if !current() || !serial.read_available().ok()?.is_empty() {
            return None;
        }
        serial.write_line(command).ok()?;
        let start = Instant::now();
        let mut bytes = Vec::new();
        let mut offset = 0;
        let mut replies = Replies::default();
        while start.elapsed() < Duration::from_secs(2) {
            let chunk = serial.read_available().ok()?;
            if chunk.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            if chunk.len() > 16384 - bytes.len() || !chunk.is_ascii() || chunk.contains(&0) {
                return None;
            }
            bytes.extend(chunk);
            while let Some(n) = bytes[offset..].iter().position(|&b| b == b'\n') {
                let line = std::str::from_utf8(&bytes[offset..offset + n]).ok()?.trim();
                offset += n + 1;
                if crate::probe::status_value(line).is_some_and(|v| v != "0") {
                    return None;
                }
                let Some(event) = replies.classify(line) else {
                    continue;
                };
                match event {
                    LineProtocolEvent::Acknowledged { .. } => {
                        if !bytes[offset..].iter().all(u8::is_ascii_whitespace) {
                            return None;
                        }
                        return String::from_utf8(bytes).ok();
                    }
                    LineProtocolEvent::Informational { .. } => {}
                    _ => return None,
                }
            }
        }
        None
    };

    // A newly opened port can still be delivering an earlier response.
    std::thread::sleep(Duration::from_millis(100));
    let firmware = query("M115")?;
    // M115 identifies a candidate only. Its processor is shared with other boards.
    let info = unique(&firmware, "FIRMWARE_NAME:")?;
    if !candidate(info) {
        return None;
    }
    let mut detector = MarlinIdentityDetector::default();
    for line in firmware.lines() {
        detector.observe_line(line.trim());
    }
    let id = detector.identity();
    if id.status != MarlinIdentityStatus::Identified
        || id.dialect != MarlinDialect::Unknown
        || id.machine_type.as_deref() != Some("STM32F407VGT6")
        || id.capabilities.get("EMERGENCY_PARSER") != Some(&false)
    {
        return None;
    }
    let watts = module_watts(&query("M1005")?)?;
    laser_status(watts, &query("M1006")?)
}

/// Reserve the documented processor and axis combination for identification
/// only. It is insufficient evidence for either live Marlin driver.
pub(crate) fn candidate(info: &str) -> bool {
    [
        "MACHINE_TYPE:STM32F407VGT6",
        "PROTOCOL_VERSION:1.0",
        "EXTRUDER_COUNT:2",
        "AXIS_COUNT:5",
    ]
    .iter()
    .all(|field| info.split_ascii_whitespace().any(|v| v == *field))
}

fn fields<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(move |line| line.trim().strip_prefix(key).map(str::trim))
}

fn unique<'a>(text: &'a str, key: &'a str) -> Option<&'a str> {
    let mut values = fields(text, key);
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn module_watts(text: &str) -> Option<u8> {
    if unique(text, "Machine Size:")? != "A400" {
        return None;
    }
    let mut watts = None;
    for module in fields(text, "Module ID:") {
        let (id, details) = module.split_once(',')?;
        let id = u16::from_str_radix(id.strip_prefix("0x")?, 16).ok()?;
        if unique(&details.replace(',', "\n"), "sta:")? != "2" {
            return None;
        }
        let power = match id {
            0x0e => 10,
            0x13 => 20,
            0x14 => 40,
            0x17 => 2,
            // Rotary, purifier, enclosure, dry box, calibrator and A400 peripherals.
            0x06 | 0x07 | 0x10..=0x12 | 0x15 | 0x203..=0x205 => continue,
            _ => return None,
        };
        if watts.is_some() {
            return None;
        }
        watts = Some(power);
    }
    watts
}

fn laser_status(watts: u8, text: &str) -> Option<ArtisanStatus> {
    if unique(text, "Tool Head:")? != "LASER" {
        return None;
    }
    Some(ArtisanStatus {
        watts,
        safety_state: unique(text, "safety state:").and_then(|v| v.parse().ok()),
        locked: match unique(text, "safety_lock:") {
            Some("LOCK") => Some(true),
            Some("UNLOCK") => Some(false),
            _ => None,
        },
        emergency_triggered: match unique(text, "Emergency Stop button:") {
            Some("Open") => Some(false),
            Some("Triggered") => Some(true),
            _ => None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_normal_laser_on_an_a400() {
        for (id, watts) in [("e", 10), ("13", 20), ("14", 40), ("17", 2)] {
            let response = format!(
                "Machine Size: A400\nModule ID: 0x204, sta: 2\nModule ID: 0x{id}, SN: private, sta: 2"
            );
            assert_eq!(module_watts(&response), Some(watts));
            for bad in [
                response.replace("A400", "L"),
                response.replace("sta: 2", "sta: 3"),
                format!("{response}\nMachine Size: A400"),
                format!("{response}\nModule ID: 0x13, sta: 2"),
                format!("{response}\nModule ID: 0xd, sta: 2"),
                format!("{response}\nModule ID: 0xff, sta: 2"),
            ] {
                assert_eq!(module_watts(&bad), None);
            }
        }
    }

    #[test]
    fn missing_or_ambiguous_inputs_stay_unknown() {
        assert!(laser_status(10, "Tool Head: CNC").is_none());
        assert!(laser_status(10, "Tool Head: LASER\nTool Head: 3DP").is_none());
        let status = laser_status(
            2,
            "Tool Head: LASER\nsafety state: 0\nsafety state: 1\nEmergency Stop button: ???",
        )
        .unwrap();
        assert_eq!(
            status,
            ArtisanStatus {
                watts: 2,
                safety_state: None,
                locked: None,
                emergency_triggered: None
            }
        );
    }
}
