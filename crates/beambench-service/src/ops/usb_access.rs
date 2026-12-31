//! Linux lets a program use a USB device only when a system rule allows it.
//! Laser controllers that Beam Bench talks to directly over USB are not
//! covered by any rule a desktop ships with, and USB serial ports belong to a
//! group most people are not in, so the first connection is refused. This
//! installs one rule, after the desktop's own password prompt.

use beambench_galvo::usb_identity::{GalvoUsbBoardHint, KNOWN_GALVO_USB_IDS};
use beambench_lihuiyu::{USB_PRODUCT_ID as LIHUIYU_PRODUCT_ID, USB_VENDOR_ID as LIHUIYU_VENDOR_ID};

use crate::error::{ServiceError, ServiceResult};

/// The error code a connection carries when Linux refused the USB device.
pub const ACCESS_REFUSED_CODE: &str = "usb_access_refused";

/// Read before the desktop's seat rules (73), which act on the tag.
pub const RULE_FILE: &str = "/etc/udev/rules.d/70-beambench-usb.rules";

/// The names Linux gives USB serial ports. Many lasers share one serial chip
/// with other devices, so the rule goes by the port and not by the chip.
const USB_SERIAL_PORTS: [&str; 2] = ["ttyUSB*", "ttyACM*"];

/// Every controller Beam Bench opens directly over USB.
fn usb_ids() -> Vec<(u16, u16)> {
    let mut ids: Vec<(u16, u16)> = KNOWN_GALVO_USB_IDS
        .iter()
        .filter(|(_, _, hint)| *hint != GalvoUsbBoardHint::BslIdentificationOnly)
        .map(|(vendor, product, _)| (*vendor, *product))
        .collect();
    ids.push((LIHUIYU_VENDOR_ID, LIHUIYU_PRODUCT_ID));
    ids
}

/// The rule: the person logged in at this computer may use these controllers
/// and USB serial ports.
pub fn rule_lines() -> Vec<String> {
    let mut lines = vec![
        "# Beam Bench: the person logged in may use these laser controllers over USB.".to_owned(),
    ];
    lines.extend(usb_ids().into_iter().map(|(vendor, product)| {
        format!(
            "SUBSYSTEM==\"usb\", ATTR{{idVendor}}==\"{vendor:04x}\", ATTR{{idProduct}}==\"{product:04x}\", TAG+=\"uaccess\""
        )
    }));
    lines.extend(
        USB_SERIAL_PORTS
            .iter()
            .map(|name| format!("SUBSYSTEM==\"tty\", KERNEL==\"{name}\", TAG+=\"uaccess\"")),
    );
    lines
}

/// What runs as the administrator. Nothing in it comes from outside this file.
fn install_script() -> String {
    let lines: Vec<String> = rule_lines()
        .iter()
        .map(|line| format!("'{line}'"))
        .collect();
    let mut vendors: Vec<u16> = usb_ids().into_iter().map(|(vendor, _)| vendor).collect();
    vendors.sort_unstable();
    vendors.dedup();
    // A controller already plugged in gets the rule now, without replugging.
    let mut apply: Vec<String> = vendors
        .iter()
        .map(|vendor| {
            format!(
                "udevadm trigger --subsystem-match=usb --attr-match=idVendor={vendor:04x} || true"
            )
        })
        .collect();
    apply.extend(USB_SERIAL_PORTS.iter().map(|name| {
        format!("udevadm trigger --subsystem-match=tty --sysname-match=\"{name}\" || true")
    }));
    // The access itself follows a moment later. Wait for it, so that
    // connecting again right away works.
    apply.push("udevadm settle --timeout=5 || true".to_owned());
    format!(
        "set -e\numask 022\nprintf '%s\\n' {} > {RULE_FILE}\nudevadm control --reload-rules\n{}\n",
        lines.join(" "),
        apply.join("\n")
    )
}

/// Install the rule. The desktop asks for the administrator password.
pub fn allow_usb_access() -> ServiceResult<()> {
    if !cfg!(target_os = "linux") {
        return Err(ServiceError::invalid_state(
            "USB access only needs allowing on Linux.",
        ));
    }
    let output = std::process::Command::new("pkexec")
        .arg("/bin/sh")
        .arg("-c")
        .arg(install_script())
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| {
            ServiceError::machine(format!(
                "[usb_access_no_prompt] The password prompt could not be opened: {error}"
            ))
        })?;
    match output.status.code() {
        Some(0) => Ok(()),
        // pkexec: the prompt was dismissed, or the password was refused.
        Some(126) => Err(ServiceError::machine(
            "[usb_access_not_allowed] USB access was not changed.",
        )),
        // pkexec: nothing on this desktop can ask for the password.
        Some(127) => Err(ServiceError::machine(
            "[usb_access_no_prompt] This desktop has nothing to ask for the password with.",
        )),
        _ => Err(ServiceError::machine(format!(
            "Installing the USB rule failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_names_every_direct_usb_controller() {
        let rule = rule_lines().join("\n");
        assert!(!rule.contains("7580"));
        for (vendor, product) in [(0x04b4, 0x1004), (0x9588, 0x9899), (0x1a86, 0x5512)] {
            assert!(
                rule.contains(&format!(
                    "ATTR{{idVendor}}==\"{vendor:04x}\", ATTR{{idProduct}}==\"{product:04x}\", TAG+=\"uaccess\""
                )),
                "{rule}"
            );
        }
        // Lasers that show up as a serial port, such as GRBL machines.
        for name in ["ttyUSB*", "ttyACM*"] {
            assert!(
                rule.contains(&format!(
                    "SUBSYSTEM==\"tty\", KERNEL==\"{name}\", TAG+=\"uaccess\""
                )),
                "{rule}"
            );
            // One that is already plugged in must not need replugging.
            let script = install_script();
            assert!(
                script.contains(&format!(
                    "udevadm trigger --subsystem-match=tty --sysname-match=\"{name}\" || true"
                )),
                "{script}"
            );
        }
        // Access goes to the person at the computer, never to everyone.
        assert!(!rule.contains("MODE") && !rule.contains("0666"), "{rule}");
    }

    #[test]
    fn the_install_script_cannot_be_broken_out_of() {
        // Each rule line is passed inside single quotes.
        for line in rule_lines() {
            assert!(!line.contains('\''), "{line}");
            assert!(!line.contains('\n'), "{line}");
        }
        let script = install_script();
        assert!(script.contains(&format!("> {RULE_FILE}\n")), "{script}");
        assert!(
            script.contains("udevadm control --reload-rules"),
            "{script}"
        );
        // Access is there when it ends, so connecting again right away works.
        assert!(
            script.ends_with("udevadm settle --timeout=5 || true\n"),
            "{script}"
        );
        assert!(RULE_FILE.starts_with("/etc/udev/rules.d/7"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn other_systems_need_no_rule() {
        let error = allow_usb_access().unwrap_err().to_string();
        assert!(error.contains("only needs allowing on Linux"), "{error}");
    }
}
