//! Lens correction tables for JCZ LMC boards.
//!
//! A galvo lens distorts the field, and each machine ships with a correction
//! file measured for its own lens. The board needs that table uploaded after
//! every power-up. Beam Bench reads the file the owner points it at; no
//! correction file is bundled or stored in the project.

use thiserror::Error;

use super::protocol::{COMMAND_SIZE, SingleCommand, encode_single};

/// The table is a 65 by 65 grid of X and Y offsets.
pub const TABLE_SIDE: usize = 65;
pub const TABLE_ENTRIES: usize = TABLE_SIDE * TABLE_SIDE;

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
}
