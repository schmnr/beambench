use std::path::PathBuf;
use std::sync::Arc;

use beambench_common::feedback::{
    ConnectionDiagnosticsSnapshot, DiagnosticBundleV1, FeedbackReportInput, SavedReport,
    SubmitFeedbackResponse,
};
use beambench_service::ServiceContext;
use beambench_service::ops::feedback;
use beambench_service::ops::protocol_capture::{
    self, ProtocolCaptureConfig, ProtocolCaptureResult, ProtocolCaptureStatus,
};

const UNCONFIRMED: &str = "Recording delivery could not be confirmed. Retry here or save locally.";
const TOO_LARGE: &str = "Selected data is too large. Select fewer recordings or save locally.";

fn pack_discovery(
    report: serde_json::Value,
    attachment: String,
    nonce: String,
    consent: bool,
) -> Result<(Vec<u8>, String), String> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    if !consent
        || nonce.len() != 64
        || !nonce
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("Recording consent required".into());
    }
    if attachment.len() > 64 * 1024 * 1024 {
        return Err(TOO_LARGE.into());
    }
    let sha256 = format!("{:x}", Sha256::digest(attachment.as_bytes()));
    let envelope=serde_json::to_vec(&serde_json::json!({
 "report":report,"attachment":attachment,"consent":"send-selected-discovery-v1","nonce":nonce,"sha256":sha256
 })).map_err(|_|UNCONFIRMED)?;
    if envelope.len() > 64 * 1024 * 1024 {
        return Err(TOO_LARGE.into());
    }
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&envelope).map_err(|_| UNCONFIRMED)?;
    let bytes = gzip.finish().map_err(|_| UNCONFIRMED)?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(TOO_LARGE.into());
    }
    Ok((bytes, sha256))
}

fn verify_discovery(
    receipt: serde_json::Value,
    digest: &str,
) -> Result<SubmitFeedbackResponse, String> {
    let id = receipt["report_id"].as_str().ok_or(UNCONFIRMED)?;
    if receipt["driver_sha256"].as_str() != Some(digest)
        || id.len() != 34
        || !id.starts_with("r-")
        || !id[2..]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(UNCONFIRMED.into());
    }
    Ok(SubmitFeedbackResponse {
        report_id: id.to_string(),
    })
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

pub fn start_job_diagnostics(start: Option<i64>) -> job_diagnostics::Guard {
    let observation = start.map(|ms| (ms, Observer::default()));
    let active = observation.as_ref().map(|(_, s)| s.clone());
    if let Ok(mut slot) = OBSERVER.lock() {
        *slot = observation;
    }
    job_diagnostics::scope(active)
}

/// Consume and return wire or job console entries in start_ms to end_ms for a matching first-use run, or null.
pub fn first_use_console(
    svc: Arc<ServiceContext>,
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

/// Return a diagnostics snapshot of recent connection events, detected ports and controller status.
pub fn get_connection_diagnostics(
    svc: Arc<ServiceContext>,
) -> Result<ConnectionDiagnosticsSnapshot, String> {
    feedback::get_connection_diagnostics(&svc).map_err(Into::into)
}

/// Return active state, listen address, frame counts, redaction count and output path for protocol capture.
pub fn get_protocol_capture_status() -> Result<ProtocolCaptureStatus, String> {
    Ok(protocol_capture::protocol_capture_status())
}

/// Build and return the redacted diagnostic feedback bundle for review without saving or uploading it.
pub fn preview_feedback_report(
    svc: Arc<ServiceContext>,
    input: FeedbackReportInput,
) -> Result<DiagnosticBundleV1, String> {
    feedback::preview_feedback_report(&svc, input).map_err(Into::into)
}

/// Show the same sanitized envelope used for transport, including notes and reply address.
pub fn preview_onboarding_report(
    svc: Arc<ServiceContext>,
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

/// Save the diagnostic feedback report and optional discovery attachment to path and return saved metadata.
pub fn save_feedback_report(
    svc: Arc<ServiceContext>,
    input: FeedbackReportInput,
    path: String,
    discovery: Option<String>,
) -> Result<SavedReport, String> {
    feedback::save_report_with_attachment(&svc, input, &PathBuf::from(path), discovery.as_deref())
        .map_err(Into::into)
}

/// Start a loopback auto-redacting TCP, UDP or serial capture proxy and return status, failing if already active.
pub fn start_protocol_capture(
    config: ProtocolCaptureConfig,
) -> Result<ProtocolCaptureStatus, String> {
    protocol_capture::start_protocol_capture(config).map_err(Into::into)
}

/// Stop the active protocol capture proxy, write its redacted ZIP archive to disk and return the summary.
pub fn stop_protocol_capture() -> Result<ProtocolCaptureResult, String> {
    protocol_capture::stop_protocol_capture().map_err(Into::into)
}

/// Upload a consented laser onboarding discovery report with attachment, verify its receipt and return report_id.
pub async fn submit_discovery_report(
    svc: Arc<ServiceContext>,
    input: FeedbackReportInput,
    attachment: String,
    nonce: String,
    consent: bool,
) -> Result<SubmitFeedbackResponse, String> {
    if !consent
        || !input.source_context.as_ref().is_some_and(|ctx| {
            ctx.source == "laser_onboarding" && ctx.feature.as_deref() == Some("machine_onboarding")
        })
    {
        return Err("Expected an authorized discovery report".into());
    }
    let report = preview_onboarding_report(svc, input.clone())?;
    let (bytes, digest) =
        tokio::task::spawn_blocking(move || pack_discovery(report, attachment, nonce, consent))
            .await
            .map_err(|_| UNCONFIRMED)??;
    // Use the configured feedback server, but never follow redirects with recordings.
    let endpoint = std::env::var("BEAMBENCH_FEEDBACK_ENDPOINT")
        .unwrap_or_else(|_| "https://beambench.com/api/feedback/report".to_owned());
    let mut url =
        reqwest::Url::parse(&endpoint).map_err(|e| format!("Invalid feedback endpoint: {e}"))?;
    url.path_segments_mut()
        .map_err(|_| "Expected a feedback server URL")?
        .pop_if_empty()
        .push("discovery");
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .map_err(|e| format!("Failed to initialize feedback client: {e}"))?
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/gzip")
        .body(bytes)
        .send()
        .await
        .map_err(|e| format!("{UNCONFIRMED} {}", e.without_url()))?;
    if response.status() == reqwest::StatusCode::PAYLOAD_TOO_LARGE {
        return Err(TOO_LARGE.into());
    }
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "{status}: {}",
            feedback_error_message(status, &text)
        ));
    }
    let result = verify_discovery(
        response
            .json()
            .await
            .map_err(|e| format!("{UNCONFIRMED} Invalid receipt: {}", e.without_url()))?,
        &digest,
    )?;
    if let Err(e) = super::agent::remember_discovery(&result.report_id) {
        tracing::warn!("Could not link discovery report: {e}");
    }
    if feedback::record_feedback_submission(&input, result.report_id.clone()).is_err() {
        tracing::warn!("Could not record submitted report in local history");
    }
    Ok(result)
}

/// Upload a diagnostic feedback report, clear included panic files on success and return report_id.
pub async fn submit_feedback_report(
    svc: Arc<ServiceContext>,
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

#[cfg(test)]
mod discovery_delivery {
    use super::*;
    use serde_json::json;
    #[test]
    fn requires_consent_and_exact_receipt() {
        let nonce = "3".repeat(64);
        let data = r#"{"model":"test µ"}"#;
        assert!(pack_discovery(json!({}), data.into(), nonce.clone(), false).is_err());
        let (bytes, digest) = pack_discovery(json!({}), data.into(), nonce, true).unwrap();
        let env: serde_json::Value =
            serde_json::from_reader(flate2::read::GzDecoder::new(bytes.as_slice())).unwrap();
        assert_eq!(env["attachment"], data);
        assert_eq!(env["sha256"], digest);
        assert_eq!(env["consent"], "send-selected-discovery-v1");
        let id = format!("r-{}", "a".repeat(32));
        assert!(verify_discovery(json!({"report_id":id}), &digest).is_err());
        assert!(
            verify_discovery(json!({"report_id":id,"driver_sha256":"wrong"}), &digest).is_err()
        );
        assert!(verify_discovery(json!({"report_id":id,"driver_sha256":digest}), &digest).is_ok());
    }
}
