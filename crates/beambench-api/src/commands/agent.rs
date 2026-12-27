//! Window-independent workspace operations. A desktop session remains the
//! authority for its own selection and any in-progress edits.
use beambench_service::{
    ServiceContext,
    agent::{AgentSelectionSnapshot, AgentSelectionSyncInput, sync_selection},
};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};
use uuid::Uuid;

mod controller;
mod design;
mod setup;

/// Inspect project, current selection, bounds and available desktop controls.
pub fn workspace_state(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
) -> Result<Value, String> {
    if let Some(ui) = &services.workspace {
        return ui(json!({"kind":"state"}));
    }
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
    Ok(
        json!({"project_id":id,"path":path,"selected_ids":ids,"layer_id":layer,"object_count":count,
        "selection_bounds_mm":bounds,"dialog":null,"actions":[],"busy":false,"welcome_open":false,"desktop":false}),
    )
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
        &svc,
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
pub fn workspace_assist(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    task: String,
    input: Option<Value>,
) -> Result<Value, String> {
    if let Some(ui) = &services.workspace {
        return ui(json!({"kind":"assist","task":task,"input":input}));
    }
    if task == "list" {
        return Ok(json!({
            "grbl_calibrate":"current (steps/mm), requested and measured distances in mm",
            "ruida_calibrate":"current (micrometres/step), requested and measured distances in mm",
            "grbl_import":"text, settings from get_grbl_settings",
            "grbl_export":"settings from get_grbl_settings, optional profile_name",
            "grbl_profile":"settings from get_grbl_settings",
            "ruida_import":"text, settings array from read_ruida_settings",
            "ruida_export":"settings array from read_ruida_settings, optional profile_name",
            "events":"text from an event CSV",
            "bsl_merge":"report from import_galvo_config_file, optional draft from inspect_bsl_import",
            "bsl_alignment":"text with nine target X Y and measured X Y rows in mm, lens and center",
            "artwork_fit":"object_id from the open project",
            "layer_preset":"layer_id, optional name and material",
            "cell_preset":"preview with layers and cellLayerIds, zero-based index, optional name and material"
        }));
    }
    let data = input
        .filter(Value::is_object)
        .ok_or("Expected an input object.")?;
    match task.as_str() {
        "artwork_fit" => design::artwork_fit(&svc, &data),
        "cell_preset" | "layer_preset" => design::material(&svc, &data, task == "cell_preset"),
        "events" => setup::events(&data),
        "bsl_merge" => setup::merge(&data),
        "bsl_alignment" => controller::alignment(&data),
        _ => controller::calculate(&task, &data),
    }
}

#[cfg(test)]
mod tests;
