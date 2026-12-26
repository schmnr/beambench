use std::sync::Arc;

use beambench_common::JobProgress;
use beambench_service::ServiceContext;
use beambench_service::ops::planning::SessionJobOptions;
use beambench_service::ops::ruida_files::{
    RuidaDeleteFilesResult, RuidaFileListResult, RuidaSendJobResult, RuidaUploadRdResult,
};
use tauri::State;

/// List files currently stored in Ruida controller flash memory.
#[tauri::command]
pub async fn ruida_list_files(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<RuidaFileListResult, String> {
    beambench_api::commands::ruida_files::ruida_list_files(svc.inner().clone()).await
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
    beambench_api::commands::ruida_files::ruida_send_job(
        svc.inner().clone(),
        name,
        overwrite,
        job_options,
    )
    .await
}

/// Select and run an existing stored Ruida controller file by 1-based index
/// without deleting it afterwards.
#[tauri::command]
pub async fn ruida_run_file(
    svc: State<'_, Arc<ServiceContext>>,
    index: u16,
    directory_id: String,
) -> Result<JobProgress, String> {
    beambench_api::commands::ruida_files::ruida_run_file(svc.inner().clone(), index, directory_id)
        .await
}

/// Delete one or more stored Ruida controller files bottom-up (descending
/// index order) to prevent directory index shifting.
#[tauri::command]
pub async fn ruida_delete_files(
    svc: State<'_, Arc<ServiceContext>>,
    indices: Vec<u16>,
    directory_id: String,
) -> Result<RuidaDeleteFilesResult, String> {
    beambench_api::commands::ruida_files::ruida_delete_files(
        svc.inner().clone(),
        indices,
        directory_id,
    )
    .await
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
    beambench_api::commands::ruida_files::ruida_upload_rd_file(
        svc.inner().clone(),
        path,
        name,
        overwrite,
    )
    .await
}
