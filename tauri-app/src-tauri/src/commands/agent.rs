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

/// Calculate a dialog result without writing to a controller or project. Use task "list" for inputs.
pub fn workspace_assist(
    app: tauri::AppHandle,
    task: String,
    input: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"assist","task":task,"input":input}),
    )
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

/// Control the open preview. Transport accepts play, pause, next, previous, start or end. Times are seconds.
pub fn workspace_preview(
    app: tauri::AppHandle,
    id: String,
    transport: Option<String>,
    seconds: Option<f64>,
    speed: Option<f64>,
    travel: Option<bool>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"preview","id":id,"transport":transport,"seconds":seconds,"speed":speed,"travel":travel}),
    )
}

/// Read desktop job options, panel layout, tool defaults, editing state and local library preferences.
pub fn workspace_status(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"preferences",}))
}

/// Change desktop defaults using fields from workspace_status. Jog units are mm and mm/min.
#[allow(clippy::too_many_arguments)]
pub fn workspace_preferences(
    app: tauri::AppHandle,
    job_options: Option<serde_json::Value>,
    jog_mm: Option<f64>,
    jog_feed: Option<f64>,
    text_defaults: Option<serde_json::Value>,
    dock_settings: Option<serde_json::Value>,
    nest_settings: Option<serde_json::Value>,
    drawer: Option<bool>,
    tab: Option<String>,
    favorite_fonts: Option<Vec<String>>,
    recent_fonts: Option<Vec<String>>,
    collapsed_materials: Option<Vec<String>>,
    thumbnail_size: Option<u32>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"preferences","job_options":job_options,"jog_mm":jog_mm,"jog_feed":jog_feed,"text_defaults":text_defaults,"dock_settings":dock_settings,"nest_settings":nest_settings,"drawer":drawer,"tab":tab,"favorite_fonts":favorite_fonts,"recent_fonts":recent_fonts,"collapsed_materials":collapsed_materials,"thumbnail_size":thumbnail_size}),
    )
}

/// Dock, float or activate a panel by ID and zone, or resize workspace columns in pixels.
#[allow(clippy::too_many_arguments)]
pub fn workspace_layout(
    app: tauri::AppHandle,
    command: Option<String>,
    panel: Option<String>,
    zone: Option<String>,
    index: Option<u32>,
    rect: Option<[i32; 4]>,
    left: Option<u32>,
    right: Option<u32>,
    bottom: Option<u32>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"layout","command":command,"panel":panel,"zone":zone,"index":index,"rect":rect,"left":left,"right":right,"bottom":bottom}),
    )
}

/// Remember work light on/off and brightness (0–100) for a profile when it reconnects.
pub fn workspace_light(
    app: tauri::AppHandle,
    profile_id: uuid::Uuid,
    on: Option<bool>,
    brightness: Option<u8>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"light","profile_id":profile_id,"on":on,"brightness":brightness}),
    )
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

/// Set live viewing in the open camera panel and adjust exposure or shadows. Poll for playback and errors.
pub fn workspace_live_camera(
    app: tauri::AppHandle,
    watch: Option<bool>,
    exposure: Option<f64>,
    shadows: Option<f64>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"live","watch":watch,"exposure":exposure,"shadows":shadows}),
    )
}

/// Read the offered version, download progress, restart status and blocking conditions.
pub fn workspace_update_status(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"update",}))
}

/// Check, snooze, skip, install and restart, or open or close the update dialog. Poll workspace_update_status.
pub fn workspace_update(
    app: tauri::AppHandle,
    command: String,
) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"update","command":command}))
}

/// Measure linear (two XY points), angle (two pairs of endpoints), radius, gap or objects by ID, in mm. Omit mode for current readout.
pub fn workspace_measure(
    app: tauri::AppHandle,
    mode: Option<String>,
    points: Option<Vec<[f64; 2]>>,
    object_ids: Option<Vec<uuid::Uuid>>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"measure","mode":mode,"points":points,"object_ids":object_ids}),
    )
}

/// Send hover, click, double or drag to an artwork tool with XY points in mm. Use isolate with an object path.
#[allow(clippy::too_many_arguments)]
pub fn workspace_canvas(
    app: tauri::AppHandle,
    project_id: uuid::Uuid,
    tool: String,
    command: String,
    points: Option<Vec<[f64; 2]>>,
    path: Option<Vec<uuid::Uuid>>,
    shift: Option<bool>,
    ctrl: Option<bool>,
    alt: Option<bool>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"canvas","project_id":project_id,"tool":tool,"command":command,"points":points,"path":path,"shift":shift,"ctrl":ctrl,"alt":alt}),
    )
}

/// Inspect or set the main window in physical pixels. Commands are minimize, maximize, restore and focus.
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
        serde_json::json!({"position":window.outer_position().map_err(err)?,"size":window.inner_size().map_err(err)?,"maximized":window.is_maximized().map_err(err)?,"minimized":window.is_minimized().map_err(err)?}),
    )
}

/// Read the guided driver check, observations and traffic summary.
pub fn workspace_first_use_status(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"firstUse",}))
}

/// Arm, begin, cancel or decline a guided driver check. Supply the returned diagnostic_ms to job start.
pub fn workspace_first_use(
    app: tauri::AppHandle,
    command: String,
    repeat: Option<bool>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"firstUse","command":command,"repeat":repeat}),
    )
}

/// Prepare an assessment from the operator’s observations for preview or submission.
pub fn workspace_first_use_report(
    app: tauri::AppHandle,
    observed: String,
    notes: Option<String>,
    raw: Option<bool>,
    physical: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"firstUseReport","observed":observed,"notes":notes,"raw":raw,"physical":physical}),
    )
}

/// Discard the pending driver review or mark a submitted report complete.
pub fn workspace_first_use_finish(
    app: tauri::AppHandle,
    submitted: bool,
) -> Result<serde_json::Value, String> {
    workspace(
        app,
        serde_json::json!({"kind":"firstUseFinish","submitted":submitted}),
    )
}

/// List desktop GRBL and Ruida editor snapshots, including legacy settings saved on this computer.
pub fn workspace_backups(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    workspace(app, serde_json::json!({"kind":"backups",}))
}
