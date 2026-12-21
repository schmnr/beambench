//! A galvo laser's lens correction as a table of controller coordinates.
//!
//! The controller library turns a position in millimetres into the two
//! numbers the controller steers its mirrors by, using the machine's
//! correction file. Where that library cannot run, Beam Bench reads the same
//! numbers from a table that was sampled with it: one pair for every point of
//! a square lattice over the field. Between lattice points the pair is
//! interpolated.
//!
//! A lens map belongs to one correction file and one set of scanner settings.
//! It is machine data and stays with the machine's profile.
use super::calibration::ScannerSettings;
use crate::field_cal::FieldCorrection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FORMAT: &str = "beambench-g3-lens-map";
/// A lattice finer than this many points per axis is not a lens map.
const MAX_POINTS_PER_AXIS: usize = 1025;
/// Controller coordinates are sent as three bytes.
const COORDINATE_LIMIT: u32 = 1 << 24;
/// Standard 16-bit DAC range for BSL controllers when sampling from a [`FieldCorrection`].
const FIELD_CAL_RESOLUTION: u32 = 65_535;
/// A point this close to the outermost lattice line, in lattice steps, is on
/// it. Dividing by the step can leave a point on the edge a hair outside.
const EDGE: f64 = 1e-9;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LensMap {
    pub format: String,
    pub version: u32,
    /// The correction file the lattice was sampled with.
    pub grid_sha256: String,
    /// The scanner settings the lattice was sampled with.
    pub scanner: ScannerSettings,
    /// The first lattice line on both axes, in millimetres from the centre.
    pub origin_mm: f64,
    pub step_mm: f64,
    pub points_per_axis: usize,
    /// Row by row from the origin: the point at column `i`, row `j` is at
    /// index `j * points_per_axis + i`.
    pub x: Vec<u32>,
    pub y: Vec<u32>,
}

/// Cells per axis of a sampled map. Over a galvo laser's field, 64 cells put a lattice
/// line on every line of its 9 x 9 correction table, where the correction
/// bends.
pub const CELLS: usize = 64;

impl LensMap {
    /// Sample a correction over a centred square field, `field_mm` wide.
    pub fn sample(
        grid_sha256: String,
        scanner: ScannerSettings,
        field_mm: f64,
        counts: impl FnMut(f64, f64) -> (u32, u32),
    ) -> Self {
        Self::sample_cells(grid_sha256, scanner, field_mm, CELLS, counts)
    }

    /// Build a 65x65 BSL [`LensMap`] directly from a fitted [`FieldCorrection`],
    /// for BSL galvo machines lacking factory board correction files.
    pub fn from_field_correction(
        correction: &FieldCorrection,
        scanner: ScannerSettings,
        field_mm: f64,
    ) -> Result<Self, String> {
        if !correction.usable() {
            return Err("The field calibration is incomplete or invalid.".into());
        }
        if !field_mm.is_finite()
            || field_mm <= 0.0
            || !scanner.galvo_size_mm.is_finite()
            || scanner.galvo_size_mm < field_mm
            || ![
                scanner.rotation_deg,
                scanner.offset_x_mm,
                scanner.offset_y_mm,
            ]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err("Invalid field size or scanner settings for lens map generation.".into());
        }
        let canonical = serde_json::to_vec(correction)
            .map_err(|e| format!("Failed to serialize field calibration: {e}"))?;
        let grid_sha256 = format!("{:x}", Sha256::digest(&canonical));
        let center = f64::from(FIELD_CAL_RESOLUTION.div_ceil(2));
        let counts_per_mm = f64::from(FIELD_CAL_RESOLUTION) / scanner.galvo_size_mm;
        let max_count = f64::from(FIELD_CAL_RESOLUTION);
        let rad = scanner.rotation_deg.to_radians();
        let (sin_r, cos_r) = (rad.sin(), rad.cos());

        let map = Self::sample(grid_sha256, scanner, field_mm, |x_mm, y_mm| {
            let (ax, ay) = correction.apply_clamped(x_mm, y_mm);
            let (ox, oy) = (ax + scanner.offset_x_mm, ay + scanner.offset_y_mm);
            let (rx, ry) = if scanner.rotation_deg.abs() > 1e-9 {
                (ox * cos_r - oy * sin_r, ox * sin_r + oy * cos_r)
            } else {
                (ox, oy)
            };
            let (mut fx, mut fy) = if scanner.swap_xy { (ry, rx) } else { (rx, ry) };
            if scanner.reverse_x {
                fx = -fx;
            }
            if scanner.reverse_y {
                fy = -fy;
            }
            let cx = (center + fx * counts_per_mm).round().clamp(0.0, max_count) as u32;
            let cy = (center + fy * counts_per_mm).round().clamp(0.0, max_count) as u32;
            (cx, cy)
        });
        map.validate()?;
        Ok(map)
    }

    pub(super) fn sample_cells(
        grid_sha256: String,
        scanner: ScannerSettings,
        field_mm: f64,
        cells: usize,
        mut counts: impl FnMut(f64, f64) -> (u32, u32),
    ) -> Self {
        let origin_mm = -field_mm / 2.0;
        let step_mm = field_mm / cells as f64;
        let points = cells + 1;
        let (mut x, mut y) = (
            Vec::with_capacity(points * points),
            Vec::with_capacity(points * points),
        );
        for j in 0..points {
            for i in 0..points {
                let (cx, cy) = counts(
                    origin_mm + step_mm * i as f64,
                    origin_mm + step_mm * j as f64,
                );
                x.push(cx);
                y.push(cy);
            }
        }
        Self {
            format: FORMAT.to_owned(),
            version: 1,
            grid_sha256,
            scanner,
            origin_mm,
            step_mm,
            points_per_axis: points,
            x,
            y,
        }
    }

    pub fn parse(json: &[u8]) -> Result<Self, String> {
        let map: Self =
            serde_json::from_slice(json).map_err(|e| format!("Invalid lens map: {e}"))?;
        map.validate()?;
        Ok(map)
    }

    fn validate(&self) -> Result<(), String> {
        let n = self.points_per_axis;
        if self.format != FORMAT || !matches!(self.version, 1 | 2) {
            return Err("Unrecognized lens map.".into());
        }
        if !(2..=MAX_POINTS_PER_AXIS).contains(&n)
            || !self.origin_mm.is_finite()
            || !self.step_mm.is_finite()
            || self.step_mm <= 0.0
            || self.x.len() != n * n
            || self.y.len() != n * n
            || self.x.iter().chain(&self.y).any(|v| *v >= COORDINATE_LIMIT)
        {
            return Err("The lens map is incomplete or out of range.".into());
        }
        Ok(())
    }

    /// The last lattice line on both axes.
    fn end_mm(&self) -> f64 {
        self.origin_mm + self.step_mm * (self.points_per_axis - 1) as f64
    }

    /// Whether the lattice reaches every point of a centred square field.
    pub fn covers(&self, work_area_mm: f64) -> bool {
        let half = work_area_mm / 2.0;
        let slack = EDGE * self.step_mm;
        self.origin_mm <= -half + slack && self.end_mm() >= half - slack
    }

    /// Controller coordinates for a point, or `None` outside the lattice.
    pub fn at(&self, x_mm: f64, y_mm: f64) -> Option<(u32, u32)> {
        let n = self.points_per_axis;
        let cell = |mm: f64| {
            let last = (n - 1) as f64;
            let lines = (mm - self.origin_mm) / self.step_mm;
            if !(-EDGE..=last + EDGE).contains(&lines) {
                return None;
            }
            let lines = lines.clamp(0.0, last);
            // A point on the last line belongs to the last cell.
            let index = (lines.floor() as usize).min(n - 2);
            Some((index, lines - index as f64))
        };
        let ((i, u), (j, v)) = (cell(x_mm)?, cell(y_mm)?);
        let blend = |values: &[u32]| {
            let corner = |di: usize, dj: usize| f64::from(values[(j + dj) * n + i + di]);
            let low = corner(0, 0) * (1.0 - u) + corner(1, 0) * u;
            let high = corner(0, 1) * (1.0 - u) + corner(1, 1) * u;
            (low * (1.0 - v) + high * v).round() as u32
        };
        Some((blend(&self.x), blend(&self.y)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn scanner() -> ScannerSettings {
        ScannerSettings {
            galvo_size_mm: 200.0,
            swap_xy: false,
            reverse_x: false,
            reverse_y: true,
            rotation_deg: 0.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        }
    }

    /// A made-up lens: 300 counts per millimetre on X, Y reversed at 280, and
    /// a twist that grows with the product of both. Whole numbers on a 5 mm
    /// lattice.
    pub(crate) fn made_up(points_per_axis: usize, step_mm: f64) -> LensMap {
        let origin_mm = -step_mm * (points_per_axis - 1) as f64 / 2.0;
        let (mut x, mut y) = (Vec::new(), Vec::new());
        for j in 0..points_per_axis {
            for i in 0..points_per_axis {
                let (px, py) = (
                    origin_mm + step_mm * i as f64,
                    origin_mm + step_mm * j as f64,
                );
                x.push((32768.0 + 300.0 * px + 0.4 * px * py).round() as u32);
                y.push((32768.0 - 280.0 * py + 0.2 * px * py).round() as u32);
            }
        }
        LensMap {
            format: FORMAT.into(),
            version: 1,
            grid_sha256: "0".repeat(64),
            scanner: scanner(),
            origin_mm,
            step_mm,
            points_per_axis,
            x,
            y,
        }
    }

    #[test]
    fn lattice_points_are_returned_as_stored_and_the_rest_is_blended() {
        let map = made_up(9, 5.0);
        assert_eq!(map.at(0.0, 0.0), Some((32768, 32768)));
        assert_eq!(map.at(-20.0, 20.0), Some((26608, 27088)));
        assert_eq!(map.at(20.0, 20.0), Some((38928, 27248)));
        // The made-up lens is exactly bilinear, so a blend is exact as well.
        assert_eq!(map.at(2.5, 0.0), Some((33518, 32768)));
        assert_eq!(map.at(12.0, -7.0), Some((36334, 34711)));
        // The last lattice line is inside, anything past it is not.
        assert!(map.at(20.0, -20.0).is_some());
        assert_eq!(map.at(20.001, 0.0), None);
        assert_eq!(map.at(0.0, -20.001), None);
        assert_eq!(map.at(f64::NAN, 0.0), None);
        assert!(map.covers(40.0));
        assert!(!map.covers(40.5));
    }

    #[test]
    fn a_point_on_the_edge_of_the_lattice_is_inside_whatever_the_step() {
        // 0.1 mm steps cannot be written exactly, and the edge still counts.
        for (points, step) in [(11, 0.1), (69, 2.5), (65, 2.65625), (8, 0.3)] {
            let map = made_up(points, step);
            let edge = step * (points - 1) as f64 / 2.0;
            for (x, y) in [(edge, edge), (-edge, -edge), (edge, -edge), (-edge, 0.0)] {
                assert!(map.at(x, y).is_some(), "{points} points of {step} mm");
            }
            assert!(map.covers(edge * 2.0));
            assert_eq!(map.at(edge + step * 0.001, 0.0), None);
        }
    }

    #[test]
    fn a_map_survives_a_round_trip_and_a_damaged_one_is_refused() {
        let map = made_up(3, 10.0);
        let json = serde_json::to_vec(&map).unwrap();
        assert_eq!(LensMap::parse(&json).unwrap(), map);

        let damaged = |change: &dyn Fn(&mut LensMap)| {
            let mut copy = map.clone();
            change(&mut copy);
            LensMap::parse(&serde_json::to_vec(&copy).unwrap()).unwrap_err()
        };
        assert_eq!(damaged(&|m| m.version = 3), "Unrecognized lens map.");
        assert_eq!(
            damaged(&|m| m.format = "other".into()),
            "Unrecognized lens map."
        );
        for change in [
            (&|m: &mut LensMap| m.x.truncate(8)) as &dyn Fn(&mut LensMap),
            &|m| m.y.push(1),
            &|m| m.step_mm = 0.0,
            &|m| m.points_per_axis = 1,
            &|m| m.x[4] = 1 << 24,
        ] {
            assert_eq!(
                damaged(change),
                "The lens map is incomplete or out of range."
            );
        }
        assert!(
            LensMap::parse(b"{}")
                .unwrap_err()
                .starts_with("Invalid lens map")
        );
    }

    #[test]
    fn from_field_correction_roundtrips_and_corrects_distorted_grid() {
        use crate::field_cal::{CalPoint, Layout, Sheet, fit};
        let sheet = Sheet::for_paper("a4").unwrap();
        let layout = Layout::on_sheet(140.0, 140.0, &sheet).unwrap();
        let laser = crate::field_cal::tests::synthetic_laser;
        let mut pts = Vec::new();
        for j in 0..layout.n {
            for i in 0..layout.n {
                let asked = layout.node(i, j);
                pts.push(CalPoint {
                    i,
                    j,
                    asked,
                    landed: laser(asked),
                });
            }
        }
        let fc = fit(&layout, &pts).unwrap();
        let sc = ScannerSettings {
            galvo_size_mm: 160.0,
            swap_xy: false,
            reverse_x: false,
            reverse_y: true,
            rotation_deg: 0.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        };
        let field_mm = 140.0;
        let map = LensMap::from_field_correction(&fc, sc, field_mm).unwrap();
        assert_eq!(map.points_per_axis, CELLS + 1);
        assert!(map.covers(field_mm));

        // JSON roundtrip passes LensMap::parse validation.
        let json = serde_json::to_vec(&map).unwrap();
        let parsed = LensMap::parse(&json).unwrap();
        assert_eq!(parsed, map);

        // Verify interpolated counts decoded back through the distorted laser yield < 0.05 mm RMS.
        let center = 32_768.0;
        let k = f64::from(FIELD_CAL_RESOLUTION) / sc.galvo_size_mm;
        let mut sum_sq = 0.0;
        let mut count = 0usize;
        for ky in -12..=12 {
            for kx in -12..=12 {
                let want = (kx as f64 * 5.0, ky as f64 * 5.0);
                let (cx, cy) = parsed.at(want.0, want.1).unwrap();
                let cmd_x = (f64::from(cx) - center) / k;
                // reverse_y is true in scanner settings.
                let cmd_y = -(f64::from(cy) - center) / k;
                let hit = laser((cmd_x, cmd_y));
                let err = (hit.0 - want.0).hypot(hit.1 - want.1);
                sum_sq += err * err;
                count += 1;
            }
        }
        let rms = (sum_sq / count as f64).sqrt();
        assert!(rms < 0.05, "BSL LensMap residual RMS {rms} >= 0.05 mm");
    }

    #[test]
    fn from_field_correction_rejects_unusable_or_invalid_scanner() {
        let sc = scanner();
        assert!(LensMap::from_field_correction(&FieldCorrection::default(), sc, 140.0).is_err());
        let sheet = crate::field_cal::Sheet::for_paper("a4").unwrap();
        let layout = crate::field_cal::Layout::on_sheet(140.0, 140.0, &sheet).unwrap();
        let pts: Vec<_> = (0..layout.n)
            .flat_map(|j| {
                (0..layout.n).map(move |i| {
                    let a = layout.node(i, j);
                    crate::field_cal::CalPoint {
                        i,
                        j,
                        asked: a,
                        landed: a,
                    }
                })
            })
            .collect();
        let fc = crate::field_cal::fit(&layout, &pts).unwrap();
        // field_mm > galvo_size_mm is rejected.
        assert!(LensMap::from_field_correction(&fc, sc, 250.0).is_err());
        assert!(LensMap::from_field_correction(&fc, sc, 0.0).is_err());
    }
}
