use std::sync::Arc;

use beambench_core::PrintAndCutMode;
use beambench_service::ServiceContext;
use beambench_service::ops::print_and_cut::{self, PrintAndCutStateSnapshot};
use tauri::State;

#[tauri::command]
pub fn get_print_and_cut_state(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::get_print_and_cut_state(&svc).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_print_and_cut_target(
    svc: State<'_, Arc<ServiceContext>>,
    slot: u8,
    x_mm: f64,
    y_mm: f64,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::set_print_and_cut_target(&svc, slot, x_mm, y_mm).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn capture_print_and_cut_machine_position(
    svc: State<'_, Arc<ServiceContext>>,
    slot: u8,
    x_mm: Option<f64>,
    y_mm: Option<f64>,
) -> Result<PrintAndCutStateSnapshot, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        print_and_cut::capture_print_and_cut_machine_position(&svc, slot, x_mm, y_mm)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Failed to capture Print & Cut machine position: {e}"))?
}

#[tauri::command]
pub fn activate_print_and_cut(
    svc: State<'_, Arc<ServiceContext>>,
    mode: PrintAndCutMode,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::activate_print_and_cut(&svc, mode).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_print_and_cut(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::clear_print_and_cut(&svc).map_err(|e| e.to_string())
}
