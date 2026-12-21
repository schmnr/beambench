//! Lens correction tables for JCZ LMC boards.
//!
//! A galvo lens distorts the field, and each machine ships with a correction
//! file measured for its own lens. The board needs that table uploaded after
//! every power-up. Beam Bench reads the file the owner points it at; no
//! correction file is bundled or stored in the project.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::field_cal::FieldCorrection;

use super::protocol::{COMMAND_SIZE, SingleCommand, encode_single};

/// The table is a 65 by 65 grid of X and Y offsets.
pub const TABLE_SIDE: usize = 65;
pub const TABLE_ENTRIES: usize = TABLE_SIDE * TABLE_SIDE;
const JCZ_COR_2_1_MAGIC: &[u8] = b"JCZ_COR_2_1";
const JCZ_COR_2_1_SCALE_OFFSET: usize = 0x1C;
const JCZ_COR_2_1_TRAILER: u32 = 7;

/// Axis orientation applied between centered design millimetres and JCZ mirror card units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JczFieldOrientation {
    pub swap_xy: bool,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl JczFieldOrientation {
    fn forward(self, x: f64, y: f64) -> (f64, f64) {
        let (mut ox, mut oy) = if self.swap_xy { (y, x) } else { (x, y) };
        if self.flip_x {
            ox = -ox;
        }
        if self.flip_y {
            oy = -oy;
        }
        (ox, oy)
    }

    fn inverse(self, mut ox: f64, mut oy: f64) -> (f64, f64) {
        if self.flip_x {
            ox = -ox;
        }
        if self.flip_y {
            oy = -oy;
        }
        if self.swap_xy { (oy, ox) } else { (ox, oy) }
    }
}

const LABEL_BYTES: usize = 0x16;
const FLOAT_FORMAT_LABEL: &str = "LMC1COR_1.0";
const FLOAT_FORMAT_HEADER_BYTES: usize = 0x1FA;
const INTEGER_FORMAT_HEADER_BYTES: usize = 0x0E;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JczCorrectionTable {
    /// Offsets in the board's sign-and-magnitude form, row by row.
    entries: Vec<[u16; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum JczCorrectionError {
    #[error("the correction file is too short to hold a full table")]
    TooShort,
    #[error("the correction file contains a value that is not a number")]
    InvalidValue,
    #[error("a correction table needs exactly 4225 entries")]
    WrongEntryCount,
}

impl JczCorrectionTable {
    /// Parse a correction file. Two layouts exist: a newer one labelled
    /// `LMC1COR_1.0` that stores 64-bit floating point offsets, and an older
    /// one that stores 32-bit integers.
    pub fn parse(bytes: &[u8]) -> Result<Self, JczCorrectionError> {
        let label = bytes
            .get(..LABEL_BYTES)
            .ok_or(JczCorrectionError::TooShort)?;
        let float_format = utf16_label(label).as_deref() == Some(FLOAT_FORMAT_LABEL);
        let (header, width) = if float_format {
            (FLOAT_FORMAT_HEADER_BYTES, 8)
        } else {
            (INTEGER_FORMAT_HEADER_BYTES, 4)
        };
        let start = LABEL_BYTES + header;
        let end = start + TABLE_ENTRIES * 2 * width;
        let table = bytes.get(start..end).ok_or(JczCorrectionError::TooShort)?;
        let mut entries = Vec::with_capacity(TABLE_ENTRIES);
        for pair in table.chunks_exact(2 * width) {
            let (dx, dy) = pair.split_at(width);
            entries.push([
                offset_word(dx, float_format)?,
                offset_word(dy, float_format)?,
            ]);
        }
        Ok(Self { entries })
    }

    /// Build a table from entries already in the board's form.
    pub fn from_entries(entries: Vec<[u16; 2]>) -> Result<Self, JczCorrectionError> {
        if entries.len() != TABLE_ENTRIES {
            return Err(JczCorrectionError::WrongEntryCount);
        }
        Ok(Self { entries })
    }

    /// Build a 65x65 board correction table from a fitted [`FieldCorrection`].
    ///
    /// At every 1024-unit grid node across the 0..65536 JCZ field, stores the
    /// offset `(u - aim_u, v - aim_v)` so the board's subtraction (`u - dx`)
    /// steers the mirrors to the corrected coordinates. Outside the calibrated
    /// area, the edge correction shift is carried linearly without extrapolating
    /// the cubic polynomial.
    pub fn from_field_correction(
        correction: &FieldCorrection,
        field_mm: f64,
        orientation: JczFieldOrientation,
    ) -> Result<Self, JczCorrectionError> {
        if !correction.usable() || !field_mm.is_finite() || field_mm <= 0.0 {
            return Err(JczCorrectionError::InvalidValue);
        }
        let units_per_mm = 65_536.0 / field_mm;
        let step = 65_536.0 / (TABLE_SIDE - 1) as f64;
        let center = 32_768.0;
        let mut entries = Vec::with_capacity(TABLE_ENTRIES);
        for j in 0..TABLE_SIDE {
            for i in 0..TABLE_SIDE {
                let u = i as f64 * step;
                let v = j as f64 * step;
                let (ox, oy) = ((u - center) / units_per_mm, (v - center) / units_per_mm);
                let (x_mm, y_mm) = orientation.inverse(ox, oy);
                let (aim_x, aim_y) = correction.apply_clamped(x_mm, y_mm);
                let (aox, aoy) = orientation.forward(aim_x, aim_y);
                let aim_u = center + aox * units_per_mm;
                let aim_v = center + aoy * units_per_mm;
                let dx = (u - aim_u).round().clamp(-32_767.0, 32_767.0) as i32;
                let dy = (v - aim_v).round().clamp(-32_767.0, 32_767.0) as i32;
                entries.push([encode_offset_word(dx), encode_offset_word(dy)]);
            }
        }
        Ok(Self { entries })
    }

    /// Encode this table as standard 65x65 `JCZ_COR_2_1` `.cor` bytes (33,840 bytes).
    ///
    /// Format: `"JCZ_COR_2_1"` padded to `0x1C`, 64-bit LE `units_per_mm` at `0x1C..0x24`,
    /// 4225 little-endian `(i32, i32)` offset pairs starting at `0x24`, and the 4-byte
    /// standard trailer (`7u32`).
    pub fn to_jcz_cor_2_1_bytes(&self, field_mm: f64) -> Result<Vec<u8>, JczCorrectionError> {
        if self.entries.len() != TABLE_ENTRIES {
            return Err(JczCorrectionError::WrongEntryCount);
        }
        if !field_mm.is_finite() || field_mm <= 0.0 {
            return Err(JczCorrectionError::InvalidValue);
        }
        let units_per_mm = 65_536.0 / field_mm;
        if !units_per_mm.is_finite() || units_per_mm <= 0.0 {
            return Err(JczCorrectionError::InvalidValue);
        }
        let mut bytes = Vec::with_capacity(JCZ_COR_2_1_SCALE_OFFSET + 8 + TABLE_ENTRIES * 8 + 4);
        bytes.extend_from_slice(JCZ_COR_2_1_MAGIC);
        bytes.resize(JCZ_COR_2_1_SCALE_OFFSET, 0);
        bytes.extend_from_slice(&units_per_mm.to_le_bytes());
        for &[wx, wy] in &self.entries {
            bytes.extend_from_slice(&decode_offset_word(wx).to_le_bytes());
            bytes.extend_from_slice(&decode_offset_word(wy).to_le_bytes());
        }
        bytes.extend_from_slice(&JCZ_COR_2_1_TRAILER.to_le_bytes());
        Ok(bytes)
    }

    /// Apply this table bilinearly in card units (`(u - dx, v - dy)`), matching
    /// JCZ board interpolation between 1024-unit grid nodes.
    pub fn apply_bilinear(&self, u: f64, v: f64) -> (f64, f64) {
        if self.entries.len() != TABLE_ENTRIES || !u.is_finite() || !v.is_finite() {
            return (u, v);
        }
        let step = 65_536.0 / (TABLE_SIDE - 1) as f64;
        let max_idx = (TABLE_SIDE - 1) as f64;
        let fu = (u / step).clamp(0.0, max_idx);
        let fv = (v / step).clamp(0.0, max_idx);
        let i = (fu.floor() as usize).min(TABLE_SIDE - 2);
        let j = (fv.floor() as usize).min(TABLE_SIDE - 2);
        let a = fu - i as f64;
        let b = fv - j as f64;
        let sample = |axis: usize| {
            let at = |ci: usize, cj: usize| {
                f64::from(decode_offset_word(self.entries[cj * TABLE_SIDE + ci][axis]))
            };
            at(i, j) * (1.0 - a) * (1.0 - b)
                + at(i + 1, j) * a * (1.0 - b)
                + at(i, j + 1) * (1.0 - a) * b
                + at(i + 1, j + 1) * a * b
        };
        (u - sample(0), v - sample(1))
    }

    pub fn entries(&self) -> &[[u16; 2]] {
        &self.entries
    }

    /// The commands that upload the table: one to start it, then one per
    /// entry. Only the first is answered by the board.
    pub fn upload_commands(&self) -> Vec<[u8; COMMAND_SIZE]> {
        let mut commands = Vec::with_capacity(TABLE_ENTRIES + 1);
        commands.push(encode_single(SingleCommand::WriteCorTable, &[1]));
        for (index, [dx, dy]) in self.entries.iter().enumerate() {
            commands.push(encode_single(
                SingleCommand::WriteCorLine,
                &[*dx, *dy, u16::from(index != 0)],
            ));
        }
        commands
    }
}

/// The command that tells the board to use no correction.
pub fn blank_table_command() -> [u8; COMMAND_SIZE] {
    encode_single(SingleCommand::WriteCorTable, &[0])
}

fn utf16_label(bytes: &[u8]) -> Option<String> {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    String::from_utf16(&units).ok()
}

fn encode_offset_word(value: i32) -> u16 {
    let clamped = value.clamp(-32_767, 32_767);
    if clamped >= 0 {
        clamped as u16
    } else {
        ((-clamped) as u16) | 0x8000
    }
}

fn decode_offset_word(word: u16) -> i32 {
    if word & 0x8000 != 0 {
        -i32::from(word & 0x7FFF)
    } else {
        i32::from(word)
    }
}

/// One offset as the board wants it: the magnitude, with `0x8000` added for
/// a negative value.
fn offset_word(bytes: &[u8], float_format: bool) -> Result<u16, JczCorrectionError> {
    let value = if float_format {
        let raw = f64::from_le_bytes(bytes.try_into().expect("eight bytes"));
        if !raw.is_finite() {
            return Err(JczCorrectionError::InvalidValue);
        }
        raw.round_ties_even() as i64
    } else {
        i64::from(i32::from_le_bytes(bytes.try_into().expect("four bytes")))
    };
    let word = if value >= 0 { value } else { -value + 0x8000 };
    Ok((word & 0xFFFF) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(text: &str) -> Vec<u8> {
        let mut bytes = text
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        bytes.resize(LABEL_BYTES, 0);
        bytes
    }

    fn value(index: usize) -> (i32, i32) {
        let j = (index / TABLE_SIDE) as i32;
        let k = (index % TABLE_SIDE) as i32;
        ((index as i32) % 300 - 150, k * 3 - j * 2)
    }

    fn integer_file() -> Vec<u8> {
        let mut bytes = label("JCZ_COR_2_1");
        bytes.extend(std::iter::repeat_n(0xAA, INTEGER_FORMAT_HEADER_BYTES));
        for index in 0..TABLE_ENTRIES {
            let (dx, dy) = value(index);
            bytes.extend(dx.to_le_bytes());
            bytes.extend(dy.to_le_bytes());
        }
        bytes
    }

    fn float_file() -> Vec<u8> {
        let mut bytes = label(FLOAT_FORMAT_LABEL);
        bytes.extend(std::iter::repeat_n(0x55, FLOAT_FORMAT_HEADER_BYTES));
        for index in 0..TABLE_ENTRIES {
            let (dx, dy) = value(index);
            bytes.extend((f64::from(dx) + 0.25).to_le_bytes());
            bytes.extend((f64::from(dy) - 0.25).to_le_bytes());
        }
        bytes
    }

    #[test]
    fn both_layouts_parse_to_the_same_table() {
        let integers = JczCorrectionTable::parse(&integer_file()).unwrap();
        let floats = JczCorrectionTable::parse(&float_file()).unwrap();
        assert_eq!(integers.entries().len(), 4225);
        assert_eq!(integers, floats);
        // -150 becomes magnitude 150 with the sign bit; 0 stays 0.
        assert_eq!(integers.entries()[0], [0x8096, 0]);
        // Entry 1: dx = -149, dy = 3.
        assert_eq!(integers.entries()[1], [0x8095, 3]);
        // Entry 65 starts the second row: dx = -85, dy = -2.
        assert_eq!(integers.entries()[65], [0x8055, 0x8002]);
    }

    #[test]
    fn damaged_files_are_refused() {
        let file = integer_file();
        assert_eq!(
            JczCorrectionTable::parse(&file[..file.len() - 1]),
            Err(JczCorrectionError::TooShort)
        );
        assert_eq!(
            JczCorrectionTable::parse(&file[..10]),
            Err(JczCorrectionError::TooShort)
        );
        // Bytes after the table are ignored, as the reference ignores them.
        let mut longer = file.clone();
        longer.extend([1, 2, 3]);
        assert_eq!(
            JczCorrectionTable::parse(&longer),
            JczCorrectionTable::parse(&file)
        );
        let mut not_a_number = float_file();
        let first_value = LABEL_BYTES + FLOAT_FORMAT_HEADER_BYTES;
        not_a_number[first_value..first_value + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(
            JczCorrectionTable::parse(&not_a_number),
            Err(JczCorrectionError::InvalidValue)
        );
        assert_eq!(
            JczCorrectionTable::parse(&[]),
            Err(JczCorrectionError::TooShort)
        );
        assert_eq!(
            JczCorrectionTable::from_entries(vec![[0, 0]; 10]),
            Err(JczCorrectionError::WrongEntryCount)
        );
    }

    #[test]
    fn upload_is_a_start_command_then_one_line_per_entry() {
        let table = JczCorrectionTable::parse(&integer_file()).unwrap();
        let commands = table.upload_commands();
        assert_eq!(commands.len(), 4226);
        assert_eq!(
            commands[0],
            encode_single(SingleCommand::WriteCorTable, &[1])
        );
        // The first line carries flag 0, every later line flag 1.
        assert_eq!(
            commands[1],
            encode_single(SingleCommand::WriteCorLine, &[0x8096, 0, 0])
        );
        assert_eq!(
            commands[2],
            encode_single(SingleCommand::WriteCorLine, &[0x8095, 3, 1])
        );
        assert!(commands[2..].iter().all(|command| command[6] == 1));
        assert_eq!(
            blank_table_command(),
            encode_single(SingleCommand::WriteCorTable, &[0])
        );
    }

    #[test]
    fn field_correction_roundtrips_through_jcz_cor_2_1_bytes_and_upload_commands() {
        use crate::field_cal::{CalPoint, Layout, Sheet, fit};
        let sheet = Sheet::for_paper("a4").unwrap();
        let layout = Layout::on_sheet(140.0, 140.0, &sheet).unwrap();
        let laser = crate::field_cal::tests::synthetic_laser;
        let mut pts = Vec::new();
        for j in 0..layout.n {
            for i in 0..layout.n {
                let asked = layout.node(i, j);
                pts.push(CalPoint {
                    i,
                    j,
                    asked,
                    landed: laser(asked),
                });
            }
        }
        let fc = fit(&layout, &pts).unwrap();
        let field_mm = 140.0;
        let table = JczCorrectionTable::from_field_correction(
            &fc,
            field_mm,
            JczFieldOrientation::default(),
        )
        .unwrap();
        let bytes = table.to_jcz_cor_2_1_bytes(field_mm).unwrap();
        assert_eq!(bytes.len(), 0x24 + TABLE_ENTRIES * 8 + 4);
        assert!(bytes.starts_with(b"JCZ_COR_2_1"));
        let k_read = f64::from_le_bytes(bytes[0x1C..0x24].try_into().unwrap());
        assert!((k_read - 65_536.0 / field_mm).abs() < 1e-9);
        assert_eq!(
            u32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap()),
            7
        );

        let parsed = JczCorrectionTable::parse(&bytes).unwrap();
        assert_eq!(parsed, table);

        let commands = parsed.upload_commands();
        assert_eq!(commands.len(), TABLE_ENTRIES + 1);
        assert_eq!(
            commands[0],
            encode_single(SingleCommand::WriteCorTable, &[1])
        );

        // Verify applying the table to the distorted laser achieves < 0.05 mm RMS.
        let k = 65_536.0 / field_mm;
        let center = 32_768.0;
        let mut sum_sq = 0.0;
        let mut count = 0usize;
        for ky in -12..=12 {
            for kx in -12..=12 {
                let want = (kx as f64 * 5.0, ky as f64 * 5.0);
                let (cu, cv) = parsed.apply_bilinear(center + want.0 * k, center + want.1 * k);
                let cmd_mm = ((cu - center) / k, (cv - center) / k);
                let hit = laser(cmd_mm);
                let err = (hit.0 - want.0).hypot(hit.1 - want.1);
                sum_sq += err * err;
                count += 1;
            }
        }
        let rms = (sum_sq / count as f64).sqrt();
        assert!(rms < 0.05, "JCZ table residual RMS {rms} >= 0.05 mm");
    }

    #[test]
    fn field_correction_respects_axis_orientation_and_rejects_invalid_inputs() {
        use crate::field_cal::{CalPoint, FieldCorrection, Layout, Sheet, fit};
        assert_eq!(
            JczCorrectionTable::from_field_correction(
                &FieldCorrection::default(),
                140.0,
                JczFieldOrientation::default()
            ),
            Err(JczCorrectionError::InvalidValue)
        );
        let sheet = Sheet::for_paper("a4").unwrap();
        let layout = Layout::on_sheet(140.0, 140.0, &sheet).unwrap();
        // Pure X scale error (+2%): mirror moving X should carry the offset.
        let mut pts = Vec::new();
        for j in 0..layout.n {
            for i in 0..layout.n {
                let asked = layout.node(i, j);
                pts.push(CalPoint {
                    i,
                    j,
                    asked,
                    landed: (asked.0 * 1.02, asked.1),
                });
            }
        }
        let fc = fit(&layout, &pts).unwrap();
        let swapped = JczCorrectionTable::from_field_correction(
            &fc,
            140.0,
            JczFieldOrientation {
                swap_xy: true,
                flip_x: false,
                flip_y: false,
            },
        )
        .unwrap();
        // When swap_xy is true, mirror Y (axis 1) moves design X: at (u=center, v=center+1024*16), dy != 0 and dx == 0.
        let entry = swapped.entries()[(32 + 16) * TABLE_SIDE + 32];
        assert_eq!(decode_offset_word(entry[0]), 0);
        assert!(decode_offset_word(entry[1]) > 100);
    }
}
