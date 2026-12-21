//! xTool V2 binary wire framing, CRC-16/ARC checksums, and file-stream packet helpers.
//!
//! Portions adapted from MIT-licensed PiLight (`crates/xtool/src/v2.rs`, commit `1aed62f`).
//! Copyright (c) 2026 PiLight Developers.
//!
//! Each WebSocket binary message carries a 10-byte xTool header followed by its payload:
//!
//! `0xBA 0xBE | len(3, big-endian) | type(1) | crc16(body) | crc16(header[0..8]) | body`
//!
//! - `type = 0x04` (`T_JSON`): UTF-8 JSON request, response, or notification.
//! - `type = 0xA1` (`T_FILE`): file-stream traffic on X1 / F2 Ultra / P3 (`crc16(body) == 0`).
//! - `type = 0x21` (`T_BEAT`): file-stream keepalive (`0x02`) and P2S file-stream replies.

use std::io::{self, Read, Seek};

use md5::{Digest, Md5};
use thiserror::Error;

/// Default TLS WebSocket port for xTool V2 controllers.
pub const V2_PORT: u16 = 28900;

/// Leading magic bytes of every xTool V2 frame header.
pub const MAGIC_0: u8 = 0xBA;
pub const MAGIC_1: u8 = 0xBE;

/// Fixed frame header length in bytes.
pub const HEADER_LEN: usize = 10;

/// Maximum payload length representable in the 3-byte big-endian length field.
pub const MAX_BODY_LEN: usize = 0x00FF_FFFF;

/// Frame type for JSON instruction/event payloads.
pub const T_JSON: u8 = 0x04;
/// Frame type for file-stream transfers on X1 / F2 Ultra / P3.
pub const T_FILE: u8 = 0xA1;
/// Frame type for file-stream keepalive pings and P2S file-stream traffic.
pub const T_BEAT: u8 = 0x21;

/// Single-byte keepalive payload sent on the `file_stream` socket.
pub const BEAT: u8 = 0x02;
/// Single-byte keepalive reply sent by the laser on the `file_stream` socket.
pub const BEAT_ANSWER: u8 = 0x82;

/// File-stream opcode for a chunk read request (`01 <ch> <offset:5> <len:3>`).
pub const FILE_REQ_OP: u8 = 0x01;
/// File-stream opcode for a chunk data payload (`81 <ch> <offset:5> <bytes...>`).
pub const FILE_DATA_OP: u8 = 0x81;

/// Errors returned when validating or constructing xTool V2 binary frames.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FrameError {
    #[error("xTool V2 frame body length {len} exceeds 24-bit maximum ({MAX_BODY_LEN})")]
    BodyTooLarge { len: usize },
    #[error("invalid xTool V2 frame magic bytes: 0x{b0:02X} 0x{b1:02X}")]
    InvalidMagic { b0: u8, b1: u8 },
    #[error("xTool V2 header CRC mismatch: expected 0x{expected:04X}, got 0x{actual:04X}")]
    HeaderCrcMismatch { expected: u16, actual: u16 },
    #[error(
        "xTool V2 body CRC mismatch for type 0x{frame_type:02X}: expected 0x{expected:04X}, got 0x{actual:04X}"
    )]
    BodyCrcMismatch {
        frame_type: u8,
        expected: u16,
        actual: u16,
    },
    #[error("xTool V2 frame is truncated: need {needed} bytes, have {available}")]
    Truncated { needed: usize, available: usize },
}

/// Returns true if `ty` is a valid file-stream message type from the laser.
///
/// X1, F2 Ultra, and P3 send file-stream requests/data/beat-answers with `0xA1` (`T_FILE`),
/// while P2S sends them with `0x21` (`T_BEAT`). Accepting both is required for P2S compatibility.
#[inline]
pub fn is_file_frame_type(ty: u8) -> bool {
    ty == T_FILE || ty == T_BEAT
}

/// Standard CRC-16/ARC checksum (polynomial `0x8005`, init `0x0000`, reflected input/output, no final XOR).
///
/// Standard check value: `crc16_arc(b"123456789") == 0xBB3D`.
pub fn crc16_arc(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= (b.reverse_bits() as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc.reverse_bits()
}

/// Wrap `body` in a 10-byte xTool V2 header.
///
/// For `T_FILE` (`0xA1`) frames the body CRC field is written as `0x0000` (payload integrity is
/// verified by the transfer MD5). For all other types (`T_JSON`, `T_BEAT`, etc.), the body CRC
/// is `crc16_arc(body)`.
///
/// # Panics
/// Panics if `body.len() > MAX_BODY_LEN` (16 MiB - 1). Prefer [`try_frame`] for untrusted lengths.
pub fn frame(type_byte: u8, body: &[u8]) -> Vec<u8> {
    assert!(
        body.len() <= MAX_BODY_LEN,
        "xTool V2 frame body length {} exceeds 24-bit max {}",
        body.len(),
        MAX_BODY_LEN
    );
    encode_frame_unchecked(type_byte, body)
}

/// Fallible variant of [`frame`] that checks the 24-bit length limit instead of panicking.
pub fn try_frame(type_byte: u8, body: &[u8]) -> Result<Vec<u8>, FrameError> {
    if body.len() > MAX_BODY_LEN {
        return Err(FrameError::BodyTooLarge { len: body.len() });
    }
    Ok(encode_frame_unchecked(type_byte, body))
}

fn encode_frame_unchecked(type_byte: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.push(MAGIC_0);
    out.push(MAGIC_1);
    let len = body.len() as u32;
    out.extend_from_slice(&len.to_be_bytes()[1..]);
    out.push(type_byte);
    let body_crc = if type_byte == T_FILE {
        0
    } else {
        crc16_arc(body)
    };
    out.extend_from_slice(&body_crc.to_be_bytes());
    let hdr_crc = crc16_arc(&out[0..8]);
    out.extend_from_slice(&hdr_crc.to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// Parse one xTool V2 frame from the front of `buf`.
///
/// Returns `Some((type_byte, body, bytes_consumed))` if a complete frame with valid magic is
/// present at the front of `buf`, or `None` if `buf` is incomplete or does not start with
/// `0xBA 0xBE`. Use [`parse_frame_verified`] or [`verify_frame_crc`] to also validate CRCs.
pub fn parse_frame(buf: &[u8]) -> Option<(u8, Vec<u8>, usize)> {
    if buf.len() < HEADER_LEN || buf[0] != MAGIC_0 || buf[1] != MAGIC_1 {
        return None;
    }
    let len = ((buf[2] as usize) << 16) | ((buf[3] as usize) << 8) | buf[4] as usize;
    let total = HEADER_LEN.checked_add(len)?;
    if buf.len() < total {
        return None;
    }
    Some((buf[5], buf[HEADER_LEN..total].to_vec(), total))
}

/// Verify the magic, length, header CRC-16/ARC, and body CRC-16/ARC of a single complete frame.
pub fn verify_frame_crc(raw: &[u8]) -> Result<(), FrameError> {
    if raw.len() < 2 {
        return Err(FrameError::Truncated {
            needed: HEADER_LEN,
            available: raw.len(),
        });
    }
    if raw[0] != MAGIC_0 || raw[1] != MAGIC_1 {
        return Err(FrameError::InvalidMagic {
            b0: raw[0],
            b1: raw[1],
        });
    }
    if raw.len() < HEADER_LEN {
        return Err(FrameError::Truncated {
            needed: HEADER_LEN,
            available: raw.len(),
        });
    }
    let len = ((raw[2] as usize) << 16) | ((raw[3] as usize) << 8) | raw[4] as usize;
    let total = HEADER_LEN
        .checked_add(len)
        .ok_or(FrameError::BodyTooLarge { len })?;
    if raw.len() < total {
        return Err(FrameError::Truncated {
            needed: total,
            available: raw.len(),
        });
    }

    let expected_hdr_crc = crc16_arc(&raw[0..8]);
    let actual_hdr_crc = u16::from_be_bytes([raw[8], raw[9]]);
    if expected_hdr_crc != actual_hdr_crc {
        return Err(FrameError::HeaderCrcMismatch {
            expected: expected_hdr_crc,
            actual: actual_hdr_crc,
        });
    }

    let frame_type = raw[5];
    let header_body_crc = u16::from_be_bytes([raw[6], raw[7]]);
    let body = &raw[HEADER_LEN..total];
    // File frames (0xA1) omit the body CRC (0x0000); P2S also sends file-stream frames as 0x21
    // with either a zero body CRC or a real CRC-16/ARC depending on payload kind.
    let must_check_body_crc = match frame_type {
        T_FILE => header_body_crc != 0,
        T_BEAT => header_body_crc != 0,
        _ => true,
    };
    if must_check_body_crc {
        let expected_body_crc = crc16_arc(body);
        if expected_body_crc != header_body_crc {
            return Err(FrameError::BodyCrcMismatch {
                frame_type,
                expected: expected_body_crc,
                actual: header_body_crc,
            });
        }
    }
    Ok(())
}

/// Parse one xTool V2 frame from `buf` and verify both header and body CRC-16/ARC checksums.
///
/// Returns `Ok(None)` when more bytes are needed; returns `Err(FrameError)` on invalid magic or
/// CRC mismatch.
pub fn parse_frame_verified(buf: &[u8]) -> Result<Option<(u8, Vec<u8>, usize)>, FrameError> {
    if buf.len() < 2 {
        return Ok(None);
    }
    if buf[0] != MAGIC_0 || buf[1] != MAGIC_1 {
        return Err(FrameError::InvalidMagic {
            b0: buf[0],
            b1: buf[1],
        });
    }
    if buf.len() < HEADER_LEN {
        return Ok(None);
    }
    let len = ((buf[2] as usize) << 16) | ((buf[3] as usize) << 8) | buf[4] as usize;
    let total = HEADER_LEN
        .checked_add(len)
        .ok_or(FrameError::BodyTooLarge { len })?;
    if buf.len() < total {
        return Ok(None);
    }
    verify_frame_crc(&buf[..total])?;
    Ok(Some((buf[5], buf[HEADER_LEN..total].to_vec(), total)))
}

/// Encode a 5-byte big-endian file-stream byte offset.
pub fn encode_file_offset(offset: u64) -> [u8; 5] {
    [
        (offset >> 32) as u8,
        (offset >> 24) as u8,
        (offset >> 16) as u8,
        (offset >> 8) as u8,
        offset as u8,
    ]
}

/// Parse a 10-byte file-stream request: `01 <channel> <offset: 5 BE> <length: 3 BE>`.
///
/// Returns `Some((channel, offset, length))` if `body` is a valid `0x01` request.
pub fn parse_file_request(body: &[u8]) -> Option<(u8, usize, usize)> {
    if body.len() < 10 || body[0] != FILE_REQ_OP {
        return None;
    }
    let channel = body[1];
    let offset = body[2..7]
        .iter()
        .fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
    let offset = usize::try_from(offset).ok()?;
    let len = ((body[7] as usize) << 16) | ((body[8] as usize) << 8) | body[9] as usize;
    Some((channel, offset, len))
}

/// Encode a 10-byte file-stream chunk request (`01 <channel> <offset: 5 BE> <length: 3 BE>`).
pub fn encode_file_request(channel: u8, offset: u64, len: u32) -> [u8; 10] {
    let off = encode_file_offset(offset);
    let len_bytes = len.to_be_bytes();
    [
        FILE_REQ_OP,
        channel,
        off[0],
        off[1],
        off[2],
        off[3],
        off[4],
        len_bytes[1],
        len_bytes[2],
        len_bytes[3],
    ]
}

/// Parse a file-stream data payload (`81 <channel> <offset: 5 BE> <bytes...>`).
///
/// Returns `Some((channel, offset, data_slice))` if `body` starts with a valid `0x81` header.
pub fn parse_file_data_header(body: &[u8]) -> Option<(u8, usize, &[u8])> {
    if body.len() < 7 || body[0] != FILE_DATA_OP {
        return None;
    }
    let channel = body[1];
    let offset = body[2..7]
        .iter()
        .fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
    let offset = usize::try_from(offset).ok()?;
    Some((channel, offset, &body[7..]))
}

/// Encode a file-stream data reply (`81 <channel> <offset: 5 BE> <data...>`).
pub fn encode_file_data_reply(channel: u8, offset: u64, data: &[u8]) -> Vec<u8> {
    let mut reply = Vec::with_capacity(7 + data.len());
    reply.push(FILE_DATA_OP);
    reply.push(channel);
    reply.extend_from_slice(&encode_file_offset(offset));
    reply.extend_from_slice(data);
    reply
}

/// Compute lowercase hex MD5 digest of `data` (used for file-transfer integrity verification).
pub fn md5_hex(data: &[u8]) -> String {
    let digest = Md5::digest(data);
    let mut out = String::with_capacity(32);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Stream-compute lowercase hex MD5 digest of a seekable reader from its current position,
/// rewinding back to the start afterward.
pub fn md5_of_reader<R: Read + Seek + ?Sized>(reader: &mut R) -> io::Result<String> {
    reader.rewind()?;
    let mut hasher = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    reader.rewind()?;
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc16_arc_matches_standard_check_value() {
        assert_eq!(crc16_arc(b"123456789"), 0xBB3D);
    }

    #[test]
    fn frame_matches_real_x1_ping_capture() {
        let body = br#"{"data":{},"method":"GET","params":{},"timestamp":1796037923269,"transactionId":65510,"type":"request","url":"/v1/user/ping"}"#;
        let encoded = frame(T_JSON, body);
        assert_eq!(
            &encoded[..10],
            &[0xBA, 0xBE, 0x00, 0x00, 0x7D, 0x04, 0x27, 0x78, 0x7F, 0x97]
        );
        let (ty, got, used) = parse_frame(&encoded).expect("valid frame");
        assert_eq!(ty, T_JSON);
        assert_eq!(got, body);
        assert_eq!(used, encoded.len());

        let (vty, vgot, vused) = parse_frame_verified(&encoded)
            .expect("CRC verification should pass")
            .expect("complete frame");
        assert_eq!(
            (vty, vgot.as_slice(), vused),
            (T_JSON, &body[..], encoded.len())
        );
    }

    #[test]
    fn beat_and_p2s_file_types_roundtrip() {
        assert_eq!(
            frame(T_BEAT, &[BEAT]),
            [
                0xBA, 0xBE, 0x00, 0x00, 0x01, 0x21, 0xC1, 0x81, 0x06, 0x15, 0x02
            ]
        );
        let answer = [
            0xBA, 0xBE, 0x00, 0x00, 0x01, 0xA1, 0x00, 0x00, 0x1E, 0x85, 0x82,
        ];
        let (ty, body, used) = parse_frame_verified(&answer)
            .expect("answer CRC valid")
            .expect("complete");
        assert_eq!(
            (ty, body.as_slice(), used),
            (T_FILE, &[BEAT_ANSWER][..], 11)
        );
        assert!(is_file_frame_type(T_FILE));
        assert!(is_file_frame_type(T_BEAT));
        assert!(!is_file_frame_type(T_JSON));
    }

    #[test]
    fn file_frame_uses_zero_body_crc_and_passes_verification() {
        let f = frame(T_FILE, &[1, 2, 3, 4]);
        assert_eq!(&f[6..8], &[0x00, 0x00]);
        assert_eq!(crc16_arc(&f[0..8]).to_be_bytes(), [f[8], f[9]]);
        verify_frame_crc(&f).expect("file frame valid");
    }

    #[test]
    fn corrupted_header_and_body_crcs_are_rejected() {
        let mut bad_hdr = frame(T_JSON, b"{}");
        bad_hdr[8] ^= 0xFF;
        assert!(matches!(
            parse_frame_verified(&bad_hdr),
            Err(FrameError::HeaderCrcMismatch { .. })
        ));

        let mut bad_body = frame(T_JSON, b"{\"ok\":true}");
        *bad_body.last_mut().expect("non-empty") ^= 0x01;
        assert!(matches!(
            parse_frame_verified(&bad_body),
            Err(FrameError::BodyCrcMismatch { .. })
        ));

        assert!(matches!(
            parse_frame_verified(&[0x00, 0x01, 0x02]),
            Err(FrameError::InvalidMagic { b0: 0x00, b1: 0x01 })
        ));
    }

    #[test]
    fn non_256_aligned_file_offsets_roundtrip() {
        let req = [0x01, 39, 0x00, 0x00, 0x0C, 0x7F, 0x80, 0x00, 0x09, 0xA4];
        assert_eq!(parse_file_request(&req), Some((39, 819_072, 2_468)));
        assert_eq!(encode_file_offset(819_072), [0x00, 0x00, 0x0C, 0x7F, 0x80]);
        assert_eq!(encode_file_request(39, 819_072, 2_468), req);

        let aligned = [0x01, 39, 0x00, 0x00, 0x02, 0x00, 0x00, 0x01, 0x00, 0x00];
        assert_eq!(parse_file_request(&aligned), Some((39, 131_072, 65_536)));

        let reply = encode_file_data_reply(39, 819_072, b"abc");
        assert_eq!(
            parse_file_data_header(&reply),
            Some((39, 819_072, &b"abc"[..]))
        );
    }

    #[test]
    fn md5_known_vectors_match_rfc1321() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        let mut cursor = io::Cursor::new(b"abc".to_vec());
        assert_eq!(
            md5_of_reader(&mut cursor).expect("md5 reader"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
    }
}
