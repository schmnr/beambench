//! G3 measurement from two native, stationary pilot frames. No motion authority.
use super::{inspect_points, parse_points, read_table, spot::FocusSpot};
use image::{ImageReader, RgbImage};
use std::path::Path;

pub fn inspect_difference(table: &Path, off: &Path, on: &Path) -> Result<FocusSpot, String> {
    fn load(p: &Path) -> Result<RgbImage, String> {
        let reader = ImageReader::open(p)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        if image::ImageDecoder::dimensions(&decoder) != (3264, 2448) {
            return Err("Expected a native 3264 x 2448 pilot image.".into());
        }
        Ok(image::DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgb8())
    }
    measure(&read_table(table)?, &load(off)?, &load(on)?)
}

pub(crate) fn measure(table: &str, off: &RgbImage, on: &RgbImage) -> Result<FocusSpot, String> {
    if off.dimensions() != (3264, 2448) || on.dimensions() != off.dimensions() {
        return Err("Incompatible pilot frames.".into());
    }
    let points = parse_points(table)?;
    let [lo, hi] = inspect_points(&points, None)?.image_row_range_px;
    if lo < 1. || hi >= 2447. {
        return Err("Invalid camera track.".into());
    }
    let mut n = 0;
    let mut sx = 0.;
    let mut sy = 0.;
    let mut min = [3264, 2448];
    let mut max = [0, 0];
    let mut red = 0;
    let mut red_edge = 0;
    let mut red_core = 0;
    let mut lo_red = [3264, 2448];
    let mut hi_red = [0, 0];
    let mut switched = 0;
    // Use only absolute sensor coordinates in the combined image for position.
    // The red-only frame confirms the pilot switched, never weights the centroid.
    for y in lo.ceil() as u32..=hi.floor() as u32 {
        let xref = inspect_points(&points, Some(y as f64))?
            .row_lookup
            .ok_or("Missing calibration row")?
            .reference_x_px;
        if !(80.0..3184.0).contains(&xref) {
            return Err("Invalid camera track.".into());
        }
        for x in xref as u32 - 80..=xref as u32 + 80 {
            let [r0, g0, b0] = off.get_pixel(x, y).0;
            let [r, _, b] = on.get_pixel(x, y).0;
            if r0 > 160 && r0.saturating_sub(b0) > 45 {
                red += 1;
            }
            // On blue coatings the bright red center may also clip blue.
            // Require a compact group with a red edge and a bright core.
            if r0 > 80 && r0.saturating_sub(g0) > 45 && r0 >= b0 {
                if r0.saturating_sub(b0) > 45 {
                    red_edge += 1;
                }
                if r0 > 160 {
                    red_core += 1;
                }
                lo_red = [lo_red[0].min(x), lo_red[1].min(y)];
                hi_red = [hi_red[0].max(x), hi_red[1].max(y)];
            }
            if b <= 200 || b < r {
                continue;
            }
            if b.saturating_sub(b0) > 80 {
                switched += 1;
            }
            n += 1;
            sx += x as f64;
            sy += y as f64;
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x), max[1].max(y)];
        }
    }
    let compact_red = red_edge >= 12
        && red_core >= 5
        && hi_red[0] - lo_red[0] <= 20
        && hi_red[1] - lo_red[1] <= 20;
    if (red < 12 && !compact_red)
        || !(150..=1200).contains(&n)
        || switched * 2 < n
        || max[0] - min[0] > 40
        || max[1] - min[1] > 40
    {
        return Err(format!(
            "No unique absolute blue spot (red={red}, edge={red_edge}, core={red_core}, blue={n}, switched={switched})."
        ));
    }
    let x = sx / n as f64;
    let y = sy / n as f64;
    let calibration = inspect_points(&points, Some(y))?
        .row_lookup
        .ok_or("Off track")?;
    if (calibration.reference_x_px - x).abs() > 16. {
        return Err("Absolute blue spot is outside the calibration path.".into());
    }
    Ok(FocusSpot {
        image_x_px: x,
        image_row_px: y,
        calibration,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_absolute_blue_coating_needs_red_edge_and_core() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        let mut a = RgbImage::new(3264, 2448);
        let mut b = a.clone();
        for y in 890..910 {
            for x in 990..1010 {
                b.put_pixel(x, y, image::Rgb([0, 120, 250]));
            }
        }
        for y in 900..904 {
            for x in 1000..1005 {
                a.put_pixel(x, y, image::Rgb([110, 10, 10]));
            }
        }
        assert!(measure(table, &a, &b).is_err());
        for y in 898..900 {
            for x in 1000..1005 {
                a.put_pixel(x, y, image::Rgb([255, 170, 244]));
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        a.put_pixel(1000, 950, image::Rgb([110, 10, 10]));
        assert!(measure(table, &a, &b).is_err());
    }
    #[test]
    fn focus_pair_absolute_row_at_saturated_overlap() {
        let mut a = RgbImage::new(3264, 2448);
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        for y in 890..910 {
            for x in 995..1005 {
                a.put_pixel(
                    x,
                    y,
                    image::Rgb(if (998..1002).contains(&x) {
                        [255; 3]
                    } else {
                        [255, 0, 0]
                    }),
                );
            }
        }
        let mut b = a.clone();
        for y in 895..905 {
            for x in [996, 1003] {
                b.put_pixel(
                    x,
                    y,
                    image::Rgb([255, if (898..902).contains(&y) { 120 } else { 60 }, 255]),
                );
            }
        }
        assert!(measure(table, &a, &b).is_err());
        for y in 890..910 {
            for x in 990..1010 {
                b.get_pixel_mut(x, y).0[2] = 255;
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        // A change to the red-only image must not bias the blue centroid.
        for y in 890..893 {
            for x in 990..1010 {
                a.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        b.put_pixel(1000, 950, image::Rgb([0, 0, 255]));
        assert!(measure(table, &a, &b).is_err());
    }
    #[test]
    fn focus_pair_rejects_unchanged_or_unrelated_frames() {
        let mut a = RgbImage::new(3264, 2448);
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        for y in 895..905 {
            for x in 990..1010 {
                a.put_pixel(x, y, image::Rgb([240, 0, 50]));
            }
        }
        assert!(measure(table, &a, &a).is_err());
        let mut b = a.clone();
        for y in 895..905 {
            for x in 990..1010 {
                b.put_pixel(x, y, image::Rgb([240, 240, 250]));
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        assert!(measure(table, &b, &a).is_err());
        for y in 955..965 {
            for x in 990..1010 {
                b.put_pixel(x, y, image::Rgb([240, 240, 250]));
            }
        }
        assert!(measure(table, &a, &b).is_err());
    }
}
