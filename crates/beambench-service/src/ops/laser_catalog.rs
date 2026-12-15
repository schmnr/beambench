//! The laser catalog: data about lasers published between releases. A
//! catalog is used only when the project's catalog key signed it. That key
//! is not the app update key.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use minisign_verify::{PublicKey, Signature};

/// The project's laser catalog public key. Empty until the key exists, and
/// an empty key refuses every catalog.
pub const CATALOG_PUBLIC_KEY: &str = "";

/// Check that `bytes` carry a valid signature by `public_key`. Both texts
/// are the base64 files the signer writes.
pub fn verify_signed(public_key: &str, bytes: &[u8], sig_file: &str) -> Result<(), String> {
    let key_text = decode_text(public_key, "key")?;
    let sig_text = decode_text(sig_file, "signature")?;
    let key = PublicKey::decode(&key_text).map_err(|error| format!("bad catalog key: {error}"))?;
    let signature =
        Signature::decode(&sig_text).map_err(|error| format!("bad catalog signature: {error}"))?;
    key.verify(bytes, &signature, false)
        .map_err(|error| format!("the catalog signature does not match: {error}"))
}

/// The signer writes each file as base64 of a minisign text file.
fn decode_text(base64_text: &str, what: &str) -> Result<String, String> {
    let trimmed = base64_text.trim();
    if trimmed.is_empty() {
        return Err(format!("no catalog {what}"));
    }
    let raw = BASE64
        .decode(trimmed)
        .map_err(|error| format!("bad catalog {what}: {error}"))?;
    String::from_utf8(raw).map_err(|error| format!("bad catalog {what}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY: &str = include_str!("../../assets/test/laser-catalog/test.pub");
    const SIGNED: &[u8] = include_bytes!("../../assets/test/laser-catalog/catalog.json");
    const SIGNATURE: &str = include_str!("../../assets/test/laser-catalog/catalog.json.sig");
    // A public key whose private key was thrown away.
    const OTHER_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDlCQjZEOTg4MTY2NEJEOEQKUldTTnZXUVdpTm0ybXhzTFUvS04yaVQzaFNqdTAxUWRhbS9aRVY1MlJ1QW9wMVRJVmtpdUxSVDkK";

    #[test]
    fn a_signed_catalog_is_accepted() {
        verify_signed(TEST_KEY, SIGNED, SIGNATURE).unwrap();
    }

    #[test]
    fn a_changed_byte_is_refused() {
        let mut changed = SIGNED.to_vec();
        let at = changed.iter().position(|&byte| byte == b'2').unwrap();
        changed[at] = b'3';
        assert!(verify_signed(TEST_KEY, &changed, SIGNATURE).is_err());
    }

    #[test]
    fn another_keys_signature_is_refused() {
        assert!(verify_signed(OTHER_KEY, SIGNED, SIGNATURE).is_err());
    }

    #[test]
    fn an_empty_key_refuses_everything() {
        assert!(verify_signed("", SIGNED, SIGNATURE).is_err());
        assert!(verify_signed(CATALOG_PUBLIC_KEY, SIGNED, SIGNATURE).is_err());
    }

    #[test]
    fn a_trailing_newline_in_the_key_or_signature_is_accepted() {
        let key = format!("{}\n", TEST_KEY.trim());
        let signature = format!("{}\r\n", SIGNATURE.trim());
        verify_signed(&key, SIGNED, &signature).unwrap();
    }
}
