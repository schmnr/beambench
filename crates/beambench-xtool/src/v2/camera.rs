//! xTool V2 built-in camera image straightening and orientation helpers.
//!
//! Copyright (c) 2026 PiLight Developers (MIT License).
//! Adapted from PiLight `crates/core/src/xcam.rs` and
//! `src-tauri/src/session/xtool_v2/{gs,photos}.rs` (commit `1aed62f`).

use image::RgbImage;
use image::codecs::jpeg::JpegEncoder;

use super::types::{V2Error, V2GsCameraGrid, V2P2sGrid};

/// F-series / F2 Ultra camera photos are straightened onto the square work field at this scale (px/mm).
pub const GS_FIELD_PPM: f64 = 8.0;

/// P2 / P2S overview camera factory calibration grid spacing from the bed back-left corner (mm).
pub const P2S_GRID_PITCH_MM: f64 = 10.0;

/// P2 / P2S bed field dimensions (width, height) in mm used for straightened overview frames.
pub const P2S_FIELD_MM: (f64, f64) = (600.0, 305.0);

/// P2 / P2S overview camera straightened field scale (px/mm; 2400 × 1220 px for 600 × 305 mm).
pub const P2S_FIELD_PPM: f64 = 4.0;

/// Maximum output edge in pixels accepted by grid warping to avoid pathological allocations on
/// malformed calibration metadata.
const MAX_WARP_EDGE_PX: u32 = 16_384;

const WARP_JPEG_QUALITY: u8 = 88;
const TURN_JPEG_QUALITY: u8 = 92;

fn decode_jpeg(jpg: &[u8]) -> Result<RgbImage, V2Error> {
    image::load_from_memory(jpg)
        .map(|img| img.to_rgb8())
        .map_err(|e| V2Error::Protocol(format!("failed to decode camera JPEG: {e}")))
}

fn encode_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, V2Error> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .map_err(|e| V2Error::Protocol(format!("failed to encode camera JPEG: {e}")))?;
    Ok(out)
}

fn warp_grid_rect_image(
    jpg: &[u8],
    grid: &[(f64, f64)],
    (gw, gh): (usize, usize),
    pitch: f64,
    size: (f64, f64),
    ppm: f64,
) -> Result<RgbImage, V2Error> {
    let expected = gw.saturating_mul(gh);
    if gw < 2 || gh < 2 || grid.len() != expected {
        return Err(V2Error::Protocol(format!(
            "camera calibration grid has {} points, expected {} ({gw}x{gh})",
            grid.len(),
            expected
        )));
    }
    if !pitch.is_finite()
        || pitch <= 0.0
        || !size.0.is_finite()
        || size.0 <= 0.0
        || !size.1.is_finite()
        || size.1 <= 0.0
        || !ppm.is_finite()
        || ppm <= 0.0
    {
        return Err(V2Error::Protocol(
            "camera warp parameters (pitch, field size, ppm) must be finite positive numbers"
                .into(),
        ));
    }
    if grid.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err(V2Error::Protocol(
            "camera calibration grid contains non-finite coordinates".into(),
        ));
    }

    let ow_f = (size.0 * ppm).round();
    let oh_f = (size.1 * ppm).round();
    if !ow_f.is_finite()
        || !oh_f.is_finite()
        || ow_f < 1.0
        || oh_f < 1.0
        || ow_f > MAX_WARP_EDGE_PX as f64
        || oh_f > MAX_WARP_EDGE_PX as f64
    {
        return Err(V2Error::Protocol(format!(
            "camera warp output dimensions ({ow_f}x{oh_f}) are out of range"
        )));
    }
    let (ow, oh) = (ow_f as u32, oh_f as u32);

    let src = decode_jpeg(jpg)?;
    if src.width() < 2 || src.height() < 2 {
        return Err(V2Error::Protocol(format!(
            "camera photo ({}x{}) is too small to warp",
            src.width(),
            src.height()
        )));
    }
    let (sw, sh) = (src.width() as f64, src.height() as f64);

    let mut out = RgbImage::new(ow, oh);
    let mut sampled_pixels = 0usize;
    let max_i = (gw - 1) as f64 - 1e-9;
    let max_j = (gh - 1) as f64 - 1e-9;

    for v in 0..oh {
        let y = (v as f64 + 0.5) / ppm;
        let fj = (y / pitch).clamp(0.0, max_j);
        let j = fj.floor() as usize;
        let ty = fj - j as f64;
        for u in 0..ow {
            let x = (u as f64 + 0.5) / ppm;
            let fi = (x / pitch).clamp(0.0, max_i);
            let i = fi.floor() as usize;
            let tx = fi - i as f64;

            let p00 = grid[j * gw + i];
            let p10 = grid[j * gw + (i + 1)];
            let p01 = grid[(j + 1) * gw + i];
            let p11 = grid[(j + 1) * gw + (i + 1)];

            let ix = (p00.0 * (1.0 - tx) + p10.0 * tx) * (1.0 - ty)
                + (p01.0 * (1.0 - tx) + p11.0 * tx) * ty;
            let iy = (p00.1 * (1.0 - tx) + p10.1 * tx) * (1.0 - ty)
                + (p01.1 * (1.0 - tx) + p11.1 * tx) * ty;

            if ix < 0.0 || iy < 0.0 || ix >= sw - 1.0 || iy >= sh - 1.0 {
                continue;
            }
            sampled_pixels += 1;

            // Bilinear sample from source image.
            let (x0, y0) = (ix.floor() as u32, iy.floor() as u32);
            let (fx, fy) = (ix - x0 as f64, iy - y0 as f64);
            let a = src.get_pixel(x0, y0).0;
            let b = src.get_pixel(x0 + 1, y0).0;
            let c = src.get_pixel(x0, y0 + 1).0;
            let d = src.get_pixel(x0 + 1, y0 + 1).0;
            let mut px = [0u8; 3];
            for k in 0..3 {
                let top = a[k] as f64 * (1.0 - fx) + b[k] as f64 * fx;
                let bot = c[k] as f64 * (1.0 - fx) + d[k] as f64 * fx;
                px[k] = (top * (1.0 - fy) + bot * fy).round() as u8;
            }
            out.put_pixel(u, v, image::Rgb(px));
        }
    }

    if sampled_pixels == 0 {
        return Err(V2Error::Protocol(
            "camera calibration grid does not overlap the captured image".into(),
        ));
    }

    Ok(out)
}

/// Straighten a camera photo onto a square work field using an `n × n` factory calibration grid
/// spaced evenly across `field_mm`, row by row from the top-left (e.g. xTool F2 Ultra
/// `global_calib.json`: 23 × 23 points over 220 mm). Returns a JPEG at `ppm` pixels per mm with
/// pixel `(0, 0)` at field `(0, 0)`.
pub fn warp_grid(
    jpg: &[u8],
    grid: &[(f64, f64)],
    n: usize,
    field_mm: f64,
    ppm: f64,
) -> Result<Vec<u8>, V2Error> {
    let pitch = field_mm / (n.max(2) - 1) as f64;
    warp_grid_rect(jpg, grid, (n, n), pitch, (field_mm, field_mm), ppm)
}

/// Straighten a camera photo onto a rectangular `size` (`(width_mm, height_mm)`) field using a
/// `(gw, gh)` factory calibration grid (row by row from the top-left) whose points are `pitch` mm
/// apart. Returns a JPEG at `ppm` pixels per mm.
pub fn warp_grid_rect(
    jpg: &[u8],
    grid: &[(f64, f64)],
    (gw, gh): (usize, usize),
    pitch: f64,
    size: (f64, f64),
    ppm: f64,
) -> Result<Vec<u8>, V2Error> {
    let out = warp_grid_rect_image(jpg, grid, (gw, gh), pitch, size, ppm)?;
    encode_jpeg(&out, WARP_JPEG_QUALITY)
}

/// Turn a camera JPEG upside down (180°).
///
/// Used for xTool F1 / F1 Ultra field camera photos based on a single F1 Ultra owner's report
/// (PiLight#104); this orientation is not yet confirmed on physical hardware.
pub fn turn_half(jpg: &[u8]) -> Result<Vec<u8>, V2Error> {
    let img = image::imageops::rotate180(&decode_jpeg(jpg)?);
    encode_jpeg(&img, TURN_JPEG_QUALITY)
}

/// Straighten a P2 / P2S overview camera JPEG onto the 600 × 305 mm bed at 4 px/mm (2400 × 1220 px)
/// using its parsed `global_calib.json` grid.
pub fn warp_p2s_overview(jpg: &[u8], grid: &V2P2sGrid) -> Result<Vec<u8>, V2Error> {
    warp_grid_rect(
        jpg,
        &grid.points,
        (grid.width, grid.height),
        P2S_GRID_PITCH_MM,
        P2S_FIELD_MM,
        P2S_FIELD_PPM,
    )
}

/// Straighten a GS (F1 / F1 Ultra / F2 Ultra / F2 Ultra UV) field camera JPEG onto a square
/// `field_mm × field_mm` work field at [`GS_FIELD_PPM`] px/mm, optionally turning the straightened
/// image 180° before JPEG encoding (used for F1 / F1 Ultra per PiLight#104, unconfirmed on
/// physical hardware).
pub fn warp_gs_field(
    jpg: &[u8],
    grid: &V2GsCameraGrid,
    field_mm: f64,
    turn_180: bool,
) -> Result<Vec<u8>, V2Error> {
    let n = grid.grid_size;
    let pitch = field_mm / (n.max(2) - 1) as f64;
    let warped = warp_grid_rect_image(
        jpg,
        &grid.points,
        (n, n),
        pitch,
        (field_mm, field_mm),
        GS_FIELD_PPM,
    )?;
    let final_img = if turn_180 {
        image::imageops::rotate180(&warped)
    } else {
        warped
    };
    encode_jpeg(&final_img, WARP_JPEG_QUALITY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_quadrant_jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut img = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let px = match (x < width / 2, y < height / 2) {
                    (true, true) => [240, 20, 20],    // top-left: red
                    (false, true) => [20, 240, 20],   // top-right: green
                    (true, false) => [20, 20, 240],   // bottom-left: blue
                    (false, false) => [240, 240, 20], // bottom-right: yellow
                };
                img.put_pixel(x, y, image::Rgb(px));
            }
        }
        encode_jpeg(&img, 95).expect("encode synthetic jpeg")
    }

    fn linear_grid(gw: usize, gh: usize, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
        let mut pts = Vec::with_capacity(gw * gh);
        for j in 0..gh {
            let ty = j as f64 / (gh - 1) as f64;
            for i in 0..gw {
                let tx = i as f64 / (gw - 1) as f64;
                pts.push((x0 + (x1 - x0) * tx, y0 + (y1 - y0) * ty));
            }
        }
        pts
    }

    #[test]
    fn warp_grid_straightens_square_region_with_expected_dimensions_and_colors() {
        let jpg = synthetic_quadrant_jpeg(160, 160);
        // Map a 3x3 grid covering the inner [20..140] x [20..140] region onto a 40 mm square at 2 px/mm.
        let grid = linear_grid(3, 3, 20.0, 20.0, 140.0, 140.0);
        let warped_bytes = warp_grid(&jpg, &grid, 3, 40.0, 2.0).expect("warp square grid");
        let warped = decode_jpeg(&warped_bytes).expect("decode warped");
        assert_eq!((warped.width(), warped.height()), (80, 80));

        // Top-left quadrant -> red
        let tl = warped.get_pixel(10, 10).0;
        assert!(tl[0] > 200 && tl[1] < 50 && tl[2] < 50, "tl={tl:?}");
        // Top-right quadrant -> green
        let tr = warped.get_pixel(70, 10).0;
        assert!(tr[0] < 50 && tr[1] > 200 && tr[2] < 50, "tr={tr:?}");
        // Bottom-left quadrant -> blue
        let bl = warped.get_pixel(10, 70).0;
        assert!(bl[0] < 50 && bl[1] < 50 && bl[2] > 200, "bl={bl:?}");
        // Bottom-right quadrant -> yellow
        let br = warped.get_pixel(70, 70).0;
        assert!(br[0] > 200 && br[1] > 200 && br[2] < 50, "br={br:?}");
    }

    #[test]
    fn warp_grid_rect_crops_to_field_size_at_given_pitch() {
        let jpg = synthetic_quadrant_jpeg(200, 100);
        // 5x3 grid at 10 mm pitch covers 40x20 mm; warp onto a 30x15 mm field at 2 px/mm => 60x30 px.
        let grid = linear_grid(5, 3, 10.0, 10.0, 190.0, 90.0);
        let warped_bytes =
            warp_grid_rect(&jpg, &grid, (5, 3), 10.0, (30.0, 15.0), 2.0).expect("warp rect");
        let warped = decode_jpeg(&warped_bytes).expect("decode rect warped");
        assert_eq!((warped.width(), warped.height()), (60, 30));

        // Pixel (5, 5) corresponds to (2.75 mm, 2.75 mm) -> inside top-left red quadrant of src.
        let tl = warped.get_pixel(5, 5).0;
        assert!(tl[0] > 200 && tl[1] < 50 && tl[2] < 50, "tl={tl:?}");
        // Pixel (55, 25) corresponds to (27.75 mm, 12.75 mm) -> >50% of 40x20 => bottom-right yellow.
        let br = warped.get_pixel(55, 25).0;
        assert!(br[0] > 200 && br[1] > 200 && br[2] < 50, "br={br:?}");
    }

    #[test]
    fn turn_half_rotates_180_degrees_preserving_dimensions() {
        let mut img = RgbImage::new(40, 20);
        for y in 0..4 {
            for x in 0..10 {
                img.put_pixel(x, y, image::Rgb([240, 20, 20]));
            }
        }
        let jpg = encode_jpeg(&img, 95).expect("encode");
        let turned = decode_jpeg(&turn_half(&jpg).expect("turn_half")).expect("decode");
        assert_eq!((turned.width(), turned.height()), (40, 20));
        assert!(
            turned.get_pixel(35, 18)[0] > 200,
            "top-left marker must move to bottom-right"
        );
        assert!(
            turned.get_pixel(4, 2)[0] < 50,
            "top-left corner must be dark after 180-degree turn"
        );
    }

    #[test]
    fn warp_gs_field_with_turn_180_inverts_quadrants() {
        let jpg = synthetic_quadrant_jpeg(160, 160);
        let grid = V2GsCameraGrid {
            grid_size: 3,
            points: linear_grid(3, 3, 10.0, 10.0, 150.0, 150.0),
        };
        let upright = decode_jpeg(&warp_gs_field(&jpg, &grid, 20.0, false).expect("upright"))
            .expect("decode upright");
        let turned = decode_jpeg(&warp_gs_field(&jpg, &grid, 20.0, true).expect("turned"))
            .expect("decode turned");
        assert_eq!((upright.width(), upright.height()), (160, 160));
        assert_eq!((turned.width(), turned.height()), (160, 160));

        // Upright top-left is red; turned top-left is yellow (was bottom-right), bottom-right is red.
        let u_tl = upright.get_pixel(15, 15).0;
        let t_tl = turned.get_pixel(15, 15).0;
        let t_br = turned.get_pixel(145, 145).0;
        assert!(
            u_tl[0] > 200 && u_tl[1] < 50 && u_tl[2] < 50,
            "u_tl={u_tl:?}"
        );
        assert!(
            t_tl[0] > 200 && t_tl[1] > 200 && t_tl[2] < 50,
            "t_tl={t_tl:?}"
        );
        assert!(
            t_br[0] > 200 && t_br[1] < 50 && t_br[2] < 50,
            "t_br={t_br:?}"
        );
    }

    #[test]
    fn warp_grid_rejects_bad_grid_length_and_out_of_bounds_grid() {
        let jpg = synthetic_quadrant_jpeg(64, 64);
        // Wrong length
        assert!(warp_grid(&jpg, &[(0.0, 0.0); 3], 2, 20.0, 2.0).is_err());
        // Grid size < 2
        assert!(warp_grid(&jpg, &[(0.0, 0.0)], 1, 20.0, 2.0).is_err());
        // Non-finite coordinate
        assert!(
            warp_grid(
                &jpg,
                &[(0.0, 0.0), (f64::NAN, 0.0), (0.0, 10.0), (10.0, 10.0)],
                2,
                20.0,
                2.0
            )
            .is_err()
        );
        // Zero overlap with 64x64 image
        let oob = linear_grid(2, 2, 100.0, 100.0, 200.0, 200.0);
        assert!(warp_grid(&jpg, &oob, 2, 20.0, 2.0).is_err());
        // 1x1 image too small to warp
        let tiny = encode_jpeg(&RgbImage::new(1, 1), 90).expect("encode 1x1");
        let unit = linear_grid(2, 2, 0.0, 0.0, 1.0, 1.0);
        assert!(warp_grid(&tiny, &unit, 2, 20.0, 2.0).is_err());
    }
}
