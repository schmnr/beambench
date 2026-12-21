//! Convolution filters for raster images (sharpen, edge enhance).

use image::GrayImage;

/// Apply unsharp-mask sharpening to a grayscale image.
///
/// Uses a 3×3 kernel: center = 1 + 4*amount, cross neighbors = -amount.
/// `amount` of 0.0 is a no-op, 1.0 is normal sharpening, 2.0 is strong.
pub fn sharpen(img: &mut GrayImage, amount: f64) {
    sharpen_with_alpha(img, amount, None);
}

/// Treat uncovered neighbors like an image boundary. A partially covered
/// neighbor contributes only its share of the contrast with the center.
pub(crate) fn sharpen_with_alpha(img: &mut GrayImage, amount: f64, alpha: Option<&GrayImage>) {
    if amount <= 0.0 {
        return;
    }
    let src = img.clone();
    let (width, height) = img.dimensions();
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let center = f64::from(pixel[0]);
        let sample = |x, y| {
            let value = f64::from(src.get_pixel(x, y)[0]);
            match alpha {
                None => value,
                Some(mask) => center + (value - center) * f64::from(mask.get_pixel(x, y)[0]) / 255.,
            }
        };
        let neighbors = sample(x, y.saturating_sub(1))
            + sample(x, (y + 1).min(height - 1))
            + sample(x.saturating_sub(1), y)
            + sample((x + 1).min(width - 1), y);
        let val = center * (1.0 + 4.0 * amount) - neighbors * amount;
        pixel[0] = val.clamp(0.0, 255.0) as u8;
    }
}

/// Apply edge-enhance filter by adding a Laplacian to the original image.
///
/// Kernel: [ 0, -1,  0 ]
///         [-1,  4, -1 ]
///         [ 0, -1,  0 ]
///
/// The result is original + laplacian, clamped to 0–255.
pub fn edge_enhance(img: &mut GrayImage) {
    sharpen(img, 1.0);
}

/// Apply unsharp mask with configurable radius and amount.
///
/// The algorithm:
/// 1. If denoise > 0, apply selective Gaussian blur to smooth areas first
/// 2. Create a blurred copy using box blur approximation of Gaussian with the given radius
/// 3. For each pixel: result = original + amount * (original - blurred)
///
/// `radius`: spread of the blur (in pixels). 0 = no-op.
/// `amount`: strength of the sharpening. 0 = no-op, 1.0 = normal, 2.0 = strong.
/// `denoise`: noise reduction strength. 0 = off.
pub fn unsharp_mask(img: &mut GrayImage, radius: f64, amount: f64, denoise: f64) {
    unsharp_mask_with_alpha(img, radius, amount, denoise, None);
}

pub(crate) fn unsharp_mask_with_alpha(
    img: &mut GrayImage,
    radius: f64,
    amount: f64,
    denoise: f64,
    alpha: Option<&GrayImage>,
) {
    if radius <= 0.0 || amount <= 0.0 {
        return;
    }

    // Step 1: Optional denoise pass (Gaussian blur on smooth areas)
    if denoise > 0.0 {
        denoise_smooth_areas(img, denoise, alpha);
    }

    // Step 2: Box blur approximation of Gaussian
    let blur_radius = radius.round().max(1.0) as usize;
    let blurred = box_blur(img, blur_radius, alpha);

    // Step 3: Unsharp mask = original + amount * (original - blurred)
    let (w, h) = img.dimensions();
    for y in 0..h {
        for x in 0..w {
            let orig = img.get_pixel(x, y)[0] as f64;
            let blur = blurred.get_pixel(x, y)[0] as f64;
            let val = orig + amount * (orig - blur);
            img.put_pixel(x, y, image::Luma([val.clamp(0.0, 255.0) as u8]));
        }
    }
}

/// Box blur approximation — faster than true Gaussian for the unsharp mask use case.
/// Applies a square averaging kernel of size (2*radius+1) × (2*radius+1).
fn box_blur(img: &GrayImage, radius: usize, alpha: Option<&GrayImage>) -> GrayImage {
    if let Some(alpha) = alpha {
        return covered_box_blur(img, alpha, radius);
    }
    let (w, h) = img.dimensions();
    let mut result = img.clone();

    // Horizontal pass
    let mut temp = GrayImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            let mut count = 0.0;
            let x_start = (x as i32 - radius as i32).max(0) as u32;
            let x_end = (x + radius as u32 + 1).min(w);
            for xi in x_start..x_end {
                sum += img.get_pixel(xi, y)[0] as f64;
                count += 1.0;
            }
            temp.put_pixel(x, y, image::Luma([(sum / count) as u8]));
        }
    }

    // Vertical pass
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            let mut count = 0.0;
            let y_start = (y as i32 - radius as i32).max(0) as u32;
            let y_end = (y + radius as u32 + 1).min(h);
            for yi in y_start..y_end {
                sum += temp.get_pixel(x, yi)[0] as f64;
                count += 1.0;
            }
            result.put_pixel(x, y, image::Luma([(sum / count) as u8]));
        }
    }

    result
}

/// Keep the weighted luminance and coverage sums until the whole square
/// has been sampled. A transparent center can still have visible diagonals.
/// Slide along the longer dimension to bound scratch space by the shorter side.
fn covered_box_blur(img: &GrayImage, alpha: &GrayImage, radius: usize) -> GrayImage {
    let (w, h) = img.dimensions();
    let width = w.min(h) as usize;
    let height = w.max(h) as usize;
    let radius = radius.min(height);
    let index = |x: usize, y: usize| {
        if w <= h {
            y * width + x
        } else {
            x * height + y
        }
    };
    let sample = |i: usize| {
        let weight = u64::from(alpha.as_raw()[i]);
        (u64::from(img.as_raw()[i]) * weight, weight)
    };
    let mut columns = vec![(0u64, 0u64); width];
    let mut result = GrayImage::new(w, h);
    let mut bottom = 0;
    for y in 0..height {
        let end = (y + radius + 1).min(height);
        for (x, (sum, weight)) in columns.iter_mut().enumerate() {
            if y > radius {
                let (s, a) = sample(index(x, y - radius - 1));
                *sum -= s;
                *weight -= a;
            }
            for row in bottom..end {
                let (s, a) = sample(index(x, row));
                *sum += s;
                *weight += a;
            }
        }
        bottom = end;
        let (mut sum, mut weight) = (0u64, 0u64);
        let mut right = 0;
        for x in 0..width {
            if x > radius {
                let (s, a) = columns[x - radius - 1];
                sum -= s;
                weight -= a;
            }
            let end = (x + radius + 1).min(width);
            for &(s, a) in &columns[right..end] {
                sum += s;
                weight += a;
            }
            right = end;
            result.as_mut()[index(x, y)] = sum.checked_div(weight).unwrap_or(0) as u8;
        }
    }
    result
}

/// Selective denoise: blur smooth areas while preserving edges.
/// Uses local variance to detect smooth areas, then applies blur only there.
fn denoise_smooth_areas(img: &mut GrayImage, strength: f64, alpha: Option<&GrayImage>) {
    let (w, h) = img.dimensions();
    let src = img.clone();
    let blurred = box_blur(&src, 1, alpha);
    let variance_threshold = 20.0 * (1.0 + strength); // higher strength → more aggressive

    for y in 0..h {
        for x in 0..w {
            // Compute local variance in 3x3 neighborhood
            let mut sum = 0.0;
            let mut sum_sq = 0.0;
            let mut count = 0.0;
            for dy in -1..=1i32 {
                for dx in -1..=1i32 {
                    let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                    let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as u32;
                    let v = src.get_pixel(nx, ny)[0] as f64;
                    let weight = alpha.map_or(1., |mask| f64::from(mask.get_pixel(nx, ny)[0]));
                    sum += weight * v;
                    sum_sq += weight * v * v;
                    count += weight;
                }
            }
            if count == 0. {
                continue;
            }
            let mean = sum / count;
            let variance = (sum_sq / count) - mean * mean;

            if variance < variance_threshold {
                // Smooth area — blend toward blurred
                let orig = src.get_pixel(x, y)[0] as f64;
                let blur = blurred.get_pixel(x, y)[0] as f64;
                let blend = strength.min(1.0);
                let val = orig * (1.0 - blend) + blur * blend;
                img.put_pixel(x, y, image::Luma([val.clamp(0.0, 255.0) as u8]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    #[test]
    fn masked_blur_counts_diagonals_and_preserves_symmetry() {
        let mut img = GrayImage::from_raw(2, 2, vec![0, 100, 100, 0]).unwrap();
        let mask = GrayImage::from_raw(2, 2, vec![255, 255, 255, 0]).unwrap();
        assert_eq!(covered_box_blur(&img, &mask, 1).as_raw(), &[66; 4]);
        unsharp_mask_with_alpha(&mut img, 1., 1., 0., Some(&mask));
        assert_eq!(img.as_raw(), &[0, 134, 134, 0]);
    }

    #[test]
    fn masked_blur_matches_a_direct_weighted_average_in_both_orientations() {
        for (w, h) in [(3, 7), (7, 3)] {
            let img =
                GrayImage::from_fn(w, h, |x, y| image::Luma([((x * 53 + y * 17) % 256) as u8]));
            let mask = GrayImage::from_fn(w, h, |x, y| {
                image::Luma([[0, 128, 255][((x + 2 * y) % 3) as usize]])
            });
            for radius in [0, 1, 2, 10] {
                let expected = GrayImage::from_fn(w, h, |x, y| {
                    let mut sum = 0u64;
                    let mut weight = 0u64;
                    for row in y.saturating_sub(radius)..=(y + radius).min(h - 1) {
                        for col in x.saturating_sub(radius)..=(x + radius).min(w - 1) {
                            let a = u64::from(mask.get_pixel(col, row)[0]);
                            sum += a * u64::from(img.get_pixel(col, row)[0]);
                            weight += a;
                        }
                    }
                    image::Luma([sum.checked_div(weight).unwrap_or(0) as u8])
                });
                assert_eq!(covered_box_blur(&img, &mask, radius as usize), expected);
            }
        }
    }

    #[test]
    fn sharpen_noop_at_zero() {
        let mut img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let original = img.clone();
        sharpen(&mut img, 0.0);
        assert_eq!(img, original);
    }

    #[test]
    fn sharpen_increases_edge_contrast() {
        // Create an image with an edge: left half dark, right half bright
        let mut img = GrayImage::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                let val = if x < 2 { 50u8 } else { 200u8 };
                img.put_pixel(x, y, Luma([val]));
            }
        }
        let before_dark = img.get_pixel(1, 2)[0]; // dark side near edge
        let before_bright = img.get_pixel(2, 2)[0]; // bright side near edge

        sharpen(&mut img, 1.0);

        let after_dark = img.get_pixel(1, 2)[0];
        let after_bright = img.get_pixel(2, 2)[0];

        // After sharpening, the contrast at the edge should increase
        let before_diff = before_bright as i32 - before_dark as i32;
        let after_diff = after_bright as i32 - after_dark as i32;
        assert!(
            after_diff > before_diff,
            "Edge contrast should increase: before={before_diff}, after={after_diff}"
        );
    }

    #[test]
    fn edge_enhance_detects_edges() {
        // Uniform image should not change much
        let mut uniform = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let before = uniform.get_pixel(2, 2)[0];
        edge_enhance(&mut uniform);
        let after = uniform.get_pixel(2, 2)[0];
        // Center pixel of uniform region should stay the same (laplacian ≈ 0)
        assert!(
            (after as i32 - before as i32).unsigned_abs() <= 1,
            "Uniform region should barely change: before={before}, after={after}"
        );
    }

    #[test]
    fn sharpen_uniform_image_unchanged() {
        let mut img = GrayImage::from_pixel(8, 8, Luma([100u8]));
        sharpen(&mut img, 1.5);
        // All inner pixels of uniform image should remain 100
        for y in 1..7 {
            for x in 1..7 {
                assert_eq!(img.get_pixel(x, y)[0], 100);
            }
        }
    }

    #[test]
    fn unsharp_mask_noop_at_zero() {
        let mut img = GrayImage::from_pixel(8, 8, Luma([128u8]));
        let original = img.clone();
        unsharp_mask(&mut img, 0.0, 1.0, 0.0);
        assert_eq!(img, original, "radius=0 should be no-op");

        let mut img2 = GrayImage::from_pixel(8, 8, Luma([128u8]));
        unsharp_mask(&mut img2, 1.0, 0.0, 0.0);
        assert_eq!(img2, original, "amount=0 should be no-op");
    }

    #[test]
    fn unsharp_mask_increases_edge_contrast() {
        let mut img = GrayImage::new(20, 20);
        for y in 0..20 {
            for x in 0..20 {
                let val = if x < 10 { 50u8 } else { 200u8 };
                img.put_pixel(x, y, Luma([val]));
            }
        }
        let before_dark = img.get_pixel(9, 10)[0]; // dark side near edge
        let before_bright = img.get_pixel(10, 10)[0]; // bright side near edge

        unsharp_mask(&mut img, 2.0, 1.5, 0.0);

        let after_dark = img.get_pixel(9, 10)[0];
        let after_bright = img.get_pixel(10, 10)[0];
        let before_diff = before_bright as i32 - before_dark as i32;
        let after_diff = after_bright as i32 - after_dark as i32;
        assert!(
            after_diff > before_diff,
            "Edge contrast should increase: before={before_diff}, after={after_diff}"
        );
    }

    #[test]
    fn unsharp_mask_uniform_unchanged() {
        let mut img = GrayImage::from_pixel(10, 10, Luma([100u8]));
        unsharp_mask(&mut img, 3.0, 1.0, 0.0);
        // Uniform image: original - blurred = 0, so result should be unchanged
        for y in 2..8 {
            for x in 2..8 {
                assert_eq!(
                    img.get_pixel(x, y)[0],
                    100,
                    "Uniform pixel should not change"
                );
            }
        }
    }

    #[test]
    fn unsharp_mask_with_denoise() {
        // Just verify it doesn't panic and produces a valid image
        let mut img = GrayImage::new(20, 20);
        for y in 0..20 {
            for x in 0..20 {
                img.put_pixel(x, y, Luma([((x * 13 + y * 7) % 256) as u8]));
            }
        }
        unsharp_mask(&mut img, 2.0, 1.0, 0.5);
        // Should not panic, all pixels should be valid
        for y in 0..20 {
            for x in 0..20 {
                let _ = img.get_pixel(x, y)[0]; // Just ensure valid
            }
        }
    }
}
