//! Pure functions that pick where a stopped job restarts and build the short
//! start that brings the machine back to that point.

use crate::gcode::{RestartKind, RestartPoint, air_assist_on_lines, fmt_feed, split_gcode_words};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LaserState {
    Off,
    M3,
    M4,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModalState {
    pub absolute: bool,
    pub laser: LaserState,
    pub s: Option<f64>,
    pub f: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// True while the last motion word was `G1`.
    pub linear: bool,
}

const MATCH_DISTANCE_MM: f64 = 0.5;
const WINDOW_LINES: usize = 200;

impl ModalState {
    fn initial() -> Self {
        Self {
            absolute: true,
            laser: LaserState::Off,
            s: None,
            f: None,
            x: None,
            y: None,
            linear: false,
        }
    }

    /// Execute one G-code line against this state.
    fn apply(&mut self, line: &str) {
        let code = line.split([';', '(']).next().unwrap_or("");
        let mut new_x = None;
        let mut new_y = None;
        for word in code.split_whitespace().flat_map(split_gcode_words) {
            let mut chars = word.chars();
            let Some(letter) = chars.next() else { continue };
            let Ok(value) = chars.as_str().parse::<f64>() else {
                continue;
            };
            match letter.to_ascii_uppercase() {
                'G' if value == 90.0 => self.absolute = true,
                'G' if value == 91.0 => self.absolute = false,
                'G' if value == 0.0 => self.linear = false,
                'G' if value == 1.0 => self.linear = true,
                'M' if value == 3.0 => self.laser = LaserState::M3,
                'M' if value == 4.0 => self.laser = LaserState::M4,
                'M' if value == 5.0 => self.laser = LaserState::Off,
                'S' => self.s = Some(value),
                'F' => self.f = Some(value),
                'X' => new_x = Some(value),
                'Y' => new_y = Some(value),
                _ => {}
            }
        }
        // The mode word on this line applies to its own coordinates.
        if let Some(v) = new_x {
            self.x = if self.absolute {
                Some(v)
            } else {
                self.x.map(|x| x + v)
            };
        }
        if let Some(v) = new_y {
            self.y = if self.absolute {
                Some(v)
            } else {
                self.y.map(|y| y + v)
            };
        }
    }

    fn xy(&self) -> Option<(f64, f64)> {
        Some((self.x?, self.y?))
    }
}

/// The machine state after executing the given lines in order.
pub fn scan_modal_state<'a>(lines: impl IntoIterator<Item = &'a str>) -> ModalState {
    let mut state = ModalState::initial();
    for line in lines {
        state.apply(line);
    }
    state
}

fn distance_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len_sq).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

/// The earliest line in the window before `acked_line` whose move passes
/// within 0.5 mm of the machine's last reported work position. Without a
/// position, the window start. With a position that matches nothing in the
/// window, one more window back: the position does not fit the lines, so
/// more of them may not have run.
pub fn running_line_lower_bound(
    lines: &[String],
    acked_line: usize,
    last_work_xy: Option<(f64, f64)>,
) -> usize {
    let start = acked_line.saturating_sub(WINDOW_LINES);
    let Some(target) = last_work_xy else {
        return start;
    };
    let end = acked_line.min(lines.len());
    if start >= end {
        return start;
    }
    let mut state = scan_modal_state(lines[..start].iter().map(String::as_str));
    for (index, line) in lines.iter().enumerate().take(end).skip(start) {
        let before = state.xy();
        state.apply(line);
        let after = state.xy();
        let near = match (before, after) {
            (Some(a), Some(b)) => distance_to_segment(target, a, b) <= MATCH_DISTANCE_MM,
            (None, Some(b)) => distance_to_segment(target, b, b) <= MATCH_DISTANCE_MM,
            _ => false,
        };
        if near {
            return index;
        }
    }
    acked_line.saturating_sub(2 * WINDOW_LINES)
}

/// Index into `points` of where to restart: the last point at or before
/// `lower_bound`, backed up by up to `raster_margin_rows` rows within the same
/// raster segment. Vector paths restart from their own start.
pub fn choose_restart_point(
    points: &[RestartPoint],
    lower_bound: usize,
    raster_margin_rows: usize,
) -> Option<usize> {
    if points.is_empty() {
        return None;
    }
    let mut index = points
        .iter()
        .rposition(|p| p.line <= lower_bound)
        .unwrap_or(0);
    if points[index].kind == RestartKind::RasterRow {
        for _ in 0..raster_margin_rows {
            if index == 0 {
                break;
            }
            let previous = &points[index - 1];
            if previous.kind != RestartKind::RasterRow || previous.segment != points[index].segment
            {
                break;
            }
            index -= 1;
        }
    }
    Some(index)
}

/// The X/Y box that every `G1` move in `lines[first..end]` covers, with the
/// position the head starts each move from, as `(min_x, min_y, max_x, max_y)`.
/// The modal position is carried from the top of the file, so a move that
/// sets only one axis still counts at the other axis' last value. `None` when
/// no such move has a known position.
pub fn linear_move_bounds(
    lines: &[String],
    first: usize,
    end: usize,
) -> Option<(f64, f64, f64, f64)> {
    let end = end.min(lines.len());
    let first = first.min(end);
    let mut state = scan_modal_state(lines[..first].iter().map(String::as_str));
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    let mut include = |point: Option<(f64, f64)>| {
        if let Some((x, y)) = point {
            bounds = Some(match bounds {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        }
    };
    for line in &lines[first..end] {
        let before = state.xy();
        state.apply(line);
        let after = state.xy();
        if state.linear && before != after {
            include(before);
            include(after);
        }
    }
    bounds
}

/// Air-assist text as saved at job start.
pub struct AirAssistOn<'a> {
    pub gcode: &'a str,
    pub delay_ms: u32,
}

/// The lines that bring the machine to the restart point; streaming then
/// continues at `restart_line + 1`. `None` when the position after
/// `restart_line` is not fully known or the program is in relative mode.
pub fn rebuilt_start(
    lines: &[String],
    restart_line: usize,
    air_assist: Option<AirAssistOn<'_>>,
) -> Option<Vec<String>> {
    let end = restart_line.saturating_add(1).min(lines.len());
    let state = scan_modal_state(lines[..end].iter().map(String::as_str));
    // Without a full position, or in relative mode (the rebuilt start forces
    // G90), the head cannot be sent to the right place: refuse.
    let (x, y) = state.xy()?;
    if !state.absolute {
        return None;
    }
    let mut out: Vec<String> = ["G90", "G21", "M5"].map(String::from).into();
    if let Some(air) = air_assist {
        out.extend(air_assist_on_lines(air.gcode, air.delay_ms));
    }
    out.push(format!("G0 X{x:.3} Y{y:.3}"));
    let s = state.s.unwrap_or(0.0);
    match state.laser {
        LaserState::Off => {}
        LaserState::M3 => out.push(format!("M3 S{s:.0}")),
        LaserState::M4 => out.push(format!("M4 S{s:.0}")),
    }
    if let Some(f) = state.f {
        out.push(format!("F{}", fmt_feed(f)));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|l| l.to_string()).collect()
    }

    fn rp(line: usize, kind: RestartKind, segment: usize) -> RestartPoint {
        RestartPoint {
            line,
            kind,
            segment,
            air_assist_on: false,
        }
    }

    /// Shaped like report 107: an M4 raster at F1000 with S0 in force when the
    /// next row's lead-in starts (index 7).
    fn fixture_107() -> Vec<String> {
        s(&[
            "G90",
            "G21",
            "M5",
            "M4 S0",
            "G1 X60.000 Y28.000 S0 F1000",
            "G1 X66.000 S800",
            "G1 X66.500 S0",
            "G0 X67.972 Y28.326",
            "G1 X70.000 S600",
        ])
    }

    #[test]
    fn scan_tracks_modal_words() {
        let state = scan_modal_state([
            "G90",
            "G21",
            "M5",
            "M4 S0",
            "G0 X10 Y5",
            "G1 X12 F1000 S500",
        ]);
        assert_eq!(
            state,
            ModalState {
                absolute: true,
                laser: LaserState::M4,
                s: Some(500.0),
                f: Some(1000.0),
                x: Some(12.0),
                y: Some(5.0),
                linear: true,
            }
        );
    }

    #[test]
    fn scan_handles_modal_lines_comments_and_run_together_words() {
        let state = scan_modal_state([
            "G1 X1.000 Y2.000 S0 F900 ; comment X99",
            "X25.000 S1000 (note Y99)",
            "M3G1Y7.5",
        ]);
        assert_eq!(state.x, Some(25.0));
        assert_eq!(state.y, Some(7.5));
        assert_eq!(state.s, Some(1000.0));
        assert_eq!(state.laser, LaserState::M3);
    }

    #[test]
    fn scan_tracks_relative_mode() {
        let state = scan_modal_state(["G90", "G0 X10 Y10", "G91", "G0 X5", "G90"]);
        assert_eq!(state.x, Some(15.0));
        assert!(state.absolute);
    }

    #[test]
    fn lower_bound_uses_reported_position() {
        let lines = s(&[
            "G90",
            "G0 X0 Y1",
            "G1 X10 Y1",
            "G0 X10 Y2",
            "G1 X0 Y2",
            "G0 X0 Y3",
            "G1 X10 Y3",
        ]);
        let bound = running_line_lower_bound(&lines, 7, Some((5.0, 2.0)));
        assert_eq!(bound, 4);
    }

    #[test]
    fn lower_bound_without_position_is_window_start() {
        let lines: Vec<String> = (0..600).map(|_| "G0 X1 Y1".to_string()).collect();
        assert_eq!(running_line_lower_bound(&lines, 500, None), 300);
        assert_eq!(running_line_lower_bound(&lines, 100, None), 0);
    }

    #[test]
    fn lower_bound_without_match_falls_back_one_more_window() {
        let lines: Vec<String> = (0..600).map(|_| "G0 X1 Y1".to_string()).collect();
        // The position does not fit the window: assume more may not have run.
        assert_eq!(
            running_line_lower_bound(&lines, 500, Some((50.0, 50.0))),
            100
        );
        assert_eq!(running_line_lower_bound(&lines, 300, Some((50.0, 50.0))), 0);
    }

    #[test]
    fn lower_bound_earliest_match_within_half_a_millimetre_wins() {
        let lines = s(&[
            "G90",
            "G0 X0 Y0.6",
            "G1 X10 Y0.6",
            "G0 X10 Y20",
            "G0 X0 Y0.4",
            "G1 X10 Y0.4",
            "G0 X0 Y0",
            "G1 X10 Y0",
        ]);
        // Line 2 passes 0.6 mm away: too far. Lines 5, 6 and 7 all pass
        // within 0.5 mm; the earliest wins, not the closest.
        assert_eq!(running_line_lower_bound(&lines, 8, Some((5.0, 0.0))), 5);
    }

    #[test]
    fn lower_bound_searches_only_the_window_and_counts_from_the_file_start() {
        let mut lines = s(&["G90", "G0 X0 Y5", "G1 X100"]);
        lines.extend((3..850).map(|_| "G0 X200".to_string()));
        // Y is carried from line 1, before the window.
        lines.push("G1 X0".to_string());
        lines.extend((851..1000).map(|_| "G0 X300".to_string()));
        // Line 2 matches too, but lies before the window (800..1000).
        assert_eq!(
            running_line_lower_bound(&lines, 1000, Some((50.0, 5.0))),
            850
        );
    }

    #[test]
    fn choose_restart_backs_up_margin_rows() {
        let points: Vec<_> = [10, 20, 30, 40]
            .iter()
            .map(|&l| rp(l, RestartKind::RasterRow, 1))
            .collect();
        assert_eq!(choose_restart_point(&points, 35, 2), Some(0));
    }

    #[test]
    fn choose_restart_vector_path_has_no_margin() {
        let points: Vec<_> = [10, 20, 30]
            .iter()
            .map(|&l| rp(l, RestartKind::VectorPath, 1))
            .collect();
        assert_eq!(choose_restart_point(&points, 25, 2), Some(1));
    }

    #[test]
    fn choose_restart_margin_stops_at_segment_start() {
        let points = vec![
            rp(10, RestartKind::RasterRow, 1),
            rp(20, RestartKind::RasterRow, 1),
            rp(30, RestartKind::RasterRow, 3),
            rp(40, RestartKind::RasterRow, 3),
        ];
        assert_eq!(choose_restart_point(&points, 35, 2), Some(2));
    }

    #[test]
    fn choose_restart_margin_stops_at_non_raster_point() {
        let points = vec![
            rp(10, RestartKind::VectorPath, 1),
            rp(20, RestartKind::RasterRow, 1),
            rp(30, RestartKind::RasterRow, 1),
        ];
        assert_eq!(choose_restart_point(&points, 35, 2), Some(1));
    }

    #[test]
    fn choose_restart_before_first_point_returns_first() {
        let points = vec![
            rp(10, RestartKind::RasterRow, 1),
            rp(20, RestartKind::RasterRow, 1),
        ];
        assert_eq!(choose_restart_point(&points, 5, 2), Some(0));
        assert_eq!(choose_restart_point(&[], 5, 2), None);
    }

    #[test]
    fn rebuilt_start_order() {
        let lines = fixture_107();
        let start = rebuilt_start(
            &lines,
            7,
            Some(AirAssistOn {
                gcode: "M8",
                delay_ms: 500,
            }),
        )
        .unwrap();
        assert_eq!(
            start,
            s(&[
                "G90",
                "G21",
                "M5",
                "M8",
                "G4 P0.500",
                "G0 X67.972 Y28.326",
                "M4 S0",
                "F1000",
            ])
        );
    }

    #[test]
    fn rebuilt_start_air_assist_restores_modes_like_generator() {
        let lines = fixture_107();
        let start = rebuilt_start(
            &lines,
            7,
            Some(AirAssistOn {
                gcode: "G91\nM8",
                delay_ms: 0,
            }),
        )
        .unwrap();
        assert_eq!(
            &start[..7],
            &s(&["G90", "G21", "M5", "G91", "M8", "G90", "G21"])[..]
        );
    }

    #[test]
    fn rebuilt_start_without_air_assist() {
        let start = rebuilt_start(&fixture_107(), 7, None).unwrap();
        assert_eq!(
            start,
            s(&["G90", "G21", "M5", "G0 X67.972 Y28.326", "M4 S0", "F1000"])
        );
    }

    #[test]
    fn rebuilt_start_uses_full_position_for_x_only_g0() {
        let lines = s(&[
            "G90",
            "G21",
            "M5",
            "M4 S0",
            "G1 X60.000 Y28.400 S0 F1000",
            "G0 X70.000",
        ]);
        let start = rebuilt_start(&lines, 5, None).unwrap();
        assert!(start.contains(&"G0 X70.000 Y28.400".to_string()));
    }

    #[test]
    fn rebuilt_start_leaves_laser_off_between_segments() {
        let lines = s(&["G90", "G21", "M5", "G0 X5.000 Y6.000", "G1 X9 Y6 S0 F500"]);
        let start = rebuilt_start(&lines, 3, None).unwrap();
        assert_eq!(start, s(&["G90", "G21", "M5", "G0 X5.000 Y6.000"]));
        assert!(
            !start
                .iter()
                .any(|l| l.starts_with("M3") || l.starts_with("M4"))
        );
    }

    #[test]
    fn rebuilt_start_refuses_unknown_position() {
        let lines = s(&["G90", "G21", "M5", "M4 S0", "G0 X5.000", "G1 X9 S0 F500"]);
        assert!(rebuilt_start(&lines, 4, None).is_none());
    }

    #[test]
    fn rebuilt_start_refuses_relative_mode() {
        let lines = s(&["G90", "G0 X5 Y5", "G91", "G1 X1 S0 F500"]);
        assert!(rebuilt_start(&lines, 3, None).is_none());
    }

    #[test]
    fn linear_move_bounds_carries_the_missing_axis() {
        let lines = s(&[
            "G90",
            "G21",
            "M5",
            "G0 X1 Y2",
            "M4 S0",
            "G1 X10 S500 F1000",
            "G1 Y8",
            "G0 X50 Y50",
            "G1 X3 Y4",
            "M5",
        ]);
        // From the line after the first G0: the moves at 5, 6 and 8, then a
        // G0 that does not count, then a G1 that starts from it.
        assert_eq!(
            linear_move_bounds(&lines, 4, 9),
            Some((1.0, 2.0, 50.0, 50.0))
        );
        // Only the single-axis moves.
        assert_eq!(
            linear_move_bounds(&lines, 4, 7),
            Some((1.0, 2.0, 10.0, 8.0))
        );
    }

    #[test]
    fn linear_move_bounds_is_none_without_moves() {
        let lines = s(&["G90", "G0 X1 Y2", "M5"]);
        assert_eq!(linear_move_bounds(&lines, 2, 3), None);
    }
}
