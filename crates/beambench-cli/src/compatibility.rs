//! Compare the live API with this client. A release number alone cannot
//! distinguish builds made from different commits during development.
use beambench_service::agent::JOB_SETUP_FEATURES;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use super::local_api_json_request_with_status;

fn revision(value: &str) -> Option<&str> {
    (!value.is_empty() && value != "unknown-git-sha").then_some(value)
}

fn registry() -> Option<Value> {
    let (status, value) =
        local_api_json_request_with_status(Method::GET, "/api/v1/agent/capabilities", None).ok()?;
    (status.is_success() && value["capabilities"].is_array()).then_some(value)
}

fn support(host: &Value, id: &str) -> Option<bool> {
    if let Some(features) = host["job_setup_features"].as_array() {
        return Some(features.iter().any(|feature| feature == id));
    }
    let entries = host["capabilities"].as_array()?;
    if let Some(entry) = entries.iter().find(|entry| entry["id"] == id) {
        return match entry["status"].as_str()? {
            "supported" => Some(true),
            "partial" => None,
            _ => Some(false),
        };
    }
    // Earlier builds shipped frame verification and cover reads before
    // advertising them separately. The three job routes always had IDs.
    (id.starts_with("job.") && entries.iter().any(|entry| entry["id"] == "job.start"))
        .then_some(false)
}

pub(super) fn client_info(state: &Value) -> Value {
    let host_version = state["app_version"]
        .as_str()
        .or_else(|| state["app"]["version"].as_str());
    let legacy = (host_version.is_some()
        && !state["job_setup_features"].is_array()
        && !state["capabilities"].is_array())
    .then(registry)
    .flatten();
    let catalog = legacy.as_ref().unwrap_or(state);
    let local = beambench_service::ops::app::get_build_info();
    let git_sha = revision(&local.git_sha);
    let host_git_sha = state["git_sha"]
        .as_str()
        .or_else(|| catalog["git_sha"].as_str())
        .and_then(revision);
    let versions_match = host_version.map(|v| v == local.version);
    let builds_match = git_sha.zip(host_git_sha).map(|(a, b)| a == b);
    let mut features = json!({});
    let mut missing = Vec::new();
    let mut unknown = Vec::new();
    for &id in JOB_SETUP_FEATURES {
        let supported = support(catalog, id);
        features[id] = json!(supported);
        match supported {
            Some(false) => missing.push(id),
            None => unknown.push(id),
            Some(true) => {}
        }
    }
    let mut warnings = vec![];
    if versions_match == Some(false) || builds_match == Some(false) {
        warnings.push("The CLI and host were built from different versions or revisions.".into());
    }
    if !missing.is_empty() {
        warnings.push(format!("Host lacks support for {}.", missing.join(", ")));
    }
    if !unknown.is_empty() {
        warnings.push(format!(
            "Host support is unverified for {}.",
            unknown.join(", ")
        ));
    }
    json!({
        "executable": std::env::current_exe().ok(),
        "version": local.version, "host_version": host_version, "versions_match": versions_match,
        "git_sha": git_sha, "host_git_sha": host_git_sha, "builds_match": builds_match,
        "features": features, "warnings": warnings
    })
}

/// Some older hosts reject every unknown POST as a disabled "unclassified"
/// permission. A catalog lookup can explain that denial, never authorize it.
pub(super) fn error_body(status: StatusCode, path: &str, body: Value) -> Value {
    let endpoint = path.split('?').next().unwrap_or(path);
    let unclassified = status == StatusCode::FORBIDDEN
        && body["error_code"] == "PERMISSION_DENIED"
        && body["permission"] == "unclassified";
    let empty = match &body {
        Value::Null => true,
        Value::Object(fields) => fields.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    };
    if !empty && !unclassified {
        return body;
    }
    let (code, message) = if unclassified {
        let feature = match endpoint {
            "/api/v1/jobs/review" => Some("job.review"),
            "/api/v1/jobs/start-reviewed" => Some("job.start_reviewed"),
            _ => None,
        };
        if feature.is_some_and(|id| registry().and_then(|host| support(&host, id)) == Some(false)) {
            (
                "UNSUPPORTED_ENDPOINT",
                "The host does not advertise this operation. Use a matching host build.",
            )
        } else {
            (
                "UNCLASSIFIED_OPERATION",
                "The host could not classify this operation and blocked it. Check the host build and agent capabilities.",
            )
        }
    } else if status == StatusCode::NOT_FOUND
        && matches!(
            endpoint,
            "/api/v1/machine/bsl/cover" | "/api/v1/jobs/review" | "/api/v1/jobs/start-reviewed"
        )
    {
        (
            "UNSUPPORTED_ENDPOINT",
            "This endpoint was not found. Check agent capabilities and the running host build.",
        )
    } else {
        (
            "HTTP_ERROR",
            "The host returned an empty error response. Check the endpoint and the running host.",
        )
    };
    let mut message = format!("{status} for {endpoint}. {message}");
    if empty && endpoint.starts_with("/api/v1/jobs/start") {
        message.push_str(" Verify the job outcome before any retry.");
    }
    let mut result = json!({
        "error_code":code, "http_status":status.as_u16(), "endpoint":endpoint,
        "message":message,
    });
    if unclassified {
        result["host_error"] = body;
    }
    result
}
