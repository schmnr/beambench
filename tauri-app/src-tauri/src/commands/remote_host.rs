use beambench_api::commands::Integrations;
use beambench_service::{ServiceContext, ops::planning::SessionJobOptions};
use serde_json::Value;
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub async fn remote_host_settings(remote: State<'_, Arc<Integrations>>) -> Result<Value, String> {
    beambench_api::commands::remote_host::remote_host_settings(&remote.remote).await
}

#[tauri::command]
pub async fn remote_host_configure(
    remote: State<'_, Arc<Integrations>>,
    url: String,
    token: String,
) -> Result<Value, String> {
    beambench_api::commands::remote_host::remote_host_configure(&remote.remote, url, token, None)
        .await
}

#[tauri::command]
pub async fn remote_host_request(
    remote: State<'_, Arc<Integrations>>,
    path: String,
    body: Option<Value>,
) -> Result<Value, String> {
    beambench_api::commands::remote_host::remote_host_request(&remote.remote, path, body).await
}

#[tauri::command]
pub async fn remote_host_prepare(
    remote: State<'_, Arc<Integrations>>,
    ctx: State<'_, Arc<ServiceContext>>,
    profile_id: String,
    options: SessionJobOptions,
) -> Result<Value, String> {
    beambench_api::commands::remote_host::remote_host_prepare(
        beambench_api::commands::Destructive(false),
        &remote.remote,
        ctx.inner().clone(),
        profile_id,
        options,
    )
    .await
}
