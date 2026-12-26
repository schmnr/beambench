use beambench_service::{
    ServiceContext,
    ops::test_center::{self, Catalog, Row, Trace},
};
use std::sync::Arc;
use tauri::State;
use tauri_plugin_dialog::DialogExt;

/// Return offline simulator machine targets, built-in test fixtures and whether a project is open.
#[tauri::command]
pub async fn virtual_machine_catalog(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Catalog, String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || test_center::catalog(&ctx))
        .await
        .map_err(|e| e.to_string())?
}

/// Simulate and validate up to 200,000 offline moves for one target_id and fixture_id or current project.
#[tauri::command]
pub async fn virtual_machine_trace(
    svc: State<'_, Arc<ServiceContext>>,
    target_id: String,
    fixture_id: String,
) -> Result<Trace, String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || test_center::trace(&ctx, &target_id, &fixture_id))
        .await
        .map_err(|e| e.to_string())?
}

/// Run all offline simulator fixtures against 1 to 12 target IDs and return per-fixture status rows.
#[tauri::command]
pub async fn virtual_machine_matrix(
    svc: State<'_, Arc<ServiceContext>>,
    target_ids: Vec<String>,
) -> Result<Vec<Row>, String> {
    let ctx = svc.inner().clone();
    tokio::task::spawn_blocking(move || test_center::matrix(&ctx, &target_ids))
        .await
        .map_err(|e| e.to_string())?
}

/// Prompt for a .json path to save a validated simulation-only machine report, returning false if cancelled.
#[tauri::command]
pub async fn save_virtual_machine_report(
    app: tauri::AppHandle,
    contents: String,
) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        let Some(file) = app
            .dialog()
            .file()
            .add_filter("JSON", &["json"])
            .set_file_name("beambench-virtual-machine-report.json")
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|e| e.to_string())?;
        test_center::save_report(&path, &contents)?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}
