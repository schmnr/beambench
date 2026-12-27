//! Complete gestures against an explicit snapshot. A preview is transient and
//! never mutates the document or its undo history.
use super::*;
use beambench_common::Transform2D;
use beambench_service::ops::workflows::{project as document, vector as paths};

pub(super) fn count(r: &Value, key: &str, default: u32) -> Result<u32, String> {
    let n = &r["options"][key];
    if n.is_null() {
        return Ok(default);
    }
    n.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (3..=1000).contains(n))
        .ok_or_else(|| format!("Invalid {key}"))
}
pub(super) fn ratio(r: &Value, key: &str, default: f64) -> Result<f64, String> {
    let n = &r["options"][key];
    if n.is_null() {
        return Ok(default);
    }
    n.as_f64()
        .filter(|v| (0.0..=1.0).contains(v))
        .ok_or_else(|| format!("Invalid {key}"))
}

fn overlay(services: &Integrations, guide: Value) -> Result<Value, String> {
    services
        .session
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .view["overlay"] = guide.clone();
    Ok(guide)
}

fn placement(project: &Project, o: &beambench_core::ProjectObject) -> Transform2D {
    let resolved = project.resolve_clone(o);
    let effective = resolved.as_ref().unwrap_or(o);
    if matches!(effective.data, ObjectData::VectorPath { .. }) {
        return beambench_core::vector::convert::vector_local_to_world_transform(effective)
            .unwrap_or_else(Transform2D::identity);
    }
    Transform2D::identity()
}

pub(super) fn apply(
    svc: &Arc<ServiceContext>,
    services: &Integrations,
    project: &Project,
    state: &Value,
    tool: &str,
    r: &Value,
    points: &[[f64; 2]],
) -> Result<Value, String> {
    let cmd = r["command"].as_str().unwrap_or_default();
    let opts = &r["options"];
    let points: Vec<_> = points.iter().map(|[x, y]| Point2D::new(*x, *y)).collect();
    let start = || points.first().copied().ok_or("Supply a point in mm");
    let last = || {
        points
            .last()
            .copied()
            .filter(|_| points.len() >= 2)
            .ok_or("Supply the drag endpoints")
    };
    if cmd == "cancel" {
        return overlay(services, Value::Null);
    }
    if cmd == "preview" && tool != "node" {
        let a = start()?;
        let guide = match tool {
            "snap" => {
                json!({"type":"snap-guides","guides":[{"axis":"x","value":a.x},{"axis":"y","value":a.y}]})
            }
            "text" => json!({"type":"text-box-preview","startWorld":a,"endWorld":last()?}),
            "rectangle" | "ellipse" | "star" | "polygon" => {
                json!({"type":"shape-preview","startWorld":a,"endWorld":last()?,"kind":tool,
                "sides":count(r,if tool=="star"{"points"}else{"sides"},if tool=="star"{5}else{6})?,"ratio":ratio(r,"ratio",0.5)?})
            }
            _ => return Err(
                "Preview a rectangle, ellipse, star, polygon, text box, node path or snap guides"
                    .into(),
            ),
        };
        return overlay(services, guide);
    }
    let tolerance = opts["tolerance_mm"].as_f64().unwrap_or(1.);
    let pid = *project.metadata.project_id.as_uuid();
    if tool == "trim" && cmd == "click" {
        let pos = start()?;
        let result = paths::trim_shape(svc, pos.x, pos.y, tolerance, opts["heal"].as_bool())?;
        invalidate_plan_cache(svc)?;
        svc.emit_event(
            "project.workflow.applied",
            json!({"operation":"trim_shape"}),
        );
        return Ok(json!(result));
    }
    let ids = if let Some(id) = opts["object_id"].as_str() {
        vec![id.to_owned()]
    } else {
        serde_json::from_value::<Vec<String>>(state["selected_ids"].clone())
            .map_err(|e| e.to_string())?
    };
    let objects: Vec<_> = selectable(project, services)?
        .filter(|o| ids.contains(&o.id.to_string()))
        .collect();
    let Some(&obj) = objects.first() else {
        return Err("Select the artwork or specify options.object_id".into());
    };
    if objects.len() != ids.len() {
        return Err("Selection changed or contains locked artwork".into());
    }
    let bounds = objects
        .iter()
        .map(|o| o.world_bounds())
        .reduce(|a, b| a.union(&b))
        .unwrap();
    let id = obj.id.to_string();
    if objects.len() != 1 && matches!(tool, "tabs" | "node" | "text" | "radius") {
        return Err("Choose one object".into());
    }
    match (tool, cmd) {
        ("node", "drag" | "click" | "preview") => {
            let mut paths = paths::get_editable_path(svc, id.clone())?;
            let map = placement(project, obj);
            for n in paths.iter_mut().flat_map(|p| p.nodes.iter_mut()) {
                n.position = map.apply(&n.position);
                n.handle_in = n.handle_in.map(|p| map.apply(&p));
                n.handle_out = n.handle_out.map(|p| map.apply(&p));
            }
            if cmd != "drag" {
                return overlay(
                    services,
                    json!({"type":"node-edit","paths":paths,"selectedTargets":[],"primaryTarget":null,"objectId":id}),
                );
            }
            let a = start()?;
            let handle = opts["handle"].as_str();
            let (_, target) = paths
                .iter()
                .flat_map(|p| p.nodes.iter())
                .filter_map(|n| {
                    let pos = match handle {
                        Some("in") => n.handle_in,
                        Some("out") => n.handle_out,
                        None => Some(n.position),
                        _ => None,
                    }?;
                    Some((pos.distance_to(&a), n.id))
                })
                .filter(|(d, _)| *d <= tolerance)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .ok_or("No editable node or handle at the starting point")?;
            let p = map
                .inverse()
                .ok_or("Cannot invert this path transform")?
                .apply(&last()?);
            paths::update_node(
                svc,
                id,
                target.subpath_idx,
                target.command_idx,
                p.x,
                p.y,
                handle.map(String::from),
            )?;
        }
        ("tabs", "click") => {
            let p = start()?;
            paths::place_tab(svc, id, p.x, p.y)?;
        }
        ("radius", "click" | "drag") => {
            let radius = match opts["radius_mm"].as_f64() {
                Some(r) => r,
                None => start()?.distance_to(&last()?),
            };
            if let Some(i) = opts["vertex"].as_u64() {
                paths::apply_corner_radius(
                    svc,
                    id,
                    opts["subpath"].as_u64().unwrap_or(0) as usize,
                    i as usize,
                    radius,
                )?;
            } else {
                paths::apply_radius(svc, id, radius)?;
            }
        }
        ("text", "edit" | "click") => {
            let mut data = obj.data.clone();
            let ObjectData::Text {
                ref mut content, ..
            } = data
            else {
                return Err("Choose a text object".into());
            };
            if cmd == "click" {
                return Ok(json!({"text":content,"length":content.chars().count()}));
            }
            let replacement = opts["text"].as_str().ok_or("Supply options.text")?;
            let len = content.chars().count();
            let [a, b] = if opts["range"].is_null() {
                [0, len]
            } else {
                serde_json::from_value(opts["range"].clone())
                    .map_err(|_| "Expected character range [start,end]")?
            };
            if b > len || a > b {
                return Err("Range outside text".into());
            }
            *content = content
                .chars()
                .take(a)
                .chain(replacement.chars())
                .chain(content.chars().skip(b))
                .collect();
            document::update_object_data(svc, id, data)?;
        }
        ("move", "drag") => {
            let (a, b) = (start()?, last()?);
            document::nudge_objects(svc, ids, b.x - a.x, b.y - a.y)?;
        }
        ("anchor", "apply" | "click") => {
            let (x, y) = match opts["anchor"].as_str() {
                Some("top_left") => (0., 0.),
                Some("top") => (0.5, 0.),
                Some("top_right") => (1., 0.),
                Some("left") => (0., 0.5),
                Some("center") => (0.5, 0.5),
                Some("right") => (1., 0.5),
                Some("bottom_left") => (0., 1.),
                Some("bottom") => (0.5, 1.),
                Some("bottom_right") => (1., 1.),
                _ => return Err("Choose a page anchor, e.g. top_left or center".into()),
            };
            document::nudge_objects(
                svc,
                ids,
                x * (project.workspace.bed_width_mm - bounds.width()) - bounds.min.x,
                y * (project.workspace.bed_height_mm - bounds.height()) - bounds.min.y,
            )?;
        }
        ("warp", "drag") => {
            vector::mesh_deform_selection(
                svc,
                vector::MeshDeformSelectionInput {
                    object_ids: {
                        let members =
                            descendants(project, &objects.iter().map(|o| o.id).collect::<Vec<_>>());
                        project
                            .objects
                            .iter()
                            .filter(|o| {
                                members.contains(&o.id)
                                    && !matches!(o.data, ObjectData::Group { .. })
                            })
                            .map(|o| o.id)
                            .collect()
                    },
                    source_bounds: bounds,
                    grid_size: opts["grid_size"].as_u64().unwrap_or(2) as usize,
                    handles: points,
                    perspective: opts["perspective"] == true,
                },
            )?;
        }
        ("two_point", "drag") => {
            let [pivot, from, to] = points.as_slice() else {
                return Err("Supply pivot, original endpoint and desired endpoint".into());
            };
            let scale = pivot.distance_to(to) / pivot.distance_to(from);
            if !scale.is_finite() || scale <= 0. {
                return Err("Use nonzero distances".into());
            }
            let degrees = ((to.y - pivot.y).atan2(to.x - pivot.x)
                - (from.y - pivot.y).atan2(from.x - pivot.x))
            .to_degrees();
            let entries = objects
                .iter()
                .map(|o| document::BoundsEntry {
                    id: o.id.to_string(),
                    bounds: Bounds::new(
                        pivot.lerp(&o.bounds.min, scale),
                        pivot.lerp(&o.bounds.max, scale),
                    ),
                })
                .collect();
            document::scale_and_rotate_objects(
                svc,
                entries,
                ids,
                degrees,
                Some(pivot.x),
                Some(pivot.y),
            )?;
        }
        _ => return Err("Unsupported gesture for this tool".into()),
    }
    invalidate_plan_cache(svc)?;
    svc.emit_event(
        "project.workflow.applied",
        json!({"operation":"workspace_canvas","tool":tool}),
    );
    select(
        svc,
        services,
        pid,
        objects.iter().map(|o| *o.id.as_uuid()).collect(),
        None,
    )
}
