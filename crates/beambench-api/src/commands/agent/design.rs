//! Propose a placement or a recipe. Applying either is a separate, permission-checked edit.
use beambench_core::{
    CutEntryTemplate, Layer, MachineProfile, MaterialPreset, ObjectData, OperationType, Project,
    galvo::{GalvoSourceKind, bsl_mopa_width_fits, jcz_mopa_width_fits},
};
use beambench_service::ServiceContext;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) fn artwork_fit(svc: &ServiceContext, data: &Value) -> Result<Value, String> {
    let document = svc.project.lock().map_err(|e| e.to_string())?;
    let p = document.as_ref().ok_or("No open project.")?;
    fit(p, data["object_id"].as_str().ok_or("Supply object_id.")?)
        .ok_or_else(|| "No artwork recovery plan for this object.".into())
}

fn fit(p: &Project, id: &str) -> Option<Value> {
    let (w, h) = (p.workspace.bed_width_mm, p.workspace.bed_height_mm);
    if ![w, h].iter().all(|v| v.is_finite() && *v > 0.) {
        return None;
    }
    let objects = p
        .objects
        .iter()
        .map(|o| (o.id, o))
        .collect::<HashMap<_, _>>();
    let mut parents = HashMap::new();
    for o in &p.objects {
        if let ObjectData::Group { children } = &o.data {
            for child in children {
                if parents.insert(*child, o.id).is_some() {
                    return None;
                }
            }
        }
    }
    let mut root = p.objects.iter().find(|o| o.id.to_string() == id)?.id;
    let mut seen = HashSet::new();
    while let Some(parent) = parents.get(&root) {
        if !seen.insert(root) {
            return None;
        }
        root = *parent;
    }
    seen.clear();
    let mut pending = vec![root];
    let mut leaves = Vec::new();
    let mut editable = true;
    let mut resizable = true;
    let visible = p
        .layers
        .iter()
        .filter(|l| l.visible && !l.is_tool_layer)
        .map(|l| l.id)
        .collect::<HashSet<_>>();
    while let Some(key) = pending.pop() {
        if !seen.insert(key) {
            return None;
        }
        let o = *objects.get(&key)?;
        editable &= !o.locked
            && o.visible
            && visible.contains(&o.layer_id)
            && o.transform_locks.move_enabled
            && !matches!(
                o.data,
                ObjectData::VirtualClone { .. }
                    | ObjectData::VectorPath {
                        ruler_guide_axis: Some(_),
                        ..
                    }
            );
        resizable &= o.transform_locks.size_enabled;
        if let ObjectData::Group { children } = &o.data {
            pending.extend(children.iter().copied())
        } else {
            leaves.push(o)
        }
    }
    // Stale group frames do not affect the placement of the actual artwork.
    let bounds = leaves
        .iter()
        .map(|o| o.world_bounds())
        .reduce(|a, b| a.union(&b))?;
    let min = bounds.min;
    if min.x >= 0. && min.y >= 0. && bounds.max.x <= w && bounds.max.y <= h {
        return None;
    }
    let (width, height) = (bounds.width(), bounds.height());
    if ![width, height].iter().all(|v| v.is_finite() && *v >= 0.) {
        return None;
    }
    let scale = 1_f64.min(w / width).min(h / height);
    let place = |start: f64, size: f64, bed: f64| {
        let room = (bed - size * scale).max(0.);
        if scale < 1. {
            room / 2.
        } else {
            start.clamp(0., room)
        }
    };
    let (x, y) = (place(min.x, width, w), place(min.y, height, h));
    let target = json!({"min":{"x":x,"y":y},"max":{"x":x+width*scale,"y":y+height*scale}});
    let entries = (editable && (scale == 1. || resizable)).then(|| {
        leaves.into_iter().map(|o|{
        let point=|px:f64,py:f64|json!({"x":x+(px-min.x)*scale+o.transform.tx*(scale-1.),
            "y":y+(py-min.y)*scale+o.transform.ty*(scale-1.)});
        let b=&o.bounds;
        json!({"id":o.id,"bounds":{"min":point(b.min.x,b.min.y),"max":point(b.max.x,b.max.y)}})
    }).collect::<Vec<_>>()
    });
    Some(
        json!({"rootId":root,"grouped":seen.len()>1,"bounds":bounds,"target":target,"scale":scale,"entries":entries}),
    )
}

fn pin_source(
    entry: &mut CutEntryTemplate,
    profile: Option<&MachineProfile>,
    cell: bool,
) -> Result<(), String> {
    let incompatible = "Cell is incompatible with the active source.";
    let Some((profile, g)) = profile.and_then(|p| Some((p, p.galvo.as_ref()?))) else {
        return if cell {
            Err(incompatible.into())
        } else {
            Ok(())
        };
    };
    let id = entry
        .galvo
        .as_ref()
        .and_then(|s| s.source_id.as_deref())
        .filter(|s| !s.is_empty());
    let Some(source) = g.sources.iter().find(|s| id.is_none_or(|id| s.id == id)) else {
        return if cell {
            Err(incompatible.into())
        } else {
            Ok(())
        };
    };
    let s = entry.galvo.get_or_insert_default();
    s.source_id = Some(source.id.clone());
    let freq = *s.frequency_khz.get_or_insert(source.default_frequency_khz);
    s.pulse_width_ns = s
        .pulse_width_ns
        .or_else(|| source.pulse_widths_ns.first().copied());
    if cell {
        let bsl = source.kind == GalvoSourceKind::Fiber && source.g3_laser_mode == Some(3);
        let valid_width = match s.pulse_width_ns {
            Some(width) if g.is_jcz_mopa_source(source) => jcz_mopa_width_fits(width, freq),
            Some(width) if bsl => {
                bsl_mopa_width_fits(width, freq)
                    && (g.numeric_mopa_width(source) || source.pulse_widths_ns.contains(&width))
            }
            Some(width) => source.pulse_widths_ns.contains(&width),
            None if bsl => source
                .g3_pen_pulses
                .as_ref()
                .is_none_or(|p| bsl_mopa_width_fits(p.mopa_width_ns.into(), freq)),
            None => true,
        };
        if !valid_width
            || !(source.frequency_khz_min..=source.max_job_frequency_khz()).contains(&freq)
            || entry.power_percent <= 0.
            || entry.power_percent > source.max_power_percent.min(profile.max_power_percent)
        {
            return Err(incompatible.into());
        }
    }
    Ok(())
}

pub(super) fn material(svc: &ServiceContext, data: &Value, cell: bool) -> Result<Value, String> {
    let profile = {
        let settings = svc.settings.lock().map_err(|e| e.to_string())?;
        settings
            .machine_profiles
            .iter()
            .find(|p| Some(p.id) == settings.active_profile_id)
            .cloned()
    };
    let missing = "No matching cell or layer.";
    let (thickness, layer) = {
        let doc = svc.project.lock().map_err(|e| e.to_string())?;
        let p = doc.as_ref();
        (
            p.and_then(|p| p.material_height_mm).unwrap_or_default(),
            if cell {
                None
            } else {
                p.and_then(|p| {
                    p.layers
                        .iter()
                        .find(|l| data["layer_id"] == l.id.to_string())
                })
                .cloned()
            },
        )
    };
    let layer: Layer = if cell {
        let preview = &data["preview"];
        let index = data["index"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .ok_or(missing)?;
        let id = preview["cellLayerIds"][index].as_str().ok_or(missing)?;
        let item = preview["layers"]
            .as_array()
            .and_then(|layers| layers.iter().find(|l| l["id"] == id))
            .ok_or(missing)?;
        serde_json::from_value(item.clone()).map_err(|e| e.to_string())?
    } else {
        layer.ok_or(missing)?
    };
    let mut entries = layer
        .entries
        .iter()
        .take(if cell { 1 } else { usize::MAX })
        .map(CutEntryTemplate::from_entry)
        .collect::<Vec<_>>();
    for entry in &mut entries {
        pin_source(entry, profile.as_ref(), cell)?;
    }
    let first = entries.first().ok_or(missing)?;
    let text = |key: &str, fallback: &str| {
        if data[key].is_null() {
            Ok(fallback.to_owned())
        } else {
            data[key].as_str().map(String::from).ok_or("Expected text.")
        }
    };
    let mut preset = MaterialPreset {
        name: text("name", &layer.name)?,
        material: text("material", "")?,
        thickness_mm: thickness,
        device_profile: Some(profile.map(|p| p.name).unwrap_or_default()),
        speed_mm_min: first.speed_mm_min,
        power_percent: first.power_percent,
        operation: first.operation,
        passes: first
            .vector_settings
            .as_ref()
            .map(|v| v.passes)
            .or_else(|| first.raster_settings.as_ref().map(|r| r.passes))
            .unwrap_or(1),
        ..Default::default()
    };
    if !cell {
        preset.global_passes = layer.global_passes;
        preset.focus_step_mm = layer.focus_step_mm
    }
    if let Some(r) = &first.raster_settings {
        preset.dpi = Some(r.dpi);
        preset.line_interval_mm = Some(r.line_interval_mm);
        preset.scan_angle = Some(r.scan_angle);
        preset.bidirectional = Some(r.bidirectional);
        preset.overscan_mm = Some(r.overscan_mm);
        preset.flood_fill = Some(r.flood_fill);
        preset.angle_passes = Some(r.angle_passes);
        preset.angle_increment_deg = Some(r.angle_increment_deg);
        if first.operation == OperationType::Image {
            preset.dpi = Some(r.effective_dpi());
            preset.line_interval_mm = Some(r.effective_line_interval_mm());
            preset.raster_mode = Some(r.mode);
            preset.pass_through = Some(r.pass_through);
            preset.halftone_cells_per_inch = Some(r.halftone_cells_per_inch);
            preset.halftone_angle_deg = Some(r.halftone_angle_deg);
            preset.newsprint_angle_deg = Some(r.newsprint_angle_deg);
            preset.newsprint_frequency = Some(r.newsprint_frequency);
            preset.invert = Some(r.invert);
            preset.dot_width_correction_mm = Some(r.dot_width_correction_mm);
            preset.ramp_length_mm = Some(r.ramp_length_mm);
        }
    }
    preset.entries = entries;
    serde_json::to_value(preset).map_err(|e| e.to_string())
}
