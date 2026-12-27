use std::sync::Arc;

use beambench_service::ServiceContext;
use beambench_service::agent::{self, AgentSelectionSyncInput};
use tauri::State;

#[tauri::command]
pub fn sync_editor_choices(choices: serde_json::Value) -> Result<serde_json::Value, String> {
    beambench_api::commands::agent::sync_editor_choices(choices)
}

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
pub(crate) fn workspace(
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
    let interactive = matches!(
        action["command"].as_str(),
        Some(
            "apply"
                | "save"
                | "submit"
                | "generate_preview"
                | "create_copies"
                | "line_up"
                | "place_pattern"
        )
    ) || matches!(action["action"].as_str(),Some(id) if id.starts_with("file.") || id.starts_with("edit.image."));
    let sent = app.emit("agent-workspace", request);
    let result = sent.map_err(|e| e.to_string()).and_then(|_| {
        receive
            .recv_timeout(std::time::Duration::from_secs(if interactive { 300 } else { 15 }))
            .map_err(|_| {
                "Desktop did not acknowledge the action. A dialog may still be open. Inspect workspace_state before retrying."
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

/// Use the current dialog id and an available command from workspace_state. Supply field and value for change.
pub fn workspace_dialog(
    app: tauri::AppHandle,
    id: String,
    command: String,
    field: Option<String>,
    value: Option<serde_json::Value>,
    frame: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"dialog","id":id,"command":command,"field":field,"value":value,"frame":frame}),
    )
}

/// Choose Don’t Save for the current unsaved project prompt.
pub fn workspace_discard(app: tauri::AppHandle, id: String) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"discard","id":id}))
}

/// Switch the desktop between local and remote control when both are idle.
pub fn workspace_remote_mode(
    app: tauri::AppHandle,
    remote: bool,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"remoteMode","remote":remote}),
    )
}

/// Inspect or set the main window in physical pixels. Commands are show, hide, minimize, maximize, restore and focus.
pub fn workspace_window(
    app: tauri::AppHandle,
    command: Option<String>,
    position: Option<[i32; 2]>,
    size: Option<[u32; 2]>,
) -> Result<serde_json::Value, String> {
    use tauri::Manager;
    let window = app.get_webview_window("main").ok_or("No main window")?;
    let err = |e: tauri::Error| e.to_string();
    match command.as_deref() {
        Some("show") => window.show(),
        Some("hide") => window.hide(),
        Some("minimize") => window.minimize(),
        Some("maximize") => window.maximize(),
        Some("restore") => window.unminimize().and_then(|()| window.unmaximize()),
        Some("focus") => window.set_focus(),
        None => Ok(()),
        _ => return Err("Unknown window command".into()),
    }
    .map_err(err)?;
    if let Some([x, y]) = position {
        window
            .set_position(tauri::PhysicalPosition::new(x, y))
            .map_err(err)?;
    }
    if let Some([w, h]) = size {
        window
            .set_size(tauri::PhysicalSize::new(w, h))
            .map_err(err)?;
    }
    Ok(
        serde_json::json!({"visible":window.is_visible().map_err(err)?,"position":window.outer_position().map_err(err)?,"size":window.inner_size().map_err(err)?,"maximized":window.is_maximized().map_err(err)?,"minimized":window.is_minimized().map_err(err)?}),
    )
}
