use std::sync::Arc;

use beambench_core::PrintAndCutMode;
use beambench_service::ServiceContext;
use beambench_service::ops::print_and_cut::{self, PrintAndCutStateSnapshot};

pub fn activate_print_and_cut(
    svc: Arc<ServiceContext>,
    mode: PrintAndCutMode,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::activate_print_and_cut(&svc, mode).map_err(|e| e.to_string())
}

pub async fn capture_print_and_cut_machine_position(
    svc: Arc<ServiceContext>,
    slot: u8,
    x_mm: Option<f64>,
    y_mm: Option<f64>,
) -> Result<PrintAndCutStateSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        print_and_cut::capture_print_and_cut_machine_position(&svc, slot, x_mm, y_mm)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Failed to capture Print & Cut machine position: {e}"))?
}

pub fn clear_print_and_cut(svc: Arc<ServiceContext>) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::clear_print_and_cut(&svc).map_err(|e| e.to_string())
}

pub fn get_print_and_cut_state(
    svc: Arc<ServiceContext>,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::get_print_and_cut_state(&svc).map_err(|e| e.to_string())
}

pub fn set_print_and_cut_target(
    svc: Arc<ServiceContext>,
    slot: u8,
    x_mm: f64,
    y_mm: f64,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::set_print_and_cut_target(&svc, slot, x_mm, y_mm).map_err(|e| e.to_string())
}
