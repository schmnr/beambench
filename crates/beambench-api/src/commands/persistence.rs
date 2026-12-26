use std::sync::Arc;

use beambench_core::{AssetId, Project};
use beambench_project::RecoveryInfo;
use beambench_service::ServiceContext;
use beambench_service::ops::persistence as persistence_ops;

use beambench_service::ops::workflows::project::parse_id;

/// A restored project and the file it saves back to, when that is known.
#[derive(serde::Serialize)]
pub struct RestoredRecovery {
    project: Project,
    path: Option<String>,
}

pub fn autosave_project(svc: Arc<ServiceContext>) -> Result<String, String> {
    persistence_ops::autosave_project(&svc).map_err(Into::into)
}

pub fn check_recovery_files() -> Result<Vec<RecoveryInfo>, String> {
    persistence_ops::check_recovery_files().map_err(Into::into)
}

pub fn discard_recovery_file(
    recovery_path: String,
    svc: Arc<ServiceContext>,
) -> Result<(), String> {
    persistence_ops::discard_recovery_file(&svc, &recovery_path).map_err(Into::into)
}

pub fn get_asset_data(svc: Arc<ServiceContext>, asset_id: String) -> Result<Vec<u8>, String> {
    let id: AssetId = parse_id(&asset_id)?;
    persistence_ops::get_asset_data(&svc, id).map_err(Into::into)
}

pub fn restore_recovery(
    recovery_path: String,
    svc: Arc<ServiceContext>,
) -> Result<RestoredRecovery, String> {
    let project = persistence_ops::restore_recovery_file(&svc, &recovery_path)?;
    let path = svc
        .project_path
        .lock()
        .map_err(|e| format!("Failed to lock project_path: {e}"))?
        .as_ref()
        .map(|path| path.to_string_lossy().to_string());
    Ok(RestoredRecovery { project, path })
}
