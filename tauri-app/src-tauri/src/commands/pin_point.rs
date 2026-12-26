use std::sync::Arc;

use beambench_service::ServiceContext;
use beambench_service::ops::pin_point::{PinPointBoundaryResult, PinPointCoord, PinPointMode};
use tauri::State;

#[tauri::command]
pub async fn capture_pin_point_position(
    svc: State<'_, Arc<ServiceContext>>,
    manual_x_mm: Option<f64>,
    manual_y_mm: Option<f64>,
) -> Result<PinPointCoord, String> {
    beambench_api::commands::pin_point::capture_pin_point_position(
        svc.inner().clone(),
        manual_x_mm,
        manual_y_mm,
    )
    .await
}

#[tauri::command]
pub fn apply_pin_point_boundary(
    svc: State<'_, Arc<ServiceContext>>,
    mode: PinPointMode,
    points: Vec<[f64; 2]>,
    label: Option<String>,
    lock_object: Option<bool>,
) -> Result<PinPointBoundaryResult, String> {
    beambench_api::commands::pin_point::apply_pin_point_boundary(
        svc.inner().clone(),
        mode,
        points,
        label,
        lock_object,
    )
}
