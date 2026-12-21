//! Main raster processing pipeline.

use crate::{
    adjust::apply_adjustments,
    decode::{decode_image, decode_image_with_alpha, split_engraving_gray_alpha},
    dither::{
        apply_threshold, atkinson, floyd_steinberg, halftone_dither, jarvis, newsprint_dither,
        ordered_dither, sierra, sketch_dither, stucki,
    },
    error::RasterError,
    transform::{scale_to_target, scale_to_target_with_alpha},
    types::{ProcessedRaster, RasterPixelFormat, RasterProcessingParams},
};
use beambench_common::RasterMode;

/// Process raster image from source bytes to laser-engravable data.
///
/// Pipeline steps:
/// 1. Validate input parameters
/// 2. Decode image from source bytes
/// 3. Calculate target dimensions from bounds and DPI
/// 4. Scale image to target dimensions
/// 5. Apply image adjustments (brightness, contrast, gamma, invert)
/// 6. Convert to output format based on mode
///
/// # Errors
///
/// Returns `RasterError::InvalidDimensions` if bounds or DPI are invalid.
/// Returns `RasterError::DecodeError` if image cannot be decoded.
/// Returns `RasterError::EmptyImage` if decoded image is empty.
/// Process raster with optional staged image cache for slider responsiveness.
/// When `scaled_cache` is provided, decoded+scaled images are cached so that
/// adjustment-only changes (brightness, contrast, gamma) skip the expensive
/// decode+scale stages.
pub fn process_raster_with_cache(
    params: RasterProcessingParams,
    scaled_cache: Option<&crate::cache::ScaledImageCache>,
) -> Result<ProcessedRaster, RasterError> {
    process_raster_inner(params, scaled_cache)
}

pub fn process_raster(params: RasterProcessingParams) -> Result<ProcessedRaster, RasterError> {
    process_raster_inner(params, None)
}

/// The pixel grid a request is scaled to.
pub(crate) struct TargetGrid {
    pub width_px: u32,
    pub height_px: u32,
    pub line_interval_mm: f64,
}

/// Refuse a request whose size or resolution cannot be processed.
pub(crate) fn validate_request(params: &RasterProcessingParams) -> Result<(), RasterError> {
    let (width_mm, height_mm) = params.bounds_mm;
    if !width_mm.is_finite() || width_mm <= 0.0 {
        return Err(RasterError::InvalidDimensions(
            "Width must be greater than zero".to_string(),
        ));
    }
    if !height_mm.is_finite() || height_mm <= 0.0 {
        return Err(RasterError::InvalidDimensions(
            "Height must be greater than zero".to_string(),
        ));
    }
    if params.dpi == 0 {
        return Err(RasterError::InvalidDimensions(
            "DPI must be greater than zero".to_string(),
        ));
    }
    Ok(())
}

/// The grid a validated request scales to. Shared with the height map
/// builder so both always agree on size.
pub(crate) fn target_grid(params: &RasterProcessingParams) -> Result<TargetGrid, RasterError> {
    let (width_mm, height_mm) = params.bounds_mm;
    let width_px = (width_mm / 25.4 * params.dpi as f64).round() as u32;
    let height_px = (height_mm / 25.4 * params.dpi as f64).round() as u32;
    if u64::from(width_px) * u64::from(height_px) > 64 * 1024 * 1024 {
        return Err(RasterError::InvalidDimensions(
            "Raster exceeds the 64 megapixel processing limit. Reduce its physical size or DPI."
                .into(),
        ));
    }
    Ok(TargetGrid {
        width_px,
        height_px,
        line_interval_mm: 25.4 / params.dpi as f64,
    })
}

fn process_raster_inner(
    params: RasterProcessingParams,
    scaled_cache: Option<&crate::cache::ScaledImageCache>,
) -> Result<ProcessedRaster, RasterError> {
    // As in the planner, slicing takes precedence over an old pass-through flag.
    if params.mode == RasterMode::DepthMap {
        return Ok(crate::build_height_map(&params)?.preview());
    }
    validate_request(&params)?;
    let (width_mm, height_mm) = params.bounds_mm;

    // Pass-through mode: decode only, no rescale, no adjustments, no saturation, threshold to binary
    if params.pass_through {
        let img = decode_image(&params.source_bytes)?;
        let native_w = img.width();
        let native_h = img.height();
        let x_pixel_mm = if native_w > 0 {
            width_mm / native_w as f64
        } else {
            25.4 / params.dpi as f64
        };
        let line_interval_mm = if native_h > 0 {
            height_mm / native_h as f64
        } else {
            25.4 / params.dpi as f64
        };
        let data = apply_threshold(&img, params.adjustments.threshold);
        return Ok(ProcessedRaster {
            width_px: native_w,
            height_px: native_h,
            line_interval_mm,
            x_pixel_mm,
            format: RasterPixelFormat::Binary,
            data,
        });
    }

    // 2-4. Decode + scale (cached when scaled_cache is provided)
    let TargetGrid {
        width_px: target_w_px,
        height_px: target_h_px,
        line_interval_mm,
    } = target_grid(&params)?;

    let scaled_key = scaled_cache.map(|_| crate::cache::scaled_image_key(&params));
    let cached_scaled = scaled_key
        .as_deref()
        .and_then(|k| scaled_cache.and_then(|c| c.get(k)));

    let (scaled, scaled_alpha) = if let Some(arc) = cached_scaled {
        (arc.image.clone(), arc.alpha.clone())
    } else {
        // Decode image (with saturation pre-processing if needed), keeping any
        // alpha channel separate so tone adjustments and invert never darken or
        // burn transparent background pixels.
        let (img, alpha) = if (params.adjustments.saturation - 1.0).abs() > f64::EPSILON {
            use crate::adjust::saturation_adjust;
            use crate::decode::decode_image_rgba;
            let rgba = decode_image_rgba(&params.source_bytes)?;
            let saturated = saturation_adjust(&rgba, params.adjustments.saturation);
            split_engraving_gray_alpha(&image::DynamicImage::ImageRgba8(saturated))
        } else {
            decode_image_with_alpha(&params.source_bytes)?
        };

        // Scale to target dimensions
        let (result, result_alpha) = match alpha {
            Some(alpha) => {
                let (scaled_img, scaled_a) =
                    scale_to_target_with_alpha(&img, &alpha, target_w_px, target_h_px);
                (scaled_img, Some(scaled_a))
            }
            None => (scale_to_target(&img, target_w_px, target_h_px), None),
        };

        // Cache for future slider drags
        if let (Some(cache), Some(key)) = (scaled_cache, scaled_key.as_deref()) {
            cache.insert(
                key.to_string(),
                std::sync::Arc::new(crate::cache::ScaledImage {
                    image: result.clone(),
                    alpha: result_alpha.clone(),
                    target_w: target_w_px,
                    target_h: target_h_px,
                }),
            );
        }

        (result, result_alpha)
    };

    // 5. Apply adjustments
    let mut adjusted = scaled;
    apply_adjustments(&mut adjusted, &params.adjustments);

    // 5b. Apply convolution filters (sharpen, edge enhance)
    if params.adjustments.sharpen > 0.0 {
        crate::filters::sharpen_with_alpha(
            &mut adjusted,
            params.adjustments.sharpen,
            scaled_alpha.as_ref(),
        );
    }
    if params.adjustments.edge_enhance {
        crate::filters::sharpen_with_alpha(&mut adjusted, 1.0, scaled_alpha.as_ref());
    }
    if params.adjustments.enhance_radius > 0.0 && params.adjustments.enhance_amount > 0.0 {
        crate::filters::unsharp_mask_with_alpha(
            &mut adjusted,
            params.adjustments.enhance_radius,
            params.adjustments.enhance_amount,
            params.adjustments.enhance_denoise,
            scaled_alpha.as_ref(),
        );
    }

    // 5c. Apply layer-level invert (negative image) after all adjustments
    // and before dithering. Per-object invert lives in adjustments.invert
    // and is already applied by apply_adjustments above.
    if params.invert {
        for pixel in adjusted.as_mut() {
            *pixel = 255 - *pixel;
        }
    }

    // 5d. Composite onto white (no engraving) using the preserved alpha mask
    // so transparent pixels never burn after inversion or tone adjustments,
    // and feathered edges fade cleanly into unburned material.
    if let Some(alpha) = &scaled_alpha {
        for (pixel, &a) in adjusted.as_mut().iter_mut().zip(alpha.as_raw().iter()) {
            let luma = u16::from(*pixel);
            let alpha = u16::from(a);
            *pixel = ((luma * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
    }

    // 6. Convert to output format based on mode
    let (format, mut data) = match params.mode {
        RasterMode::DepthMap => unreachable!("depth preview uses the height map"),
        RasterMode::Grayscale => {
            let data = adjusted.as_raw().clone();
            (RasterPixelFormat::Grayscale8, data)
        }
        RasterMode::Threshold => {
            let data = apply_threshold(&adjusted, params.adjustments.threshold);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::FloydSteinberg => {
            let data = floyd_steinberg(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::OrderedDither => {
            let data = ordered_dither(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Stucki => {
            let data = stucki(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Jarvis => {
            let data = jarvis(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Sierra => {
            let data = sierra(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Atkinson => {
            let data = atkinson(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Halftone => {
            let cell_size = params
                .dpi
                .checked_div(params.halftone_cells_per_inch)
                .unwrap_or(params.dpi / 10)
                .max(1);
            let data = halftone_dither(&adjusted, cell_size, params.halftone_angle_deg);
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Newsprint => {
            let data = newsprint_dither(
                &adjusted,
                params.newsprint_angle_deg,
                params.newsprint_frequency.max(1.0),
                params.dpi,
            );
            (RasterPixelFormat::Binary, data)
        }
        RasterMode::Sketch => {
            let data = sketch_dither(&adjusted);
            (RasterPixelFormat::Binary, data)
        }
    };

    // Neighborhood dithers (especially Sketch and Newsprint) can turn
    // even white pixels black. Enforce source coverage on the final bits.
    if format == RasterPixelFormat::Binary
        && let Some(alpha) = scaled_alpha
    {
        let width = alpha.width() as usize;
        let stride = width.div_ceil(8);
        for (row, mask) in data
            .chunks_exact_mut(stride)
            .zip(alpha.as_raw().chunks_exact(width))
        {
            for (x, &coverage) in mask.iter().enumerate() {
                if coverage == 0 {
                    row[x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
    }

    Ok(ProcessedRaster {
        width_px: target_w_px,
        height_px: target_h_px,
        line_interval_mm,
        x_pixel_mm: line_interval_mm,
        format,
        data,
    })
}

/// Generate crosshatch line coordinates at given angle.
///
/// Returns (start_x, start_y, end_x, end_y) tuples for each line.
/// Lines are spaced by line_spacing pixels.
pub fn crosshatch_lines(
    width_px: u32,
    height_px: u32,
    line_spacing: u32,
    angle_deg: f64,
) -> Vec<(u32, u32, u32, u32)> {
    let mut lines = Vec::new();

    let angle_rad = angle_deg.to_radians();
    let cos_a = angle_rad.cos();
    let sin_a = angle_rad.sin();

    // For simplicity, we'll generate horizontal lines and rotate them
    // Number of lines based on spacing
    let num_lines = (height_px as f64 / line_spacing as f64).ceil() as u32;

    for i in 0..num_lines {
        let y = i * line_spacing;
        if y >= height_px {
            break;
        }

        // Line endpoints in original space
        let x1 = 0;
        let y1 = y;
        let x2 = width_px.saturating_sub(1);
        let y2 = y;

        // Rotate around image center
        let cx = width_px as f64 / 2.0;
        let cy = height_px as f64 / 2.0;

        let x1f = x1 as f64 - cx;
        let y1f = y1 as f64 - cy;
        let x2f = x2 as f64 - cx;
        let y2f = y2 as f64 - cy;

        let rx1 = x1f * cos_a - y1f * sin_a + cx;
        let ry1 = x1f * sin_a + y1f * cos_a + cy;
        let rx2 = x2f * cos_a - y2f * sin_a + cx;
        let ry2 = x2f * sin_a + y2f * cos_a + cy;

        // Clamp to image bounds
        let rx1 = rx1.clamp(0.0, width_px as f64 - 1.0) as u32;
        let ry1 = ry1.clamp(0.0, height_px as f64 - 1.0) as u32;
        let rx2 = rx2.clamp(0.0, width_px as f64 - 1.0) as u32;
        let ry2 = ry2.clamp(0.0, height_px as f64 - 1.0) as u32;

        lines.push((rx1, ry1, rx2, ry2));
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::RasterAdjustments;
    use image::{GrayImage, ImageEncoder, Luma};

    /// Helper to create a PNG byte array from a GrayImage.
    fn encode_png(img: &GrayImage) -> Vec<u8> {
        let mut bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::L8,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn rejects_nonfinite_and_oversized_targets_before_decoding() {
        for bounds in [
            (f64::NAN, 1.0),
            (1.0, f64::INFINITY),
            (1000000.0, 1000000.0),
        ] {
            let params = RasterProcessingParams {
                source_bytes: vec![],
                bounds_mm: bounds,
                dpi: 300,
                mode: RasterMode::Grayscale,
                adjustments: RasterAdjustments::default(),
                pass_through: false,
                halftone_cells_per_inch: 10,
                halftone_angle_deg: 0.0,
                newsprint_angle_deg: 45.0,
                newsprint_frequency: 10.0,
                invert: false,
            };
            assert!(matches!(
                process_raster(params),
                Err(RasterError::InvalidDimensions(_))
            ));
        }
    }

    #[test]
    fn a_depth_image_is_shown_without_tone_adjustments() {
        let source = GrayImage::from_fn(4, 1, |x, _| Luma([40 + 50 * x as u8]));
        let shown = |adjustments: RasterAdjustments, invert: bool| {
            process_raster(RasterProcessingParams {
                source_bytes: encode_png(&source),
                bounds_mm: (25.4, 6.35),
                dpi: 4,
                mode: RasterMode::DepthMap,
                adjustments,
                pass_through: false,
                halftone_cells_per_inch: 10,
                halftone_angle_deg: 0.0,
                newsprint_angle_deg: 45.0,
                newsprint_frequency: 10.0,
                invert,
            })
            .unwrap()
            .data
        };
        let plain = shown(RasterAdjustments::default(), false);
        assert_eq!(plain, vec![40, 90, 140, 190]);
        // Adjustments left over from another mode are not part of the
        // engraving, so the canvas must not show them either.
        let leftover = RasterAdjustments {
            brightness: 0.4,
            contrast: 0.5,
            gamma: 1.8,
            sharpen: 1.0,
            saturation: 0.5,
            edge_enhance: true,
            ..RasterAdjustments::default()
        };
        assert_eq!(shown(leftover, false), plain);
        // The two inverts still cancel, as they do when the picture is sliced.
        let negative: Vec<u8> = plain.iter().map(|value| 255 - value).collect();
        assert_eq!(shown(RasterAdjustments::default(), true), negative);
        let both = RasterAdjustments {
            invert: true,
            ..RasterAdjustments::default()
        };
        assert_eq!(shown(both.clone(), true), plain);
        assert_eq!(shown(both, false), negative);
    }

    #[test]
    fn transparent_pixels_stay_white_with_and_without_saturation() {
        use image::ImageEncoder;
        let rgba = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0]));
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(rgba.as_raw(), 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        for saturation in [1.0, 0.5] {
            let adjustments = RasterAdjustments {
                saturation,
                ..RasterAdjustments::default()
            };
            let result = process_raster(RasterProcessingParams {
                source_bytes: bytes.clone(),
                bounds_mm: (25.4, 25.4),
                dpi: 2,
                mode: RasterMode::Grayscale,
                adjustments,
                pass_through: false,
                halftone_cells_per_inch: 10,
                halftone_angle_deg: 0.0,
                newsprint_angle_deg: 45.0,
                newsprint_frequency: 10.0,
                invert: false,
            })
            .unwrap();
            assert!(
                result.data.iter().all(|&pixel| pixel == 255),
                "transparent burned at saturation {saturation}: {:?}",
                result.data
            );
        }
    }

    #[test]
    fn full_pipeline_white_png_grayscale_mode() {
        let img = GrayImage::from_pixel(2, 2, Luma([255u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4), // 1 inch x 1 inch
            dpi: 2,                  // 2x2 pixels
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 2);
        assert_eq!(result.height_px, 2);
        assert_eq!(result.format, RasterPixelFormat::Grayscale8);
        assert_eq!(result.data.len(), 4); // 2x2 pixels
        assert!(result.line_interval_mm > 0.0);
    }

    #[test]
    fn full_pipeline_threshold_mode() {
        let img = GrayImage::from_pixel(2, 2, Luma([255u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 2,
            mode: RasterMode::Threshold,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 2);
        assert_eq!(result.height_px, 2);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        // 2 pixels per row = 1 byte, 2 rows = 2 bytes
        assert_eq!(result.data.len(), 2);
    }

    #[test]
    fn full_pipeline_floyd_steinberg_mode() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::FloydSteinberg,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        assert_eq!(result.data.len(), 4); // 4 pixels per row = 1 byte, 4 rows
    }

    #[test]
    fn full_pipeline_ordered_dither_mode() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::OrderedDither,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        assert_eq!(result.data.len(), 4);
    }

    #[test]
    fn invalid_bytes_returns_decode_error() {
        let params = RasterProcessingParams {
            source_bytes: vec![0xFF, 0xD8, 0xFF], // Invalid image
            bounds_mm: (25.4, 25.4),
            dpi: 10,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params);
        assert!(result.is_err());
        match result {
            Err(RasterError::DecodeError(_)) => {}
            _ => panic!("Expected DecodeError"),
        }
    }

    #[test]
    fn zero_width_returns_invalid_dimensions() {
        let img = GrayImage::from_pixel(2, 2, Luma([255u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (0.0, 25.4),
            dpi: 10,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params);
        assert!(result.is_err());
        match result {
            Err(RasterError::InvalidDimensions(_)) => {}
            _ => panic!("Expected InvalidDimensions"),
        }
    }

    #[test]
    fn zero_height_returns_invalid_dimensions() {
        let img = GrayImage::from_pixel(2, 2, Luma([255u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 0.0),
            dpi: 10,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params);
        assert!(result.is_err());
        match result {
            Err(RasterError::InvalidDimensions(_)) => {}
            _ => panic!("Expected InvalidDimensions"),
        }
    }

    #[test]
    fn zero_dpi_returns_invalid_dimensions() {
        let img = GrayImage::from_pixel(2, 2, Luma([255u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 0,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params);
        assert!(result.is_err());
        match result {
            Err(RasterError::InvalidDimensions(_)) => {}
            _ => panic!("Expected InvalidDimensions"),
        }
    }

    #[test]
    fn all_black_threshold_produces_zero_bits() {
        let img = GrayImage::from_pixel(8, 2, Luma([0u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 8,
            mode: RasterMode::Threshold,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.format, RasterPixelFormat::Binary);
        // All pixels below threshold should produce all zeros
        for byte in &result.data {
            assert_eq!(*byte, 0x00);
        }
    }

    #[test]
    fn grayscale_mode_output_size_matches_pixels() {
        let img = GrayImage::from_pixel(10, 5, Luma([100u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 12.7), // Should result in ~10x5 at appropriate DPI
            dpi: 10,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.format, RasterPixelFormat::Grayscale8);
        // Grayscale8 should have width_px * height_px bytes
        assert_eq!(
            result.data.len(),
            (result.width_px * result.height_px) as usize
        );
    }

    #[test]
    fn line_interval_calculated_correctly() {
        let img = GrayImage::from_pixel(2, 2, Luma([255u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 254, // Should give line_interval_mm = 25.4 / 254 = 0.1
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        let expected_interval = 25.4 / 254.0;
        assert!((result.line_interval_mm - expected_interval).abs() < 0.001);
    }

    #[test]
    fn adjustments_applied_before_mode_conversion() {
        let img = GrayImage::from_pixel(2, 2, Luma([100u8]));
        let bytes = encode_png(&img);

        let mut adj = RasterAdjustments::default();
        adj.brightness = 1.0; // Should make all pixels white (255)

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 2,
            mode: RasterMode::Threshold,
            adjustments: adj,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        // After brightness adjustment, all pixels should be 255, above threshold
        // So all bits should be 1
        for byte in &result.data {
            assert_eq!(*byte, 0xC0); // 2 pixels = 2 bits = 11000000 = 0xC0
        }
    }

    #[test]
    fn dimensions_calculated_from_bounds_and_dpi() {
        let img = GrayImage::from_pixel(100, 100, Luma([128u8]));
        let bytes = encode_png(&img);

        // 2 inches x 1 inch at 50 DPI should give 100x50 pixels
        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (50.8, 25.4), // 2 inches x 1 inch
            dpi: 50,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 100); // 50.8 / 25.4 * 50 = 100
        assert_eq!(result.height_px, 50); // 25.4 / 25.4 * 50 = 50
    }

    #[test]
    fn crosshatch_lines_zero_degrees_horizontal() {
        let lines = crosshatch_lines(100, 50, 10, 0.0);
        // Should have ~5 lines (50 / 10)
        assert_eq!(lines.len(), 5);

        // First line should be at y=0
        assert_eq!(lines[0].1, 0);
        assert_eq!(lines[0].3, 0);
    }

    #[test]
    fn crosshatch_lines_ninety_degrees_vertical() {
        let lines = crosshatch_lines(100, 50, 10, 90.0);
        assert!(lines.len() > 0);
        // Lines should exist (exact count depends on rotation)
    }

    #[test]
    fn crosshatch_lines_returns_correct_count() {
        let lines = crosshatch_lines(100, 100, 20, 0.0);
        // 100 / 20 = 5 lines
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn crosshatch_lines_small_spacing() {
        let lines = crosshatch_lines(50, 50, 5, 0.0);
        // 50 / 5 = 10 lines
        assert_eq!(lines.len(), 10);
    }

    #[test]
    fn crosshatch_lines_clamped_to_bounds() {
        let lines = crosshatch_lines(100, 100, 10, 0.0);
        for (x1, y1, x2, y2) in lines {
            assert!(x1 < 100);
            assert!(y1 < 100);
            assert!(x2 < 100);
            assert!(y2 < 100);
        }
    }

    #[test]
    fn full_pipeline_stucki_mode() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Stucki,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        assert_eq!(result.data.len(), 4);
    }

    #[test]
    fn full_pipeline_jarvis_mode() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Jarvis,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        assert_eq!(result.data.len(), 4);
    }

    #[test]
    fn full_pipeline_sierra_mode() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Sierra,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        assert_eq!(result.data.len(), 4);
    }

    #[test]
    fn full_pipeline_atkinson_mode() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Atkinson,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Binary);
        assert_eq!(result.data.len(), 4);
    }

    #[test]
    fn saturation_one_identical_to_no_saturation() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let mut adj = RasterAdjustments::default();
        adj.saturation = 1.0;

        let params = RasterProcessingParams {
            source_bytes: bytes.clone(),
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: adj,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };
        let result_with = process_raster(params).unwrap();

        let params_default = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };
        let result_without = process_raster(params_default).unwrap();

        assert_eq!(result_with.data, result_without.data);
    }

    #[test]
    fn saturation_zero_desaturates() {
        // Use an RGBA PNG so saturation adjustment has an effect
        use image::{Rgba, RgbaImage};
        let mut rgba = RgbaImage::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                rgba.put_pixel(x, y, Rgba([255, 0, 0, 255])); // Pure red
            }
        }
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        image::ImageEncoder::write_image(
            encoder,
            rgba.as_raw(),
            4,
            4,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();

        let mut adj = RasterAdjustments::default();
        adj.saturation = 0.0; // Full desaturation

        let params = RasterProcessingParams {
            source_bytes: buf,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: adj,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };
        let result = process_raster(params).unwrap();
        // After desaturation, all pixels should be the same gray value
        let first = result.data[0];
        for &v in &result.data {
            assert_eq!(
                v, first,
                "All pixels should be same gray after desaturation"
            );
        }
    }

    #[test]
    fn full_pipeline_with_sharpen() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let mut adj = RasterAdjustments::default();
        adj.sharpen = 1.0;

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: adj,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Grayscale8);
    }

    #[test]
    fn full_pipeline_with_edge_enhance() {
        let img = GrayImage::from_pixel(4, 4, Luma([128u8]));
        let bytes = encode_png(&img);

        let mut adj = RasterAdjustments::default();
        adj.edge_enhance = true;

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: adj,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.width_px, 4);
        assert_eq!(result.height_px, 4);
        assert_eq!(result.format, RasterPixelFormat::Grayscale8);
    }

    #[test]
    fn layer_level_invert_negates_grayscale_pixels() {
        // A uniform mid-grey image (64) should become (255 - 64 = 191)
        // after layer-level invert.
        let img = GrayImage::from_pixel(3, 3, Luma([64u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 3,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: true,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.format, RasterPixelFormat::Grayscale8);
        // Every pixel should now be inverted from 64 to 191.
        for &p in result.data.iter() {
            assert_eq!(p, 191, "layer invert should map 64 -> 191");
        }
    }

    #[test]
    fn layer_level_invert_does_not_touch_pass_through() {
        // Pass-through mode skips rescale/adjustments AND layer-level
        // invert (which is applied inside the adjustments path). The
        // layer-level invert flag must be ignored here.
        let img = GrayImage::from_pixel(2, 2, Luma([0u8]));
        let bytes = encode_png(&img);

        let params = RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4),
            dpi: 2,
            mode: RasterMode::Threshold,
            adjustments: RasterAdjustments::default(),
            pass_through: true,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: true,
        };

        let result = process_raster(params).unwrap();
        assert_eq!(result.format, RasterPixelFormat::Binary);
    }

    fn alpha_artwork(pixels: &[(u8, u8)], width: u32, mode: RasterMode) -> RasterProcessingParams {
        let height = pixels.len() as u32 / width;
        let rgba: Vec<u8> = pixels.iter().flat_map(|&(c, a)| [c, c, c, a]).collect();
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
            .unwrap();
        RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (
                25.4 * f64::from(width) / 100.,
                25.4 * f64::from(height) / 100.,
            ),
            dpi: 100,
            mode,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.,
            newsprint_angle_deg: 45.,
            newsprint_frequency: 10.,
            invert: false,
        }
    }

    #[test]
    fn binary_modes_never_mark_transparent_pixels_after_dithering() {
        use RasterMode::*;
        // Two padded rows with an edge across the byte boundary.
        let mut pixels = [(255, 0); 22];
        for i in [3, 4, 7, 8, 11, 18, 21] {
            pixels[i] = (255, 255);
        }
        let cache = crate::cache::ScaledImageCache::new(2);
        for mode in [
            Sketch,
            Newsprint,
            Halftone,
            Threshold,
            FloydSteinberg,
            OrderedDither,
            Atkinson,
            Stucki,
            Jarvis,
            Sierra,
        ] {
            let mut params = alpha_artwork(&pixels, 11, mode);
            params.invert = true;
            let output = process_raster_with_cache(params, Some(&cache)).unwrap();
            let mut marks = 0;
            for (i, &(_, alpha)) in pixels.iter().enumerate() {
                let x = i % 11;
                let bit = output.data[i / 11 * 2 + x / 8] & (0x80 >> (x % 8));
                if bit == 0 {
                    marks += 1;
                    assert_ne!(alpha, 0, "transparent pixel {i} marked in {mode:?}");
                }
            }
            if matches!(mode, Sketch | Newsprint | Threshold) {
                assert!(marks > 0, "no artwork left in {mode:?}");
            }
        }
        assert!(cache.hit_count() > 0);
    }

    #[test]
    fn hidden_rgb_cannot_change_visible_pixels_through_filters() {
        for adjustments in [
            RasterAdjustments {
                sharpen: 1.,
                ..Default::default()
            },
            RasterAdjustments {
                edge_enhance: true,
                ..Default::default()
            },
            RasterAdjustments {
                enhance_radius: 1.,
                enhance_amount: 1.,
                enhance_denoise: 1.,
                ..Default::default()
            },
        ] {
            for hidden in [0, 128, 255] {
                let mut params = alpha_artwork(
                    &[(hidden, 0), (128, 255), (hidden, 0)],
                    3,
                    RasterMode::Grayscale,
                );
                params.adjustments = adjustments.clone();
                assert_eq!(process_raster(params).unwrap().data, [255, 128, 255]);
            }
        }
    }

    #[test]
    fn depth_preview_tracks_sliced_passes_for_partial_alpha_and_both_inverts() {
        for width in [3, 9] {
            for (object, layer) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut params =
                    alpha_artwork(&[(0, 128), (255, 128), (255, 127)], 3, RasterMode::DepthMap);
                params.bounds_mm.0 = 25.4 * f64::from(width) / 100.;
                params.pass_through = width == 9;
                params.adjustments.invert = object;
                params.invert = layer;
                let map = crate::build_height_map(&params).unwrap();
                let preview = process_raster(params).unwrap();
                assert_eq!(preview.width_px, width);
                let mut counts = vec![0u8; width as usize];
                for pass in 1..=255 {
                    let slice = crate::slice_depth_pass(&map, pass, 255);
                    for (x, count) in counts.iter_mut().enumerate() {
                        if slice.data[x / 8] & (0x80 >> (x % 8)) == 0 {
                            *count += 1;
                        }
                    }
                }
                for (x, passes) in counts.into_iter().enumerate() {
                    assert_eq!(
                        255 - preview.data[x],
                        passes,
                        "pixel {x}, object {object}, layer {layer}"
                    );
                }
            }
        }
    }

    #[test]
    fn transparent_background_stays_unburned_when_inverted_or_darkened() {
        // 4x1 RGBA PNG:
        // x=0: transparent black (removed background)
        // x=1: transparent white (removed background)
        // x=2: opaque white (bright subject pixel — burns on dark slate when inverted)
        // x=3: half-transparent white (feathered bright edge)
        let rgba = image::RgbaImage::from_fn(4, 1, |x, _| match x {
            0 => image::Rgba([0, 0, 0, 0]),
            1 => image::Rgba([255, 255, 255, 0]),
            2 => image::Rgba([255, 255, 255, 255]),
            _ => image::Rgba([255, 255, 255, 128]),
        });
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(rgba.as_raw(), 4, 1, image::ExtendedColorType::Rgba8)
            .unwrap();

        // Object-level invert (Adjust Image -> Invert)
        let mut adj = RasterAdjustments::default();
        adj.invert = true;
        let result = process_raster(RasterProcessingParams {
            source_bytes: bytes.clone(),
            bounds_mm: (25.4, 25.4 / 4.0),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: adj,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        })
        .unwrap();
        assert_eq!(result.data[0], 255, "transparent black stays no-burn");
        assert_eq!(result.data[1], 255, "transparent white stays no-burn");
        assert_eq!(result.data[2], 0, "opaque white inverts to full burn");
        assert!(
            (126..=129).contains(&result.data[3]),
            "feathered bright edge blends halfway toward no-burn, got {}",
            result.data[3]
        );

        // Layer-level Negative Image (params.invert = true)
        let negative = process_raster(RasterProcessingParams {
            source_bytes: bytes.clone(),
            bounds_mm: (25.4, 25.4 / 4.0),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: true,
        })
        .unwrap();
        assert_eq!(negative.data, result.data);

        // Lowered brightness must not darken transparent pixels either
        let mut dark = RasterAdjustments::default();
        dark.brightness = -0.5;
        let darkened = process_raster(RasterProcessingParams {
            source_bytes: bytes,
            bounds_mm: (25.4, 25.4 / 4.0),
            dpi: 4,
            mode: RasterMode::Grayscale,
            adjustments: dark,
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        })
        .unwrap();
        assert_eq!(
            darkened.data[0], 255,
            "transparent stays white when darkened"
        );
        assert_eq!(
            darkened.data[1], 255,
            "transparent stays white when darkened"
        );
        assert!(
            darkened.data[2] < 140,
            "opaque white darkens with brightness=-0.5"
        );
    }
}
