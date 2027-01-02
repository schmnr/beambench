//! Window-independent workspace operations. A desktop session remains the
//! authority for its own selection and any in-progress edits.
use beambench_service::{
    ServiceContext,
    agent::{AgentSelectionSnapshot, AgentSelectionSyncInput, sync_selection},
};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};
use uuid::Uuid;

pub(crate) mod canvas;
mod controller;
mod design;
mod setup;

mod settings;
pub(crate) use settings::backups as editor_backups;
pub use settings::{sync_editor_choices, sync_light};
mod editing;
pub(crate) mod editor;
mod evidence;
pub(crate) mod first;
pub(crate) mod framing;
pub(crate) mod live;
mod preview;
mod updates;

#[derive(Default)]
pub struct Session {
    pub(super) outline: Arc<tokio::sync::Mutex<()>>,
    follow: std::sync::Mutex<Option<framing::Follow>>,
    measure: std::sync::Mutex<Value>,
    settings: std::sync::Mutex<settings::State>,
    first: std::sync::Mutex<first::State>,
    preview: std::sync::Mutex<Option<preview::Timeline>>,
    camera: std::sync::Mutex<live::State>,
    update: std::sync::Mutex<Value>,
    clipboard: std::sync::Mutex<editing::Clipboard>,
}

/// Take a fresh snapshot on each pedal edge. Missing selection must never
/// turn a selection-only request into a whole-project launch.
pub(crate) fn pedal_options(
    session: &Session,
    ctx: &ServiceContext,
) -> Result<beambench_service::ops::planning::SessionJobOptions, String> {
    let prefs = session.settings.lock().map_err(|e| e.to_string())?.prefs["job_options"].clone();
    let mut options: beambench_service::ops::planning::SessionJobOptions =
        serde_json::from_value(prefs).map_err(|e| e.to_string())?;
    if options.cut_selected_graphics || options.use_selection_origin {
        let document = ctx.project.lock().map_err(|e| e.to_string())?;
        let project = document.as_ref().ok_or("No project open")?;
        let id = project.metadata.project_id.to_string();
        let selection = ctx.agent_selection.lock().map_err(|e| e.to_string())?;
        let selection = selection
            .as_ref()
            .filter(|s| s.project_id.as_deref() == Some(&id) && !s.selected_object_ids.is_empty())
            .ok_or("Select artwork before using the pedal with selection options")?;
        let ids: HashSet<_> = project
            .objects
            .iter()
            .map(|obj| obj.id.to_string())
            .collect();
        if !selection
            .selected_object_ids
            .iter()
            .all(|id| ids.contains(id))
        {
            return Err("Selected artwork changed".into());
        }
        options
            .selected_object_ids
            .clone_from(&selection.selected_object_ids);
    }
    Ok(options)
}

/// Read session job options, panel layout, tool defaults, editing state and local library preferences.
pub fn workspace_status(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
) -> Result<Value, String> {
    let request = json!({"kind":"preferences",});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    settings::status(&svc, services)
}

/// Change workspace defaults using fields from workspace_status. Jog units are mm and mm/min.
#[allow(clippy::too_many_arguments)]
pub fn workspace_preferences(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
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
) -> Result<Value, String> {
    let request = json!({"kind":"preferences","job_options":job_options,"jog_mm":jog_mm,"jog_feed":jog_feed,"text_defaults":text_defaults,"dock_settings":dock_settings,"nest_settings":nest_settings,"drawer":drawer,"tab":tab,"favorite_fonts":favorite_fonts,"recent_fonts":recent_fonts,"collapsed_materials":collapsed_materials,"thumbnail_size":thumbnail_size});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    settings::preferences(&svc, services, request)
}

/// Set zoom in percent, pan in pixels, grid, snapping and side panels. Mode is design or run.
#[allow(clippy::too_many_arguments)]
pub fn workspace_view(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    zoom: Option<f64>,
    offset: Option<[f64; 2]>,
    grid: Option<bool>,
    snap_to_grid: Option<bool>,
    snap_to_objects: Option<bool>,
    side_panels: Option<bool>,
    mode: Option<String>,
    show_last_position: Option<bool>,
    measured_area: Option<bool>,
    flash_layer: Option<String>,
) -> Result<Value, String> {
    let request = json!({"show_last_position":show_last_position,"measured_area":measured_area,"flash_layer":flash_layer,"kind":"view","zoom":zoom,"offset":offset,"grid":grid,"snap_to_grid":snap_to_grid,"snap_to_objects":snap_to_objects,"side_panels":side_panels,"mode":mode});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    settings::view(&svc, services, request)
}

/// Dock, float, hide or activate a panel, resize columns in pixels or use show_toolbar/hide_toolbar with the toolbar ID in panel.
#[allow(clippy::too_many_arguments)]
pub fn workspace_layout(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    command: Option<String>,
    panel: Option<String>,
    zone: Option<String>,
    index: Option<u32>,
    rect: Option<[i32; 4]>,
    left: Option<u32>,
    right: Option<u32>,
    bottom: Option<u32>,
) -> Result<Value, String> {
    let request = json!({"kind":"layout","command":command,"panel":panel,"zone":zone,"index":index,"rect":rect,"left":left,"right":right,"bottom":bottom});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    settings::layout(&svc, services, request)
}

/// Remember work light on/off and brightness (0–100) for a profile when it reconnects.
pub fn workspace_light(
    services: &super::Integrations,
    profile_id: uuid::Uuid,
    on: Option<bool>,
    brightness: Option<u8>,
) -> Result<Value, String> {
    let request = json!({"kind":"light","profile_id":profile_id,"on":on,"brightness":brightness});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    settings::light(profile_id, on, brightness)
}

/// Measure linear (two XY points), angle (two pairs of endpoints), radius, gap or objects by ID, in mm. Omit mode for current readout.
pub fn workspace_measure(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    mode: Option<String>,
    points: Option<Vec<[f64; 2]>>,
    object_ids: Option<Vec<uuid::Uuid>>,
) -> Result<Value, String> {
    let request = json!({"kind":"measure","mode":mode,"points":points,"object_ids":object_ids});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    let mut last = services.session.measure.lock().map_err(|e| e.to_string())?;
    if let Some(mode) = mode {
        let result = if matches!(mode.as_str(), "objects" | "gap") {
            let project = beambench_service::ops::project::require_project(&svc)?;
            editor::calculate(
                json!({"kind":mode,"ids":object_ids.unwrap_or_default(),"project":{"layers":project.layers,"objects":project.objects}}),
            )?
        } else {
            super::measure::workspace_measurement(svc, &mode, points, object_ids)?
        };
        *last = json!({"mode":mode,"result":result});
        return Ok(result);
    }
    Ok(last.clone())
}

/// List desktop GRBL and Ruida editor snapshots, including legacy settings saved on this computer.
pub fn workspace_backups(services: &super::Integrations) -> Result<Value, String> {
    let request = json!({"kind":"backups",});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    let mut result = json!({"grbl":[],"ruida":[],"ruida_rotary":[]});
    for entry in super::backups::controller_backups(services)? {
        if let Some(list) = result[entry["kind"].as_str().unwrap_or_default()].as_array_mut() {
            list.push(entry)
        }
    }
    Ok(result)
}

/// Execute an enabled action from workspace_state on the specified project and selection.
pub fn workspace_action(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    project_id: Option<uuid::Uuid>,
    selected_ids: Vec<uuid::Uuid>,
    action: String,
) -> Result<Value, String> {
    let request = json!({"kind":"action","project_id":project_id,"selected_ids":selected_ids,"action":action});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    editing::action(svc, services, project_id, selected_ids, &action)
}

/// Artwork gestures in mm. The lightweight host also accepts preview/cancel, node click/drag (optional handle in/out), text edit (options.text and range), trim/tabs/radius click, warp, move, two_point and anchor. Use options for sides, points, ratio, radius_mm or anchor.
#[allow(clippy::too_many_arguments)]
pub fn workspace_canvas(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    project_id: uuid::Uuid,
    tool: String,
    command: String,
    points: Option<Vec<[f64; 2]>>,
    path: Option<Vec<uuid::Uuid>>,
    shift: Option<bool>,
    ctrl: Option<bool>,
    alt: Option<bool>,
    options: Option<serde_json::Value>,
) -> Result<Value, String> {
    let request = json!({"options":options,"kind":"canvas","project_id":project_id,"tool":tool,"command":command,"points":points,"path":path,"shift":shift,"ctrl":ctrl,"alt":alt});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    editing::canvas(svc, services, project_id, request)
}

/// Use id new on a plain host to generate a preview. Control the open preview. Transport accepts play, pause, next, previous, start or end. Times are seconds.
#[allow(clippy::too_many_arguments)]
pub fn workspace_preview(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    id: String,
    transport: Option<String>,
    seconds: Option<f64>,
    speed: Option<f64>,
    travel: Option<bool>,
    display: Option<serde_json::Value>,
) -> Result<Value, String> {
    let request = json!({"kind":"preview","id":id,"transport":transport,"seconds":seconds,"speed":speed,"travel":travel,"display":display});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    preview::run(svc, services, request)
}

/// Read the guided driver check, observations and traffic summary.
pub fn workspace_first_use_status(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
) -> Result<Value, String> {
    let request = json!({"kind":"firstUse",});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    first::run(&svc, services, request)
}

/// Arm, begin, cancel or decline a guided driver check. Supply the returned diagnostic_ms to job start.
pub fn workspace_first_use(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    command: String,
    repeat: Option<bool>,
) -> Result<Value, String> {
    let request = json!({"kind":"firstUse","command":command,"repeat":repeat});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    first::run(&svc, services, request)
}

/// Discard the pending driver review or mark a submitted report complete.
pub fn workspace_first_use_finish(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    submitted: bool,
) -> Result<Value, String> {
    let request = json!({"kind":"firstUseFinish","submitted":submitted});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    first::run(&svc, services, request)
}

/// Prepare an assessment from the operator’s observations for preview or submission.
pub fn workspace_first_use_report(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    observed: String,
    notes: Option<String>,
    raw: Option<bool>,
    physical: Option<serde_json::Value>,
) -> Result<Value, String> {
    let request = json!({"kind":"firstUseReport","observed":observed,"notes":notes,"raw":raw,"physical":physical});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    first::run(&svc, services, request)
}

/// Read the offered version, download progress, restart status and blocking conditions.
pub fn workspace_update_status(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
) -> Result<Value, String> {
    let request = json!({"kind":"update",});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    updates::run(&svc, services, request)
}

/// Check, snooze, skip or install a release and restart. Save changes and disconnect first. The desktop can also open or close its update dialog. Poll workspace_update_status.
pub fn workspace_update(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    command: String,
) -> Result<Value, String> {
    let request = json!({"kind":"update","command":command});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    updates::run(&svc, services, request)
}

/// Watch the selected camera and adjust exposure or shadows. Each lightweight poll returns a JPEG when watching. Use camera stream for continuous video.
pub fn workspace_live_camera(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    watch: Option<bool>,
    exposure: Option<f64>,
    shadows: Option<f64>,
) -> Result<Value, String> {
    let request = json!({"kind":"live","watch":watch,"exposure":exposure,"shadows":shadows});
    if let Some(ui) = &services.workspace {
        return ui(request);
    }
    live::run(svc, services, watch, exposure, shadows)
}

/// Inspect project, current selection, bounds and available desktop controls.
pub fn workspace_state(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
) -> Result<Value, String> {
    if let Some(ui) = &services.workspace {
        return ui(json!({"kind":"state"}));
    }
    let mut view = {
        let state = services
            .session
            .settings
            .lock()
            .map_err(|e| e.to_string())?;
        let mut view = state.view.clone();
        view["jog_distance_mm"] = state.prefs["jog_mm"].clone();
        view["jog_feed_mm_min"] = state.prefs["jog_feed"].clone();
        view
    };
    let clipboard = !services
        .session
        .clipboard
        .lock()
        .map_err(|e| e.to_string())?
        .objects
        .is_empty();
    view["has_clipboard"] = json!(clipboard);
    view["notices"] = json!(
        svc.pending_notices
            .lock()
            .map_err(|e| e.to_string())?
            .as_slice()
    );
    let side = svc
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .panel_layout
        .as_ref()
        .is_none_or(|p| p.side_panels_visible);
    let path = svc.project_path.lock().map_err(|e| e.to_string())?.clone();
    let document = svc.project.lock().map_err(|e| e.to_string())?;
    let project = document.as_ref();
    let id = project.map(|p| p.metadata.project_id.to_string());
    let selected = svc.agent_selection.lock().map_err(|e| e.to_string())?;
    let current = selected.as_ref().filter(|s| s.project_id == id);
    let mut ids = Vec::new();
    let mut layer = None;
    let mut bounds = None;
    if let (
        Some(project),
        Some(AgentSelectionSnapshot {
            selected_object_ids,
            selected_layer_id,
            ..
        }),
    ) = (project, current)
    {
        let objects = project
            .objects
            .iter()
            .map(|o| (o.id.to_string(), o))
            .collect::<std::collections::HashMap<_, _>>();
        ids.extend(
            selected_object_ids
                .iter()
                .filter(|s| objects.contains_key(*s)),
        );
        layer = selected_layer_id
            .as_ref()
            .filter(|s| project.layers.iter().any(|l| l.id.to_string() == **s));
        bounds=ids.iter().map(|key|objects[*key].world_bounds()).reduce(|a,b|a.union(&b))
            .map(|b|json!({"minX":b.min.x,"minY":b.min.y,"maxX":b.max.x,"maxY":b.max.y,"w":b.width(),"h":b.height()}));
    }
    let count = project.map_or(0, |p| p.objects.len());
    let actions = editing::actions(
        project,
        &ids,
        layer,
        clipboard,
        view["mode"] == "design",
        svc.undo_state()?,
    );
    let mut result = json!({"project_id":id,"path":path,"selected_ids":ids,"layer_id":layer,"object_count":count,
        "selection_bounds_mm":bounds,"dialog":null,"side_panels":side,"actions":actions,"busy":false,"welcome_open":false,"desktop":false});
    result
        .as_object_mut()
        .unwrap()
        .extend(view.as_object().unwrap().clone());
    Ok(result)
}

/// Select objects or a layer in the current document. An empty list clears the selection.
pub fn workspace_select(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    project_id: Uuid,
    object_ids: Vec<Uuid>,
    layer_id: Option<Uuid>,
) -> Result<Value, String> {
    if let Some(ui) = &services.workspace {
        return ui(
            json!({"kind":"select","project_id":project_id,"object_ids":object_ids,"layer_id":layer_id}),
        );
    }
    let _transaction = svc
        .design_transaction_lock
        .try_lock()
        .map_err(|_| "Another design operation is running")?;
    select(&svc, services, project_id, object_ids, layer_id)
}
fn select(
    svc: &Arc<ServiceContext>,
    services: &super::Integrations,
    project_id: Uuid,
    object_ids: Vec<Uuid>,
    layer_id: Option<Uuid>,
) -> Result<Value, String> {
    let active = project_id.to_string();
    let selected_layer_id = {
        let document = svc.project.lock().map_err(|e| e.to_string())?;
        let project = document
            .as_ref()
            .filter(|p| p.metadata.project_id.to_string() == active)
            .ok_or("Project changed. Refresh workspace_state.")?;
        let all = project
            .objects
            .iter()
            .map(|o| *o.id.as_uuid())
            .collect::<HashSet<_>>();
        if object_ids.iter().any(|id| !all.contains(id)) {
            return Err("Unknown object ID.".into());
        }
        let layer = layer_id.map(|l| l.to_string());
        let exists = |id: &String| project.layers.iter().any(|l| l.id.to_string() == *id);
        if layer.as_ref().is_some_and(|id| !exists(id)) {
            return Err("Unknown layer ID.".into());
        }
        let previous = svc.agent_selection.lock().map_err(|e| e.to_string())?;
        layer.or_else(|| {
            previous
                .as_ref()
                .filter(|s| s.project_id.as_ref() == Some(&active))
                .and_then(|s| s.selected_layer_id.clone())
                .filter(exists)
        })
    };
    sync_selection(
        svc,
        AgentSelectionSyncInput {
            selected_object_ids: object_ids.iter().map(|id| id.to_string()).collect(),
            selected_layer_id,
            project_id: Some(active.clone()),
            frontend_updated_at_ms: chrono::Utc::now().timestamp_millis() as f64,
        },
    )
    .map_err(String::from)?;
    let state = workspace_state(svc.clone(), services)?;
    if state["project_id"] != active {
        return Err("Project changed. Refresh workspace_state.".into());
    }
    Ok(state)
}

/// Calculate a result without writing to a controller or project. Use task "list" for this host's inputs.
pub async fn workspace_assist(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    task: String,
    input: Option<Value>,
) -> Result<Value, String> {
    if task == "list" {
        let mut tasks = if let Some(ui) = &services.workspace {
            ui(json!({"kind":"assist","task":task,"input":input}))?
        } else {
            json!({
                "qr_wifi":"ssid, password, security (WPA, WEP or nopass)",
                "qr_contact":"name, org, phone, email",
                "grbl_calibrate":"current (steps/mm), requested and measured distances in mm",
                "ruida_calibrate":"current (micrometres/step), requested and measured distances in mm",
                "grbl_import":"text, settings from get_grbl_settings",
                "grbl_export":"settings from get_grbl_settings, optional profile_name",
                "grbl_profile":"settings from get_grbl_settings",
                "ruida_import":"text, settings array from read_ruida_settings",
                "ruida_export":"settings array from read_ruida_settings, optional profile_name",
                "events":"text from an event CSV",
                "recording":"filename and base64 for a capture or hex log",
                "correlate":"trace with frames and markers, optional background frames",
                "bundle":"evidence, dossier, optional triage, network, include (idle and/or connect).",
                "archive":"files with filename, base64 and kind (pcap, settings or project).",
                "bsl_merge":"report from import_galvo_config_file, optional draft from inspect_bsl_import",
                "bsl_alignment":"text with nine target X Y and measured X Y rows in mm, lens and center",
                "artwork_fit":"object_id of artwork with an available recovery plan in the open project",
                "layer_preset":"layer_id, optional name and material",
                "cell_preset":"preview with layers and cellLayerIds, zero-based index, optional name and material"
            })
        };
        if let Some(rows) = tasks.as_object_mut() {
            for (name, desc) in rows {
                let Some(fields) = desc.as_str() else {
                    continue;
                };
                *desc = json!(format!(r#"{{"task":"{name}","input":{{...}}}} — {fields}"#));
            }
        }
        return Ok(tasks);
    }
    if let Some(ui) = &services.workspace {
        return ui(json!({"kind":"assist","task":task,"input":input}));
    }
    let data = input
        .filter(Value::is_object)
        .ok_or("Expected an input object.")?;
    match task.as_str() {
        "qr_wifi" | "qr_contact" => setup::qr(&task, &data),
        "artwork_fit" => design::artwork_fit(&svc, &data),
        "cell_preset" | "layer_preset" => design::material(&svc, &data, task == "cell_preset"),
        "events" => setup::events(&data),
        "recording" | "correlate" | "bundle" | "archive" => evidence::calculate(&task, data).await,
        "bsl_merge" => setup::merge(&data),
        "bsl_alignment" => controller::alignment(&data),
        _ => controller::calculate(&task, &data),
    }
}

#[cfg(test)]
mod tests;

/// List editable shortcuts and their defaults. Supply bindings to validate them without saving.
pub fn workspace_shortcuts(
    svc: Arc<ServiceContext>,
    bindings: Option<serde_json::Value>,
) -> Result<Value, String> {
    let bindings = match bindings {
        Some(value) => value,
        None => json!(
            svc.settings
                .lock()
                .map_err(|e| e.to_string())?
                .custom_hotkeys
        ),
    };
    editor::shortcuts(&svc, bindings)
}

pub(super) fn remember_discovery(id: &str) -> Result<(), String> {
    settings::storage(|data| {
        settings::save(data, "discovery", json!(id));
        Ok(())
    })
}
