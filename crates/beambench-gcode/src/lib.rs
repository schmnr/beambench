//! Shared line-oriented G-code protocol foundations.
//!
//! This crate deliberately owns no serial or network transport and does not
//! assume GRBL realtime behavior. Controller adapters classify their incoming
//! lines and use the acknowledgement flow to enforce one-command-per-ack
//! operation until a stronger dialect-specific flow contract is proven.

#![forbid(unsafe_code)]

mod acknowledgement;
mod position;
mod response;

pub use acknowledgement::{
    AckFlowConfig, AckFlowError, AckFlowProgress, AckFlowUpdate, AcknowledgedLineFlow, ReadyLine,
};
pub use position::{
    FiniteMotionError, M114Position, MAX_FINITE_JOG_FEED_MM_MIN, MAX_FINITE_JOG_STEP_MM,
    format_absolute_move_g0, format_relative_jog_g0, parse_m114_position,
};
pub use response::{
    AcknowledgedGcodeDialect, LineProtocolEvent, classify_marlin_response, classify_response,
    classify_smoothieware_response,
};

/// Scan numeric words, including packed and zero-padded commands, without
/// treating comment text as a power setting or a command.
pub fn numeric_words(line: &str) -> impl Iterator<Item = (u8, f64)> + '_ {
    let mut bytes = line.bytes().enumerate().peekable();
    let mut comment = false;
    std::iter::from_fn(move || {
        while let Some((_, b)) = bytes.next() {
            match b {
                b')' => comment = false,
                b'(' => comment = true,
                _ if comment => continue,
                b';' => return None,
                _ if b.is_ascii_alphabetic() => {
                    while bytes.next_if(|(_, x)| x.is_ascii_whitespace()).is_some() {}
                    let start = bytes.peek()?.0;
                    let mut end = start;
                    while let Some((i, _)) = bytes
                        .next_if(|(_, x)| x.is_ascii_digit() || matches!(x, b'.' | b'+' | b'-'))
                    {
                        end = i + 1;
                    }
                    if let Ok(n) = line[start..end].parse::<f64>() {
                        return Some((b.to_ascii_uppercase(), n));
                    }
                }
                _ => {}
            }
        }
        None
    })
    .fuse()
}
