use std::path::PathBuf;
use std::sync::Arc;

use beambench_common::JobProgress;
use beambench_service::ServiceContext;
use beambench_service::ops::planning::SessionJobOptions;
use beambench_service::ops::ruida_files::{
    self, RuidaDeleteFilesResult, RuidaFileListResult, RuidaSendJobResult, RuidaUploadRdResult,
};

/// Delete one or more stored Ruida controller files bottom-up (descending
/// index order) to prevent directory index shifting.
pub async fn ruida_delete_files(
    svc: Arc<ServiceContext>,
    indices: Vec<u16>,
    directory_id: String,
) -> Result<RuidaDeleteFilesResult, String> {
    tokio::task::spawn_blocking(move || ruida_files::delete_files(&svc, &indices, &directory_id))
        .await
        .map_err(|e| format!("Ruida delete stored files failed: {e}"))?
        .map_err(String::from)
}

/// List files currently stored in Ruida controller flash memory.
pub async fn ruida_list_files(svc: Arc<ServiceContext>) -> Result<RuidaFileListResult, String> {
    tokio::task::spawn_blocking(move || ruida_files::list_files(&svc))
        .await
        .map_err(|e| format!("Ruida file list failed: {e}"))?
        .map_err(String::from)
}

/// Select and run an existing stored Ruida controller file by 1-based index
/// without deleting it afterwards.
pub async fn ruida_run_file(
    svc: Arc<ServiceContext>,
    index: u16,
    directory_id: String,
) -> Result<JobProgress, String> {
    tokio::task::spawn_blocking(move || {
        ruida_files::run_file(&svc, index, &directory_id)
            .inspect(|_| beambench_service::ops::machine::spawn_job_tick_loop(svc.clone()))
    })
    .await
    .map_err(|e| format!("Ruida run stored file failed: {e}"))?
    .map_err(String::from)
}

/// Compile the open project and send it to Ruida controller flash memory under
/// a persistent 1–8 character filename without auto-starting.
pub async fn ruida_send_job(
    svc: Arc<ServiceContext>,
    name: String,
    overwrite: bool,
    job_options: Option<SessionJobOptions>,
) -> Result<RuidaSendJobResult, String> {
    let options = job_options.unwrap_or_default();
    tokio::task::spawn_blocking(move || ruida_files::send_job(&svc, &name, overwrite, &options))
        .await
        .map_err(|e| format!("Ruida Send to Laser failed: {e}"))?
        .map_err(String::from)
}

/// Validate a swizzled `.rd` file from disk and upload it to Ruida controller
/// flash memory under a persistent 1–8 character filename without auto-starting.
pub async fn ruida_upload_rd_file(
    svc: Arc<ServiceContext>,
    path: String,
    name: String,
    overwrite: bool,
) -> Result<RuidaUploadRdResult, String> {
    tokio::task::spawn_blocking(move || {
        ruida_files::upload_rd_file(&svc, &PathBuf::from(path), &name, overwrite)
    })
    .await
    .map_err(|e| format!("Ruida .rd upload failed: {e}"))?
    .map_err(String::from)
}
