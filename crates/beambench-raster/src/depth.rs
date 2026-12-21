//! Sliced depth engraving: a height picture is engraved in many binary
//! passes, the darkest areas the most times.
//!
//! [`build_height_map`] reads the picture at full 16-bit precision and scan
//! resolution. [`slice_depth_pass`] thresholds it into the binary raster for
//! one pass, which the planner then treats like any other binary image.

use image::{DynamicImage, GrayImage, ImageBuffer, Luma, imageops};

use crate::decode::{decode_image_oriented, to_engraving_gray16};
use crate::error::RasterError;
use crate::pipeline::{target_grid, validate_request};
use crate::types::{ProcessedRaster, RasterPixelFormat, RasterProcessingParams};

/// A height picture at scan resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightMap {
    pub width_px: u32,
    pub height_px: u32,
    /// Spacing between scan lines, in millimetres.
    pub line_interval_mm: f64,
    /// Pixel spacing along a scan line, in millimetres.
    pub x_pixel_mm: f64,
    /// Row-major heights. 0 is engraved in every pass, 65535 in none.
    pub data: Vec<u16>,
    /// Which pixels the source picture covers: a packed bitmap in the binary
    /// raster layout, set where the source is at least half opaque. `None`
    /// when the picture has no transparency.
    pub opaque: Option<Vec<u8>>,
}

impl HeightMap {
    fn row_stride(&self) -> usize {
        (self.width_px as usize).div_ceil(8)
    }

    fn is_opaque(&self, x: usize, y: usize) -> bool {
        match &self.opaque {
            Some(bits) => bits[y * self.row_stride() + x / 8] & (0x80 >> (x % 8)) != 0,
            None => true,
        }
    }

    /// Preview the same heights and coverage used by the slicer. Quantize
    /// only after the 16-bit resize, inversion and coverage decision.
    pub(crate) fn preview(&self) -> ProcessedRaster {
        let width = self.width_px.max(1) as usize;
        let mut data = Vec::with_capacity(self.data.len());
        for (y, row) in self.data.chunks(width).enumerate() {
            for (x, &height) in row.iter().enumerate() {
                data.push(if self.is_opaque(x, y) {
                    ((u32::from(height) + 128) / 257) as u8
                } else {
                    255
                });
            }
        }
        ProcessedRaster {
            width_px: self.width_px,
            height_px: self.height_px,
            line_interval_mm: self.line_interval_mm,
            x_pixel_mm: self.x_pixel_mm,
            format: RasterPixelFormat::Grayscale8,
            data,
        }
    }

    /// A binary raster that engraves the pixels `engrave` selects.
    fn binary(&self, engrave: impl Fn(u16) -> bool) -> ProcessedRaster {
        let width = self.width_px as usize;
        let stride = self.row_stride();
        // A set bit means no burn, so padding bits never engrave.
        let mut data = vec![0xFFu8; stride * self.height_px as usize];
        for (y, row) in self.data.chunks_exact(width.max(1)).enumerate() {
            for (x, value) in row.iter().enumerate() {
                if engrave(*value) && self.is_opaque(x, y) {
                    data[y * stride + x / 8] &= !(0x80 >> (x % 8));
                }
            }
        }
        ProcessedRaster {
            width_px: self.width_px,
            height_px: self.height_px,
            line_interval_mm: self.line_interval_mm,
            x_pixel_mm: self.x_pixel_mm,
            format: RasterPixelFormat::Binary,
            data,
        }
    }
}

/// Read a picture as a height map at the resolution `params` asks for.
///
/// The size matches what [`crate::process_raster`] produces for the same
/// request. Only inversion is applied; tone adjustments are not, because
/// they would change depths the picture's author chose.
///
/// # Errors
///
/// The same size and decode errors as [`crate::process_raster`].
pub fn build_height_map(params: &RasterProcessingParams) -> Result<HeightMap, RasterError> {
    validate_request(params)?;
    let grid = target_grid(params)?;
    let source = decode_image_oriented(&params.source_bytes)?;
    if source.width() == 0 || source.height() == 0 {
        return Err(RasterError::EmptyImage);
    }
    let resize = grid.width_px > 0
        && grid.height_px > 0
        && (grid.width_px, grid.height_px) != (source.width(), source.height());

    let gray = to_engraving_gray16(&source);
    let gray = if resize {
        imageops::resize(
            &gray,
            grid.width_px,
            grid.height_px,
            imageops::FilterType::Triangle,
        )
    } else {
        gray
    };
    let (width_px, height_px) = gray.dimensions();
    let mut data = gray.into_raw();
    if params.invert != params.adjustments.invert {
        for value in &mut data {
            *value = u16::MAX - *value;
        }
    }

    let opaque = source_alpha(&source).map(|alpha| {
        let alpha = if resize {
            imageops::resize(
                &alpha,
                grid.width_px,
                grid.height_px,
                imageops::FilterType::Triangle,
            )
        } else {
            alpha
        };
        let stride = (width_px as usize).div_ceil(8);
        let mut bits = vec![0u8; stride * height_px as usize];
        for (x, y, pixel) in alpha.enumerate_pixels() {
            if pixel[0] >= 128 {
                bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
        bits
    });

    Ok(HeightMap {
        width_px,
        height_px,
        line_interval_mm: grid.line_interval_mm,
        x_pixel_mm: grid.line_interval_mm,
        data,
        opaque,
    })
}

fn source_alpha(img: &DynamicImage) -> Option<GrayImage> {
    if !img.color().has_alpha() {
        return None;
    }
    let luma_alpha = img.to_luma_alpha8();
    Some(ImageBuffer::from_fn(img.width(), img.height(), |x, y| {
        Luma([luma_alpha.get_pixel(x, y).0[1]])
    }))
}

/// How many of `total` passes engrave a pixel of this height.
pub fn depth_pass_count(value: u16, total: u32) -> u32 {
    let depth = f64::from(u16::MAX - value) / f64::from(u16::MAX);
    (depth * f64::from(total)).round() as u32
}

/// The binary raster for pass `pass` of `total`, counted from 1. A pixel is
/// engraved when its height calls for at least `pass` passes, so every pass
/// lies inside the one before it.
pub fn slice_depth_pass(map: &HeightMap, pass: u32, total: u32) -> ProcessedRaster {
    if pass > total {
        return map.binary(|_| false);
    }
    // `depth_pass_count` never rises with height, so the pixels in this pass
    // are exactly those at or below the highest value that still reaches it.
    let (mut low, mut high) = (0u16, u16::MAX);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if depth_pass_count(middle, total) >= pass {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let limit = low;
    map.binary(|value| value <= limit)
}

/// A binary raster that engraves every pixel the picture covers.
pub fn whole_image_pass(map: &HeightMap) -> ProcessedRaster {
    map.binary(|_| true)
}

/// True when a binary raster engraves nothing.
pub fn is_blank(raster: &ProcessedRaster) -> bool {
    let width = raster.width_px as usize;
    let stride = width.div_ceil(8);
    if stride == 0 {
        return true;
    }
    raster
        .data
        .chunks_exact(stride)
        .all(|row| (0..width).all(|x| row[x / 8] & (0x80 >> (x % 8)) != 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::{RasterAdjustments, RasterMode};
    use image::{ImageBuffer, ImageEncoder, Luma, Rgba};

    const DPI: u32 = 254; // 0.1 mm per pixel

    fn params(png: Vec<u8>, width_px: u32, height_px: u32) -> RasterProcessingParams {
        RasterProcessingParams {
            source_bytes: png,
            bounds_mm: (f64::from(width_px) * 0.1, f64::from(height_px) * 0.1),
            dpi: DPI,
            mode: RasterMode::DepthMap,
            adjustments: RasterAdjustments::default(),
            pass_through: false,
            halftone_cells_per_inch: 10,
            halftone_angle_deg: 0.0,
            newsprint_angle_deg: 45.0,
            newsprint_frequency: 10.0,
            invert: false,
        }
    }

    fn png16(width: u32, height: u32, value: impl Fn(u32, u32) -> u16) -> Vec<u8> {
        let img: ImageBuffer<Luma<u16>, Vec<u16>> =
            ImageBuffer::from_fn(width, height, |x, y| Luma([value(x, y)]));
        let mut out = Vec::new();
        let bytes: Vec<u8> = img.as_raw().iter().flat_map(|v| v.to_be_bytes()).collect();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(&bytes, width, height, image::ExtendedColorType::L16)
            .unwrap();
        out
    }

    fn png8(width: u32, height: u32, value: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let img = image::GrayImage::from_fn(width, height, |x, y| Luma([value(x, y)]));
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(img.as_raw(), width, height, image::ExtendedColorType::L8)
            .unwrap();
        out
    }

    fn png_rgba16(pixels: &[[u16; 4]], width: u32, height: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u16>, Vec<u16>> =
            ImageBuffer::from_fn(width, height, |x, y| Rgba(pixels[(y * width + x) as usize]));
        let mut out = Vec::new();
        let bytes: Vec<u8> = img.as_raw().iter().flat_map(|v| v.to_be_bytes()).collect();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(&bytes, width, height, image::ExtendedColorType::Rgba16)
            .unwrap();
        out
    }

    fn ramp16(width: u32) -> HeightMap {
        let png = png16(width, 1, |x, _| {
            (u64::from(x) * 65535 / u64::from(width - 1)) as u16
        });
        build_height_map(&params(png, width, 1)).unwrap()
    }

    fn engraved(raster: &ProcessedRaster, x: u32, y: u32) -> bool {
        let stride = (raster.width_px as usize).div_ceil(8);
        let byte = raster.data[y as usize * stride + x as usize / 8];
        byte & (0x80 >> (x % 8)) == 0
    }

    fn engraved_pixels(raster: &ProcessedRaster) -> usize {
        (0..raster.height_px)
            .flat_map(|y| (0..raster.width_px).map(move |x| (x, y)))
            .filter(|(x, y)| engraved(raster, *x, *y))
            .count()
    }

    #[test]
    fn white_gets_no_pass_and_black_gets_every_pass() {
        assert_eq!(depth_pass_count(65535, 300), 0);
        assert_eq!(depth_pass_count(0, 300), 300);
        assert_eq!(depth_pass_count(32768, 300), 150);
    }

    #[test]
    fn a_16_bit_ramp_gives_a_distinct_area_for_each_of_1000_passes() {
        let map = ramp16(4000);
        let areas: Vec<usize> = (1..=1000)
            .map(|pass| engraved_pixels(&slice_depth_pass(&map, pass, 1000)))
            .collect();
        assert!(areas.windows(2).all(|pair| pair[0] > pair[1]), "{areas:?}");
        assert!(*areas.last().unwrap() > 0);
    }

    #[test]
    fn an_8_bit_picture_with_600_passes_slices_without_error() {
        let png = png8(256, 1, |x, _| x as u8);
        let map = build_height_map(&params(png, 256, 1)).unwrap();
        let areas: Vec<usize> = (1..=600)
            .map(|pass| engraved_pixels(&slice_depth_pass(&map, pass, 600)))
            .collect();
        assert!(areas.windows(2).all(|pair| pair[0] >= pair[1]));
        assert!(areas[0] > 0 && *areas.last().unwrap() > 0);
    }

    #[test]
    fn passes_are_nested() {
        // A fixed pseudo-random picture.
        let png = png16(64, 48, |x, y| {
            (x.wrapping_mul(2_654_435_761)
                .wrapping_add(y.wrapping_mul(40_503))
                >> 7) as u16
        });
        let map = build_height_map(&params(png, 64, 48)).unwrap();
        for pass in 1..20 {
            let outer = slice_depth_pass(&map, pass, 20);
            let inner = slice_depth_pass(&map, pass + 1, 20);
            for y in 0..48 {
                for x in 0..64 {
                    assert!(!engraved(&inner, x, y) || engraved(&outer, x, y));
                }
            }
        }
    }

    #[test]
    fn transparent_pixels_are_never_engraved_and_are_left_out_of_a_whole_image_pass() {
        let png = png_rgba16(&[[0, 0, 0, 65535], [0, 0, 0, 0]], 2, 1);
        let map = build_height_map(&params(png, 2, 1)).unwrap();
        let first = slice_depth_pass(&map, 1, 10);
        assert!(engraved(&first, 0, 0));
        assert!(!engraved(&first, 1, 0));
        let whole = whole_image_pass(&map);
        assert!(engraved(&whole, 0, 0));
        assert!(!engraved(&whole, 1, 0));
    }

    #[test]
    fn a_whole_image_pass_covers_white_areas_of_an_opaque_picture() {
        let png = png16(3, 2, |_, _| 65535);
        let map = build_height_map(&params(png, 3, 2)).unwrap();
        assert_eq!(engraved_pixels(&whole_image_pass(&map)), 6);
    }

    #[test]
    fn invert_swaps_which_end_is_deep() {
        let png = png16(2, 1, |x, _| if x == 0 { 0 } else { 65535 });
        let mut inverted = params(png, 2, 1);
        inverted.invert = true;
        let map = build_height_map(&inverted).unwrap();
        let last = slice_depth_pass(&map, 50, 50);
        assert!(!engraved(&last, 0, 0), "black is now the high side");
        assert!(engraved(&last, 1, 0), "white is now the deep side");
    }

    #[test]
    fn layer_and_object_invert_cancel_out() {
        let png = png16(2, 1, |x, _| if x == 0 { 0 } else { 65535 });
        let mut both = params(png, 2, 1);
        both.invert = true;
        both.adjustments.invert = true;
        let map = build_height_map(&both).unwrap();
        assert!(engraved(&slice_depth_pass(&map, 50, 50), 0, 0));
    }

    #[test]
    fn a_transparent_pixel_stays_unengraved_when_the_picture_is_inverted() {
        let png = png_rgba16(&[[65535, 65535, 65535, 65535], [0, 0, 0, 0]], 2, 1);
        let mut inverted = params(png, 2, 1);
        inverted.invert = true;
        let map = build_height_map(&inverted).unwrap();
        let first = slice_depth_pass(&map, 1, 10);
        assert!(engraved(&first, 0, 0));
        assert!(!engraved(&first, 1, 0));
    }

    #[test]
    fn an_all_white_picture_slices_to_blank_passes() {
        let png = png16(8, 8, |_, _| 65535);
        let map = build_height_map(&params(png, 8, 8)).unwrap();
        assert!(is_blank(&slice_depth_pass(&map, 1, 100)));
        assert!(!is_blank(&whole_image_pass(&map)));
    }

    #[test]
    fn height_map_dimensions_match_process_raster() {
        let png = png8(37, 21, |x, y| (x * 5 + y) as u8);
        let mut request = params(png, 37, 21);
        request.bounds_mm = (40.0, 25.0);
        request.dpi = 508;
        let map = build_height_map(&request).unwrap();
        request.mode = RasterMode::Threshold;
        let processed = crate::process_raster(request).unwrap();
        assert_eq!(
            (map.width_px, map.height_px),
            (processed.width_px, processed.height_px)
        );
        assert_eq!(map.line_interval_mm, processed.line_interval_mm);
        assert_eq!(map.x_pixel_mm, processed.effective_x_pixel_mm());
        let sliced = slice_depth_pass(&map, 1, 10);
        assert_eq!(sliced.data.len(), processed.data.len());
        assert_eq!(sliced.format, RasterPixelFormat::Binary);
    }

    #[test]
    fn a_picture_too_large_to_process_is_refused() {
        let png = png8(4, 4, |_, _| 0);
        let mut request = params(png, 4, 4);
        request.bounds_mm = (3000.0, 3000.0);
        request.dpi = 2540;
        assert!(matches!(
            build_height_map(&request),
            Err(RasterError::InvalidDimensions(_))
        ));
    }
}
