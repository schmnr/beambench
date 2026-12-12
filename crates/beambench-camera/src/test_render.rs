//! Synthetic camera pictures of a burned ring pattern, for tests.
//!
//! Pixel centres sit at integer coordinates, the same convention as
//! `project_bed_point`, so a ring's true centre is its projected bed position.

use std::collections::HashSet;
use std::f64::consts::TAU;

use beambench_common::camera::{CameraPose, LensModel, bed_point_from_pixel};
use image::{GrayImage, Luma};

use crate::pattern::PatternLayout;

/// Width of one burned line.
const LINE_WIDTH_MM: f64 = 0.3;
/// Brightness of the bare board under full light, 0 to 1.
const BOARD_ALBEDO: f64 = 0.8;
/// Brightness of a cover laid over part of the board.
const COVER_ALBEDO: f64 = 0.12;
/// Sub-samples per pixel side near a burned line.
const SUPERSAMPLE: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct RenderOptions {
    /// Lens blur as a Gaussian sigma in pixels; 0 for none.
    pub blur_sigma_px: f64,
    /// Sensor noise as a Gaussian sigma in grey levels (0 to 255).
    pub noise_sigma: f64,
    /// How much darker the dimmest part of the picture is than the brightest, 0 to 1.
    pub uneven_light: f64,
    /// Wood-grain stripe contrast as a fraction of the board's brightness.
    pub grain: f64,
    /// Fraction of the light a burned line absorbs.
    pub ring_darkness: f64,
    /// Bed rectangle in mm (min corner, max corner) hidden under a dark flat cover.
    pub covered_mm: Option<((f64, f64), (f64, f64))>,
    /// Key rings drawn without their inner ring.
    pub plain_keys: Vec<(i32, i32)>,
    /// Extra burned line segments in bed mm (stray marks).
    pub stray_lines_mm: Vec<((f64, f64), (f64, f64))>,
    /// Seed for the sensor noise.
    pub seed: u64,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            blur_sigma_px: 1.0,
            noise_sigma: 2.0,
            uneven_light: 0.0,
            grain: 0.1,
            ring_darkness: 0.6,
            covered_mm: None,
            plain_keys: Vec::new(),
            stray_lines_mm: Vec::new(),
            seed: 1,
        }
    }
}

/// Ring lines of a layout, measured in the layout's own mm.
struct RingLines {
    middle: (f64, f64),
    pitch: f64,
    half_counts: (i32, i32),
    radius: f64,
    inner_radius: f64,
    keys: HashSet<(i32, i32)>,
    /// Stray segments in layout mm.
    strays: Vec<((f64, f64), (f64, f64))>,
}

impl RingLines {
    fn new(layout: &PatternLayout, origin_mm: (f64, f64), opts: &RenderOptions) -> Self {
        let local = |p: (f64, f64)| (p.0 - origin_mm.0, p.1 - origin_mm.1);
        let rings = layout.rings();
        let middle = rings
            .iter()
            .find(|ring| ring.index == (0, 0))
            .map_or((0.0, 0.0), |ring| ring.center_mm);
        Self {
            middle,
            pitch: layout.pitch_mm,
            half_counts: ((layout.cols / 2) as i32, (layout.rows / 2) as i32),
            radius: layout.ring_diameter_mm / 2.0,
            inner_radius: layout.key_inner_diameter_mm / 2.0,
            keys: rings
                .iter()
                .filter(|ring| ring.key && !opts.plain_keys.contains(&ring.index))
                .map(|ring| ring.index)
                .collect(),
            strays: opts
                .stray_lines_mm
                .iter()
                .map(|&(a, b)| (local(a), local(b)))
                .collect(),
        }
    }

    /// Distance from `q` (layout mm) to the centre line of the nearest burned circle.
    fn distance(&self, q: (f64, f64)) -> f64 {
        let nearest = |offset: f64, half: i32| {
            ((offset / self.pitch).round() as i64).clamp(-(half as i64), half as i64) as i32
        };
        let i = nearest(q.0 - self.middle.0, self.half_counts.0);
        let j = nearest(q.1 - self.middle.1, self.half_counts.1);
        let centre = (
            self.middle.0 + i as f64 * self.pitch,
            self.middle.1 + j as f64 * self.pitch,
        );
        let r = (q.0 - centre.0).hypot(q.1 - centre.1);
        let mut d = (r - self.radius).abs();
        if self.keys.contains(&(i, j)) {
            d = d.min((r - self.inner_radius).abs());
        }
        for &(a, b) in &self.strays {
            d = d.min(segment_distance(q, a, b));
        }
        d
    }
}

fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Lattice spacing, in pixels, of the exact pixel-to-bed mapping. Corners in
/// between are interpolated; over 4 px the mapping is flat to well under
/// 0.01 px for the test lenses.
const LATTICE_STEP: usize = 4;

/// Bed points of pixel corners: corner (x, y) is pixel position (x - 0.5, y - 0.5).
struct CornerLattice {
    nodes: Vec<Option<(f64, f64)>>,
    cols: usize,
}

impl CornerLattice {
    fn new(lens: &LensModel, pose: &CameraPose, size: (usize, usize)) -> Self {
        let cols = size.0 / LATTICE_STEP + 2;
        let rows = size.1 / LATTICE_STEP + 2;
        let mut nodes = Vec::with_capacity(cols * rows);
        for row in 0..rows {
            for col in 0..cols {
                let pixel = (
                    (col * LATTICE_STEP) as f64 - 0.5,
                    (row * LATTICE_STEP) as f64 - 0.5,
                );
                nodes.push(bed_point_from_pixel(lens, pose, pixel));
            }
        }
        Self { nodes, cols }
    }

    fn corner(&self, x: usize, y: usize) -> Option<(f64, f64)> {
        let (col, row) = (x / LATTICE_STEP, y / LATTICE_STEP);
        let a = (x % LATTICE_STEP) as f64 / LATTICE_STEP as f64;
        let b = (y % LATTICE_STEP) as f64 / LATTICE_STEP as f64;
        let node = |c: usize, r: usize| self.nodes[r * self.cols + c];
        let (p00, p10) = (node(col, row)?, node(col + 1, row)?);
        let (p01, p11) = (node(col, row + 1)?, node(col + 1, row + 1)?);
        let upper = (p00.0 + (p10.0 - p00.0) * a, p00.1 + (p10.1 - p00.1) * a);
        let lower = (p01.0 + (p11.0 - p01.0) * a, p01.1 + (p11.1 - p01.1) * a);
        Some((
            upper.0 + (lower.0 - upper.0) * b,
            upper.1 + (lower.1 - upper.1) * b,
        ))
    }
}

/// Wood-grain stripes running along x, between -1 and 1.
fn grain(bed: (f64, f64)) -> f64 {
    let (x, y) = bed;
    let wobble = 1.8 * (x / 41.0).sin() + 0.6 * (x / 9.0 + 1.3).sin();
    0.65 * ((y + wobble) * TAU / 4.7).sin()
        + 0.35 * ((1.1 * y + 0.5 * wobble) * TAU / 1.3 + 0.4).sin()
}

/// Smooth light falloff away from a bright spot left of and above the centre.
fn light(x: usize, y: usize, size: (usize, usize), strength: f64) -> f64 {
    let nx = x as f64 / size.0 as f64 - 0.3;
    let ny = y as f64 / size.1 as f64 - 0.25;
    1.0 - strength * (nx * nx + ny * ny) / (0.7 * 0.7 + 0.75 * 0.75)
}

fn inside(rect: ((f64, f64), (f64, f64)), p: (f64, f64)) -> bool {
    let ((x0, y0), (x1, y1)) = rect;
    p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1
}

/// Render the board with the pattern burned in (`after`) and the same board
/// before burning (`before`). `origin_mm` is the pattern's top-left corner in
/// bed mm; a ring sits at `origin_mm + center_mm`. Pixels whose ray misses the
/// bed stay black.
pub fn render_pattern(
    layout: &PatternLayout,
    lens: &LensModel,
    pose: &CameraPose,
    origin_mm: (f64, f64),
    size_px: (u32, u32),
    opts: &RenderOptions,
) -> (GrayImage, GrayImage) {
    let (w, h) = (size_px.0 as usize, size_px.1 as usize);
    let lines = RingLines::new(layout, origin_mm, opts);
    let half_line = LINE_WIDTH_MM / 2.0;
    let lattice = CornerLattice::new(lens, pose, (w, h));
    let corner_row =
        |y: usize| -> Vec<Option<(f64, f64)>> { (0..=w).map(|x| lattice.corner(x, y)).collect() };
    let mut before = vec![0f32; w * h];
    let mut after = vec![0f32; w * h];
    let mut top = corner_row(0);
    for y in 0..h {
        let bottom = corner_row(y + 1);
        for x in 0..w {
            let (Some(c00), Some(c10), Some(c01), Some(c11)) =
                (top[x], top[x + 1], bottom[x], bottom[x + 1])
            else {
                continue;
            };
            let at = |a: f64, b: f64| {
                let lerp =
                    |p: (f64, f64), q: (f64, f64)| (p.0 + (q.0 - p.0) * a, p.1 + (q.1 - p.1) * a);
                let (upper, lower) = (lerp(c00, c10), lerp(c01, c11));
                (
                    upper.0 + (lower.0 - upper.0) * b,
                    upper.1 + (lower.1 - upper.1) * b,
                )
            };
            let centre = at(0.5, 0.5);
            let lit = 255.0 * light(x, y, (w, h), opts.uneven_light);
            if opts.covered_mm.is_some_and(|rect| inside(rect, centre)) {
                let value = (lit * COVER_ALBEDO) as f32;
                before[y * w + x] = value;
                after[y * w + x] = value;
                continue;
            }
            let base = lit * BOARD_ALBEDO * (1.0 + opts.grain * grain(centre)).max(0.0);
            let local = |p: (f64, f64)| (p.0 - origin_mm.0, p.1 - origin_mm.1);
            let span = (c00.0 - c11.0)
                .hypot(c00.1 - c11.1)
                .max((c10.0 - c01.0).hypot(c10.1 - c01.1));
            let coverage = if lines.distance(local(centre)) > half_line + span {
                0.0
            } else {
                let mut hits = 0usize;
                for sy in 0..SUPERSAMPLE {
                    for sx in 0..SUPERSAMPLE {
                        let a = (sx as f64 + 0.5) / SUPERSAMPLE as f64;
                        let b = (sy as f64 + 0.5) / SUPERSAMPLE as f64;
                        if lines.distance(local(at(a, b))) <= half_line {
                            hits += 1;
                        }
                    }
                }
                hits as f64 / (SUPERSAMPLE * SUPERSAMPLE) as f64
            };
            before[y * w + x] = base as f32;
            after[y * w + x] = (base * (1.0 - opts.ring_darkness * coverage)) as f32;
        }
        top = bottom;
    }
    gaussian_blur(&mut before, w, h, opts.blur_sigma_px);
    gaussian_blur(&mut after, w, h, opts.blur_sigma_px);
    let mut rng = Rng::new(opts.seed);
    (
        to_gray(&after, w, h, opts.noise_sigma, &mut rng),
        to_gray(&before, w, h, opts.noise_sigma, &mut rng),
    )
}

fn to_gray(values: &[f32], w: usize, h: usize, noise_sigma: f64, rng: &mut Rng) -> GrayImage {
    let mut image = GrayImage::new(w as u32, h as u32);
    for (pixel, &value) in image.pixels_mut().zip(values) {
        let noisy = value as f64 + noise_sigma * rng.gaussian();
        *pixel = Luma([noisy.round().clamp(0.0, 255.0) as u8]);
    }
    image
}

/// Separable Gaussian blur with edge pixels repeated.
fn gaussian_blur(values: &mut [f32], w: usize, h: usize, sigma: f64) {
    if sigma <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let radius = (3.0 * sigma).ceil() as isize;
    let mut kernel: Vec<f32> = (-radius..=radius)
        .map(|k| (-(k * k) as f64 / (2.0 * sigma * sigma)).exp() as f32)
        .collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= total);
    let clamp = |v: isize, len: usize| v.clamp(0, len as isize - 1) as usize;
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        let row = &values[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
        for (k, &weight) in kernel.iter().enumerate() {
            let shift = k as isize - radius;
            for (x, o) in out.iter_mut().enumerate() {
                *o += weight * row[clamp(x as isize + shift, w)];
            }
        }
    }
    values.iter_mut().for_each(|v| *v = 0.0);
    for y in 0..h {
        for (k, weight) in kernel.iter().enumerate() {
            let source = clamp(y as isize + k as isize - radius, h);
            let (src, dst) = (
                &tmp[source * w..(source + 1) * w],
                &mut values[y * w..(y + 1) * w],
            );
            for (d, s) in dst.iter_mut().zip(src) {
                *d += weight * s;
            }
        }
    }
}

/// Small deterministic xorshift generator for the sensor noise.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in (0, 1).
    fn unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn gaussian(&mut self) -> f64 {
        (-2.0 * self.unit().ln()).sqrt() * (TAU * self.unit()).cos()
    }
}
