//! xTool V2 `.bgcode` packed G-code codec.
//!
//! Copyright (c) 2026 PiLight Developers (MIT License).
//! Adapted from PiLight `crates/core/src/xtool_gs.rs` (commit `1aed62f`).
//!
//! In xTool's `.bgcode` format:
//! - Non-digit bytes before `#` are shifted by `+0xA0`.
//! - Contiguous ASCII digit runs are packed two digits per byte (BCD):
//!   an integer part with an odd number of digits gets a leading `0` nibble;
//!   a fractional part (immediately after `.`) with an odd number of digits gets
//!   a trailing `0` nibble.
//! - After `#` (encoded as `0xC3`), the rest of the line stays plain ASCII.
//! - Line feeds (`\n`) stay plain `0x0A`.

/// Format a coordinate, power factor, or feed value for xTool V2 G-code:
/// up to 3 decimal places with trailing zeros and `-0` stripped.
pub fn format_gcode_num(v: f64) -> String {
    let mut s = format!("{v:.3}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        return "0".to_string();
    }
    s
}

/// Compress plain-text G-code into xTool's `.bgcode` packed representation.
pub fn encode_bgcode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for (li, line) in text.split('\n').enumerate() {
        if li > 0 {
            out.push(b'\n');
        }
        let b = line.as_bytes();
        let mut i = 0;
        let mut after_point = false;
        while i < b.len() {
            let c = b[i];
            if c == b'#' {
                out.push(c + 0xA0);
                out.extend_from_slice(&b[i + 1..]);
                break;
            }
            if c.is_ascii_digit() {
                let start = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let mut digits = &b[start..i];
                if digits.len() % 2 == 1 && !after_point {
                    out.push(digits[0] - b'0');
                    digits = &digits[1..];
                }
                for pair in digits.chunks(2) {
                    out.push(((pair[0] - b'0') << 4) | pair.get(1).map_or(0, |d| d - b'0'));
                }
                after_point = false;
                continue;
            }
            after_point = c == b'.';
            out.push(c.wrapping_add(0xA0));
            i += 1;
        }
    }
    out
}

/// Decode xTool `.bgcode` bytes back into text (with BCD-padded digit runs)
/// for roundtrip verification and diagnostics.
pub fn decode_bgcode(bytes: &[u8]) -> String {
    let mut s = String::new();
    for (li, line) in bytes.split(|&c| c == b'\n').enumerate() {
        if li > 0 {
            s.push('\n');
        }
        let mut comment = false;
        for &c in line {
            if comment {
                s.push(c as char);
            } else if c >= 0xA0 {
                let ch = (c - 0xA0) as char;
                s.push(ch);
                comment = ch == '#';
            } else {
                s.push_str(&format!("{c:02x}"));
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgcode_matches_studio_bytes() {
        assert_eq!(
            encode_bgcode("G0X80.653Y94.047"),
            vec![
                0xE7, 0x00, 0xF8, 0x80, 0xCE, 0x65, 0x30, 0xF9, 0x94, 0xCE, 0x04, 0x70
            ]
        );
        assert_eq!(
            encode_bgcode("G0 F180000"),
            vec![0xE7, 0x00, 0xC0, 0xE6, 0x18, 0x00, 0x00]
        );
        assert_eq!(
            encode_bgcode("M536 U0"),
            vec![0xED, 0x05, 0x36, 0xC0, 0xF5, 0x00]
        );
        assert_eq!(
            encode_bgcode("# GS004-4 HEAD"),
            [&[0xC3u8][..], b" GS004-4 HEAD"].concat()
        );
        assert_eq!(
            decode_bgcode(&encode_bgcode("G1X104.047S10F1200")),
            "G01X0104.0470S10F1200"
        );
    }

    #[test]
    fn bgcode_roundtrip_preserves_comments_and_multiline_p3_commands() {
        let input = "G198 P70 \"M9064 B4\"\nG1X506.383Y204.95S100F6000\n# P100 HEAD\nG0Q40";
        let packed = encode_bgcode(input);
        assert_eq!(&packed[..3], &[0xE7, 0x01, 0x98]);
        assert_eq!(
            decode_bgcode(&packed),
            "G0198 P70 \"M9064 B04\"\nG01X0506.3830Y0204.95S0100F6000\n# P100 HEAD\nG00Q40"
        );
        // Re-encoding decoded text produces the exact same bytes (idempotent packing).
        assert_eq!(encode_bgcode(&decode_bgcode(&packed)), packed);
    }

    #[test]
    fn format_gcode_num_strips_trailing_zeros_and_negative_zero() {
        assert_eq!(format_gcode_num(0.0), "0");
        assert_eq!(format_gcode_num(-0.0001), "0");
        assert_eq!(format_gcode_num(100.0), "100");
        assert_eq!(format_gcode_num(106.586), "106.586");
        assert_eq!(format_gcode_num(494.920), "494.92");
    }
}
