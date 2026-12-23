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

/// Modal settings carried by one sent line, wherever they sit on it. A header
/// line such as `G90 G1 X10 F1200` sets several at once.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LineModalWords {
    pub relative: Option<bool>,
    pub inches: Option<bool>,
    /// A feed rate that stays in force for later moves.
    pub feed: Option<f64>,
    /// The line is a G1, G2 or G3 move.
    pub cutting: bool,
}

pub fn line_modal_words(line: &str) -> LineModalWords {
    let mut words = LineModalWords::default();
    let (mut motion, mut command) = (false, false);
    let mut feed = None;
    for (letter, value) in numeric_words(line) {
        match (letter, value) {
            // The rest of a display or host message is text, not G-code.
            (b'M', 117.0 | 118.0) => return LineModalWords::default(),
            (b'G', 90.0) => words.relative = Some(false),
            (b'G', 91.0) => words.relative = Some(true),
            (b'G', 20.0) => words.inches = Some(true),
            (b'G', 21.0) => words.inches = Some(false),
            (b'G', 0.0) => motion = true,
            (b'G', 1.0..=3.0) if value.fract() == 0.0 => {
                motion = true;
                words.cutting = true;
            }
            (b'G' | b'M', _) => command = true,
            (b'F', _) if value.is_finite() && value > 0.0 => feed = Some(value),
            _ => {}
        }
    }
    // F has another meaning on other commands, such as homing or probing.
    if motion || !command {
        words.feed = feed;
    }
    words
}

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

#[cfg(test)]
mod modal_word_tests {
    use super::*;

    #[test]
    fn modal_words_are_found_anywhere_on_the_line() {
        let words = line_modal_words("G91 G20 G01 X10 F1200 ; F5");
        assert_eq!(words.relative, Some(true));
        assert_eq!(words.inches, Some(true));
        assert_eq!(words.feed, Some(1200.0));
        assert!(words.cutting);
        assert_eq!(line_modal_words("F600").feed, Some(600.0));
        assert_eq!(line_modal_words("G0 X1 F900").feed, Some(900.0));
        assert!(!line_modal_words("G0 X1 F900").cutting);
    }

    #[test]
    fn other_commands_do_not_change_the_feed_or_mode() {
        for line in [
            "M203 X500 F9",
            "G28 X F50",
            "M117 G91 F20",
            "; G91 F20",
            "G1.5 X1",
        ] {
            assert_eq!(line_modal_words(line), LineModalWords::default(), "{line}");
        }
    }
}
