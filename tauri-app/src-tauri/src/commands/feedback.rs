pub(super) use beambench_api::commands::feedback::start_job_diagnostics;
use std::path::PathBuf;
use std::sync::Arc;

use beambench_common::feedback::{
    ConnectionDiagnosticsSnapshot, DiagnosticBundleV1, FeedbackReportInput, SavedReport,
    SubmitFeedbackResponse,
};
use beambench_service::ServiceContext;
use beambench_service::ops::protocol_capture::{
    ProtocolCaptureConfig, ProtocolCaptureResult, ProtocolCaptureStatus,
};
use tauri::State;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub fn get_connection_diagnostics(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ConnectionDiagnosticsSnapshot, String> {
    beambench_api::commands::feedback::get_connection_diagnostics(svc.inner().clone())
}

#[tauri::command]
pub fn preview_feedback_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
) -> Result<DiagnosticBundleV1, String> {
    beambench_api::commands::feedback::preview_feedback_report(svc.inner().clone(), input)
}

/// Show the same sanitized envelope used for transport, including notes and reply address.
#[tauri::command]
pub fn preview_onboarding_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
) -> Result<serde_json::Value, String> {
    beambench_api::commands::feedback::preview_onboarding_report(svc.inner().clone(), input)
}

#[tauri::command]
pub fn save_feedback_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
    path: String,
    discovery: Option<String>,
) -> Result<SavedReport, String> {
    beambench_api::commands::feedback::save_feedback_report(
        svc.inner().clone(),
        input,
        path,
        discovery,
    )
}

#[tauri::command]
pub async fn submit_feedback_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
) -> Result<SubmitFeedbackResponse, String> {
    beambench_api::commands::feedback::submit_feedback_report(svc.inner().clone(), input).await
}

#[tauri::command]
pub async fn submit_discovery_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
    attachment: String,
    nonce: String,
    consent: bool,
) -> Result<SubmitFeedbackResponse, String> {
    beambench_api::commands::feedback::submit_discovery_report(
        svc.inner().clone(),
        input,
        attachment,
        nonce,
        consent,
    )
    .await
}

/// Reveal the saved feedback report file at path in the system file manager.
#[tauri::command]
pub fn reveal_feedback_report(app: tauri::AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .reveal_item_in_dir(PathBuf::from(path))
        .map_err(|e| format!("Failed to reveal report: {e}"))
}

#[tauri::command]
pub fn start_protocol_capture(
    config: ProtocolCaptureConfig,
) -> Result<ProtocolCaptureStatus, String> {
    beambench_api::commands::feedback::start_protocol_capture(config)
}

#[tauri::command]
pub fn stop_protocol_capture() -> Result<ProtocolCaptureResult, String> {
    beambench_api::commands::feedback::stop_protocol_capture()
}

#[tauri::command]
pub fn get_protocol_capture_status() -> Result<ProtocolCaptureStatus, String> {
    beambench_api::commands::feedback::get_protocol_capture_status()
}

// A session-wide log can include unrelated projects. Only return the selected job.
#[tauri::command]
pub fn first_use_console(
    svc: State<'_, Arc<ServiceContext>>,
    start_ms: i64,
    end_ms: i64,
) -> Result<serde_json::Value, String> {
    beambench_api::commands::feedback::first_use_console(svc.inner().clone(), start_ms, end_ms)
}
