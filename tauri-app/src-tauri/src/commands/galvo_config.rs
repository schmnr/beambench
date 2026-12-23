use std::path::PathBuf;
use std::sync::Arc;

use beambench_core::import_galvo_cfg::{GalvoConfigImportReport, ImportedGalvoConfig};
use beambench_core::{MachineProfile, MachineProfileId};
use beambench_service::ServiceContext;
use beambench_service::ops::galvo_config_import;
use tauri::State;

/// Parse a user-selected EZCad2 (`markcfg7` / `markcfg0`) or SeaCAD
/// (`BslCAD.cfg`) configuration file into a pre-apply review report.
#[tauri::command]
pub async fn import_galvo_config_file(path: String) -> Result<GalvoConfigImportReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        galvo_config_import::import_galvo_config_file(&PathBuf::from(path)).map_err(Into::into)
    })
    .await
    .map_err(|e| format!("Galvo config import failed: {e}"))?
}

/// Apply confirmed galvo configuration settings to the active (or specified)
/// machine profile.
#[tauri::command]
pub fn apply_galvo_config_import(
    config: ImportedGalvoConfig,
    profile_id: Option<MachineProfileId>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    galvo_config_import::apply_galvo_config_import(&svc, config, profile_id).map_err(Into::into)
}
