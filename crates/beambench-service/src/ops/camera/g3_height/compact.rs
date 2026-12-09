use super::inspect_text;
use image::RgbImage;
use serde::Deserialize;

/// Native-camera measurements of the overlapping pilots after factory autofocus.
/// This calibration belongs to one camera, lens, and marking source.
#[derive(Debug, Deserialize)]
pub(crate) struct CompactReference {
    pub row_px: f64,
    pub blue_from_red_px: [f64; 2],
}

impl CompactReference {
    /// A compact reflection can contain two touching white cores. Measure their
    /// combined center only if both colored lobes are visible on a dark surround.
    /// Restrict this estimator to the neighborhood of its measured focal plane.
    pub(crate) fn height_error(&self, table: &str, img: &RgbImage) -> Result<Option<f64>, String> {
        let reference = inspect_text(table, Some(self.row_px))?
            .row_lookup
            .ok_or("Invalid compact-pilot focus reference.")?;
        let [dx, dy] = self.blue_from_red_px;
        let span = dx.hypot(dy);
        if !self.row_px.is_finite() || !(3.0..=30.0).contains(&span) {
            return Err("Invalid compact-pilot color separation.".into());
        }
        let x = reference.reference_x_px.round() as i32;
        let y = self.row_px.round() as i32;
        if img.dimensions() != (3264, 2448) || !(64..3200).contains(&x) || !(96..2352).contains(&y)
        {
            return Err("Compact-pilot reference is outside the native G3 frame.".into());
        }
        let mut count = 0;
        let (mut sum_x, mut sum_y) = (0, 0);
        let (mut left, mut right, mut top, mut bottom) = (x + 24, x - 24, y + 48, y - 48);
        for j in y - 48..=y + 48 {
            for i in x - 24..=x + 24 {
                let [r, g, b] = img.get_pixel(i as u32, j as u32).0;
                if r >= 110 && g >= 190 && b >= 200 {
                    count += 1;
                    sum_x += i;
                    sum_y += j;
                    left = left.min(i);
                    right = right.max(i);
                    top = top.min(j);
                    bottom = bottom.max(j);
                }
            }
        }
        if !(24..=400).contains(&count)
            || right - left > 32
            || bottom - top > 32
            || left == x - 24
            || right == x + 24
            || top == y - 48
            || bottom == y + 48
        {
            return Ok(None);
        }
        let cx = f64::from(sum_x) / f64::from(count);
        let cy = f64::from(sum_y) / f64::from(count);
        let Some(row) = inspect_text(table, Some(cy))?.row_lookup else {
            return Ok(None);
        };
        if (cx - row.reference_x_px).abs() > 16.0 {
            return Ok(None);
        }
        let mut red = [0.; 3];
        let mut blue = [0.; 3];
        let (mut dark, mut surround) = (0, 0);
        for j in -32i32..=32 {
            for i in -32i32..=32 {
                let radius_sq = i * i + j * j;
                if radius_sq > 32 * 32 {
                    continue;
                }
                let [r, g, b] = img
                    .get_pixel(
                        (cx.round() as i32 + i) as u32,
                        (cy.round() as i32 + j) as u32,
                    )
                    .0;
                if radius_sq > 26 * 26 {
                    surround += 1;
                    if g < 80 {
                        dark += 1;
                    }
                    continue;
                }
                for (channel, moment) in [(r, &mut red), (b, &mut blue)] {
                    let weight = f64::from((i16::from(channel) - i16::from(g) - 38).max(0));
                    moment[0] += weight;
                    moment[1] += weight * f64::from(i);
                    moment[2] += weight * f64::from(j);
                }
            }
        }
        if dark * 4 < surround * 3
            || red[0] < 2000.0
            || blue[0] < 2000.0
            || !(0.20..=3.0).contains(&(blue[0] / red[0]))
        {
            return Ok(None);
        }
        let sx = blue[1] / blue[0] - red[1] / red[0];
        let sy = blue[2] / blue[0] - red[2] / red[0];
        let separation = sx.hypot(sy);
        // A stationary red dot can have a purple fringe. Its channel centroids
        // coincide. Check both separation and direction against the factory sample.
        if !(3.0..=24.0).contains(&separation) || sx * dx + sy * dy < 0.8 * separation * span {
            return Ok(None);
        }
        Ok(Some(reference.table_height_mm - row.table_height_mm))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn compact_pair_tracks_height_and_rejects_single_pilot_or_duplicate() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let reference = CompactReference {
            row_px: 900.,
            blue_from_red_px: [6., -6.],
        };
        let mut img = RgbImage::new(3264, 2448);
        let paint = |img: &mut RgbImage, y: i32, blue: bool| {
            for j in -15i32..=15 {
                for i in -15i32..=15 {
                    let red = (i + 3).pow(2) + (j - 3).pow(2) < 81;
                    let pilot = blue && (i - 3).pow(2) + (j + 3).pow(2) < 81;
                    let core = i * i + j * j < 20;
                    let pixel = if core {
                        [255; 3]
                    } else {
                        [
                            if red { 220 } else { 0 },
                            15,
                            if pilot {
                                220
                            } else if red {
                                60
                            } else {
                                0
                            },
                        ]
                    };
                    img.put_pixel((1000 + i) as u32, (y + j) as u32, Rgb(pixel));
                }
            }
        };
        paint(&mut img, 908, false);
        assert!(reference.height_error(table, &img).unwrap().is_none());
        paint(&mut img, 908, true);
        assert_eq!(reference.height_error(table, &img).unwrap(), Some(8.));
        paint(&mut img, 870, true);
        assert!(reference.height_error(table, &img).unwrap().is_none());
    }
}
