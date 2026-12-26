//! The lens settings a galvo laser starts with while its own correction has
//! not been read: a plain scale over the field, without lens correction.
//! Sizes and straight lines are close, not exact.
use super::calibration::{GridCorrection, ScannerSettings};
use super::lens_map::LensMap;
use sha2::{Digest, Sha256};

/// Controller units over the whole field. A lens with a larger field spreads
/// the same units over more millimetres.
const UNITS_OVER_FIELD: f64 = 59_290.0;
const CENTRE: f64 = 32_768.0;

/// How a laser's two mirrors sit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MirrorLayout {
    /// The second mirror moves the beam left and right.
    pub crossed: bool,
    pub reverse_first: bool,
    pub reverse_second: bool,
    /// Size of the movement, in percent of the plain scale.
    pub scale_percent: f64,
}

impl Default for MirrorLayout {
    fn default() -> Self {
        Self {
            crossed: false,
            reverse_first: false,
            reverse_second: false,
            scale_percent: 100.0,
        }
    }
}

impl MirrorLayout {
    /// Controller units for a point in millimetres from the centre, X to the
    /// right and Y down, as a design is seen.
    fn units(&self, x: f64, y: f64, units_per_mm: f64) -> (u32, u32) {
        let (first, second) = if self.crossed { (-y, x) } else { (x, -y) };
        let unit = |mm: f64, reverse: bool| {
            let mm = if reverse { -mm } else { mm };
            (CENTRE + mm * units_per_mm)
                .round()
                .clamp(0.0, f64::from(u16::MAX)) as u32
        };
        (
            unit(first, self.reverse_first),
            unit(second, self.reverse_second),
        )
    }
}

/// Lens settings for a square field. With `swapped_input` the points a job
/// asks for already have their two axes exchanged by the machine profile.
pub fn standard_lens(
    field_mm: f64,
    mirrors: MirrorLayout,
    swapped_input: bool,
) -> Result<GridCorrection, String> {
    if !field_mm.is_finite() || field_mm <= 0.0 {
        return Err("The laser's work area has no usable size.".into());
    }
    let units_per_mm = UNITS_OVER_FIELD / field_mm * mirrors.scale_percent / 100.0;
    let scanner = ScannerSettings {
        galvo_size_mm: f64::from(u16::MAX) / units_per_mm,
        swap_xy: mirrors.crossed,
        reverse_x: mirrors.reverse_first,
        reverse_y: !mirrors.reverse_second,
        rotation_deg: 0.0,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    };
    let digest = format!(
        "{:x}",
        Sha256::digest(format!(
            "standard lens {field_mm} {mirrors:?} {swapped_input}"
        ))
    );
    let map = LensMap::sample(digest.clone(), scanner, field_mm, |a, b| {
        let (x, y) = if swapped_input { (b, a) } else { (a, b) };
        mirrors.units(x, y, units_per_mm)
    });
    Ok(GridCorrection::standard(map, field_mm, digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(grid: &GridCorrection, x: f64, y: f64) -> (u32, u32) {
        grid.lens_map().unwrap().at(x, y).unwrap()
    }

    #[test]
    fn a_plain_lens_moves_right_on_the_first_mirror_and_up_on_the_second() {
        let grid = standard_lens(140.0, MirrorLayout::default(), false).unwrap();
        assert_eq!(at(&grid, 0.0, 0.0), (32768, 32768));
        // 20 mm is 8470 units on a 140 mm lens.
        assert_eq!(at(&grid, 20.0, 0.0), (41238, 32768));
        // Y runs down in a design and up on the controller.
        assert_eq!(at(&grid, 0.0, 20.0), (32768, 24298));
        assert_eq!(grid.work_area_mm(), 140.0);
        assert!(grid.lens_map().unwrap().covers(140.0));
        // A larger lens: the same units over more millimetres.
        let large = standard_lens(280.0, MirrorLayout::default(), false).unwrap();
        assert_eq!(at(&large, 40.0, 0.0), (41238, 32768));
    }

    #[test]
    fn crossed_reversed_and_scaled_mirrors_change_the_units_only() {
        let crossed = MirrorLayout {
            crossed: true,
            ..MirrorLayout::default()
        };
        let grid = standard_lens(140.0, crossed, false).unwrap();
        assert_eq!(at(&grid, 20.0, 0.0), (32768, 41238));
        assert_eq!(at(&grid, 0.0, 20.0), (24298, 32768));
        // A profile that already exchanges the axes ends in the same place.
        let swapped = standard_lens(140.0, crossed, true).unwrap();
        assert_eq!(at(&swapped, 0.0, 20.0), (32768, 41238));
        assert_eq!(at(&swapped, 20.0, 0.0), (24298, 32768));

        let reversed = MirrorLayout {
            reverse_first: true,
            reverse_second: true,
            scale_percent: 50.0,
            ..MirrorLayout::default()
        };
        let grid = standard_lens(140.0, reversed, false).unwrap();
        assert_eq!(at(&grid, 20.0, 0.0), (28533, 32768));
        assert_eq!(at(&grid, 0.0, 20.0), (32768, 37003));
    }

    #[test]
    fn a_field_without_a_size_is_refused() {
        for field in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(standard_lens(field, MirrorLayout::default(), false).is_err());
        }
    }
}
