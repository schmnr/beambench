//! Real serial transport backed by the `serialport` crate.

use crate::error::SerialError;
use crate::telemetry::{record_rx, record_tx};
use crate::transport::SerialTransport;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

/// USB identity used to re-find a port renamed after a replug. VID/PID alone
/// is shared by every board with the same USB chip (CH340 is in most hobby
/// lasers and many 3D printers). A serial number is required to follow a
/// renamed endpoint automatically.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UsbIdentity {
    vid: u16,
    pid: u16,
    serial: Option<String>,
}

#[derive(Debug, Clone)]
struct UsbPort {
    name: String,
    identity: Option<UsbIdentity>,
}

fn usb_ports() -> Option<Vec<UsbPort>> {
    let ports = serialport::port_metadata().ok()?;
    Some(
        ports
            .into_iter()
            .map(|port| {
                let identity = match port.port_type {
                    serialport::SerialPortType::UsbPort(info) => Some(UsbIdentity {
                        vid: info.vid,
                        pid: info.pid,
                        serial: info
                            .serial_number
                            .filter(|serial| !serial.trim().is_empty()),
                    }),
                    _ => None,
                };
                UsbPort {
                    name: port.port_name,
                    identity,
                }
            })
            .collect(),
    )
}

/// Bytes held while waiting for a newline. GRBL lines are under 128 bytes;
/// anything far beyond that is a wrong baud rate or a non-line protocol.
const MAX_LINE_BUFFER_BYTES: usize = 64 * 1024;
const SERIAL_IO_TIMEOUT: Duration = Duration::from_millis(100);
/// How long a working port may accept nothing before a write fails.
const SERIAL_BUSY_PATIENCE: Duration = Duration::from_secs(2);
/// GRBL's reset byte. Emergency Stop has its own retry for a port that does
/// not take it, so this never waits.
const RESET_BYTE: &[u8] = b"\x18";
static BUSY_WAIT_INTERRUPTS: AtomicU64 = AtomicU64::new(0);

/// End every wait for a busy serial port now. Emergency Stop calls this, so it
/// is never stuck behind a job's write.
pub fn interrupt_busy_waits() {
    BUSY_WAIT_INTERRUPTS.fetch_add(1, Ordering::AcqRel);
}

/// Run `attempt` until it reports done, waiting while the port is only busy.
/// `attempt` returns how much progress it made, or `None` once finished.
/// Any other failure, such as an unplugged laser, is returned at once. With no
/// patience, the first refusal ends it, after the port's own timeout.
fn while_busy(
    patience: Duration,
    mut attempt: impl FnMut() -> std::io::Result<Option<usize>>,
) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let interrupts = BUSY_WAIT_INTERRUPTS.load(Ordering::Acquire);
    let mut last_progress = Instant::now();
    loop {
        match attempt() {
            Ok(None) => return Ok(()),
            Ok(Some(0)) => {}
            Ok(Some(_)) => {
                last_progress = Instant::now();
                if BUSY_WAIT_INTERRUPTS.load(Ordering::Acquire) == interrupts {
                    continue;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {}
            Err(error) => return Err(error),
        }
        if last_progress.elapsed() >= patience
            || BUSY_WAIT_INTERRUPTS.load(Ordering::Acquire) != interrupts
        {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "the serial port stayed busy and accepted no data",
            ));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Send every byte once. A full driver buffer ends a write early (Windows
/// reports 0 bytes written), which does not mean the laser is gone.
fn write_all_patiently(
    port: &mut (impl std::io::Write + ?Sized),
    data: &[u8],
    patience: Duration,
) -> std::io::Result<()> {
    let mut rest = data;
    while_busy(patience, || {
        if rest.is_empty() {
            return Ok(None);
        }
        let written = port.write(rest)?;
        rest = &rest[written..];
        Ok(Some(written))
    })
}

/// Real serial transport wrapping a hardware serial port.
pub struct RealSerialTransport {
    port_name: String,
    baud_rate: u32,
    toggle_dtr_on_open: bool,
    private_probe: bool,
    initial_dtr: Option<bool>,
    initial_write_timeout: Option<Duration>,
    /// The port took the last write, so a busy spell is worth waiting out.
    /// False for a new port and after a failed write: probing a silent port,
    /// and commands sent after a stall, must not each wait again.
    accepts_writes: bool,
    usb_identity: Option<UsbIdentity>,
    /// Other ports present at the last successful open. A replacement is
    /// never chosen from these: they belong to other devices.
    known_other_ports: HashSet<String>,
    port: Option<Box<dyn serialport::SerialPort>>,
    line_buffer: Vec<u8>,
    received_bytes: u64,
}

impl RealSerialTransport {
    pub fn new(port_name: &str, baud_rate: u32) -> Self {
        Self::with_dtr(port_name, baud_rate, true)
    }

    /// Open a serial device without toggling DTR.
    ///
    /// Some GRBL-compatible OEM devices, including LaserPecker's published
    /// Lbrn profiles, explicitly disable DTR. These devices are validated
    /// with a fresh status query instead of resetting them to obtain a banner.
    pub fn new_without_dtr(port_name: &str, baud_rate: u32) -> Self {
        Self::with_dtr(port_name, baud_rate, false)
    }

    /// Allow the opening probe extra time until its first write succeeds.
    pub fn with_initial_write_timeout(mut self, timeout: Duration) -> Self {
        self.initial_write_timeout = Some(timeout);
        self
    }

    /// Set the initial port configuration's DTR level without a reset pulse.
    pub fn new_with_initial_dtr(port_name: &str, baud_rate: u32, level: bool) -> Self {
        let mut transport = Self::with_dtr(port_name, baud_rate, false);
        transport.initial_dtr = Some(level);
        transport
    }

    /// Construct a serial transport with an optional explicit DTR override.
    ///
    /// - `None`: follow the caller's default `pulse_reset` policy (`new` vs `new_without_dtr`).
    /// - `Some(true)`: assert DTR on open (`dtr_on_open(true)`), pulsing when `pulse_reset` is true.
    /// - `Some(false)`: force DTR low on open (`dtr_on_open(false)`) and never pulse DTR.
    pub fn with_dtr_override(
        port_name: &str,
        baud_rate: u32,
        dtr_override: Option<bool>,
        pulse_reset: bool,
    ) -> Self {
        match dtr_override {
            None => {
                if pulse_reset {
                    Self::new(port_name, baud_rate)
                } else {
                    Self::new_without_dtr(port_name, baud_rate)
                }
            }
            Some(true) => {
                let mut transport = Self::with_dtr(port_name, baud_rate, pulse_reset);
                transport.initial_dtr = Some(true);
                transport
            }
            Some(false) => Self::new_with_initial_dtr(port_name, baud_rate, false),
        }
    }

    fn with_dtr(port_name: &str, baud_rate: u32, toggle_dtr_on_open: bool) -> Self {
        let mut transport = Self::unopened(port_name, baud_rate, toggle_dtr_on_open, false);
        if let Some(ports) = usb_ports() {
            transport.remember_ports(&ports);
        }
        transport
    }

    /// Onboarding owns the device check. Never follow a renamed endpoint,
    /// pulse DTR, or mix probe bytes into other connections' diagnostics.
    pub fn new_private_probe(port_name: &str, baud_rate: u32) -> Self {
        Self::unopened(port_name, baud_rate, false, true)
    }

    fn unopened(
        port_name: &str,
        baud_rate: u32,
        toggle_dtr_on_open: bool,
        private_probe: bool,
    ) -> Self {
        Self {
            port_name: port_name.to_string(),
            baud_rate,
            toggle_dtr_on_open,
            private_probe,
            initial_dtr: None,
            initial_write_timeout: None,
            accepts_writes: false,
            usb_identity: None,
            known_other_ports: HashSet::new(),
            port: None,
            line_buffer: Vec::new(),
            received_bytes: 0,
        }
    }

    /// Record this port's identity and every other port present now.
    fn remember_ports(&mut self, ports: &[UsbPort]) {
        if let Some(port) = ports.iter().find(|port| port.name == self.port_name) {
            self.usb_identity = port.identity.clone().or(self.usb_identity.take());
        }
        self.known_other_ports = ports
            .iter()
            .filter(|port| port.name != self.port_name)
            .map(|port| port.name.clone())
            .collect();
    }

    fn rediscover_usb_port(&mut self) -> Result<(), SerialError> {
        let Some(ports) = usb_ports() else {
            return Ok(());
        };
        self.rediscover_from_ports(&ports)
    }

    fn rediscover_from_ports(&mut self, ports: &[UsbPort]) -> Result<(), SerialError> {
        if let Some(port) = ports.iter().find(|port| port.name == self.port_name) {
            if self.usb_identity.as_ref().is_some_and(|identity| {
                identity.serial.is_some() && port.identity.as_ref() != Some(identity)
            }) {
                return Err(SerialError::ConnectionFailed(format!(
                    "The USB device on {} changed identity. Select the intended controller before reconnecting.",
                    self.port_name
                )));
            }
            return Ok(());
        }
        let Some(usb_identity) = self.usb_identity.as_ref() else {
            return Ok(());
        };
        let Some(replacement) = replacement_usb_port(
            &self.port_name,
            usb_identity,
            &self.known_other_ports,
            ports,
        ) else {
            return Ok(());
        };
        debug!(old_port = %self.port_name, new_port = %replacement, "USB serial port name changed");
        self.port_name = replacement;
        Ok(())
    }
}

fn port_name_family(port_name: &str) -> &str {
    port_name.trim_end_matches(|character: char| character.is_ascii_digit())
}

/// The renamed port of the same physical device, or None when that cannot be
/// established. Ports that already existed beside ours belong to other
/// devices. A nonempty serial number and exact identity match are required.
fn replacement_usb_port(
    old_port_name: &str,
    usb_identity: &UsbIdentity,
    known_other_ports: &HashSet<String>,
    ports: &[UsbPort],
) -> Option<String> {
    // A new port with the same USB chip is not proof of the same machine.
    usb_identity.serial.as_ref()?;
    let matches = ports
        .iter()
        .filter(|port| !known_other_ports.contains(&port.name))
        .filter(|port| {
            port.identity.as_ref().is_some_and(|identity| {
                identity.vid == usb_identity.vid
                    && identity.pid == usb_identity.pid
                    && identity.serial == usb_identity.serial
            })
        })
        .collect::<Vec<_>>();
    let same_family = matches
        .iter()
        .filter(|port| port_name_family(&port.name) == port_name_family(old_port_name))
        .collect::<Vec<_>>();
    match same_family.as_slice() {
        [port] => Some(port.name.clone()),
        [] if matches.len() == 1 => Some(matches[0].name.clone()),
        _ => None,
    }
}

fn map_open_error_for_platform(
    port_name: &str,
    error: serialport::Error,
    windows: bool,
) -> SerialError {
    let detail = error.to_string();
    let lower_detail = detail.to_lowercase();
    // Both native open paths preserve the operation and numeric code, even
    // when the OS explanation is localized. A later I/O timeout is different.
    if windows
        && (detail.starts_with("CreateFileW failed:")
            || detail.starts_with("CreateFileW (COM device interface) failed:"))
        && detail.ends_with(" (Windows error 121)")
    {
        return SerialError::OpenTimeout {
            port_name: port_name.to_owned(),
            detail,
        };
    }
    if windows && matches!(error.kind(), serialport::ErrorKind::NoDevice) {
        // serialport maps ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, and
        // ERROR_PATH_NOT_FOUND to NoDevice on Windows, then localizes the
        // description. Do not inspect translated text. A single unavailable
        // message accurately covers both port contention and disconnection.
        return SerialError::PortUnavailable {
            port_name: port_name.to_string(),
            detail: detail.trim_end().trim_end_matches('.').to_string(),
        };
    }
    if windows && detail.ends_with(" (Windows error 31)") {
        // ERROR_GEN_FAILURE from the vendored serial layer. Match its numeric
        // suffix, never the description Windows translates.
        return SerialError::DeviceNotFunctioning {
            port_name: port_name.to_string(),
            detail,
        };
    }
    let is_access_denied = matches!(
        error.kind(),
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied)
    ) || lower_detail.contains("access is denied")
        || lower_detail.contains("permission denied");

    if is_access_denied {
        // OS detail often ends in its own period ("Access is denied.");
        // trim it so the appended guidance sentence doesn't double up.
        let detail = detail.trim_end().trim_end_matches('.').to_string();
        return SerialError::AccessDenied {
            port_name: port_name.to_string(),
            detail,
        };
    }

    SerialError::ConnectionFailed(detail)
}

/// The names Linux gives USB serial ports. The rule that allows USB access
/// covers these and no other serial port.
pub fn is_linux_usb_serial_port(port_name: &str) -> bool {
    ["/dev/ttyUSB", "/dev/ttyACM"]
        .iter()
        .any(|prefix| port_name.starts_with(prefix))
        // Links by name or socket. A built-in serial port can have one too.
        || (port_name.starts_with("/dev/serial/") && port_name.contains("usb"))
}

fn refused_by_linux(error: SerialError, linux: bool) -> SerialError {
    match error {
        SerialError::AccessDenied { port_name, detail }
            if linux && is_linux_usb_serial_port(&port_name) =>
        {
            SerialError::UsbAccessRefused { port_name, detail }
        }
        other => other,
    }
}

fn map_open_error(port_name: &str, error: serialport::Error) -> SerialError {
    refused_by_linux(
        map_open_error_for_platform(port_name, error, cfg!(windows)),
        cfg!(target_os = "linux"),
    )
}

impl RealSerialTransport {
    fn busy_patience(&self) -> Duration {
        if self.accepts_writes && !self.private_probe {
            SERIAL_BUSY_PATIENCE
        } else {
            Duration::ZERO
        }
    }

    /// Next complete line. Bytes are decoded per complete line, so a
    /// multi-byte character split across two reads stays intact.
    fn take_buffered_line(&mut self) -> Option<String> {
        let newline = self.line_buffer.iter().position(|byte| *byte == b'\n')?;
        let mut line: Vec<u8> = self.line_buffer.drain(..=newline).collect();
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Some(match String::from_utf8(line) {
            Ok(line) => line,
            Err(error) => {
                warn!("Non-UTF8 data received, using lossy conversion");
                String::from_utf8_lossy(error.as_bytes()).into_owned()
            }
        })
    }
}

impl SerialTransport for RealSerialTransport {
    fn open(&mut self) -> Result<(), SerialError> {
        if self.port.is_some() {
            return Err(SerialError::AlreadyOpen);
        }

        if !self.private_probe {
            debug!(port = %self.port_name, baud = self.baud_rate, "Opening serial port");
            self.rediscover_usb_port()?;
        }

        let mut builder = serialport::new(&self.port_name, self.baud_rate)
            .timeout(self.initial_write_timeout.unwrap_or(SERIAL_IO_TIMEOUT));
        if let Some(level) = self.initial_dtr {
            builder = builder.dtr_on_open(level);
        }
        let port = builder
            .open()
            .map_err(|e| map_open_error(&self.port_name, e))?;

        self.port = Some(port);
        self.accepts_writes = false;
        self.line_buffer.clear();
        if !self.private_probe
            && let Some(ports) = usb_ports()
        {
            self.remember_ports(&ports);
        }

        // Drain any stale data sitting in the OS receive buffer from a
        // previous session *before* the DTR reset so we don't accidentally
        // consume the GRBL banner that arrives after the reset.
        if let Ok(stale) = self.read_available()
            && !stale.is_empty()
        {
            debug!("Drained {} stale bytes before DTR reset", stale.len());
        }

        self.received_bytes = 0;

        if self.toggle_dtr_on_open {
            // Toggle DTR to reset Arduino-based GRBL controllers.
            // Pull DTR low then high — the falling edge triggers an MCU reset,
            // causing the bootloader to run and GRBL to emit its startup banner.
            if let Err(e) = self.set_dtr(false) {
                debug!("DTR toggle (low) failed, continuing: {e}");
            }
            std::thread::sleep(Duration::from_millis(50));
            if let Err(e) = self.set_dtr(true) {
                debug!("DTR toggle (high) failed, continuing: {e}");
            }
        }

        Ok(())
    }

    fn close(&mut self) -> Result<(), SerialError> {
        if self.port.is_none() {
            return Err(SerialError::NotOpen);
        }
        if !self.private_probe {
            debug!(port = %self.port_name, "Closing serial port");
        }
        self.port = None;
        self.line_buffer.clear();
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.port.is_some()
    }

    fn write_bytes(&mut self, data: &[u8]) -> Result<usize, SerialError> {
        let patience = if data == RESET_BYTE {
            Duration::ZERO
        } else {
            self.busy_patience()
        };
        let port = self.port.as_mut().ok_or(SerialError::NotOpen)?;
        let written = write_all_patiently(port.as_mut(), data, patience);
        self.accepts_writes = written.is_ok();
        written.map_err(|e| SerialError::WriteFailed(e.to_string()))?;
        if !self.private_probe {
            record_tx(data);
        }
        if self.initial_write_timeout.is_some() {
            port.set_timeout(SERIAL_IO_TIMEOUT).map_err(|error| {
                SerialError::IoError(std::io::Error::other(format!(
                    "could not restore the serial timeout on {}: {error}",
                    self.port_name
                )))
            })?;
            self.initial_write_timeout = None;
        }
        Ok(data.len())
    }

    fn write_line(&mut self, line: &str) -> Result<(), SerialError> {
        let data = format!("{}\n", line);
        self.write_bytes(data.as_bytes())?;
        self.flush()?;
        Ok(())
    }

    fn read_available(&mut self) -> Result<Vec<u8>, SerialError> {
        let port = self.port.as_mut().ok_or(SerialError::NotOpen)?;
        // A failed buffer query is not the same as an empty buffer. Windows
        // CH340 handles commonly surface a removed, reset, or invalidated
        // device here. Preserve that failure so the service can recheck the
        // connection and clear a stale "connected" session.
        let bytes_available = port.bytes_to_read().map_err(|error| {
            SerialError::IoError(std::io::Error::other(format!(
                "could not query {} input buffer: {error}",
                self.port_name
            )))
        })? as usize;
        if bytes_available == 0 {
            return Ok(Vec::new());
        }
        let mut buf = vec![0u8; bytes_available];
        match port.read(&mut buf) {
            Ok(n) => {
                self.received_bytes = self.received_bytes.saturating_add(n as u64);
                buf.truncate(n);
                if !self.private_probe {
                    record_rx(&buf);
                }
                Ok(buf)
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(Vec::new()),
            Err(e) => Err(SerialError::IoError(e)),
        }
    }

    fn received_byte_count(&self) -> Option<u64> {
        Some(self.received_bytes)
    }

    fn read_line(&mut self) -> Result<Option<String>, SerialError> {
        // Hand out a line that already arrived before reading again: a read
        // error must not hide replies received earlier (an error code, an
        // alarm, or the banner that confirms an Emergency Stop).
        if let Some(line) = self.take_buffered_line() {
            return Ok(Some(line));
        }
        let new_bytes = self.read_available()?;
        self.line_buffer.extend_from_slice(&new_bytes);
        if let Some(line) = self.take_buffered_line() {
            return Ok(Some(line));
        }
        if self.line_buffer.len() > MAX_LINE_BUFFER_BYTES {
            let held = self.line_buffer.len();
            self.line_buffer.clear();
            return Err(SerialError::IoError(std::io::Error::other(format!(
                "{} sent {held} bytes without a line ending; check the baud rate",
                self.port_name
            ))));
        }
        Ok(None)
    }

    fn flush(&mut self) -> Result<(), SerialError> {
        let patience = self.busy_patience();
        let port = self.port.as_mut().ok_or(SerialError::NotOpen)?;
        let flushed = while_busy(patience, || port.flush().map(|()| None));
        self.accepts_writes = flushed.is_ok();
        flushed.map_err(|e| SerialError::WriteFailed(e.to_string()))
    }

    fn set_dtr(&mut self, level: bool) -> Result<(), SerialError> {
        let port = self.port.as_mut().ok_or(SerialError::NotOpen)?;
        port.write_data_terminal_ready(level)
            .map_err(|e| SerialError::WriteFailed(e.to_string()))
    }

    fn port_name(&self) -> &str {
        &self.port_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::{SERIAL_TRAFFIC_TEST_LOCK, recent_serial_traffic, reset_serial_traffic};

    fn usb_port(port_name: &str, vid: u16, pid: u16) -> UsbPort {
        usb_port_with_serial(port_name, vid, pid, None)
    }

    fn usb_port_with_serial(port_name: &str, vid: u16, pid: u16, serial: Option<&str>) -> UsbPort {
        UsbPort {
            name: port_name.to_string(),
            identity: Some(UsbIdentity {
                vid,
                pid,
                serial: serial.map(str::to_string),
            }),
        }
    }

    fn ch340(serial: Option<&str>) -> UsbIdentity {
        UsbIdentity {
            vid: 0x1a86,
            pid: 0x7523,
            serial: serial.map(str::to_string),
        }
    }

    #[test]
    fn with_dtr_override_maps_auto_assert_and_off_policies() {
        let auto_pulse = RealSerialTransport::with_dtr_override("COM3", 115_200, None, true);
        assert!(auto_pulse.toggle_dtr_on_open);
        assert_eq!(auto_pulse.initial_dtr, None);

        let auto_no_pulse = RealSerialTransport::with_dtr_override("COM3", 115_200, None, false);
        assert!(!auto_no_pulse.toggle_dtr_on_open);
        assert_eq!(auto_no_pulse.initial_dtr, None);

        let assert_pulse =
            RealSerialTransport::with_dtr_override("COM3", 115_200, Some(true), true);
        assert!(assert_pulse.toggle_dtr_on_open);
        assert_eq!(assert_pulse.initial_dtr, Some(true));

        let assert_no_pulse =
            RealSerialTransport::with_dtr_override("COM3", 115_200, Some(true), false);
        assert!(!assert_no_pulse.toggle_dtr_on_open);
        assert_eq!(assert_no_pulse.initial_dtr, Some(true));

        let off_even_when_pulse_requested =
            RealSerialTransport::with_dtr_override("COM3", 115_200, Some(false), true);
        assert!(!off_even_when_pulse_requested.toggle_dtr_on_open);
        assert_eq!(off_even_when_pulse_requested.initial_dtr, Some(false));

        let off_no_pulse =
            RealSerialTransport::with_dtr_override("COM3", 115_200, Some(false), false);
        assert!(!off_no_pulse.toggle_dtr_on_open);
        assert_eq!(off_no_pulse.initial_dtr, Some(false));
    }

    #[cfg(unix)]
    #[test]
    fn private_probe_preserves_unrelated_diagnostics_and_leaves_no_bytes() {
        use serialport::SerialPort;
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        reset_serial_traffic();
        record_rx(b"previous connection");
        let before = recent_serial_traffic();
        let (mut peer, slave) = serialport::TTYPort::pair().unwrap();
        let name = slave.name().unwrap();
        drop(slave);
        let baud = if cfg!(target_os = "macos") {
            0
        } else {
            115_200
        };
        let mut transport = RealSerialTransport::new_private_probe(&name, baud);
        transport.open().unwrap();
        transport.write_bytes(b"?").unwrap();
        let reply = b"private reply";
        peer.write_all(reply).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let mut received = Vec::new();
        while received.len() < reply.len() && std::time::Instant::now() < deadline {
            received.extend(transport.read_available().unwrap());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(received, reply);
        assert_eq!(recent_serial_traffic(), before);
        transport.close().unwrap();
        assert_eq!(recent_serial_traffic(), before);
    }

    /// Takes a few bytes at a time, with `busy` refusals before each success.
    struct BusyPort {
        busy: usize,
        refusals_left: usize,
        zero_length: bool,
        received: Vec<u8>,
    }

    impl Write for BusyPort {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.refusals_left > 0 {
                self.refusals_left -= 1;
                return if self.zero_length {
                    Ok(0)
                } else {
                    Err(std::io::ErrorKind::TimedOut.into())
                };
            }
            self.refusals_left = self.busy;
            let count = data.len().min(3);
            self.received.extend_from_slice(&data[..count]);
            Ok(count)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_busy_port_receives_every_byte_once() {
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        for zero_length in [true, false] {
            let mut port = BusyPort {
                busy: 4,
                refusals_left: 4,
                zero_length,
                received: Vec::new(),
            };
            write_all_patiently(&mut port, b"G1X190Y191.8S100\n", Duration::from_secs(5)).unwrap();
            assert_eq!(port.received, b"G1X190Y191.8S100\n");
        }
    }

    #[test]
    fn a_port_that_stays_busy_fails_and_an_unplugged_one_fails_at_once() {
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        let mut stuck = BusyPort {
            busy: 0,
            refusals_left: usize::MAX,
            zero_length: true,
            received: Vec::new(),
        };
        let error = write_all_patiently(&mut stuck, b"?", Duration::from_millis(20)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);

        let mut attempts = 0;
        let error = while_busy(Duration::from_secs(5), || {
            attempts += 1;
            Err(std::io::Error::other("device removed"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "device removed");
        assert_eq!(attempts, 1);

        // A port that has not proved itself gets one try, as before.
        let mut attempts = 0;
        while_busy(Duration::ZERO, || {
            attempts += 1;
            Ok(Some(0))
        })
        .unwrap_err();
        assert_eq!(attempts, 1);
    }

    #[test]
    fn emergency_stop_ends_a_wait_for_a_busy_or_trickling_port() {
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        for progress in [0, 1] {
            let started = Instant::now();
            let mut attempts = 0;
            while_busy(Duration::from_secs(30), || {
                attempts += 1;
                if attempts == 3 {
                    interrupt_busy_waits();
                }
                Ok(Some(progress))
            })
            .unwrap_err();
            assert_eq!(attempts, 3);
            assert!(started.elapsed() < Duration::from_secs(10));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_job_survives_a_port_that_stalls_longer_than_its_timeout() {
        use serialport::SerialPort;
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        let (mut peer, slave) = serialport::TTYPort::pair().unwrap();
        let name = slave.name().unwrap();
        drop(slave);
        // macOS pseudo terminals do not support the custom baud ioctl.
        let baud = if cfg!(target_os = "macos") {
            0
        } else {
            115_200
        };
        let mut transport = RealSerialTransport::new_without_dtr(&name, baud);
        transport.open().unwrap();
        assert_eq!(transport.busy_patience(), Duration::ZERO);

        // Far more than the terminal's buffer holds, sent line by line as a
        // job is, so a write must stall until the reader wakes up.
        let job: Vec<String> = (0..20_000).map(|line| format!("G1X{line}\n")).collect();
        let expected = job.concat().into_bytes();
        peer.set_timeout(Duration::from_secs(5)).unwrap();
        let (start, started) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut first = [0; 1];
            peer.read_exact(&mut first).unwrap();
            started.recv().unwrap();
            std::thread::sleep(SERIAL_IO_TIMEOUT * 5);
            let mut received = vec![0; expected.len()];
            peer.read_exact(&mut received).unwrap();
            assert!(received == expected, "bytes were lost or repeated");
            peer
        });
        transport.write_bytes(b"?").unwrap();
        assert_eq!(transport.busy_patience(), SERIAL_BUSY_PATIENCE);
        start.send(()).unwrap();
        for line in &job {
            transport.write_bytes(line.as_bytes()).unwrap();
        }
        let _peer = reader.join().unwrap();

        // Nothing reads now. The first stall uses the full patience, and the
        // next command gives up quickly so Emergency Stop is not held up.
        let stalled = Instant::now();
        assert!(
            job.iter()
                .any(|line| transport.write_bytes(line.as_bytes()).is_err())
        );
        assert!(stalled.elapsed() >= SERIAL_BUSY_PATIENCE);
        let stalled = Instant::now();
        assert!(transport.write_bytes(b"?").is_err());
        assert!(stalled.elapsed() < SERIAL_BUSY_PATIENCE / 2);

        // Even on a port that looks healthy, a reset does not wait.
        transport.accepts_writes = true;
        let stalled = Instant::now();
        assert!(transport.write_bytes(RESET_BYTE).is_err());
        assert!(stalled.elapsed() < SERIAL_BUSY_PATIENCE / 2);
    }

    #[cfg(unix)]
    #[test]
    fn first_probe_write_restores_the_normal_port_timeout() {
        use serialport::SerialPort;
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        let (mut peer, slave) = serialport::TTYPort::pair().unwrap();
        let name = slave.name().unwrap();
        drop(slave);
        // macOS pseudo terminals do not support the custom baud ioctl.
        let baud = if cfg!(target_os = "macos") {
            0
        } else {
            115_200
        };
        let probe_timeout = Duration::from_secs(1);
        let mut transport = RealSerialTransport::new_without_dtr(&name, baud)
            .with_initial_write_timeout(probe_timeout);
        transport.open().unwrap();
        assert_eq!(transport.port.as_ref().unwrap().timeout(), probe_timeout);
        transport.write_bytes(b"?").unwrap();
        let mut byte = [0];
        peer.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"?");
        assert_eq!(
            transport.port.as_ref().unwrap().timeout(),
            SERIAL_IO_TIMEOUT
        );
    }

    #[test]
    fn never_switches_to_a_device_that_was_already_connected() {
        // The laser on ttyUSB0 drops; a printer with the same CH340 chip was
        // already on ttyUSB1. Reconnect must not pick the printer.
        let known: HashSet<String> = ["/dev/ttyUSB1".to_string()].into();
        let ports = vec![usb_port("/dev/ttyUSB1", 0x1a86, 0x7523)];
        assert_eq!(
            replacement_usb_port("/dev/ttyUSB0", &ch340(None), &known, &ports),
            None
        );
        // Without a serial number, even a newly appearing port is unverified.
        let ports = vec![
            usb_port("/dev/ttyUSB1", 0x1a86, 0x7523),
            usb_port("/dev/ttyUSB2", 0x1a86, 0x7523),
        ];
        assert_eq!(
            replacement_usb_port("/dev/ttyUSB0", &ch340(None), &known, &ports).as_deref(),
            None
        );
    }

    #[test]
    fn reused_port_name_cannot_replace_a_known_serial_number() {
        let mut transport = RealSerialTransport::new_without_dtr("COM3", 115_200);
        transport.usb_identity = Some(ch340(Some("laser-A")));
        let other = vec![usb_port_with_serial(
            "COM3",
            0x1a86,
            0x7523,
            Some("printer-B"),
        )];
        assert!(
            transport
                .rediscover_from_ports(&other)
                .unwrap_err()
                .to_string()
                .contains("changed identity")
        );
        assert_eq!(transport.usb_identity, Some(ch340(Some("laser-A"))));
        let same = vec![usb_port_with_serial(
            "COM3",
            0x1a86,
            0x7523,
            Some("laser-A"),
        )];
        transport.rediscover_from_ports(&same).unwrap();
    }

    #[test]
    fn newly_plugged_same_chip_is_not_a_verified_replacement() {
        let ports = vec![usb_port("COM8", 0x1a86, 0x7523)];
        assert_eq!(
            replacement_usb_port("COM3", &ch340(None), &HashSet::new(), &ports),
            None
        );
    }

    #[test]
    fn a_serial_number_must_match_when_the_device_has_one() {
        let known = HashSet::new();
        let other = vec![usb_port_with_serial("COM5", 0x1a86, 0x7523, Some("B"))];
        assert_eq!(
            replacement_usb_port("COM3", &ch340(Some("A")), &known, &other),
            None
        );
        let same = vec![usb_port_with_serial("COM5", 0x1a86, 0x7523, Some("A"))];
        assert_eq!(
            replacement_usb_port("COM3", &ch340(Some("A")), &known, &same).as_deref(),
            Some("COM5")
        );
    }

    #[test]
    fn buffered_replies_survive_a_later_read_error_and_lines_decode_whole() {
        let mut transport = RealSerialTransport::new_without_dtr("unused", 115_200);
        // "é" is two bytes; a read boundary between them must not corrupt it.
        transport
            .line_buffer
            .extend_from_slice(b"ok\nALARM:1\n[MSG:\xc3");
        // No port is open, so the next read would fail. Lines already
        // received are still delivered first.
        assert_eq!(transport.read_line().unwrap().as_deref(), Some("ok"));
        assert_eq!(transport.read_line().unwrap().as_deref(), Some("ALARM:1"));
        assert!(transport.read_line().is_err());
        transport.line_buffer.extend_from_slice(b"\xa9]\r\n");
        assert_eq!(transport.take_buffered_line().as_deref(), Some("[MSG:é]"));
    }

    #[test]
    fn rediscovers_a_renamed_usb_port_in_the_same_endpoint_family() {
        let ports = vec![
            usb_port_with_serial("/dev/cu.usbserial-110", 0x1a86, 0x7523, Some("laser-A")),
            usb_port_with_serial("/dev/tty.usbserial-110", 0x1a86, 0x7523, Some("laser-A")),
        ];

        let replacement = replacement_usb_port(
            "/dev/cu.usbserial-10",
            &ch340(Some("laser-A")),
            &HashSet::new(),
            &ports,
        );

        assert_eq!(replacement.as_deref(), Some("/dev/cu.usbserial-110"));
    }

    #[test]
    fn refuses_an_ambiguous_usb_port_replacement() {
        let ports = vec![
            usb_port("/dev/ttyUSB1", 0x1a86, 0x7523),
            usb_port("/dev/ttyUSB2", 0x1a86, 0x7523),
        ];

        let replacement =
            replacement_usb_port("/dev/ttyUSB0", &ch340(None), &HashSet::new(), &ports);

        assert_eq!(replacement, None);
    }

    #[test]
    fn failed_open_preserves_previous_serial_traffic() {
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        reset_serial_traffic();
        record_tx(b"emergency-stop-evidence");
        let mut transport = RealSerialTransport::new("beambench-missing-serial-port", 115_200);

        assert!(transport.open().is_err());

        let traffic = recent_serial_traffic();
        assert!(traffic.tx_ascii.contains("emergency-stop-evidence"));
    }

    // scripts/test-macos-serial-open.py also runs this with a simulated driver
    // that returns a stale non-POSIX speed and rejects reapplying it.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reopens_virtual_serial_port_and_exchanges_bytes() {
        use serialport::SerialPort;

        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        let (mut master, slave) = serialport::TTYPort::pair().unwrap();
        let port_name = slave.name().unwrap();
        drop(slave);
        // Pseudo terminals do not implement IOSSIOSPEED. Zero skips only that
        // ioctl; the real open/configuration and byte transport still run.
        let mut transport = RealSerialTransport::new_without_dtr(&port_name, 0);
        transport.open().unwrap();

        master.write_all(b"<Idle|MPos:1,2,0>\n").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let mut received = Vec::new();
        while !received.ends_with(b"\n") && std::time::Instant::now() < deadline {
            received.extend(transport.read_available().unwrap());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(received, b"<Idle|MPos:1,2,0>\n");
        assert_eq!(transport.received_byte_count(), Some(received.len() as u64));
        // A partial reply is still traffic, even before a newline arrives.
        master.write_all(b"ok").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while transport.received_byte_count().unwrap() < received.len() as u64 + 2
            && std::time::Instant::now() < deadline
        {
            assert_eq!(transport.read_line().unwrap(), None);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            transport.received_byte_count(),
            Some(received.len() as u64 + 2)
        );
        // On macOS tcdrain waits for the pseudo-terminal peer to consume data.
        // Read concurrently with write_line's flush, as a real controller does.
        let reader = std::thread::spawn(move || {
            let mut response = [0; 2];
            master.read_exact(&mut response).unwrap();
            (master, response)
        });
        transport.write_line("?").unwrap();
        let (_master, response) = reader.join().unwrap();
        assert_eq!(&response, b"?\n");
        transport.close().unwrap();
    }

    #[test]
    fn localized_windows_no_device_error_gets_actionable_message() {
        let error = serialport::Error::new(serialport::ErrorKind::NoDevice, "Accès refusé.");

        let mapped = map_open_error_for_platform("COM7", error, true);

        assert!(matches!(
            mapped,
            SerialError::PortUnavailable { ref port_name, .. } if port_name == "COM7"
        ));
        let message = mapped.to_string();
        assert!(message.contains("[serial_port_unavailable]"));
        assert!(message.contains("Could not open COM7"));
        assert!(message.contains("another application"));
        assert!(message.contains("controller may have been disconnected"));
        assert!(
            !message.contains(".."),
            "OS detail's trailing period must be trimmed: {message}"
        );
    }

    #[test]
    fn portuguese_windows_access_denied_preserves_os_detail_and_port_guidance() {
        let error = serialport::Error::new(serialport::ErrorKind::NoDevice, "Acesso negado.");
        let message = map_open_error_for_platform("COM3", error, true).to_string();
        assert!(message.contains("[serial_port_unavailable]"));
        assert!(message.contains("COM3: Acesso negado."));
        assert!(message.contains("another application"));
        assert!(!message.contains("dialout"));
    }

    #[test]
    fn windows_open_timeout_matches_the_native_step_and_code_in_any_language() {
        for (detail, windows, timeout) in [
            (
                "CreateFileW failed: Zeitüberschreitung. (Windows error 121)",
                true,
                true,
            ),
            (
                "CreateFileW failed: Timeout (Windows error 1210)",
                true,
                false,
            ),
            (
                "CreateFileW (COM device interface) failed: Timeout (Windows error 121)",
                true,
                true,
            ),
            ("ReadFile failed: Timeout (Windows error 121)", true, false),
            (
                "CreateFileW failed: Timeout (Windows error 121)",
                false,
                false,
            ),
        ] {
            let error = serialport::Error::new(
                serialport::ErrorKind::Io(std::io::ErrorKind::Other),
                detail,
            );
            let mapped = map_open_error_for_platform("COM8", error, windows);
            assert_eq!(matches!(mapped, SerialError::OpenTimeout { .. }), timeout);
            assert!(mapped.to_string().contains(detail));
        }
    }

    #[test]
    fn windows_device_failure_gets_driver_guidance_and_keeps_the_native_step() {
        // Feedback report 98: the failing call and numeric code come from the
        // vendored serial layer; the description is in the user's language.
        for detail in [
            "SetCommState failed: Um dispositivo conectado ao sistema não está funcionando. (Windows error 31)",
            "GetCommState failed: Μια συσκευή που είναι συνδεδεμένη με το σύστημα δεν λειτουργεί. (Windows error 31)",
            "SetCommState (CH340 initialization at 9600 baud) failed: A device attached to the system is not functioning. (Windows error 31)",
        ] {
            let error = serialport::Error::new(
                serialport::ErrorKind::Io(std::io::ErrorKind::Other),
                detail,
            );

            let mapped = map_open_error_for_platform("COM4", error, true);

            assert!(matches!(
                mapped,
                SerialError::DeviceNotFunctioning { ref port_name, .. } if port_name == "COM4"
            ));
            let message = mapped.to_string();
            assert!(message.starts_with(&format!(
                "[serial_device_not_functioning] Could not start COM4: {detail}. "
            )));
            assert!(message.contains("reinstall the laser's USB serial driver"));
            assert!(!message.contains("another application"));
        }
    }

    #[test]
    fn other_windows_configuration_errors_and_other_platforms_keep_the_raw_detail() {
        for (detail, windows) in [
            (
                "SetCommState failed: O parâmetro está incorreto. (Windows error 87)",
                true,
            ),
            (
                "SetCommState failed: Device failure (Windows error 310)",
                true,
            ),
            ("Device failure (Windows error 31)", false),
        ] {
            let error = serialport::Error::new(
                serialport::ErrorKind::Io(std::io::ErrorKind::Other),
                detail,
            );
            let mapped = map_open_error_for_platform("COM4", error, windows);
            assert!(matches!(mapped, SerialError::ConnectionFailed(_)));
            assert_eq!(mapped.to_string(), format!("connection failed: {detail}"));
        }
    }

    #[test]
    fn permission_denied_open_error_gets_actionable_message() {
        let error = serialport::Error::new(
            serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied),
            "Permission denied",
        );

        let mapped = map_open_error_for_platform("/dev/ttyUSB0", error, false);

        assert!(matches!(mapped, SerialError::AccessDenied { .. }));
        let message = mapped.to_string();
        assert!(message.contains("access denied opening /dev/ttyUSB0"));
        if cfg!(windows) {
            assert!(message.contains("Another application may already be using this serial port"));
        } else {
            assert!(message.contains("add your user to the dialout group"));
        }
    }

    #[test]
    fn linux_refusing_a_usb_serial_port_can_be_allowed_from_the_app() {
        let refused = |port: &str, linux: bool| {
            let error = serialport::Error::new(
                serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied),
                "Permission denied",
            );
            refused_by_linux(map_open_error_for_platform(port, error, false), linux).to_string()
        };
        for port in [
            "/dev/ttyUSB0",
            "/dev/ttyACM1",
            "/dev/serial/by-id/usb-1a86",
            "/dev/serial/by-path/pci-0000:00:14.0-usb-0:2:1.0-port0",
        ] {
            let message = refused(port, true);
            assert!(message.starts_with("[usb_access_refused] "), "{message}");
            // A computer without a desktop still needs the manual way.
            assert!(message.contains(&format!("access denied opening {port}")));
            assert!(message.contains("Add your user to the dialout group"));
        }
        // The rule covers USB ports on Linux and nothing else.
        for port in ["/dev/ttyS0", "/dev/serial/by-path/pci-0000:00:16.3"] {
            assert!(!refused(port, true).contains("usb_access_refused"));
        }
        assert!(!refused("/dev/cu.usbserial-1", false).contains("usb_access_refused"));
        let other = refused_by_linux(SerialError::ConnectionFailed("busy".into()), true);
        assert_eq!(other.to_string(), "connection failed: busy");
    }

    #[test]
    fn unrelated_open_error_preserves_raw_detail() {
        let error = serialport::Error::new(serialport::ErrorKind::NoDevice, "No such file");

        let mapped = map_open_error_for_platform("/dev/ttyUSB8", error, false);

        assert!(matches!(mapped, SerialError::ConnectionFailed(_)));
        assert_eq!(mapped.to_string(), "connection failed: No such file");
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_real_pty_contention_disconnect_and_reopen() {
        use serialport::SerialPort;
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        let (mut master, slave) = serialport::TTYPort::pair().unwrap();
        let name = slave.name().unwrap();
        drop(slave);
        let mut first = RealSerialTransport::new_without_dtr(&name, 115_200);
        first.open().unwrap();
        let mut second = RealSerialTransport::new_without_dtr(&name, 115_200);
        assert!(
            second.open().is_err(),
            "a second opener must not steal an exclusive port"
        );
        assert!(!second.is_open());
        first.write_bytes(b"?\n").unwrap();
        let mut query = [0; 2];
        master.read_exact(&mut query).unwrap();
        assert_eq!(&query, b"?\n");
        master.write_all(b"<Idle|MPos:1,2,0>\n").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let line = loop {
            if let Some(line) = first.read_line().unwrap() {
                break line;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "status reply timed out"
            );
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(line, "<Idle|MPos:1,2,0>");
        first.close().unwrap();
        second.open().unwrap();
        master.write_all(b"incomplete-old-session").unwrap();
        // Observe a partial line, then ensure close/open clears it.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while second.line_buffer.is_empty() {
            assert_eq!(second.read_line().unwrap(), None);
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        second.close().unwrap();
        second.open().unwrap();
        assert!(second.line_buffer.is_empty());
        drop(master);
        assert!(
            second.read_available().is_err(),
            "a removed PTY must not look idle"
        );
        assert!(matches!(
            second.write_bytes(b"?"),
            Err(SerialError::WriteFailed(_))
        ));
        second.close().unwrap();
        assert!(second.open().is_err());
        assert!(!second.is_open());
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn native_access_denied_is_actionable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("denied-device");
        std::fs::write(&path, b"").unwrap();
        let path = path.canonicalize().unwrap();
        let original = std::fs::metadata(&path).unwrap().permissions();
        let mut denied = original.clone();
        #[cfg(windows)]
        denied.set_readonly(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            assert_ne!(
                std::fs::metadata(&path).unwrap().uid(),
                0,
                "run native serial tests as an unprivileged user"
            );
            denied.set_mode(0);
        }
        std::fs::set_permissions(&path, denied).unwrap();
        let mut transport = RealSerialTransport::new_without_dtr(path.to_str().unwrap(), 115_200);
        let result = transport.open();
        std::fs::set_permissions(&path, original).unwrap();
        let error = result.unwrap_err();
        if cfg!(windows) {
            assert!(
                matches!(error, SerialError::PortUnavailable { .. }),
                "{error}"
            );
        } else {
            assert!(matches!(error, SerialError::AccessDenied { .. }), "{error}");
        }
        assert!(!transport.is_open());
    }

    #[cfg(windows)]
    #[test]
    fn windows_native_invalid_device_and_failed_handle_io() {
        use std::os::windows::io::{FromRawHandle, IntoRawHandle};
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().canonicalize().unwrap().join("missing-device");
        let mut transport =
            RealSerialTransport::new_without_dtr(missing.to_str().unwrap(), 115_200);
        assert!(matches!(
            transport.open(),
            Err(SerialError::PortUnavailable { .. })
        ));
        let path = dir.path().join("read-only-handle");
        std::fs::write(&path, b"").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        // A real Windows handle that rejects serial ioctls and writes exercises
        // ClearCommError/WriteFile error propagation without inventing OS text
        // or installing a virtual COM driver on the runner.
        let port = unsafe { serialport::COMPort::from_raw_handle(file.into_raw_handle()) };
        transport.port = Some(Box::new(port));
        assert!(transport.read_available().is_err());
        assert!(matches!(
            transport.write_bytes(b"?"),
            Err(SerialError::WriteFailed(_))
        ));
        transport.close().unwrap();
        assert!(!transport.is_open());
    }
}
