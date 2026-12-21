//! Service operations for DIY galvo field calibration: printable target sheets,
//! burn patterns, photo/flatbed-scan/ruler distortion solving, and export to
//! JCZ `.cor` tables or BSL [`LensMap`] JSON files.

use base64::Engine;
use beambench_galvo::bsl::calibration::ScannerSettings;
use beambench_galvo::bsl::lens_map::LensMap;
use beambench_galvo::field_cal::{
    BurnPath, CalPoint, FieldCalError, FieldCorrection, HATCH, Layout, PAPERS, PhotoRead,
    RulerLengths, Sheet, fit, image_dpi, landed, load_photo, paper_in_photo, preview_jpeg,
    read_photo, read_scan, ruler_points, sheet_pdf, sheet_png,
};
use beambench_galvo::jcz::correction::{JczCorrectionTable, JczFieldOrientation};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::{ServiceError, ServiceResult};

fn map_cal_err(err: FieldCalError) -> ServiceError {
    ServiceError::invalid_input(err.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalSheetRequest {
    pub paper: String,
    pub field_width_mm: f64,
    pub field_height_mm: f64,
    #[serde(default)]
    pub hatch_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalSheetPlan {
    pub paper: String,
    pub sheet: Sheet,
    pub layout: Layout,
    pub short_of_field: bool,
    pub expected_top_mm: f64,
    pub expected_left_mm: f64,
    pub expected_diagonal_mm: f64,
    pub burn_paths: Vec<BurnPath>,
    pub outline: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalPhotoAnalysis {
    pub read: PhotoRead,
    pub detected_paper: Option<String>,
    pub detected_dpi: Option<f64>,
    pub preview_jpeg_base64: String,
    pub preview_width: u32,
    pub preview_height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalSolveFromPhotoRequest {
    pub layout: Layout,
    pub read: PhotoRead,
    pub top_mm: f64,
    #[serde(default)]
    pub left_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalSolveFromRulerRequest {
    pub layout: Layout,
    pub lengths: RulerLengths,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalSolveResult {
    pub correction: FieldCorrection,
    pub points: Vec<CalPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalExportJczCorRequest {
    pub correction: FieldCorrection,
    pub field_mm: f64,
    #[serde(default)]
    pub swap_xy: bool,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCalExportBslLensMapRequest {
    pub correction: FieldCorrection,
    pub scanner: ScannerSettings,
    pub field_mm: f64,
}

/// Plan the calibration sheet and burn grid for a given paper size and field dimensions.
pub fn plan_sheet(req: &FieldCalSheetRequest) -> ServiceResult<FieldCalSheetPlan> {
    let sheet = Sheet::for_paper(&req.paper).map_err(map_cal_err)?;
    let layout =
        Layout::on_sheet(req.field_width_mm, req.field_height_mm, &sheet).map_err(map_cal_err)?;
    let hatch = req.hatch_mm.unwrap_or(HATCH);
    let expected_top_mm = 2.0 * layout.hx;
    let expected_left_mm = 2.0 * layout.hy;
    let expected_diagonal_mm = expected_top_mm.hypot(expected_left_mm);
    Ok(FieldCalSheetPlan {
        paper: req.paper.clone(),
        sheet,
        layout,
        short_of_field: layout.short_of(req.field_width_mm, req.field_height_mm),
        expected_top_mm,
        expected_left_mm,
        expected_diagonal_mm,
        burn_paths: layout.paths_at(hatch),
        outline: layout.outline(),
    })
}

/// Generate a 1-page printable vector PDF for the calibration target sheet.
pub fn generate_sheet_pdf(paper: &str) -> ServiceResult<Vec<u8>> {
    let sheet = Sheet::for_paper(paper).map_err(map_cal_err)?;
    sheet_pdf(&sheet, paper).map_err(map_cal_err)
}

/// Generate a 300 DPI PNG with embedded `pHYs` resolution for the calibration target sheet.
pub fn generate_sheet_png(paper: &str) -> ServiceResult<Vec<u8>> {
    let sheet = Sheet::for_paper(paper).map_err(map_cal_err)?;
    sheet_png(&sheet).map_err(map_cal_err)
}

/// Generate a 1:1 mm SVG containing the calibration burn pattern (dots, corner crosses, and marker).
pub fn generate_burn_pattern_svg(req: &FieldCalSheetRequest) -> ServiceResult<String> {
    let plan = plan_sheet(req)?;
    let w = req.field_width_mm;
    let h = req.field_height_mm;
    let mut svg = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.3}mm\" height=\"{h:.3}mm\" viewBox=\"0 0 {w:.3} {h:.3}\">\n  <g fill=\"none\" stroke=\"#000000\" stroke-width=\"0.08\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n"
    );
    for path in &plan.burn_paths {
        if path.points.is_empty() {
            continue;
        }
        svg.push_str("    <path d=\"");
        for (idx, (x, y)) in path.points.iter().enumerate() {
            if idx == 0 {
                svg.push_str(&format!("M {x:.3} {y:.3}"));
            } else {
                svg.push_str(&format!(" L {x:.3} {y:.3}"));
            }
        }
        if path.closed {
            svg.push_str(" Z");
        }
        svg.push_str("\"/>\n");
    }
    svg.push_str("  </g>\n</svg>\n");
    Ok(svg)
}

/// Analyze an uploaded phone photo or flatbed scan image.
pub fn analyze_photo_bytes(
    bytes: &[u8],
    paper: &str,
    field_width_mm: f64,
    field_height_mm: f64,
    scan_dpi: Option<f64>,
) -> ServiceResult<FieldCalPhotoAnalysis> {
    let sheet = Sheet::for_paper(paper).map_err(map_cal_err)?;
    let layout = Layout::on_sheet(field_width_mm, field_height_mm, &sheet).map_err(map_cal_err)?;
    let detected_dpi = image_dpi(bytes);
    let img = load_photo(bytes).map_err(map_cal_err)?;
    let (preview_bytes, preview_width, preview_height) = preview_jpeg(&img, 900);
    let preview_jpeg_base64 = base64::engine::general_purpose::STANDARD.encode(&preview_bytes);

    if let Some(dpi) = scan_dpi {
        let read = read_scan(&img, &layout, dpi).map_err(map_cal_err)?;
        return Ok(FieldCalPhotoAnalysis {
            read,
            detected_paper: None,
            detected_dpi,
            preview_jpeg_base64,
            preview_width,
            preview_height,
        });
    }

    let mut detected_paper: Option<String> = None;
    let read = match read_photo(&img, &sheet, &layout) {
        Ok(r) if r.sheet => {
            detected_paper = Some(paper.to_owned());
            r
        }
        first => {
            if let Some(other) = paper_in_photo(&img, &PAPERS)
                && other != paper
            {
                let other_sheet = Sheet::for_paper(other).map_err(map_cal_err)?;
                let other_layout = Layout::on_sheet(field_width_mm, field_height_mm, &other_sheet)
                    .map_err(map_cal_err)?;
                match read_photo(&img, &other_sheet, &other_layout) {
                    Ok(r) => {
                        detected_paper = Some(other.to_owned());
                        r
                    }
                    Err(_) => first.map_err(map_cal_err)?,
                }
            } else {
                first.map_err(map_cal_err)?
            }
        }
    };

    Ok(FieldCalPhotoAnalysis {
        read,
        detected_paper,
        detected_dpi,
        preview_jpeg_base64,
        preview_width,
        preview_height,
    })
}

/// Fit a [`FieldCorrection`] from an analyzed photo or flatbed scan plus ruler edge measurement(s).
pub fn solve_from_photo(req: &FieldCalSolveFromPhotoRequest) -> ServiceResult<FieldCalSolveResult> {
    let points = landed(&req.layout, &req.read, req.top_mm, req.left_mm).map_err(map_cal_err)?;
    let mut correction = fit(&req.layout, &points).map_err(map_cal_err)?;
    correction.date = Utc::now().to_rfc3339();
    Ok(FieldCalSolveResult { correction, points })
}

/// Fit a [`FieldCorrection`] from six manual ruler measurements between the four corner crosses.
pub fn solve_from_ruler(req: &FieldCalSolveFromRulerRequest) -> ServiceResult<FieldCalSolveResult> {
    let points = ruler_points(&req.layout, &req.lengths).map_err(map_cal_err)?;
    let mut correction = fit(&req.layout, &points).map_err(map_cal_err)?;
    correction.date = Utc::now().to_rfc3339();
    Ok(FieldCalSolveResult { correction, points })
}

/// Export a fitted [`FieldCorrection`] as standard 65x65 `JCZ_COR_2_1` `.cor` bytes.
pub fn export_jcz_cor_bytes(req: &FieldCalExportJczCorRequest) -> ServiceResult<Vec<u8>> {
    let orientation = JczFieldOrientation {
        swap_xy: req.swap_xy,
        flip_x: req.flip_x,
        flip_y: req.flip_y,
    };
    let table =
        JczCorrectionTable::from_field_correction(&req.correction, req.field_mm, orientation)
            .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    table
        .to_jcz_cor_2_1_bytes(req.field_mm)
        .map_err(|e| ServiceError::invalid_input(e.to_string()))
}

/// Export a fitted [`FieldCorrection`] as a Beam Bench BSL [`LensMap`] JSON document.
pub fn export_bsl_lens_map_json(req: &FieldCalExportBslLensMapRequest) -> ServiceResult<Vec<u8>> {
    let map = LensMap::from_field_correction(&req.correction, req.scanner, req.field_mm)
        .map_err(ServiceError::invalid_input)?;
    serde_json::to_vec_pretty(&map)
        .map_err(|e| ServiceError::internal(format!("Failed to encode lens map JSON: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_distorted_laser(p: (f64, f64)) -> (f64, f64) {
        (
            1.02 * p.0 + 4e-6 * p.0 * p.1 * p.1,
            0.985 * p.1 - 3e-6 * p.1 * p.0 * p.0,
        )
    }

    #[test]
    fn plans_sheet_and_generates_pdf_png_and_burn_svg() {
        let req = FieldCalSheetRequest {
            paper: "a4".into(),
            field_width_mm: 140.0,
            field_height_mm: 140.0,
            hatch_mm: None,
        };
        let plan = plan_sheet(&req).unwrap();
        assert_eq!(plan.layout.n, 9);
        assert!(!plan.short_of_field);
        assert!((plan.expected_top_mm - 126.0).abs() < 1e-6);
        assert!(!plan.burn_paths.is_empty());

        let pdf = generate_sheet_pdf("a4").unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));

        let png = generate_sheet_png("letter").unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let svg = generate_burn_pattern_svg(&req).unwrap();
        assert!(svg.contains("<svg "));
        assert!(svg.contains("<path d="));

        assert!(generate_sheet_pdf("a5").is_err());
    }

    #[test]
    fn solves_from_ruler_and_exports_valid_jcz_cor_and_bsl_lens_map() {
        let plan = plan_sheet(&FieldCalSheetRequest {
            paper: "a4".into(),
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            hatch_mm: None,
        })
        .unwrap();
        let n = plan.layout.n - 1;
        let corners = [
            plan.layout.node(0, 0),
            plan.layout.node(n, 0),
            plan.layout.node(n, n),
            plan.layout.node(0, n),
        ]
        .map(synthetic_distorted_laser);
        let d = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
        let solved = solve_from_ruler(&FieldCalSolveFromRulerRequest {
            layout: plan.layout,
            lengths: RulerLengths {
                top: d(corners[0], corners[1]),
                right: d(corners[1], corners[2]),
                bottom: d(corners[2], corners[3]),
                left: d(corners[3], corners[0]),
                down: d(corners[0], corners[2]),
                up: d(corners[3], corners[1]),
            },
        })
        .unwrap();
        assert!(solved.correction.usable());
        assert!(!solved.correction.date.is_empty());
        assert!(solved.correction.after_rms_mm < 0.05);

        let cor_bytes = export_jcz_cor_bytes(&FieldCalExportJczCorRequest {
            correction: solved.correction.clone(),
            field_mm: 110.0,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
        })
        .unwrap();
        let parsed_cor = JczCorrectionTable::parse(&cor_bytes).unwrap();
        assert_eq!(parsed_cor.upload_commands().len(), 4226);

        let lens_json = export_bsl_lens_map_json(&FieldCalExportBslLensMapRequest {
            correction: solved.correction,
            scanner: ScannerSettings {
                galvo_size_mm: 120.0,
                swap_xy: false,
                reverse_x: false,
                reverse_y: true,
                rotation_deg: 0.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            },
            field_mm: 110.0,
        })
        .unwrap();
        let parsed_map = LensMap::parse(&lens_json).unwrap();
        assert!(parsed_map.covers(110.0));
    }
}
