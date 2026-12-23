use std::path::PathBuf;
use std::sync::Arc;

use beambench_common::JobProgress;
use beambench_service::ServiceContext;
use beambench_service::ops::planning::SessionJobOptions;
use beambench_service::ops::ruida_files::{
    self, RuidaDeleteFilesResult, RuidaFileListResult, RuidaSendJobResult, RuidaUploadRdResult,
};
use tauri::State;

/// List files currently stored in Ruida controller flash memory.
#[tauri::command]
pub async fn ruida_list_files(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<RuidaFileListResult, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || ruida_files::list_files(&svc))
        .await
        .map_err(|e| format!("Ruida file list failed: {e}"))?
        .map_err(String::from)
}

/// Compile the open project and send it to Ruida controller flash memory under
/// a persistent 1–8 character filename without auto-starting.
#[tauri::command]
pub async fn ruida_send_job(
    svc: State<'_, Arc<ServiceContext>>,
    name: String,
    overwrite: bool,
    job_options: Option<SessionJobOptions>,
) -> Result<RuidaSendJobResult, String> {
    let svc = Arc::clone(svc.inner());
    let options = job_options.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        ruida_files::send_job(&svc, &name, overwrite, &options)
    })
    .await
    .map_err(|e| format!("Ruida Send to Laser failed: {e}"))?
    .map_err(String::from)
}

/// Select and run an existing stored Ruida controller file by 1-based index
/// without deleting it afterwards.
#[tauri::command]
pub async fn ruida_run_file(
    svc: State<'_, Arc<ServiceContext>>,
    index: u16,
    directory_id: String,
) -> Result<JobProgress, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || ruida_files::run_file(&svc, index, &directory_id))
        .await
        .map_err(|e| format!("Ruida run stored file failed: {e}"))?
        .map_err(String::from)
}

/// Delete one or more stored Ruida controller files bottom-up (descending
/// index order) to prevent directory index shifting.
#[tauri::command]
pub async fn ruida_delete_files(
    svc: State<'_, Arc<ServiceContext>>,
    indices: Vec<u16>,
    directory_id: String,
) -> Result<RuidaDeleteFilesResult, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        ruida_files::delete_files(&svc, &indices, &directory_id)
    })
    .await
    .map_err(|e| format!("Ruida delete stored files failed: {e}"))?
    .map_err(String::from)
}

/// Validate a swizzled `.rd` file from disk and upload it to Ruida controller
/// flash memory under a persistent 1–8 character filename without auto-starting.
#[tauri::command]
pub async fn ruida_upload_rd_file(
    svc: State<'_, Arc<ServiceContext>>,
    path: String,
    name: String,
    overwrite: bool,
) -> Result<RuidaUploadRdResult, String> {
    let svc = Arc::clone(svc.inner());
    tauri::async_runtime::spawn_blocking(move || {
        ruida_files::upload_rd_file(&svc, &PathBuf::from(path), &name, overwrite)
    })
    .await
    .map_err(|e| format!("Ruida .rd upload failed: {e}"))?
    .map_err(String::from)
}
