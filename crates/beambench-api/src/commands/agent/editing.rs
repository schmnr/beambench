//! Direct document operations for a windowless host. Only advertise actions
//! that resolve to a document edit, never arbitrary command or key dispatch.
use super::super::Integrations;
use super::*;
use beambench_common::{Bounds, Point2D};
use beambench_core::{LayerId, ObjectData, ObjectId, Project, ShapeKind};
use beambench_service::ops::{planning::invalidate_plan_cache, project as doc, vector};

#[derive(Default)]
pub struct Clipboard {
    pub objects: Vec<beambench_core::ProjectObject>,
    layers: Vec<doc::ClipboardImageLayer>,
    assets: Vec<(beambench_core::Asset, Arc<Vec<u8>>)>,
}
impl Clipboard {
    fn copy(mut project: Project, all: &HashSet<ObjectId>) -> Result<Self, String> {
        let mut copy = Self::default();
        for id in all {
            if let Some(ObjectData::VirtualClone { source_id }) =
                project.find_object(*id).map(|o| &o.data)
                && !all.contains(source_id)
            {
                project.resolve_clone_in_place(*id)?
            }
        }
        let mut images = HashSet::new();
        for o in project.objects.iter().filter(|o| all.contains(&o.id)) {
            if let ObjectData::RasterImage { asset_key, .. } = &o.data
                && images.insert(asset_key)
            {
                let a = project
                    .assets
                    .iter()
                    .find(|a| a.id.to_string() == *asset_key)
                    .ok_or("Missing source image")?;
                let bytes = project.asset_data.get(&a.id).ok_or("Missing image data")?;
                copy.assets.push((a.clone(), bytes.clone()));
            }
            copy.objects.push(o.clone());
        }
        for layer in project.layers {
            let object_ids: Vec<_> = copy
                .objects
                .iter()
                .filter(|o| {
                    o.layer_id == layer.id
                        && matches!(
                            o.data,
                            ObjectData::RasterImage { .. } | ObjectData::VirtualClone { .. }
                        )
                })
                .map(|o| o.id)
                .collect();
            if !object_ids.is_empty() {
                copy.layers
                    .push(doc::ClipboardImageLayer { layer, object_ids })
            }
        }
        Ok(copy)
    }
}

const ACTIONS: &[(&str, usize)] = &[
    ("edit.undo", 0),
    ("edit.redo", 0),
    ("edit.select_all", 0),
    ("edit.invert_selection", 0),
    ("edit.select_all_shapes_in_current_layer", 0),
    ("edit.copy", 1),
    ("edit.cut", 1),
    ("edit.paste", 0),
    ("edit.paste_in_place", 0),
    ("edit.duplicate", 1),
    ("edit.delete", 1),
    ("edit.convert_to_path", 1),
    ("arrange.group", 2),
    ("arrange.ungroup", 1),
    ("arrange.align.centers", 2),
    ("arrange.align.left", 2),
    ("arrange.align.right", 2),
    ("arrange.align.top", 2),
    ("arrange.align.bottom", 2),
    ("arrange.align.center_horizontal", 2),
    ("arrange.align.center_vertical", 2),
    ("arrange.distribute.horizontal", 3),
    ("arrange.distribute.vertical", 3),
    ("arrange.distribute.h_spaced", 3),
    ("arrange.distribute.v_spaced", 3),
    ("arrange.distribute.h_centered", 3),
    ("arrange.distribute.v_centered", 3),
    ("arrange.nest_selected", 2),
    ("arrange.dock.left", 1),
    ("arrange.dock.right", 1),
    ("arrange.dock.up", 1),
    ("arrange.dock.down", 1),
    ("tools.star", 0),
    ("tools.polygon", 0),
    ("tools.measure", 0),
    ("tools.rectangle", 0),
    ("tools.ellipse", 0),
    ("tools.line", 0),
    ("tools.select", 0),
    ("window.preview", 0),
    ("window.refresh_preview", 0),
];
pub fn actions(
    project: Option<&Project>,
    selected: &[&String],
    layer: Option<&String>,
    clipboard: bool,
    design: bool,
    history: beambench_service::UndoState,
) -> Value {
    let enabled = |name: &str, minimum: usize| {
        let Some(project) = project else { return false };
        if selected.len() < minimum || (!design && !name.starts_with("window.")) {
            return false;
        }
        match name {
            "edit.undo" => history.can_undo,
            "edit.redo" => history.can_redo,
            "edit.paste" | "edit.paste_in_place" => clipboard,
            "edit.select_all_shapes_in_current_layer" => layer.is_some(),
            "arrange.ungroup" => {
                selected.len() == 1
                    && project.objects.iter().any(|o| {
                        o.id.to_string() == *selected[0]
                            && matches!(o.data, ObjectData::Group { .. })
                    })
            }
            "edit.convert_to_path" => selected.len() == 1,
            _ => true,
        }
    };
    Value::Array(
        ACTIONS
            .iter()
            .map(|(id, min)| json!({"id":id,"enabled":enabled(id,*min)}))
            .collect(),
    )
}
fn project(svc: &ServiceContext, id: Uuid) -> Result<Project, String> {
    let project = doc::require_project(svc)?;
    if *project.metadata.project_id.as_uuid() != id {
        return Err("Project changed. Refresh workspace_state.".into());
    }
    Ok(project)
}
fn selectable<'a>(
    project: &'a Project,
    services: &Integrations,
) -> Result<impl Iterator<Item = &'a beambench_core::ProjectObject>, String> {
    let path = services
        .session
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .prefs["isolation"]
        .clone();
    let mut children = HashSet::new();
    let mut isolated = None;
    for obj in &project.objects {
        if let ObjectData::Group { children: ids } = &obj.data {
            if path
                .as_array()
                .and_then(|p| p.last())
                .is_some_and(|id| *id == json!(obj.id))
            {
                isolated = Some(ids)
            }
            children.extend(ids.iter().copied());
        }
    }
    Ok(project.objects.iter().filter(move |o| {
        o.visible
            && !o.locked
            && isolated.map_or_else(|| !children.contains(&o.id), |ids| ids.contains(&o.id))
    }))
}
fn descendants(project: &Project, ids: &[ObjectId]) -> HashSet<ObjectId> {
    let mut all = HashSet::new();
    let mut todo = ids.to_vec();
    while let Some(id) = todo.pop() {
        if all.insert(id)
            && let Some(obj) = project.objects.iter().find(|o| o.id == id)
            && let ObjectData::Group { children } = &obj.data
        {
            todo.extend(children)
        }
    }
    all
}

pub fn action(
    svc: Arc<ServiceContext>,
    services: &Integrations,
    id: Option<Uuid>,
    selected: Vec<Uuid>,
    action: &str,
) -> Result<Value, String> {
    let _guard = svc
        .design_transaction_lock
        .try_lock()
        .map_err(|_| "Another design operation is running")?;
    let id = id.ok_or("Supply project_id from workspace_state")?;
    let state = workspace_state(svc.clone(), services)?;
    if state["project_id"] != json!(id) || state["selected_ids"] != json!(selected) {
        return Err("Project or selection changed. Refresh workspace_state.".into());
    }
    if !state["actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["id"] == action && a["enabled"] == true)
    {
        return Err("Use an enabled workspace_state action or a direct project operation.".into());
    }
    if matches!(action, "window.preview" | "window.refresh_preview") {
        return preview::generate(&svc, services, &state);
    }
    let project = project(&svc, id)?;
    let mut ids: Vec<_> = selected.into_iter().map(ObjectId::from_uuid).collect();
    let mut changed = true;
    match action {
        "edit.undo" => {
            doc::undo_project(&svc)?;
            ids.clear()
        }
        "edit.redo" => {
            doc::redo_project(&svc)?;
            ids.clear()
        }
        "edit.select_all" | "edit.invert_selection" | "edit.select_all_shapes_in_current_layer" => {
            let layer = state["layer_id"].as_str();
            if action.ends_with("current_layer") && layer.is_none() {
                return Err("Select a layer first".into());
            }
            ids = selectable(&project, services)?
                .filter(|o| match action {
                    "edit.invert_selection" => !ids.contains(&o.id),
                    "edit.select_all_shapes_in_current_layer" => {
                        Some(o.layer_id.to_string().as_str()) == layer
                    }
                    _ => true,
                })
                .map(|o| o.id)
                .collect();
            changed = false;
        }
        "edit.duplicate" => {
            ids = doc::duplicate_objects(&svc, &ids)?
                .iter()
                .map(|o| o.id)
                .collect()
        }
        "edit.copy" | "edit.cut" | "edit.delete" => {
            let all = descendants(&project, &ids);
            if action != "edit.copy"
                && project
                    .objects
                    .iter()
                    .any(|o| all.contains(&o.id) && o.locked)
            {
                return Err("Selection includes locked artwork".into());
            }
            let copy = if action == "edit.delete" {
                None
            } else {
                Some(Clipboard::copy(project, &all)?)
            };
            let mut clipboard = services
                .session
                .clipboard
                .lock()
                .map_err(|e| e.to_string())?;
            if action != "edit.copy" {
                doc::remove_objects(&svc, &all.into_iter().collect::<Vec<_>>())?;
                ids.clear()
            } else {
                changed = false
            }
            if let Some(copy) = copy {
                *clipboard = copy
            }
        }
        "edit.paste" | "edit.paste_in_place" => {
            let copy = services
                .session
                .clipboard
                .lock()
                .map_err(|e| e.to_string())?;
            ids = doc::paste_objects_with_assets(
                &svc,
                &copy.objects,
                action == "edit.paste_in_place",
                &copy.layers,
                &copy.assets,
            )?
            .iter()
            .map(|o| o.id)
            .collect();
        }
        "arrange.group" => {
            ids =
                vec![vector::group_objects(&svc, vector::GroupObjectsInput { object_ids: ids })?.id]
        }
        "arrange.ungroup" => ids = vector::ungroup_objects(&svc, ids[0])?,
        "edit.convert_to_path" => {
            ids = vec![
                vector::convert_to_path(&svc, vector::ConvertToPathInput { object_id: ids[0] })?.id,
            ]
        }
        name if name.starts_with("arrange.align.") => {
            let mode = match &name["arrange.align.".len()..] {
                "centers" => "centers_xy",
                "center_horizontal" => "centers_h",
                "center_vertical" => "centers_v",
                s => s,
            };
            doc::align_objects(&svc, ids.clone(), mode, None)?;
        }
        name if name.starts_with("arrange.distribute.") => {
            let mode = match &name["arrange.distribute.".len()..] {
                "horizontal" => "h_centered",
                "vertical" => "v_centered",
                s => s,
            };
            doc::distribute_objects(&svc, ids.clone(), mode)?;
        }
        "arrange.nest_selected" => {
            let settings = services
                .session
                .settings
                .lock()
                .map_err(|e| e.to_string())?
                .prefs["nest_settings"]
                .clone();
            let options = serde_json::from_value(settings).map_err(|e| e.to_string())?;
            beambench_service::ops::nesting::nest_selected(&svc, ids.clone(), options)?;
        }
        name if name.starts_with("arrange.dock.") => {
            let settings = services
                .session
                .settings
                .lock()
                .map_err(|e| e.to_string())?
                .prefs["dock_settings"]
                .clone();
            let options = serde_json::from_value(settings).map_err(|e| e.to_string())?;
            let direction = serde_json::from_value(json!(&name["arrange.dock.".len()..]))
                .map_err(|e| e.to_string())?;
            doc::dock_objects(&svc, ids.clone(), direction, options)?;
        }
        name if name.starts_with("tools.") => {
            services
                .session
                .settings
                .lock()
                .map_err(|e| e.to_string())?
                .view["tool"] = json!(if name == "tools.rectangle" {
                "rect"
            } else {
                &name[6..]
            });
            changed = false
        }
        _ => return Err("Unknown action".into()),
    }
    if changed {
        invalidate_plan_cache(&svc)?;
        svc.emit_event(
            "project.workflow.applied",
            json!({"operation":"workspace_action","action":action}),
        );
    }
    select(
        &svc,
        services,
        id,
        ids.iter().map(|id| *id.as_uuid()).collect(),
        None,
    )
}

pub fn canvas(
    svc: Arc<ServiceContext>,
    services: &Integrations,
    id: Uuid,
    r: Value,
) -> Result<Value, String> {
    let _guard = svc
        .design_transaction_lock
        .try_lock()
        .map_err(|_| "Another design operation is running")?;
    let project = project(&svc, id)?;
    let state = workspace_state(svc.clone(), services)?;
    if state["mode"] != "design" {
        return Err("Switch to design mode first".into());
    }
    if r["command"] == "isolate" {
        let path: Vec<Uuid> = serde_json::from_value(r["path"].clone()).unwrap_or_default();
        for entry in &path {
            if !project
                .objects
                .iter()
                .any(|o| o.id.as_uuid() == entry && matches!(o.data, ObjectData::Group { .. }))
            {
                return Err("Unknown group".into());
            }
        }
        let mut settings = services
            .session
            .settings
            .lock()
            .map_err(|e| e.to_string())?;
        settings.prefs["isolation"] = json!(path);
        return Ok(json!(path));
    }
    let points: Vec<[f64; 2]> =
        serde_json::from_value(r["points"].clone()).map_err(|_| "Supply XY points in mm")?;
    let tool = match r["tool"].as_str() {
        Some("rect") => "rectangle",
        Some(t) => t,
        None => "",
    };
    if matches!(r["command"].as_str(), Some("click" | "hover"))
        && let [[x, y]] = points.as_slice()
    {
        let point = Point2D::new(*x, *y);
        let hit = selectable(&project, services)?
            .filter(|o| o.world_bounds().contains(&point))
            .max_by_key(|o| o.z_index);
        let hit = hit.map(|o| *o.id.as_uuid());
        if r["command"] == "hover" {
            return Ok(json!({"bounds_hit":hit,"point":point}));
        }
        if tool != "select" {
            return Err("For drawing, send a complete drag in mm".into());
        }
        let mut ids: Vec<Uuid> = if r["shift"] == true || r["ctrl"] == true {
            serde_json::from_value(state["selected_ids"].clone()).unwrap_or_default()
        } else {
            vec![]
        };
        if let Some(hit) = hit {
            if ids.contains(&hit) {
                ids.retain(|id| *id != hit)
            } else {
                ids.push(hit)
            }
        }
        return select(&svc, services, id, ids, None);
    }
    if r["command"] == "drag" && tool == "measure" {
        return workspace_measure(
            svc.clone(),
            services,
            Some("linear".into()),
            Some(points),
            None,
        );
    }
    if r["command"] != "drag"
        || points.len() < 2
        || !matches!(
            tool,
            "rectangle" | "ellipse" | "line" | "polyline" | "select" | "star" | "polygon"
        )
    {
        return Err("Use drag with rect, ellipse, star, polygon, line, polyline, measure or select. Interactive gestures require --workspace.".into());
    }
    let [x, y] = points[0];
    let [mut u, mut v] = *points.last().unwrap();
    if r["shift"] == true && matches!(tool, "rectangle" | "ellipse") {
        let size = (u - x).abs().max((v - y).abs());
        u = x + size.copysign(u - x);
        v = y + size.copysign(v - y)
    }
    let (x, y) = if r["alt"] == true && matches!(tool, "rectangle" | "ellipse") {
        (2. * x - u, 2. * y - v)
    } else {
        (x, y)
    };
    let mut bounds = Bounds::new(
        Point2D::new(x.min(u), y.min(v)),
        Point2D::new(x.max(u), y.max(v)),
    );
    if tool == "select" {
        let ids = selectable(&project, services)?
            .filter(|o| {
                let b = o.world_bounds();
                bounds.contains(&b.min) && bounds.contains(&b.max)
            })
            .map(|o| *o.id.as_uuid())
            .collect();
        return select(&svc, services, id, ids, None);
    }
    let object_data = if matches!(tool, "line" | "polyline") {
        let mut path_data = format!("M{x} {y}");
        for [a, b] in &points[1..] {
            let p = Point2D::new(*a, *b);
            bounds = bounds.union(&Bounds::new(p, p));
            path_data.push_str(&format!(" L{a} {b}"));
        }
        ObjectData::VectorPath {
            path_data,
            closed: false,
            ruler_guide_axis: None,
        }
    } else {
        if bounds.width() <= 0. || bounds.height() <= 0. {
            return Err("Drag a non-empty shape".into());
        }
        match tool {
            "star" => ObjectData::Star {
                points: 5,
                bulge: 0.,
                ratio: 0.5,
                dual_radius: false,
                ratio2: Some(0.7),
                corner_radius: 0.,
                corner_radii: vec![],
            },
            "polygon" => ObjectData::Polygon {
                sides: 6,
                radius: bounds.width().min(bounds.height()) / 2.,
            },
            _ => ObjectData::Shape {
                kind: if tool == "rectangle" {
                    ShapeKind::Rectangle
                } else {
                    ShapeKind::Ellipse
                },
                width: bounds.width(),
                height: bounds.height(),
                corner_radius: 0.,
            },
        }
    };
    let layer_id = project
        .layers
        .iter()
        .find(|l| state["layer_id"] == json!(l.id))
        .or(project.layers.first())
        .map(|l| l.id)
        .unwrap_or_else(LayerId::new);
    let obj = doc::add_object(
        &svc,
        doc::AddObjectInput {
            name: tool.into(),
            layer_id,
            object_data,
            bounds,
        },
    )?;
    invalidate_plan_cache(&svc)?;
    svc.emit_event(
        "project.workflow.applied",
        json!({"operation":"workspace_canvas"}),
    );
    services
        .session
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .view["tool"] = json!(if tool == "rectangle" { "rect" } else { tool });
    select(
        &svc,
        services,
        id,
        vec![*obj.id.as_uuid()],
        Some(*obj.layer_id.as_uuid()),
    )
}
