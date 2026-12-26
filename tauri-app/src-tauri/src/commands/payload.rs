use beambench_api::commands::payload;
use beambench_service::{ServiceContext, ops::onboarding};
use serde_json::Value;
use std::sync::Arc;
use tauri::{Emitter, State};
use tauri_plugin_dialog::DialogExt;
#[tauri::command]
pub async fn onboarding_adapters() -> Result<Vec<(String, String)>, String> {
    payload::onboarding_adapters().await
}
#[tauri::command]
pub async fn onboarding_network_lasers(
    svc: State<'_, Arc<ServiceContext>>,
) -> Result<Vec<String>, String> {
    payload::onboarding_network_lasers(svc.inner().clone()).await
}
/// Capture live network traffic for 1 to 12 seconds or pick an offline pcap or hex log file, returning trace data.
#[tauri::command]
pub async fn onboarding_payload(
    svc: State<'_, Arc<ServiceContext>>,
    window: tauri::Window,
    seconds: u64,
    endpoint: Option<String>,
    adapter: Option<String>,
) -> Result<Value, String> {
    let svc = svc.inner().clone();
    let picker = window.clone();
    let offline = adapter.as_deref() == Some("offline");
    let path = if offline || (adapter.is_none() && endpoint.is_none()) {
        let Some(file) = tokio::task::spawn_blocking(move || {
            let dialog = picker.dialog().file();
            if offline {
                dialog.add_filter("Classic Ethernet pcap", &["pcap", "cap"])
            } else {
                dialog.add_filter("Single laser hex log", &["log", "csv", "txt"])
            }
            .blocking_pick_file()
        })
        .await
        .map_err(|e| e.to_string())?
        else {
            return Ok(Value::Null);
        };
        Some(file.into_path().map_err(|e| e.to_string())?)
    } else {
        None
    };
    payload::capture(
        svc,
        payload::RecordingSource {
            path,
            ready: Box::new(move |seconds| {
                let _ = window.emit("onboarding-recorder-ready", seconds);
            }),
        },
        seconds,
        endpoint,
        adapter,
    )
    .await
}

/// Open a folder picker for a laser settings directory and return sanitized configuration evidence or null.
#[tauri::command]
pub async fn onboarding_settings(
    svc: State<'_, Arc<ServiceContext>>,
    window: tauri::Window,
    suggest: bool,
    unknown: Option<bool>,
) -> Result<Option<Value>, String> {
    let svc = Arc::clone(&svc);
    tokio::task::spawn_blocking(move || {
        let mut picker = window
            .dialog()
            .file()
            .set_title("Choose the laser software or settings folder");
        if let Some(dir) = onboarding::software::suggest() {
            picker = picker.set_directory(dir);
        } else if suggest
            && !unknown.unwrap_or(false)
            && let Ok(found) = beambench_service::ops::bsl_setup::discover_bsl_setup(&svc)
            && let Some(item) = found.parameter_roots.first()
        {
            picker = picker.set_directory(&item.dir);
        }
        let Some(folder) = picker.blocking_pick_folder() else {
            return Ok(None);
        };
        let path = folder.into_path().map_err(|_| "Choose a local folder.")?;
        if unknown.unwrap_or(false) {
            onboarding::configuration::inspect_unknown(&path).map(Some)
        } else {
            onboarding::configuration::inspect(&path).map(Some)
        }
    })
    .await
    .map_err(|_| "Could not read these settings.".to_owned())?
}

/// Prompt for a new .json path and save a beam-bench-transfers-v1 recording, returning false if cancelled.
#[tauri::command]
pub async fn onboarding_save_payload(window: tauri::Window, trace: Value) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        const BAD: &str = "Invalid recording file.";
        let Some(fp) = window
            .dialog()
            .file()
            .set_file_name("laser-transfers.json")
            .add_filter("Private laser recording", &["json"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = fp.into_path().map_err(|_| BAD)?;
        payload::save_recording(path.to_string_lossy().into_owned(), trace)
    })
    .await
    .map_err(|e| e.to_string())?
}
