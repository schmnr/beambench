//! A galvo laser's lens correction, worked out from its correction table and the
//! scanner settings of one laser source, without the controller library.
//!
//! A requested position in millimetres becomes the two numbers the controller
//! steers its mirrors by. The table holds a smooth correction (a quadratic
//! term per axis, a shear, a trapezoid term per side, a scale per axis and a
//! cubic cross term) and one or more tables of measured positions on a square
//! lattice. Between lattice lines the measured position is interpolated along
//! the edges of the cell and found where two lines through those edge points
//! cross, which puts a kink on every lattice line.
//!
//! The steps are done in single or double precision exactly as the laser's
//! software does them, so the numbers agree with it to the count. Branches of
//! that software this does not reproduce are refused by name.

use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 7] = b"BSLCLDT";
/// Tables with this version byte use the older formula without the quadratic
/// term, and a slightly different rule for tiny residuals.
const OLD_VERSION: u8 = b'P';
/// The laser's software refuses tables with this version byte.
const REFUSED_VERSION: u8 = b'3';
const EQUAL_SCALE_FLAG: usize = 4096;
const TABLE_COUNT: usize = 60000;
const TABLES: usize = 64000;
/// Larger lattices than this are not a lens table's.
const MAX_LATTICE: usize = 129;
/// A Gweike G3's table has one lattice. More than this many is not a lens table.
const MAX_LATTICES: usize = 16;
/// Controller coordinates are sent as three bytes.
const MAX_RESOLUTION: u32 = (1 << 24) - 1;
/// Half a count less one step of single precision: whole counts are found by
/// adding this with the value's sign and cutting off the fraction.
const HALF: f32 = 0.49999997;

/// The parts of a correction table the correction uses.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CorrectionTable {
    old_version: bool,
    swap: bool,
    invert_x: bool,
    invert_y: bool,
    equal_scale: bool,
    quad_x: f64,
    quad_y: f64,
    trapezoid_x_negative_reference: f64,
    trapezoid_x_positive_reference: f64,
    trapezoid_y_positive_reference: f64,
    trapezoid_y_negative_reference: f64,
    scale_x: f64,
    scale_y: f64,
    trapezoid_x_negative: f64,
    trapezoid_x_positive: f64,
    trapezoid_y_positive: f64,
    trapezoid_y_negative: f64,
    shear: f64,
    cubic_x: f64,
    cubic_y: f64,
    lattices: Vec<Lattice>,
}

/// Measured positions on a square lattice: for every point the ideal x and y
/// and the measured x and y, row by row from the top left.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
struct Lattice {
    n: usize,
    points: Vec<[f32; 4]>,
}

fn f64_at(bytes: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("8 bytes"))
}

fn i32_at(bytes: &[u8], offset: usize) -> Option<i32> {
    Some(i32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn f32_at(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes"))
}

/// A local check of the owner's table. No mirror settings are inferred or installed.
#[derive(Debug, Serialize)]
pub struct LensInspection {
    pub field_mm: f64,
    pub grids: Vec<usize>,
    pub deviations: Vec<GridDeviation>,
}

/// In table coordinates only. The coarse and fine grids are independent
/// observations, not corrections to add together or send to the mirrors.
#[derive(Debug, Serialize)]
pub struct GridDeviation {
    pub rms_mm: f64,
    pub peak_mm: f64,
    pub peak_xy_mm: [f64; 2],
    pub peak_delta_mm: [f64; 2],
    /// Maximum measured displacement in each tile, row-major. Bound the
    /// preview size without discarding outliers between sample points.
    pub tiles_mm: Vec<f64>,
}

impl Lattice {
    fn deviation(&self) -> GridDeviation {
        let side = self.n.min(9);
        let mut tiles = vec![0_f64; side * side];
        let mut peak = -1.;
        let mut peak_xy = [0.; 2];
        let mut peak_delta = [0.; 2];
        let mut sum = 0.;
        for (index, point) in self.points.iter().enumerate() {
            let [x, y, measured_x, measured_y] = point.map(f64::from);
            let delta = [measured_x - x, measured_y - y];
            let distance = delta[0].hypot(delta[1]);
            // Bin by each node's centre in the ordered grid, keeping opposite
            // edges symmetric. valid() enforces X increasing and Y decreasing.
            let tile_index = |i: usize| (2 * i + 1) * side / (2 * self.n);
            let row = tile_index(index / self.n);
            let col = tile_index(index % self.n);
            let tile = &mut tiles[row * side + col];
            *tile = tile.max(distance);
            sum += distance * distance;
            if distance > peak {
                peak = distance;
                peak_xy = [x, y];
                peak_delta = delta;
            }
        }
        GridDeviation {
            rms_mm: (sum / self.points.len() as f64).sqrt(),
            peak_mm: peak,
            peak_xy_mm: peak_xy,
            peak_delta_mm: peak_delta,
            tiles_mm: tiles,
        }
    }
}

pub fn inspect_e3_lens(bytes: &[u8], field_mm: u16) -> Result<LensInspection, &'static str> {
    if !matches!(field_mm, 70 | 150) || bytes.len() > 2 * 1024 * 1024 {
        return Err("invalid_lens");
    }
    let table = CorrectionTable::parse(bytes).map_err(|_| "invalid_lens")?;
    let size = f64_at(bytes, 10);
    let field = f64_at(bytes, 18);
    if !size.is_finite()
        || !field.is_finite()
        || size < field
        || table.equal_scale
        || !table.coefficients().into_iter().all(f64::is_finite)
        || table.lattices.iter().any(|g| g.n < 2 || !g.valid())
    {
        return Err("invalid_lens");
    }
    if (field - f64::from(field_mm)).abs() > 0.01 {
        return Err("wrong_field");
    }
    // The coarse 3 by 3 grid precedes the optional fine grids.
    let mut measurements = Vec::new();
    let coarse = Lattice {
        n: 3,
        points: (0..9)
            .map(|k| {
                let at = 256 + k * 16;
                [0, 4, 8, 12].map(|o| f32_at(bytes, at + o))
            })
            .collect(),
    };
    if coarse.points.iter().flatten().any(|v| *v != 0.) {
        if !coarse.valid() {
            return Err("invalid_lens");
        }
        measurements.push(&coarse);
    }
    measurements.extend(&table.lattices);
    if measurements.is_empty() {
        return Err("invalid_lens");
    }
    Ok(LensInspection {
        field_mm: field,
        grids: measurements.iter().map(|g| g.n).collect(),
        deviations: measurements.iter().map(|g| g.deviation()).collect(),
    })
}

impl CorrectionTable {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        // A table with no measured positions may end after their count.
        if bytes.len() < TABLE_COUNT + 4 || !bytes.starts_with(MAGIC) {
            return Err("The lens correction file is not one Beam Bench can read.".into());
        }
        if bytes[7] == REFUSED_VERSION {
            return Err(
                "The lens correction file is of a version the laser's software refuses.".into(),
            );
        }
        let count = i32_at(bytes, TABLE_COUNT).unwrap_or(-1);
        let count = usize::try_from(count)
            .ok()
            .filter(|count| *count <= MAX_LATTICES)
            .ok_or_else(|| "The lens correction file is damaged.".to_owned())?;
        let mut lattices = Vec::new();
        let mut at = TABLES;
        for _ in 0..count {
            let damaged = || "The lens correction file is damaged.".to_owned();
            let n = i32_at(bytes, at).ok_or_else(damaged)?;
            let n = usize::try_from(n)
                .ok()
                .filter(|n| *n <= MAX_LATTICE)
                .ok_or_else(damaged)?;
            at += 8;
            let end = at + n * n * 16;
            if end > bytes.len() {
                return Err(damaged());
            }
            let points = (0..n * n)
                .map(|k| {
                    let row = at + k * 16;
                    [0, 4, 8, 12].map(|o| f32_at(bytes, row + o))
                })
                .collect();
            lattices.push(Lattice { n, points });
            at = end;
        }
        Ok(Self {
            old_version: bytes[7] == OLD_VERSION,
            swap: bytes[43] != 0,
            invert_x: bytes[47] != 0,
            invert_y: bytes[51] != 0,
            // Anything but off is refused: only off was checked against the laser.
            equal_scale: i32_at(bytes, EQUAL_SCALE_FLAG) != Some(0),
            quad_x: f64_at(bytes, 408),
            quad_y: f64_at(bytes, 448),
            trapezoid_x_negative_reference: f64_at(bytes, 480),
            trapezoid_x_positive_reference: f64_at(bytes, 488),
            trapezoid_y_positive_reference: f64_at(bytes, 496),
            trapezoid_y_negative_reference: f64_at(bytes, 504),
            scale_x: f64_at(bytes, 544),
            scale_y: f64_at(bytes, 568),
            trapezoid_x_negative: f64_at(bytes, 576),
            trapezoid_x_positive: f64_at(bytes, 584),
            trapezoid_y_positive: f64_at(bytes, 592),
            trapezoid_y_negative: f64_at(bytes, 600),
            shear: f64_at(bytes, 608),
            cubic_x: f64_at(bytes, 648),
            cubic_y: f64_at(bytes, 656),
            lattices,
        })
    }

    fn coefficients(&self) -> [f64; 15] {
        [
            self.quad_x,
            self.quad_y,
            self.trapezoid_x_negative_reference,
            self.trapezoid_x_positive_reference,
            self.trapezoid_y_positive_reference,
            self.trapezoid_y_negative_reference,
            self.scale_x,
            self.scale_y,
            self.trapezoid_x_negative,
            self.trapezoid_x_positive,
            self.trapezoid_y_positive,
            self.trapezoid_y_negative,
            self.shear,
            self.cubic_x,
            self.cubic_y,
        ]
    }

    /// Undo or apply the table's own axis flags on a requested point.
    fn flagged(&self, x: f32, y: f32) -> (f32, f32) {
        let (mut x, mut y) = (x, y);
        if self.swap {
            if self.invert_x {
                y = -y;
            }
            if self.invert_y {
                x = -x;
            }
        } else {
            if self.invert_x {
                x = -x;
            }
            if self.invert_y {
                y = -y;
            }
        }
        (x, y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub x: f64,
    pub y: f64,
}

/// The scanner settings of one laser source, as its settings file names them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalvoSettings {
    #[serde(rename = "galvoSize")]
    pub galvo_size: f64,
    #[serde(rename = "workSize")]
    pub work_size: Pair,
    #[serde(rename = "nResolution")]
    pub resolution: u32,
    pub offset: Pair,
    #[serde(rename = "rotateAngle")]
    pub rotate_angle: f64,
    #[serde(rename = "rotateCenter")]
    pub rotate_center: Pair,
    #[serde(rename = "bUseCorFile")]
    pub use_correction_file: bool,
    #[serde(rename = "corType")]
    pub correction_type: i64,
}

/// One source's correction, ready to turn positions into controller counts.
#[derive(Debug, Clone)]
pub struct LensModel {
    table: CorrectionTable,
    resolution: u32,
    center: f64,
    counts_per_mm: f64,
    offset: Pair,
    angle: f32,
    rotate_center: Pair,
}

impl LensModel {
    pub fn new(table: &CorrectionTable, settings: &GalvoSettings) -> Result<Self, String> {
        let not_yet = |what: &str| {
            Err(format!(
                "Beam Bench cannot work out this laser's lens correction yet: {what}."
            ))
        };
        if !settings.use_correction_file {
            return not_yet("it does not use a correction file");
        }
        // The kinds checked against the laser's own software.
        if ![0, 3, 255].contains(&settings.correction_type) {
            return not_yet(&format!("correction type {}", settings.correction_type));
        }
        if table.equal_scale {
            return not_yet("the correction file uses equal scaling");
        }
        let finite = [
            settings.galvo_size,
            settings.work_size.x,
            settings.work_size.y,
            settings.offset.x,
            settings.offset.y,
            settings.rotate_angle,
            settings.rotate_center.x,
            settings.rotate_center.y,
        ]
        .into_iter()
        .chain(table.coefficients())
        .all(f64::is_finite);
        let references = [
            table.trapezoid_x_negative_reference,
            table.trapezoid_x_positive_reference,
            table.trapezoid_y_positive_reference,
            table.trapezoid_y_negative_reference,
        ];
        if !finite
            || settings.galvo_size <= 0.0
            || settings.work_size.x <= 0.0
            || settings.work_size.y <= 0.0
            || !(1..=MAX_RESOLUTION).contains(&settings.resolution)
            || references.contains(&0.0)
            || table.lattices.iter().any(|grid| !grid.valid())
        {
            return not_yet("its settings are out of range");
        }
        Ok(Self {
            table: table.clone(),
            resolution: settings.resolution,
            // Half the range, rounded up, as the laser's software does it.
            center: f64::from(settings.resolution.div_ceil(2)),
            counts_per_mm: f64::from(settings.resolution) / settings.galvo_size,
            offset: settings.offset,
            angle: settings.rotate_angle as f32,
            rotate_center: settings.rotate_center,
        })
    }

    /// Sample a full table even when the active working area is smaller.
    /// Align with the finest regular lattice and retain at least 64 cells.
    pub fn sample(
        &self,
        setup: &super::calibration::CorrectionSetup,
    ) -> Result<super::lens_map::LensMap, String> {
        let finest = self
            .table
            .lattices
            .iter()
            .map(|l| l.n.saturating_sub(1))
            .max()
            .unwrap_or(1)
            .max(1);
        let cells = super::lens_map::CELLS.div_ceil(finest) * finest;
        let mut complete = true;
        let mut map = super::lens_map::LensMap::sample_cells(
            setup.grid_sha256.clone(),
            setup.scanner,
            setup.table_work_area_mm,
            cells,
            |x, y| {
                self.counts(x, y).unwrap_or_else(|| {
                    complete = false;
                    (0, 0)
                })
            },
        );
        if !complete {
            return Err("Beam Bench cannot work out this laser's lens correction yet: its table gives no position for part of the field.".into());
        }
        // Only cropped fields require a new version to distinguish older maps
        // whose lattice spacing was calculated from the active area.
        if setup.work_area_mm < setup.table_work_area_mm {
            map.version = 2;
        }
        Ok(map)
    }

    /// The controller counts for a requested position, or `None` where the
    /// table gives no position at all.
    pub fn counts(&self, x_mm: f64, y_mm: f64) -> Option<(u32, u32)> {
        let (x, y) = self.placed(x_mm, y_mm);
        let (x, y) = self.table.flagged(x as f32, y as f32);
        let (x, y) = self.corrected(x, y);
        (x.is_finite() && y.is_finite()).then(|| (self.whole(x), self.whole(y)))
    }

    /// The offset, then the rotation about its centre.
    fn placed(&self, x: f64, y: f64) -> (f64, f64) {
        let (mut x, mut y) = (x + self.offset.x, y + self.offset.y);
        if f64::from(self.angle.abs()) > 0.0001 {
            let radians = (f64::from(self.angle) * std::f64::consts::PI / 180.0) as f32;
            let sin = f64::from(f64::from(radians).sin() as f32);
            let cos = f64::from(f64::from(radians).cos() as f32);
            let (cx, cy) = (self.rotate_center.x, self.rotate_center.y);
            let (dx, dy) = (x - cx, y - cy);
            x = dx * cos + sin * -dy + cx;
            y = dx * sin + cos * dy + cy;
        }
        (x, y)
    }

    fn corrected(&self, x: f32, y: f32) -> (f32, f32) {
        let t = &self.table;
        let k = self.counts_per_mm;
        let (x8, y8) = (f64::from(x), f64::from(y));
        let (xq, yq) = if t.old_version {
            (x, y)
        } else {
            (
                (t.quad_x * x8 * x8 + x8) as f32,
                (t.quad_y * y8 * y8 + y8) as f32,
            )
        };
        let (xq, yq) = (f64::from(xq), f64::from(yq));
        let xs = (xq - t.shear * yq) as f32;
        let xs8 = f64::from(xs);
        let xt = if xs < 0.0 {
            (t.trapezoid_x_negative * yq * xs8 / t.trapezoid_x_negative_reference + xs8) as f32
        } else if xs > 0.0 {
            (xs8 - t.trapezoid_x_positive * yq * xs8 / t.trapezoid_x_positive_reference) as f32
        } else {
            xs
        };
        let yt = if yq < 0.0 {
            (xs8 * t.trapezoid_y_negative * yq / t.trapezoid_y_negative_reference + yq) as f32
        } else if yq > 0.0 {
            (yq - xs8 * t.trapezoid_y_positive * yq / t.trapezoid_y_positive_reference) as f32
        } else {
            yq as f32
        };
        let sx = f64::from((f64::from(xt) * t.scale_x) as f32);
        let sy = f64::from((f64::from(yt) * t.scale_y) as f32);
        let mut out_x = (sx * k + t.cubic_x * sy * sy * sx) as f32;
        let mut out_y = (sy * k + t.cubic_y * sx * sx * sy) as f32;

        // The measured lattices are looked up at the requested point.
        let (px, py) = t.flagged(x, y);
        let (mut dx, mut dy) = (0f32, 0f32);
        for lattice in &t.lattices {
            let (ddx, ddy) = lattice.residual(px, py);
            dx += ddx;
            dy += ddy;
        }
        let (scale_x, scale_y) = if t.swap {
            if t.invert_y {
                dx = -dx;
            }
            if t.invert_x {
                dy = -dy;
            }
            (t.scale_y, t.scale_x)
        } else {
            if t.invert_x {
                dx = -dx;
            }
            if t.invert_y {
                dy = -dy;
            }
            (t.scale_x, t.scale_y)
        };
        for (out, d, scale) in [(&mut out_x, dx, scale_x), (&mut out_y, dy, scale_y)] {
            let (o, d8) = (f64::from(*out), f64::from(d));
            if !t.old_version {
                if d8.abs() > 0.001 {
                    *out = (o - d8 * k * scale) as f32;
                } else {
                    // Tiny residuals get a quarter, as the laser's software does.
                    *out = (o + scale * (d8 * k) * -0.25) as f32;
                }
            } else if d8.abs() >= 0.001 {
                *out = (o - d8 * k * scale) as f32;
            }
        }
        let top = f64::from(self.resolution);
        let finish = |v: f32| {
            let v = (f64::from(v) + self.center) as f32;
            if v < 0.0 {
                0.0
            } else if f64::from(v) > top {
                top as f32
            } else {
                v
            }
        };
        (finish(out_x), finish(out_y))
    }

    /// Whole counts, rounded half away from zero, inside the controller's range.
    fn whole(&self, v: f32) -> u32 {
        let rounded = (v + HALF.copysign(v)).trunc();
        if rounded <= 0.0 {
            0
        } else {
            (rounded as u32).min(self.resolution)
        }
    }
}

/// A line a·x + b·y + c = 0 through two points.
fn line(p: (f32, f32), q: (f32, f32)) -> (f32, f32, f32) {
    (p.1 - q.1, q.0 - p.0, p.0 * q.1 - p.1 * q.0)
}

/// Where two lines cross.
fn cross(l: (f32, f32, f32), m: (f32, f32, f32)) -> (f32, f32) {
    let (a1, b1, c1) = (f64::from(l.0), f64::from(l.1), f64::from(l.2));
    let (a2, b2, c2) = (f64::from(m.0), f64::from(m.1), f64::from(m.2));
    let den = a1 * b2 - a2 * b1;
    (
        ((b1 * c2 - b2 * c1) / den) as f32,
        ((c1 * a2 - c2 * a1) / den) as f32,
    )
}

impl Lattice {
    // The lookup walks left to right and top to bottom. Validate ideal
    // coordinates before using them for clamp bounds and edge lengths.
    fn valid(&self) -> bool {
        let n = self.n;
        self.points.iter().enumerate().all(|(i, point)| {
            point.iter().all(|v| v.is_finite())
                && (i % n == 0 || self.points[i - 1][0] < point[0])
                && (i < n || self.points[i - n][1] > point[1])
        })
    }

    /// Measured minus ideal, bounded by this lattice even on a cropped field.
    fn residual(&self, x: f32, y: f32) -> (f32, f32) {
        let n = self.n;
        if n < 2 {
            return (0.0, 0.0);
        }
        let px = x.clamp(self.points[0][0], self.points[n - 1][0]);
        let py = y.clamp(self.points[(n - 1) * n][1], self.points[0][1]);
        let along =
            |start: f32, end: f32, part: f32, cell: f32| (end - start) * part / cell + start;
        for i in 1..n {
            for j in 1..n {
                let a = self.points[(i - 1) * n + j - 1];
                let b = self.points[(i - 1) * n + j];
                let c = self.points[i * n + j - 1];
                let d = self.points[i * n + j];
                if !(px >= a[0] && d[0] >= px && a[1] >= py && py >= d[1]) {
                    continue;
                }
                let x_top = (px - a[0]).abs();
                let x_bottom = (px - c[0]).abs();
                let y_left = (py - a[1]).abs();
                let y_right = (py - b[1]).abs();
                let top = (
                    along(a[2], b[2], x_top, (b[0] - a[0]).abs()),
                    along(a[3], b[3], x_top, (b[0] - a[0]).abs()),
                );
                let bottom = (
                    along(c[2], d[2], x_bottom, (d[0] - c[0]).abs()),
                    along(c[3], d[3], x_bottom, (d[0] - c[0]).abs()),
                );
                let left = (
                    along(a[2], c[2], y_left, (c[1] - a[1]).abs()),
                    along(a[3], c[3], y_left, (c[1] - a[1]).abs()),
                );
                let right = (
                    along(b[2], d[2], y_right, (d[1] - b[1]).abs()),
                    along(b[3], d[3], y_right, (d[1] - b[1]).abs()),
                );
                let (cx, cy) = cross(line(top, bottom), line(left, right));
                let t = top.0 - px;
                let run = bottom.0 - top.0;
                let dx = if run != 0.0 {
                    t + (cx - top.0) * ((bottom.0 - px) - t) / run
                } else {
                    t
                };
                let rise = bottom.1 - top.1;
                let dy = if rise != 0.0 {
                    let t = top.1 - a[1];
                    ((bottom.1 - c[1]) - t) * (cy - top.1) / rise + t
                } else {
                    left.1 - py
                };
                return (dx, dy);
            }
        }
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up correction table: Beam Bench's own numbers, in the layout a
    /// Gweike G3's tables use.
    pub(crate) fn made_up(flags: [u8; 3], version: u8, residual: bool) -> Vec<u8> {
        let mut b = vec![0u8; 65304];
        b[..7].copy_from_slice(MAGIC);
        b[7] = version;
        b[10..18].copy_from_slice(&185.0f64.to_le_bytes());
        b[18..26].copy_from_slice(&170.0f64.to_le_bytes());
        (b[43], b[47], b[51]) = (flags[0], flags[1], flags[2]);
        for (offset, value) in [
            (408, 1.5e-5),
            (448, -2.0e-5),
            (480, 85.0),
            (488, 85.0),
            (496, 85.0),
            (504, 85.0),
            (544, 1.01),
            (568, 0.99),
            (576, 0.002),
            (584, -0.001),
            (592, 0.0015),
            (600, -0.0025),
            (608, 0.001),
            (648, 2.0e-9),
            (656, -1.0e-9),
        ] {
            b[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
        }
        b[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&1i32.to_le_bytes());
        b[TABLES..TABLES + 4].copy_from_slice(&9i32.to_le_bytes());
        b[TABLES + 4..TABLES + 8].copy_from_slice(&1i32.to_le_bytes());
        let mut at = TABLES + 8;
        for i in 0..9 {
            for j in 0..9 {
                let ix = -85.0 + j as f64 * 21.25;
                let iy = 85.0 - i as f64 * 21.25;
                let (mx, my) = if residual {
                    (
                        ix + 0.002 * iy + 0.00005 * ix * ix,
                        iy - 0.003 * ix + 0.00004 * iy * iy,
                    )
                } else {
                    (ix, iy)
                };
                for v in [ix, iy, mx, my] {
                    b[at..at + 4].copy_from_slice(&(v as f32).to_le_bytes());
                    at += 4;
                }
            }
        }
        b
    }

    #[test]
    fn e3_offline_map_includes_outliers_between_grid_samples() {
        let mut points = vec![[0.; 4]; 13 * 13];
        points[13 + 5] = [2., 3., -1., 7.];
        let d = Lattice { n: 13, points }.deviation();
        assert_eq!(d.tiles_mm.len(), 81);
        assert_eq!(d.tiles_mm[12], 5.);
        assert_eq!(d.peak_mm, 5.);
        assert_eq!(d.peak_xy_mm, [2., 3.]);
        assert_eq!(d.peak_delta_mm, [-3., 4.]);
        assert!((d.rms_mm - 5. / 13.).abs() < 1e-10);
    }

    #[test]
    fn e3_inspection_checks_the_owners_field_and_grid_before_reporting_it() {
        let mut bytes = made_up([0; 3], b'4', true);
        bytes[18..26].copy_from_slice(&150_f64.to_le_bytes());
        assert_eq!(inspect_e3_lens(&bytes, 150).unwrap().grids, [9]);
        assert_eq!(inspect_e3_lens(&bytes, 70).unwrap_err(), "wrong_field");
        assert!(inspect_e3_lens(&bytes[..300], 150).is_err());
        bytes[TABLES + 8..TABLES + 12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(inspect_e3_lens(&bytes, 150).is_err());
        bytes[TABLE_COUNT..TABLE_COUNT + 4].fill(0);
        assert!(inspect_e3_lens(&bytes, 150).is_err());
        for i in 0..9 {
            let x = (i % 3) as f32 - 1.;
            let y = 1. - (i / 3) as f32;
            for (j, v) in [x, y, x, y].into_iter().enumerate() {
                let offset = 256 + i * 16 + j * 4;
                bytes[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let lens = inspect_e3_lens(&bytes, 150).unwrap();
        assert_eq!(lens.grids, [3]);
        assert_eq!(lens.deviations[0].tiles_mm, [0.; 9]);
        assert_eq!(lens.deviations[0].rms_mm, 0.);
        let at = 256 + 8 * 16 + 8;
        bytes[at..at + 4].copy_from_slice(&1.5f32.to_le_bytes());
        bytes[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&1i32.to_le_bytes());
        bytes[TABLES + 8..TABLES + 12].copy_from_slice(&(-85f32).to_le_bytes());
        let both = inspect_e3_lens(&bytes, 150).unwrap();
        assert_eq!(both.grids, [3, 9]);
        assert_eq!(both.deviations[0].peak_mm, 0.5);
        assert!(both.deviations[1].peak_mm > 0.);
    }

    pub(crate) fn settings() -> GalvoSettings {
        GalvoSettings {
            galvo_size: 185.0,
            work_size: Pair { x: 170.0, y: 170.0 },
            resolution: 65535,
            offset: Pair { x: 0.2, y: -0.1 },
            rotate_angle: 0.0,
            rotate_center: Pair { x: 0.0, y: 0.0 },
            use_correction_file: true,
            correction_type: 0,
        }
    }

    const POINTS: [(f64, f64); 8] = [
        (0.0, 0.0),
        (10.3, -7.7),
        (21.25, 0.0),
        (21.25, 42.5),
        (40.0, 60.0),
        (-84.9, 84.9),
        (100.0, -100.0),
        (-63.75, -10.0),
    ];

    fn counts(table: &[u8], settings: &GalvoSettings) -> Vec<(u32, u32)> {
        let model = LensModel::new(&CorrectionTable::parse(table).unwrap(), settings).unwrap();
        POINTS
            .iter()
            .map(|&(x, y)| model.counts(x, y).unwrap())
            .collect()
    }

    // Expected counts were worked out separately, step by step, from the same
    // made-up table. They include points on lattice lines, in a corner and
    // outside the field.
    #[test]
    fn a_table_gives_the_expected_counts() {
        assert_eq!(
            counts(&made_up([0, 0, 1], b'4', true), &settings()),
            [
                (32840, 32803),
                (36524, 35494),
                (40437, 32781),
                (40418, 17898),
                (47098, 11770),
                (2404, 3094),
                (65535, 65535),
                (9978, 36383)
            ]
        );
    }

    #[test]
    fn the_tables_own_axis_flags_are_used() {
        assert_eq!(
            counts(&made_up([1, 1, 0], b'4', true), &settings()),
            [
                (32840, 32803),
                (36524, 35494),
                (40437, 32780),
                (40418, 17898),
                (47100, 11770),
                (2407, 3098),
                (65535, 65535),
                (9980, 36385)
            ]
        );
    }

    #[test]
    fn a_rotation_turns_about_its_centre() {
        let rotated = GalvoSettings {
            rotate_angle: 1.5,
            rotate_center: Pair { x: 5.0, y: -3.0 },
            ..settings()
        };
        assert_eq!(
            counts(&made_up([0, 0, 1], b'4', true), &rotated),
            [
                (32813, 32847),
                (36569, 35443),
                (40407, 32630),
                (39991, 17753),
                (46506, 11456),
                (1594, 3926),
                (65535, 65535),
                (10053, 37012)
            ]
        );
    }

    #[test]
    fn an_older_table_has_no_quadratic_term() {
        assert_eq!(
            counts(&made_up([0, 0, 1], OLD_VERSION, true), &settings()),
            [
                (32840, 32803),
                (36524, 35494),
                (40434, 32781),
                (40415, 17910),
                (47090, 11795),
                (2365, 3145),
                (65535, 65535),
                (9957, 36384)
            ]
        );
    }

    #[test]
    fn the_measured_positions_move_the_result() {
        let plain = counts(&made_up([0, 0, 1], b'4', false), &settings());
        assert_eq!(
            plain,
            [
                (32840, 32803),
                (36523, 35503),
                (40445, 32803),
                (40456, 17895),
                (47171, 11761),
                (2593, 2904),
                (65535, 65535),
                (10043, 36313)
            ]
        );
    }

    #[test]
    fn cropping_the_work_area_does_not_rescale_lattice_cells() {
        let table = CorrectionTable::parse(&made_up([0, 0, 1], b'4', true)).unwrap();
        let original = LensModel::new(&table, &settings()).unwrap();
        let mut cropped = settings();
        cropped.work_size = Pair { x: 110., y: 110. };
        let small = LensModel::new(&table, &cropped).unwrap();
        for y in [-34., 0., 21.24, 21.25, 21.26] {
            for x in -500..=500 {
                let x = f64::from(x) / 10.;
                assert_eq!(original.counts(x, y), small.counts(x, y));
            }
        }
    }

    #[test]
    fn invalid_ideal_lattice_edges_are_rejected_before_sampling() {
        let table = CorrectionTable::parse(&made_up([0, 0, 1], b'4', true)).unwrap();
        for (index, axis) in [(1, 0), (table.lattices[0].n, 1)] {
            let mut invalid = table.clone();
            let grid = &mut invalid.lattices[0];
            grid.points[index][axis] = grid.points[0][axis];
            assert!(LensModel::new(&invalid, &settings()).is_err());
        }
    }

    #[test]
    fn sampled_crop_matches_the_full_map_across_edges_and_after_placement() {
        use crate::bsl::{calibration::CorrectionSetup, lens_map::tests::scanner};
        let table = CorrectionTable::parse(&made_up([0, 0, 1], b'4', true)).unwrap();
        for (offset, angle) in [(0., 0.), (4.5, 0.), (-3., 17.)] {
            let sample = |size| {
                let mut config = settings();
                config.work_size = Pair { x: size, y: size };
                config.offset = Pair {
                    x: offset,
                    y: -offset,
                };
                config.rotate_angle = angle;
                let shape = CorrectionSetup {
                    scanner: super::super::calibration::ScannerSettings {
                        offset_x_mm: offset,
                        offset_y_mm: -offset,
                        rotation_deg: angle,
                        galvo_size_mm: config.galvo_size,
                        ..scanner()
                    },
                    grid_sha256: "a".repeat(64),
                    grid_bytes: 0,
                    work_area_mm: size,
                    table_galvo_size_mm: config.galvo_size,
                    table_work_area_mm: 170.,
                };
                LensModel::new(&table, &config)
                    .unwrap()
                    .sample(&shape)
                    .unwrap()
            };
            let full = sample(170.);
            let crop = sample(110.);
            assert_eq!(crop.version, 2);
            for edge in [-55.01, -55., -54.99, 54.99, 55., 55.01] {
                for other in [-55., -27., 0., 27., 55.] {
                    for (x, y) in [(edge, other), (other, edge)] {
                        assert_eq!(
                            crop.at(x, y),
                            full.at(x, y),
                            "at {x},{y} offset {offset} angle {angle}"
                        );
                    }
                }
            }
            assert!(crop.x == full.x && crop.y == full.y);
        }
    }

    #[test]
    fn a_lattice_line_puts_a_kink_in_the_correction() {
        let table = made_up([0, 0, 1], b'4', true);
        let model = LensModel::new(&CorrectionTable::parse(&table).unwrap(), &settings()).unwrap();
        let x = |mm: f64| f64::from(model.counts(mm, 30.0).unwrap().0);
        let slope = |a: f64, b: f64| (x(b) - x(a)) / (b - a);
        // On either side of the line at 21.25 mm the slope differs more than
        // it does inside one cell.
        let inside = (slope(10.0, 15.0) - slope(15.0, 20.0)).abs();
        let across = (slope(16.25, 21.25) - slope(21.25, 26.25)).abs();
        assert!(across > inside, "across {across}, inside {inside}");
    }

    #[test]
    fn branches_it_cannot_follow_are_refused_by_name() {
        let table = CorrectionTable::parse(&made_up([0, 0, 1], b'4', true)).unwrap();
        for (settings, word) in [
            (
                GalvoSettings {
                    correction_type: 2,
                    ..settings()
                },
                "type 2",
            ),
            (
                GalvoSettings {
                    correction_type: 1,
                    ..settings()
                },
                "type 1",
            ),
            (
                GalvoSettings {
                    use_correction_file: false,
                    ..settings()
                },
                "correction file",
            ),
            (
                GalvoSettings {
                    galvo_size: 0.0,
                    ..settings()
                },
                "out of range",
            ),
            (
                GalvoSettings {
                    resolution: 0,
                    ..settings()
                },
                "out of range",
            ),
            (
                GalvoSettings {
                    offset: Pair {
                        x: f64::NAN,
                        y: 0.0,
                    },
                    ..settings()
                },
                "out of range",
            ),
        ] {
            let error = LensModel::new(&table, &settings).unwrap_err();
            assert!(error.contains(word), "{error}");
        }
        let mut equal = made_up([0, 0, 1], b'4', true);
        equal[EQUAL_SCALE_FLAG..EQUAL_SCALE_FLAG + 4].copy_from_slice(&1i32.to_le_bytes());
        let error =
            LensModel::new(&CorrectionTable::parse(&equal).unwrap(), &settings()).unwrap_err();
        assert!(error.contains("equal scaling"), "{error}");
    }

    #[test]
    fn a_table_without_measured_positions_may_end_after_its_count() {
        let mut table = made_up([0, 0, 1], b'4', false);
        table[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&0i32.to_le_bytes());
        table.truncate(TABLE_COUNT + 4);
        let model = LensModel::new(&CorrectionTable::parse(&table).unwrap(), &settings()).unwrap();
        assert_eq!(model.counts(0.0, 0.0), Some((32840, 32803)));
    }

    #[test]
    fn only_the_kinds_of_correction_checked_against_the_laser_are_followed() {
        let table = CorrectionTable::parse(&made_up([0, 0, 1], b'4', true)).unwrap();
        for kind in [0, 3, 255] {
            let settings = GalvoSettings {
                correction_type: kind,
                ..settings()
            };
            assert!(LensModel::new(&table, &settings).is_ok(), "type {kind}");
        }
        for kind in [4, 7, 254, 256] {
            let settings = GalvoSettings {
                correction_type: kind,
                ..settings()
            };
            let error = LensModel::new(&table, &settings).unwrap_err();
            assert!(
                error.contains(&format!("correction type {kind}")),
                "{error}"
            );
        }
    }

    #[test]
    fn any_equal_scale_flag_but_off_is_refused() {
        for flag in [1i32, 2, -1] {
            let mut bytes = made_up([0, 0, 1], b'4', true);
            bytes[EQUAL_SCALE_FLAG..EQUAL_SCALE_FLAG + 4].copy_from_slice(&flag.to_le_bytes());
            let table = CorrectionTable::parse(&bytes).unwrap();
            assert!(LensModel::new(&table, &settings()).is_err(), "flag {flag}");
        }
    }

    #[test]
    fn a_table_with_too_many_lattices_is_refused() {
        let mut bytes = made_up([0, 0, 1], b'4', false);
        bytes[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&17i32.to_le_bytes());
        // Seventeen empty lattices fit in the file.
        bytes.resize(TABLES + 17 * 8, 0);
        assert!(CorrectionTable::parse(&bytes).is_err());
    }

    #[test]
    fn a_lattice_that_gives_no_position_gives_no_counts() {
        let mut bytes = made_up([0, 0, 1], b'4', true);
        // Every measured position on one line: the lines through them do not cross.
        for k in 0..81 {
            let at = TABLES + 8 + k * 16;
            let ideal =
                |o: usize| f32::from_le_bytes(bytes[at + o..at + o + 4].try_into().unwrap());
            let measured_x = ideal(0) + 0.1 * ideal(4);
            bytes[at + 8..at + 12].copy_from_slice(&measured_x.to_le_bytes());
            bytes[at + 12..at + 16].fill(0);
        }
        let model = LensModel::new(&CorrectionTable::parse(&bytes).unwrap(), &settings()).unwrap();
        assert_eq!(model.counts(10.3, -7.7), None);
    }

    #[test]
    fn a_damaged_or_foreign_file_is_refused() {
        let good = made_up([0, 0, 1], b'4', true);
        assert!(CorrectionTable::parse(&good[..1000]).is_err());
        assert!(CorrectionTable::parse(b"not a correction file").is_err());
        let mut version = good.clone();
        version[7] = REFUSED_VERSION;
        assert!(CorrectionTable::parse(&version).is_err());
        let mut huge = good.clone();
        huge[TABLES..TABLES + 4].copy_from_slice(&100_000i32.to_le_bytes());
        assert!(CorrectionTable::parse(&huge).is_err());
        let mut many = good.clone();
        many[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(CorrectionTable::parse(&many).is_err());
        let mut negative = good;
        negative[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&(-1i32).to_le_bytes());
        assert!(CorrectionTable::parse(&negative).is_err());
    }

    #[test]
    fn settings_are_read_as_the_settings_file_names_them() {
        let json = serde_json::json!({
            "galvoSize": 185.0, "workSize": {"x": 170.0, "y": 170.0}, "nResolution": 65535,
            "offset": {"x": 0.2, "y": -0.1}, "rotateAngle": 0.0,
            "rotateCenter": {"x": 0.0, "y": 0.0}, "bUseCorFile": true, "corType": 0,
            "bXYFlip": false, "szCorFile": "x.cor"
        });
        let read: GalvoSettings = serde_json::from_value(json).unwrap();
        assert_eq!(read, settings());
    }
}
