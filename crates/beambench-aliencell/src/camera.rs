//! Aliencell bed camera stitching and scaling.
//!
//! Provenance: Dual-camera affine coefficients and stitching adapted from MIT-licensed
//! PiLight (`crates/core/src/aliencell.rs`, commit `1aed62f`).
//!
//! On the dual-camera X1 / X1 Lite beds (width >= 500 mm), the laser exposes two straightened
//! camera pictures at `/photo/left_out.jpg` and `/photo/right_out.jpg` (3200 x 2200 each,
//! turned 90 degrees to the bed: picture X runs toward the bed's rear, picture Y toward its
//! right). Each affine pair maps bed millimetres (rear-left origin, Y toward the front) to
//! picture pixels: `(u, v) = (a + b*x + c*y, d + e*x + f*y)`.
//!
//! Aliencell's own `combined.jpg` leaves a central strip of the bed out (roughly X 296-329 mm
//! on the X1) and its printed ruler does not match the bed scale, so when both `left_out.jpg`
//! and `right_out.jpg` are available on a wide bed we stitch them directly at [`PHOTO_JOIN_X`].
//! For single-camera models such as the E1 (or when the two straightened halves are absent),
//! [`photo_over_bed`] scales the single photo (`combined.jpg` / `out.jpg`) to the work area.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{FilterType, resize};

/// Left straightened camera affine mapping (`bed mm -> pixel (u, v)`), fitted by PiLight on
/// an Aliencell X1 from burned reference squares (~0.17 mm residual, ~6.45 px/mm).
pub const PHOTO_LEFT: ([f64; 3], [f64; 3]) = (
    [3090.48857, 0.01778, -6.41279],
    [52.19854, 6.45499, 0.01746],
);

/// Right straightened camera affine mapping (`bed mm -> pixel (u, v)`), fitted by PiLight on
/// an Aliencell X1.
pub const PHOTO_RIGHT: ([f64; 3], [f64; 3]) =
    ([3094.0633, 0.00321, -6.41826], [-1881.5, 6.45, 0.0]);

/// Bed X coordinate (mm) where the left and right X1 cameras are joined.
pub const PHOTO_JOIN_X: f64 = 312.0;

/// Minimum bed width (mm) treated as a dual-camera X1 / X1 Lite layout.
pub const DUAL_CAMERA_MIN_BED_WIDTH_MM: f64 = 500.0;

/// Default output resolution (pixels per mm) for stitched/scaled Aliencell bed photos.
pub const DEFAULT_BED_PHOTO_PPM: f64 = 4.0;

/// Returns which camera picture (`false` = left, `true` = right) covers bed point `(x, y)` mm
/// and the corresponding floating-point pixel coordinates `(u, v)` inside that picture.
pub fn bed_to_photo(x: f64, y: f64) -> (bool, (f64, f64)) {
    let right = x >= PHOTO_JOIN_X;
    let coeffs = if right { &PHOTO_RIGHT } else { &PHOTO_LEFT };
    let eval = |k: &[f64; 3]| k[0] + k[1] * x + k[2] * y;
    (right, (eval(&coeffs.0), eval(&coeffs.1)))
}

fn validate_bed_params(bed_w: f64, bed_h: f64, ppm: f64) -> Result<(u32, u32), String> {
    if !bed_w.is_finite() || !bed_h.is_finite() || !ppm.is_finite() {
        return Err("Aliencell bed photo dimensions must be finite".to_string());
    }
    if bed_w <= 0.0 || bed_h <= 0.0 || ppm <= 0.0 {
        return Err("Aliencell bed photo dimensions and scale must be positive".to_string());
    }
    let ow = (bed_w * ppm).round().max(1.0);
    let oh = (bed_h * ppm).round().max(1.0);
    if ow > 16384.0 || oh > 16384.0 {
        return Err(format!(
            "Aliencell bed photo output ({ow:.0} × {oh:.0} px) exceeds safety limit"
        ));
    }
    Ok((ow as u32, oh as u32))
}

/// Scales a single camera picture from the laser to cover `bed_w x bed_h` mm at `ppm` pixels
/// per mm, encoded as JPEG. Used for single-camera models (e.g. E1) or as fallback when
/// `left_out.jpg` / `right_out.jpg` are unavailable.
pub fn photo_over_bed(one: &[u8], bed_w: f64, bed_h: f64, ppm: f64) -> Result<Vec<u8>, String> {
    let (ow, oh) = validate_bed_params(bed_w, bed_h, ppm)?;
    let img = image::load_from_memory(one)
        .map_err(|e| format!("could not decode Aliencell photo: {e}"))?
        .to_rgb8();
    let out = resize(&img, ow, oh, FilterType::Triangle);
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 88)
        .encode_image(&out)
        .map_err(|e| format!("could not encode Aliencell bed photo: {e}"))?;
    Ok(buf)
}

/// Joins the laser's straightened `left_out.jpg` and `right_out.jpg` pictures using the fitted
/// [`PHOTO_LEFT`] / [`PHOTO_RIGHT`] affine maps and outputs a `bed_w x bed_h` mm bed image at
/// `ppm` pixels per mm, encoded as JPEG.
pub fn photos_to_bed(
    left: &[u8],
    right: &[u8],
    bed_w: f64,
    bed_h: f64,
    ppm: f64,
) -> Result<Vec<u8>, String> {
    let (ow, oh) = validate_bed_params(bed_w, bed_h, ppm)?;
    let load = |bytes: &[u8]| {
        image::load_from_memory(bytes)
            .map(|img| img.to_rgb8())
            .map_err(|e| format!("could not decode Aliencell photo: {e}"))
    };
    let pics = [load(left)?, load(right)?];
    let mut out = image::RgbImage::new(ow, oh);
    for v in 0..oh {
        let bed_y = (f64::from(v) + 0.5) / ppm;
        for u in 0..ow {
            let bed_x = (f64::from(u) + 0.5) / ppm;
            let (use_right, (ix, iy)) = bed_to_photo(bed_x, bed_y);
            let src = &pics[usize::from(use_right)];
            if ix < 0.0
                || iy < 0.0
                || ix >= f64::from(src.width()) - 1.0
                || iy >= f64::from(src.height()) - 1.0
            {
                continue;
            }
            let (x0, y0) = (ix.floor() as u32, iy.floor() as u32);
            let (fx, fy) = (ix - f64::from(x0), iy - f64::from(y0));
            let px_at = |dx: u32, dy: u32| src.get_pixel(x0 + dx, y0 + dy).0;
            let (a, b, c, d) = (px_at(0, 0), px_at(1, 0), px_at(0, 1), px_at(1, 1));
            let mut blended = [0u8; 3];
            for ch in 0..3 {
                let top = f64::from(a[ch]) * (1.0 - fx) + f64::from(b[ch]) * fx;
                let bot = f64::from(c[ch]) * (1.0 - fx) + f64::from(d[ch]) * fx;
                blended[ch] = (top * (1.0 - fy) + bot * fy).round() as u8;
            }
            out.put_pixel(u, v, image::Rgb(blended));
        }
    }
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 88)
        .encode_image(&out)
        .map_err(|e| format!("could not encode Aliencell stitched bed photo: {e}"))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_jpeg(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut buf = Vec::new();
        JpegEncoder::new(&mut buf)
            .encode_image(&image::RgbImage::from_pixel(width, height, image::Rgb(rgb)))
            .unwrap();
        buf
    }

    #[test]
    fn one_photo_covers_the_e1_bed() {
        let src = solid_jpeg(64, 48, [200, 100, 50]);
        let out =
            image::load_from_memory(&photo_over_bed(&src, 305.0, 305.0, 4.0).unwrap()).unwrap();
        assert_eq!((out.width(), out.height()), (1220, 1220));
    }

    #[test]
    fn photo_mapping_matches_measured_reference_squares() {
        let seen = [
            ((200.0, 120.0), false, (2325.0, 1346.0)),
            ((220.0, 140.0), false, (2196.0, 1474.0)),
            ((260.0, 330.0), false, (980.0, 1736.0)),
            ((280.0, 350.0), false, (850.0, 1866.0)),
            ((400.0, 120.0), true, (2325.0, 699.0)),
            ((420.0, 140.0), true, (2197.0, 827.0)),
            ((500.0, 330.0), true, (978.0, 1343.0)),
            ((520.0, 350.0), true, (849.0, 1473.0)),
        ];
        for ((x, y), expected_right, (pu, pv)) in seen {
            let (right, (u, v)) = bed_to_photo(x, y);
            assert!(
                right == expected_right && (u - pu).abs() < 2.0 && (v - pv).abs() < 2.0,
                "{x},{y}: got ({u},{v}, right={right}) expected ({pu},{pv}, right={expected_right})"
            );
        }
        // Every corner of the X1 bed lies inside the 3200 x 2200 straightened pictures.
        for (x, y) in [
            (0.0, 0.0),
            (311.9, 0.0),
            (312.0, 465.0),
            (610.0, 465.0),
            (0.0, 465.0),
            (610.0, 0.0),
        ] {
            let (_, (u, v)) = bed_to_photo(x, y);
            assert!(
                (0.0..3200.0).contains(&u) && (0.0..2200.0).contains(&v),
                "{x},{y}: ({u},{v}) out of 3200x2200"
            );
        }
    }

    #[test]
    fn dual_photo_stitch_joins_left_and_right_halves() {
        // Use small ppm (0.25) so test runs quickly while covering full 3200x2200 source images.
        let left = solid_jpeg(3200, 2200, [220, 40, 40]);
        let right = solid_jpeg(3200, 2200, [40, 40, 220]);
        let stitched = photos_to_bed(&left, &right, 610.0, 465.0, 0.25).unwrap();
        let img = image::load_from_memory(&stitched).unwrap().to_rgb8();
        assert_eq!((img.width(), img.height()), (153, 116));
        let left_px = img.get_pixel(30, 58).0; // bed X ~120 mm (left camera -> red)
        let right_px = img.get_pixel(120, 58).0; // bed X ~480 mm (right camera -> blue)
        assert!(
            left_px[0] > 180 && left_px[2] < 80,
            "left pixel: {left_px:?}"
        );
        assert!(
            right_px[2] > 180 && right_px[0] < 80,
            "right pixel: {right_px:?}"
        );
    }

    #[test]
    fn rejects_invalid_bed_dimensions() {
        let src = solid_jpeg(16, 16, [128, 128, 128]);
        assert!(photo_over_bed(&src, 0.0, 305.0, 4.0).is_err());
        assert!(photo_over_bed(&src, 305.0, -1.0, 4.0).is_err());
        assert!(photo_over_bed(&src, 305.0, 305.0, 0.0).is_err());
        assert!(photos_to_bed(&src, &src, f64::NAN, 465.0, 1.0).is_err());
    }
}
