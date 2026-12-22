//! Binary field codec and pure-Rust ZMTP 3.1 NULL framing for Aliencell Wi-Fi.
//!
//! Provenance: Wire format, binary field encoding/decoding, ZMTP 3.1 NULL handshake,
//! and MD5 upload checksum adapted from MIT-licensed PiLight
//! (`src-tauri/src/aliencell.rs`, commit `1aed62f`).

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use crate::AliencellDeviceInfo;
use crate::error::{AliencellError, AliencellResult};

/// Maximum permitted ZMTP frame payload size (64 MiB).
pub const MAX_ZMTP_FRAME_BYTES: u64 = 64 << 20;

/// Event code published on port 6699 when the controller refuses a task because it is not ready.
pub const EVENT_REFUSED: i32 = 0x1731e7;

/// ZMTP frame flag: more frames follow in this multipart message.
pub const ZMTP_FLAG_MORE: u8 = 0x01;
/// ZMTP frame flag: 8-byte big-endian payload length instead of 1-byte length.
pub const ZMTP_FLAG_LONG: u8 = 0x02;
/// ZMTP frame flag: command frame (`READY`, `PING`, `PONG`, `SUBSCRIBE`, etc.).
pub const ZMTP_FLAG_COMMAND: u8 = 0x04;

/// A typed value to encode in an Aliencell request or reply field list.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Str(String),
    I32(i32),
    I64(i64),
    F64(f64),
    Obj(Vec<(String, Val)>),
}

fn put_u16_len(out: &mut Vec<u8>, len: usize) {
    let clamped = u16::try_from(len).unwrap_or(u16::MAX);
    out.extend_from_slice(&clamped.to_le_bytes());
}

fn put_fields(out: &mut Vec<u8>, fields: &[(String, Val)]) {
    put_u16_len(out, fields.len());
    for (name, value) in fields {
        put_u16_len(out, name.len());
        out.extend_from_slice(name.as_bytes());
        let mut encoded = Vec::new();
        match value {
            Val::Str(text) => {
                put_u16_len(&mut encoded, text.len());
                encoded.extend_from_slice(text.as_bytes());
            }
            Val::I32(n) => encoded.extend_from_slice(&n.to_le_bytes()),
            Val::I64(n) => encoded.extend_from_slice(&n.to_le_bytes()),
            Val::F64(n) => encoded.extend_from_slice(&n.to_le_bytes()),
            Val::Obj(nested) => put_fields(&mut encoded, nested),
        }
        put_u16_len(out, encoded.len());
        out.extend_from_slice(&encoded);
    }
}

/// Encodes a named Aliencell message body (request or PUB feed report).
pub fn encode(name: &str, fields: &[(String, Val)]) -> Vec<u8> {
    let mut out = Vec::new();
    put_u16_len(&mut out, name.len());
    out.extend_from_slice(name.as_bytes());
    put_fields(&mut out, fields);
    out
}

/// Encodes an Aliencell reply body (empty message name + 2-byte status header + fields).
pub fn encode_reply(fields: &[(String, Val)]) -> Vec<u8> {
    let mut out = vec![0u8, 0u8, 0u8, 0u8];
    put_fields(&mut out, fields);
    out
}

/// Decoded raw Aliencell field list; fields are interpreted on demand with bounds checks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields(pub Vec<(String, Vec<u8>)>);

impl Fields {
    /// Parses a binary field list without panicking on malformed or truncated payloads.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let read_u16 = |offset: usize| -> Option<usize> {
            let slice = bytes.get(offset..offset.checked_add(2)?)?;
            Some(u16::from_le_bytes([slice[0], slice[1]]) as usize)
        };
        let count = read_u16(0)?;
        let mut cursor = 2usize;
        // Cap pre-allocation so a malicious length prefix cannot cause huge allocations.
        let mut out = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            let name_len = read_u16(cursor)?;
            let name_start = cursor.checked_add(2)?;
            let name_end = name_start.checked_add(name_len)?;
            let name = String::from_utf8_lossy(bytes.get(name_start..name_end)?).into_owned();
            cursor = name_end;

            let val_len = read_u16(cursor)?;
            let val_start = cursor.checked_add(2)?;
            let val_end = val_start.checked_add(val_len)?;
            let val = bytes.get(val_start..val_end)?.to_vec();
            out.push((name, val));
            cursor = val_end;
        }
        Some(Self(out))
    }

    pub fn raw(&self, name: &str) -> Option<&[u8]> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_slice())
    }

    pub fn obj(&self, name: &str) -> Option<Self> {
        Self::parse(self.raw(name)?)
    }

    pub fn f64(&self, name: &str) -> Option<f64> {
        let bytes: [u8; 8] = self.raw(name)?.try_into().ok()?;
        let val = f64::from_le_bytes(bytes);
        val.is_finite().then_some(val)
    }

    pub fn i32(&self, name: &str) -> Option<i32> {
        let bytes: [u8; 4] = self.raw(name)?.try_into().ok()?;
        Some(i32::from_le_bytes(bytes))
    }

    pub fn i64(&self, name: &str) -> Option<i64> {
        let bytes: [u8; 8] = self.raw(name)?.try_into().ok()?;
        Some(i64::from_le_bytes(bytes))
    }

    /// Reads an untyped numeric field that may be encoded as `i32`, `f64`, or `i64`.
    pub fn num(&self, name: &str) -> Option<f64> {
        match self.raw(name)?.len() {
            4 => self.i32(name).map(f64::from),
            8 => {
                if let Some(f) = self.f64(name)
                    && (f == 0.0 || (1e-9..1e12).contains(&f.abs()))
                {
                    return Some(f);
                }
                self.i64(name).map(|v| v as f64)
            }
            _ => None,
        }
    }

    pub fn str(&self, name: &str) -> Option<String> {
        let bytes = self.raw(name)?;
        let header = bytes.get(..2)?;
        let len = u16::from_le_bytes([header[0], header[1]]) as usize;
        if len.checked_add(2)? != bytes.len() {
            return None;
        }
        Some(String::from_utf8_lossy(bytes.get(2..)?).into_owned())
    }
}

/// Decodes a message body into `(name, fields)`. Reply messages have an empty name.
pub fn decode(body: &[u8]) -> Option<(String, Fields)> {
    let header = body.get(..2)?;
    let name_len = u16::from_le_bytes([header[0], header[1]]) as usize;
    let name_end = 2usize.checked_add(name_len)?;
    let name = String::from_utf8_lossy(body.get(2..name_end)?).into_owned();
    let rest = body.get(name_end..)?;
    let payload = if name.is_empty() {
        rest.get(2..)?
    } else {
        rest
    };
    Some((name, Fields::parse(payload)?))
}

/// Extracts `i32` event codes from a decoded `Events` report.
pub fn event_codes(fields: &Fields) -> Vec<i32> {
    let Some(events) = fields.obj("d.events") else {
        return Vec::new();
    };
    let Some(data) = events.raw("d.data") else {
        return Vec::new();
    };
    let Some(payload) = data.get(2..) else {
        return Vec::new();
    };
    payload
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| i32::from_le_bytes(*chunk))
        .collect()
}

/// Extracts [`AliencellDeviceInfo`] from a `GetAllInfo` reply's decoded fields.
pub fn read_device_info(fields: &Fields) -> AliencellDeviceInfo {
    let basics = fields.obj("d.basics").unwrap_or_default();
    let laser = basics.obj("d.laser_info").unwrap_or_default();
    let raw_state = fields
        .obj("d.status")
        .or_else(|| basics.obj("d.status"))
        .and_then(|status| status.i32("d.state"))
        .unwrap_or(-1);

    AliencellDeviceInfo {
        name: basics.str("d.dev_name").unwrap_or_default(),
        firmware_version: basics.str("d.firmware_version").unwrap_or_default(),
        laser_model: laser.str("d.model").unwrap_or_default(),
        cross_offset: (
            laser.num("d.indicator_offset_x").unwrap_or(0.0),
            laser.num("d.indicator_offset_y").unwrap_or(0.0),
        ),
        raw_state,
    }
}

/// Generates relative G-code for tracing a rectangular frame with the red cross (`border.gcode`).
pub fn border_gcode(width_mm: f64, height_mm: f64, feed_mm_per_min: f64) -> String {
    let format_mm = |value: f64| -> String {
        let rounded = (value * 1000.0).round() / 1000.0;
        let text = format!("{rounded:.3}");
        let trimmed = text.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" || trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let w = format_mm(width_mm.max(0.0));
    let h = format_mm(height_mm.max(0.0));
    let f = format_mm(feed_mm_per_min.max(1.0));
    format!(
        "G00 G17 G40 G21 G54 G90\nG91\nG1X{w}F{f}\nG1Y{h}F{f}\nG1X-{w}F{f}\nG1Y-{h}F{f}\nG90\nM2\n"
    )
}

/// Pure-Rust ZMTP 3.1 NULL-mechanism socket supporting `REQ`, `SUB`, `ROUTER`/`REP`, and `PUB`.
pub struct ZmtpSocket {
    stream: TcpStream,
    /// Buffered unread bytes retained across read timeouts so split frames reassemble cleanly.
    buf: Vec<u8>,
    /// Accumulated frames of an in-progress multipart ZMTP message.
    frames: Vec<Vec<u8>>,
}

impl ZmtpSocket {
    /// Connects to a ZMTP 3.1 NULL endpoint as a client socket (`"REQ"` or `"SUB"`).
    pub fn connect(
        addr: &SocketAddr,
        socket_type: &str,
        connect_timeout: Duration,
        read_timeout: Duration,
    ) -> AliencellResult<Self> {
        let stream = TcpStream::connect_timeout(addr, connect_timeout).map_err(|source| {
            AliencellError::Connect {
                host: addr.ip().to_string(),
                port: addr.port(),
                source,
            }
        })?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(read_timeout));
        let _ = stream.set_write_timeout(Some(read_timeout));

        let mut socket = Self {
            stream,
            buf: Vec::new(),
            frames: Vec::new(),
        };
        socket.exchange_greeting()?;

        let mut ready = vec![5u8];
        ready.extend_from_slice(b"READY");
        push_zmtp_property(&mut ready, "Socket-Type", socket_type.as_bytes());
        if socket_type == "REQ" {
            push_zmtp_property(&mut ready, "Identity", b"");
        }
        socket.send_frame(ZMTP_FLAG_COMMAND, &ready)?;

        let (flags, body) = socket.read_frame()?;
        if flags & ZMTP_FLAG_COMMAND == 0 || body.get(1..6) != Some(b"READY") {
            return Err(AliencellError::Protocol(
                "controller did not complete ZMTP READY handshake".to_string(),
            ));
        }
        Ok(socket)
    }

    /// Accepts a ZMTP 3.1 NULL connection on the server side (`"ROUTER"`, `"REP"`, or `"PUB"`).
    pub fn accept_server(
        stream: TcpStream,
        socket_type: &str,
        read_timeout: Option<Duration>,
    ) -> AliencellResult<Self> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(read_timeout);
        let _ = stream.set_write_timeout(read_timeout);

        let mut socket = Self {
            stream,
            buf: Vec::new(),
            frames: Vec::new(),
        };
        socket.exchange_greeting()?;

        let (flags, body) = socket.read_frame()?;
        if flags & ZMTP_FLAG_COMMAND == 0 || body.get(1..6) != Some(b"READY") {
            return Err(AliencellError::Protocol(
                "client did not send ZMTP READY command".to_string(),
            ));
        }

        let mut ready = vec![5u8];
        ready.extend_from_slice(b"READY");
        push_zmtp_property(&mut ready, "Socket-Type", socket_type.as_bytes());
        socket.send_frame(ZMTP_FLAG_COMMAND, &ready)?;
        Ok(socket)
    }

    fn exchange_greeting(&mut self) -> AliencellResult<()> {
        let mut greeting = Vec::with_capacity(64);
        greeting.extend_from_slice(&[0xff, 0, 0, 0, 0, 0, 0, 0, 1, 0x7f, 3, 1]);
        greeting.extend_from_slice(b"NULL");
        greeting.resize(64, 0);
        self.stream.write_all(&greeting)?;

        let mut peer = [0u8; 64];
        self.stream
            .read_exact(&mut peer)
            .map_err(|err| match err.kind() {
                ErrorKind::TimedOut | ErrorKind::WouldBlock => AliencellError::Timeout,
                ErrorKind::UnexpectedEof => AliencellError::ConnectionClosed,
                _ => AliencellError::Protocol(format!("failed to read ZMTP greeting: {err}")),
            })?;
        if peer[0] != 0xff || (peer[9] & 1) != 1 || peer[10] < 3 {
            return Err(AliencellError::Protocol(
                "remote endpoint does not speak ZMTP 3.x".to_string(),
            ));
        }
        Ok(())
    }

    /// Sends one raw ZMTP frame.
    pub fn send_frame(&mut self, flags: u8, body: &[u8]) -> AliencellResult<()> {
        let mut frame = Vec::with_capacity(body.len().saturating_add(9));
        if body.len() > 255 {
            frame.push(flags | ZMTP_FLAG_LONG);
            frame.extend_from_slice(&(body.len() as u64).to_be_bytes());
        } else {
            frame.push(flags & !ZMTP_FLAG_LONG);
            frame.push(body.len() as u8);
        }
        frame.extend_from_slice(body);
        self.stream.write_all(&frame)?;
        Ok(())
    }

    /// Sends a ZMTP `PING` command frame with the given 2-byte TTL and optional context bytes.
    pub fn send_ping(&mut self, ttl: u16, context: &[u8]) -> AliencellResult<()> {
        let mut cmd = Vec::with_capacity(7 + context.len());
        cmd.push(4u8);
        cmd.extend_from_slice(b"PING");
        cmd.extend_from_slice(&ttl.to_be_bytes());
        cmd.extend_from_slice(context);
        self.send_frame(ZMTP_FLAG_COMMAND, &cmd)
    }

    /// Sends a `REQ` multipart message (empty delimiter frame followed by payload frame).
    pub fn send_request(&mut self, body: &[u8]) -> AliencellResult<()> {
        self.send_frame(ZMTP_FLAG_MORE, &[])?;
        self.send_frame(0x00, body)
    }

    /// Sends a `REP`/`ROUTER` multipart reply (empty delimiter frame followed by payload frame).
    pub fn send_reply(&mut self, body: &[u8]) -> AliencellResult<()> {
        self.send_frame(ZMTP_FLAG_MORE, &[])?;
        self.send_frame(0x00, body)
    }

    /// Sends a ZMTP 3.1 `SUBSCRIBE` command with an empty prefix (all topics).
    pub fn subscribe_all(&mut self) -> AliencellResult<()> {
        let mut cmd = vec![9u8];
        cmd.extend_from_slice(b"SUBSCRIBE");
        self.send_frame(ZMTP_FLAG_COMMAND, &cmd)
    }

    /// Updates the read timeout on the underlying TCP socket.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) {
        let _ = self.stream.set_read_timeout(timeout);
    }

    fn fill(&mut self, required: usize) -> AliencellResult<()> {
        let mut chunk = [0u8; 16 * 1024];
        while self.buf.len() < required {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(AliencellError::ConnectionClosed),
                Ok(read) => self.buf.extend_from_slice(&chunk[..read]),
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                    return Err(AliencellError::Timeout);
                }
                Err(err) => return Err(AliencellError::Io(err)),
            }
        }
        Ok(())
    }

    /// Reads one raw ZMTP frame, enforcing the 64 MiB frame size limit without panicking.
    pub fn read_frame(&mut self) -> AliencellResult<(u8, Vec<u8>)> {
        self.fill(2)?;
        let flags = *self
            .buf
            .first()
            .ok_or_else(|| AliencellError::Protocol("missing ZMTP flags byte".to_string()))?;
        let (header_len, payload_len_u64) = if flags & ZMTP_FLAG_LONG != 0 {
            self.fill(9)?;
            let len_slice = self.buf.get(1..9).ok_or_else(|| {
                AliencellError::Protocol("truncated 8-byte ZMTP frame length".to_string())
            })?;
            let len_bytes: [u8; 8] = len_slice.try_into().map_err(|_| {
                AliencellError::Protocol("invalid 8-byte ZMTP frame length".to_string())
            })?;
            (9usize, u64::from_be_bytes(len_bytes))
        } else {
            let len_byte = *self.buf.get(1).ok_or_else(|| {
                AliencellError::Protocol("truncated 1-byte ZMTP frame length".to_string())
            })?;
            (2usize, u64::from(len_byte))
        };

        if payload_len_u64 > MAX_ZMTP_FRAME_BYTES {
            return Err(AliencellError::FrameTooLarge {
                size: payload_len_u64,
            });
        }
        let payload_len =
            usize::try_from(payload_len_u64).map_err(|_| AliencellError::FrameTooLarge {
                size: payload_len_u64,
            })?;
        let end = header_len
            .checked_add(payload_len)
            .ok_or(AliencellError::FrameTooLarge {
                size: payload_len_u64,
            })?;
        self.fill(end)?;
        let body = self
            .buf
            .get(header_len..end)
            .ok_or_else(|| AliencellError::Protocol("truncated ZMTP frame body".to_string()))?
            .to_vec();
        self.buf.drain(..end);
        Ok((flags, body))
    }

    /// Reads the next complete ZMTP data message, transparently replying to `PING` commands.
    pub fn read_message(&mut self) -> AliencellResult<Vec<Vec<u8>>> {
        loop {
            let (flags, body) = self.read_frame()?;
            if flags & ZMTP_FLAG_COMMAND != 0 {
                if body.first() == Some(&4) && body.get(1..5) == Some(b"PING") {
                    let mut pong = Vec::with_capacity(5 + body.len().saturating_sub(7));
                    pong.push(4u8);
                    pong.extend_from_slice(b"PONG");
                    if let Some(ctx) = body.get(7..) {
                        pong.extend_from_slice(ctx);
                    }
                    self.send_frame(ZMTP_FLAG_COMMAND, &pong)?;
                }
                continue;
            }
            self.frames.push(body);
            if flags & ZMTP_FLAG_MORE == 0 {
                return Ok(std::mem::take(&mut self.frames));
            }
        }
    }
}

fn push_zmtp_property(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    let name_len = u8::try_from(name.len()).unwrap_or(u8::MAX);
    out.push(name_len);
    out.extend_from_slice(&name.as_bytes()[..usize::from(name_len)]);
    let value_len = u32::try_from(value.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&value_len.to_be_bytes());
    out.extend_from_slice(&value[..value_len as usize]);
}

/// Computes the lowercase hex MD5 digest required for Aliencell HTTP multipart `S-File-MD5`.
pub fn md5_hex(data: &[u8]) -> String {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut a0 = 0x67452301u32;
    let mut b0 = 0xefcdab89u32;
    let mut c0 = 0x98badcfeu32;
    let mut d0 = 0x10325476u32;

    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());

    for block in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (slot, word) in m.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_le_bytes(*word);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let temp = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(temp.rotate_left(SHIFTS[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut hex = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
        }
    }
    hex
}
