use super::{TableRow, inspect_text, parse_points, read_table};
use image::{ImageReader, RgbImage};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
pub struct FocusSpot {
    pub image_x_px: f64,
    pub image_row_px: f64,
    pub calibration: TableRow,
}

/// Locate the compact, bright core surrounded by blue in the native frame.
/// The factory spot trajectory excludes the other reflected dots around the bed.
pub fn inspect_spot(table: &Path, frame: &Path) -> Result<FocusSpot, String> {
    let reader = || {
        ImageReader::open(frame)
            .and_then(|r| r.with_guessed_format())
            .map_err(|e| e.to_string())
    };
    if reader()?.into_dimensions().map_err(|e| e.to_string())? != (3264, 2448) {
        return Err("G3 autofocus requires a native 3264 × 2448 camera frame.".into());
    }
    let img = reader()?.decode().map_err(|e| e.to_string())?.into_rgb8();
    locate_spot(&read_table(table)?, &img)
}

pub fn locate_spot(table: &str, img: &RgbImage) -> Result<FocusSpot, String> {
    if img.dimensions() != (3264, 2448) {
        return Err("Wrong native G3 focus frame dimensions.".into());
    }
    let bounds = inspect_text(table, None)?;
    let points = parse_points(table)?;
    let [lo, hi] = bounds.image_row_range_px;
    if lo < 0. || hi >= img.height() as f64 || points.iter().any(|p| !(0.0..3264.0).contains(&p[0]))
    {
        return Err("G3 height table is outside the camera frame.".into());
    }
    let min_x = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_x = points
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let left = (min_x.floor() as u32).saturating_sub(32);
    let right = (max_x.ceil() as u32 + 32).min(img.width());
    let top = lo.ceil() as u32;
    let bottom = hi.floor() as u32;
    if top >= bottom {
        return Err("G3 height table has no usable camera rows.".into());
    }
    let width = (right - left) as usize;
    let rows = (bottom - top + 1) as usize;
    let mut mask = vec![false; width * rows];
    for y in top..=bottom {
        for x in left..right {
            let [r, g, b] = img.get_pixel(x, y).0;
            mask[(y - top) as usize * width + (x - left) as usize] =
                r >= 110 && g >= 190 && b >= 200;
        }
    }
    let mut result = None;
    for index in 0..mask.len() {
        if !mask[index] {
            continue;
        }
        let mut pending = vec![index];
        mask[index] = false;
        let (mut count, mut x_sum, mut y_sum) = (0usize, 0u64, 0u64);
        let (mut x0, mut x1, mut y0, mut y1) = (right, left, bottom, top);
        while let Some(p) = pending.pop() {
            let (col, row) = (p % width, p / width);
            let (x, y) = (left + col as u32, top + row as u32);
            count += 1;
            x_sum += u64::from(x);
            y_sum += u64::from(y);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            for ny in row.saturating_sub(1)..=(row + 1).min(rows - 1) {
                for nx in col.saturating_sub(1)..=(col + 1).min(width - 1) {
                    let adjacent = ny * width + nx;
                    if std::mem::take(&mut mask[adjacent]) {
                        pending.push(adjacent);
                    }
                }
            }
        }
        if !(8..=1200).contains(&count)
            || x1 - x0 > 48
            || y1 - y0 > 48
            || x0 == left
            || x1 + 1 == right
            || y0 == top
            || y1 == bottom
        {
            continue;
        }
        let (x, y) = (x_sum as f64 / count as f64, y_sum as f64 / count as f64);
        let Some(calibration) = inspect_text(&table, Some(y))?.row_lookup else {
            continue;
        };
        if (calibration.reference_x_px - x).abs() > 16.0 || !has_blue_halo(&img, x0, x1, y0, y1) {
            continue;
        }
        if result.is_some() {
            return Err("Multiple blue focus spots on the calibrated track.".into());
        }
        result = Some(FocusSpot {
            image_x_px: x,
            image_row_px: y,
            calibration,
        });
    }
    result.ok_or_else(|| "No distinct blue focus spot on the calibrated track. Check the front laser-power button and the workpiece.".into())
}

fn has_blue_halo(img: &RgbImage, x0: u32, x1: u32, y0: u32, y1: u32) -> bool {
    let mut blue = 0;
    let mut magenta = 0;
    let mut total = 0;
    for y in y0.saturating_sub(5)..=(y1 + 5).min(img.height() - 1) {
        for x in x0.saturating_sub(5)..=(x1 + 5).min(img.width() - 1) {
            if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) {
                continue;
            }
            let [r, g, b] = img.get_pixel(x, y).0.map(i16::from);
            total += 1;
            if b > 140 && b - r.max(g) > 55 {
                blue += 1;
            }
            if b > 210 && r > 155 && b.min(r) - g > 65 {
                magenta += 1;
            }
        }
    }
    if blue * 3 > total {
        return true;
    }
    // On the factory focal plane the two pilots overlap. The inner halo
    // becomes magenta but the blue pilot still produces a distinct outer fringe.
    if total == 0 || magenta * 4 < total * 3 {
        return false;
    }
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let mut fringe = 0;
    for y in cy.saturating_sub(55)..=(cy + 55).min(img.height() - 1) {
        for x in cx.saturating_sub(55)..=(cx + 55).min(img.width() - 1) {
            if x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2) > 55 * 55 {
                continue;
            }
            let [r, g, b] = img.get_pixel(x, y).0.map(i16::from);
            if b > 110 && b - r.max(g) > 50 {
                fringe += 1;
            }
        }
    }
    fringe >= 200
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    const TABLE: &str = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";

    fn paint(img: &mut RgbImage, x: u32, y: u32, halo: [u8; 3]) {
        for j in y - 8..=y + 8 {
            for i in x - 8..=x + 8 {
                let core = i.abs_diff(x) <= 3 && j.abs_diff(y) <= 3;
                img.put_pixel(i, j, Rgb(if core { [250; 3] } else { halo }));
            }
        }
    }

    #[test]
    fn overlapping_pilots_require_both_magenta_and_a_blue_fringe() {
        let mut img = RgbImage::new(3264, 2448);
        paint(&mut img, 1000, 900, [245, 10, 240]);
        assert!(locate_spot(TABLE, &img).is_err());
        for y in 885..915 {
            for x in 1034..1044 {
                img.put_pixel(x, y, Rgb([50, 45, 180]));
            }
        }
        assert_eq!(locate_spot(TABLE, &img).unwrap().image_row_px, 900.);
        paint(&mut img, 1000, 900, [235, 10, 60]);
        assert!(locate_spot(TABLE, &img).is_err());
    }

    #[test]
    fn measures_the_blue_core_and_rejects_ambiguous_or_absent_targets() {
        let mut img = RgbImage::new(3264, 2448);
        paint(&mut img, 1300, 900, [0, 0, 240]); // reflection off the calibrated track
        paint(&mut img, 1000, 830, [230, 0, 15]); // fixed red pointer
        assert!(locate_spot(TABLE, &img).is_err());
        paint(&mut img, 1000, 900, [0, 10, 245]);
        let spot = locate_spot(TABLE, &img).unwrap();
        assert_eq!((spot.image_x_px, spot.image_row_px), (1000., 900.));
        assert_eq!(spot.calibration.table_height_mm, 100.);
        paint(&mut img, 1000, 960, [0, 0, 240]);
        assert!(locate_spot(TABLE, &img).is_err());
    }
}
