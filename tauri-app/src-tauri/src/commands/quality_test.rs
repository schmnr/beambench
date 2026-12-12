use beambench_common::machine::JobProgress;
use beambench_core::{MaterialTestRecipe, QualityTestError, QualityTestRequest};
use beambench_service::ServiceContext;
pub use beambench_service::ops::workflows::quality_test::*;
use std::sync::Arc;
use tauri::State;
#[tauri::command]
pub fn quality_test_preview(
    svc: State<'_, Arc<ServiceContext>>,
    request: QualityTestRequest,
) -> Result<QualityTestPreviewResponse, QualityTestError> {
    beambench_service::ops::workflows::quality_test::quality_test_preview(&svc, request)
}
#[tauri::command]
pub fn quality_test_export_gcode(
    svc: State<'_, Arc<ServiceContext>>,
    request: QualityTestRequest,
    path: String,
) -> Result<QualityTestExportResponse, QualityTestError> {
    beambench_service::ops::workflows::quality_test::quality_test_export_gcode(&svc, request, path)
}
/// Frame and Start can take a while on a galvo laser, where the job is
/// compiled and checked first, so they run off the main thread. The job they
/// start is ticked like any other.
async fn run_live_test(
    svc: Arc<ServiceContext>,
    run: fn(
        &Arc<ServiceContext>,
        QualityTestRequest,
        QualityTestLaunch,
    ) -> Result<JobProgress, QualityTestError>,
    request: QualityTestRequest,
) -> Result<JobProgress, QualityTestError> {
    let launch = QualityTestLaunch::capture(&svc);
    let tick_svc = svc.clone();
    let progress = tauri::async_runtime::spawn_blocking(move || run(&svc, request, launch))
        .await
        .map_err(|error| QualityTestError::Internal {
            message: format!("Test task failed: {error}"),
        })??;
    beambench_service::ops::machine::spawn_job_tick_loop(tick_svc);
    Ok(progress)
}
#[tauri::command]
pub async fn quality_test_frame(
    svc: State<'_, Arc<ServiceContext>>,
    request: QualityTestRequest,
) -> Result<JobProgress, QualityTestError> {
    run_live_test(
        svc.inner().clone(),
        beambench_service::ops::workflows::quality_test::quality_test_frame_with_launch,
        request,
    )
    .await
}
#[tauri::command]
pub async fn quality_test_start(
    svc: State<'_, Arc<ServiceContext>>,
    request: QualityTestRequest,
) -> Result<JobProgress, QualityTestError> {
    run_live_test(
        svc.inner().clone(),
        beambench_service::ops::workflows::quality_test::quality_test_start_with_launch,
        request,
    )
    .await
}
#[tauri::command]
pub fn quality_test_create_material_on_canvas(
    svc: State<'_, Arc<ServiceContext>>,
    request: QualityTestRequest,
) -> Result<QualityTestCanvasResponse, QualityTestError> {
    beambench_service::ops::workflows::quality_test::quality_test_create_material_on_canvas(
        &svc, request,
    )
}
#[tauri::command]
pub fn export_material_test_recipes(
    path: String,
    recipes: Vec<MaterialTestRecipe>,
) -> Result<(), String> {
    beambench_service::ops::workflows::quality_test::export_material_test_recipes(path, recipes)
}
#[tauri::command]
pub fn import_material_test_recipes(path: String) -> Result<Vec<MaterialTestRecipe>, String> {
    beambench_service::ops::workflows::quality_test::import_material_test_recipes(path)
}
