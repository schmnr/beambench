//! Pure auto-redaction utilities for opt-in protocol capture bundles.
//!
//! Adapted from PiLight `crates/laserlink/src/redact.rs` (commit `1aed62f`, MIT License).
//!
//! Every captured frame passes through these routines before being persisted to
//! disk so credentials, tokens, network identifiers, serial numbers, emails,
//! and local user home paths are scrubbed from both human-readable transcripts
//! and machine-readable JSONL payloads.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// Replacement string used for redacted textual values.
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";
/// Replacement string used for local user home directory prefixes.
pub const USERHOME_PLACEHOLDER: &str = "<userhome>";

const SENSITIVE_EXACT_WORDS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "pass",
    "pwd",
    "pw",
    "psk",
    "ssid",
    "serial",
    "signature",
    "cookie",
    "digest",
    "sn",
    "mac",
    "macaddr",
    "deviceid",
    "uuid",
    "key",
    "userkey",
    "wifikey",
    "wifipass",
    "wifipwd",
    "wifissid",
    "wifiname",
    "stapass",
    "appass",
    "stapwd",
    "appwd",
    "stassid",
    "apssid",
    "netpwd",
    "netpass",
    "bssid",
    "authorization",
    "email",
    "username",
    "apikey",
    "accesskey",
    "auth",
    "passphrase",
    "credential",
    "credentials",
];

const SENSITIVE_COMPACT_SUBSTRINGS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "ssid",
    "serial",
    "signature",
    "cookie",
    "digest",
    "macaddr",
    "deviceid",
    "uuid",
    "userkey",
    "wifikey",
    "wifipass",
    "wifipwd",
    "wifissid",
    "wifiname",
    "stapass",
    "appass",
    "stapwd",
    "appwd",
    "stassid",
    "apssid",
    "netpwd",
    "netpass",
    "bssid",
    "authorization",
    "email",
    "username",
    "apikey",
    "accesskey",
    "passphrase",
    "credential",
];

static HTTP_HEADER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^([A-Za-z][A-Za-z0-9_-]*):([ \t]*)([^\r\n]+)").unwrap());

static INLINE_COLON_KV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([\s,{])([A-Za-z][A-Za-z0-9_.-]{1,63}):([ \t]+)(?:"([^"\r\n]*)"|'([^'\r\n]*)'|([^\s,;}"'\r\n]+))"#,
    )
    .unwrap()
});

static AUTH_SCHEME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(Bearer|Basic|Digest)([ \t]+)([A-Za-z0-9._~+/=-]{6,})").unwrap()
});

static QUOTED_KV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([?&;,]|^|\s)([A-Za-z][A-Za-z0-9_.-]{0,63})[ \t]*=[ \t]*(?:"([^"\r\n]*)"|'([^'\r\n]*)')"#,
    )
    .unwrap()
});

static QUERY_PARAM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)([?&;]|^|\s)([A-Za-z][A-Za-z0-9_.-]{0,63})=([^&\s#"'<>);\r\n]+)"#).unwrap()
});

static M58X_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)\b(M58[789])\b([^\r\n]*)").unwrap());

static M58X_PARAM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(^|\s)([SP])([ \t]*)(?:\\"([^"\\\r\n]*)\\"|"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|([^\s"';\\]+))"#,
    )
    .unwrap()
});

static GRBL_WIFI_SETTING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)(\$7[345][ \t]*=[ \t]*)(?:"([^"\r\n]*)"|'([^'\r\n]*)'|([^\r\n"']+))"#)
        .unwrap()
});

static FLUIDNC_WIFI_SETTING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?im)(\$(?:STA|AP|WiFi)/([A-Za-z0-9_.-]+)[ \t]*=[ \t]*)(?:"([^"\r\n]*)"|'([^'\r\n]*)'|([^\r\n"']+))"#,
    )
    .unwrap()
});

static ESP_WIFI_CMD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?im)(\[ESP10[0156]\][ \t]*)([^\r\n"]+)"#).unwrap());

static AT_WIFI_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)(\bAT\+CW[JS]AP(?:_(?:CUR|DEF))?[ \t]*=[ \t]*)([^\r\n]+)").unwrap()
});

static JSON_KV_STRING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([^"\\\r\n]{1,64})"\s*:\s*"((?:[^"\\]|\\.)*)""#).unwrap());

static JSON_KV_SCALAR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""([^"\\\r\n]{1,64})"\s*:\s*(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false)\b"#)
        .unwrap()
});

static HOME_UNIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:/Users|/home)/[^/\s"'<>\\,:;)}\]]+"#).unwrap());

static HOME_WIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)[A-Z]:\\{1,2}Users\\{1,2}[^\\\s"'<>/:;)}\]]+"#).unwrap());

static EMAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}\b").unwrap());

static JWT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\b").unwrap()
});

static UUID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b").unwrap()
});

static HIGH_ENTROPY_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_+/=-]{24,}").unwrap());

/// Splits an identifier into lowercase words along delimiters (`_`, `-`, `.`, space)
/// and camelCase boundaries (`sessionToken` -> `["session", "token"]`).
fn split_key_words(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = key.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let prev = idx.checked_sub(1).map(|i| chars[i]);
        let next = chars.get(idx + 1).copied();
        let camel_boundary = if ch.is_ascii_uppercase() {
            match (prev, next) {
                (Some(p), _) if p.is_ascii_lowercase() || p.is_ascii_digit() => true,
                (Some(p), Some(n)) if p.is_ascii_uppercase() && n.is_ascii_lowercase() => true,
                _ => false,
            }
        } else {
            false
        };
        if camel_boundary && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        current.push(ch.to_ascii_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// Returns `true` if `key` names a sensitive credential, identifier, or secret field.
pub fn is_sensitive_key(key: &str) -> bool {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return false;
    }

    let words = split_key_words(trimmed);
    if words
        .iter()
        .any(|word| SENSITIVE_EXACT_WORDS.contains(&word.as_str()))
    {
        return true;
    }

    // Check adjacent word pairs like `device` + `id`, `wifi` + `name`, `user` + `name`,
    // `api` + `key`, `access` + `key`, `mac` + `addr`/`address`.
    for pair in words.windows(2) {
        let joined = format!("{}{}", pair[0], pair[1]);
        if matches!(
            joined.as_str(),
            "deviceid"
                | "wifiname"
                | "username"
                | "apikey"
                | "accesskey"
                | "userkey"
                | "macaddr"
                | "macaddress"
        ) {
            return true;
        }
    }

    let compact: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    SENSITIVE_COMPACT_SUBSTRINGS
        .iter()
        .any(|needle| compact.contains(needle))
}

/// Recursively replaces non-null scalar values under sensitive keys with `"[REDACTED]"`.
pub fn redact_json_value(value: &mut Value) {
    let _ = redact_json_value_counting(value);
}

/// Like [`redact_json_value`], returning the number of redacted scalar entries.
pub fn redact_json_value_counting(value: &mut Value) -> usize {
    redact_json_inner(value, false)
}

fn redact_json_inner(value: &mut Value, parent_sensitive: bool) -> usize {
    match value {
        Value::Object(map) => {
            let mut count = 0usize;
            for (k, v) in map.iter_mut() {
                let sensitive = parent_sensitive || is_sensitive_key(k);
                count += redact_json_inner(v, sensitive);
            }
            count
        }
        Value::Array(items) => {
            let mut count = 0usize;
            for item in items.iter_mut() {
                count += redact_json_inner(item, parent_sensitive);
            }
            count
        }
        Value::Null => 0,
        Value::String(s) => {
            if parent_sensitive && s != REDACTED_PLACEHOLDER {
                *s = REDACTED_PLACEHOLDER.to_owned();
                1
            } else {
                0
            }
        }
        Value::Number(_) | Value::Bool(_) => {
            if parent_sensitive {
                *value = Value::String(REDACTED_PLACEHOLDER.to_owned());
                1
            } else {
                0
            }
        }
    }
}

/// Finds the end byte index (exclusive) of a balanced JSON object/array starting at `start`.
fn find_balanced_json_end(bytes: &[u8], start: usize) -> Option<usize> {
    let open = *bytes.get(start)?;
    let close = match open {
        b'{' => b'}',
        b'[' => b']',
        _ => return None,
    };

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut idx = start;

    while idx < bytes.len() {
        let b = bytes[idx];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(idx + 1);
            }
        }
        idx += 1;
    }
    None
}

fn redact_embedded_json_text(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut pos = 0usize;
    let mut last_copied = 0usize;

    while pos < bytes.len() {
        let b = bytes[pos];
        if (b == b'{' || b == b'[')
            && let Some(end) = find_balanced_json_end(bytes, pos)
            && let Ok(mut parsed) = serde_json::from_str::<Value>(&input[pos..end])
        {
            let redacted_here = redact_json_value_counting(&mut parsed);
            if redacted_here > 0
                && let Ok(serialized) = serde_json::to_string(&parsed)
            {
                out.push_str(&input[last_copied..pos]);
                out.push_str(&serialized);
                count += redacted_here;
                pos = end;
                last_copied = end;
                continue;
            }
        }
        // Advance to next UTF-8 char boundary.
        let ch_len = input[pos..].chars().next().map_or(1, char::len_utf8);
        pos += ch_len;
    }

    if last_copied == 0 {
        (input.to_owned(), 0)
    } else {
        out.push_str(&input[last_copied..]);
        (out, count)
    }
}

fn is_compact_gcode_token(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() < 4 {
        return false;
    }
    let starts_gcode = (bytes[0] == b'G' || bytes[0] == b'M') && bytes[1].is_ascii_digit();
    if !starts_gcode {
        return false;
    }
    bytes.iter().all(|b| {
        b.is_ascii_digit()
            || matches!(
                b,
                b'G' | b'M'
                    | b'X'
                    | b'Y'
                    | b'Z'
                    | b'A'
                    | b'B'
                    | b'I'
                    | b'J'
                    | b'K'
                    | b'F'
                    | b'S'
                    | b'P'
                    | b'R'
                    | b'E'
                    | b'T'
                    | b'-'
                    | b'+'
            )
    })
}

fn is_high_entropy_token(token: &str) -> bool {
    if token.len() < 24 || token == REDACTED_PLACEHOLDER {
        return false;
    }
    if is_compact_gcode_token(token) {
        return false;
    }
    // Preserve URL paths like `/v1/processing/upload/config`.
    if token.starts_with('/') || token.matches('/').count() >= 2 {
        return false;
    }
    // Single-slash tokens are only considered if they look like base64 (not path segments).
    if token.contains('/') && !(token.contains('+') || token.ends_with('=')) {
        return false;
    }

    let has_letter = token.bytes().any(|b| b.is_ascii_alphabetic());
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    if !(has_letter && has_digit) {
        return false;
    }

    // Avoid redacting human-readable kebab-case filenames/dates such as
    // `beambench-report-connectivity-2026-12-21` unless there is a long
    // mixed alphanumeric segment or mixed case + digits.
    if token.contains('-') {
        let has_upper = token.bytes().any(|b| b.is_ascii_uppercase());
        let has_lower = token.bytes().any(|b| b.is_ascii_lowercase());
        let longest_alnum_with_both = token.split('-').any(|seg| {
            seg.len() >= 16
                && seg.bytes().any(|b| b.is_ascii_alphabetic())
                && seg.bytes().any(|b| b.is_ascii_digit())
        });
        if !(longest_alnum_with_both || (has_upper && has_lower && has_digit)) {
            return false;
        }
    }

    true
}

/// Redacts sensitive JSON fields, HTTP auth/cookie headers, URL query parameters,
/// local user home paths, email addresses, and high-entropy standalone tokens
/// while preserving G-code, GRBL replies, and normal URL paths.
pub fn redact_text(input: &str) -> String {
    redact_text_counting(input).0
}

/// Like [`redact_text`], returning `(redacted_text, redacted_items_count)`.
pub fn redact_text_counting(input: &str) -> (String, usize) {
    let mut total_redacted = 0usize;

    // 1. Embedded valid JSON objects/arrays.
    let (mut text, json_count) = redact_embedded_json_text(input);
    total_redacted += json_count;

    // 2. Fallback for fragmented / partial JSON `"key": "value"` or scalar pairs.
    let mut frag_count = 0usize;
    text = JSON_KV_STRING_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let key = &caps[1];
            let val = &caps[2];
            if is_sensitive_key(key) && val != REDACTED_PLACEHOLDER {
                frag_count += 1;
                format!("\"{key}\":\"{REDACTED_PLACEHOLDER}\"")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    text = JSON_KV_SCALAR_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let key = &caps[1];
            if is_sensitive_key(key) {
                frag_count += 1;
                format!("\"{key}\":\"{REDACTED_PLACEHOLDER}\"")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    total_redacted += frag_count;

    // 3. HTTP sensitive headers (`Authorization:`, `Cookie:`, `X-Auth-Token:`, etc.).
    let mut header_count = 0usize;
    text = HTTP_HEADER_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let name = &caps[1];
            let ws = &caps[2];
            let val = &caps[3];
            if is_sensitive_key(name) && !val.trim().eq(REDACTED_PLACEHOLDER) {
                let trimmed = val.trim();
                let replacement = if let Some((scheme, rest)) = trimmed.split_once(' ')
                    && matches!(
                        scheme.to_ascii_lowercase().as_str(),
                        "bearer" | "basic" | "digest"
                    ) {
                    if rest.trim() == REDACTED_PLACEHOLDER {
                        return caps[0].to_owned();
                    }
                    format!("{scheme} {REDACTED_PLACEHOLDER}")
                } else {
                    REDACTED_PLACEHOLDER.to_owned()
                };
                header_count += 1;
                format!("{name}:{ws}{replacement}")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    total_redacted += header_count;

    // 4. Inline `Bearer ...` / `Basic ...` / `Digest ...` credentials outside header lines.
    let mut auth_scheme_count = 0usize;
    text = AUTH_SCHEME_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let scheme = &caps[1];
            let ws = &caps[2];
            let secret = &caps[3];
            if secret == REDACTED_PLACEHOLDER {
                caps[0].to_owned()
            } else {
                auth_scheme_count += 1;
                format!("{scheme}{ws}{REDACTED_PLACEHOLDER}")
            }
        })
        .into_owned();
    total_redacted += auth_scheme_count;

    // 4b. Inline `key: value` / `key: "value"` pairs mid-line whose key is sensitive.
    let mut inline_colon_count = 0usize;
    text = INLINE_COLON_KV_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let key = &caps[2];
            let ws = &caps[3];
            if !is_sensitive_key(key) {
                return caps[0].to_owned();
            }
            if let Some(dq) = caps.get(4) {
                if dq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                inline_colon_count += 1;
                format!("{prefix}{key}:{ws}\"{REDACTED_PLACEHOLDER}\"")
            } else if let Some(sq) = caps.get(5) {
                if sq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                inline_colon_count += 1;
                format!("{prefix}{key}:{ws}'{REDACTED_PLACEHOLDER}'")
            } else if let Some(unq) = caps.get(6) {
                let v = unq.as_str();
                if v == REDACTED_PLACEHOLDER
                    || matches!(
                        v.to_ascii_lowercase().as_str(),
                        "bearer" | "basic" | "digest"
                    )
                {
                    return caps[0].to_owned();
                }
                inline_colon_count += 1;
                format!("{prefix}{key}:{ws}{REDACTED_PLACEHOLDER}")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    total_redacted += inline_colon_count;

    // 4c. G-code / firmware Wi-Fi provisioning commands:
    //     M587/M588/M589 S/P parameters, GRBL $73/$74/$75, FluidNC $STA/$AP/$WiFi,
    //     ESP3D [ESP100]/[ESP101]/[ESP105]/[ESP106], AT+CWJAP / AT+CWSAP.
    let mut wifi_cmd_count = 0usize;
    text = M58X_LINE_RE
        .replace_all(&text, |line_caps: &regex::Captures<'_>| {
            let cmd = &line_caps[1];
            let args = &line_caps[2];
            let replaced_args = M58X_PARAM_RE.replace_all(args, |caps: &regex::Captures<'_>| {
                let lead = &caps[1];
                let param = &caps[2];
                let gap = &caps[3];
                if let Some(edq) = caps.get(4) {
                    if edq.as_str() == REDACTED_PLACEHOLDER {
                        return caps[0].to_owned();
                    }
                    wifi_cmd_count += 1;
                    format!("{lead}{param}{gap}\\\"{REDACTED_PLACEHOLDER}\\\"")
                } else if let Some(dq) = caps.get(5) {
                    if dq.as_str() == REDACTED_PLACEHOLDER {
                        return caps[0].to_owned();
                    }
                    wifi_cmd_count += 1;
                    format!("{lead}{param}{gap}\"{REDACTED_PLACEHOLDER}\"")
                } else if let Some(sq) = caps.get(6) {
                    if sq.as_str() == REDACTED_PLACEHOLDER {
                        return caps[0].to_owned();
                    }
                    wifi_cmd_count += 1;
                    format!("{lead}{param}{gap}'{REDACTED_PLACEHOLDER}'")
                } else if let Some(unq) = caps.get(7) {
                    if unq.as_str() == REDACTED_PLACEHOLDER {
                        return caps[0].to_owned();
                    }
                    wifi_cmd_count += 1;
                    format!("{lead}{param}{gap}{REDACTED_PLACEHOLDER}")
                } else {
                    caps[0].to_owned()
                }
            });
            format!("{cmd}{replaced_args}")
        })
        .into_owned();
    text = GRBL_WIFI_SETTING_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            if let Some(dq) = caps.get(2) {
                if dq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                wifi_cmd_count += 1;
                format!("{prefix}\"{REDACTED_PLACEHOLDER}\"")
            } else if let Some(sq) = caps.get(3) {
                if sq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                wifi_cmd_count += 1;
                format!("{prefix}'{REDACTED_PLACEHOLDER}'")
            } else if let Some(unq) = caps.get(4) {
                if unq.as_str().trim() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                wifi_cmd_count += 1;
                format!("{prefix}{REDACTED_PLACEHOLDER}")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    text = FLUIDNC_WIFI_SETTING_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let subkey = &caps[2];
            if !is_sensitive_key(subkey) {
                return caps[0].to_owned();
            }
            if let Some(dq) = caps.get(3) {
                if dq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                wifi_cmd_count += 1;
                format!("{prefix}\"{REDACTED_PLACEHOLDER}\"")
            } else if let Some(sq) = caps.get(4) {
                if sq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                wifi_cmd_count += 1;
                format!("{prefix}'{REDACTED_PLACEHOLDER}'")
            } else if let Some(unq) = caps.get(5) {
                if unq.as_str().trim() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                wifi_cmd_count += 1;
                format!("{prefix}{REDACTED_PLACEHOLDER}")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    text = ESP_WIFI_CMD_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let val = &caps[2];
            if val.trim() == REDACTED_PLACEHOLDER {
                caps[0].to_owned()
            } else {
                wifi_cmd_count += 1;
                format!("{prefix}{REDACTED_PLACEHOLDER}")
            }
        })
        .into_owned();
    text = AT_WIFI_CMD_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let val = &caps[2];
            if val.trim() == REDACTED_PLACEHOLDER {
                caps[0].to_owned()
            } else {
                wifi_cmd_count += 1;
                format!("{prefix}{REDACTED_PLACEHOLDER}")
            }
        })
        .into_owned();
    total_redacted += wifi_cmd_count;

    // 5. URL query / form `name=value` (quoted and unquoted) pairs whose key is sensitive.
    let mut query_count = 0usize;
    text = QUOTED_KV_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let key = &caps[2];
            if !is_sensitive_key(key) {
                return caps[0].to_owned();
            }
            if let Some(dq) = caps.get(3) {
                if dq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                query_count += 1;
                format!("{prefix}{key}=\"{REDACTED_PLACEHOLDER}\"")
            } else if let Some(sq) = caps.get(4) {
                if sq.as_str() == REDACTED_PLACEHOLDER {
                    return caps[0].to_owned();
                }
                query_count += 1;
                format!("{prefix}{key}='{REDACTED_PLACEHOLDER}'")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    text = QUERY_PARAM_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let key = &caps[2];
            let val = &caps[3];
            if is_sensitive_key(key) && val != REDACTED_PLACEHOLDER {
                query_count += 1;
                format!("{prefix}{key}={REDACTED_PLACEHOLDER}")
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    total_redacted += query_count;

    // 6. Local user home paths (`/Users/<name>`, `/home/<name>`, `C:\Users\<name>`).
    let mut home_count = 0usize;
    text = HOME_UNIX_RE
        .replace_all(&text, |_: &regex::Captures<'_>| {
            home_count += 1;
            USERHOME_PLACEHOLDER
        })
        .into_owned();
    text = HOME_WIN_RE
        .replace_all(&text, |_: &regex::Captures<'_>| {
            home_count += 1;
            USERHOME_PLACEHOLDER
        })
        .into_owned();
    total_redacted += home_count;

    // 7. Standalone email addresses.
    let mut email_count = 0usize;
    text = EMAIL_RE
        .replace_all(&text, |_: &regex::Captures<'_>| {
            email_count += 1;
            REDACTED_PLACEHOLDER
        })
        .into_owned();
    total_redacted += email_count;

    // 8. JWTs and UUIDs.
    let mut token_count = 0usize;
    text = JWT_RE
        .replace_all(&text, |_: &regex::Captures<'_>| {
            token_count += 1;
            REDACTED_PLACEHOLDER
        })
        .into_owned();
    text = UUID_RE
        .replace_all(&text, |_: &regex::Captures<'_>| {
            token_count += 1;
            REDACTED_PLACEHOLDER
        })
        .into_owned();

    // 9. Standalone high-entropy alphanumeric+digit tokens (>= 24 chars).
    text = HIGH_ENTROPY_TOKEN_RE
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            let matched = &caps[0];
            if is_high_entropy_token(matched) {
                token_count += 1;
                REDACTED_PLACEHOLDER.to_owned()
            } else {
                matched.to_owned()
            }
        })
        .into_owned();
    total_redacted += token_count;

    (text, total_redacted)
}

/// Collects exact byte ranges `(start, end)` within a UTF-8 text slice that contain
/// sensitive secret values so binary payloads can be scrubbed in-place with `'X'` bytes.
fn collect_sensitive_byte_spans(slice: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();

    // JSON nested objects under sensitive keys (handles `"auth": {"foo": "bar"}`).
    collect_json_sensitive_spans(slice, &mut spans);

    // Fragmented or flat JSON `"key": "val"` and `"key": 12345`.
    for caps in JSON_KV_STRING_RE.captures_iter(slice) {
        if let (Some(k), Some(v)) = (caps.get(1), caps.get(2))
            && is_sensitive_key(k.as_str())
            && !v.is_empty()
            && v.as_str() != REDACTED_PLACEHOLDER
        {
            spans.push((v.start(), v.end()));
        }
    }
    for caps in JSON_KV_SCALAR_RE.captures_iter(slice) {
        if let (Some(k), Some(v)) = (caps.get(1), caps.get(2))
            && is_sensitive_key(k.as_str())
            && !v.is_empty()
        {
            spans.push((v.start(), v.end()));
        }
    }

    // HTTP sensitive headers.
    for caps in HTTP_HEADER_RE.captures_iter(slice) {
        if let (Some(name), Some(val)) = (caps.get(1), caps.get(3))
            && is_sensitive_key(name.as_str())
            && !val.is_empty()
        {
            let trimmed = val.as_str().trim();
            if let Some((scheme, rest)) = trimmed.split_once(' ')
                && matches!(
                    scheme.to_ascii_lowercase().as_str(),
                    "bearer" | "basic" | "digest"
                )
            {
                let rest_trimmed = rest.trim();
                if let Some(rel) = val.as_str().find(rest_trimmed) {
                    spans.push((val.start() + rel, val.start() + rel + rest_trimmed.len()));
                }
            } else {
                spans.push((val.start(), val.end()));
            }
        }
    }

    // Inline `Bearer` / `Basic` / `Digest` tokens.
    for caps in AUTH_SCHEME_RE.captures_iter(slice) {
        if let Some(secret) = caps.get(3) {
            spans.push((secret.start(), secret.end()));
        }
    }

    // Inline `key: value` pairs whose key is sensitive.
    for caps in INLINE_COLON_KV_RE.captures_iter(slice) {
        if let Some(key) = caps.get(2)
            && is_sensitive_key(key.as_str())
        {
            if let Some(v) = caps.get(4).or_else(|| caps.get(5)) {
                if !v.is_empty() && v.as_str() != REDACTED_PLACEHOLDER {
                    spans.push((v.start(), v.end()));
                }
            } else if let Some(v) = caps.get(6)
                && !v.is_empty()
                && v.as_str() != REDACTED_PLACEHOLDER
                && !matches!(
                    v.as_str().to_ascii_lowercase().as_str(),
                    "bearer" | "basic" | "digest"
                )
            {
                spans.push((v.start(), v.end()));
            }
        }
    }

    // G-code / firmware Wi-Fi provisioning commands.
    for line_caps in M58X_LINE_RE.captures_iter(slice) {
        if let Some(args) = line_caps.get(2) {
            let base = args.start();
            for caps in M58X_PARAM_RE.captures_iter(args.as_str()) {
                if let Some(v) = caps
                    .get(4)
                    .or_else(|| caps.get(5))
                    .or_else(|| caps.get(6))
                    .or_else(|| caps.get(7))
                    && !v.is_empty()
                    && v.as_str() != REDACTED_PLACEHOLDER
                {
                    spans.push((base + v.start(), base + v.end()));
                }
            }
        }
    }
    for caps in GRBL_WIFI_SETTING_RE.captures_iter(slice) {
        if let Some(v) = caps.get(2).or_else(|| caps.get(3)).or_else(|| caps.get(4))
            && !v.is_empty()
            && v.as_str().trim() != REDACTED_PLACEHOLDER
        {
            spans.push((v.start(), v.end()));
        }
    }
    for caps in FLUIDNC_WIFI_SETTING_RE.captures_iter(slice) {
        if let Some(subkey) = caps.get(2)
            && is_sensitive_key(subkey.as_str())
            && let Some(v) = caps.get(3).or_else(|| caps.get(4)).or_else(|| caps.get(5))
            && !v.is_empty()
            && v.as_str().trim() != REDACTED_PLACEHOLDER
        {
            spans.push((v.start(), v.end()));
        }
    }
    for caps in ESP_WIFI_CMD_RE.captures_iter(slice) {
        if let Some(v) = caps.get(2)
            && !v.is_empty()
            && v.as_str().trim() != REDACTED_PLACEHOLDER
        {
            spans.push((v.start(), v.end()));
        }
    }
    for caps in AT_WIFI_CMD_RE.captures_iter(slice) {
        if let Some(v) = caps.get(2)
            && !v.is_empty()
            && v.as_str().trim() != REDACTED_PLACEHOLDER
        {
            spans.push((v.start(), v.end()));
        }
    }

    // Query / form sensitive parameters (quoted and unquoted).
    for caps in QUOTED_KV_RE.captures_iter(slice) {
        if let Some(key) = caps.get(2)
            && is_sensitive_key(key.as_str())
            && let Some(val) = caps.get(3).or_else(|| caps.get(4))
            && !val.is_empty()
            && val.as_str() != REDACTED_PLACEHOLDER
        {
            spans.push((val.start(), val.end()));
        }
    }
    for caps in QUERY_PARAM_RE.captures_iter(slice) {
        if let (Some(key), Some(val)) = (caps.get(2), caps.get(3))
            && is_sensitive_key(key.as_str())
            && !val.is_empty()
        {
            spans.push((val.start(), val.end()));
        }
    }

    // Local user home paths.
    for m in HOME_UNIX_RE.find_iter(slice) {
        spans.push((m.start(), m.end()));
    }
    for m in HOME_WIN_RE.find_iter(slice) {
        spans.push((m.start(), m.end()));
    }

    // Emails, JWTs, UUIDs, high-entropy tokens.
    for m in EMAIL_RE.find_iter(slice) {
        spans.push((m.start(), m.end()));
    }
    for m in JWT_RE.find_iter(slice) {
        spans.push((m.start(), m.end()));
    }
    for m in UUID_RE.find_iter(slice) {
        spans.push((m.start(), m.end()));
    }
    for m in HIGH_ENTROPY_TOKEN_RE.find_iter(slice) {
        if is_high_entropy_token(m.as_str()) {
            spans.push((m.start(), m.end()));
        }
    }

    merge_spans(spans)
}

/// Recursive-descent scanner over embedded JSON to capture nested scalar values
/// inside sensitive parent objects (e.g. `"auth": {"code": "123456"}`).
fn collect_json_sensitive_spans(slice: &str, out: &mut Vec<(usize, usize)>) {
    let bytes = slice.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'{' || bytes[pos] == b'[' {
            let mut cursor = pos;
            if scan_json_value_spans(bytes, &mut cursor, false, out) {
                pos = cursor;
                continue;
            }
        }
        pos += 1;
    }
}

fn skip_json_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\r' | b'\n') {
        *pos += 1;
    }
}

fn scan_json_string_bounds(bytes: &[u8], pos: &mut usize) -> Option<(usize, usize)> {
    if bytes.get(*pos) != Some(&b'"') {
        return None;
    }
    let content_start = *pos + 1;
    let mut idx = content_start;
    let mut escaped = false;
    while idx < bytes.len() {
        let b = bytes[idx];
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            *pos = idx + 1;
            return Some((content_start, idx));
        }
        idx += 1;
    }
    None
}

fn scan_json_value_spans(
    bytes: &[u8],
    pos: &mut usize,
    parent_sensitive: bool,
    out: &mut Vec<(usize, usize)>,
) -> bool {
    skip_json_ws(bytes, pos);
    let Some(&first) = bytes.get(*pos) else {
        return false;
    };
    match first {
        b'{' => {
            *pos += 1;
            skip_json_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b'}') {
                *pos += 1;
                return true;
            }
            loop {
                skip_json_ws(bytes, pos);
                let Some((k_start, k_end)) = scan_json_string_bounds(bytes, pos) else {
                    return false;
                };
                let key = std::str::from_utf8(&bytes[k_start..k_end]).unwrap_or("");
                let sensitive = parent_sensitive || is_sensitive_key(key);
                skip_json_ws(bytes, pos);
                if bytes.get(*pos) != Some(&b':') {
                    return false;
                }
                *pos += 1;
                if !scan_json_value_spans(bytes, pos, sensitive, out) {
                    return false;
                }
                skip_json_ws(bytes, pos);
                match bytes.get(*pos) {
                    Some(&b',') => {
                        *pos += 1;
                    }
                    Some(&b'}') => {
                        *pos += 1;
                        return true;
                    }
                    _ => return false,
                }
            }
        }
        b'[' => {
            *pos += 1;
            skip_json_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b']') {
                *pos += 1;
                return true;
            }
            loop {
                if !scan_json_value_spans(bytes, pos, parent_sensitive, out) {
                    return false;
                }
                skip_json_ws(bytes, pos);
                match bytes.get(*pos) {
                    Some(&b',') => {
                        *pos += 1;
                    }
                    Some(&b']') => {
                        *pos += 1;
                        return true;
                    }
                    _ => return false,
                }
            }
        }
        b'"' => {
            let Some((s, e)) = scan_json_string_bounds(bytes, pos) else {
                return false;
            };
            if parent_sensitive && s < e {
                out.push((s, e));
            }
            true
        }
        b't' => {
            if bytes[*pos..].starts_with(b"true") {
                if parent_sensitive {
                    out.push((*pos, *pos + 4));
                }
                *pos += 4;
                true
            } else {
                false
            }
        }
        b'f' => {
            if bytes[*pos..].starts_with(b"false") {
                if parent_sensitive {
                    out.push((*pos, *pos + 5));
                }
                *pos += 5;
                true
            } else {
                false
            }
        }
        b'n' => {
            if bytes[*pos..].starts_with(b"null") {
                *pos += 4;
                true
            } else {
                false
            }
        }
        b'-' | b'0'..=b'9' => {
            let start = *pos;
            while *pos < bytes.len()
                && matches!(bytes[*pos], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            {
                *pos += 1;
            }
            if parent_sensitive && start < *pos {
                out.push((start, *pos));
            }
            true
        }
        _ => false,
    }
}

fn merge_spans(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    spans.retain(|(s, e)| s < e);
    spans.sort_unstable_by_key(|&(s, e)| (s, e));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (s, e) in spans {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    merged
}

fn is_printable_text_byte(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | 0x20..=0x7E)
}

/// Decoded RFC 6455 WebSocket frame with its payload already unmasked.
#[derive(Debug, Clone)]
struct DecodedWsFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// Parsed RFC 6455 WebSocket frame header.
#[derive(Debug, Clone, Copy)]
struct WsFrameHeader {
    fin: bool,
    opcode: u8,
    masked: bool,
    header_len: usize,
    mask_key: Option<[u8; 4]>,
    payload_len: usize,
}

/// Inspects the start of `bytes` as an RFC 6455 WebSocket frame header.
///
/// Returns `Some(WsFrameHeader)` if `bytes` begins with a syntactically valid
/// RFC 6455 frame header whose header bytes are completely present in `bytes`.
fn parse_ws_frame_header(bytes: &[u8]) -> Option<WsFrameHeader> {
    if bytes.len() < 2 {
        return None;
    }
    let byte0 = bytes[0];
    let byte1 = bytes[1];
    // Reject non-zero reserved bits (RSV1-3) so normal ASCII/binary frames never match.
    if (byte0 & 0x70) != 0 {
        return None;
    }
    let fin = (byte0 & 0x80) != 0;
    let opcode = byte0 & 0x0F;
    if !matches!(opcode, 0x0..=0x2 | 0x8..=0xA) {
        return None;
    }
    let masked = (byte1 & 0x80) != 0;
    let len7 = byte1 & 0x7F;
    // RFC 6455 §5.5: control frames MUST NOT be fragmented and MUST have payload <= 125.
    if opcode >= 0x8 && (!fin || len7 > 125) {
        return None;
    }

    let (mut pos, payload_len) = match len7 {
        0..=125 => (2usize, usize::from(len7)),
        126 => {
            if bytes.len() < 4 {
                return None;
            }
            let len = u16::from_be_bytes([bytes[2], bytes[3]]);
            (4usize, usize::from(len))
        }
        127 => {
            if bytes.len() < 10 {
                return None;
            }
            let raw_len = u64::from_be_bytes([
                bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9],
            ]);
            // RFC 6455 §5.2: most significant bit MUST be 0.
            if (raw_len & (1u64 << 63)) != 0 {
                return None;
            }
            let len = usize::try_from(raw_len).ok()?;
            (10usize, len)
        }
        _ => return None,
    };

    let mask_key = if masked {
        if bytes.len() < pos + 4 {
            return None;
        }
        let key = [bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]];
        pos += 4;
        Some(key)
    } else {
        None
    };

    Some(WsFrameHeader {
        fin,
        opcode,
        masked,
        header_len: pos,
        mask_key,
        payload_len,
    })
}

/// Classification of the leading bytes of a TCP stream buffer for WebSocket frame reassembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsLeadingFrame {
    /// Complete RFC 6455 frame of `total_len` bytes is present at the start of the buffer.
    Complete(usize),
    /// Valid RFC 6455 frame header (or partial header) needing more bytes (total `expected_len` when known).
    Incomplete(Option<usize>),
    /// Buffer does not begin with a valid RFC 6455 WebSocket frame.
    NotWebSocket,
}

/// Checks whether `bytes` begins with a valid RFC 6455 WebSocket frame and whether
/// the complete frame is already available.
pub fn inspect_leading_ws_frame(bytes: &[u8]) -> WsLeadingFrame {
    if bytes.is_empty() {
        return WsLeadingFrame::NotWebSocket;
    }
    let byte0 = bytes[0];
    if (byte0 & 0x70) != 0 {
        return WsLeadingFrame::NotWebSocket;
    }
    let fin = (byte0 & 0x80) != 0;
    let opcode = byte0 & 0x0F;
    if !matches!(opcode, 0x0..=0x2 | 0x8..=0xA) {
        return WsLeadingFrame::NotWebSocket;
    }
    if opcode >= 0x8 && !fin {
        return WsLeadingFrame::NotWebSocket;
    }
    if bytes.len() < 2 {
        return WsLeadingFrame::Incomplete(None);
    }
    let byte1 = bytes[1];
    let masked = (byte1 & 0x80) != 0;
    let len7 = byte1 & 0x7F;
    if opcode >= 0x8 && len7 > 125 {
        return WsLeadingFrame::NotWebSocket;
    }
    let needed_header = match len7 {
        0..=125 => 2,
        126 => 4,
        127 => 10,
        _ => return WsLeadingFrame::NotWebSocket,
    } + if masked { 4 } else { 0 };
    if bytes.len() < needed_header {
        return WsLeadingFrame::Incomplete(None);
    }
    let Some(hdr) = parse_ws_frame_header(bytes) else {
        return WsLeadingFrame::NotWebSocket;
    };
    let Some(total_len) = hdr.header_len.checked_add(hdr.payload_len) else {
        return WsLeadingFrame::NotWebSocket;
    };
    if bytes.len() >= total_len {
        WsLeadingFrame::Complete(total_len)
    } else {
        WsLeadingFrame::Incomplete(Some(total_len))
    }
}

fn unmask_ws_payload(raw_payload: &[u8], mask_key: Option<[u8; 4]>) -> Vec<u8> {
    match mask_key {
        Some(mask) => raw_payload
            .iter()
            .enumerate()
            .map(|(idx, &b)| b ^ mask[idx & 3])
            .collect(),
        None => raw_payload.to_vec(),
    }
}

fn looks_like_text_payload(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if let Ok(text) = std::str::from_utf8(bytes)
        && !text
            .bytes()
            .any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r') || b == 0x7F)
    {
        return true;
    }
    let printable = bytes.iter().filter(|&&b| is_printable_text_byte(b)).count();
    printable * 4 >= bytes.len() * 3
}

/// Attempts to parse `raw` as one or more RFC 6455 WebSocket frames, unmasking
/// every masked payload before any redaction runs.
fn decode_websocket_frames(raw: &[u8]) -> Option<Vec<DecodedWsFrame>> {
    if raw.len() < 2 {
        return None;
    }

    // 1. Exact sequence of one or more complete RFC 6455 frames covering all of `raw`.
    let mut offset = 0usize;
    let mut frames = Vec::new();
    while offset < raw.len() {
        let Some(hdr) = parse_ws_frame_header(&raw[offset..]) else {
            frames.clear();
            break;
        };
        let remaining_after_header = raw.len().saturating_sub(offset + hdr.header_len);
        if hdr.payload_len > remaining_after_header {
            frames.clear();
            break;
        }
        let payload_start = offset + hdr.header_len;
        let payload_end = payload_start + hdr.payload_len;
        let payload = unmask_ws_payload(&raw[payload_start..payload_end], hdr.mask_key);
        frames.push(DecodedWsFrame {
            fin: hdr.fin,
            opcode: hdr.opcode,
            payload,
        });
        offset = payload_end;
    }
    if !frames.is_empty() && offset == raw.len() {
        return Some(frames);
    }

    // 2. Fallback for a single masked data frame truncated (e.g. by capture `max_bytes`):
    //    unmask the available prefix if it decodes as textual data so masked secrets
    //    never survive even in truncated captures.
    if let Some(hdr) = parse_ws_frame_header(raw)
        && hdr.masked
        && matches!(hdr.opcode, 0x0..=0x2)
        && hdr.header_len < raw.len()
        && hdr.payload_len > raw.len() - hdr.header_len
    {
        let unmasked = unmask_ws_payload(&raw[hdr.header_len..], hdr.mask_key);
        if looks_like_text_payload(&unmasked) {
            return Some(vec![DecodedWsFrame {
                fin: hdr.fin,
                opcode: hdr.opcode,
                payload: unmasked,
            }]);
        }
    }

    None
}

/// Encodes an RFC 6455 WebSocket frame with the MASK bit cleared (`0`) and no mask key.
fn encode_unmasked_ws_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + payload.len());
    let byte0 = if fin { 0x80 } else { 0x00 } | (opcode & 0x0F);
    out.push(byte0);
    let len = payload.len();
    if len <= 125 {
        out.push(len as u8);
    } else if len <= u16::MAX as usize {
        out.push(126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

fn ws_opcode_label(opcode: u8) -> &'static str {
    match opcode {
        0x0 => "cont",
        0x1 => "text",
        0x2 => "binary",
        0x8 => "close",
        0x9 => "ping",
        0xA => "pong",
        _ => "frame",
    }
}

fn redact_websocket_frames(frames: &[DecodedWsFrame]) -> (String, Vec<u8>, usize) {
    let mut previews = Vec::with_capacity(frames.len());
    let mut encoded = Vec::new();
    let mut total_count = 0usize;

    for frame in frames {
        let (scrubbed_payload, scrub_count) = scrub_raw_bytes_plain(&frame.payload);
        let (payload_preview, preview_count) = redact_bytes_preview_plain(&frame.payload);
        total_count += scrub_count.max(preview_count);

        encoded.extend_from_slice(&encode_unmasked_ws_frame(
            frame.fin,
            frame.opcode,
            &scrubbed_payload,
        ));

        let label = ws_opcode_label(frame.opcode);
        if payload_preview.is_empty() {
            previews.push(format!("[ws {label}]"));
        } else {
            previews.push(format!("[ws {label}] {payload_preview}"));
        }
    }

    (previews.join(" | "), encoded, total_count)
}

/// Scrubs sensitive byte spans inside any ASCII/UTF-8 slices of `raw` in-place with `'X'`
/// bytes of matching length so raw secrets never survive hex or binary encoding.
///
/// If `raw` contains RFC 6455 WebSocket frame(s), masked payloads are unmasked FIRST,
/// redacted, and re-emitted with the MASK bit cleared so neither masked secrets nor
/// mask keys survive in captured output.
pub fn scrub_raw_bytes(raw: &[u8]) -> (Vec<u8>, usize) {
    if let Some(frames) = decode_websocket_frames(raw) {
        let (_preview, encoded, count) = redact_websocket_frames(&frames);
        return (encoded, count);
    }
    scrub_raw_bytes_plain(raw)
}

fn scrub_raw_bytes_plain(raw: &[u8]) -> (Vec<u8>, usize) {
    let mut scrubbed = raw.to_vec();
    let mut count = 0usize;

    // If the entire buffer is valid UTF-8 without binary control bytes, scan directly.
    if let Ok(text) = std::str::from_utf8(raw)
        && !text
            .bytes()
            .any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r') || b == 0x7F)
    {
        let spans = collect_sensitive_byte_spans(text);
        count += spans.len();
        for (s, e) in spans {
            scrubbed[s..e].fill(b'X');
        }
        return (scrubbed, count);
    }

    // Otherwise scan maximal printable ASCII runs inside binary frames.
    let mut idx = 0usize;
    while idx < raw.len() {
        if is_printable_text_byte(raw[idx]) {
            let start = idx;
            while idx < raw.len() && is_printable_text_byte(raw[idx]) {
                idx += 1;
            }
            if let Ok(slice) = std::str::from_utf8(&raw[start..idx]) {
                let spans = collect_sensitive_byte_spans(slice);
                count += spans.len();
                for (s, e) in spans {
                    scrubbed[start + s..start + e].fill(b'X');
                }
            }
        } else {
            idx += 1;
        }
    }

    (scrubbed, count)
}

fn format_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn format_hex_preview(bytes: &[u8], max_bytes: usize) -> String {
    let shown = bytes.len().min(max_bytes);
    let mut parts = Vec::with_capacity(shown);
    for &b in &bytes[..shown] {
        parts.push(format!("{b:02x}"));
    }
    if bytes.len() > max_bytes {
        format!("{} ...", parts.join(" "))
    } else {
        parts.join(" ")
    }
}

/// Converts printable UTF-8 chunks through [`redact_text`] and summarizes binary payloads
/// safely without leaking ASCII secrets embedded inside binary frames.
pub fn redact_bytes_preview(raw: &[u8]) -> String {
    redact_bytes_preview_counting(raw).0
}

fn redact_bytes_preview_counting(raw: &[u8]) -> (String, usize) {
    if raw.is_empty() {
        return (String::new(), 0);
    }
    if let Some(frames) = decode_websocket_frames(raw) {
        let (preview, _encoded, count) = redact_websocket_frames(&frames);
        return (preview, count);
    }
    redact_bytes_preview_plain(raw)
}

fn redact_bytes_preview_plain(raw: &[u8]) -> (String, usize) {
    if raw.is_empty() {
        return (String::new(), 0);
    }

    // Pure printable UTF-8 frame: pass directly through `redact_text_counting`.
    if let Ok(text) = std::str::from_utf8(raw)
        && !text
            .bytes()
            .any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r') || b == 0x7F)
    {
        return redact_text_counting(text);
    }

    // Mixed or binary payload: scrub raw bytes first so no unredacted byte can leak even in hex.
    let (scrubbed, scrub_count) = scrub_raw_bytes_plain(raw);

    let mut segments: Vec<String> = Vec::new();
    let mut pending_bin_bytes = 0usize;
    let mut text_redactions = 0usize;
    let mut idx = 0usize;
    let mut found_printable_run = false;

    while idx < raw.len() {
        if is_printable_text_byte(raw[idx]) {
            let start = idx;
            while idx < raw.len() && is_printable_text_byte(raw[idx]) {
                idx += 1;
            }
            if idx - start >= 4 {
                if pending_bin_bytes > 0 {
                    segments.push(format!("<bin {pending_bin_bytes}B>"));
                    pending_bin_bytes = 0;
                }
                found_printable_run = true;
                if let Ok(slice) = std::str::from_utf8(&raw[start..idx]) {
                    let (redacted, c) = redact_text_counting(slice);
                    text_redactions += c;
                    segments.push(redacted);
                }
            } else {
                pending_bin_bytes += idx - start;
            }
        } else {
            let start = idx;
            while idx < raw.len() && !is_printable_text_byte(raw[idx]) {
                idx += 1;
            }
            pending_bin_bytes += idx - start;
        }
    }
    if pending_bin_bytes > 0 {
        segments.push(format!("<bin {pending_bin_bytes}B>"));
    }

    if !found_printable_run {
        return (
            format!(
                "[binary {} bytes: {}]",
                scrubbed.len(),
                format_hex_preview(&scrubbed, 32)
            ),
            scrub_count,
        );
    }

    (segments.join(" "), text_redactions.max(scrub_count))
}

/// Returns `(redacted_text_preview, redacted_hex)` for a captured frame.
///
/// Sensitive byte spans inside UTF-8/JSON/HTTP/query segments are scrubbed in-place with `'X'`
/// bytes before hex encoding so unredacted tokens never survive in either the human-readable
/// transcript or the machine-readable JSONL payload.
pub fn redact_payload_for_bundle(raw: &[u8]) -> (String, String) {
    let (preview, hex, _) = redact_payload_for_bundle_counting(raw);
    (preview, hex)
}

/// Like [`redact_payload_for_bundle`], also returning the number of redacted items detected.
pub fn redact_payload_for_bundle_counting(raw: &[u8]) -> (String, String, usize) {
    if let Some(frames) = decode_websocket_frames(raw) {
        let (preview, encoded, count) = redact_websocket_frames(&frames);
        return (preview, format_hex_bytes(&encoded), count);
    }
    let (scrubbed, scrub_count) = scrub_raw_bytes_plain(raw);
    let (preview, preview_count) = redact_bytes_preview_plain(raw);
    let redacted_hex = format_hex_bytes(&scrubbed);
    (preview, redacted_hex, scrub_count.max(preview_count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sensitive_key_detection_matches_required_keys_without_false_positives() {
        for sensitive in [
            "token",
            "sessionToken",
            "access_token",
            "secret",
            "clientSecret",
            "password",
            "wifiPassword",
            "passwd",
            "pwd",
            "wifi_pwd",
            "ssid",
            "wifi_ssid",
            "serial",
            "serialNumber",
            "signature",
            "cookie",
            "Set-Cookie",
            "digest",
            "device_sn",
            "machine_sn",
            "sn",
            "mac",
            "macaddr",
            "macAddress",
            "deviceid",
            "device_id",
            "deviceId",
            "uuid",
            "key",
            "userkey",
            "userKey",
            "wifiname",
            "wifiName",
            "bssid",
            "authorization",
            "Authorization",
            "email",
            "user_email",
            "username",
            "userName",
            "api_key",
            "apikey",
            "access_key",
            "auth",
            "X-Auth-Token",
        ] {
            assert!(
                is_sensitive_key(sensitive),
                "expected sensitive: {sensitive}"
            );
        }

        for benign in [
            "gcode", "speed", "power", "width", "height", "status", "mode", "version", "firmware",
            "snapshot", "macro", "author", "keyboard", "x", "y", "z", "ok",
        ] {
            assert!(!is_sensitive_key(benign), "unexpected sensitive: {benign}");
        }
    }

    #[test]
    fn redact_json_value_scrubs_nested_sensitive_scalars_and_keeps_nulls() {
        let mut val = json!({
            "sessionToken": "super_secret_token_999",
            "ssid": "MyHomeWifi",
            "sn": "SN12345678",
            "pin_key": 123456,
            "null_secret": null,
            "nested": {
                "wifiPassword": "hunter2",
                "email": "maker@example.com",
                "auth": {
                    "opaque": "nested_secret_val"
                },
                "speed": 1200,
                "status": "idle"
            }
        });

        let count = redact_json_value_counting(&mut val);
        assert!(count >= 6);
        assert_eq!(val["sessionToken"], "[REDACTED]");
        assert_eq!(val["ssid"], "[REDACTED]");
        assert_eq!(val["sn"], "[REDACTED]");
        assert_eq!(val["pin_key"], "[REDACTED]");
        assert!(val["null_secret"].is_null());
        assert_eq!(val["nested"]["wifiPassword"], "[REDACTED]");
        assert_eq!(val["nested"]["email"], "[REDACTED]");
        assert_eq!(val["nested"]["auth"]["opaque"], "[REDACTED]");
        assert_eq!(val["nested"]["speed"], 1200);
        assert_eq!(val["nested"]["status"], "idle");
    }

    #[test]
    fn redact_text_scrubs_headers_queries_paths_emails_tokens_and_preserves_gcode() {
        let http = concat!(
            "POST /v1/processing/upload/config?token=secret_query_val&mode=fast&ssid=HomeNet HTTP/1.1\r\n",
            "Host: 192.168.1.50\r\n",
            "Authorization: Bearer AbCdEfGhIjKlMnOpQrStUvWxYz0123456789\r\n",
            "Cookie: session=xyz987; theme=dark\r\n",
            "X-Auth-Token: private_header_token_123456\r\n",
            "\r\n",
            "{\"sessionToken\":\"super_secret_token_999\",\"email\":\"user@example.org\",\"path\":\"/Users/alice/projects/box.svg\",\"win\":\"C:\\\\Users\\\\Bob\\\\cut.gc\",\"linux\":\"/home/carol/job.gc\"}"
        );

        let redacted = redact_text(http);
        for forbidden in [
            "secret_query_val",
            "HomeNet",
            "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789",
            "xyz987",
            "private_header_token_123456",
            "super_secret_token_999",
            "user@example.org",
            "alice",
            "Bob",
            "carol",
        ] {
            assert!(
                !redacted.contains(forbidden),
                "leaked `{forbidden}` in:\n{redacted}"
            );
        }

        assert!(redacted.contains("/v1/processing/upload/config"));
        assert!(redacted.contains("mode=fast"));
        assert!(redacted.contains("Authorization: Bearer [REDACTED]"));
        assert!(redacted.contains("Cookie: [REDACTED]"));
        assert!(redacted.contains("X-Auth-Token: [REDACTED]"));
        assert!(redacted.contains("<userhome>/projects/box.svg"));
        assert!(redacted.contains("<userhome>/job.gc"));

        // Preserves G-code, GRBL status lines, and normal paths.
        for preserved in [
            "G1X90Y94S10F1200",
            "G0 X10.5 Y20.25",
            "<Idle|MPos:0.000,0.000,0.000|FS:0,0>",
            "[VER:1.1h.20190825:]",
            "$$",
            "ok",
            "/v1/processing/upload/config",
        ] {
            assert_eq!(
                redact_text(preserved),
                preserved,
                "must preserve `{preserved}`"
            );
        }

        // Standalone high-entropy token >= 24 chars with letters + digits is scrubbed.
        let standalone = "raw payload a1b2c3d4e5f6g7h8i9j0k1l2m3n4 done";
        assert_eq!(redact_text(standalone), "raw payload [REDACTED] done");
    }

    #[test]
    fn redact_payload_for_bundle_scrubs_secrets_inside_binary_frames_before_hex() {
        let mut frame = vec![0x81u8, 0x00, 0x01, 0x02];
        frame.extend_from_slice(
            br#"{"sessionToken":"super_secret_token_999","ssid":"MyHomeWifi","sn":"SN12345678"}"#,
        );
        frame.extend_from_slice(&[0x00, 0xff]);

        let (preview, hex) = redact_payload_for_bundle(&frame);

        // Decode hex back to bytes to prove nothing survived hex encoding either.
        let decoded: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let decoded_lossy = String::from_utf8_lossy(&decoded);

        for secret in ["super_secret_token_999", "MyHomeWifi", "SN12345678"] {
            assert!(
                !preview.contains(secret),
                "preview leaked {secret}: {preview}"
            );
            assert!(
                !decoded_lossy.contains(secret),
                "hex payload leaked {secret}: {decoded_lossy}"
            );
        }
        assert_eq!(
            decoded.len(),
            frame.len(),
            "in-place scrubbing preserves frame length"
        );
        assert!(preview.contains("[REDACTED]"));
        assert!(preview.contains("<bin 4B>"));
        assert!(preview.contains("<bin 2B>"));
    }

    #[test]
    fn pure_binary_frame_summarizes_safely() {
        let raw = [0xaa, 0x55, 0x01, 0x02, 0x00, 0xff];
        let preview = redact_bytes_preview(&raw);
        assert_eq!(preview, "[binary 6 bytes: aa 55 01 02 00 ff]");
    }

    fn build_masked_ws_frame(opcode: u8, payload: &[u8], mask_key: [u8; 4]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(0x80 | (opcode & 0x0F));
        let len = payload.len();
        if len <= 125 {
            frame.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask_key);
        for (idx, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask_key[idx & 3]);
        }
        frame
    }

    #[test]
    fn masked_websocket_frame_is_unmasked_redacted_and_reemitted_unmasked() {
        let mask_key = [0x37, 0xfa, 0x21, 0x3d];
        let secret_json = br#"{"ssid":"HomeWifi","password":"SecretWifiPassword123","passes":3}"#;
        let masked_frame = build_masked_ws_frame(0x1, secret_json, mask_key);
        let masked_payload_hex = format_hex_bytes(&masked_frame[6..]);

        let (preview, hex, count) = redact_payload_for_bundle_counting(&masked_frame);
        assert!(count >= 2, "expected at least 2 redactions, got {count}");
        assert!(preview.contains("[ws text]"));
        assert!(preview.contains("\"passes\":3"));
        assert!(!preview.contains("HomeWifi"));
        assert!(!preview.contains("SecretWifiPassword123"));

        // Neither masked ciphertext nor mask key nor plaintext secrets may survive in hex.
        assert!(
            !hex.contains(&masked_payload_hex),
            "masked ciphertext survived in hex: {hex}"
        );
        let decoded: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        // Re-emitted frame must have MASK bit cleared (0).
        assert_eq!(decoded[0], 0x81);
        assert_eq!(decoded[1] & 0x80, 0, "MASK bit must be cleared");
        let decoded_str = String::from_utf8_lossy(&decoded[2..]);
        assert!(!decoded_str.contains("HomeWifi"));
        assert!(!decoded_str.contains("SecretWifiPassword123"));
        assert!(decoded_str.contains("\"passes\":3"));

        // 16-bit extended length (> 125 bytes) and multi-frame chunk.
        let long_payload = format!(
            "{{\"padding\":\"{}\",\"wifi_pass\":\"UltraSecretWifi999\",\"sta_ssid\":\"LabNet\"}}",
            "a".repeat(140)
        );
        let frame1 = build_masked_ws_frame(0x1, long_payload.as_bytes(), [0x11, 0x22, 0x33, 0x44]);
        let frame2 = build_masked_ws_frame(
            0x1,
            b"M587 S\"HomeWifi\" P\"SecondPass\"",
            [0xaa, 0xbb, 0xcc, 0xdd],
        );
        let mut combined = frame1;
        combined.extend_from_slice(&frame2);
        let (multi_preview, multi_hex, multi_count) = redact_payload_for_bundle_counting(&combined);
        assert!(multi_count >= 4);
        for forbidden in ["UltraSecretWifi999", "LabNet", "HomeWifi", "SecondPass"] {
            assert!(!multi_preview.contains(forbidden), "leaked {forbidden}");
            let decoded_multi: Vec<u8> = (0..multi_hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&multi_hex[i..i + 2], 16).unwrap())
                .collect();
            assert!(
                !String::from_utf8_lossy(&decoded_multi).contains(forbidden),
                "hex leaked {forbidden}"
            );
        }
    }

    #[test]
    fn gcode_and_firmware_wifi_commands_are_redacted_while_normal_gcode_is_preserved() {
        let sample = concat!(
            "M587 S\"HomeWifi\" P\"SecretWifiPassword123\"\n",
            "M588 S\"HomeWifi\"\n",
            "M589 S\"ApName\" P\"ApSecret456\"\n",
            "$73=HomeWifi\n",
            "$74=SecretWifiPassword123\n",
            "$75=ApSecret456\n",
            "$STA/SSID=HomeWifi\n",
            "$STA/Password=SecretWifiPassword123\n",
            "[ESP100]HomeWifi\n",
            "[ESP101]SecretWifiPassword123\n",
            "[ESP105]ApName\n",
            "[ESP106]ApSecret456\n",
            "AT+CWJAP=\"HomeWifi\",\"SecretWifiPassword123\"\n",
            "G1 X10 Y20 S500 F1200\n",
            "passes: 3\n",
            "<Idle|MPos:0,0,0>\n",
        );

        let (redacted, count) = redact_text_counting(sample);
        assert!(count >= 12, "expected >= 12 redactions, got {count}");
        for secret in ["HomeWifi", "SecretWifiPassword123", "ApName", "ApSecret456"] {
            assert!(
                !redacted.contains(secret),
                "leaked `{secret}` in:\n{redacted}"
            );
        }
        assert!(redacted.contains("G1 X10 Y20 S500 F1200"));
        assert!(redacted.contains("passes: 3"));
        assert!(redacted.contains("<Idle|MPos:0,0,0>"));

        // Verify raw byte scrubbing also zeroes out every secret.
        let (scrubbed, raw_count) = scrub_raw_bytes(sample.as_bytes());
        assert!(raw_count >= 12);
        let scrubbed_str = String::from_utf8_lossy(&scrubbed);
        for secret in ["HomeWifi", "SecretWifiPassword123", "ApName", "ApSecret456"] {
            assert!(
                !scrubbed_str.contains(secret),
                "raw bytes leaked `{secret}` in:\n{scrubbed_str}"
            );
        }
        assert!(scrubbed_str.contains("G1 X10 Y20 S500 F1200"));
        assert!(scrubbed_str.contains("passes: 3"));
        assert!(scrubbed_str.contains("<Idle|MPos:0,0,0>"));
    }

    #[test]
    fn sensitive_wifi_aliases_match_without_flagging_laser_passes() {
        for sensitive in [
            "pass",
            "pw",
            "psk",
            "wifikey",
            "wifipass",
            "sta_pass",
            "ap_pass",
            "sta_pwd",
            "ap_pwd",
            "wifi_pwd",
            "wifi_pass",
            "wifi_ssid",
            "sta_ssid",
            "ap_ssid",
            "net_pwd",
            "net_pass",
        ] {
            assert!(
                is_sensitive_key(sensitive),
                "expected sensitive key: {sensitive}"
            );
        }
        assert!(!is_sensitive_key("passes"));
        assert!(!is_sensitive_key("laser_passes"));
    }
}
