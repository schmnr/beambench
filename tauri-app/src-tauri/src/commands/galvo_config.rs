use std::sync::Arc;

use beambench_core::import_galvo_cfg::{GalvoConfigImportReport, ImportedGalvoConfig};
use beambench_core::{MachineProfile, MachineProfileId};
use beambench_service::ServiceContext;
use tauri::State;

/// Parse a user-selected EZCad2 (`markcfg7` / `markcfg0`) or SeaCAD
/// (`BslCAD.cfg`) configuration file into a pre-apply review report.
#[tauri::command]
pub async fn import_galvo_config_file(path: String) -> Result<GalvoConfigImportReport, String> {
    beambench_api::commands::galvo_config::import_galvo_config_file(path).await
}

/// Apply confirmed galvo configuration settings to the active (or specified)
/// machine profile.
#[tauri::command]
pub fn apply_galvo_config_import(
    config: ImportedGalvoConfig,
    profile_id: Option<MachineProfileId>,
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<MachineProfile, String> {
    beambench_api::commands::galvo_config::apply_galvo_config_import(
        config,
        profile_id,
        svc.inner().clone(),
    )
}
