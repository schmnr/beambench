use std::sync::Arc;

use beambench_core::PrintAndCutMode;
use beambench_service::ServiceContext;
use beambench_service::ops::print_and_cut::{self, PrintAndCutStateSnapshot};

/// Solve and activate session Print and Cut alignment for the chosen mode once both target pairs are set.
pub fn activate_print_and_cut(
    svc: Arc<ServiceContext>,
    mode: PrintAndCutMode,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::activate_print_and_cut(&svc, mode).map_err(|e| e.to_string())
}

/// Capture slot 1 or 2 Print and Cut machine position from the laser head or manual mm, disarming active alignment.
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

/// Clear all session Print and Cut targets, machine positions and active alignment, returning the reset state.
pub fn clear_print_and_cut(svc: Arc<ServiceContext>) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::clear_print_and_cut(&svc).map_err(|e| e.to_string())
}

/// Return session Print and Cut targets, positions, active alignment and previews, auto-clearing on bed changes.
pub fn get_print_and_cut_state(
    svc: Arc<ServiceContext>,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::get_print_and_cut_state(&svc).map_err(|e| e.to_string())
}

/// Set Print and Cut design target slot 1 or 2 in canvas mm and disarm any active alignment.
pub fn set_print_and_cut_target(
    svc: Arc<ServiceContext>,
    slot: u8,
    x_mm: f64,
    y_mm: f64,
) -> Result<PrintAndCutStateSnapshot, String> {
    print_and_cut::set_print_and_cut_target(&svc, slot, x_mm, y_mm).map_err(|e| e.to_string())
}
