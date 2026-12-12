//! Tracks where each sent G-code line leaves the laser head, so a lost line
//! can be resent only when its end point is certain.

use crate::gcode::split_gcode_words;

/// Where the head is after a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineEnd {
    pub x: f64,
    pub y: f64,
}

/// Follows absolute/mm modal state and X/Y across lines. Any word it cannot
/// reason about makes the position unknown (`None`) until it is established
/// again by an absolute millimetre line that sets both X and Y.
#[derive(Debug, Clone, Default)]
pub struct ModalTracker {
    absolute: bool,
    mm: bool,
    /// Active motion mode is G0 or G1. Unknown at start counts as false.
    linear: bool,
    known: bool,
    x: f64,
    y: f64,
    /// M3 is active: the laser holds its power while the head is at rest.
    constant_power: bool,
    /// The last S word was zero. Unknown at start counts as false.
    power_zero: bool,
}

impl ModalTracker {
    /// Starts with an unknown position and unknown modal state.
    pub fn new() -> Self {
        Self::default()
    }

    /// True when the laser may be burning with the head at rest after the
    /// last applied line: constant power (M3) is on and the power is not
    /// known to be zero. Dynamic power (M4) switches off by itself at rest.
    pub fn holds_beam_on(&self) -> bool {
        self.constant_power && !self.power_zero
    }

    /// Applies one sent line and returns the end point, or `None` if unknown.
    pub fn apply(&mut self, line: &str) -> Option<LineEnd> {
        let cleaned = strip_comments(line).trim().to_ascii_uppercase();
        if let Some(rest) = cleaned.strip_prefix('$') {
            if rest.starts_with('H') || rest.starts_with('J') {
                self.known = false;
            }
            return self.end();
        }

        let mut uncertain = false;
        let mut new_x = None;
        let mut new_y = None;
        for token in cleaned.split_whitespace() {
            for word in split_gcode_words(token) {
                let mut chars = word.chars();
                let Some(letter) = chars.next() else { continue };
                let value = parse_number(chars.as_str());
                match letter {
                    'G' => match value {
                        Some(0.0 | 1.0) => self.linear = true,
                        Some(90.0) => self.absolute = true,
                        Some(21.0) => self.mm = true,
                        Some(91.0) => {
                            self.absolute = false;
                            uncertain = true;
                        }
                        Some(20.0) => {
                            self.mm = false;
                            uncertain = true;
                        }
                        Some(g) if is_uncertain_g(g) => {
                            if is_non_linear_motion(g) {
                                self.linear = false;
                            }
                            uncertain = true;
                        }
                        Some(g) if is_non_linear_motion(g) => self.linear = false,
                        Some(_) => {}
                        None => uncertain = true,
                    },
                    'X' => match value {
                        Some(v) => new_x = Some(v),
                        None => uncertain = true,
                    },
                    'Y' => match value {
                        Some(v) => new_y = Some(v),
                        None => uncertain = true,
                    },
                    'A' | 'B' | 'C' | 'U' | 'V' | 'W' => uncertain = true,
                    'M' => match value {
                        Some(3.0) => self.constant_power = true,
                        Some(2.0 | 4.0 | 5.0 | 30.0) => self.constant_power = false,
                        _ => {}
                    },
                    'S' => self.power_zero = value == Some(0.0),
                    c if c.is_ascii_alphabetic() => {}
                    _ => uncertain = true,
                }
            }
        }

        if !self.linear && (new_x.is_some() || new_y.is_some()) {
            uncertain = true;
        }
        if uncertain {
            self.known = false;
            return None;
        }
        if self.known {
            if let Some(x) = new_x {
                self.x = x;
            }
            if let Some(y) = new_y {
                self.y = y;
            }
        } else if self.absolute
            && self.mm
            && let (Some(x), Some(y)) = (new_x, new_y)
        {
            self.x = x;
            self.y = y;
            self.known = true;
        }
        self.end()
    }

    fn end(&self) -> Option<LineEnd> {
        self.known.then_some(LineEnd {
            x: self.x,
            y: self.y,
        })
    }
}

/// True for a line holding only G0/G1, X, Y, S and F words and no comments.
pub fn is_plain_motion_line(line: &str) -> bool {
    if line.contains('(') || line.contains(';') {
        return false;
    }
    let upper = line.trim().to_ascii_uppercase();
    let mut any = false;
    for token in upper.split_whitespace() {
        for word in split_gcode_words(token) {
            let mut chars = word.chars();
            let Some(letter) = chars.next() else {
                return false;
            };
            let Some(value) = parse_number(chars.as_str()) else {
                return false;
            };
            let ok = match letter {
                'G' => value == 0.0 || value == 1.0,
                'X' | 'Y' | 'S' | 'F' => true,
                _ => false,
            };
            if !ok {
                return false;
            }
            any = true;
        }
    }
    any
}

fn is_uncertain_g(g: f64) -> bool {
    matches!(
        g.floor() as i64,
        2 | 3 | 10 | 28 | 30 | 38 | 53 | 54..=59 | 92
    )
}

/// Motion modes other than G0/G1 (arcs, probing, canned cycles, cancel).
fn is_non_linear_motion(g: f64) -> bool {
    matches!(g.floor() as i64, 2 | 3 | 38 | 80..=89)
}

fn parse_number(text: &str) -> Option<f64> {
    if text.is_empty()
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
    {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Removes `(...)` comments and everything after `;`.
fn strip_comments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut depth = 0usize;
    for ch in line.chars() {
        match ch {
            ';' if depth == 0 => break,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_absolute_mm_moves_and_carries_axes() {
        let mut t = ModalTracker::new();
        assert_eq!(t.apply("G90"), None);
        assert_eq!(t.apply("G21"), None);
        assert_eq!(t.apply("G0 X10 Y20"), Some(LineEnd { x: 10.0, y: 20.0 }));
        assert_eq!(
            t.apply("G1 X60.494 S500"),
            Some(LineEnd { x: 60.494, y: 20.0 })
        );
        assert_eq!(t.apply("S0"), Some(LineEnd { x: 60.494, y: 20.0 }));
        assert_eq!(t.apply("G1Y5F800"), Some(LineEnd { x: 60.494, y: 5.0 }));
    }

    #[test]
    fn every_uncertain_word_makes_the_end_point_unknown() {
        for line in [
            "G91",
            "G20",
            "G2 X1 Y1 I1",
            "G3 X1 Y1 J1",
            "G28",
            "G30",
            "G38.2 X1",
            "G53 G0 X1 Y1",
            "G92 X0 Y0",
            "G10 L20 P1 X0",
            "$H",
            "$J=G91 X1 F100",
            "G1 A5",
        ] {
            let mut t = ModalTracker::new();
            t.apply("G90 G21");
            t.apply("G0 X1 Y1");
            assert_eq!(t.apply(line), None, "{line}");
        }
    }

    #[test]
    fn becomes_known_again_only_after_absolute_mm_and_both_axes() {
        let mut t = ModalTracker::new();
        t.apply("G90 G21 G0 X1 Y1");
        t.apply("G91");
        assert_eq!(t.apply("G1 X1"), None);
        assert_eq!(t.apply("G90"), None);
        assert_eq!(t.apply("G1 X3"), None);
        assert_eq!(t.apply("G1 X3 Y4"), Some(LineEnd { x: 3.0, y: 4.0 }));
    }

    #[test]
    fn comments_are_ignored() {
        let mut t = ModalTracker::new();
        t.apply("G90 G21");
        assert_eq!(
            t.apply("G0 X1 Y2 (G91) ; G20"),
            Some(LineEnd { x: 1.0, y: 2.0 })
        );
    }

    #[test]
    fn plain_motion_lines_allow_only_g0_g1_x_y_s_f() {
        for ok in [
            "G1 X60.594 S0",
            "G0 X1 Y2",
            "S500",
            "F800",
            "G1X1Y2S3F4",
            "G01 X1",
            "G00 X1",
        ] {
            assert!(is_plain_motion_line(ok), "{ok}");
        }
        for no in [
            "M8",
            "G4 P0.5",
            "G1 Z-1",
            "$H",
            "G1 X1 (c)",
            "G1 X1 ; c",
            "G2 X1 Y1 I1",
            "M3 S500",
            "G90",
            "",
            "#",
        ] {
            assert!(!is_plain_motion_line(no), "{no}");
        }
    }

    #[test]
    fn only_constant_power_with_power_set_holds_the_beam_on_at_rest() {
        let after = |lines: &[&str]| {
            let mut tracker = ModalTracker::new();
            for line in lines {
                tracker.apply(line);
            }
            tracker.holds_beam_on()
        };
        assert!(after(&["M3 S0", "G1 X1 S500"]));
        assert!(after(&["M3", "G1 X1"]));
        assert!(after(&["M4 S0", "M3", "G1 X1 S1"]));
        assert!(!after(&["G1 X1 S500"]));
        assert!(!after(&["M3 S0", "G1 X1 S500", "G1 X2 S0"]));
        assert!(!after(&["M4 S0", "G1 X1 S500"]));
        assert!(!after(&["M3 S500", "M5"]));
        assert!(!after(&["M3 S500", "M4"]));
    }

    #[test]
    fn g_numbers_compare_by_value() {
        let mut t = ModalTracker::new();
        t.apply("G90.0 G21.0");
        assert_eq!(t.apply("G00 X1 Y2"), Some(LineEnd { x: 1.0, y: 2.0 }));
        assert_eq!(t.apply("G91.0"), None);
        assert_eq!(t.apply("G02 X1 Y1"), None);
    }

    #[test]
    fn bare_xy_after_a_non_linear_motion_mode_stays_unknown() {
        for mode in ["G38.2 X10 F50", "G2 X5 Y5 I1", "G80"] {
            let mut t = ModalTracker::new();
            t.apply("G90 G21 G0 X1 Y1");
            t.apply(mode);
            assert_eq!(t.apply("X20 Y20"), None, "{mode}");
            assert_eq!(
                t.apply("G1 X20 Y20"),
                Some(LineEnd { x: 20.0, y: 20.0 }),
                "{mode}"
            );
        }
        let mut t = ModalTracker::new();
        t.apply("G90 G21");
        assert_eq!(t.apply("X1 Y1"), None);
    }

    #[test]
    fn coordinate_system_words_make_the_end_point_unknown() {
        for line in ["G54", "G55 G1 X10 Y10", "G59.3", "G92.1", "G28.1", "G30.1"] {
            let mut t = ModalTracker::new();
            t.apply("G90 G21");
            t.apply("G0 X1 Y1");
            assert_eq!(t.apply(line), None, "{line}");
        }
    }
}
