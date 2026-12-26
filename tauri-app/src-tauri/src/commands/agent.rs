use std::sync::Arc;

use beambench_service::ServiceContext;
use beambench_service::agent::{self, AgentSelectionSyncInput};
use tauri::State;

#[tauri::command]
pub fn agent_sync_selection(
    svc: State<'_, Arc<ServiceContext>>,
    selected_object_ids: Vec<String>,
    selected_layer_id: Option<String>,
    project_id: Option<String>,
    frontend_updated_at_ms: f64,
) -> Result<(), String> {
    agent::sync_selection(
        &svc,
        AgentSelectionSyncInput {
            selected_object_ids,
            selected_layer_id,
            project_id,
            frontend_updated_at_ms,
        },
    )
    .map_err(|e| e.to_string())
}

// Use an app-local event, not the service broadcast (also visible on WebSocket).
// A unique reply channel keeps a late answer from completing another request.
fn workspace(
    app: tauri::AppHandle,
    action: serde_json::Value,
) -> Result<serde_json::Value, String> {
    use tauri::{Emitter, Listener};
    let id = uuid::Uuid::new_v4();
    let reply = format!("workspace-reply-{id}");
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let listener = app.once(reply.clone(), move |event| {
        let _ = send.send(event.payload().to_owned());
    });
    let request =
        serde_json::json!({"type":"workspace.request","payload":{"id":id,"action":action}});
    let interactive = matches!(action["action"].as_str(),Some(id) if id.starts_with("file.") || id.starts_with("edit.image."));
    let sent = app.emit("agent-workspace", request);
    let result = sent.map_err(|e| e.to_string()).and_then(|_| {
        if interactive {
            return receive.recv().map_err(|e| e.to_string());
        }
        receive
            .recv_timeout(std::time::Duration::from_secs(15))
            .map_err(|_| {
                "Desktop did not acknowledge the action. Inspect workspace_state before retrying."
                    .to_owned()
            })
    });
    app.unlisten(listener);
    let response: serde_json::Value = serde_json::from_str(&result?).map_err(|e| e.to_string())?;
    if let Some(error) = response["error"].as_str() {
        return Err(error.to_owned());
    }
    response
        .get("state")
        .cloned()
        .ok_or_else(|| "Missing workspace response".to_string())
}

/// Inspect current selection, canvas, panels and available workspace actions.
pub fn workspace_state(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"state"}))
}

/// Replace the selection by object IDs. An empty array clears it.
pub fn workspace_select(
    app: tauri::AppHandle,
    project_id: uuid::Uuid,
    object_ids: Vec<uuid::Uuid>,
    layer_id: Option<uuid::Uuid>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"select","project_id":project_id,"object_ids":object_ids,"layer_id":layer_id}),
    )
}

/// Set zoom in percent, pan in pixels, grid, snapping and side panels. Mode is design or run.
#[allow(clippy::too_many_arguments)]
pub fn workspace_view(
    app: tauri::AppHandle,
    zoom: Option<f64>,
    offset: Option<[f64; 2]>,
    grid: Option<bool>,
    snap_to_grid: Option<bool>,
    snap_to_objects: Option<bool>,
    side_panels: Option<bool>,
    mode: Option<String>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"view","zoom":zoom,"offset":offset,"grid":grid,"snap_to_grid":snap_to_grid,"snap_to_objects":snap_to_objects,"side_panels":side_panels,"mode":mode}),
    )
}

/// Execute an enabled action from workspace_state on the specified project and selection.
pub fn workspace_action(
    app: tauri::AppHandle,
    project_id: Option<uuid::Uuid>,
    selected_ids: Vec<uuid::Uuid>,
    action: String,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"action","project_id":project_id,"selected_ids":selected_ids,"action":action}),
    )
}

struct FocusSession(tauri::AppHandle, uuid::Uuid);
impl Drop for FocusSession {
    fn drop(&mut self) {
        let _ = workspace(
            self.0.clone(),
            serde_json::json!({"kind":"focus.end","session":self.1}),
        );
    }
}

pub fn focus_camera(app: tauri::AppHandle) -> beambench_service::ServiceResult<Box<dyn Send>> {
    let session = FocusSession(app, uuid::Uuid::new_v4());
    workspace(
        session.0.clone(),
        serde_json::json!({"kind":"focus.start","session":session.1}),
    )
    .map_err(beambench_service::ServiceError::invalid_state)?;
    Ok(Box::new(session))
}
