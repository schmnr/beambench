use std::sync::Arc;

use beambench_service::ServiceContext;
use beambench_service::ops::pin_point::{
    self, PinPointBoundaryResult, PinPointCoord, PinPointMode,
};
use tauri::State;

#[tauri::command]
pub async fn capture_pin_point_position(
    svc: State<'_, Arc<ServiceContext>>,
    manual_x_mm: Option<f64>,
    manual_y_mm: Option<f64>,
) -> Result<PinPointCoord, String> {
    let svc = svc.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        pin_point::capture_pin_point_position(&svc, manual_x_mm, manual_y_mm)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Failed to capture Pin-Point position: {e}"))?
}

#[tauri::command]
pub fn apply_pin_point_boundary(
    svc: State<'_, Arc<ServiceContext>>,
    mode: PinPointMode,
    points: Vec<[f64; 2]>,
    label: Option<String>,
    lock_object: Option<bool>,
) -> Result<PinPointBoundaryResult, String> {
    pin_point::apply_pin_point_boundary(&svc, mode, points, label, lock_object.unwrap_or(true))
        .map_err(|e| e.to_string())
}
