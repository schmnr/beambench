use std::sync::Arc;

use beambench_core::PrintAndCutMode;
use beambench_service::ServiceContext;
use beambench_service::ops::print_and_cut::PrintAndCutStateSnapshot;
use tauri::State;

#[tauri::command]
pub fn get_print_and_cut_state(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<PrintAndCutStateSnapshot, String> {
    beambench_api::commands::print_and_cut::get_print_and_cut_state(svc.inner().clone())
}

#[tauri::command]
pub fn set_print_and_cut_target(
    svc: State<'_, Arc<ServiceContext>>,
    slot: u8,
    x_mm: f64,
    y_mm: f64,
) -> Result<PrintAndCutStateSnapshot, String> {
    beambench_api::commands::print_and_cut::set_print_and_cut_target(
        svc.inner().clone(),
        slot,
        x_mm,
        y_mm,
    )
}

#[tauri::command]
pub async fn capture_print_and_cut_machine_position(
    svc: State<'_, Arc<ServiceContext>>,
    slot: u8,
    x_mm: Option<f64>,
    y_mm: Option<f64>,
) -> Result<PrintAndCutStateSnapshot, String> {
    beambench_api::commands::print_and_cut::capture_print_and_cut_machine_position(
        svc.inner().clone(),
        slot,
        x_mm,
        y_mm,
    )
    .await
}

#[tauri::command]
pub fn activate_print_and_cut(
    svc: State<'_, Arc<ServiceContext>>,
    mode: PrintAndCutMode,
) -> Result<PrintAndCutStateSnapshot, String> {
    beambench_api::commands::print_and_cut::activate_print_and_cut(svc.inner().clone(), mode)
}

#[tauri::command]
pub fn clear_print_and_cut(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<PrintAndCutStateSnapshot, String> {
    beambench_api::commands::print_and_cut::clear_print_and_cut(svc.inner().clone())
}
