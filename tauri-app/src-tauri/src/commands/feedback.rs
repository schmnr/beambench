use std::path::PathBuf;
use std::sync::Arc;

use beambench_common::feedback::{
    ConnectionDiagnosticsSnapshot, DiagnosticBundleV1, FeedbackReportInput, SavedReport,
    SubmitFeedbackResponse,
};
use beambench_service::ServiceContext;
use beambench_service::ops::feedback;
use tauri::State;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub fn get_connection_diagnostics(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<ConnectionDiagnosticsSnapshot, String> {
    feedback::get_connection_diagnostics(&svc).map_err(Into::into)
}

#[tauri::command]
pub fn preview_feedback_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
) -> Result<DiagnosticBundleV1, String> {
    feedback::preview_feedback_report(&svc, input).map_err(Into::into)
}

/// Show the same sanitized envelope used for transport, including notes and reply address.
#[tauri::command]
pub fn preview_onboarding_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
) -> Result<serde_json::Value, String> {
    if input.include_project_file
        || input.kind != beambench_common::feedback::FeedbackKind::Connectivity
        || input
            .source_context
            .as_ref()
            .and_then(|c| c.feature.as_deref())
            .is_none_or(|v| !matches!(v, "machine_onboarding" | "first_use"))
    {
        return Err("Expected a laser onboarding report".into());
    }
    let request =
        feedback::build_submit_request_for_transport(&svc, input).map_err(|e| e.to_string())?;
    serde_json::from_slice(&request.body).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_feedback_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
    path: String,
) -> Result<SavedReport, String> {
    feedback::save_feedback_report(&svc, input, &PathBuf::from(path)).map_err(Into::into)
}

#[tauri::command]
pub async fn submit_feedback_report(
    svc: State<'_, Arc<ServiceContext>>,
    input: FeedbackReportInput,
) -> Result<SubmitFeedbackResponse, String> {
    let transport = feedback::build_submit_request_for_transport(&svc, input.clone())
        .map_err(|e| e.to_string())?;
    let endpoint = std::env::var("BEAMBENCH_FEEDBACK_ENDPOINT")
        .unwrap_or_else(|_| "https://beambench.com/api/feedback/report".to_owned());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to initialize feedback client: {e}"))?;
    let response = client
        .post(&endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(transport.body)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "Submission timed out. Save the report to a file and try again later.".to_owned()
            } else {
                format!("Failed to submit report to {endpoint}: {e}")
            }
        })?;

    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(feedback_error_message(status, &text));
    }

    let result = response
        .json::<SubmitFeedbackResponse>()
        .await
        .map_err(|e| format!("Invalid feedback response: {e}"))?;
    if feedback::record_feedback_submission(&input, result.report_id.clone()).is_err() {
        tracing::warn!("Could not record submitted report in local history");
    }
    feedback::delete_included_panic_files(&svc, &transport.bundle.recent_panics);
    Ok(result)
}

#[tauri::command]
pub fn reveal_feedback_report(app: tauri::AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .reveal_item_in_dir(PathBuf::from(path))
        .map_err(|e| format!("Failed to reveal report: {e}"))
}

fn feedback_error_message(status: reqwest::StatusCode, text: &str) -> String {
    let parsed = serde_json::from_str::<serde_json::Value>(text).ok();
    if let Some(message) = parsed
        .as_ref()
        .and_then(|value| value.get("message"))
        .and_then(serde_json::Value::as_str)
    {
        return message.to_owned();
    }

    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return "Too many reports recently. Save the report to a file and try again later."
            .to_owned();
    }
    if status == reqwest::StatusCode::PAYLOAD_TOO_LARGE {
        return "Feedback report is too large. Save the report to a file instead.".to_owned();
    }
    if status.is_client_error() {
        return format!("Report was rejected ({status}).");
    }
    "Beam Bench could not receive the report right now. Save the report to a file and try again later.".to_owned()
}

use beambench_service::job_diagnostics::{self, Observer};
static OBSERVER: std::sync::Mutex<Option<(i64, Observer)>> = std::sync::Mutex::new(None);

pub(super) fn start_job_diagnostics(start: Option<i64>) -> job_diagnostics::Guard {
    let observation = start.map(|ms| (ms, Observer::default()));
    let active = observation.as_ref().map(|(_, s)| s.clone());
    if let Ok(mut slot) = OBSERVER.lock() {
        *slot = observation;
    }
    job_diagnostics::scope(active)
}

// A session-wide log can include unrelated projects. Only return the selected job.
#[tauri::command]
pub fn first_use_console(
    svc: State<'_, Arc<ServiceContext>>,
    start_ms: i64,
    end_ms: i64,
) -> Result<serde_json::Value, String> {
    let observer = OBSERVER.lock().ok().and_then(|mut s| {
        if s.as_ref()?.0 != start_ms {
            return None;
        }
        s.take().map(|(_, o)| o)
    });
    let Some(observer) = observer else {
        return Ok(serde_json::Value::Null);
    };
    let mut entries = Vec::new();
    for sample in observer.samples() {
        let at = chrono::DateTime::<chrono::Utc>::from(sample.at);
        if !(start_ms..=end_ms).contains(&at.timestamp_millis()) {
            continue;
        }
        let bytes = sample.prefix[..sample.size.min(sample.prefix.len())]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        entries.push(
            serde_json::json!({"timestamp":at,"direction":if sample.sent{"sent"}else{"received"},
            "content":bytes,"size":sample.size,"channel":if sample.list{"list"}else{"control"}}),
        );
    }
    let mut result = serde_json::json!({});
    let guard = svc
        .last_terminal_job
        .lock()
        .map_err(|_| "Job evidence unavailable")?;
    if let Some(job) = guard.as_ref()
        && let Ok(stamp) = chrono::DateTime::parse_from_rfc3339(&job.captured_at)
        && (start_ms..=end_ms).contains(&stamp.timestamp_millis())
    {
        let captured = stamp.timestamp_millis();
        if entries.is_empty() {
            entries=job.job_console.iter().rev()
                .filter(|e| (start_ms..=captured).contains(&e.timestamp.timestamp_millis()))
                .take(200)
                .map(|e|serde_json::json!({"timestamp":e.timestamp,"direction":e.direction,"content":e.content.chars().take(256).collect::<String>()}))
                .collect();
            entries.reverse();
        }
        result["runState"] = serde_json::json!(job.machine_run_state);
        result["sessionState"] = serde_json::json!(job.session_state);
    }
    result["entries"] = serde_json::Value::Array(entries);
    Ok(result)
}
