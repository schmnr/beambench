use std::{
    collections::VecDeque,
    fmt,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    RuidaCompiledJob, RuidaReferencePoint, RuidaVirtualController,
    protocol::{
        ACK, DEFAULT_MAGIC, ERR, MAX_CONTROLLER_FILENAME_BYTES, MAX_CONTROLLER_FILES,
        MAX_UDP_DATAGRAM_SIZE, MAX_UDP_PAYLOAD_SIZE, MEMORY_CARD_ID, MEMORY_FILE_COUNT,
        MEMORY_MACHINE_STATUS, MEMORY_MAINBOARD_VERSION, MEMORY_POSITION_U, MEMORY_POSITION_X,
        MEMORY_POSITION_Y, MEMORY_POSITION_Z, NAK, RUIDA_UDP_PORT, RuidaCodec,
        RuidaPositionMicrometres, RuidaProtocolError, controller_file_transfer_command, decode_i32,
        decode_u35, delete_document_command, document_name_command, enquiry_command,
        file_transfer_command, is_rotary_writable_address, memory_read_command,
        memory_write_command, normalize_controller_filename, normalize_upload_filename,
        parse_document_name_reply, parse_memory_reply, parse_memory_text_reply,
    },
    settings::{RUIDA_SETTING_ALLOWLIST, RuidaSettingValue, RuidaSettingsError},
    target::{
        RUIDA_TRANSPORT_ETHERNET_UDP, RUIDA_TRANSPORT_USB_SERIAL, RuidaCompatibilityTarget,
        target_for_card_id, target_for_probe, target_for_usb_probe,
    },
};

pub const RUIDA_UDP_REPLY_PORT: u16 = 40_200;
pub const RUIDA_USB_VID: u16 = 0x0403;
pub const RUIDA_USB_PID: u16 = 0x6001;
pub const RUIDA_USB_BAUD_RATE: u32 = 115_200;
pub const RUIDA_USB_WRITE_CHUNK_BYTES: usize = 256;
pub const RUIDA_USB_DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
pub const RUIDA_USB_WINDOWS_DRIVER_GUIDANCE: &str = "No COM port found for Ruida USB. On Windows, RDWorks installs FTDI's D2XX driver, which hides the COM port. Install FTDI's VCP serial driver or connect over Ethernet instead.";

const RUIDA_USB_CTS_POLL_INTERVAL: Duration = Duration::from_millis(5);
const RUIDA_USB_WRITE_SLICE: Duration = Duration::from_millis(50);
const RUIDA_USB_READ_POLL_SLICE: Duration = Duration::from_millis(25);
const MAX_MEMORY_TEXT_REPLY_LEN: usize = 133;
const MAX_DOCUMENT_NAME_REPLY_LEN: usize = 4 + MAX_CONTROLLER_FILENAME_BYTES + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuidaReplyExpectation {
    /// No data reply is expected (UDP still awaits a 1-byte `ACK`).
    None,
    /// Fixed 9-byte numeric memory reply (`DA 01 <addr_hi> <addr_lo> <5 bytes>`).
    MemoryValue(u16),
    /// NUL-terminated text memory reply (`DA 01 <addr_hi> <addr_lo> <ascii...> 00`).
    MemoryText(u16),
    /// NUL-terminated document-name reply (`E8 01 <u14_index> <name...> 00`).
    DocumentName(u16),
}

pub trait RuidaTransport {
    /// Transport tag written into [`RuidaCompatibilityTarget::transport`].
    fn transport_name(&self) -> &'static str;

    /// Magic swizzle key used for read-only probing and session traffic.
    fn preferred_magic(&self) -> u8 {
        DEFAULT_MAGIC
    }

    fn is_usb_serial(&self) -> bool {
        self.transport_name() == RUIDA_TRANSPORT_USB_SERIAL
    }

    /// Optional shared stop flag used by transports (such as USB serial with
    /// hardware RTS/CTS flow control) to abort stalled writes/reads promptly
    /// when Stop is requested.
    fn stop_flag(&self) -> Option<Arc<AtomicBool>> {
        None
    }

    fn request_stop(&self) {
        if let Some(flag) = self.stop_flag() {
            flag.store(true, Ordering::Release);
        }
    }

    fn clear_stop(&self) {
        if let Some(flag) = self.stop_flag() {
            flag.store(false, Ordering::Release);
        }
    }

    fn exchange(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        clear_payload: &[u8],
        expectation: RuidaReplyExpectation,
        send_attempts: &mut usize,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError>;
}

impl RuidaTransport for Box<dyn RuidaTransport + Send> {
    fn transport_name(&self) -> &'static str {
        (**self).transport_name()
    }

    fn preferred_magic(&self) -> u8 {
        (**self).preferred_magic()
    }

    fn stop_flag(&self) -> Option<Arc<AtomicBool>> {
        (**self).stop_flag()
    }

    fn exchange(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        clear_payload: &[u8],
        expectation: RuidaReplyExpectation,
        send_attempts: &mut usize,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError> {
        (**self).exchange(codec, config, clear_payload, expectation, send_attempts)
    }
}

pub trait RuidaDatagramIo {
    fn send(&mut self, datagram: &[u8]) -> io::Result<()>;
    fn receive(&mut self, timeout: Duration) -> io::Result<Vec<u8>>;
    /// Throw away answers that arrived after their question was given up on.
    /// Left in place, each one would be taken for the answer to the next
    /// question, and every later answer would be one behind.
    fn discard_pending(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn exchange_datagram_io<I: RuidaDatagramIo>(
    io: &mut I,
    codec: RuidaCodec,
    config: &RuidaTransferConfig,
    clear_payload: &[u8],
    expectation: RuidaReplyExpectation,
    send_attempts: &mut usize,
) -> Result<Option<Vec<u8>>, RuidaTransferError> {
    let expect_reply = expectation != RuidaReplyExpectation::None;
    let datagram = codec.encode_datagram(clear_payload)?;
    io.discard_pending()?;
    for attempt in 1..=config.max_attempts {
        io.send(&datagram)?;
        *send_attempts += 1;
        let acknowledgement = match io.receive(config.acknowledgement_timeout) {
            Ok(reply) => codec.decode_reply(&reply)?,
            Err(error) if is_timeout(&error) => {
                return Err(RuidaTransferError::AcknowledgementTimeout { attempts: attempt });
            }
            Err(error) => return Err(error.into()),
        };
        match acknowledgement.as_slice() {
            [ACK] => {
                if !expect_reply {
                    return Ok(None);
                }
                let reply = io.receive(config.reply_timeout).map_err(|error| {
                    if is_timeout(&error) {
                        RuidaTransferError::ReplyTimeout
                    } else {
                        error.into()
                    }
                })?;
                return Ok(Some(codec.decode_reply(&reply)?));
            }
            [NAK] => continue,
            [ERR] => return Err(RuidaTransferError::ControllerError),
            _ if expect_reply => return Ok(Some(acknowledgement)),
            _ => return Err(RuidaTransferError::UnexpectedReply(acknowledgement)),
        }
    }
    Err(RuidaTransferError::AcknowledgementTimeout {
        attempts: config.max_attempts,
    })
}

#[derive(Debug)]
pub struct RuidaUdpIo {
    socket: UdpSocket,
    target: SocketAddr,
    magic: u8,
}

impl RuidaUdpIo {
    pub fn for_controller(address: IpAddr) -> io::Result<Self> {
        Self::for_target(SocketAddr::new(address, RUIDA_UDP_PORT))
    }

    pub fn for_target(target: SocketAddr) -> io::Result<Self> {
        let local = match target.ip() {
            IpAddr::V4(_) => SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), RUIDA_UDP_REPLY_PORT),
            IpAddr::V6(_) => SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), RUIDA_UDP_REPLY_PORT),
        };
        Self::bind(target, local)
    }

    pub fn bind(target: SocketAddr, local: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(local)?;
        socket.connect(target)?;
        Ok(Self {
            socket,
            target,
            magic: DEFAULT_MAGIC,
        })
    }

    pub const fn with_magic(mut self, magic: u8) -> Self {
        self.magic = magic;
        self
    }

    pub const fn magic(&self) -> u8 {
        self.magic
    }

    pub const fn target(&self) -> SocketAddr {
        self.target
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

impl RuidaDatagramIo for RuidaUdpIo {
    fn send(&mut self, datagram: &[u8]) -> io::Result<()> {
        let written = self.socket.send(datagram)?;
        if written != datagram.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "Ruida UDP socket reported a partial datagram write",
            ));
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Vec<u8>> {
        self.socket.set_read_timeout(Some(timeout))?;
        let mut buffer = vec![0; MAX_UDP_DATAGRAM_SIZE];
        let length = self.socket.recv(&mut buffer)?;
        buffer.truncate(length);
        Ok(buffer)
    }

    fn discard_pending(&mut self) -> io::Result<()> {
        // Bounded, so a device that never stops sending cannot hold up a Stop.
        const MAX_LATE_DATAGRAMS: usize = 64;
        self.socket.set_nonblocking(true)?;
        let mut buffer = [0; MAX_UDP_DATAGRAM_SIZE];
        for _ in 0..MAX_LATE_DATAGRAMS {
            if self.socket.recv(&mut buffer).is_err() {
                break;
            }
        }
        self.socket.set_nonblocking(false)
    }
}

impl RuidaTransport for RuidaUdpIo {
    fn transport_name(&self) -> &'static str {
        RUIDA_TRANSPORT_ETHERNET_UDP
    }

    fn preferred_magic(&self) -> u8 {
        self.magic
    }

    fn exchange(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        clear_payload: &[u8],
        expectation: RuidaReplyExpectation,
        send_attempts: &mut usize,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError> {
        exchange_datagram_io(
            self,
            codec,
            config,
            clear_payload,
            expectation,
            send_attempts,
        )
    }
}

#[derive(Debug, Clone)]
pub struct RuidaVirtualIo {
    controller: RuidaVirtualController,
    replies: VecDeque<Vec<u8>>,
    drop_next_sends: usize,
    nak_next_sends: usize,
    drop_after_sends: Option<usize>,
    nak_after_sends: Option<usize>,
    late_replies: usize,
    late: Vec<Vec<u8>>,
}

impl Default for RuidaVirtualIo {
    fn default() -> Self {
        Self::rdc6442s()
    }
}

impl RuidaVirtualIo {
    pub fn rdc6442s() -> Self {
        Self::from_controller(RuidaVirtualController::rdc6442s())
    }

    pub fn from_controller(controller: RuidaVirtualController) -> Self {
        Self {
            controller,
            replies: VecDeque::new(),
            drop_next_sends: 0,
            nak_next_sends: 0,
            drop_after_sends: None,
            nak_after_sends: None,
            late_replies: 0,
            late: Vec::new(),
        }
    }

    pub fn controller(&self) -> &RuidaVirtualController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut RuidaVirtualController {
        &mut self.controller
    }

    /// The controller takes the next `count` sends, but its answers arrive
    /// only after the wait for them has timed out.
    pub fn answer_late(&mut self, count: usize) {
        self.late_replies = self.late_replies.saturating_add(count);
    }

    /// Clear every scheduled loss and delay.
    pub fn answer_on_time(&mut self) {
        self.late_replies = 0;
        self.drop_next_sends = 0;
        self.drop_after_sends = None;
    }

    pub fn drop_next_sends(&mut self, count: usize) {
        self.drop_next_sends = self.drop_next_sends.saturating_add(count);
    }

    pub fn nak_next_sends(&mut self, count: usize) {
        self.nak_next_sends = self.nak_next_sends.saturating_add(count);
    }

    /// Drop one send after allowing `count` sends through. Used to exercise a
    /// specific transfer phase without coupling tests to private client calls.
    pub fn drop_send_after(&mut self, count: usize) {
        self.drop_after_sends = Some(count);
    }

    /// Return one NAK after allowing `count` sends through.
    pub fn nak_send_after(&mut self, count: usize) {
        self.nak_after_sends = Some(count);
    }
}

impl RuidaDatagramIo for RuidaVirtualIo {
    fn send(&mut self, datagram: &[u8]) -> io::Result<()> {
        if scheduled_fault_due(&mut self.drop_after_sends) {
            return Ok(());
        }
        if scheduled_fault_due(&mut self.nak_after_sends) {
            self.replies.push_back(
                RuidaCodec::default()
                    .encode_reply(&[NAK])
                    .expect("virtual NAK is encodable"),
            );
            return Ok(());
        }
        if self.drop_next_sends > 0 {
            self.drop_next_sends -= 1;
            return Ok(());
        }
        if self.nak_next_sends > 0 {
            self.nak_next_sends -= 1;
            self.replies.push_back(
                RuidaCodec::default()
                    .encode_reply(&[NAK])
                    .expect("virtual NAK is encodable"),
            );
            return Ok(());
        }
        let response = self.controller.receive_datagram(datagram);
        if self.late_replies > 0 {
            self.late_replies -= 1;
            self.late.extend(response.datagrams);
        } else {
            self.replies.extend(response.datagrams);
        }
        Ok(())
    }

    fn receive(&mut self, _timeout: Duration) -> io::Result<Vec<u8>> {
        self.replies.pop_front().ok_or_else(|| {
            self.replies.extend(self.late.drain(..));
            io::Error::new(
                io::ErrorKind::TimedOut,
                "virtual Ruida controller has no queued reply",
            )
        })
    }

    fn discard_pending(&mut self) -> io::Result<()> {
        self.replies.clear();
        Ok(())
    }
}

impl RuidaTransport for RuidaVirtualIo {
    fn transport_name(&self) -> &'static str {
        RUIDA_TRANSPORT_ETHERNET_UDP
    }

    fn preferred_magic(&self) -> u8 {
        self.controller.target().magic
    }

    fn exchange(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        clear_payload: &[u8],
        expectation: RuidaReplyExpectation,
        send_attempts: &mut usize,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError> {
        exchange_datagram_io(
            self,
            codec,
            config,
            clear_payload,
            expectation,
            send_attempts,
        )
    }
}

/// Low-level serial stream abstraction for Ruida USB FTDI (VCP `0403:6001`)
/// connections.
///
/// Over USB, Ruida controllers present an FTDI serial port acting as a FIFO
/// bridge with hardware RTS/CTS flow control instead of UDP datagrams.
/// USB VCP framing reference: MIT-licensed PiLight
/// `src-tauri/src/session/ruida.rs` (commit `1aed62f`).
pub trait RuidaUsbPort {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
    fn clear_input(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn clear_output(&mut self) -> io::Result<()> {
        Ok(())
    }
    /// Reads the hardware Clear-To-Send (CTS) modem line if supported.
    /// Returning `Err(_)` tells the transport that modem lines are unavailable
    /// so it falls back to bounded single-chunk writes.
    fn read_clear_to_send(&mut self) -> io::Result<bool> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "CTS modem line is not exposed by this Ruida USB port",
        ))
    }
    /// Returns the number of bytes queued in the OS transmit buffer if exposed.
    fn bytes_to_write(&mut self) -> io::Result<u32> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "TX queue depth is not exposed by this Ruida USB port",
        ))
    }
    /// Writes a single bounded chunk (up to `bytes.len()` bytes) with a per-call
    /// timeout. Defaults to [`Self::write_all`].
    fn write_chunk(&mut self, bytes: &[u8], _timeout: Duration) -> io::Result<usize> {
        self.write_all(bytes)?;
        Ok(bytes.len())
    }
}

fn usb_write_aborted() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "Ruida USB write aborted by Stop",
    )
}

fn usb_read_aborted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "Ruida USB read aborted by Stop")
}

fn usb_write_cts_timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "Ruida USB write timed out waiting for CTS",
    )
}

fn flush_usb_port_bounded<P: RuidaUsbPort + ?Sized>(
    port: &mut P,
    stop_requested: &AtomicBool,
    deadline: Instant,
) -> io::Result<()> {
    loop {
        if stop_requested.load(Ordering::Acquire) {
            let _ = port.clear_output();
            return Err(usb_write_aborted());
        }
        let now = Instant::now();
        if now >= deadline {
            let _ = port.clear_output();
            return Err(usb_write_cts_timeout());
        }
        let remaining = deadline.saturating_duration_since(now);
        if matches!(port.read_clear_to_send(), Ok(false)) {
            std::thread::sleep(RUIDA_USB_CTS_POLL_INTERVAL.min(remaining));
            continue;
        }
        match port.bytes_to_write() {
            Ok(0) => return Ok(()),
            Ok(_) => {
                std::thread::sleep(RUIDA_USB_CTS_POLL_INTERVAL.min(remaining));
            }
            Err(_) => return port.flush(),
        }
    }
}

fn write_usb_wire_bytes<P: RuidaUsbPort + ?Sized>(
    port: &mut P,
    stop_requested: &AtomicBool,
    bytes: &[u8],
    write_timeout: Duration,
) -> io::Result<()> {
    let deadline = Instant::now() + write_timeout.max(Duration::from_millis(1));
    for chunk in bytes.chunks(RUIDA_USB_WRITE_CHUNK_BYTES) {
        let mut written = 0;
        while written < chunk.len() {
            if stop_requested.load(Ordering::Acquire) {
                let _ = port.clear_output();
                return Err(usb_write_aborted());
            }
            let now = Instant::now();
            if now >= deadline {
                let _ = port.clear_output();
                return Err(usb_write_cts_timeout());
            }
            let remaining = deadline.saturating_duration_since(now);
            if matches!(port.read_clear_to_send(), Ok(false)) {
                std::thread::sleep(RUIDA_USB_CTS_POLL_INTERVAL.min(remaining));
                continue;
            }
            let slice_timeout = remaining.min(RUIDA_USB_WRITE_SLICE);
            match port.write_chunk(&chunk[written..], slice_timeout) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "Ruida USB serial port wrote zero bytes",
                    ));
                }
                Ok(count) => written += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if is_timeout(&error) => continue,
                Err(error) => return Err(error),
            }
        }
    }
    flush_usb_port_bounded(port, stop_requested, deadline)
}

/// Real FTDI VCP serial port for a Ruida USB controller.
pub struct SerialRuidaUsbPort {
    port: Box<dyn serialport::SerialPort>,
    port_name: String,
    current_timeout: Duration,
    stop_requested: Arc<AtomicBool>,
    write_timeout: Duration,
}

impl fmt::Debug for SerialRuidaUsbPort {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SerialRuidaUsbPort")
            .field("port_name", &self.port_name)
            .field("current_timeout", &self.current_timeout)
            .field("write_timeout", &self.write_timeout)
            .field(
                "stop_requested",
                &self.stop_requested.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl SerialRuidaUsbPort {
    pub fn open(port_name: impl Into<String>) -> io::Result<Self> {
        Self::open_with_baud(port_name, RUIDA_USB_BAUD_RATE)
    }

    pub fn open_with_baud(port_name: impl Into<String>, baud_rate: u32) -> io::Result<Self> {
        let port_name = port_name.into();
        let initial_timeout = Duration::from_millis(250);
        // Hardware RTS/CTS flow control paces writes into the Ruida FTDI FIFO
        // bridge without UDP ACK packets (MIT PiLight session/ruida.rs, 1aed62f).
        let port = serialport::new(&port_name, baud_rate)
            .flow_control(serialport::FlowControl::Hardware)
            .timeout(initial_timeout)
            .open()
            .map_err(io::Error::from)?;
        Ok(Self {
            port,
            port_name,
            current_timeout: initial_timeout,
            stop_requested: Arc::new(AtomicBool::new(false)),
            write_timeout: RUIDA_USB_DEFAULT_WRITE_TIMEOUT,
        })
    }

    pub fn with_stop_flag(mut self, stop_requested: Arc<AtomicBool>) -> Self {
        self.stop_requested = stop_requested;
        self
    }

    pub fn set_stop_flag(&mut self, stop_requested: Arc<AtomicBool>) {
        self.stop_requested = stop_requested;
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop_requested)
    }

    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::Release);
    }

    pub fn clear_stop(&self) {
        self.stop_requested.store(false, Ordering::Release);
    }

    pub fn with_write_timeout(mut self, write_timeout: Duration) -> Self {
        self.write_timeout = write_timeout.max(Duration::from_millis(1));
        self
    }

    pub fn port_name(&self) -> &str {
        &self.port_name
    }

    fn set_effective_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        let effective_timeout = timeout.max(Duration::from_millis(1));
        if self.current_timeout != effective_timeout {
            self.port
                .set_timeout(effective_timeout)
                .map_err(io::Error::from)?;
            self.current_timeout = effective_timeout;
        }
        Ok(())
    }
}

impl RuidaUsbPort for SerialRuidaUsbPort {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let stop_flag = Arc::clone(&self.stop_requested);
        let write_timeout = self.write_timeout;
        write_usb_wire_bytes(self, &stop_flag, bytes, write_timeout)
    }

    fn flush(&mut self) -> io::Result<()> {
        let stop_flag = Arc::clone(&self.stop_requested);
        let deadline = Instant::now() + self.write_timeout.max(Duration::from_millis(1));
        loop {
            if stop_flag.load(Ordering::Acquire) {
                let _ = self.port.clear(serialport::ClearBuffer::Output);
                return Err(usb_write_aborted());
            }
            let now = Instant::now();
            if now >= deadline {
                let _ = self.port.clear(serialport::ClearBuffer::Output);
                return Err(usb_write_cts_timeout());
            }
            let remaining = deadline.saturating_duration_since(now);
            if matches!(self.port.read_clear_to_send(), Ok(false)) {
                std::thread::sleep(RUIDA_USB_CTS_POLL_INTERVAL.min(remaining));
                continue;
            }
            match self.port.bytes_to_write() {
                Ok(0) => return Ok(()),
                Ok(_) => {
                    std::thread::sleep(RUIDA_USB_CTS_POLL_INTERVAL.min(remaining));
                }
                Err(_) => return self.port.flush(),
            }
        }
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.set_effective_timeout(timeout)?;
        self.port.read(buf)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        self.port
            .clear(serialport::ClearBuffer::Input)
            .map_err(io::Error::from)
    }

    fn clear_output(&mut self) -> io::Result<()> {
        self.port
            .clear(serialport::ClearBuffer::Output)
            .map_err(io::Error::from)
    }

    fn read_clear_to_send(&mut self) -> io::Result<bool> {
        self.port.read_clear_to_send().map_err(io::Error::from)
    }

    fn bytes_to_write(&mut self) -> io::Result<u32> {
        self.port.bytes_to_write().map_err(io::Error::from)
    }

    fn write_chunk(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<usize> {
        self.set_effective_timeout(timeout)?;
        self.port.write(bytes)
    }
}

/// Ruida USB FTDI (VCP) transport layered under [`RuidaStorageClient`] and
/// [`crate::RuidaRuntime`].
///
/// Over USB, commands are scrambled with the configured magic key (default
/// `0x88`) and sent directly **without** the 2-byte UDP checksum header and
/// **without** 1-byte UDP `ACK` packets; hardware RTS/CTS flow control paces
/// writes while read queries (`DA 00 ...`, `E8 01 ...`) return raw scrambled
/// stream bytes. Magic keys are never auto-brute-forced over USB because
/// wrong-key bytes can be misinterpreted as motion/action commands.
/// Framing reference: MIT-licensed PiLight `src-tauri/src/session/ruida.rs`
/// (commit `1aed62f`).
#[derive(Debug)]
pub struct RuidaUsbTransport<P> {
    port: P,
    magic: u8,
    stop_requested: Arc<AtomicBool>,
    write_timeout: Option<Duration>,
}

impl RuidaUsbTransport<SerialRuidaUsbPort> {
    pub fn open(port_name: impl Into<String>) -> io::Result<Self> {
        let port = SerialRuidaUsbPort::open(port_name)?;
        let stop_flag = port.stop_flag();
        Ok(Self::new(port).with_stop_flag(stop_flag))
    }

    pub fn open_with_magic(port_name: impl Into<String>, magic: u8) -> io::Result<Self> {
        let port = SerialRuidaUsbPort::open(port_name)?;
        let stop_flag = port.stop_flag();
        Ok(Self::with_magic(port, magic).with_stop_flag(stop_flag))
    }
}

impl<P> RuidaUsbTransport<P> {
    pub fn new(port: P) -> Self {
        Self {
            port,
            magic: DEFAULT_MAGIC,
            stop_requested: Arc::new(AtomicBool::new(false)),
            write_timeout: None,
        }
    }

    pub fn with_magic(port: P, magic: u8) -> Self {
        Self {
            port,
            magic,
            stop_requested: Arc::new(AtomicBool::new(false)),
            write_timeout: None,
        }
    }

    pub fn with_stop_flag(mut self, stop_requested: Arc<AtomicBool>) -> Self {
        self.stop_requested = stop_requested;
        self
    }

    pub fn set_stop_flag(&mut self, stop_requested: Arc<AtomicBool>) {
        self.stop_requested = stop_requested;
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop_requested)
    }

    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::Release);
    }

    pub fn clear_stop(&self) {
        self.stop_requested.store(false, Ordering::Release);
    }

    pub fn with_write_timeout(mut self, timeout: Duration) -> Self {
        self.write_timeout = Some(timeout.max(Duration::from_millis(1)));
        self
    }

    pub fn into_inner(self) -> P {
        self.port
    }

    pub const fn port(&self) -> &P {
        &self.port
    }

    pub fn port_mut(&mut self) -> &mut P {
        &mut self.port
    }

    pub const fn magic(&self) -> u8 {
        self.magic
    }
}

impl<P: RuidaUsbPort> RuidaUsbTransport<P> {
    fn read_clear_byte(
        &mut self,
        codec: RuidaCodec,
        deadline: Instant,
    ) -> Result<u8, RuidaTransferError> {
        let mut buf = [0_u8; 1];
        loop {
            if self.stop_requested.load(Ordering::Acquire) {
                return Err(RuidaTransferError::Io(usb_read_aborted()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(RuidaTransferError::ReplyTimeout);
            }
            let remaining = deadline
                .saturating_duration_since(now)
                .min(RUIDA_USB_READ_POLL_SLICE);
            match self.port.read(&mut buf, remaining) {
                Ok(0) => {
                    return Err(RuidaTransferError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Ruida USB serial port closed while reading reply",
                    )));
                }
                Ok(_) => return Ok(codec.unswizzle_byte(buf[0])),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    if self.stop_requested.load(Ordering::Acquire) {
                        return Err(RuidaTransferError::Io(usb_read_aborted()));
                    }
                    continue;
                }
                Err(error) if is_timeout(&error) => {
                    if self.stop_requested.load(Ordering::Acquire) {
                        return Err(RuidaTransferError::Io(usb_read_aborted()));
                    }
                    if Instant::now() >= deadline {
                        return Err(RuidaTransferError::ReplyTimeout);
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn read_leading_clear_byte(
        &mut self,
        codec: RuidaCodec,
        deadline: Instant,
    ) -> Result<u8, RuidaTransferError> {
        let first = self.read_clear_byte(codec, deadline)?;
        let byte = if first == ACK {
            // Standard USB VCP traffic omits UDP ACK bytes, but allow at most
            // one leading ACK in case a firmware variant emits one before a
            // query reply.
            self.read_clear_byte(codec, deadline)?
        } else {
            first
        };
        if byte == ERR {
            return Err(RuidaTransferError::ControllerError);
        }
        if byte == NAK {
            return Err(RuidaTransferError::UnexpectedReply(vec![NAK]));
        }
        Ok(byte)
    }

    fn read_exact_clear_bytes(
        &mut self,
        codec: RuidaCodec,
        deadline: Instant,
        clear: &mut Vec<u8>,
        count: usize,
    ) -> Result<(), RuidaTransferError> {
        for _ in 0..count {
            clear.push(self.read_clear_byte(codec, deadline)?);
        }
        Ok(())
    }

    fn read_nul_terminated_reply(
        &mut self,
        codec: RuidaCodec,
        deadline: Instant,
        mut clear: Vec<u8>,
        max_len: usize,
    ) -> Result<Vec<u8>, RuidaTransferError> {
        while clear.len() < max_len {
            let byte = self.read_clear_byte(codec, deadline)?;
            clear.push(byte);
            if byte == 0 {
                return Ok(clear);
            }
        }
        Err(RuidaTransferError::UnexpectedReply(clear))
    }

    fn read_reply(
        &mut self,
        codec: RuidaCodec,
        timeout: Duration,
        expectation: RuidaReplyExpectation,
    ) -> Result<Vec<u8>, RuidaTransferError> {
        let deadline = Instant::now() + timeout;
        match expectation {
            RuidaReplyExpectation::None => unreachable!("caller checks expectation"),
            RuidaReplyExpectation::MemoryValue(expected_address) => {
                let first = self.read_leading_clear_byte(codec, deadline)?;
                if first != 0xDA {
                    return Err(RuidaTransferError::UnexpectedReply(vec![first]));
                }
                let mut clear = Vec::with_capacity(9);
                clear.push(first);
                let second = self.read_clear_byte(codec, deadline)?;
                clear.push(second);
                if second != 0x01 {
                    return Err(RuidaTransferError::UnexpectedReply(clear));
                }
                self.read_exact_clear_bytes(codec, deadline, &mut clear, 7)?;
                if clear[2..4] != expected_address.to_be_bytes() {
                    return Err(RuidaTransferError::UnexpectedReply(clear));
                }
                Ok(clear)
            }
            RuidaReplyExpectation::MemoryText(expected_address) => {
                let first = self.read_leading_clear_byte(codec, deadline)?;
                if first != 0xDA {
                    return Err(RuidaTransferError::UnexpectedReply(vec![first]));
                }
                let mut clear = Vec::with_capacity(32);
                clear.push(first);
                self.read_exact_clear_bytes(codec, deadline, &mut clear, 3)?;
                if clear[1] != 0x01 || clear[2..4] != expected_address.to_be_bytes() {
                    return Err(RuidaTransferError::UnexpectedReply(clear));
                }
                self.read_nul_terminated_reply(codec, deadline, clear, MAX_MEMORY_TEXT_REPLY_LEN)
            }
            RuidaReplyExpectation::DocumentName(_expected_index) => {
                let first = self.read_leading_clear_byte(codec, deadline)?;
                if first != 0xE8 {
                    return Err(RuidaTransferError::UnexpectedReply(vec![first]));
                }
                let mut clear = Vec::with_capacity(MAX_DOCUMENT_NAME_REPLY_LEN);
                clear.push(first);
                self.read_exact_clear_bytes(codec, deadline, &mut clear, 3)?;
                if clear[1] != 0x01 {
                    return Err(RuidaTransferError::UnexpectedReply(clear));
                }
                self.read_nul_terminated_reply(codec, deadline, clear, MAX_DOCUMENT_NAME_REPLY_LEN)
            }
        }
    }
}

impl<P: RuidaUsbPort> RuidaTransport for RuidaUsbTransport<P> {
    fn transport_name(&self) -> &'static str {
        RUIDA_TRANSPORT_USB_SERIAL
    }

    fn preferred_magic(&self) -> u8 {
        self.magic
    }

    fn stop_flag(&self) -> Option<Arc<AtomicBool>> {
        Some(Arc::clone(&self.stop_requested))
    }

    fn exchange(
        &mut self,
        codec: RuidaCodec,
        config: &RuidaTransferConfig,
        clear_payload: &[u8],
        expectation: RuidaReplyExpectation,
        send_attempts: &mut usize,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError> {
        if clear_payload.is_empty() {
            return Err(RuidaProtocolError::EmptyPayload.into());
        }
        if self.stop_requested.load(Ordering::Acquire) {
            let _ = self.port.clear_output();
            return Err(RuidaTransferError::Io(usb_write_aborted()));
        }
        // USB VCP sends raw scrambled bytes with no 2-byte UDP checksum header.
        let wire_bytes = codec.swizzle(clear_payload);
        if expectation != RuidaReplyExpectation::None {
            self.port.clear_input()?;
        }
        let write_timeout = self.write_timeout.unwrap_or_else(|| {
            config
                .acknowledgement_timeout
                .max(RUIDA_USB_DEFAULT_WRITE_TIMEOUT)
        });
        write_usb_wire_bytes(
            &mut self.port,
            &self.stop_requested,
            &wire_bytes,
            write_timeout,
        )?;
        *send_attempts += 1;
        if expectation == RuidaReplyExpectation::None {
            return Ok(None);
        }
        let reply = self.read_reply(codec, config.reply_timeout, expectation)?;
        Ok(Some(reply))
    }
}

/// In-memory mock [`RuidaUsbPort`] backed by [`RuidaVirtualController`] for
/// deterministic USB VCP testing across crates.
#[derive(Debug, Clone)]
pub struct RuidaVirtualUsbPort {
    controller: RuidaVirtualController,
    rx_bytes: VecDeque<u8>,
    written_frames: Vec<Vec<u8>>,
    max_read_chunk: usize,
    fail_next_write: Option<io::ErrorKind>,
    fail_next_read: Option<io::ErrorKind>,
    drop_replies: bool,
    eof_on_read: bool,
    cts_ready: Option<Arc<AtomicBool>>,
    output_clear_count: Arc<AtomicUsize>,
    read_sleep_on_empty: bool,
}

impl Default for RuidaVirtualUsbPort {
    fn default() -> Self {
        Self::rdc6442s()
    }
}

impl RuidaVirtualUsbPort {
    pub fn rdc6442s() -> Self {
        Self::from_controller(RuidaVirtualController::for_target(
            crate::RDC6442S_USB_TARGET,
            "RDC6442S",
        ))
    }

    pub fn from_controller(controller: RuidaVirtualController) -> Self {
        Self {
            controller,
            rx_bytes: VecDeque::new(),
            written_frames: Vec::new(),
            max_read_chunk: usize::MAX,
            fail_next_write: None,
            fail_next_read: None,
            drop_replies: false,
            eof_on_read: false,
            cts_ready: None,
            output_clear_count: Arc::new(AtomicUsize::new(0)),
            read_sleep_on_empty: false,
        }
    }

    pub fn with_cts_line(mut self, cts_ready: Arc<AtomicBool>) -> Self {
        self.cts_ready = Some(cts_ready);
        self
    }

    pub fn output_clear_count(&self) -> usize {
        self.output_clear_count.load(Ordering::Acquire)
    }

    pub fn output_clear_counter(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.output_clear_count)
    }

    pub fn set_read_sleep_on_empty(&mut self, read_sleep_on_empty: bool) {
        self.read_sleep_on_empty = read_sleep_on_empty;
    }

    pub fn controller(&self) -> &RuidaVirtualController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut RuidaVirtualController {
        &mut self.controller
    }

    pub fn written_frames(&self) -> &[Vec<u8>] {
        &self.written_frames
    }

    pub fn set_max_read_chunk(&mut self, max_read_chunk: usize) {
        self.max_read_chunk = max_read_chunk.max(1);
    }

    pub fn fail_next_write(&mut self, kind: io::ErrorKind) {
        self.fail_next_write = Some(kind);
    }

    pub fn fail_next_read(&mut self, kind: io::ErrorKind) {
        self.fail_next_read = Some(kind);
    }

    pub fn set_drop_replies(&mut self, drop_replies: bool) {
        self.drop_replies = drop_replies;
    }

    pub fn set_eof_on_read(&mut self, eof_on_read: bool) {
        self.eof_on_read = eof_on_read;
    }
}

impl RuidaUsbPort for RuidaVirtualUsbPort {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        if let Some(kind) = self.fail_next_write.take() {
            return Err(io::Error::new(
                kind,
                "injected virtual Ruida USB write error",
            ));
        }
        self.written_frames.push(bytes.to_vec());
        let response = self.controller.receive_usb_stream(bytes);
        if !self.drop_replies {
            for reply in response.datagrams {
                self.rx_bytes.extend(reply);
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        if let Some(kind) = self.fail_next_read.take() {
            return Err(io::Error::new(
                kind,
                "injected virtual Ruida USB read error",
            ));
        }
        if self.eof_on_read && self.rx_bytes.is_empty() {
            return Ok(0);
        }
        if self.rx_bytes.is_empty() {
            if self.read_sleep_on_empty && !timeout.is_zero() {
                std::thread::sleep(timeout);
            }
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "virtual Ruida USB port has no queued reply bytes",
            ));
        }
        let count = buf.len().min(self.max_read_chunk).min(self.rx_bytes.len());
        for slot in &mut buf[..count] {
            *slot = self.rx_bytes.pop_front().expect("checked length");
        }
        Ok(count)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        self.rx_bytes.clear();
        Ok(())
    }

    fn clear_output(&mut self) -> io::Result<()> {
        self.output_clear_count.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn read_clear_to_send(&mut self) -> io::Result<bool> {
        match &self.cts_ready {
            Some(cts) => Ok(cts.load(Ordering::Acquire)),
            None => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "CTS modem line is not simulated on this virtual Ruida USB port",
            )),
        }
    }
}

fn scheduled_fault_due(remaining: &mut Option<usize>) -> bool {
    let Some(count) = remaining.as_mut() else {
        return false;
    };
    if *count == 0 {
        *remaining = None;
        true
    } else {
        *count -= 1;
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuidaTransferConfig {
    pub acknowledgement_timeout: Duration,
    pub reply_timeout: Duration,
    /// Total sends permitted for a datagram, including the first attempt.
    pub max_attempts: u8,
    pub storage_verification_attempts: u8,
    pub storage_verification_delay: Duration,
}

impl Default for RuidaTransferConfig {
    fn default() -> Self {
        Self {
            acknowledgement_timeout: Duration::from_millis(250),
            reply_timeout: Duration::from_millis(250),
            max_attempts: 4,
            storage_verification_attempts: 4,
            storage_verification_delay: Duration::from_millis(100),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaStoredFile {
    pub index: u16,
    pub name: String,
}

/// Validated metadata extracted from a swizzled `.rd` file before upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedRdFile {
    pub clear_bytes: Vec<u8>,
    pub bounds_micrometres: [i32; 4],
    pub reference_point: RuidaReferencePoint,
}

/// Upper size bound for external `.rd` files uploaded to controller flash.
const MAX_RD_FILE_BYTES: usize = 64 * 1024 * 1024;
const MIN_RD_FILE_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuidaUploadPhase {
    Preparing,
    Transferring,
    Verifying,
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuidaUploadProgress {
    pub phase: RuidaUploadPhase,
    pub bytes_sent: usize,
    pub total_bytes: usize,
    pub packets_acknowledged: usize,
    pub total_packets: usize,
}

/// The protocol's end-of-file marker: every compiled job's clear stream ends
/// with this byte, and the controller leaves its upload state upon
/// receiving it (see the compiler's END_OF_FILE emission).
const UPLOAD_END_OF_FILE: &[u8] = &[0xD7];

/// Resumable upload cursor: tracks the announcement/chunk/verify stage so an
/// upload can be advanced in bounded steps without holding shared locks for
/// the whole file transfer.
#[derive(Debug)]
pub struct RuidaUploadCursor {
    filename: String,
    stage: RuidaUploadStage,
    bytes_sent: usize,
    packets_acknowledged: usize,
    total_packets: usize,
    attempts_before: usize,
}

impl RuidaUploadCursor {
    pub const fn packets_acknowledged(&self) -> usize {
        self.packets_acknowledged
    }

    pub const fn total_packets(&self) -> usize {
        self.total_packets
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuidaUploadStage {
    AnnounceFile,
    Chunks,
    Verify,
}

/// Outcome of one bounded upload advance.
#[derive(Debug)]
pub enum RuidaUploadStep {
    /// More work remains.
    Pending,
    /// The upload is confirmed present in controller storage.
    Complete(RuidaUploadReceipt),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuidaUploadReceipt {
    controller_card_id: u64,
    file: RuidaStoredFile,
    clear_byte_len: usize,
    clear_sha256: String,
    packets_acknowledged: usize,
    send_attempts: usize,
}

impl RuidaUploadReceipt {
    pub const fn controller_card_id(&self) -> u64 {
        self.controller_card_id
    }

    pub const fn file(&self) -> &RuidaStoredFile {
        &self.file
    }

    pub const fn clear_byte_len(&self) -> usize {
        self.clear_byte_len
    }

    pub fn clear_sha256(&self) -> &str {
        &self.clear_sha256
    }

    pub const fn packets_acknowledged(&self) -> usize {
        self.packets_acknowledged
    }

    pub const fn send_attempts(&self) -> usize {
        self.send_attempts
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuidaProbeClassification {
    Recognized,
    Experimental,
    UnknownVariant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuidaIdentityProbe {
    pub card_id: u64,
    pub mainboard_version: Option<String>,
    pub machine_status: Option<u64>,
    pub probe_notes: Vec<String>,
    pub target: Option<RuidaCompatibilityTarget>,
}

impl RuidaIdentityProbe {
    pub fn classification(&self) -> RuidaProbeClassification {
        match self.target {
            Some(_) if target_for_card_id(self.card_id).is_some() => {
                RuidaProbeClassification::Recognized
            }
            Some(_) => RuidaProbeClassification::Experimental,
            None => RuidaProbeClassification::UnknownVariant,
        }
    }
}

impl fmt::Display for RuidaIdentityProbe {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "card ID {:#x}", self.card_id)?;
        match &self.mainboard_version {
            Some(version) => write!(formatter, ", mainboard version {version:?}")?,
            None => write!(formatter, ", mainboard version unavailable")?,
        }
        match self.machine_status {
            Some(status) => write!(formatter, ", machine status {status:#x}")?,
            None => write!(formatter, ", machine status unavailable")?,
        }
        if !self.probe_notes.is_empty() {
            write!(formatter, ", probe notes: {}", self.probe_notes.join("; "))?;
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum RuidaTransferError {
    #[error(transparent)]
    Protocol(#[from] RuidaProtocolError),
    #[error(transparent)]
    Settings(#[from] RuidaSettingsError),
    #[error(
        "Ruida setting write to {address:#06x} did not match readback (expected {expected}, read {actual})"
    )]
    SettingWriteNotConfirmed {
        address: u16,
        expected: u64,
        actual: u64,
    },
    #[error("Ruida transport I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("Ruida controller did not acknowledge the datagram after {attempts} attempts")]
    AcknowledgementTimeout { attempts: u8 },
    #[error("Ruida controller did not return its data reply")]
    ReplyTimeout,
    #[error("Ruida controller rejected the command")]
    ControllerError,
    #[error("Ruida controller returned an unexpected reply: {0:02x?}")]
    UnexpectedReply(Vec<u8>),
    #[error("Ruida transfer max_attempts must be at least one")]
    InvalidAttemptLimit,
    #[error("Ruida storage_verification_attempts must be at least one")]
    InvalidVerificationLimit,
    #[error("Ruida could not allocate a unique namespaced controller filename")]
    FilenameAllocationFailed,
    #[error(
        "Ruida upload requires an internally consistent compiled job ending in a valid file sum"
    )]
    InvalidCompiledJob,
    #[error(
        "Ruida upload state is ambiguous; reset the controller connection before sending another command"
    )]
    RecoveryRequired,
    #[error(
        "[ruida_unknown_variant] Beam Bench found an unrecognized Ruida controller using read-only queries ({probe}). No upload or motion command was sent. Please submit a bug report and include the controller model and firmware shown on its panel."
    )]
    UnknownVariant { probe: Box<RuidaIdentityProbe> },
    #[error("Ruida controller reported an invalid stored-file count: {0}")]
    InvalidFileCount(u64),
    #[error("Ruida controller storage is full (99 files)")]
    StorageFull,
    #[error("Ruida controller already contains a file named {0}")]
    DuplicateFilename(String),
    #[error("Ruida controller file at index {index} was not found")]
    FileNotFound { index: u16 },
    #[error("Ruida directory changed. Refresh the list and confirm the files again.")]
    DirectoryChanged,
    #[error("Ruida .rd file is invalid: {reason}")]
    InvalidRdFile { reason: String },
    #[error(
        "Ruida upload was acknowledged but its filename was not present exactly once afterward"
    )]
    UploadNotConfirmed,
    #[error("Ruida upload receipt no longer identifies exactly one controller file")]
    ReceiptNoLongerUnique,
    #[error("Ruida deletion was acknowledged but the uniquely scoped file is still listed")]
    DeleteNotConfirmed,
    #[error("Ruida EEPROM address {address:#06x} is not in the rotary write allowlist")]
    DisallowedRegisterWrite { address: u16 },
    #[error(
        "Ruida EEPROM readback mismatch at {address:#06x}: wrote {expected}, read back {actual}"
    )]
    RegisterVerificationFailed {
        address: u16,
        expected: u64,
        actual: u64,
    },
}

#[derive(Debug)]
pub struct RuidaStorageClient<I> {
    io: I,
    codec: RuidaCodec,
    config: RuidaTransferConfig,
    verified_target: Option<RuidaCompatibilityTarget>,
    identity_probe: Option<RuidaIdentityProbe>,
    send_attempts: usize,
    recovery_required: bool,
}

impl<I: RuidaTransport> RuidaStorageClient<I> {
    pub fn new(io: I, config: RuidaTransferConfig) -> Result<Self, RuidaTransferError> {
        if config.max_attempts == 0 {
            return Err(RuidaTransferError::InvalidAttemptLimit);
        }
        if config.storage_verification_attempts == 0 {
            return Err(RuidaTransferError::InvalidVerificationLimit);
        }
        let magic = io.preferred_magic();
        Ok(Self {
            io,
            codec: RuidaCodec::new(magic),
            config,
            verified_target: None,
            identity_probe: None,
            send_attempts: 0,
            recovery_required: false,
        })
    }

    pub fn into_inner(self) -> I {
        self.io
    }

    pub fn io(&self) -> &I {
        &self.io
    }

    pub fn io_mut(&mut self) -> &mut I {
        &mut self.io
    }

    pub const fn verified_card_id(&self) -> Option<u64> {
        match self.verified_target {
            Some(target) => Some(target.card_id),
            None => None,
        }
    }

    pub const fn verified_target(&self) -> Option<RuidaCompatibilityTarget> {
        self.verified_target
    }

    pub fn identity_probe(&self) -> Option<&RuidaIdentityProbe> {
        self.identity_probe.as_ref()
    }

    pub const fn recovery_required(&self) -> bool {
        self.recovery_required
    }

    pub fn connect(&mut self) -> Result<u64, RuidaTransferError> {
        let probe = self.probe()?;
        let Some(target) = probe.target else {
            return Err(RuidaTransferError::UnknownVariant {
                probe: Box::new(probe),
            });
        };
        self.codec = RuidaCodec::new(target.magic);
        self.verified_target = Some(target);
        self.identity_probe = Some(probe);
        Ok(target.card_id)
    }

    /// Read-only compatibility probe. A controller with working identity and
    /// status replies may enter the explicitly selected experimental Ruida
    /// path even when its card ID has no dedicated registry row.
    pub fn probe(&mut self) -> Result<RuidaIdentityProbe, RuidaTransferError> {
        if self.recovery_required {
            return Err(RuidaTransferError::RecoveryRequired);
        }
        let is_usb = self.io.is_usb_serial();
        if !is_usb {
            self.exchange(&enquiry_command(), RuidaReplyExpectation::None)?;
        }
        let card_id = self.read_memory_unverified(MEMORY_CARD_ID)?;
        if !is_usb {
            let target =
                target_for_card_id(card_id).map(|target| target.with_magic(self.codec.magic()));
            if target.is_some() {
                return Ok(RuidaIdentityProbe {
                    card_id,
                    mainboard_version: None,
                    machine_status: None,
                    probe_notes: Vec::new(),
                    target,
                });
            }
        }

        let mut probe_notes = Vec::new();
        let mainboard_version = match self.read_memory_text_unverified(MEMORY_MAINBOARD_VERSION) {
            Ok(value) => Some(value),
            Err(error) => {
                probe_notes.push(format!("mainboard version query failed: {error}"));
                None
            }
        };
        let machine_status = match self.read_memory_unverified(MEMORY_MACHINE_STATUS) {
            Ok(value) => Some(value),
            Err(error) => {
                probe_notes.push(format!("machine status query failed: {error}"));
                None
            }
        };
        let target = if is_usb {
            target_for_usb_probe(
                card_id,
                mainboard_version.as_deref(),
                machine_status,
                self.codec.magic(),
            )
        } else {
            target_for_probe(card_id, mainboard_version.as_deref(), machine_status)
                .map(|target| target.with_magic(self.codec.magic()))
        };
        Ok(RuidaIdentityProbe {
            card_id,
            mainboard_version,
            machine_status,
            probe_notes,
            target,
        })
    }

    pub fn list_files(&mut self) -> Result<Vec<RuidaStoredFile>, RuidaTransferError> {
        self.ensure_connected()?;
        self.list_files_verified()
    }

    /// Upload a compiled job as a persistent user-named file (1–8 ASCII
    /// alphanumeric/`_`/`-` chars) without selecting or starting it.
    ///
    /// Fails closed with [`RuidaTransferError::DuplicateFilename`] if a file
    /// with the same name already exists unless `overwrite` is `true`.
    pub fn upload_named_job(
        &mut self,
        job: &RuidaCompiledJob,
        name: &str,
        overwrite: bool,
    ) -> Result<RuidaUploadReceipt, RuidaTransferError> {
        validate_compiled_job(job, &self.codec)?;
        self.upload_clear_bytes_as_controller_file(&job.clear_bytes, name, overwrite)
    }

    /// Validate a swizzled `.rd` byte payload (header, EOF terminator, optional
    /// file-sum trailer, and bounding box against optional bed dimensions) and
    /// upload it as a persistent controller file without starting it.
    pub fn upload_rd_file(
        &mut self,
        rd_bytes: &[u8],
        name: &str,
        overwrite: bool,
        bed_bounds_mm: Option<(f64, f64)>,
    ) -> Result<RuidaUploadReceipt, RuidaTransferError> {
        self.ensure_connected()?;
        let validated = validate_swizzled_rd_file(rd_bytes, self.codec, bed_bounds_mm)?;
        self.upload_clear_bytes_as_controller_file(&validated.clear_bytes, name, overwrite)
    }

    fn delete_file_checked(
        &mut self,
        index: u16,
        expected: &[RuidaStoredFile],
    ) -> Result<(), RuidaTransferError> {
        let command = delete_document_command(index)?;
        let before = self.list_files_verified()?;
        if expected != before {
            return Err(RuidaTransferError::DirectoryChanged);
        }
        let Some(target) = before.iter().find(|file| file.index == index).cloned() else {
            return Err(RuidaTransferError::FileNotFound { index });
        };
        let target_is_unique = before
            .iter()
            .filter(|file| file.name.eq_ignore_ascii_case(&target.name))
            .count()
            == 1;
        self.exchange(&command, RuidaReplyExpectation::None)?;
        for attempt in 1..=self.config.storage_verification_attempts {
            let after = self.list_files_verified()?;
            let count_dropped = after.len() < before.len();
            let name_removed = !target_is_unique
                || !after
                    .iter()
                    .any(|listed| listed.name.eq_ignore_ascii_case(&target.name));
            if count_dropped && name_removed {
                return Ok(());
            }
            if attempt < self.config.storage_verification_attempts {
                std::thread::sleep(self.config.storage_verification_delay);
            }
        }
        Err(RuidaTransferError::DeleteNotConfirmed)
    }

    /// Delete multiple stored controller files in strictly descending index
    /// order so Ruida directory compaction never shifts the indices of files
    /// still waiting to be deleted.
    pub fn delete_files_bottom_up(
        &mut self,
        indices: &[u16],
        expected: &[RuidaStoredFile],
    ) -> Result<Vec<u16>, RuidaTransferError> {
        self.ensure_connected()?;
        let mut sorted: Vec<u16> = indices.to_vec();
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        sorted.dedup();
        if sorted.is_empty() {
            return Ok(Vec::new());
        }
        for &index in &sorted {
            delete_document_command(index)?;
        }
        let mut existing = self.list_files_verified()?;
        if existing != expected {
            return Err(RuidaTransferError::DirectoryChanged);
        }
        for &index in &sorted {
            if !existing.iter().any(|file| file.index == index) {
                return Err(RuidaTransferError::FileNotFound { index });
            }
        }
        for &index in &sorted {
            self.delete_file_checked(index, &existing)?;
            existing.retain(|item| item.index != index);
            for item in &mut existing {
                if item.index > index {
                    item.index -= 1;
                }
            }
        }
        Ok(sorted)
    }

    fn upload_clear_bytes_as_controller_file(
        &mut self,
        clear_bytes: &[u8],
        name: &str,
        overwrite: bool,
    ) -> Result<RuidaUploadReceipt, RuidaTransferError> {
        let filename = normalize_controller_filename(name)?;
        self.ensure_connected()?;
        let existing_files = self.list_files_verified()?;
        let matching_indices: Vec<u16> = existing_files
            .iter()
            .filter(|file| file.name.eq_ignore_ascii_case(&filename))
            .map(|file| file.index)
            .collect();
        if !matching_indices.is_empty() {
            if !overwrite {
                return Err(RuidaTransferError::DuplicateFilename(filename));
            }
            self.delete_files_bottom_up(&matching_indices, &existing_files)?;
        } else if existing_files.len() >= usize::from(MAX_CONTROLLER_FILES) {
            return Err(RuidaTransferError::StorageFull);
        }

        let attempts_before = self.send_attempts;
        let header_cmd = controller_file_transfer_command(&filename)?;
        if let Err(error) = self.exchange(&header_cmd, RuidaReplyExpectation::None) {
            self.recovery_required = true;
            return Err(error);
        }
        let total_packets = clear_bytes.len().div_ceil(MAX_UDP_PAYLOAD_SIZE);
        for chunk in clear_bytes.chunks(MAX_UDP_PAYLOAD_SIZE) {
            if let Err(error) = self.exchange(chunk, RuidaReplyExpectation::None) {
                self.recovery_required = true;
                return Err(error);
            }
        }
        let file = self
            .find_unique_file_with_retry(&filename)?
            .ok_or(RuidaTransferError::UploadNotConfirmed)?;
        Ok(RuidaUploadReceipt {
            controller_card_id: self
                .verified_card_id()
                .expect("upload requires an exact verified controller identity"),
            file,
            clear_byte_len: clear_bytes.len(),
            clear_sha256: sha256_hex(clear_bytes),
            packets_acknowledged: total_packets,
            send_attempts: self.send_attempts - attempts_before,
        })
    }

    pub fn upload_job(
        &mut self,
        job: &RuidaCompiledJob,
    ) -> Result<RuidaUploadReceipt, RuidaTransferError> {
        self.upload_job_with_progress(job, |_| {})
    }

    pub fn upload_job_with_progress(
        &mut self,
        job: &RuidaCompiledJob,
        mut progress: impl FnMut(RuidaUploadProgress),
    ) -> Result<RuidaUploadReceipt, RuidaTransferError> {
        let mut cursor = self.begin_upload(job)?;
        progress(RuidaUploadProgress {
            phase: RuidaUploadPhase::Preparing,
            bytes_sent: 0,
            total_bytes: job.clear_bytes.len(),
            packets_acknowledged: 0,
            total_packets: cursor.total_packets,
        });
        loop {
            match self.advance_upload(job, &mut cursor, 1)? {
                RuidaUploadStep::Pending => {
                    progress(RuidaUploadProgress {
                        phase: if cursor.stage == RuidaUploadStage::Verify {
                            RuidaUploadPhase::Verifying
                        } else {
                            RuidaUploadPhase::Transferring
                        },
                        bytes_sent: cursor.bytes_sent,
                        total_bytes: job.clear_bytes.len(),
                        packets_acknowledged: cursor.packets_acknowledged,
                        total_packets: cursor.total_packets,
                    });
                }
                RuidaUploadStep::Complete(receipt) => {
                    progress(RuidaUploadProgress {
                        phase: RuidaUploadPhase::Complete,
                        bytes_sent: cursor.bytes_sent,
                        total_bytes: job.clear_bytes.len(),
                        packets_acknowledged: cursor.total_packets,
                        total_packets: cursor.total_packets,
                    });
                    return Ok(receipt);
                }
            }
        }
    }

    /// Validate the job, allocate a controller filename, and return a
    /// resumable upload cursor. Nothing is sent until the cursor is advanced.
    pub fn begin_upload(
        &mut self,
        job: &RuidaCompiledJob,
    ) -> Result<RuidaUploadCursor, RuidaTransferError> {
        validate_compiled_job(job, &self.codec)?;
        self.ensure_connected()?;
        let existing_files = self.list_files_verified()?;
        if existing_files.len() >= usize::from(MAX_CONTROLLER_FILES) {
            return Err(RuidaTransferError::StorageFull);
        }
        let filename = allocate_upload_filename(&existing_files)?;
        Ok(RuidaUploadCursor {
            filename,
            stage: RuidaUploadStage::AnnounceFile,
            bytes_sent: 0,
            packets_acknowledged: 0,
            total_packets: job.clear_bytes.len().div_ceil(MAX_UDP_PAYLOAD_SIZE),
            attempts_before: self.send_attempts,
        })
    }

    /// Advance an upload by a bounded amount of work: the file announcement,
    /// up to `max_chunks` acknowledged data chunks, or the final storage
    /// verification. Callers holding shared locks can advance in small steps
    /// so stop, cancel, and status stay reachable between steps.
    pub fn advance_upload(
        &mut self,
        job: &RuidaCompiledJob,
        cursor: &mut RuidaUploadCursor,
        max_chunks: usize,
    ) -> Result<RuidaUploadStep, RuidaTransferError> {
        self.ensure_connected()?;
        match cursor.stage {
            RuidaUploadStage::AnnounceFile => {
                if let Err(error) = self.exchange(
                    &file_transfer_command(&cursor.filename)?,
                    RuidaReplyExpectation::None,
                ) {
                    self.recovery_required = true;
                    return Err(error);
                }
                cursor.stage = RuidaUploadStage::Chunks;
                Ok(RuidaUploadStep::Pending)
            }
            RuidaUploadStage::Chunks => {
                for _ in 0..max_chunks.max(1) {
                    if cursor.packets_acknowledged >= cursor.total_packets {
                        break;
                    }
                    let start = cursor.packets_acknowledged * MAX_UDP_PAYLOAD_SIZE;
                    let end = (start + MAX_UDP_PAYLOAD_SIZE).min(job.clear_bytes.len());
                    if let Err(error) =
                        self.exchange(&job.clear_bytes[start..end], RuidaReplyExpectation::None)
                    {
                        self.recovery_required = true;
                        return Err(error);
                    }
                    cursor.packets_acknowledged += 1;
                    cursor.bytes_sent = end;
                }
                if cursor.packets_acknowledged >= cursor.total_packets {
                    cursor.stage = RuidaUploadStage::Verify;
                }
                Ok(RuidaUploadStep::Pending)
            }
            RuidaUploadStage::Verify => {
                let file = self
                    .find_unique_file_with_retry(&cursor.filename)?
                    .ok_or(RuidaTransferError::UploadNotConfirmed)?;
                Ok(RuidaUploadStep::Complete(RuidaUploadReceipt {
                    controller_card_id: self
                        .verified_card_id()
                        .expect("upload requires an exact verified controller identity"),
                    file,
                    clear_byte_len: job.clear_bytes.len(),
                    clear_sha256: sha256_hex(&job.clear_bytes),
                    packets_acknowledged: cursor.total_packets,
                    send_attempts: self.send_attempts - cursor.attempts_before,
                }))
            }
        }
    }

    /// Verified abort of a staged upload. After the announcement the
    /// controller consumes every datagram as file data, so the stream must
    /// first be closed with the protocol's own end-of-file terminator (the
    /// same byte that ends every normal upload); the truncated file the
    /// controller then finalizes is deleted with confirmation. Returns Ok
    /// only when the controller is verifiably out of the upload state with
    /// no leftover file; any error leaves the state ambiguous.
    pub fn abort_upload(&mut self, cursor: &RuidaUploadCursor) -> Result<(), RuidaTransferError> {
        self.ensure_connected()?;
        match cursor.stage {
            // Nothing has been sent: the controller never entered the
            // upload state.
            RuidaUploadStage::AnnounceFile => Ok(()),
            RuidaUploadStage::Chunks => {
                if let Err(error) = self.exchange(UPLOAD_END_OF_FILE, RuidaReplyExpectation::None) {
                    self.recovery_required = true;
                    return Err(error);
                }
                self.delete_file_by_name_confirmed(&cursor.filename)
            }
            // Every byte was already sent; the file is complete on the
            // controller and just needs deleting.
            RuidaUploadStage::Verify => self.delete_file_by_name_confirmed(&cursor.filename),
        }
    }

    fn delete_file_by_name_confirmed(&mut self, filename: &str) -> Result<(), RuidaTransferError> {
        let Some(file) = self.find_unique_file_with_retry(filename)? else {
            return Err(RuidaTransferError::UploadNotConfirmed);
        };
        self.exchange(
            &delete_document_command(file.index)?,
            RuidaReplyExpectation::None,
        )?;
        for attempt in 1..=self.config.storage_verification_attempts {
            if !self
                .list_files_verified()?
                .iter()
                .any(|listed| listed.name.eq_ignore_ascii_case(filename))
            {
                return Ok(());
            }
            if attempt < self.config.storage_verification_attempts {
                std::thread::sleep(self.config.storage_verification_delay);
            }
        }
        Err(RuidaTransferError::DeleteNotConfirmed)
    }

    pub fn inspect_receipt(
        &mut self,
        receipt: &RuidaUploadReceipt,
    ) -> Result<RuidaStoredFile, RuidaTransferError> {
        self.find_receipt(receipt)?
            .ok_or(RuidaTransferError::ReceiptNoLongerUnique)
    }

    fn find_receipt(
        &mut self,
        receipt: &RuidaUploadReceipt,
    ) -> Result<Option<RuidaStoredFile>, RuidaTransferError> {
        self.ensure_connected()?;
        if receipt.controller_card_id != self.verified_card_id().unwrap_or_default() {
            return Err(RuidaTransferError::ReceiptNoLongerUnique);
        }
        let mut matches: Vec<_> = self
            .list_files_verified()?
            .into_iter()
            .filter(|file| file.name == receipt.file.name)
            .collect();
        if matches.len() > 1 {
            return Err(RuidaTransferError::ReceiptNoLongerUnique);
        }
        Ok(matches.pop())
    }

    pub fn delete_receipt(
        &mut self,
        receipt: &RuidaUploadReceipt,
    ) -> Result<(), RuidaTransferError> {
        // An earlier attempt may have removed it without being told so.
        let Some(file) = self.find_receipt(receipt)? else {
            return Ok(());
        };
        self.exchange(
            &delete_document_command(file.index)?,
            RuidaReplyExpectation::None,
        )?;
        for attempt in 1..=self.config.storage_verification_attempts {
            if !self
                .list_files_verified()?
                .iter()
                .any(|listed| listed.name == receipt.file.name)
            {
                return Ok(());
            }
            if attempt < self.config.storage_verification_attempts {
                std::thread::sleep(self.config.storage_verification_delay);
            }
        }
        Err(RuidaTransferError::DeleteNotConfirmed)
    }

    pub(crate) fn read_machine_status(&mut self) -> Result<u64, RuidaTransferError> {
        self.ensure_connected()?;
        self.read_memory_unverified(MEMORY_MACHINE_STATUS)
    }

    /// Read live axis coordinates (signed 32-bit micrometres) via read-only
    /// `0xDA 0x00` queries (`0x0421` X, `0x0431` Y, `0x0441` Z, `0x0451` U).
    /// Controllers without Z/U axes may return a controller error on `0x0441`
    /// or `0x0451`, which is degraded to `0` while keeping X/Y required.
    pub fn read_position_micrometres(
        &mut self,
    ) -> Result<RuidaPositionMicrometres, RuidaTransferError> {
        self.ensure_connected()?;
        let x = self.read_memory_unverified(MEMORY_POSITION_X)? as u32 as i32;
        let y = self.read_memory_unverified(MEMORY_POSITION_Y)? as u32 as i32;
        let z = match self.read_memory_unverified(MEMORY_POSITION_Z) {
            Ok(raw) => raw as u32 as i32,
            Err(RuidaTransferError::ControllerError | RuidaTransferError::UnexpectedReply(_)) => 0,
            Err(error) => return Err(error),
        };
        let u = match self.read_memory_unverified(MEMORY_POSITION_U) {
            Ok(raw) => raw as u32 as i32,
            Err(RuidaTransferError::ControllerError | RuidaTransferError::UnexpectedReply(_)) => 0,
            Err(error) => return Err(error),
        };
        Ok(RuidaPositionMicrometres { x, y, z, u })
    }

    /// Read all curated, allowlisted Ruida EEPROM settings via `0xDA 0x00`.
    pub fn read_settings(&mut self) -> Result<Vec<RuidaSettingValue>, RuidaTransferError> {
        self.ensure_connected()?;
        let mut values = Vec::with_capacity(RUIDA_SETTING_ALLOWLIST.len());
        for spec in RUIDA_SETTING_ALLOWLIST {
            let raw = self.read_memory_unverified(spec.address)?;
            values.push(RuidaSettingValue::from_spec(spec, raw));
        }
        Ok(values)
    }

    /// Write one strictly allowlisted Ruida EEPROM register via `0xDA 0x01`
    /// (`<param_2> <int35_5> <copy_int35_5>`) and confirm by readback via
    /// `0xDA 0x00`. Rejects unknown/unallowlisted addresses and out-of-bounds
    /// values fail-closed before transmitting anything.
    pub fn write_setting(&mut self, address: u16, raw: u64) -> Result<u64, RuidaTransferError> {
        use crate::settings::*;
        let spec = validate_ruida_setting_write(address, raw)?;
        self.ensure_connected()?;
        // The editor may have read an older register image. Only replace
        // the bits this setting owns in the live value.
        let mask = match spec.value_kind {
            RuidaSettingValueKind::ReturnPosition => RETURN_POSITION_MASK,
            RuidaSettingValueKind::AxisControlBitmask => {
                AXIS_CONTROL_DIR_POLARITY
                    | AXIS_CONTROL_LIMIT_POLARITY
                    | AXIS_CONTROL_KEYPAD_POLARITY
                    | AXIS_CONTROL_AUTO_HOME
            }
            RuidaSettingValueKind::Number => u64::MAX,
        };
        let raw = if mask == u64::MAX {
            raw
        } else {
            (self.read_memory_unverified(address)? & !mask) | (raw & mask)
        };
        if address == MEMORY_LASER1_MIN_POWER || address == MEMORY_LASER1_MAX_POWER {
            let (min, max) = if address == MEMORY_LASER1_MIN_POWER {
                (raw, self.read_memory_unverified(MEMORY_LASER1_MAX_POWER)?)
            } else {
                (self.read_memory_unverified(MEMORY_LASER1_MIN_POWER)?, raw)
            };
            if min > max || max > 100 {
                return Err(RuidaSettingsError::InvalidPowerRange.into());
            }
        }
        let command = memory_write_command(address, raw)?;
        self.exchange(&command, RuidaReplyExpectation::None)?;
        let actual = self.read_memory_unverified(address)?;
        if actual != raw {
            return Err(RuidaTransferError::SettingWriteNotConfirmed {
                address,
                expected: raw,
                actual,
            });
        }
        Ok(actual)
    }

    pub(crate) fn read_memory_register(&mut self, address: u16) -> Result<u64, RuidaTransferError> {
        self.ensure_connected()?;
        self.read_memory_unverified(address)
    }

    /// Write one allowlisted rotary EEPROM register (`DA 01`) and immediately
    /// read it back (`DA 00`) to verify persistence on both UDP and USB links.
    pub(crate) fn write_rotary_register_verified(
        &mut self,
        address: u16,
        value: u64,
    ) -> Result<u64, RuidaTransferError> {
        if !is_rotary_writable_address(address) {
            return Err(RuidaTransferError::DisallowedRegisterWrite { address });
        }
        self.ensure_connected()?;
        let command = memory_write_command(address, value)?;
        self.exchange(&command, RuidaReplyExpectation::None)?;
        let actual = self.read_memory_unverified(address)?;
        if actual != value {
            return Err(RuidaTransferError::RegisterVerificationFailed {
                address,
                expected: value,
                actual,
            });
        }
        Ok(actual)
    }

    pub(crate) fn send_acknowledged_command(
        &mut self,
        clear_payload: &[u8],
    ) -> Result<(), RuidaTransferError> {
        self.ensure_connected()?;
        self.exchange(clear_payload, RuidaReplyExpectation::None)?;
        Ok(())
    }

    fn ensure_connected(&mut self) -> Result<(), RuidaTransferError> {
        if self.recovery_required {
            return Err(RuidaTransferError::RecoveryRequired);
        }
        if self.verified_target.is_none() {
            self.connect()?;
        }
        Ok(())
    }

    fn list_files_verified(&mut self) -> Result<Vec<RuidaStoredFile>, RuidaTransferError> {
        let count = self.read_memory_unverified(MEMORY_FILE_COUNT)?;
        if count > u64::from(MAX_CONTROLLER_FILES) {
            return Err(RuidaTransferError::InvalidFileCount(count));
        }
        let mut files = Vec::with_capacity(count as usize);
        for index in 1..=count as u16 {
            let reply = self
                .exchange(
                    &document_name_command(index)?,
                    RuidaReplyExpectation::DocumentName(index),
                )?
                .expect("document-name query requests a reply");
            let (reply_index, name) = parse_document_name_reply(&reply)?;
            if reply_index != index {
                return Err(RuidaTransferError::UnexpectedReply(reply));
            }
            files.push(RuidaStoredFile { index, name });
        }
        Ok(files)
    }

    fn find_unique_file_with_retry(
        &mut self,
        filename: &str,
    ) -> Result<Option<RuidaStoredFile>, RuidaTransferError> {
        for attempt in 1..=self.config.storage_verification_attempts {
            let matches: Vec<_> = self
                .list_files_verified()?
                .into_iter()
                .filter(|file| file.name.eq_ignore_ascii_case(filename))
                .collect();
            match matches.len() {
                1 => return Ok(matches.into_iter().next()),
                count if count > 1 => return Ok(None),
                _ if attempt < self.config.storage_verification_attempts => {
                    std::thread::sleep(self.config.storage_verification_delay);
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn read_memory_unverified(&mut self, address: u16) -> Result<u64, RuidaTransferError> {
        let reply = self
            .exchange(
                &memory_read_command(address),
                RuidaReplyExpectation::MemoryValue(address),
            )?
            .expect("memory query requests a reply");
        let reply = parse_memory_reply(&reply)?;
        if reply.address != address {
            return Err(RuidaTransferError::UnexpectedReply(Vec::from(
                reply.address.to_be_bytes(),
            )));
        }
        Ok(reply.value)
    }

    fn read_memory_text_unverified(&mut self, address: u16) -> Result<String, RuidaTransferError> {
        let reply = self
            .exchange(
                &memory_read_command(address),
                RuidaReplyExpectation::MemoryText(address),
            )?
            .expect("memory query requests a reply");
        Ok(parse_memory_text_reply(&reply, address)?)
    }

    fn exchange(
        &mut self,
        clear_payload: &[u8],
        expectation: RuidaReplyExpectation,
    ) -> Result<Option<Vec<u8>>, RuidaTransferError> {
        self.io.exchange(
            self.codec,
            &self.config,
            clear_payload,
            expectation,
            &mut self.send_attempts,
        )
    }
}

fn allocate_upload_filename(
    existing_files: &[RuidaStoredFile],
) -> Result<String, RuidaTransferError> {
    for _ in 0..16 {
        let token = Uuid::new_v4().simple().to_string();
        let filename = normalize_upload_filename(&format!("BB{}", &token[..6]))?;
        if !existing_files
            .iter()
            .any(|file| file.name.eq_ignore_ascii_case(&filename))
        {
            return Ok(filename);
        }
    }
    Err(RuidaTransferError::FilenameAllocationFailed)
}

fn validate_compiled_job(
    job: &RuidaCompiledJob,
    codec: &RuidaCodec,
) -> Result<(), RuidaTransferError> {
    const FILE_SUM_TRAILER_LEN: usize = 8;
    let Some(trailer_start) = job.clear_bytes.len().checked_sub(FILE_SUM_TRAILER_LEN) else {
        return Err(RuidaTransferError::InvalidCompiledJob);
    };
    let trailer = &job.clear_bytes[trailer_start..];
    if trailer[..2] != [0xE5, 0x05]
        || trailer.last() != Some(&0xD7)
        || codec.swizzle(&job.clear_bytes) != job.rd_file_bytes
    {
        return Err(RuidaTransferError::InvalidCompiledJob);
    }
    let encoded_sum =
        decode_u35(&trailer[2..7]).map_err(|_| RuidaTransferError::InvalidCompiledJob)?;
    let calculated_sum = job.clear_bytes[..trailer_start]
        .iter()
        .try_fold(0_u64, |sum, byte| sum.checked_add(u64::from(*byte)))
        .and_then(|sum| sum.checked_add(0xD7))
        .ok_or(RuidaTransferError::InvalidCompiledJob)?;
    if encoded_sum != calculated_sum || job.clear_file_sum != calculated_sum {
        return Err(RuidaTransferError::InvalidCompiledJob);
    }
    Ok(())
}

/// Validate a swizzled `.rd` file before uploading it to a Ruida controller.
///
/// Verifies file size, swizzle header, single trailing `0xD7` end-of-file
/// marker, optional `0xE5 0x05` checksum trailer, and header bounding-box
/// records (optionally checked against machine bed dimensions).
pub fn validate_swizzled_rd_file(
    rd_bytes: &[u8],
    codec: RuidaCodec,
    bed_bounds_mm: Option<(f64, f64)>,
) -> Result<ValidatedRdFile, RuidaTransferError> {
    if rd_bytes.len() < MIN_RD_FILE_BYTES {
        return Err(RuidaTransferError::InvalidRdFile {
            reason: "file is too small to be a valid Ruida .rd job".to_string(),
        });
    }
    if rd_bytes.len() > MAX_RD_FILE_BYTES {
        return Err(RuidaTransferError::InvalidRdFile {
            reason: format!("file exceeds maximum supported .rd size ({MAX_RD_FILE_BYTES} bytes)"),
        });
    }
    let clear = codec.unswizzle(rd_bytes);
    if clear.last() != Some(&0xD7) {
        return Err(RuidaTransferError::InvalidRdFile {
            reason: "missing Ruida end-of-file marker (0xD7); verify the file is a swizzled .rd job matching this controller"
                .to_string(),
        });
    }
    if clear[..clear.len() - 1].contains(&0xD7) {
        return Err(RuidaTransferError::InvalidRdFile {
            reason: "contains an embedded end-of-file marker (0xD7) before the end of the file"
                .to_string(),
        });
    }
    let valid_header = matches!(
        (clear.first().copied(), clear.get(1).copied()),
        (Some(0xD8), Some(0x10 | 0x11 | 0x12 | 0x00))
            | (Some(0xE6), Some(0x01))
            | (Some(0xF0), _)
            | (Some(0xF1), Some(_))
            | (Some(0xE7), Some(_))
    );
    if !valid_header {
        return Err(RuidaTransferError::InvalidRdFile {
            reason: "unrecognized Ruida .rd header; expected a swizzled Ruida job file".to_string(),
        });
    }

    // If a file-sum trailer (`E5 05 <5-byte u35> D7`) is present, verify its sum.
    if clear.len() >= 8 {
        let trailer_start = clear.len() - 8;
        let trailer = &clear[trailer_start..];
        if trailer[..2] == [0xE5, 0x05] {
            if !trailer[2..7].iter().all(|byte| *byte < 0x80) {
                return Err(RuidaTransferError::InvalidRdFile {
                    reason: "corrupted file-sum trailer bytes".to_string(),
                });
            }
            let encoded_sum =
                decode_u35(&trailer[2..7]).map_err(|_| RuidaTransferError::InvalidRdFile {
                    reason: "corrupted file-sum trailer encoding".to_string(),
                })?;
            let calculated_sum = clear[..trailer_start]
                .iter()
                .try_fold(0_u64, |sum, byte| sum.checked_add(u64::from(*byte)))
                .and_then(|sum| sum.checked_add(0xD7))
                .ok_or_else(|| RuidaTransferError::InvalidRdFile {
                    reason: "file-sum overflow".to_string(),
                })?;
            if encoded_sum != calculated_sum {
                return Err(RuidaTransferError::InvalidRdFile {
                    reason: format!(
                        "file checksum mismatch (header {encoded_sum}, computed {calculated_sum})"
                    ),
                });
            }
        }
    }

    let reference_point = parse_rd_reference_point(&clear);
    let bounds_micrometres =
        parse_rd_bounds_micrometres(&clear).ok_or_else(|| RuidaTransferError::InvalidRdFile {
            reason: "missing valid document bounding-box header in .rd file".to_string(),
        })?;
    let [min_x, min_y, max_x, max_y] = bounds_micrometres;
    if max_x < min_x || max_y < min_y {
        return Err(RuidaTransferError::InvalidRdFile {
            reason: "document bounding box is inverted".to_string(),
        });
    }

    if let Some((bed_width_mm, bed_height_mm)) = bed_bounds_mm
        && bed_width_mm.is_finite()
        && bed_height_mm.is_finite()
        && bed_width_mm > 0.0
        && bed_height_mm > 0.0
    {
        let bed_width_um = (bed_width_mm * 1_000.0).round() as i64;
        let bed_height_um = (bed_height_mm * 1_000.0).round() as i64;
        let width_um = i64::from(max_x) - i64::from(min_x);
        let height_um = i64::from(max_y) - i64::from(min_y);
        let fits_dimensions = width_um <= bed_width_um && height_um <= bed_height_um;
        let fits_absolute = reference_point != RuidaReferencePoint::MachineZero
            || (min_x >= 0
                && min_y >= 0
                && i64::from(max_x) <= bed_width_um
                && i64::from(max_y) <= bed_height_um);
        if !fits_dimensions || !fits_absolute {
            return Err(RuidaTransferError::InvalidRdFile {
                reason: format!(
                    "job bounds ({:.1}×{:.1} mm) exceed the configured machine bed ({bed_width_mm:.1}×{bed_height_mm:.1} mm)",
                    width_um as f64 / 1_000.0,
                    height_um as f64 / 1_000.0,
                ),
            });
        }
    }

    Ok(ValidatedRdFile {
        clear_bytes: clear,
        bounds_micrometres,
        reference_point,
    })
}

fn parse_rd_reference_point(clear: &[u8]) -> RuidaReferencePoint {
    // Only inspect header bytes before motion commands.
    for window in clear.windows(2).take(64) {
        match window {
            [0xD8, 0x10] => return RuidaReferencePoint::MachineZero,
            [0xD8, 0x11] => return RuidaReferencePoint::UserOrigin,
            [0xD8, 0x12] => return RuidaReferencePoint::CurrentPosition,
            _ => {}
        }
    }
    RuidaReferencePoint::MachineZero
}

fn parse_rd_bounds_micrometres(clear: &[u8]) -> Option<[i32; 4]> {
    let mut process_a: Option<(i32, i32)> = None;
    let mut process_b: Option<(i32, i32)> = None;
    let mut doc_a: Option<(i32, i32)> = None;
    let mut doc_b: Option<(i32, i32)> = None;
    let mut array_a: Option<(i32, i32)> = None;
    let mut array_b: Option<(i32, i32)> = None;

    let mut i = 0;
    while i + 12 <= clear.len() {
        if clear[i] == 0xE7 {
            let sub = clear[i + 1];
            let payload = &clear[i + 2..i + 12];
            if matches!(sub, 0x03 | 0x07 | 0x50 | 0x51 | 0x13 | 0x17)
                && payload.iter().all(|byte| *byte < 0x80)
                && let (Ok(x), Ok(y)) = (decode_i32(&payload[..5]), decode_i32(&payload[5..10]))
            {
                match sub {
                    0x03 if process_a.is_none() => process_a = Some((x, y)),
                    0x07 if process_b.is_none() => process_b = Some((x, y)),
                    0x50 if doc_a.is_none() => doc_a = Some((x, y)),
                    0x51 if doc_b.is_none() => doc_b = Some((x, y)),
                    0x13 if array_a.is_none() => array_a = Some((x, y)),
                    0x17 if array_b.is_none() => array_b = Some((x, y)),
                    _ => {}
                }
                i += 12;
                continue;
            }
        }
        i += 1;
    }

    let pair = match (doc_a, doc_b) {
        (Some(a), Some(b)) => Some((a, b)),
        _ => match (process_a, process_b) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => match (array_a, array_b) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            },
        },
    };
    pair.map(|((ax, ay), (bx, by))| [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)])
}

impl RuidaTransferError {
    /// The controller gave no usable answer in time. It may only be slow, so
    /// this alone does not prove that the connection is lost.
    pub fn is_unanswered(&self) -> bool {
        match self {
            Self::AcknowledgementTimeout { .. }
            | Self::ReplyTimeout
            | Self::UnexpectedReply(_)
            | Self::Protocol(_) => true,
            Self::Io(error) => is_timeout(error),
            _ => false,
        }
    }
}

fn is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use beambench_common::{Bounds, Point2D};
    use beambench_planner::{ExecutionPlan, PlanSegment};

    use super::*;
    use crate::{
        DEFAULT_MAGIC, KNOWN_MACHINE_STATUS_BITS, RDC6442S_CARD_ID, RUIDA_UDP_PORT,
        RuidaCompatibilityTarget, RuidaCompilationConfig, RuidaVirtualController,
        compile_ruida_job,
    };

    fn compiled_job() -> RuidaCompiledJob {
        compiled_vector_job(vec![Point2D::new(1.0, 2.0), Point2D::new(11.0, 12.0)])
    }

    fn compiled_vector_job(polyline: Vec<Point2D>) -> RuidaCompiledJob {
        let bounds =
            polyline
                .iter()
                .skip(1)
                .fold(Bounds::new(polyline[0], polyline[0]), |bounds, point| {
                    Bounds::new(
                        Point2D::new(bounds.min.x.min(point.x), bounds.min.y.min(point.y)),
                        Point2D::new(bounds.max.x.max(point.x), bounds.max.y.max(point.y)),
                    )
                });
        let plan = ExecutionPlan {
            id: Default::default(),
            project_id: Default::default(),
            revision_hash: "ruida-upload-test".to_string(),
            created_at: Default::default(),
            bounds,
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: vec![PlanSegment::Vector {
                wait: Default::default(),
                polyline,
                closed: false,
                power_percent: 40.0,
                speed_mm_min: 1_200.0,
                layer_id: "layer-1".to_string(),
                cut_entry_id: "cut-1".to_string(),
                perforation_enabled: false,
                perforation_on_ms: 0.0,
                perforation_off_ms: 0.0,
                source_object_id: None,
                source_subpath_index: None,
            }],
            layer_order: vec!["layer-1".to_string()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };
        compile_ruida_job(&plan, &RuidaCompilationConfig::default()).unwrap()
    }

    #[test]
    fn rdc6445g_probe_enables_the_experimental_storage_path() {
        let unknown_target = RuidaCompatibilityTarget {
            model: "unverified-test-target",
            card_id: 0x1234_5678,
            transport: "ethernet_udp",
            port: RUIDA_UDP_PORT,
            magic: DEFAULT_MAGIC,
            known_machine_status_bits: KNOWN_MACHINE_STATUS_BITS,
        };
        let controller = RuidaVirtualController::for_target(unknown_target, "RDC6445G-V1.0");
        let mut client = RuidaStorageClient::new(
            RuidaVirtualIo::from_controller(controller),
            RuidaTransferConfig::default(),
        )
        .unwrap();

        let probe = client.probe().unwrap();
        assert_eq!(
            probe.classification(),
            RuidaProbeClassification::Experimental
        );
        assert_eq!(probe.card_id, 0x1234_5678);
        assert_eq!(probe.mainboard_version.as_deref(), Some("RDC6445G-V1.0"));
        assert_eq!(probe.machine_status, Some(0));
        assert!(probe.probe_notes.is_empty());
        assert_eq!(probe.target.unwrap().model, "RDC6445G");

        client.connect().unwrap();
        assert_eq!(client.verified_target().unwrap().model, "RDC6445G");
        let receipt = client.upload_job(&compiled_job()).unwrap();
        assert_eq!(receipt.controller_card_id(), 0x1234_5678);
        client.delete_receipt(&receipt).unwrap();
        assert!(client.io().controller().files().is_empty());
    }

    #[test]
    fn recognized_probe_selects_the_registered_target() {
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();

        let probe = client.probe().unwrap();
        assert_eq!(probe.classification(), RuidaProbeClassification::Recognized);
        assert_eq!(probe.card_id, RDC6442S_CARD_ID);
        assert_eq!(probe.target, Some(crate::RDC6442S_ETHERNET_TARGET));
        assert_eq!(client.verified_target(), None);

        client.connect().unwrap();
        assert_eq!(
            client.verified_target(),
            Some(crate::RDC6442S_ETHERNET_TARGET)
        );
    }

    #[test]
    fn virtual_storage_round_trip_never_starts_the_job() {
        let job = compiled_job();
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();
        let mut progress = Vec::new();
        let receipt = client
            .upload_job_with_progress(&job, |value| progress.push(value))
            .unwrap();
        assert_eq!(receipt.controller_card_id(), RDC6442S_CARD_ID);
        assert_eq!(receipt.clear_byte_len(), job.clear_bytes.len());
        assert_eq!(receipt.clear_sha256().len(), 64);
        assert_eq!(progress.first().unwrap().phase, RuidaUploadPhase::Preparing);
        assert_eq!(progress.last().unwrap().phase, RuidaUploadPhase::Complete);
        assert_eq!(client.list_files().unwrap(), vec![receipt.file().clone()]);
        assert_eq!(client.inspect_receipt(&receipt).unwrap(), *receipt.file());
        assert_eq!(
            client
                .io()
                .controller()
                .file(&receipt.file().name)
                .unwrap()
                .clear_bytes,
            job.clear_bytes
        );
        assert_eq!(client.io().controller().machine_status(), 0);

        client.delete_receipt(&receipt).unwrap();
        assert!(client.list_files().unwrap().is_empty());
    }

    #[test]
    fn retries_an_explicit_data_packet_nak_without_duplicate_storage() {
        let job = compiled_job();
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();
        client.connect().unwrap();
        // Allow file-count and transfer-begin packets through, then reject the
        // first data packet once before accepting the retry.
        client.io_mut().nak_send_after(2);
        let receipt = client.upload_job(&job).unwrap();
        assert!(receipt.send_attempts() > receipt.packets_acknowledged());
        assert_eq!(client.io().controller().files().len(), 1);
        assert_eq!(
            client.io().controller().files()[0].name,
            receipt.file().name
        );
    }

    #[test]
    fn acknowledgement_timeout_does_not_resend_an_ambiguous_datagram() {
        let mut io = RuidaVirtualIo::rdc6442s();
        io.drop_next_sends(1);
        let mut client = RuidaStorageClient::new(io, RuidaTransferConfig::default()).unwrap();
        assert!(matches!(
            client.connect(),
            Err(RuidaTransferError::AcknowledgementTimeout { attempts: 1 })
        ));
        assert_eq!(client.send_attempts, 1);
        assert!(client.io().controller().files().is_empty());
    }

    #[test]
    fn partial_upload_is_discarded_on_virtual_reset() {
        let mut io = RuidaVirtualIo::rdc6442s();
        let codec = RuidaCodec::default();
        io.send(
            &codec
                .encode_datagram(&file_transfer_command("BBPART").unwrap())
                .unwrap(),
        )
        .unwrap();
        io.receive(Duration::ZERO).unwrap();
        io.send(&codec.encode_datagram(&[0xD8, 0x10]).unwrap())
            .unwrap();
        io.receive(Duration::ZERO).unwrap();
        assert!(io.controller().has_pending_upload());
        io.controller_mut().reset_connection();
        assert!(!io.controller().has_pending_upload());
        assert!(io.controller().files().is_empty());
    }

    #[test]
    fn ambiguous_data_timeout_requires_external_reset_before_more_io() {
        let job = compiled_job();
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();
        client.connect().unwrap();
        client.io_mut().drop_send_after(2);
        assert!(matches!(
            client.upload_job(&job),
            Err(RuidaTransferError::AcknowledgementTimeout { attempts: 1 })
        ));
        assert!(client.recovery_required());
        assert!(client.io().controller().has_pending_upload());
        assert!(matches!(
            client.list_files(),
            Err(RuidaTransferError::RecoveryRequired)
        ));

        let mut io = client.into_inner();
        io.controller_mut().reset_connection();
        let mut recovered = RuidaStorageClient::new(io, RuidaTransferConfig::default()).unwrap();
        assert!(recovered.list_files().unwrap().is_empty());
    }

    #[test]
    fn valid_large_job_is_split_across_multiple_packets_without_byte_loss() {
        let points = (0..700)
            .map(|index| {
                Point2D::new(
                    1.0 + f64::from(index) * 0.02,
                    if index % 2 == 0 { 2.0 } else { 2.25 },
                )
            })
            .collect();
        let job = compiled_vector_job(points);
        assert!(job.clear_bytes.len() > MAX_UDP_PAYLOAD_SIZE * 2);
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();
        let receipt = client.upload_job(&job).unwrap();
        assert_eq!(
            receipt.packets_acknowledged(),
            job.clear_bytes.len().div_ceil(MAX_UDP_PAYLOAD_SIZE)
        );
        assert_eq!(
            client
                .io()
                .controller()
                .file(&receipt.file().name)
                .unwrap()
                .clear_bytes,
            job.clear_bytes
        );
    }

    #[test]
    fn duplicate_names_invalid_config_and_unscoped_indices_are_rejected() {
        let job = compiled_job();
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();
        let receipt = client.upload_job(&job).unwrap();
        let filename = receipt.file().name.clone();
        let codec = RuidaCodec::default();
        let mut io = client.into_inner();
        io.send(
            &codec
                .encode_datagram(&file_transfer_command(&filename).unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            codec
                .decode_reply(&io.receive(Duration::ZERO).unwrap())
                .unwrap(),
            vec![ERR]
        );

        let invalid = RuidaTransferConfig {
            storage_verification_attempts: 0,
            ..RuidaTransferConfig::default()
        };
        assert!(matches!(
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), invalid),
            Err(RuidaTransferError::InvalidVerificationLimit)
        ));
        assert!(delete_document_command(0).is_err());
    }

    #[test]
    fn inconsistent_compiled_job_is_rejected_before_controller_io() {
        let mut job = compiled_job();
        job.clear_bytes.pop();
        let mut client =
            RuidaStorageClient::new(RuidaVirtualIo::rdc6442s(), RuidaTransferConfig::default())
                .unwrap();
        assert!(matches!(
            client.upload_job(&job),
            Err(RuidaTransferError::InvalidCompiledJob)
        ));
        assert_eq!(client.send_attempts, 0);
        assert!(client.io().controller().files().is_empty());
    }

    #[test]
    fn virtual_controller_enforces_observed_storage_limit() {
        let job = compiled_job();
        let codec = RuidaCodec::default();
        let mut io = RuidaVirtualIo::rdc6442s();
        for index in 0..MAX_CONTROLLER_FILES {
            let filename = format!("BB{index:06}");
            io.send(
                &codec
                    .encode_datagram(&file_transfer_command(&filename).unwrap())
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                codec
                    .decode_reply(&io.receive(Duration::ZERO).unwrap())
                    .unwrap(),
                vec![ACK]
            );
            io.send(&codec.encode_datagram(&job.clear_bytes).unwrap())
                .unwrap();
            assert_eq!(
                codec
                    .decode_reply(&io.receive(Duration::ZERO).unwrap())
                    .unwrap(),
                vec![ACK]
            );
        }
        assert_eq!(
            io.controller().files().len(),
            usize::from(MAX_CONTROLLER_FILES)
        );
        io.send(
            &codec
                .encode_datagram(&file_transfer_command("BBFULL").unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            codec
                .decode_reply(&io.receive(Duration::ZERO).unwrap())
                .unwrap(),
            vec![ERR]
        );

        let mut client = RuidaStorageClient::new(io, RuidaTransferConfig::default()).unwrap();
        assert!(matches!(
            client.upload_job(&job),
            Err(RuidaTransferError::StorageFull)
        ));
        assert!(!client.recovery_required());
    }

    #[derive(Debug)]
    struct ScriptedUsbPort {
        writes: Vec<Vec<u8>>,
        replies_on_write: VecDeque<Vec<u8>>,
        rx_bytes: VecDeque<u8>,
    }

    impl ScriptedUsbPort {
        fn new(replies_on_write: Vec<Vec<u8>>) -> Self {
            Self {
                writes: Vec::new(),
                replies_on_write: replies_on_write.into(),
                rx_bytes: VecDeque::new(),
            }
        }
    }

    impl RuidaUsbPort for ScriptedUsbPort {
        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.writes.push(bytes.to_vec());
            if let Some(reply) = self.replies_on_write.pop_front() {
                self.rx_bytes.extend(reply);
            }
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }

        fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> io::Result<usize> {
            let Some(byte) = self.rx_bytes.pop_front() else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "scripted USB port timed out",
                ));
            };
            buf[0] = byte;
            Ok(1)
        }

        fn clear_input(&mut self) -> io::Result<()> {
            self.rx_bytes.clear();
            Ok(())
        }
    }

    fn fast_usb_config() -> RuidaTransferConfig {
        RuidaTransferConfig {
            acknowledgement_timeout: Duration::from_millis(20),
            reply_timeout: Duration::from_millis(20),
            max_attempts: 2,
            storage_verification_attempts: 2,
            storage_verification_delay: Duration::ZERO,
        }
    }

    #[test]
    fn usb_probe_verifies_card_id_and_status_without_udp_checksum_or_ack() {
        let mut port = RuidaVirtualUsbPort::rdc6442s();
        port.set_max_read_chunk(1);
        let transport = RuidaUsbTransport::new(port);
        let mut client = RuidaStorageClient::new(transport, fast_usb_config()).unwrap();

        let probe = client.probe().unwrap();
        assert_eq!(probe.classification(), RuidaProbeClassification::Recognized);
        assert_eq!(probe.card_id, RDC6442S_CARD_ID);
        assert_eq!(probe.mainboard_version.as_deref(), Some("RDC6442S"));
        assert_eq!(probe.machine_status, Some(0));
        let target = probe.target.unwrap();
        assert_eq!(target, crate::RDC6442S_USB_TARGET);
        assert_eq!(target.transport, RUIDA_TRANSPORT_USB_SERIAL);
        assert_eq!(target.port, 0);

        // Verify raw scrambled USB framing: no 2-byte UDP checksum and no ENQ.
        let codec = RuidaCodec::default();
        let writes = client.io().port().written_frames();
        assert_eq!(writes.len(), 3);
        assert_eq!(
            writes[0],
            codec.swizzle(&memory_read_command(MEMORY_CARD_ID))
        );
        assert_eq!(writes[0].len(), 4);
        assert_eq!(
            writes[1],
            codec.swizzle(&memory_read_command(MEMORY_MAINBOARD_VERSION))
        );
        assert_eq!(
            writes[2],
            codec.swizzle(&memory_read_command(MEMORY_MACHINE_STATUS))
        );
    }

    #[test]
    fn usb_probe_uses_configured_magic_without_brute_forcing_other_keys() {
        let custom_magic = 0x11_u8;
        let custom_target = RuidaCompatibilityTarget {
            model: "RDC6445G",
            card_id: 0x1234_5678,
            transport: RUIDA_TRANSPORT_USB_SERIAL,
            port: 0,
            magic: custom_magic,
            known_machine_status_bits: KNOWN_MACHINE_STATUS_BITS,
        };
        let controller = RuidaVirtualController::for_target(custom_target, "RDC6445G-V1.0");
        let port = RuidaVirtualUsbPort::from_controller(controller.clone());
        let mut client = RuidaStorageClient::new(
            RuidaUsbTransport::with_magic(port, custom_magic),
            fast_usb_config(),
        )
        .unwrap();
        let card_id = client.connect().unwrap();
        assert_eq!(card_id, 0x1234_5678);
        let verified = client.verified_target().unwrap();
        assert_eq!(verified.model, "RDC6445G");
        assert_eq!(verified.transport, RUIDA_TRANSPORT_USB_SERIAL);
        assert_eq!(verified.magic, custom_magic);

        // Wrong magic key must fail after a single query and never brute-force.
        let wrong_port = RuidaVirtualUsbPort::from_controller(controller);
        let mut wrong_client =
            RuidaStorageClient::new(RuidaUsbTransport::new(wrong_port), fast_usb_config()).unwrap();
        let err = wrong_client.connect().unwrap_err();
        assert!(matches!(
            err,
            RuidaTransferError::UnexpectedReply(_)
                | RuidaTransferError::ControllerError
                | RuidaTransferError::ReplyTimeout
        ));
        assert_eq!(wrong_client.io().port().written_frames().len(), 1);
    }

    #[test]
    fn usb_probe_rejects_grbl_garbage_timeouts_and_missing_status() {
        for grbl_reply in [
            b"Grbl 1.1h ['$' for help]\r\n".to_vec(),
            b"error:1\r\n".to_vec(),
            b"ok\r\n".to_vec(),
            vec![0x00, 0xFF, 0x42, 0x13, 0x37],
        ] {
            let port = ScriptedUsbPort::new(vec![grbl_reply]);
            let mut client =
                RuidaStorageClient::new(RuidaUsbTransport::new(port), fast_usb_config()).unwrap();
            assert!(
                matches!(
                    client.connect(),
                    Err(RuidaTransferError::UnexpectedReply(_)
                        | RuidaTransferError::ControllerError)
                ),
                "non-Ruida serial bytes must be rejected"
            );
        }

        // Silent port times out cleanly.
        let silent = ScriptedUsbPort::new(Vec::new());
        let mut silent_client =
            RuidaStorageClient::new(RuidaUsbTransport::new(silent), fast_usb_config()).unwrap();
        assert!(matches!(
            silent_client.connect(),
            Err(RuidaTransferError::ReplyTimeout)
        ));

        // Even if card-ID reply matches RDC6442S, missing machine-status reply
        // must prevent treating the serial port as Ruida.
        let codec = RuidaCodec::default();
        let card_id_reply = codec
            .encode_reply(&crate::memory_reply(MEMORY_CARD_ID, RDC6442S_CARD_ID).unwrap())
            .unwrap();
        let partial_port = ScriptedUsbPort::new(vec![card_id_reply, Vec::new(), Vec::new()]);
        let mut partial_client =
            RuidaStorageClient::new(RuidaUsbTransport::new(partial_port), fast_usb_config())
                .unwrap();
        let err = partial_client.connect().unwrap_err();
        assert!(matches!(err, RuidaTransferError::UnknownVariant { .. }));
    }

    #[test]
    fn usb_upload_preserves_grayscale_perforation_and_cleans_up_controller_file() {
        use beambench_planner::{
            DirectionMode, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
        };

        let plan = ExecutionPlan {
            id: Default::default(),
            project_id: Default::default(),
            revision_hash: "ruida-usb-depth-test".to_string(),
            created_at: Default::default(),
            bounds: Bounds::new(Point2D::new(1.0, 1.0), Point2D::new(20.0, 12.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments: vec![
                PlanSegment::Raster {
                    wait: Default::default(),
                    scanlines: vec![Scanline {
                        y_mm: 2.0,
                        runs: vec![ScanRun {
                            start_x_mm: 1.0,
                            end_x_mm: 5.0,
                            power_values: vec![32, 128, 220, 255],
                        }]
                        .into(),
                        direction: ScanDirection::LeftToRight,
                    }],
                    line_interval_mm: 0.1,
                    direction_mode: DirectionMode::Bidirectional,
                    power_mode: PowerMode::Grayscale,
                    speed_mm_min: 3_000.0,
                    layer_id: "raster-layer".to_string(),
                    cut_entry_id: "raster-cut".to_string(),
                    scan_angle_deg: 0.0,
                    scan_origin: Point2D::new(0.0, 0.0),
                    overscan_mm: 0.5,
                    outlines: Vec::new(),
                    scan_axis: ScanAxis::Horizontal,
                    power_max_percent: 70.0,
                    power_min_percent: 15.0,
                    dot_width_correction_mm: 0.0,
                    ramp_length_mm: 0.0,
                    x_pixel_mm: 1.0,
                    depth_pass: None,
                },
                PlanSegment::Vector {
                    wait: Default::default(),
                    polyline: vec![Point2D::new(1.0, 5.0), Point2D::new(20.0, 5.0)],
                    closed: false,
                    power_percent: 55.0,
                    speed_mm_min: 1_200.0,
                    layer_id: "perf-layer".to_string(),
                    cut_entry_id: "perf-cut".to_string(),
                    perforation_enabled: true,
                    perforation_on_ms: 4.0,
                    perforation_off_ms: 2.0,
                    source_object_id: None,
                    source_subpath_index: None,
                },
            ],
            layer_order: vec!["raster-layer".to_string(), "perf-layer".to_string()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        };
        let job = compile_ruida_job(&plan, &RuidaCompilationConfig::default()).unwrap();

        let mut port = RuidaVirtualUsbPort::rdc6442s();
        port.set_max_read_chunk(1);
        let mut client =
            RuidaStorageClient::new(RuidaUsbTransport::new(port), fast_usb_config()).unwrap();

        let receipt = client.upload_job(&job).unwrap();
        assert_eq!(receipt.controller_card_id(), RDC6442S_CARD_ID);
        assert_eq!(receipt.clear_byte_len(), job.clear_bytes.len());
        assert_eq!(
            client
                .io()
                .port()
                .controller()
                .file(&receipt.file().name)
                .unwrap()
                .clear_bytes,
            job.clear_bytes
        );

        client.delete_receipt(&receipt).unwrap();
        assert!(client.list_files().unwrap().is_empty());
    }

    #[test]
    fn usb_write_disconnect_and_read_eof_fail_closed() {
        let job = compiled_job();
        let mut client = RuidaStorageClient::new(
            RuidaUsbTransport::new(RuidaVirtualUsbPort::rdc6442s()),
            fast_usb_config(),
        )
        .unwrap();
        client.connect().unwrap();

        // Inject disconnect during chunk write after begin_upload.
        let mut cursor = client.begin_upload(&job).unwrap();
        client.advance_upload(&job, &mut cursor, 1).unwrap(); // AnnounceFile
        client
            .io_mut()
            .port_mut()
            .fail_next_write(io::ErrorKind::BrokenPipe);
        assert!(matches!(
            client.advance_upload(&job, &mut cursor, 1),
            Err(RuidaTransferError::Io(ref error)) if error.kind() == io::ErrorKind::BrokenPipe
        ));
        assert!(client.recovery_required());
        assert!(matches!(
            client.list_files(),
            Err(RuidaTransferError::RecoveryRequired)
        ));

        // Inject EOF on read during status/file listing.
        let mut eof_client = RuidaStorageClient::new(
            RuidaUsbTransport::new(RuidaVirtualUsbPort::rdc6442s()),
            fast_usb_config(),
        )
        .unwrap();
        eof_client.connect().unwrap();
        eof_client.io_mut().port_mut().set_drop_replies(true);
        eof_client.io_mut().port_mut().set_eof_on_read(true);
        assert!(matches!(
            eof_client.list_files(),
            Err(RuidaTransferError::Io(ref error)) if error.kind() == io::ErrorKind::UnexpectedEof
        ));
    }

    #[test]
    fn usb_stalled_cts_write_times_out_within_bounded_deadline() {
        let cts_ready = Arc::new(AtomicBool::new(false));
        let port = RuidaVirtualUsbPort::rdc6442s().with_cts_line(Arc::clone(&cts_ready));
        let mut transport =
            RuidaUsbTransport::new(port).with_write_timeout(Duration::from_millis(80));
        let codec = RuidaCodec::default();
        let config = RuidaTransferConfig::default();
        let payload = vec![0xD8_u8; RUIDA_USB_WRITE_CHUNK_BYTES * 3];
        let mut attempts = 0;

        let started = Instant::now();
        let err = transport
            .exchange(
                codec,
                &config,
                &payload,
                RuidaReplyExpectation::None,
                &mut attempts,
            )
            .expect_err("CTS-low USB write MUST time out within bounded deadline");
        let elapsed = started.elapsed();

        assert!(
            matches!(err, RuidaTransferError::Io(ref io_err) if io_err.kind() == io::ErrorKind::TimedOut),
            "expected TimedOut, got {err:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(60) && elapsed < Duration::from_millis(500),
            "CTS timeout took unexpected duration: {elapsed:?}"
        );
        assert_eq!(attempts, 0);
        assert!(
            transport.port().output_clear_count() >= 1,
            "stalled write timeout must clear output buffer"
        );
    }

    #[test]
    fn usb_stop_requested_aborts_stalled_write_and_allows_immediate_stop_command() {
        let cts_ready = Arc::new(AtomicBool::new(false));
        let port = RuidaVirtualUsbPort::rdc6442s().with_cts_line(Arc::clone(&cts_ready));
        let mut transport = RuidaUsbTransport::new(port).with_write_timeout(Duration::from_secs(5));
        let stop_flag = transport.stop_flag();
        let codec = RuidaCodec::default();
        let config = RuidaTransferConfig::default();
        let payload = vec![0xD8_u8; RUIDA_USB_WRITE_CHUNK_BYTES * 2];
        let mut attempts = 0;

        let stopper_flag = Arc::clone(&stop_flag);
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            stopper_flag.store(true, Ordering::Release);
        });

        let started = Instant::now();
        let err = transport
            .exchange(
                codec,
                &config,
                &payload,
                RuidaReplyExpectation::None,
                &mut attempts,
            )
            .expect_err("stop_requested MUST abort stalled USB write");
        let elapsed = started.elapsed();
        stopper.join().expect("stopper thread");

        assert!(
            matches!(err, RuidaTransferError::Io(ref io_err) if io_err.kind() == io::ErrorKind::Interrupted),
            "expected Interrupted, got {err:?}"
        );
        assert!(
            elapsed < Duration::from_millis(200),
            "stop_requested took too long to abort stalled USB write: {elapsed:?}"
        );
        assert!(
            transport.port().output_clear_count() >= 1,
            "aborted write must clear output buffer"
        );

        // Once stop_requested is cleared and CTS is ready, a Stop command runs immediately.
        cts_ready.store(true, Ordering::Release);
        transport.clear_stop();
        let stop_cmd = crate::process_control_command(crate::RuidaProcessAction::Stop);
        transport
            .exchange(
                codec,
                &config,
                &stop_cmd,
                RuidaReplyExpectation::None,
                &mut attempts,
            )
            .expect("follow-up Stop command should succeed immediately");
        assert_eq!(attempts, 1);
    }

    #[test]
    fn usb_stop_requested_aborts_blocked_read_promptly() {
        let mut port = RuidaVirtualUsbPort::rdc6442s();
        port.set_drop_replies(true);
        port.set_read_sleep_on_empty(true);
        let mut transport = RuidaUsbTransport::new(port);
        let stop_flag = transport.stop_flag();
        let codec = RuidaCodec::default();
        let config = RuidaTransferConfig {
            reply_timeout: Duration::from_secs(5),
            ..RuidaTransferConfig::default()
        };
        let mut attempts = 0;

        let stopper_flag = Arc::clone(&stop_flag);
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            stopper_flag.store(true, Ordering::Release);
        });

        let started = Instant::now();
        let err = transport
            .exchange(
                codec,
                &config,
                &memory_read_command(MEMORY_MACHINE_STATUS),
                RuidaReplyExpectation::MemoryValue(MEMORY_MACHINE_STATUS),
                &mut attempts,
            )
            .expect_err("stop_requested MUST abort blocked USB read");
        let elapsed = started.elapsed();
        stopper.join().expect("stopper thread");

        assert!(
            matches!(err, RuidaTransferError::Io(ref io_err) if io_err.kind() == io::ErrorKind::Interrupted),
            "expected Interrupted, got {err:?}"
        );
        assert!(
            elapsed < Duration::from_millis(200),
            "stop_requested took too long to abort blocked USB read: {elapsed:?}"
        );
    }
}
