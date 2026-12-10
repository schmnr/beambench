//! Settings files of a laser with a BSL board, as its own software saves them
//! and as the board keeps them: an 8-byte header, then JSON scrambled with a
//! short key that is the same in every copy.

use serde_json::Value;

/// The header the laser's software writes. Readers do not look at it.
const HEADER: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];

/// The key the body is scrambled with, repeating from the first body byte.
const KEY: &[u8; 16] = b"this is elfive\0\0";

fn scramble(body: &[u8]) -> Vec<u8> {
    body.iter()
        .zip(KEY.iter().cycle())
        .map(|(byte, key)| byte ^ key)
        .collect()
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SettingsFileError {
    #[error("the settings file is too short")]
    TooShort,
    #[error("the settings file is not text")]
    NotText,
    #[error("the settings file does not hold settings: {0}")]
    NotJson(String),
}

/// The settings held in a settings file.
pub fn decode_settings(bytes: &[u8]) -> Result<Value, SettingsFileError> {
    let body = bytes
        .get(HEADER.len()..)
        .ok_or(SettingsFileError::TooShort)?;
    let text = String::from_utf8(scramble(body)).map_err(|_| SettingsFileError::NotText)?;
    serde_json::from_str(&text).map_err(|e| SettingsFileError::NotJson(e.to_string()))
}

/// A settings file holding `doc`, as the laser's software writes one.
#[doc(hidden)]
pub fn encode_settings(doc: &Value) -> Vec<u8> {
    let mut file = HEADER.to_vec();
    file.extend(scramble(doc.to_string().as_bytes()));
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({"lmcPars": {"params": [{"laserParam": {"laserType": 3}}]}})
    }

    #[test]
    fn decodes_what_encode_wrote() {
        assert_eq!(decode_settings(&encode_settings(&sample())), Ok(sample()));
    }

    #[test]
    fn rejects_fewer_than_eight_bytes() {
        assert_eq!(
            decode_settings(&[1, 0, 0]),
            Err(SettingsFileError::TooShort)
        );
    }

    #[test]
    fn rejects_a_body_that_is_not_json() {
        let mut file = encode_settings(&sample());
        file.truncate(file.len() - 3);
        assert!(matches!(
            decode_settings(&file),
            Err(SettingsFileError::NotJson(_))
        ));
    }

    #[test]
    fn ignores_the_header_bytes() {
        let mut other = encode_settings(&sample());
        other[..8].copy_from_slice(&[9; 8]);
        assert_eq!(decode_settings(&other), Ok(sample()));
    }

    #[test]
    fn the_body_is_scrambled_with_the_fixed_key() {
        // The first body byte is '{' scrambled with the key's first byte 't'.
        let file = encode_settings(&sample());
        assert_eq!(file[8], b'{' ^ b't');
        assert_eq!(&file[..8], &[1, 0, 0, 0, 0, 0, 0, 0]);
    }
}
