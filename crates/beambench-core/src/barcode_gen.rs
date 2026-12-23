use barcoders::sym::codabar::Codabar;
use barcoders::sym::code39::Code39;
use barcoders::sym::code93::Code93;
use barcoders::sym::code128::Code128;
use barcoders::sym::ean8::EAN8;
use barcoders::sym::ean13::{EAN13, UPCA};
use barcoders::sym::tf::TF;
use beambench_common::path::{PathCommand, SubPath, VecPath};
use beambench_common::{BarcodeOptions, BarcodeType, Bounds, Point2D, QrErrorCorrection};
use datamatrix::{DataMatrix, SymbolList};
use pdf417::{pdf417_height, pdf417_width};
use qrcodegen::{QrCode, QrCodeEcc};

use crate::vector::convert::map_path_to_bounds;
use crate::vector::text_to_path::bundled_text_to_vecpath;

const CODE128_START_B: char = 'Ɓ';
/// The band under the bars that holds the number: this share of the height,
/// up to a limit.
const TEXT_BAND_SHARE: f64 = 0.22;
const TEXT_BAND_MAX_MM: f64 = 6.0;
/// The tallest the number may be, as a share of its band. The rest is the gap.
const TEXT_BAND_FILL: f64 = 0.8;

/// Whether the number is printed under the bars. Only bar codes have one; QR
/// and the other square codes ignore the option.
pub fn shows_text(barcode_type: BarcodeType, options: &BarcodeOptions) -> bool {
    options.show_text
        && !matches!(
            barcode_type,
            BarcodeType::QrCode | BarcodeType::DataMatrix | BarcodeType::Pdf417
        )
}

pub fn generate_barcode(
    barcode_type: BarcodeType,
    data: &str,
    width: f64,
    height: f64,
) -> Result<VecPath, String> {
    generate_barcode_with_options(
        barcode_type,
        data,
        width,
        height,
        &BarcodeOptions::default(),
    )
}

/// The code's outlines. With its number shown, the bars and the number together
/// fill `width` by `height` exactly; otherwise the code is fitted inside it.
pub fn generate_barcode_with_options(
    barcode_type: BarcodeType,
    data: &str,
    width: f64,
    height: f64,
    options: &BarcodeOptions,
) -> Result<VecPath, String> {
    let code = generate_code(barcode_type, data, width, height, options)?;
    if !shows_text(barcode_type, options) {
        return Ok(code);
    }
    Ok(add_text_under_bars(&code, data, width, height).unwrap_or(code))
}

/// None when the number has nothing to draw, such as only spaces.
fn add_text_under_bars(bars: &VecPath, data: &str, width: f64, height: f64) -> Option<VecPath> {
    let band = (height * TEXT_BAND_SHARE).min(TEXT_BAND_MAX_MM);
    let text = bundled_text_to_vecpath(data, band)?;
    let ink = text.visual_bounds()?;
    let scale = (width / ink.width())
        .min(band * TEXT_BAND_FILL / ink.height())
        .min(1.0);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let (text_width, text_height) = (ink.width() * scale, ink.height() * scale);
    let left = (width - text_width) / 2.0;
    let text = map_path_to_bounds(
        &text,
        &Bounds::new(
            Point2D::new(left, height - text_height),
            Point2D::new(left + text_width, height),
        ),
    )?;
    let mut path = map_path_to_bounds(
        bars,
        &Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(width, height - band)),
    )?;
    path.subpaths.extend(text.subpaths);
    Some(path)
}

fn generate_code(
    barcode_type: BarcodeType,
    data: &str,
    width: f64,
    height: f64,
    options: &BarcodeOptions,
) -> Result<VecPath, String> {
    if data.is_empty() {
        return Err("Barcode data cannot be empty".to_string());
    }
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err("Barcode dimensions must be positive".to_string());
    }

    match barcode_type {
        BarcodeType::Code128 => {
            let mut encoded = String::with_capacity(data.len() + 1);
            encoded.push(CODE128_START_B);
            encoded.push_str(data);
            let bits = Code128::new(&encoded)
                .map_err(|err| format!("invalid Code128 data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::Code39 => {
            let bits = Code39::new(data)
                .map_err(|err| format!("invalid Code39 data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::Code93 => {
            let bits = Code93::new(data)
                .map_err(|err| format!("invalid Code93 data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::Codabar => {
            let bits = Codabar::new(data)
                .map_err(|err| format!("invalid CodaBar data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::Standard2Of5 => {
            let bits = TF::standard(data)
                .map_err(|err| format!("invalid Standard 2 of 5 data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::Ean13 => {
            let bits = EAN13::new(data)
                .map_err(|err| format!("invalid EAN-13 data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::Ean8 => {
            let bits = EAN8::new(data)
                .map_err(|err| format!("invalid EAN-8 data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::UpcA => {
            let bits = UPCA::new(data)
                .map_err(|err| format!("invalid UPC-A data: {err}"))?
                .encode();
            linear_modules_to_path(&bits, width, height)
        }
        BarcodeType::QrCode => {
            let code = QrCode::encode_text(data, qr_ecc(options.qr_error_correction))
                .map_err(|err| format!("invalid QR code data: {err}"))?;
            let size = code.size() as usize;
            let mut cells = Vec::new();
            for y in 0..size {
                for x in 0..size {
                    if code.get_module(x as i32, y as i32) {
                        cells.push((x, y));
                    }
                }
            }
            matrix_modules_to_path(size, size, &cells, width, height)
        }
        BarcodeType::DataMatrix => {
            let symbols = if options.data_matrix_force_square {
                SymbolList::default().enforce_square()
            } else {
                SymbolList::default()
            };
            let code = DataMatrix::encode_str(data, symbols)
                .map_err(|err| format!("invalid Data Matrix data: {err:?}"))?;
            let bitmap = code.bitmap();
            let width_modules = bitmap.width();
            let height_modules = bitmap.height();
            let cells: Vec<(usize, usize)> = bitmap.pixels().collect();
            matrix_modules_to_path(width_modules, height_modules, &cells, width, height)
        }
        BarcodeType::Pdf417 => generate_pdf417(data, width, height),
    }
}

fn qr_ecc(level: QrErrorCorrection) -> QrCodeEcc {
    match level {
        QrErrorCorrection::Low => QrCodeEcc::Low,
        QrErrorCorrection::Medium => QrCodeEcc::Medium,
        QrErrorCorrection::Quartile => QrCodeEcc::Quartile,
        QrErrorCorrection::High => QrCodeEcc::High,
    }
}

fn generate_pdf417(data: &str, width: f64, height: f64) -> Result<VecPath, String> {
    let used = pdf417_used_codewords(data)?;
    let target_ratio = width / height;
    let (rows, cols) = choose_pdf417_dimensions(used + 2, target_ratio)
        .ok_or_else(|| "input is too large for PDF417".to_string())?;

    let capacity = rows as usize * cols as usize;
    let mut codewords = vec![0u16; capacity];
    let encoder = pdf417::PDF417Encoder::new(&mut codewords, false);
    let encoder = if data.is_ascii() {
        encoder.append_ascii(data)
    } else {
        encoder.append_utf8(data)
    };
    let (level, codewords) = encoder
        .fit_seal()
        .ok_or_else(|| "input is too large for PDF417".to_string())?;

    let rendered_width = pdf417::pdf417_width!(cols);
    let rendered_height = pdf417::pdf417_height!(rows);
    let mut pixels = vec![false; rendered_width * rendered_height];
    pdf417::PDF417::new(codewords, rows, cols, level).render(&mut pixels[..]);

    let mut cells = Vec::new();
    for y in 0..rendered_height {
        for x in 0..rendered_width {
            if pixels[y * rendered_width + x] {
                cells.push((x, y));
            }
        }
    }

    matrix_modules_to_path(rendered_width, rendered_height, &cells, width, height)
}

fn pdf417_used_codewords(data: &str) -> Result<usize, String> {
    let mut scratch = vec![0u16; (pdf417::MAX_ROWS as usize) * (pdf417::MAX_COLS as usize)];
    let encoder = pdf417::PDF417Encoder::new(&mut scratch, false);
    let encoder = if data.is_ascii() {
        encoder.append_ascii(data)
    } else {
        encoder.append_utf8(data)
    };
    Ok(encoder.count())
}

fn choose_pdf417_dimensions(required_capacity: usize, target_ratio: f64) -> Option<(u8, u8)> {
    let mut best: Option<(u8, u8, f64, usize)> = None;

    for rows in pdf417::MIN_ROWS..=pdf417::MAX_ROWS {
        for cols in pdf417::MIN_COLS..=pdf417::MAX_COLS {
            let capacity = rows as usize * cols as usize;
            if capacity < required_capacity {
                continue;
            }

            let rendered_width = pdf417::pdf417_width!(cols) as f64;
            let rendered_height = pdf417::pdf417_height!(rows) as f64;
            let aspect_error = ((rendered_width / rendered_height) - target_ratio).abs();

            match best {
                None => best = Some((rows, cols, aspect_error, capacity)),
                Some((_, _, best_error, best_capacity)) => {
                    if aspect_error < best_error - f64::EPSILON
                        || ((aspect_error - best_error).abs() <= f64::EPSILON
                            && capacity < best_capacity)
                    {
                        best = Some((rows, cols, aspect_error, capacity));
                    }
                }
            }
        }
    }

    best.map(|(rows, cols, _, _)| (rows, cols))
}

fn linear_modules_to_path(bits: &[u8], width: f64, height: f64) -> Result<VecPath, String> {
    let black_modules: Vec<(usize, usize)> = bits
        .iter()
        .enumerate()
        .filter_map(|(x, bit)| (*bit != 0).then_some((x, 0)))
        .collect();
    matrix_modules_to_path(bits.len(), 1, &black_modules, width, height)
}

fn matrix_modules_to_path(
    modules_w: usize,
    modules_h: usize,
    black_modules: &[(usize, usize)],
    width: f64,
    height: f64,
) -> Result<VecPath, String> {
    if modules_w == 0 || modules_h == 0 {
        return Err("barcode encoder produced empty output".to_string());
    }

    let scale = (width / modules_w as f64).min(height / modules_h as f64);
    let scaled_w = modules_w as f64 * scale;
    let scaled_h = modules_h as f64 * scale;
    let offset_x = (width - scaled_w) / 2.0;
    let offset_y = (height - scaled_h) / 2.0;

    let subpaths = black_modules
        .iter()
        .map(|(x, y)| {
            rectangle(
                offset_x + *x as f64 * scale,
                offset_y + *y as f64 * scale,
                scale,
                scale,
            )
        })
        .collect();

    Ok(VecPath { subpaths })
}

fn rectangle(x: f64, y: f64, width: f64, height: f64) -> SubPath {
    SubPath {
        commands: vec![
            PathCommand::MoveTo { x, y },
            PathCommand::LineTo { x: x + width, y },
            PathCommand::LineTo {
                x: x + width,
                y: y + height,
            },
            PathCommand::LineTo { x, y: y + height },
            PathCommand::Close,
        ],
        closed: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_fits(path: &VecPath, width: f64, height: f64) {
        let bounds = path.bounds().expect("expected barcode bounds");
        assert!(
            bounds.width() <= width + 1e-6,
            "width {} > {}",
            bounds.width(),
            width
        );
        assert!(
            bounds.height() <= height + 1e-6,
            "height {} > {}",
            bounds.height(),
            height
        );
    }

    #[test]
    fn rejects_nonfinite_dimensions() {
        for invalid in [f64::NAN, f64::INFINITY] {
            for size in [(invalid, 5.), (5., invalid)] {
                assert!(
                    generate_barcode_with_options(
                        BarcodeType::Code128,
                        "abc",
                        size.0,
                        size.1,
                        &BarcodeOptions::default()
                    )
                    .is_err()
                );
            }
        }
    }

    #[test]
    fn generates_every_supported_barcode_type() {
        let cases = [
            (BarcodeType::Code128, "Hello-123"),
            (BarcodeType::Code39, "HELLO-123"),
            (BarcodeType::Code93, "HELLO-123"),
            (BarcodeType::Codabar, "A12345B"),
            (BarcodeType::Standard2Of5, "123456"),
            (BarcodeType::Ean13, "590123412345"),
            (BarcodeType::Ean8, "5512345"),
            (BarcodeType::UpcA, "012345612345"),
            (BarcodeType::QrCode, "Hello QR"),
            (BarcodeType::DataMatrix, "Hello DM"),
            (BarcodeType::Pdf417, "Hello PDF417"),
        ];

        for (barcode_type, data) in cases {
            let path = generate_barcode(barcode_type, data, 120.0, 80.0).unwrap();
            assert!(!path.is_empty(), "expected geometry for {:?}", barcode_type);
            assert_fits(&path, 120.0, 80.0);
        }
    }

    #[test]
    fn rejects_invalid_symbology_data() {
        let ean = generate_barcode(BarcodeType::Ean13, "ABC", 100.0, 50.0);
        assert!(ean.is_err());

        let upc = generate_barcode(BarcodeType::UpcA, "123", 100.0, 50.0);
        assert!(upc.is_err());
    }

    #[test]
    fn rejects_empty_data() {
        let err = generate_barcode(BarcodeType::Code128, "", 100.0, 50.0).unwrap_err();
        assert_eq!(err, "Barcode data cannot be empty");
    }

    #[test]
    fn qr_code_produces_many_cells() {
        let path = generate_barcode(BarcodeType::QrCode, "1234", 100.0, 100.0).unwrap();
        assert!(path.subpaths.len() > 16);
        assert_fits(&path, 100.0, 100.0);
    }

    #[test]
    fn pdf417_generation_produces_rectangular_symbol() {
        let path =
            generate_barcode(BarcodeType::Pdf417, "PDF417 test payload", 180.0, 80.0).unwrap();
        let bounds = path.bounds().unwrap();
        assert!(bounds.width() > bounds.height());
        assert_fits(&path, 180.0, 80.0);
    }

    fn with_text(barcode_type: BarcodeType, data: &str, width: f64, height: f64) -> VecPath {
        let options = BarcodeOptions {
            show_text: true,
            ..BarcodeOptions::default()
        };
        generate_barcode_with_options(barcode_type, data, width, height, &options).unwrap()
    }

    #[test]
    fn show_text_puts_the_number_in_a_band_under_the_bars() {
        let plain = generate_barcode(BarcodeType::Code128, "ABC123", 60.0, 20.0).unwrap();
        let path = with_text(BarcodeType::Code128, "ABC123", 60.0, 20.0);

        let bounds = path.bounds().unwrap();
        assert!((bounds.min.x).abs() < 1e-6 && (bounds.min.y).abs() < 1e-6);
        assert!((bounds.width() - 60.0).abs() < 1e-6, "{bounds:?}");
        assert!((bounds.height() - 20.0).abs() < 1e-6, "{bounds:?}");

        // 22% of 20 mm is the text band, so the bars stop at 15.6 mm.
        let (bars, text) = path.subpaths.split_at(plain.subpaths.len());
        for bar in bars {
            let bar = VecPath {
                subpaths: vec![bar.clone()],
            }
            .bounds()
            .unwrap();
            assert!(bar.min.y.abs() < 1e-6, "{bar:?}");
            assert!((bar.max.y - 15.6).abs() < 1e-6, "{bar:?}");
        }
        let text = VecPath {
            subpaths: text.to_vec(),
        }
        .bounds()
        .unwrap();
        assert!(text.min.y > 15.6, "{text:?}");
        assert!((text.min.x + text.max.x - 60.0).abs() < 1e-6, "{text:?}");
    }

    #[test]
    fn show_text_keeps_letters_in_proportion_and_inside_the_width() {
        let ink = |width: f64, height: f64| {
            let bars = generate_barcode(BarcodeType::Code39, "HELLO", width, height)
                .unwrap()
                .subpaths
                .len();
            let path = with_text(BarcodeType::Code39, "HELLO", width, height);
            VecPath {
                subpaths: path.subpaths[bars..].to_vec(),
            }
            .bounds()
            .unwrap()
        };
        let normal = ink(80.0, 20.0);
        let wide = ink(160.0, 20.0);
        let narrow = ink(6.0, 20.0);
        let ratio = |b: &beambench_common::Bounds| b.width() / b.height();
        assert!((ratio(&normal) - ratio(&wide)).abs() < 1e-6);
        assert!((ratio(&normal) - ratio(&narrow)).abs() < 1e-6);
        assert!(narrow.width() <= 6.0 + 1e-6);
    }

    #[test]
    fn show_text_leaves_two_dimensional_codes_alone() {
        assert_eq!(
            with_text(BarcodeType::QrCode, "Hello", 40.0, 40.0),
            generate_barcode(BarcodeType::QrCode, "Hello", 40.0, 40.0).unwrap()
        );
    }
}
