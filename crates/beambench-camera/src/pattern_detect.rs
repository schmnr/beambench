//! Finds the burned rings of a line-up pattern in a camera picture and gives
//! each its place in the grid.

use std::collections::{HashMap, VecDeque};
use std::fmt;

use image::GrayImage;

use crate::pattern::PatternLayout;

/// A ring found in the picture. Pixel centres sit at integer coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedRing {
    pub center_px: (f64, f64),
    /// Grid index as in [`crate::pattern::PatternRing::index`].
    pub index: (i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternDetectError {
    TooFewRings {
        found: usize,
    },
    KeyRingsNotFound {
        found: usize,
        centre: Option<(u32, u32)>,
    },
}

impl fmt::Display for PatternDetectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFewRings { found } => write!(
                f,
                "Beam Bench found only {found} rings in the camera picture. Check that the whole grid is evenly lit and the rings have light, intact centers. Take another photo."
            ),
            Self::KeyRingsNotFound { found, .. } => write!(
                f,
                "Found {found} rings but could not determine the grid orientation. Check the lighting or mark them in the picture."
            ),
        }
    }
}

impl std::error::Error for PatternDetectError {}

/// Fewest numbered rings a line-up can use: as many as the camera fit
/// needs, so too few rings are told as such rather than as a failed fit.
pub const MIN_NUMBERED_RINGS: usize = 30;
/// Least burn threshold in robust noise sigmas above the background.
const NOISE_SIGMAS: f32 = 1.5;
/// Least darkening, as a fraction of the local brightness, that counts as burned.
const MIN_THRESHOLD: f32 = 0.02;
/// Without a before picture the board brightness is the median over a
/// window of this radius, sampled every `MEDIAN_STEP` pixels.
const MEDIAN_RADIUS: usize = 16;
const MEDIAN_STEP: usize = 8;
/// Darkening is measured against at least this fraction of the picture's
/// typical brightness.
const DARK_FRACTION: f32 = 0.5;
/// A numbered ring is within this factor of the size of the rings around it.
const NEIGHBOUR_SIZE: f64 = 1.5;
/// Burn thresholds tried, each this factor above the last. A ring counts at
/// every threshold where it shows as one clean closed line: lower ones can
/// tie it to texture, higher ones can break it.
const THRESHOLD_LEVELS: i32 = 12;
const LEVEL_STEP: f32 = 1.4;
/// A key's inner ring is this fraction of its outer ring's size (half on
/// paper; the burned line adds to both).
const INNER_SIZE: (f64, f64) = (0.3, 0.75);
/// A ring shows at no fewer thresholds, unless it is a key; texture and
/// noise loops come and go.
const MIN_THRESHOLDS_SEEN: usize = 2;
/// Two finds of one ring at different thresholds differ in size by less than this factor.
const SAME_RING_SIZE: f64 = 1.35;
/// A ring's hole is at least this fraction of the area inside its outer edge.
const MIN_HOLE_FRACTION: f64 = 0.08;
/// A ring encloses at most this many separate holes: its own, a key's
/// inner hole, and gaps where a key's two rings touch or noise pierces a line.
const MAX_HOLES: usize = 4;
/// Each of a merged key ring's holes is at least this fraction of the area
/// inside its outer edge.
const NESTED_HOLE_FRACTION: f64 = 0.02;
/// Smaller components are specks.
const MIN_COMPONENT_PIXELS: usize = 6;
/// Ring components stay within this factor of the median extent.
const SIZE_FACTOR: f64 = 3.0;
/// A key's inner ring is centred within this fraction of the median ring size.
const KEY_CENTRE_TOLERANCE: f64 = 0.15;
/// A neighbour sits within this fraction of the local pitch of its predicted spot.
const NEIGHBOUR_TOLERANCE: f64 = 0.3;
/// Largest grid distance of the numbered rings used to predict a neighbour.
const PREDICTION_REACH: i32 = 3;
/// Rings the seed's grid directions are chosen from.
const SEED_NEIGHBOURS: usize = 8;

/// The eight ways a square grid can be turned or mirrored.
const GRID_SYMMETRIES: [[[i32; 2]; 2]; 8] = [
    [[1, 0], [0, 1]],
    [[0, -1], [1, 0]],
    [[-1, 0], [0, -1]],
    [[0, 1], [-1, 0]],
    [[-1, 0], [0, 1]],
    [[1, 0], [0, -1]],
    [[0, 1], [1, 0]],
    [[0, -1], [-1, 0]],
];

/// A closed ring-shaped component of burned pixels.
#[derive(Debug, Clone)]
struct Blob {
    extent: f64,
    centre: (f64, f64),
    nested: bool,
}

#[derive(Debug, Clone)]
struct Ring {
    centre: (f64, f64),
    extent: f64,
    key: bool,
}

/// Find the pattern's rings in `after` and number them. `before` is the
/// same view without the burn; when given (and the same size) the burn is
/// told apart from the board's own texture by the difference.
pub fn detect_pattern(
    after: &GrayImage,
    before: Option<&GrayImage>,
    layout: &PatternLayout,
) -> Result<Vec<DetectedRing>, PatternDetectError> {
    detect_with_marks(after, before, layout, None)
}

/// Clicks, in camera pixels, identify the centre, the adjacent double ring
/// and the double ring two steps away. They never become fit measurements.
pub type ReferenceMarks = [(f64, f64); 3];

pub fn detect_with_marks(
    after: &GrayImage,
    before: Option<&GrayImage>,
    layout: &PatternLayout,
    marks: Option<ReferenceMarks>,
) -> Result<Vec<DetectedRing>, PatternDetectError> {
    let before = before.filter(|image| image.dimensions() == after.dimensions());
    let first = detect_once(after, before, layout, marks);
    // A paired exposure can isolate a very light burn from the board.
    // Retry only the weak-signal case, retaining the normal grid, key and
    // ambiguity checks and the original failure hint if no grid emerges.
    let (Err(PatternDetectError::TooFewRings { .. }), Some(reference)) = (&first, before) else {
        return first;
    };
    if after.width() == 0 || after.height() == 0 {
        return first;
    }
    // The camera may change exposure between shots. Remove the median
    // brightness shift before amplifying the remaining local darkening.
    let shift = histogram_median(
        reference
            .iter()
            .zip(after.iter())
            .map(|(&b, &a)| f32::from(b) - f32::from(a)),
        -255.,
        255.,
    )
    .round() as i16;
    let mut difference = GrayImage::new(after.width(), after.height());
    let mut changed = 0;
    for ((pixel, a), b) in difference
        .iter_mut()
        .zip(after.iter())
        .zip(reference.iter())
    {
        let drop = (i16::from(*b) - i16::from(*a) - shift).clamp(0, 255) as u8;
        if drop >= 3 {
            changed += 1;
        }
        *pixel = 200u8.saturating_sub(drop.saturating_mul(5));
    }
    if changed < MIN_NUMBERED_RINGS * 8 || changed > difference.len() / 3 {
        return first;
    }
    let flat = GrayImage::from_pixel(after.width(), after.height(), image::Luma([200]));
    detect_once(&difference, Some(&flat), layout, marks).or(first)
}

fn detect_once(
    after: &GrayImage,
    before: Option<&GrayImage>,
    layout: &PatternLayout,
    marks: Option<ReferenceMarks>,
) -> Result<Vec<DetectedRing>, PatternDetectError> {
    let (w, h) = (after.width() as usize, after.height() as usize);
    if w == 0 || h == 0 {
        return Err(PatternDetectError::TooFewRings { found: 0 });
    }
    let before = before.filter(|image| image.dimensions() == after.dimensions());
    let signal = darkening(after, before);
    let floor = burn_floor(&signal);
    let mut blobs = Vec::new();
    for level in 0..THRESHOLD_LEVELS {
        let found = find_blobs(&signal, w, h, floor.0 + floor.1 * LEVEL_STEP.powi(level));
        if found.is_empty() && !blobs.is_empty() {
            break;
        }
        blobs.extend(found);
    }
    let rings = rings_from_blobs(blobs);
    if rings.len() < MIN_NUMBERED_RINGS {
        return Err(PatternDetectError::TooFewRings { found: rings.len() });
    }
    let lookup = SpatialIndex::new(&rings);
    let mut seeds: Vec<usize> = (0..rings.len()).filter(|&i| rings[i].key).collect();
    // Even when no inner rings close, ordinary rings can establish the grid.
    // Include seeds near the picture centre (or the first click) so reflections
    // along the sides are not the only grids considered.
    let target = marks.map_or((w as f64 / 2., h as f64 / 2.), |m| m[0]);
    let mut near: Vec<_> = (0..rings.len()).collect();
    near.sort_by(|&a, &b| {
        distance(rings[a].centre, target).total_cmp(&distance(rings[b].centre, target))
    });
    seeds.extend(near.into_iter().take(6).filter(|&i| !rings[i].key));
    let mut best = HashMap::new();
    for seed in seeds {
        if let Some(grid) = walk_grid(&rings, &lookup, seed)
            && grid.len() > best.len()
        {
            best = grid;
        }
    }
    let grid = best;
    let found = grid.len();
    let mut middles = grid_middles(&grid, layout);
    let missing = PatternDetectError::KeyRingsNotFound {
        found: found.min((layout.cols * layout.rows) as usize),
        // This is only the zoom target for manual picking.
        centre: middles
            .iter()
            .find_map(|&(cell, _)| predict(&grid, &rings, cell))
            .filter(|((x, y), _)| x.is_finite() && y.is_finite())
            .map(|((x, y), _)| {
                (
                    (x.round() as u32).min(w.saturating_sub(1) as u32),
                    (y.round() as u32).min(h.saturating_sub(1) as u32),
                )
            }),
    };
    // A user can identify the centre even when too much of the border
    // is missing to infer it from the extent. Keep the zoom hint separate.
    if middles.is_empty()
        && let Some([first, ..]) = marks
    {
        middles = clicked_middles(&grid, &rings, layout, first);
    }
    let votes = if marks.is_none() {
        orient(&grid, &rings, layout)
    } else {
        OrientationVotes::default()
    };
    // A tie between viable matches must go to the user, not to a second
    // automatic route that might silently choose one of them.
    let (rotation, shift) = if votes.best >= 3 {
        votes.winner()
    } else {
        recover_orientation(&grid, &rings, layout, after, before, marks, &middles)
    }
    .ok_or(missing)?;
    let to_index = |cell| {
        let (i, j) = apply(rotation, cell);
        (i + shift.0, j + shift.1)
    };
    let (half_cols, half_rows) = ((layout.cols / 2) as i32, (layout.rows / 2) as i32);
    let mut found: Vec<DetectedRing> = grid
        .iter()
        .map(|(&cell, &ring)| DetectedRing {
            center_px: rings[ring].centre,
            index: to_index(cell),
        })
        .filter(|ring| ring.index.0.abs() <= half_cols && ring.index.1.abs() <= half_rows)
        .collect();
    if found.len() < MIN_NUMBERED_RINGS {
        return Err(PatternDetectError::TooFewRings { found: found.len() });
    }
    found.sort_by_key(|ring| (ring.index.1, ring.index.0));
    Ok(found)
}

/// Per-pixel darkening as a fraction of the local brightness: against the
/// before picture when there is one, else against the local median of the
/// board around it.
fn darkening(after: &GrayImage, before: Option<&GrayImage>) -> Vec<f32> {
    let (w, h) = (after.width() as usize, after.height() as usize);
    let after_values: Vec<f32> = after.as_raw().iter().map(|&v| v as f32).collect();
    let (reference, brightness) = match before {
        Some(before) => {
            let values: Vec<f32> = before.as_raw().iter().map(|&v| v as f32).collect();
            let radius = (w.min(h) / 50).clamp(8, 48);
            let brightness = box_mean(&values, w, h, radius);
            (values, brightness)
        }
        None => {
            let board = local_median(&after_values, w, h);
            (board.clone(), board)
        }
    };
    // Dark areas (a cover, deep shadow) would otherwise turn sensor noise
    // into large relative changes.
    let lit = histogram_median(brightness.iter().copied().filter(|&b| b >= 1.0), 0.0, 256.0);
    let least = (DARK_FRACTION * lit).max(1.0);
    let raw: Vec<f32> = (0..w * h)
        .map(|i| {
            if brightness[i] < 1.0 {
                0.0
            } else {
                (reference[i] - after_values[i]) / brightness[i].max(least)
            }
        })
        .collect();
    smooth(&raw, w, h)
}

/// 3 x 3 binomial smoothing (edge pixels repeated): roughly halves pixel
/// noise while keeping thin lines, and moves no line sideways.
fn smooth(values: &[f32], w: usize, h: usize) -> Vec<f32> {
    let pass = |values: &[f32], step: usize, len: usize, along: &dyn Fn(usize) -> usize| {
        let mut out = vec![0f32; values.len()];
        for (i, o) in out.iter_mut().enumerate() {
            let pos = along(i);
            let before = if pos > 0 { i - step } else { i };
            let after = if pos + 1 < len { i + step } else { i };
            *o = 0.25 * values[before] + 0.5 * values[i] + 0.25 * values[after];
        }
        out
    };
    let rows = pass(values, 1, w, &|i| i % w);
    pass(&rows, w, h, &|i| i / w)
}

/// Local median brightness, sampled on a coarse grid and interpolated.
/// Thin dark lines are a minority of each window, so they do not pull it
/// down, and it does not smear a dark area far beyond the area's edge.
fn local_median(values: &[f32], w: usize, h: usize) -> Vec<f32> {
    let (cols, rows) = (w.div_ceil(MEDIAN_STEP) + 1, h.div_ceil(MEDIAN_STEP) + 1);
    let mut nodes = vec![0f32; cols * rows];
    let mut window = Vec::new();
    for row in 0..rows {
        let y = (row * MEDIAN_STEP).min(h - 1);
        for col in 0..cols {
            let x = (col * MEDIAN_STEP).min(w - 1);
            window.clear();
            for sy in (y.saturating_sub(MEDIAN_RADIUS)..(y + MEDIAN_RADIUS + 1).min(h)).step_by(2) {
                for sx in
                    (x.saturating_sub(MEDIAN_RADIUS)..(x + MEDIAN_RADIUS + 1).min(w)).step_by(2)
                {
                    window.push(values[sy * w + sx]);
                }
            }
            let mid = window.len() / 2;
            nodes[row * cols + col] = *window.select_nth_unstable_by(mid, f32::total_cmp).1;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let (row, b) = (
            y / MEDIAN_STEP,
            (y % MEDIAN_STEP) as f32 / MEDIAN_STEP as f32,
        );
        for x in 0..w {
            let (col, a) = (
                x / MEDIAN_STEP,
                (x % MEDIAN_STEP) as f32 / MEDIAN_STEP as f32,
            );
            let node = |c: usize, r: usize| nodes[r * cols + c];
            let upper = node(col, row) + (node(col + 1, row) - node(col, row)) * a;
            let lower = node(col, row + 1) + (node(col + 1, row + 1) - node(col, row + 1)) * a;
            out[y * w + x] = upper + (lower - upper) * b;
        }
    }
    out
}

/// Mean over a (2 radius + 1) square window, clipped at the picture's edges.
fn box_mean(values: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let mut rows = vec![0f32; w * h];
    let mut prefix = vec![0f64; w + 1];
    for y in 0..h {
        let row = &values[y * w..(y + 1) * w];
        for (x, &v) in row.iter().enumerate() {
            prefix[x + 1] = prefix[x] + v as f64;
        }
        for x in 0..w {
            let (a, b) = (x.saturating_sub(radius), (x + radius + 1).min(w));
            rows[y * w + x] = ((prefix[b] - prefix[a]) / (b - a) as f64) as f32;
        }
    }
    let mut out = vec![0f32; w * h];
    let mut sums = vec![0f64; w];
    let (mut top, mut bottom) = (0usize, 0usize);
    for y in 0..h {
        while bottom < (y + radius + 1).min(h) {
            for (sum, &v) in sums.iter_mut().zip(&rows[bottom * w..(bottom + 1) * w]) {
                *sum += v as f64;
            }
            bottom += 1;
        }
        while top < y.saturating_sub(radius) {
            for (sum, &v) in sums.iter_mut().zip(&rows[top * w..(top + 1) * w]) {
                *sum -= v as f64;
            }
            top += 1;
        }
        let count = (bottom - top) as f64;
        for (o, &sum) in out[y * w..(y + 1) * w].iter_mut().zip(&sums) {
            *o = (sum / count) as f32;
        }
    }
    out
}

/// Background level and the least burn margin above it: a few robust noise
/// sigmas (median absolute deviation), never less than [`MIN_THRESHOLD`].
fn burn_floor(signal: &[f32]) -> (f32, f32) {
    let background = histogram_median(signal.iter().copied(), -1.0, 1.0);
    let sigma = 1.4826 * histogram_median(signal.iter().map(|v| (v - background).abs()), 0.0, 1.0);
    (background, (NOISE_SIGMAS * sigma).max(MIN_THRESHOLD))
}

/// Median of values in `lo..hi`, to 1/8192 of the range.
fn histogram_median(values: impl Iterator<Item = f32>, lo: f32, hi: f32) -> f32 {
    const BINS: usize = 8192;
    let mut counts = vec![0usize; BINS];
    let mut total = 0usize;
    for v in values {
        let bin = (((v - lo) / (hi - lo)) * BINS as f32).clamp(0.0, BINS as f32 - 1.0);
        counts[bin as usize] += 1;
        total += 1;
    }
    let mut seen = 0usize;
    for (bin, &count) in counts.iter().enumerate() {
        seen += count;
        if seen * 2 >= total {
            return lo + (hi - lo) * (bin as f32 + 0.5) / BINS as f32;
        }
    }
    lo
}

/// 8-connected components above `threshold` that close around a hole and
/// stay clear of the picture's edge.
fn find_blobs(signal: &[f32], w: usize, h: usize, threshold: f32) -> Vec<Blob> {
    let mut seen = vec![false; w * h];
    let mut stack = Vec::new();
    let mut members = Vec::new();
    let mut blobs = Vec::new();
    for start in 0..w * h {
        if seen[start] || signal[start] <= threshold {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        members.clear();
        while let Some(i) = stack.pop() {
            members.push(i);
            let (x, y) = (i % w, i / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let n = ny * w + nx;
                    if !seen[n] && signal[n] > threshold {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        if members.len() < MIN_COMPONENT_PIXELS {
            continue;
        }
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0, 0);
        for &i in &members {
            let (x, y) = (i % w, i / w);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        if min_x == 0 || min_y == 0 || max_x == w - 1 || max_y == h - 1 {
            continue;
        }
        let Some(shape) = ring_shape(&members, w, (min_x, min_y), (max_x, max_y)) else {
            continue;
        };
        blobs.push(Blob {
            extent: (max_x - min_x + 1).max(max_y - min_y + 1) as f64,
            centre: shape.centre,
            nested: shape.nested,
        });
    }
    blobs
}

/// Where a closed ring's centre is, and whether it holds a second ring.
struct RingShape {
    centre: (f64, f64),
    /// Its inside splits into separate holes: a key ring whose inner ring
    /// touched the outer one at this threshold.
    nested: bool,
}

const EMPTY: u8 = 0;
const MEMBER: u8 = 1;
const OUTSIDE: u8 = 2;
const HOLE: u8 = 3;

/// A 4-connected region of a component's local box.
struct Region {
    size: usize,
    centroid: (f64, f64),
}

/// Relabel the 4-connected `EMPTY` region at `start` as `label`.
fn fill_region(cells: &mut [u8], bw: usize, start: usize, label: u8) -> Region {
    let len = cells.len();
    let mut stack = vec![start];
    cells[start] = label;
    let (mut size, mut sum_x, mut sum_y) = (0usize, 0f64, 0f64);
    while let Some(c) = stack.pop() {
        size += 1;
        let (x, y) = (c % bw, c / bw);
        sum_x += x as f64;
        sum_y += y as f64;
        let mut visit = |n: usize| {
            if cells[n] == EMPTY {
                cells[n] = label;
                stack.push(n);
            }
        };
        if x > 0 {
            visit(c - 1);
        }
        if x + 1 < bw {
            visit(c + 1);
        }
        if y > 0 {
            visit(c - bw);
        }
        if c + bw < len {
            visit(c + bw);
        }
    }
    Region {
        size,
        centroid: (sum_x / size as f64, sum_y / size as f64),
    }
}

/// Centre of a closed ring: the mean of the centroid of everything inside
/// its outer edge and the centroid of its hole. Texture or uneven burning that
/// makes the line thicker on one side moves the outer edge one way and the
/// inner edge the other, so the two cancel. `None` unless the component
/// closes around a hole centred with it, as a ring does.
fn ring_shape(
    members: &[usize],
    w: usize,
    min: (usize, usize),
    max: (usize, usize),
) -> Option<RingShape> {
    // Local box with a one-pixel empty margin around the component. The
    // background is 4-connected, matching the 8-connected ring.
    let (bw, bh) = (max.0 - min.0 + 3, max.1 - min.1 + 3);
    let mut cells = vec![EMPTY; bw * bh];
    for &i in members {
        cells[(i / w - min.1 + 1) * bw + (i % w - min.0 + 1)] = MEMBER;
    }
    fill_region(&mut cells, bw, 0, OUTSIDE);
    let mut holes = Vec::new();
    for c in 0..cells.len() {
        if cells[c] == EMPTY {
            holes.push(fill_region(&mut cells, bw, c, HOLE));
        }
    }
    let (mut filled, mut hole) = ((0f64, 0f64, 0usize), (0f64, 0f64, 0usize));
    for (c, &cell) in cells.iter().enumerate() {
        let (x, y) = ((c % bw) as f64, (c / bw) as f64);
        if cell != OUTSIDE {
            filled = (filled.0 + x, filled.1 + y, filled.2 + 1);
        }
        if cell == HOLE {
            hole = (hole.0 + x, hole.1 + y, hole.2 + 1);
        }
    }
    if holes.len() > MAX_HOLES || (hole.2 as f64) < MIN_HOLE_FRACTION * filled.2 as f64 {
        return None;
    }
    let mean = |(sx, sy, n): (f64, f64, usize)| (sx / n as f64, sy / n as f64);
    let (outer, inner) = (mean(filled), mean(hole));
    // A broken ring can still close a small loop somewhere along the line.
    let extent = (max.0 - min.0).max(max.1 - min.1) as f64 + 1.0;
    if distance(outer, inner) > KEY_CENTRE_TOLERANCE * extent {
        return None;
    }
    let sizeable = holes
        .iter()
        .filter(|h| h.size as f64 >= NESTED_HOLE_FRACTION * filled.2 as f64)
        .count();
    // A key's inner ring leaves a small hole at the very centre. A stray
    // line across the hole instead cuts it into pieces that sit off centre
    // or take up most of it.
    let centred_inner_hole = holes.iter().any(|h| {
        h.size as f64 >= NESTED_HOLE_FRACTION * filled.2 as f64
            && 2 * h.size <= hole.2
            && distance(h.centroid, outer) <= KEY_CENTRE_TOLERANCE * extent
    });
    let nested = sizeable >= 2 && centred_inner_hole;
    // A merged key's holes are cut up by wherever the two rings touch, so
    // only its outer edge is trusted.
    let centre = if nested {
        outer
    } else {
        ((outer.0 + inner.0) / 2.0, (outer.1 + inner.1) / 2.0)
    };
    Some(RingShape {
        centre: (min.0 as f64 - 1.0 + centre.0, min.1 as f64 - 1.0 + centre.1),
        nested,
    })
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// One ring as found at successive thresholds, lowest first.
struct Cluster {
    centres: Vec<(f64, f64)>,
    extents: Vec<f64>,
    /// Thresholds at which it read as a key whose two rings touch.
    nested: usize,
}

impl Cluster {
    /// Median over the higher half of the thresholds it was found at: low
    /// thresholds can tie board texture onto the line.
    fn centre(&self) -> (f64, f64) {
        let upper = &self.centres[self.centres.len() / 2..];
        (
            median(upper.iter().map(|c| c.0).collect()),
            median(upper.iter().map(|c| c.1).collect()),
        )
    }

    fn extent(&self) -> f64 {
        median(self.extents.clone())
    }
}

/// Group the finds of each ring across thresholds, fold each key's inner
/// ring into the ring around it, then keep keys and rings found at more than
/// one threshold, near the median size.
fn rings_from_blobs(blobs: Vec<Blob>) -> Vec<Ring> {
    let reach = KEY_CENTRE_TOLERANCE * median(blobs.iter().map(|b| b.extent).collect());
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let bucket = |p: (f64, f64)| ((p.0 / reach).floor() as i64, (p.1 / reach).floor() as i64);
    for blob in blobs {
        let (bx, by) = bucket(blob.centre);
        let same = (bx - 1..=bx + 1)
            .flat_map(|x| (by - 1..=by + 1).map(move |y| (x, y)))
            .filter_map(|key| buckets.get(&key))
            .flatten()
            .copied()
            .find(|&c| {
                let last = clusters[c].extents.len() - 1;
                let ratio = blob.extent / clusters[c].extents[last];
                distance(clusters[c].centres[last], blob.centre) < reach
                    && ratio < SAME_RING_SIZE
                    && ratio > 1.0 / SAME_RING_SIZE
            });
        match same {
            Some(c) => {
                clusters[c].centres.push(blob.centre);
                clusters[c].extents.push(blob.extent);
                clusters[c].nested += usize::from(blob.nested);
            }
            None => {
                buckets.entry((bx, by)).or_default().push(clusters.len());
                clusters.push(Cluster {
                    centres: vec![blob.centre],
                    extents: vec![blob.extent],
                    nested: usize::from(blob.nested),
                });
            }
        }
    }
    let rings: Vec<Ring> = clusters
        .iter()
        .map(|c| Ring {
            centre: c.centre(),
            extent: c.extent(),
            // Touching rings count as a key only if they read so at most of
            // the thresholds the ring shows at, not at one noisy one.
            key: 2 * c.nested > c.centres.len(),
        })
        .collect();
    // A key: a ring with a smaller one centred in it.
    let lookup = SpatialIndex::new(&rings);
    let mut inner = vec![false; rings.len()];
    let mut key: Vec<bool> = rings.iter().map(|r| r.key).collect();
    for (a, small) in rings.iter().enumerate() {
        for b in lookup.within(small.centre, reach) {
            let ratio = small.extent / rings[b].extent;
            if (INNER_SIZE.0..=INNER_SIZE.1).contains(&ratio) {
                inner[a] = true;
                key[b] = true;
            }
        }
    }
    let kept: Vec<Ring> = rings
        .into_iter()
        .enumerate()
        .filter(|&(i, _)| !inner[i] && (key[i] || clusters[i].centres.len() >= MIN_THRESHOLDS_SEEN))
        .map(|(i, ring)| Ring {
            key: key[i],
            ..ring
        })
        .collect();
    let typical = median(kept.iter().map(|r| r.extent).collect());
    kept.into_iter()
        .filter(|r| r.extent * SIZE_FACTOR >= typical && r.extent <= typical * SIZE_FACTOR)
        .collect()
}

/// Bucketed ring centres for neighbourhood queries.
struct SpatialIndex {
    cell: f64,
    buckets: HashMap<(i64, i64), Vec<usize>>,
    centres: Vec<(f64, f64)>,
}

impl SpatialIndex {
    fn new(rings: &[Ring]) -> Self {
        let centres: Vec<(f64, f64)> = rings.iter().map(|r| r.centre).collect();
        // About one ring per cell for a typical pattern.
        let span = centres
            .iter()
            .fold((f64::MAX, f64::MIN, f64::MAX, f64::MIN), |acc, c| {
                (
                    acc.0.min(c.0),
                    acc.1.max(c.0),
                    acc.2.min(c.1),
                    acc.3.max(c.1),
                )
            });
        let area = ((span.1 - span.0) * (span.3 - span.2)).max(1.0);
        let cell = (area / centres.len().max(1) as f64).sqrt().max(4.0);
        let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (i, c) in centres.iter().enumerate() {
            buckets.entry(Self::key(cell, *c)).or_default().push(i);
        }
        Self {
            cell,
            buckets,
            centres,
        }
    }

    fn key(cell: f64, p: (f64, f64)) -> (i64, i64) {
        ((p.0 / cell).floor() as i64, (p.1 / cell).floor() as i64)
    }

    /// Rings within `radius` of `p`.
    fn within(&self, p: (f64, f64), radius: f64) -> Vec<usize> {
        let (cx, cy) = Self::key(self.cell, p);
        let reach = (radius / self.cell).ceil() as i64;
        let mut out = Vec::new();
        for by in cy - reach..=cy + reach {
            for bx in cx - reach..=cx + reach {
                if let Some(bucket) = self.buckets.get(&(bx, by)) {
                    out.extend(
                        bucket
                            .iter()
                            .copied()
                            .filter(|&i| distance(self.centres[i], p) <= radius),
                    );
                }
            }
        }
        out
    }

    fn nearest(&self, p: (f64, f64), radius: f64, skip: impl Fn(usize) -> bool) -> Option<usize> {
        self.within(p, radius)
            .into_iter()
            .filter(|&i| !skip(i))
            .min_by(|&a, &b| distance(self.centres[a], p).total_cmp(&distance(self.centres[b], p)))
    }
}

/// Number rings by grid cell, walking neighbour to neighbour from `seed`.
/// The seed's nearest ring and its most square-on other near ring set the
/// first two grid directions; every later ring is looked for where the
/// numbered rings around it predict it. Cells are relative to the seed in
/// these provisional directions.
fn walk_grid(
    rings: &[Ring],
    lookup: &SpatialIndex,
    seed: usize,
) -> Option<HashMap<(i32, i32), usize>> {
    let origin = rings[seed].centre;
    let mut near: Vec<usize> = (0..rings.len()).filter(|&i| i != seed).collect();
    near.sort_by(|&a, &b| {
        distance(rings[a].centre, origin).total_cmp(&distance(rings[b].centre, origin))
    });
    near.truncate(SEED_NEIGHBOURS);
    let offset = |i: usize| (rings[i].centre.0 - origin.0, rings[i].centre.1 - origin.1);
    let first = *near.first()?;
    let u = offset(first);
    let second = near
        .iter()
        .copied()
        .skip(1)
        .filter(|&i| {
            let v = offset(i);
            let length = u.0.hypot(u.1) * v.0.hypot(v.1);
            (u.0 * v.1 - u.1 * v.0).abs() > 0.5 * length
        })
        .min_by(|&a, &b| {
            let cos = |i: usize| {
                let v = offset(i);
                (u.0 * v.0 + u.1 * v.1).abs() / (u.0.hypot(u.1) * v.0.hypot(v.1))
            };
            cos(a).total_cmp(&cos(b))
        })?;
    let mut grid: HashMap<(i32, i32), usize> = HashMap::new();
    let mut used = vec![false; rings.len()];
    let mut queue = VecDeque::new();
    for (cell, ring) in [((0, 0), seed), ((1, 0), first), ((0, 1), second)] {
        grid.insert(cell, ring);
        used[ring] = true;
        queue.extend(neighbours(cell));
    }
    while let Some(cell) = queue.pop_front() {
        if grid.contains_key(&cell) {
            continue;
        }
        let Some((spot, pitch)) = predict(&grid, rings, cell) else {
            continue;
        };
        let size = local_extent(&grid, rings, cell);
        let fits = |i: usize| {
            let ratio = rings[i].extent / size;
            ratio < NEIGHBOUR_SIZE && ratio > 1.0 / NEIGHBOUR_SIZE
        };
        if let Some(ring) =
            lookup.nearest(spot, NEIGHBOUR_TOLERANCE * pitch, |i| used[i] || !fits(i))
        {
            grid.insert(cell, ring);
            used[ring] = true;
            queue.extend(neighbours(cell));
        }
    }
    Some(grid)
}

/// Mean size of the numbered rings nearest `cell`.
fn local_extent(grid: &HashMap<(i32, i32), usize>, rings: &[Ring], cell: (i32, i32)) -> f64 {
    for reach in 1..=PREDICTION_REACH {
        let sizes: Vec<f64> = (-reach..=reach)
            .flat_map(|dj| (-reach..=reach).map(move |di| (cell.0 + di, cell.1 + dj)))
            .filter_map(|c| grid.get(&c))
            .map(|&ring| rings[ring].extent)
            .collect();
        if !sizes.is_empty() {
            return sizes.iter().sum::<f64>() / sizes.len() as f64;
        }
    }
    f64::NAN
}

fn neighbours((i, j): (i32, i32)) -> [(i32, i32); 4] {
    [(i + 1, j), (i - 1, j), (i, j + 1), (i, j - 1)]
}

/// Predicted pixel spot of `cell` and the shorter local grid step, from a
/// least-squares affine fit to the nearest numbered cells.
fn predict(
    grid: &HashMap<(i32, i32), usize>,
    rings: &[Ring],
    cell: (i32, i32),
) -> Option<((f64, f64), f64)> {
    for reach in 1..=PREDICTION_REACH {
        let mut m = [[0f64; 3]; 3];
        let (mut bx, mut by) = ([0f64; 3], [0f64; 3]);
        for dj in -reach..=reach {
            for di in -reach..=reach {
                let Some(&ring) = grid.get(&(cell.0 + di, cell.1 + dj)) else {
                    continue;
                };
                let basis = [1.0, di as f64, dj as f64];
                let (x, y) = rings[ring].centre;
                for r in 0..3 {
                    for c in 0..3 {
                        m[r][c] += basis[r] * basis[c];
                    }
                    bx[r] += basis[r] * x;
                    by[r] += basis[r] * y;
                }
            }
        }
        // Integer sums: a fit through cells that are not all in a line has det >= 1.
        if determinant(m).abs() < 0.5 {
            continue;
        }
        let (ax, ay) = (solve(m, bx), solve(m, by));
        let step = ax[1].hypot(ay[1]).min(ax[2].hypot(ay[2]));
        return Some(((ax[0], ay[0]), step));
    }
    None
}

fn determinant(m: [[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// Cramer's rule; the caller has checked the determinant.
fn solve(m: [[f64; 3]; 3], b: [f64; 3]) -> [f64; 3] {
    let det = determinant(m);
    let mut out = [0f64; 3];
    for (col, value) in out.iter_mut().enumerate() {
        let mut replaced = m;
        for row in 0..3 {
            replaced[row][col] = b[row];
        }
        *value = determinant(replaced) / det;
    }
    out
}

type Cell = (i32, i32);
type Rotation = [[i32; 2]; 2];
type Grid = HashMap<Cell, usize>;

fn apply(s: Rotation, c: Cell) -> Cell {
    (s[0][0] * c.0 + s[0][1] * c.1, s[1][0] * c.0 + s[1][1] * c.1)
}

/// A thick burn can join both circles or leave gaps. Sample the two ink
/// bands at their design radii using the local grid spacing. Require
/// contrast around most of each circle so a scratch cannot stand in for one.
fn double_ring(
    image: &GrayImage,
    before: Option<&GrayImage>,
    centre: (f64, f64),
    pitch: f64,
) -> bool {
    if pitch < 20.0 {
        return false;
    }
    let mut hits = 0;
    for i in 0..32 {
        let (dy, dx) = (std::f64::consts::TAU * i as f64 / 32.).sin_cos();
        let sample = |r: f64| {
            let x = (centre.0 + pitch * r * dx).round();
            let y = (centre.1 + pitch * r * dy).round();
            (x >= 0. && y >= 0. && x < image.width() as f64 && y < image.height() as f64).then(
                || {
                    let at = |photo: &GrayImage| i16::from(photo.get_pixel(x as u32, y as u32)[0]);
                    let value = at(image);
                    (value, value - before.map_or(0, at))
                },
            )
        };
        if let (Some(core), Some(inner), Some(outer), Some(paper)) =
            (sample(0.025), sample(0.10), sample(0.21), sample(0.31))
            && ((core.0 - inner.0 >= 16 && paper.0 - outer.0 >= 16)
                || (core.1 - inner.1 >= 16 && paper.1 - outer.1 >= 16))
        {
            hits += 1;
        }
    }
    hits >= 20
}

/// Candidate centres and full dimensions in the observed grid coordinates.
/// If a border is missing, try both sides. Never use a predicted centre as
/// a measurement, or accept two possible numberings.
type GridMiddle = (Cell, (u32, u32));

fn grid_middles(grid: &Grid, layout: &PatternLayout) -> Vec<GridMiddle> {
    if grid.is_empty() || grid.len() * 10 < 7 * (layout.cols * layout.rows) as usize {
        return Vec::new();
    }
    let bounds = |axis: fn(&Cell) -> i32| {
        let lo = grid.keys().map(axis).min().unwrap();
        let hi = grid.keys().map(axis).max().unwrap();
        (lo, (hi - lo + 1) as u32)
    };
    let (x, w) = bounds(|c| c.0);
    let (y, h) = bounds(|c| c.1);
    let mut options = Vec::new();
    for (cols, rows) in [(layout.cols, layout.rows), (layout.rows, layout.cols)] {
        if w > cols || h > rows || cols - w + (rows - h) > 1 {
            continue;
        }
        for left in 0..=cols - w {
            for top in 0..=rows - h {
                let centre = (
                    x + (cols / 2) as i32 - left as i32,
                    y + (rows / 2) as i32 - top as i32,
                );
                let candidate = (centre, (cols, rows));
                if !options.contains(&candidate) {
                    options.push(candidate);
                }
            }
        }
    }
    options
}

/// Anchor a partial grid at the first click. The centre ring itself may
/// be obscured, so also consider cells near the closest detected ring.
/// The other two clicks still have to agree on a unique grid symmetry.
fn clicked_middles(
    grid: &Grid,
    rings: &[Ring],
    layout: &PatternLayout,
    first: (f64, f64),
) -> Vec<GridMiddle> {
    let mut candidates = Vec::new();
    if grid.len() < MIN_NUMBERED_RINGS {
        return candidates;
    }
    let nearest = grid.iter().min_by(|&(_, &a), &(_, &b)| {
        distance(rings[a].centre, first).total_cmp(&distance(rings[b].centre, first))
    });
    let Some((&(x, y), _)) = nearest else {
        return candidates;
    };
    for i in x - PREDICTION_REACH..=x + PREDICTION_REACH {
        for j in y - PREDICTION_REACH..=y + PREDICTION_REACH {
            let cell = (i, j);
            if !predict(grid, rings, cell)
                .is_some_and(|(p, pitch)| distance(p, first) <= 0.35 * pitch)
            {
                continue;
            }
            for (w, h) in [(layout.cols, layout.rows), (layout.rows, layout.cols)] {
                if grid
                    .keys()
                    .all(|&(a, b)| a.abs_diff(i) <= w / 2 && b.abs_diff(j) <= h / 2)
                {
                    candidates.push((cell, (w, h)));
                }
                if w == h {
                    break;
                }
            }
        }
    }
    candidates
}

fn recover_orientation(
    grid: &Grid,
    rings: &[Ring],
    layout: &PatternLayout,
    image: &GrayImage,
    before: Option<&GrayImage>,
    marks: Option<ReferenceMarks>,
    middles: &[GridMiddle],
) -> Option<(Rotation, Cell)> {
    let mut votes = OrientationVotes::default();
    for &((x, y), (w, h)) in middles {
        // Glare can hide just the inner band. Both arms still need to be
        // detected keys with independent evidence of two bands.
        let missing_centre = layout.keys().len() == 3
            && grid.get(&(x, y)).is_none_or(|&r| !rings[r].key)
            && predict(grid, rings, (x, y))
                .is_some_and(|(p, step)| !double_ring(image, before, p, step));
        for s in GRID_SYMMETRIES {
            let dims = if s[0][0] == 0 { (h, w) } else { (w, h) };
            if dims != (layout.cols, layout.rows) {
                continue;
            }
            // Inverse of an orthogonal grid symmetry is its transpose.
            let inverse = [[s[0][0], s[1][0]], [s[0][1], s[1][1]]];
            // The click diagram always uses the original central L.
            let keys = if marks.is_some() {
                &layout.keys()[..3]
            } else {
                layout.keys()
            };
            let score = keys
                .iter()
                .enumerate()
                .filter(|&(i, &key)| {
                    let (dx, dy) = apply(inverse, key);
                    let cell = (x + dx, y + dy);
                    // The closed contour and band contrast are independent
                    // evidence for the same key. Give each cell just one vote.
                    if marks.is_none()
                        && layout.keys().len() == 6
                        && grid.get(&cell).is_some_and(|&r| rings[r].key)
                    {
                        return true;
                    }
                    let Some((centre, pitch)) = predict(grid, rings, cell) else {
                        return false;
                    };
                    match marks {
                        Some(points) => distance(points[i], centre) <= 0.35 * pitch,
                        None if missing_centre => {
                            i == 0
                                || grid.get(&cell).is_some_and(|&r| {
                                    rings[r].key
                                        && double_ring(image, before, rings[r].centre, pitch)
                                })
                        }
                        None => double_ring(image, before, centre, pitch),
                    }
                })
                .count();
            votes.record(score, s, apply(s, (-x, -y)));
        }
    }
    votes.winner()
}

#[derive(Default)]
struct OrientationVotes {
    best: usize,
    second: usize,
    placement: Option<(Rotation, Cell)>,
}

impl OrientationVotes {
    fn record(&mut self, score: usize, rotation: Rotation, shift: Cell) {
        if score > self.best {
            self.second = self.best;
            self.best = score;
            self.placement = Some((rotation, shift));
        } else {
            self.second = self.second.max(score);
        }
    }

    fn winner(&self) -> Option<(Rotation, Cell)> {
        // Two marks alone cannot establish a placement. If two candidates
        // each have three or more, a single stray mark cannot break the tie.
        if self.best < 3 || (self.second >= 3 && self.best < self.second + 2) {
            return None;
        }
        self.placement
    }
}

/// Each detected key votes for the translation taking it to each possible
/// layout key under each grid symmetry. For a fixed symmetry and translation
/// the correspondence is one-to-one. No grid border or centre is required.
fn orient(grid: &Grid, rings: &[Ring], layout: &PatternLayout) -> OrientationVotes {
    let cells: Vec<_> = grid
        .iter()
        .filter(|&(_, &ring)| rings[ring].key)
        .map(|(&cell, _)| cell)
        .collect();
    let mut votes = OrientationVotes::default();
    for rotation in GRID_SYMMETRIES {
        let mut offsets = HashMap::new();
        for &cell in &cells {
            let (x, y) = apply(rotation, cell);
            for &(i, j) in layout.keys() {
                *offsets.entry((i - x, j - y)).or_insert(0) += 1;
            }
        }
        for (shift, count) in offsets {
            votes.record(count, rotation, shift);
        }
    }
    votes
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;
    use std::time::Instant;

    use beambench_common::camera::{
        CameraPose, FisheyeLens, LensModel, PinholeLens, project_bed_point,
    };

    use super::*;
    use crate::test_render::{RenderOptions, render_pattern};

    struct Scene {
        layout: PatternLayout,
        lens: LensModel,
        pose: CameraPose,
        origin_mm: (f64, f64),
        size_px: (u32, u32),
    }

    type Matrix = [[f64; 3]; 3];

    /// Axis-angle vector of a rotation matrix, including half turns.
    fn rotation_vector(r: Matrix) -> [f64; 3] {
        let cos = ((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
        let angle = cos.acos();
        let sin = angle.sin();
        if angle < 1e-9 {
            return [0.0; 3];
        }
        if sin > 1e-3 {
            let k = angle / (2.0 * sin);
            return [
                (r[2][1] - r[1][2]) * k,
                (r[0][2] - r[2][0]) * k,
                (r[1][0] - r[0][1]) * k,
            ];
        }
        // Near a half turn R = 2 n n^T - I, so (R + I) / 2 = n n^T.
        let k = (0..3)
            .max_by(|&a, &b| r[a][a].total_cmp(&r[b][b]))
            .unwrap_or(0);
        let nk = ((r[k][k] + 1.0) / 2.0).sqrt();
        let mut axis = [0.0; 3];
        for (i, value) in axis.iter_mut().enumerate() {
            let delta = if i == k { 1.0 } else { 0.0 };
            *value = (r[i][k] + delta) / 2.0 / nk;
        }
        axis.map(|v| v * angle)
    }

    /// A camera `distance_mm` from `target` (bed mm), tilted `tilt_deg` off
    /// square to the bed and turned `turn_deg` about its view axis. With
    /// `above` false the camera sits on the other side of the bed plane, which
    /// mirrors the picture.
    fn look_at(
        target: (f64, f64),
        distance_mm: f64,
        tilt_deg: f64,
        turn_deg: f64,
        above: bool,
    ) -> CameraPose {
        let (tilt, turn, azimuth) = (
            tilt_deg.to_radians(),
            turn_deg.to_radians(),
            40f64.to_radians(),
        );
        let side = if above { 1.0 } else { -1.0 };
        let c = [
            target.0 + distance_mm * tilt.sin() * azimuth.cos(),
            target.1 + distance_mm * tilt.sin() * azimuth.sin(),
            side * distance_mm * tilt.cos(),
        ];
        let normalize = |v: [f64; 3]| {
            let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / n)
        };
        let z = normalize([target.0 - c[0], target.1 - c[1], -c[2]]);
        let a = [turn.cos(), turn.sin(), 0.0];
        let dot = a[0] * z[0] + a[1] * z[1] + a[2] * z[2];
        let x = normalize([a[0] - dot * z[0], a[1] - dot * z[1], a[2] - dot * z[2]]);
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        let r = [x, y, z];
        let mut pose = CameraPose {
            rotation: rotation_vector(r),
            translation_mm: [0.0; 3],
        };
        let back = pose.rotation_matrix();
        for row in 0..3 {
            for col in 0..3 {
                assert!(
                    (back[row][col] - r[row][col]).abs() < 1e-9,
                    "rotation round trip"
                );
            }
            pose.translation_mm[row] = -(r[row][0] * c[0] + r[row][1] * c[1] + r[row][2] * c[2]);
        }
        pose
    }

    /// Full-resolution camera with a 25 degree tilt over a 300 x 300 mm pattern.
    fn angled_scene(distance_mm: f64) -> Scene {
        Scene {
            layout: PatternLayout::for_area(300.0, 300.0).unwrap(),
            lens: LensModel::Pinhole(PinholeLens {
                focal_px: [2400.0, 2400.0],
                center_px: [1632.0, 1224.0],
                distortion: [-0.04, 0.01, 0.0, 0.0, 0.0],
            }),
            pose: look_at((200.0, 200.0), distance_mm, 25.0, 30.0, true),
            origin_mm: (50.0, 50.0),
            size_px: (3264, 2448),
        }
    }

    /// Bed position of the gap between ring `index` and the next ring towards +i, +j.
    fn gap_mm(scene: &Scene, index: (i32, i32)) -> (f64, f64) {
        let middle = scene
            .layout
            .rings()
            .into_iter()
            .find(|ring| ring.index == (0, 0))
            .unwrap()
            .center_mm;
        let pitch = scene.layout.pitch_mm;
        (
            scene.origin_mm.0 + middle.0 + (index.0 as f64 + 0.5) * pitch,
            scene.origin_mm.1 + middle.1 + (index.1 as f64 + 0.5) * pitch,
        )
    }

    fn render(scene: &Scene, opts: &RenderOptions) -> (GrayImage, GrayImage) {
        let started = Instant::now();
        let images = render_pattern(
            &scene.layout,
            &scene.lens,
            &scene.pose,
            scene.origin_mm,
            scene.size_px,
            opts,
        );
        eprintln!("render took {:?}", started.elapsed());
        images
    }

    fn detect(
        after: &GrayImage,
        before: Option<&GrayImage>,
        layout: &PatternLayout,
    ) -> Result<Vec<DetectedRing>, PatternDetectError> {
        let started = Instant::now();
        let result = detect_pattern(after, before, layout);
        eprintln!("detect took {:?}", started.elapsed());
        result
    }

    fn expected_px(scene: &Scene, index: (i32, i32)) -> Option<(f64, f64)> {
        let ring = scene
            .layout
            .rings()
            .into_iter()
            .find(|ring| ring.index == index)?;
        let bed = (
            scene.origin_mm.0 + ring.center_mm.0,
            scene.origin_mm.1 + ring.center_mm.1,
        );
        project_bed_point(&scene.lens, &scene.pose, bed)
    }

    /// Rings whose whole circle lands at least 3 px inside the picture and
    /// that the cover leaves alone.
    fn visible(scene: &Scene, covered: Option<((f64, f64), (f64, f64))>) -> Vec<(i32, i32)> {
        let (w, h) = (scene.size_px.0 as f64, scene.size_px.1 as f64);
        let radius = scene.layout.ring_diameter_mm / 2.0 + 0.3;
        scene
            .layout
            .rings()
            .into_iter()
            .filter(|ring| {
                let c = (
                    scene.origin_mm.0 + ring.center_mm.0,
                    scene.origin_mm.1 + ring.center_mm.1,
                );
                let under_cover = covered.is_some_and(|((x0, y0), (x1, y1))| {
                    c.0 + radius >= x0
                        && c.0 - radius <= x1
                        && c.1 + radius >= y0
                        && c.1 - radius <= y1
                });
                if under_cover {
                    return false;
                }
                (0..32).all(|k| {
                    let a = k as f64 * PI / 16.0;
                    let p = (c.0 + radius * a.cos(), c.1 + radius * a.sin());
                    project_bed_point(&scene.lens, &scene.pose, p)
                        .is_some_and(|(x, y)| x >= 3.0 && y >= 3.0 && x <= w - 4.0 && y <= h - 4.0)
                })
            })
            .map(|ring| ring.index)
            .collect()
    }

    /// Every ring found carries the right index and sits within `tolerance_px`
    /// of its true centre, and every visible ring is found. Returns the worst
    /// and mean centre errors.
    fn check(
        scene: &Scene,
        found: &[DetectedRing],
        visible: &[(i32, i32)],
        tolerance_px: f64,
    ) -> (f64, f64) {
        let mut worst: f64 = 0.0;
        let mut total = 0.0;
        for ring in found {
            let expected = expected_px(scene, ring.index)
                .unwrap_or_else(|| panic!("index {:?} is not in the layout", ring.index));
            let error = (ring.center_px.0 - expected.0).hypot(ring.center_px.1 - expected.1);
            assert!(
                error < tolerance_px,
                "ring {:?} at {:?} is {error:.3} px from {:?}",
                ring.index,
                ring.center_px,
                expected
            );
            worst = worst.max(error);
            total += error;
        }
        let mut indices: Vec<_> = found.iter().map(|ring| ring.index).collect();
        indices.sort();
        indices.dedup();
        assert_eq!(indices.len(), found.len(), "an index was given twice");
        let missing: Vec<_> = visible.iter().filter(|i| !indices.contains(i)).collect();
        assert!(missing.is_empty(), "missed visible rings {missing:?}");
        let mean = total / found.len().max(1) as f64;
        eprintln!(
            "found {} of {} visible rings, worst {worst:.3} px, mean {mean:.3} px",
            found.len(),
            visible.len()
        );
        (worst, mean)
    }

    #[test]
    fn faint_paired_exposure_recovers_the_grid_without_inventing_burns() {
        let scene = angled_scene(420.);
        let (mut after, before) = render(
            &scene,
            &RenderOptions {
                noise_sigma: 0.3,
                grain: 0.02,
                ring_darkness: 0.045,
                ..Default::default()
            },
        );
        for a in after.iter_mut() {
            *a = a.saturating_add(7);
        }
        assert!(detect_once(&after, Some(&before), &scene.layout, None).is_err());
        let found = detect(&after, Some(&before), &scene.layout).unwrap();
        check(&scene, &found, &visible(&scene, None), 0.75);
        assert!(detect(&before, Some(&before), &scene.layout).is_err());
    }

    #[test]
    fn finds_and_numbers_every_ring_seen_by_an_angled_camera() {
        let scene = angled_scene(420.0);
        let opts = RenderOptions {
            blur_sigma_px: 1.5,
            noise_sigma: 3.0,
            uneven_light: 0.3,
            grain: 0.03,
            ..RenderOptions::default()
        };
        let (after, _) = render(&scene, &opts);
        let found = detect(&after, None, &scene.layout).unwrap();
        let visible = visible(&scene, None);
        assert!(visible.len() > 300, "only {} rings in view", visible.len());
        check(&scene, &found, &visible, 0.5);
    }

    #[test]
    fn ignores_wood_grain_when_a_before_picture_exists() {
        let scene = angled_scene(560.0);
        let opts = RenderOptions {
            grain: 0.35,
            ring_darkness: 0.22,
            uneven_light: 0.2,
            seed: 7,
            ..RenderOptions::default()
        };
        let (after, before) = render(&scene, &opts);
        let found = detect(&after, Some(&before), &scene.layout).unwrap();
        let visible = visible(&scene, None);
        assert_eq!(
            visible.len(),
            scene.layout.rings().len(),
            "board not fully in view"
        );
        check(&scene, &found, &visible, 0.5);
        assert_eq!(found.len(), visible.len());
    }

    #[test]
    fn works_through_a_fisheye_lens() {
        // 150 degrees across the diagonal; the board fills the picture's height.
        let scene = Scene {
            layout: PatternLayout::for_area(400.0, 400.0).unwrap(),
            lens: LensModel::Fisheye(FisheyeLens {
                focal_px: [740.0, 740.0],
                center_px: [800.0, 600.0],
                distortion: [0.02, -0.005, 0.0, 0.0],
            }),
            pose: look_at((200.0, 200.0), 210.0, 6.0, 100.0, false),
            origin_mm: (0.0, 0.0),
            size_px: (1600, 1200),
        };
        let opts = RenderOptions {
            grain: 0.03,
            seed: 3,
            ..RenderOptions::default()
        };
        let (after, _) = render(&scene, &opts);
        let found = detect(&after, None, &scene.layout).unwrap();
        let visible = visible(&scene, None);
        assert!(visible.len() > 450, "only {} rings in view", visible.len());
        check(&scene, &found, &visible, 0.5);
    }

    #[test]
    fn uses_what_it_sees_when_part_is_covered() {
        let scene = angled_scene(560.0);
        // A quarter of the board, next to the keys but not over them. The
        // cover's edges run through gaps between rings.
        let corner = gap_mm(&scene, (0, 0));
        let covered = Some((corner, (1000.0, 1000.0)));
        let opts = RenderOptions {
            covered_mm: covered,
            grain: 0.03,
            seed: 11,
            ..RenderOptions::default()
        };
        let (after, _) = render(&scene, &opts);
        let found = detect(&after, None, &scene.layout).unwrap();
        let visible = visible(&scene, covered);
        assert!(visible.len() < scene.layout.rings().len() - 100);
        check(&scene, &found, &visible, 0.5);
        assert_eq!(found.len(), visible.len());
    }

    #[test]
    fn broken_double_rings_recover_from_grid_even_when_their_centres_are_missing() {
        // An opening in both bands defeats the closed-contour detector.
        let layout = PatternLayout::from_grid(8., 11, 11)
            .unwrap()
            .with_key_count(3)
            .unwrap();
        let mut image = GrayImage::from_pixel(600, 600, image::Luma([240]));
        for ring in layout.rings() {
            // Rotate a quarter turn. Mirror the two axes as well.
            let (i, j) = ring.index;
            let (x, y) = (300 + 50 * j, 300 + 50 * i);
            for dy in -12..=12 {
                for dx in -12..=12 {
                    if ring.key && dx > 0 && (-2..=2).contains(&dy) {
                        continue;
                    }
                    let r = (dx as f64).hypot(dy as f64);
                    if (r - 10.).abs() <= 1.5 || (ring.key && (r - 5.).abs() <= 1.5) {
                        image.put_pixel((x + dx) as u32, (y + dy) as u32, image::Luma([45]));
                    }
                }
            }
        }
        let found = detect_pattern(&image, None, &layout).unwrap();
        assert_eq!(found.len(), 118);
        for ring in &found {
            let (i, j) = ring.index;
            assert_eq!(
                ring.center_px,
                (300. + 50. * j as f64, 300. + 50. * i as f64)
            );
        }

        // A washed-out central mark needs help. Clicks give orientation
        // only, even if several pixels off. Reject wrong order and duplicates.
        for y in 293..=307 {
            for x in 293..=307 {
                image.put_pixel(x, y, image::Luma([240]));
            }
        }
        assert_eq!(
            detect_pattern(&image, None, &layout),
            Err(PatternDetectError::KeyRingsNotFound {
                found: 118,
                centre: Some((300, 300))
            })
        );
        let [a, b, c] = [(302., 299.), (301., 347.), (396., 304.)];
        assert_eq!(
            detect_with_marks(&image, None, &layout, Some([a, b, c])).unwrap(),
            found
        );
        // New boards still accept exactly the original three clicks, even
        // when none of their extra keys can be seen.
        let current = layout.clone().with_key_count(6).unwrap();
        assert_eq!(
            detect_with_marks(&image, None, &current, Some([a, b, c])).unwrap(),
            found
        );
        for bad in [[a, c, b], [a, a, c], [b, a, c]] {
            assert!(detect_with_marks(&image, None, &layout, Some(bad)).is_err());
        }

        // Losing a complete edge still leaves two possible grid centres.
        // The three clicks must resolve them without shifting by a pitch.
        let clipped = image::imageops::crop_imm(&image, 0, 0, 520, 600).to_image();
        assert!(matches!(
            detect_pattern(&clipped, None, &layout),
            Err(PatternDetectError::KeyRingsNotFound {
                centre: Some(_),
                ..
            })
        ));
        // Crop two columns and a row. The first click anchors the hidden
        // centre, even though there is no longer a reliable zoom target.
        let partial = image::imageops::crop_imm(&image, 0, 0, 470, 520).to_image();
        let visible: Vec<_> = found
            .iter()
            .filter(|r| r.index.1 <= 3 && r.index.0 <= 4)
            .cloned()
            .collect();
        for board in [&layout, &current] {
            assert!(matches!(
                detect_pattern(&partial, None, board),
                Err(PatternDetectError::KeyRingsNotFound { centre: None, .. })
            ));
            assert_eq!(
                detect_with_marks(&partial, None, board, Some([a, b, c])).unwrap(),
                visible
            );
            assert!(detect_with_marks(&partial, None, board, Some([a, c, b])).is_err());
            assert!(detect_with_marks(&partial, None, board, Some([a, a, c])).is_err());
        }

        let expected: Vec<_> = found.into_iter().filter(|r| r.index.1 != 5).collect();
        assert_eq!(
            detect_with_marks(&clipped, None, &layout, Some([a, b, c])).unwrap(),
            expected
        );
    }

    #[test]
    fn six_keys_can_mix_closed_contours_and_broken_double_bands() {
        let layout = PatternLayout::from_grid(8., 11, 11).unwrap();
        let mut picture = GrayImage::from_pixel(600, 600, image::Luma([240]));
        for ring in layout.rings() {
            let (i, j) = ring.index;
            let (x, y) = (300 + i * 50, 300 + j * 50);
            let closed = [(1, 0), (0, 2)].contains(&ring.index);
            for dy in -12..=12 {
                for dx in -12..=12 {
                    // Only the centre has two visible bands, but a gap
                    // prevents either contour from closing there.
                    if (i, j) == (0, 0) && dx > 0 && (-2..=2).contains(&dy) {
                        continue;
                    }
                    let r = (dx as f64).hypot(dy as f64);
                    if (r - 10.).abs() <= 1.5
                        || (((i, j) == (0, 0) || closed) && (r - 5.).abs() <= 1.5)
                    {
                        let value = if closed { 226 } else { 45 };
                        picture.put_pixel((x + dx) as u32, (y + dy) as u32, image::Luma([value]));
                    }
                }
            }
        }
        assert!(!double_ring(&picture, None, (350., 300.), 50.));
        assert!(double_ring(&picture, None, (300., 300.), 50.));
        let found = detect_pattern(&picture, None, &layout).unwrap();
        assert_eq!(found.len(), 120);
        for ring in found {
            let (i, j) = ring.index;
            assert_eq!(
                ring.center_px,
                (300. + 50. * i as f64, 300. + 50. * j as f64)
            );
        }
    }

    #[test]
    fn double_ring_contrast_can_come_from_the_before_picture() {
        // The board was lighter under the two marks. After the burn the
        // bands disappear into the background until we subtract the board.
        let before = GrayImage::from_fn(64, 64, |x, y| {
            let r = (x as f64 - 32.).hypot(y as f64 - 32.);
            let band = (r - 5.).abs() <= 1.5 || (r - 10.).abs() <= 1.5;
            image::Luma([if band { 200 } else { 110 }])
        });
        let after = GrayImage::from_pixel(64, 64, image::Luma([110]));
        assert!(!double_ring(&after, None, (32., 32.), 50.));
        assert!(double_ring(&after, Some(&before), (32., 32.), 50.));
    }

    #[test]
    fn two_clear_arms_recover_a_hidden_centre_only_when_unambiguous() {
        let layout = PatternLayout::from_grid(8., 11, 11)
            .unwrap()
            .with_key_count(3)
            .unwrap();
        let draw = |keys: &[Cell], hide_outer: bool, crop_edge: bool| {
            let mut image = GrayImage::from_pixel(600, 600, image::Luma([240]));
            for ring in layout.rings() {
                let (i, j) = ring.index;
                if (hide_outer && (i, j) == (0, 0)) || (crop_edge && i == -5) {
                    continue;
                }
                let (x, y) = (300 - 50 * j, 300 - 50 * i);
                for dy in -12..=12 {
                    for dx in -12..=12 {
                        let r = (dx as f64).hypot(dy as f64);
                        if (r - 10.).abs() <= 1.5
                            || (keys.contains(&(i, j)) && (r - 5.).abs() <= 1.5)
                        {
                            image.put_pixel((x + dx) as u32, (y + dy) as u32, image::Luma([45]));
                        }
                    }
                }
            }
            detect_pattern(&image, None, &layout)
        };
        let arms = [(1, 0), (0, 2)];
        for crop in [false, true] {
            let outer_only = draw(&arms, false, crop).unwrap();
            assert_eq!(outer_only.len(), if crop { 110 } else { 121 });
            assert!(
                outer_only
                    .iter()
                    .any(|r| r.index == (0, 0) && r.center_px == (300., 300.))
            );
            assert!(
                outer_only
                    .iter()
                    .any(|r| r.index == (0, 2) && r.center_px == (200., 300.))
            );
        }
        assert_eq!(draw(&arms, true, true).unwrap().len(), 109);
        let found = draw(&arms, true, false).unwrap();
        assert_eq!(found.len(), 120);
        for ring in found {
            let (i, j) = ring.index;
            assert_ne!((i, j), (0, 0));
            assert_eq!(
                ring.center_px,
                (300. - 50. * j as f64, 300. - 50. * i as f64)
            );
        }
        for keys in [&[(1, 0)][..], &[(1, 0), (0, 2), (-1, 0)]] {
            assert!(matches!(
                draw(keys, true, false),
                Err(PatternDetectError::KeyRingsNotFound { .. })
            ));
        }
    }

    fn key_votes(layout: &PatternLayout, keys: &[Cell]) -> OrientationVotes {
        // Deliberately omit all borders and ordinary cells.
        let grid: Grid = keys
            .iter()
            .copied()
            .enumerate()
            .map(|(i, cell)| (cell, i))
            .collect();
        let rings = vec![
            Ring {
                centre: (0., 0.),
                extent: 8.,
                key: true
            };
            keys.len()
        ];
        orient(&grid, &rings, layout)
    }

    #[test]
    fn every_three_keys_determine_the_turn_mirror_and_translation() {
        let layout = PatternLayout::for_area(60., 60.).unwrap();
        let keys = layout.keys();
        let mut checked = 0;
        for s in GRID_SYMMETRIES {
            let inverse = [[s[0][0], s[1][0]], [s[0][1], s[1][1]]];
            for i in 0..keys.len() {
                for j in i + 1..keys.len() {
                    for k in j + 1..keys.len() {
                        let observed = [keys[i], keys[j], keys[k]]
                            .map(|(x, y)| apply(inverse, (x - 9, y + 5)));
                        assert_eq!(key_votes(&layout, &observed).winner(), Some((s, (9, -5))));
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 160);
    }

    #[test]
    fn a_stray_key_cannot_break_a_tie_between_plausible_placements() {
        let layout = PatternLayout::for_area(160., 160.).unwrap();
        let keys = layout.keys();
        let mut seen = keys[..2].to_vec();
        assert_eq!(key_votes(&layout, &seen).winner(), None);
        seen.push(keys[2]);
        // A second L, offset from the real one, is just as plausible.
        seen.extend([(5, 5), (6, 5), (5, 7)]);
        assert_eq!(key_votes(&layout, &seen).winner(), None);
        seen.push(keys[3]);
        assert_eq!(key_votes(&layout, &seen).winner(), None);
        seen.extend_from_slice(&keys[4..]);
        assert_eq!(
            key_votes(&layout, &seen).winner(),
            Some((GRID_SYMMETRIES[0], (0, 0)))
        );
    }

    #[test]
    fn a_cropped_photo_with_just_the_three_backup_keys_is_numbered_correctly() {
        let layout = PatternLayout::from_grid(8., 15, 15).unwrap();
        let mut picture = GrayImage::from_pixel(600, 600, image::Luma([240]));
        for ring in layout.rings() {
            let (i, j) = ring.index;
            if i.abs() > 5 || j.abs() > 5 {
                continue;
            }
            let (x, y) = (300 - 50 * j, 300 - 50 * i);
            for dy in -12..=12 {
                for dx in -12..=12 {
                    let r = (dx as f64).hypot(dy as f64);
                    if (r - 10.).abs() <= 1.5
                        || (layout.keys()[3..].contains(&ring.index) && (r - 5.).abs() <= 1.5)
                    {
                        picture.put_pixel((x + dx) as u32, (y + dy) as u32, image::Luma([45]));
                    }
                }
            }
        }
        let found = detect_pattern(&picture, None, &layout).unwrap();
        assert_eq!(found.len(), 121);
        for ring in found {
            let (i, j) = ring.index;
            assert_eq!(
                ring.center_px,
                (300. - 50. * j as f64, 300. - 50. * i as f64)
            );
        }
    }

    #[test]
    fn backup_keys_survive_a_covered_middle_and_legacy_reports_missing_marks() {
        let mut scene = angled_scene(560.0);
        let covered = Some((gap_mm(&scene, (-2, -2)), gap_mm(&scene, (1, 1))));
        let opts = RenderOptions {
            covered_mm: covered,
            seed: 5,
            ..RenderOptions::default()
        };
        let (after, before) = render(&scene, &opts);
        let found = detect(&after, Some(&before), &scene.layout).unwrap();
        check(&scene, &found, &visible(&scene, covered), 0.5);

        scene.layout = scene.layout.with_key_count(3).unwrap();
        let (after, before) = render(&scene, &opts);
        assert!(matches!(
            detect(&after, Some(&before), &scene.layout),
            Err(PatternDetectError::KeyRingsNotFound { .. })
        ));
    }

    #[test]
    fn a_stray_mark_does_not_turn_the_pattern_over() {
        // Key (1, 0) lost its inner ring and a stray line crosses the hole of
        // (-1, 0), its mirror image: only a mirrored numbering would fit.
        let mut scene = angled_scene(420.0);
        scene.layout = scene.layout.with_key_count(3).unwrap();
        let mirror = gap_mm(&scene, (-2, -1));
        let centre = (
            mirror.0 + 0.5 * scene.layout.pitch_mm,
            mirror.1 + 0.5 * scene.layout.pitch_mm,
        );
        let reach = scene.layout.ring_diameter_mm / 2.0;
        let opts = RenderOptions {
            plain_keys: vec![(1, 0)],
            stray_lines_mm: vec![(
                (centre.0 - reach, centre.1 - 0.3 * reach),
                (centre.0 + reach, centre.1 + 0.3 * reach),
            )],
            seed: 13,
            ..RenderOptions::default()
        };
        let (after, before) = render(&scene, &opts);
        assert!(matches!(
            detect(&after, Some(&before), &scene.layout),
            Err(PatternDetectError::KeyRingsNotFound { .. })
        ));
    }

    #[test]
    fn says_so_when_too_few_rings_show() {
        // A close-up straight down over rings (-1..=2, 0..=2): 4 x 3 in view.
        let layout = PatternLayout::for_area(300.0, 300.0).unwrap();
        let pitch = layout.pitch_mm;
        let mut scene = Scene {
            layout,
            lens: LensModel::Pinhole(PinholeLens {
                focal_px: [6400.0, 6400.0],
                center_px: [400.0, 300.0],
                distortion: [0.0; 5],
            }),
            pose: look_at((0.0, 0.0), 400.0, 0.0, 0.0, true),
            origin_mm: (50.0, 50.0),
            size_px: (800, 600),
        };
        let middle = gap_mm(&scene, (0, 0));
        scene.pose = look_at((middle.0, middle.1 + 0.5 * pitch), 400.0, 0.0, 0.0, true);
        let (after, before) = render(&scene, &RenderOptions::default());
        assert_eq!(visible(&scene, None).len(), 12);
        assert_eq!(
            detect(&after, Some(&before), &scene.layout),
            Err(PatternDetectError::TooFewRings { found: 12 })
        );
    }

    #[test]
    fn fewer_rings_than_the_fit_needs_are_too_few() {
        // A close-up straight down that shows between 20 and 29 rings: more
        // than the old floor, fewer than a camera is fitted from.
        let layout = PatternLayout::for_area(300.0, 300.0).unwrap();
        let mut scene = Scene {
            layout,
            lens: LensModel::Pinhole(PinholeLens {
                focal_px: [4200.0, 4200.0],
                center_px: [400.0, 290.0],
                distortion: [0.0; 5],
            }),
            pose: look_at((0.0, 0.0), 400.0, 0.0, 0.0, true),
            origin_mm: (50.0, 50.0),
            size_px: (800, 580),
        };
        let middle = gap_mm(&scene, (0, 0));
        scene.pose = look_at(middle, 400.0, 0.0, 0.0, true);
        let (after, before) = render(&scene, &RenderOptions::default());
        let shown = visible(&scene, None).len();
        assert!((20..30).contains(&shown), "{shown} rings in view");
        assert_eq!(
            detect(&after, Some(&before), &scene.layout),
            Err(PatternDetectError::TooFewRings { found: shown })
        );
    }

    #[test]
    fn messages_tell_the_user_what_to_do() {
        assert_eq!(
            PatternDetectError::TooFewRings { found: 12 }.to_string(),
            "Beam Bench found only 12 rings in the camera picture. Check that the whole grid is evenly lit and the rings have light, intact centers. Take another photo."
        );
        assert_eq!(
            PatternDetectError::KeyRingsNotFound {
                found: 100,
                centre: None
            }
            .to_string(),
            "Found 100 rings but could not determine the grid orientation. Check the lighting or mark them in the picture."
        );
    }
}
