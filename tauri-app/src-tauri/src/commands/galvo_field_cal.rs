use beambench_service::ops::galvo_field_cal::{
    FieldCalExportBslLensMapRequest, FieldCalExportJczCorRequest, FieldCalPhotoAnalysis,
    FieldCalSheetPlan, FieldCalSolveFromPhotoRequest, FieldCalSolveFromRulerRequest,
    FieldCalSolveResult,
};

#[tauri::command]
pub fn galvo_field_cal_plan_sheet(
    paper: String,
    field_width_mm: f64,
    field_height_mm: f64,
    hatch_mm: Option<f64>,
) -> Result<FieldCalSheetPlan, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_plan_sheet(
        paper,
        field_width_mm,
        field_height_mm,
        hatch_mm,
    )
}

#[tauri::command]
pub fn galvo_field_cal_save_sheet_pdf(paper: String, path: String) -> Result<String, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_save_sheet_pdf(paper, path)
}

#[tauri::command]
pub fn galvo_field_cal_save_sheet_png(paper: String, path: String) -> Result<String, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_save_sheet_png(paper, path)
}

#[tauri::command]
pub fn galvo_field_cal_save_burn_svg(
    paper: String,
    field_width_mm: f64,
    field_height_mm: f64,
    hatch_mm: Option<f64>,
    path: String,
) -> Result<String, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_save_burn_svg(
        paper,
        field_width_mm,
        field_height_mm,
        hatch_mm,
        path,
    )
}

#[tauri::command]
pub async fn galvo_field_cal_analyze_photo(
    path: String,
    paper: String,
    field_width_mm: f64,
    field_height_mm: f64,
    scan_dpi: Option<f64>,
) -> Result<FieldCalPhotoAnalysis, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_analyze_photo(
        path,
        paper,
        field_width_mm,
        field_height_mm,
        scan_dpi,
    )
    .await
}

#[tauri::command]
pub fn galvo_field_cal_solve_photo(
    request: FieldCalSolveFromPhotoRequest,
) -> Result<FieldCalSolveResult, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_solve_photo(request)
}

#[tauri::command]
pub fn galvo_field_cal_solve_ruler(
    request: FieldCalSolveFromRulerRequest,
) -> Result<FieldCalSolveResult, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_solve_ruler(request)
}

#[tauri::command]
pub fn galvo_field_cal_export_jcz_cor(
    request: FieldCalExportJczCorRequest,
    path: String,
) -> Result<String, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_export_jcz_cor(request, path)
}

#[tauri::command]
pub fn galvo_field_cal_export_bsl_lens_map(
    request: FieldCalExportBslLensMapRequest,
    path: String,
) -> Result<String, String> {
    beambench_api::commands::galvo_field_cal::galvo_field_cal_export_bsl_lens_map(request, path)
}
