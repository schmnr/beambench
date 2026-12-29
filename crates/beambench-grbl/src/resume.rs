//! Pick where a stopped job restarts and build the short start that brings
//! the machine back to that point.
//!
//! A saved job can be hundreds of megabytes, so everything is worked out in
//! one pass that holds a single line at a time (`ResumeScan`,
//! `scan_saved_job`). The slice functions are the same scan over lines
//! already in memory.

use std::io::{self, BufRead, BufReader, Read};

use sha2::{Digest, Sha256};

use crate::gcode::{
    RestartKind, RestartPoint, air_assist_on_lines, custom_start_lines, fmt_feed, split_gcode_words,
};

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
    fn apply(&mut self, line: &str) -> usize {
        let mut samples = 0;
        let code = line.split([';', '(']).next().unwrap_or("");
        let mut new_x = None;
        let mut new_y = None;
        for word in code.split_whitespace().flat_map(split_gcode_words) {
            let mut chars = word.chars();
            let Some(letter) = chars.next() else { continue };
            let numeric = chars.as_str();
            let value = if letter.eq_ignore_ascii_case(&'S') && numeric.contains(':') {
                // Only the final sample can be inherited by the next motion.
                // A malformed or oversized group cannot be resumed.
                let mut count = 0;
                let mut last = 0;
                for item in numeric.split(':') {
                    let Ok(power) = item.parse::<u32>() else {
                        samples = usize::MAX;
                        break;
                    };
                    last = power;
                    count += 1;
                }
                samples = samples.max(count);
                Ok(f64::from(last))
            } else {
                numeric.parse::<f64>()
            };
            let Ok(value) = value else {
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
        samples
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

fn passes_near(target: (f64, f64), before: Option<(f64, f64)>, after: Option<(f64, f64)>) -> bool {
    match (before, after) {
        (Some(a), Some(b)) => distance_to_segment(target, a, b) <= MATCH_DISTANCE_MM,
        (None, Some(b)) => distance_to_segment(target, b, b) <= MATCH_DISTANCE_MM,
        _ => false,
    }
}

/// Grows to the X/Y box `(min_x, min_y, max_x, max_y)` of the points given.
fn include_point(bounds: &mut Option<(f64, f64, f64, f64)>, point: Option<(f64, f64)>) {
    if let Some((x, y)) = point {
        *bounds = Some(match *bounds {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    }
}

/// What a continuation needs from a saved job, gathered from its lines fed
/// one at a time, in order, from the first. Holds no line.
#[derive(Debug, Clone)]
pub struct ResumeScan {
    state: ModalState,
    /// Lines fed so far, which is also the index of the next one.
    seen: usize,
    max_cluster: usize,
    acked_line: usize,
    /// The line acknowledged when `target` was reported, when known.
    position_line: Option<usize>,
    target: Option<(f64, f64)>,
    first_match: Option<usize>,
    keep_after: Option<usize>,
    state_after: Option<ModalState>,
    bounds_lines: Option<(usize, usize)>,
    bounds: Option<(f64, f64, f64, f64)>,
}

impl ResumeScan {
    /// A scan that finds `running_line_lower_bound` for a job stopped with
    /// `acked_line` acknowledged and the head last reported at
    /// `last_work_xy`, in work coordinates.
    pub fn new(acked_line: usize, last_work_xy: Option<(f64, f64)>) -> Self {
        Self {
            state: ModalState::initial(),
            seen: 0,
            max_cluster: 0,
            acked_line,
            position_line: None,
            target: last_work_xy,
            first_match: None,
            keep_after: None,
            state_after: None,
            bounds_lines: None,
            bounds: None,
        }
    }

    /// The position was reported when `line` lines were acknowledged. The
    /// report can be up to a second old, and on a fast job hundreds of lines
    /// are acknowledged in that time, so the search window ends at
    /// `acked_line` but reaches back from this line instead.
    pub fn position_seen_at(mut self, line: Option<usize>) -> Self {
        self.position_line = line;
        self
    }

    /// Also keep the machine state after executing line `line`.
    pub fn keep_state_after(mut self, line: usize) -> Self {
        self.keep_after = Some(line);
        self
    }

    /// Also find `linear_move_bounds` over lines `first..end`.
    pub fn keep_move_bounds(mut self, first: usize, end: usize) -> Self {
        self.bounds_lines = Some((first, end));
        self
    }

    /// Execute the next line.
    pub fn feed(&mut self, line: &str) {
        let index = self.seen;
        self.seen += 1;
        let before = self.state.xy();
        self.max_cluster = self.max_cluster.max(self.state.apply(line));
        let after = self.state.xy();
        if let Some(target) = self.target
            && self.first_match.is_none()
            && (self.window_start()..self.acked_line).contains(&index)
            && passes_near(target, before, after)
        {
            self.first_match = Some(index);
        }
        if self.keep_after == Some(index) {
            self.state_after = Some(self.state.clone());
        }
        if let Some((first, end)) = self.bounds_lines
            && (first..end).contains(&index)
            && self.state.linear
            && before != after
        {
            include_point(&mut self.bounds, before);
            include_point(&mut self.bounds, after);
        }
    }

    /// Largest inline power group in the saved stream, zero for ordinary G-code.
    pub fn max_cluster_samples(&self) -> usize {
        self.max_cluster
    }

    /// How many lines were fed.
    pub fn lines_seen(&self) -> usize {
        self.seen
    }

    /// The line the window reaches back from.
    fn window_anchor(&self) -> usize {
        self.position_line
            .map_or(self.acked_line, |line| line.min(self.acked_line))
    }

    fn window_start(&self) -> usize {
        self.window_anchor().saturating_sub(WINDOW_LINES)
    }

    /// The earliest line in the window before `acked_line` whose move passes
    /// within 0.5 mm of the machine's last reported work position. Without a
    /// position, the window start. With a position that matches nothing in
    /// the window, one more window back: the position does not fit the
    /// lines, so more of them may not have run.
    pub fn lower_bound(&self) -> usize {
        let start = self.window_start();
        if self.target.is_none() || start >= self.acked_line.min(self.seen) {
            return start;
        }
        self.first_match
            .unwrap_or_else(|| self.window_anchor().saturating_sub(2 * WINDOW_LINES))
    }

    /// The state after the line given to `keep_state_after`, once fed.
    pub fn state_after(&self) -> Option<&ModalState> {
        self.state_after.as_ref()
    }

    /// The box given to `keep_move_bounds`, as `linear_move_bounds` finds it.
    pub fn move_bounds(&self) -> Option<(f64, f64, f64, f64)> {
        self.bounds
    }
}

/// One pass over a saved job file.
#[derive(Debug, Clone)]
pub struct SavedJobScan {
    /// Lowercase hex SHA-256 over every byte read.
    pub sha256: String,
    pub line_count: usize,
    pub scan: ResumeScan,
}

/// The longest line accepted from a saved job. Beam Bench saves at most 127
/// bytes a line, newline included; anything longer is not its file.
const MAX_SAVED_LINE_BYTES: u64 = 1024;

/// Read a saved job once: hash its bytes, count its lines and feed each to
/// `scan`. Holds one line at a time however long the file is. A line that is
/// too long or not UTF-8 is an error, as for a file Beam Bench did not save.
pub fn scan_saved_job(reader: impl Read, mut scan: ResumeScan) -> io::Result<SavedJobScan> {
    let mut reader = BufReader::new(reader);
    let mut hasher = Sha256::new();
    let mut line = Vec::with_capacity(MAX_SAVED_LINE_BYTES as usize);
    let mut line_count = 0;
    loop {
        line.clear();
        let count = reader
            .by_ref()
            .take(MAX_SAVED_LINE_BYTES)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            break;
        }
        if count as u64 == MAX_SAVED_LINE_BYTES && line.last() != Some(&b'\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a line of the saved job is too long",
            ));
        }
        hasher.update(&line);
        let text = std::str::from_utf8(&line)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let text = text.strip_suffix('\n').unwrap_or(text);
        scan.feed(text.strip_suffix('\r').unwrap_or(text));
        line_count += 1;
    }
    Ok(SavedJobScan {
        sha256: format!("{:x}", hasher.finalize()),
        line_count,
        scan,
    })
}

/// `ResumeScan::lower_bound` over lines already in memory.
pub fn running_line_lower_bound(
    lines: &[String],
    acked_line: usize,
    last_work_xy: Option<(f64, f64)>,
) -> usize {
    let mut scan = ResumeScan::new(acked_line, last_work_xy);
    for line in lines.iter().take(acked_line) {
        scan.feed(line);
    }
    scan.lower_bound()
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
    let mut scan = ResumeScan::new(0, None).keep_move_bounds(first, end);
    for line in lines.iter().take(end) {
        scan.feed(line);
    }
    scan.move_bounds()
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
    start_gcode: &str,
    air_assist: Option<AirAssistOn<'_>>,
) -> Option<Vec<String>> {
    let end = restart_line.saturating_add(1).min(lines.len());
    let state = scan_modal_state(lines[..end].iter().map(String::as_str));
    rebuilt_start_from(&state, start_gcode, air_assist)
}

/// `rebuilt_start` from the state after the restart line, as
/// `ResumeScan::state_after` keeps it. `start_gcode` is the job's custom
/// start block, sent again where the job first sent it: a controller that
/// was reset has forgotten what it switched on (air, an exhaust).
pub fn rebuilt_start_from(
    state: &ModalState,
    start_gcode: &str,
    air_assist: Option<AirAssistOn<'_>>,
) -> Option<Vec<String>> {
    // Without a full position, or in relative mode (the rebuilt start forces
    // G90), the head cannot be sent to the right place: refuse.
    let (x, y) = state.xy()?;
    if !state.absolute {
        return None;
    }
    let mut custom = custom_start_lines(start_gcode);
    let mut out = Vec::new();
    if crate::gcode::has_xtool_opening(start_gcode) && !custom.is_empty() {
        out.push(custom.remove(0));
    }
    out.extend(["G90", "G21", "M5"].map(String::from));
    if !custom.is_empty() {
        out.extend(custom);
        // The block may have switched the laser on; the travel to the
        // restart point must be dark.
        out.push("M5".into());
    }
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
    fn recovery_requires_the_group_size_but_only_inherits_the_final_power() {
        let mut scan = ResumeScan::new(0, None)
            .keep_state_after(1)
            .keep_move_bounds(0, 2);
        scan.feed("G90 G0 X1 Y2");
        scan.feed("M4 G1 X2 S200:400:0");
        assert_eq!(scan.max_cluster_samples(), 3);
        assert_eq!(scan.state_after().unwrap().s, Some(0.0));
        assert_eq!(scan.move_bounds(), Some((1., 2., 2., 2.)));
        scan.feed("G1 X3 s0:bad:1");
        assert!(scan.max_cluster_samples() > 16);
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
    fn lower_bound_reaches_back_from_where_the_position_was_reported() {
        // Pass 1 ends near line 100; pass 2 crosses the same spot at line
        // 900. The position was reported at line 150, and 850 more lines
        // were acknowledged before the job stopped.
        let mut lines: Vec<String> = (0..1000).map(|i| format!("G1 X{}", 1000 + i)).collect();
        lines[100] = "G1 X5 Y5".into();
        lines[900] = "G1 X5 Y5".into();
        let lines_ref: Vec<&str> = lines.iter().map(String::as_str).collect();
        let scan_with = |position_line| {
            let mut scan = ResumeScan::new(1000, Some((5.0, 5.0))).position_seen_at(position_line);
            for line in &lines_ref {
                scan.feed(line);
            }
            scan.lower_bound()
        };
        // Without the line, only the last 200 lines are searched: pass 2.
        assert_eq!(scan_with(None), 900);
        // With it, the earlier pass is found, so none of it is skipped.
        assert_eq!(scan_with(Some(150)), 100);
        // A line past the acknowledged one is not trusted.
        assert_eq!(scan_with(Some(5000)), 900);
    }

    #[test]
    fn rebuilt_start_sends_the_custom_start_block_again() {
        let start = rebuilt_start(&fixture_107(), 7, "M8\n\n  G91  \nM106 S255", None).unwrap();
        assert_eq!(
            &start[..9],
            &s(&[
                "G90",
                "G21",
                "M5",
                "M8",
                "G91",
                "M106 S255",
                "G90",
                "G21",
                "M5"
            ])[..]
        );
        assert!(start[9].starts_with("G0 X"));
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
            "",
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
            "",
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
    fn rebuilt_start_keeps_the_xtool_opening_line_first() {
        let start = rebuilt_start(&fixture_107(), 7, "$L\nM109 S1", None).unwrap();
        assert_eq!(
            &start[..6],
            &s(&["$L", "G90", "G21", "M5", "M109 S1", "M5"])[..]
        );
    }

    #[test]
    fn rebuilt_start_without_air_assist() {
        let start = rebuilt_start(&fixture_107(), 7, "", None).unwrap();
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
        let start = rebuilt_start(&lines, 5, "", None).unwrap();
        assert!(start.contains(&"G0 X70.000 Y28.400".to_string()));
    }

    #[test]
    fn rebuilt_start_leaves_laser_off_between_segments() {
        let lines = s(&["G90", "G21", "M5", "G0 X5.000 Y6.000", "G1 X9 Y6 S0 F500"]);
        let start = rebuilt_start(&lines, 3, "", None).unwrap();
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
        assert!(rebuilt_start(&lines, 4, "", None).is_none());
    }

    #[test]
    fn rebuilt_start_refuses_relative_mode() {
        let lines = s(&["G90", "G0 X5 Y5", "G91", "G1 X1 S0 F500"]);
        assert!(rebuilt_start(&lines, 3, "", None).is_none());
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

    /// Counts the bytes each thread has allocated and not freed, and the
    /// most it held at once, so a test can see what a scan keeps in memory.
    mod counting_alloc {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::cell::Cell;

        pub struct CountingAlloc;

        thread_local! {
            static LIVE: Cell<usize> = const { Cell::new(0) };
            static PEAK: Cell<usize> = const { Cell::new(0) };
        }

        // SAFETY: every call is passed straight to the system allocator; the
        // counters are const thread-locals with no destructor, so reading
        // them never allocates.
        unsafe impl GlobalAlloc for CountingAlloc {
            unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
                // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
                let ptr = unsafe { System.alloc(layout) };
                if !ptr.is_null() {
                    let _ = LIVE.try_with(|live| {
                        let now = live.get() + layout.size();
                        live.set(now);
                        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now)));
                    });
                }
                ptr
            }

            unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
                // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
                unsafe { System.dealloc(ptr, layout) };
                let _ = LIVE.try_with(|live| live.set(live.get().saturating_sub(layout.size())));
            }
        }

        #[global_allocator]
        static ALLOCATOR: CountingAlloc = CountingAlloc;

        /// Run `f` and return the most it held in memory at once, in bytes.
        pub fn peak_bytes<R>(f: impl FnOnce() -> R) -> (R, usize) {
            let base = LIVE.with(Cell::get);
            PEAK.with(|peak| peak.set(base));
            let result = f();
            (result, PEAK.with(Cell::get) - base)
        }
    }

    /// A raster-like job of `rows` rows, two lines each, ending in M5.
    fn job_lines(rows: usize) -> impl Iterator<Item = String> {
        ["G90".to_string(), "G21".to_string(), "M4 S0".to_string()]
            .into_iter()
            .chain((0..rows).flat_map(|row| {
                let y = row as f64 * 0.1;
                [
                    format!("G0 X0.000 Y{y:.3}"),
                    format!("G1 X50.000 S{} F3000", 100 + row % 800),
                ]
            }))
            .chain(["M5".to_string()])
    }

    fn saved_file(lines: impl Iterator<Item = String>) -> std::fs::File {
        use std::io::{Seek, Write};
        let mut file = tempfile::tempfile().unwrap();
        {
            let mut writer = std::io::BufWriter::new(&mut file);
            for line in lines {
                writer.write_all(line.as_bytes()).unwrap();
                writer.write_all(b"\n").unwrap();
            }
            writer.flush().unwrap();
        }
        file.rewind().unwrap();
        file
    }

    #[test]
    fn scanning_a_saved_job_holds_one_line_at_a_time() {
        for rows in [5_000, 200_000] {
            let mut file = saved_file(job_lines(rows));
            let total = 3 + 2 * rows + 1;
            let acked = total - 30;
            let restart = total / 2;
            let (scanned, peak) = counting_alloc::peak_bytes(|| {
                let scan = ResumeScan::new(acked, Some((25.0, (rows - 15) as f64 * 0.1)))
                    .keep_state_after(restart)
                    .keep_move_bounds(restart + 1, total - 1);
                scan_saved_job(&mut file, scan).unwrap()
            });
            assert_eq!(scanned.line_count, total);
            assert!(scanned.scan.state_after().is_some());
            assert!(scanned.scan.move_bounds().is_some());
            // A buffer and one line, never the file: a 200 000 row job is
            // about 9 MB as text.
            assert!(peak < 32 * 1024, "{rows} rows held {peak} bytes");
        }
    }

    #[test]
    fn scanning_a_saved_job_matches_the_slice_functions() {
        let lines: Vec<String> = job_lines(400).collect();
        let total = lines.len();
        let mut bytes = Vec::new();
        for line in &lines {
            bytes.extend_from_slice(line.as_bytes());
            bytes.push(b'\n');
        }
        for (acked, target, restart) in [
            (total - 10, Some((25.0, 39.5)), 601),
            (total - 10, Some((900.0, 900.0)), 300),
            (450, None, 3),
        ] {
            let scan = ResumeScan::new(acked, target)
                .keep_state_after(restart)
                .keep_move_bounds(restart + 1, total - 1);
            let scanned = scan_saved_job(bytes.as_slice(), scan).unwrap();
            assert_eq!(scanned.line_count, total);
            assert_eq!(
                scanned.sha256,
                format!("{:x}", Sha256::digest(&bytes)),
                "the hash covers every byte"
            );
            assert_eq!(
                scanned.scan.lower_bound(),
                running_line_lower_bound(&lines, acked, target)
            );
            assert_eq!(
                rebuilt_start_from(scanned.scan.state_after().unwrap(), "", None),
                rebuilt_start(&lines, restart, "", None)
            );
            assert_eq!(
                scanned.scan.move_bounds(),
                linear_move_bounds(&lines, restart + 1, total - 1)
            );
        }
    }

    #[test]
    fn scanning_refuses_a_file_beam_bench_did_not_save() {
        let long = format!("G1 X{}\n", "1".repeat(2000));
        assert!(scan_saved_job(long.as_bytes(), ResumeScan::new(0, None)).is_err());
        assert!(scan_saved_job(&b"G1 X1\n\xff\xfe\n"[..], ResumeScan::new(0, None)).is_err());
    }
}
