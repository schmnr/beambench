use std::io::Read;

use beambench_service::ops::galvo_field_cal::{
    self, FieldCalExportBslLensMapRequest, FieldCalExportJczCorRequest, FieldCalPhotoAnalysis,
    FieldCalSheetPlan, FieldCalSheetRequest, FieldCalSolveFromPhotoRequest,
    FieldCalSolveFromRulerRequest, FieldCalSolveResult,
};

/// Upper bound on an uploaded calibration photo or flatbed scan (64 MiB).
const MAX_PHOTO_BYTES: u64 = 64 * 1024 * 1024;

#[tauri::command]
pub fn galvo_field_cal_plan_sheet(
    paper: String,
    field_width_mm: f64,
    field_height_mm: f64,
    hatch_mm: Option<f64>,
) -> Result<FieldCalSheetPlan, String> {
    galvo_field_cal::plan_sheet(&FieldCalSheetRequest {
        paper,
        field_width_mm,
        field_height_mm,
        hatch_mm,
    })
    .map_err(String::from)
}

#[tauri::command]
pub fn galvo_field_cal_save_sheet_pdf(paper: String, path: String) -> Result<String, String> {
    let bytes = galvo_field_cal::generate_sheet_pdf(&paper).map_err(String::from)?;
    std::fs::write(&path, bytes).map_err(|e| format!("Failed to save calibration PDF: {e}"))?;
    Ok(path)
}

#[tauri::command]
pub fn galvo_field_cal_save_sheet_png(paper: String, path: String) -> Result<String, String> {
    let bytes = galvo_field_cal::generate_sheet_png(&paper).map_err(String::from)?;
    std::fs::write(&path, bytes).map_err(|e| format!("Failed to save calibration PNG: {e}"))?;
    Ok(path)
}

#[tauri::command]
pub fn galvo_field_cal_save_burn_svg(
    paper: String,
    field_width_mm: f64,
    field_height_mm: f64,
    hatch_mm: Option<f64>,
    path: String,
) -> Result<String, String> {
    let svg = galvo_field_cal::generate_burn_pattern_svg(&FieldCalSheetRequest {
        paper,
        field_width_mm,
        field_height_mm,
        hatch_mm,
    })
    .map_err(String::from)?;
    std::fs::write(&path, svg).map_err(|e| format!("Failed to save burn pattern SVG: {e}"))?;
    Ok(path)
}

#[tauri::command]
pub async fn galvo_field_cal_analyze_photo(
    path: String,
    paper: String,
    field_width_mm: f64,
    field_height_mm: f64,
    scan_dpi: Option<f64>,
) -> Result<FieldCalPhotoAnalysis, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = std::fs::File::open(&path)
            .map_err(|e| format!("Failed to open calibration photo: {e}"))?;
        let mut bytes = Vec::new();
        file.take(MAX_PHOTO_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Failed to read calibration photo: {e}"))?;
        if bytes.len() as u64 > MAX_PHOTO_BYTES {
            return Err("The selected image file is too large (maximum 64 MB).".to_owned());
        }
        galvo_field_cal::analyze_photo_bytes(
            &bytes,
            &paper,
            field_width_mm,
            field_height_mm,
            scan_dpi,
        )
        .map_err(String::from)
    })
    .await
    .map_err(|e| format!("Calibration photo analysis failed: {e}"))?
}

#[tauri::command]
pub fn galvo_field_cal_solve_photo(
    request: FieldCalSolveFromPhotoRequest,
) -> Result<FieldCalSolveResult, String> {
    galvo_field_cal::solve_from_photo(&request).map_err(String::from)
}

#[tauri::command]
pub fn galvo_field_cal_solve_ruler(
    request: FieldCalSolveFromRulerRequest,
) -> Result<FieldCalSolveResult, String> {
    galvo_field_cal::solve_from_ruler(&request).map_err(String::from)
}

#[tauri::command]
pub fn galvo_field_cal_export_jcz_cor(
    request: FieldCalExportJczCorRequest,
    path: String,
) -> Result<String, String> {
    let bytes = galvo_field_cal::export_jcz_cor_bytes(&request).map_err(String::from)?;
    std::fs::write(&path, bytes).map_err(|e| format!("Failed to save JCZ correction file: {e}"))?;
    Ok(path)
}

#[tauri::command]
pub fn galvo_field_cal_export_bsl_lens_map(
    request: FieldCalExportBslLensMapRequest,
    path: String,
) -> Result<String, String> {
    let bytes = galvo_field_cal::export_bsl_lens_map_json(&request).map_err(String::from)?;
    std::fs::write(&path, bytes).map_err(|e| format!("Failed to save BSL lens map file: {e}"))?;
    Ok(path)
}
