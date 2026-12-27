use super::super::Integrations;
use super::*;
use beambench_core::settings::{FloatingPanelState, PanelLayout, ZoneState};
use beambench_service::{
    ops::app::{UpdateAppSettingsInput, update_app_settings},
    persist,
};
use std::sync::Mutex;

static STORAGE: Mutex<()> = Mutex::new(());
const PANELS: [&str; 12] = [
    "outliner",
    "cuts_layers",
    "move",
    "console",
    "macros",
    "properties",
    "laser",
    "material",
    "camera",
    "art_library",
    "connection_diagnostics",
    "notes",
];
const ZONES: [&str; 8] = [
    "top-left",
    "middle-left",
    "bottom-left",
    "top-right",
    "middle-right",
    "bottom-right",
    "left",
    "bottom",
];
const SAVED: [&str; 5] = [
    "text_defaults",
    "favorite_fonts",
    "recent_fonts",
    "collapsed_materials",
    "thumbnail_size",
];

/// Desktop-only localStorage is unavailable to the plain server. Keep a
/// mirror of just the portable choices. Pending changes take precedence
/// until a desktop has read them back and acknowledged the exact value.
pub(super) fn storage<T>(edit: impl FnOnce(&mut Value) -> Result<T, String>) -> Result<T, String> {
    let _guard = STORAGE.lock().map_err(|e| e.to_string())?;
    let file = persist::config_dir()
        .ok_or("No settings directory")?
        .join("workspace-choices.json");
    let original: Value = match std::fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({"values":{},"pending":{}}),
        Err(e) => return Err(e.to_string()),
    };
    if !original["values"].is_object() || !original["pending"].is_object() {
        return Err("Invalid workspace choices".into());
    }
    let mut data = original.clone();
    let result = edit(&mut data)?;
    if data != original {
        persist::write_json_atomic(&file, &data.to_string())?
    }
    Ok(result)
}

// JSON.stringify drops the decimal point on whole numbers. A pending
// choice must still be acknowledged when the desktop sends it back.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.is_f64() || y.is_f64() => {
            x.as_f64() == y.as_f64()
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, v)| y.get(key).is_some_and(|w| same(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
        }
        _ => a == b,
    }
}

pub fn sync_editor_choices(choices: Value) -> Result<Value, String> {
    storage(|data| {
        for (key, value) in choices.as_object().ok_or("Expected editor choices")? {
            if !SAVED.contains(&key.as_str())
                && !matches!(key.as_str(), "backups" | "review" | "discovery" | "tone")
                && !key.starts_with("receipt:")
                && !key
                    .strip_prefix("light:")
                    .is_some_and(|id| Uuid::parse_str(id).is_ok())
            {
                return Err("Unknown editor choice".into());
            }
            if data["pending"][key] == true && !same(&data["values"][key], value) {
                continue;
            }
            data["values"][key] = value.clone();
            data["pending"].as_object_mut().unwrap().remove(key);
        }
        let mut pending = json!({});
        for key in data["pending"].as_object().unwrap().keys() {
            pending[key] = data["values"][key].clone()
        }
        Ok(pending)
    })
}
pub(crate) fn backups() -> Result<Value, String> {
    storage(|data| Ok(data["values"]["backups"].clone()))
}
pub(super) fn save(data: &mut Value, key: &str, value: Value) {
    data["values"][key] = value;
    data["pending"][key] = json!(true);
}
pub fn light(id: Uuid, on: Option<bool>, brightness: Option<u8>) -> Result<Value, String> {
    storage(|data| {
        let key = format!("light:{id}");
        let old = &data["values"][&key];
        let result = json!({"on":on.or_else(||old["on"].as_bool()).unwrap_or(false),
            "brightness":brightness.map(u64::from).or_else(||old["brightness"].as_u64()).unwrap_or(21).min(100)});
        save(data, &key, result.clone());
        Ok(result)
    })
}

pub struct State {
    pub view: Value,
    pub prefs: Value,
}
impl Default for State {
    fn default() -> Self {
        Self {
            view: json!({"mode":"design","zoom":100,"offset":[0,0],"snap_to_objects":false,"snap_to_grid":false,"grid":true,"tool":"select"}),
            prefs: json!({"job_options":{"cut_selected_graphics":false,"use_selection_origin":false,"pause_between_layers":false},
            "jog_mm":10,"jog_feed":1000,
            "nest_settings":{"paddingMm":0,"allowRotation":true,"allowMirror":false,"lockInnerObjects":false,"timeLimitMs":15000,"rotationStepDeg":15},
            "dock_settings":{"moveAsGroup":false,"lockInnerObjects":false,"paddingMm":0},
            "drawer":false,"tab":"materials","isolation":[],"remote":false}),
        }
    }
}
fn defaults() -> Value {
    json!({"text_defaults":{"font_family":"Arial","font_size_mm":25,"alignment":"center","alignment_v":"middle","bold":false,"italic":false,"upper_case":false,"welded":false,"h_spacing":0,"v_spacing":0,"layout_mode":"straight","on_path":false,"path_offset":0,"distort":false,"bend_radius":0,"transform_style":"none","transform_curve":0,"circle_placement":"top_outside","max_width":null,"squeeze":false,"rtl":false},
    "favorite_fonts":[],"recent_fonts":[],"collapsed_materials":[],"thumbnail_size":128})
}
fn merge(current: &mut Value, patch: &Value) -> Result<(), String> {
    for (key, v) in patch
        .as_object()
        .ok_or("Expected an object of preferences")?
    {
        let old = current
            .get_mut(key)
            .ok_or_else(|| format!("Unknown preference {key}"))?;
        if std::mem::discriminant(old) != std::mem::discriminant(v)
            && !(key == "max_width" && (v.is_number() || v.is_null()))
        {
            return Err(format!("Wrong type for {key}"));
        }
        *old = v.clone();
    }
    Ok(())
}
pub fn status(svc: &ServiceContext, services: &Integrations) -> Result<Value, String> {
    preferences(svc, services, Value::Null)
}
pub fn preferences(
    svc: &ServiceContext,
    services: &Integrations,
    r: Value,
) -> Result<Value, String> {
    let mut state = services
        .session
        .settings
        .lock()
        .map_err(|e| e.to_string())?;
    let mut next = state.prefs.clone();
    for key in ["job_options", "dock_settings", "nest_settings"] {
        if !r[key].is_null() {
            merge(&mut next[key], &r[key])?
        }
    }
    if next["job_options"]["use_selection_origin"] == true
        && next["job_options"]["cut_selected_graphics"] == false
    {
        if r["job_options"]["cut_selected_graphics"] == false
            && r["job_options"]["use_selection_origin"] == true
        {
            return Err("Selection origin requires cutting the selection".into());
        }
        if r["job_options"]["cut_selected_graphics"] == false {
            next["job_options"]["use_selection_origin"] = json!(false)
        } else {
            next["job_options"]["cut_selected_graphics"] = json!(true)
        }
    }
    for key in ["jog_mm", "jog_feed", "drawer", "tab"] {
        if !r[key].is_null() {
            next[key] = r[key].clone()
        }
    }
    if !matches!(
        next["tab"].as_str(),
        Some("materials" | "art" | "craftgineer" | "printcutcarve" | "connections")
    ) {
        return Err("Unknown library tab".into());
    }
    if ["jog_mm", "jog_feed"]
        .iter()
        .any(|k| next[*k].as_f64().unwrap_or_default() <= 0.)
    {
        return Err("Jog distance and speed must be positive".into());
    }
    let layout = current_layout(svc)?;
    let mut result = storage(|data| {
        let mut p = defaults();
        for key in SAVED {
            let old = &data["values"][key];
            if !old.is_null() {
                if key == "text_defaults" {
                    if let Some(pairs) = old.as_object() {
                        for (field, value) in pairs {
                            let _ = merge(&mut p[key], &json!({(field):value}));
                        }
                    }
                } else {
                    p[key] = old.clone()
                }
            }
            if r[key].is_null() {
                continue;
            }
            match key {
                "text_defaults" => merge(&mut p[key], &r[key])?,
                "thumbnail_size" => p[key] = json!(r[key].as_u64().unwrap_or(128).clamp(96, 160)),
                _ => {
                    let mut seen = HashSet::new();
                    let limit = if key == "recent_fonts" { 6 } else { usize::MAX };
                    p[key] = json!(
                        r[key]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|s| seen.insert(*s))
                            .take(limit)
                            .collect::<Vec<_>>()
                    )
                }
            }
            if key == "text_defaults"
                && (p[key]["layout_mode"] == "path" || p[key]["on_path"] == true)
            {
                p[key]["layout_mode"] = json!("straight");
                p[key]["on_path"] = json!(false);
            }
            save(data, key, p[key].clone());
        }
        Ok(p)
    })?;
    state.prefs = next;
    result
        .as_object_mut()
        .unwrap()
        .extend(state.prefs.as_object().unwrap().clone());
    result["layout"] = json!(layout);
    result["panels"] = json!(PANELS);
    result["zones"] = json!(ZONES);
    result["tool"] = state.view["tool"].clone();
    result["view"] = state.view.clone();
    Ok(result)
}

pub fn view(svc: &Arc<ServiceContext>, services: &Integrations, r: Value) -> Result<Value, String> {
    if r["mode"]
        .as_str()
        .is_some_and(|m| !matches!(m, "design" | "run"))
        || r["zoom"].as_f64().is_some_and(|n| n <= 0.)
    {
        return Err("Use design or run and a positive zoom".into());
    }
    {
        let mut state = services
            .session
            .settings
            .lock()
            .map_err(|e| e.to_string())?;
        if let Some(show) = r["side_panels"].as_bool() {
            let mut panel = current_layout(svc)?;
            panel.side_panels_visible = show;
            persist_layout(svc, panel)?;
        }
        for key in [
            "mode",
            "zoom",
            "offset",
            "snap_to_grid",
            "show_last_position",
            "measured_area",
            "flash_layer",
            "snap_to_objects",
            "grid",
        ] {
            if !r[key].is_null() {
                state.view[key] = if key == "zoom" {
                    json!(r[key].as_f64().unwrap_or(100.).clamp(10., 800.))
                } else {
                    r[key].clone()
                }
            }
        }
    }
    workspace_state(svc.clone(), services)
}

fn current_layout(svc: &ServiceContext) -> Result<PanelLayout, String> {
    if let Some(layout) = svc
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .panel_layout
        .clone()
    {
        return Ok(layout);
    }
    let mut layout:PanelLayout=serde_json::from_value(json!({"layout_version":9,"zones":{},"hidden_panel_ids":[],"upper_split_ratio":1.0,"run_upper_split_ratio":0.76,"right_panel_width":440,"left_panel_width":280,"bottom_panel_height":36,"run_left_panel_width":360})).map_err(|e|e.to_string())?;
    for run in [true, false] {
        let (zones, hidden) = if run {
            (&mut layout.run_zones, &mut layout.run_hidden_panel_ids)
        } else {
            (&mut layout.zones, &mut layout.hidden_panel_ids)
        };
        for zone in ZONES {
            let panels: &[&str] = match (run, zone) {
                (true, "top-left") => &["move"],
                (true, "top-right") => &["laser"],
                (true, "middle-right") => &["camera", "macros", "console"],
                (false, "top-right") => &["cuts_layers", "properties", "outliner"],
                _ => &[],
            };
            zones.insert(
                zone.into(),
                ZoneState {
                    panel_ids: panels.iter().map(|p| p.to_string()).collect(),
                    active_tab: panels.first().unwrap_or(&"").to_string(),
                },
            );
        }
        hidden.extend(
            PANELS
                .iter()
                .filter(|p| {
                    !zones
                        .values()
                        .any(|z| z.panel_ids.iter().any(|id| id == **p))
                })
                .map(|p| p.to_string()),
        );
    }
    Ok(layout)
}
fn persist_layout(svc: &ServiceContext, layout: PanelLayout) -> Result<(), String> {
    update_app_settings(
        svc,
        UpdateAppSettingsInput {
            panel_layout: Some(layout),
            ..Default::default()
        },
    )
    .map_err(String::from)?;
    Ok(())
}
pub fn layout(svc: &ServiceContext, services: &Integrations, r: Value) -> Result<Value, String> {
    let state = services
        .session
        .settings
        .lock()
        .map_err(|e| e.to_string())?;
    let run = state.view["mode"] == "run";
    let mut layout = current_layout(svc)?;
    adjust(&mut layout, run, &r)?;
    if ["command", "left", "right", "bottom"]
        .iter()
        .any(|k| !r[*k].is_null())
    {
        persist_layout(svc, layout.clone())?
    }
    Ok(json!(layout))
}
fn adjust(layout: &mut PanelLayout, run: bool, r: &Value) -> Result<(), String> {
    for (key, design, running) in [
        (
            "left",
            &mut layout.left_panel_width,
            &mut layout.run_left_panel_width,
        ),
        (
            "right",
            &mut layout.right_panel_width,
            &mut layout.run_right_panel_width,
        ),
        (
            "bottom",
            &mut layout.bottom_panel_height,
            &mut layout.run_bottom_panel_height,
        ),
    ] {
        if let Some(n) = r[key].as_f64() {
            let (min, max) = match key {
                "left" => (150., 600.),
                "right" => (180., 600.),
                _ => (32., 500.),
            };
            let n = if n < min { 0. } else { n.min(max) };
            if run { *running = Some(n) } else { *design = n }
        }
    }
    let Some(command) = r["command"].as_str() else {
        return Ok(());
    };
    if matches!(command, "hide_toolbar" | "show_toolbar") {
        let key = r["panel"]
            .as_str()
            .filter(|k| !k.is_empty())
            .ok_or("Supply the toolbar ID in panel")?;
        layout
            .toolbar_visibility
            .insert(key.into(), command == "show_toolbar");
        return Ok(());
    }
    let panel = r["panel"]
        .as_str()
        .filter(|p| PANELS.contains(p))
        .ok_or("Unknown panel")?;
    let zone = r["zone"].as_str().unwrap_or("");
    let (zones, hidden, floating) = if run {
        (
            &mut layout.run_zones,
            &mut layout.run_hidden_panel_ids,
            &mut layout.run_floating_panels,
        )
    } else {
        (
            &mut layout.zones,
            &mut layout.hidden_panel_ids,
            &mut layout.floating_panels,
        )
    };
    if command == "activate" {
        let dest = zones
            .get_mut(zone)
            .filter(|z| z.panel_ids.iter().any(|p| p == panel))
            .ok_or("Panel is not docked in this zone")?;
        dest.active_tab = panel.into();
        return Ok(());
    }
    let mut origin_zone = None;
    let mut origin_index = None;
    for (key, z) in zones.iter_mut() {
        if let Some(i) = z.panel_ids.iter().position(|p| p == panel) {
            origin_zone = Some(key.clone());
            origin_index = Some(i as u32);
            z.panel_ids.remove(i);
            if z.active_tab == panel {
                z.active_tab = z.panel_ids.first().cloned().unwrap_or_default()
            }
        }
    }
    floating.retain(|p| p.panel_id != panel);
    hidden.retain(|p| p != panel);
    match command {
        "hide"=>hidden.push(panel.into()),
        "dock" if ZONES.contains(&zone) => {
            if zone == "bottom" && r["bottom"].is_null() {
                let h = if run {
                    layout
                        .run_bottom_panel_height
                        .get_or_insert(layout.bottom_panel_height)
                } else {
                    &mut layout.bottom_panel_height
                };
                *h = h.max(200.);
            }
            if let Some((position, side)) = zone.split_once('-') {
                let size = match (side, run) {
                    ("right", true) => layout
                        .run_right_panel_width
                        .get_or_insert(layout.right_panel_width),
                    ("left", true) => layout.run_left_panel_width.get_or_insert(360.),
                    ("right", false) => &mut layout.right_panel_width,
                    _ => &mut layout.left_panel_width,
                };
                if *size <= 0. && r[side].is_null() {
                    *size = if side == "right" {
                        440.
                    } else if run {
                        360.
                    } else {
                        280.
                    }
                }
                let key = format!("{}_{side}", if run { "run" } else { "design" });
                let ratios = layout.column_split_ratios.entry(key).or_insert_with(|| {
                    if run && side == "right" {
                        vec![0.76, 0.24, 0.]
                    } else {
                        vec![1., 0., 0.]
                    }
                });
                let i = match position {
                    "top" => 0,
                    "middle" => 1,
                    _ => 2,
                };
                if ratios.len() != 3 || ratios[i] <= 0. {
                    let occupied = |j: usize| {
                        j == i
                            || zones
                                .get(&format!("{}-{side}", ["top", "middle", "bottom"][j]))
                                .is_some_and(|z| !z.panel_ids.is_empty())
                    };
                    let count = (0..3).filter(|j| occupied(*j)).count() as f64;
                    *ratios = (0..3)
                        .map(|j| if occupied(j) { 1. / count } else { 0. })
                        .collect();
                }
            }
            let dest = zones.entry(zone.into()).or_insert_with(|| ZoneState {
                panel_ids: vec![],
                active_tab: String::new(),
            });
            let i = r["index"].as_u64().unwrap_or(u64::MAX) as usize;
            dest.panel_ids
                .insert(i.min(dest.panel_ids.len()), panel.into());
            dest.active_tab = panel.into();
        }
        "float" => {
            let [x, y, width, height]: [f64; 4] = serde_json::from_value(r["rect"].clone())
                .map_err(|_| "Expected [x,y,width,height]")?;
            if width <= 0. || height <= 0. {
                return Err("Expected positive width and height".into());
            }
            let z_index = floating
                .iter()
                .map(|p| p.z_index)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
            floating.push(FloatingPanelState {
                panel_id: panel.into(),
                x,
                y,
                width,
                height,
                z_index,
                origin_zone,
                origin_index,
            });
        }
        _ => return Err("Use dock, float, hide, show_toolbar, hide_toolbar or activate with a valid zone or rectangle".into()),
    }
    Ok(())
}

fn level(value: &Value, adjustable: bool) -> String {
    if value["on"] != true {
        return "off".into();
    }
    if !adjustable {
        return "on".into();
    }
    let target = 800 + 72 * value["brightness"].as_u64().unwrap_or(21).min(100);
    let closest = [8_u64, 9, 10, 20, 21, 22, 23, 30, 40, 50, 60, 70, 80]
        .into_iter()
        .min_by_key(|n| target.abs_diff(n * 100))
        .unwrap();
    format!("level{closest}")
}

/// Restore only explicitly remembered camera illumination, once per idle
/// G3 connection. An immediate manual change remains in effect until reconnect.
pub fn sync_light(svc: &ServiceContext, previous: Option<u64>) -> Option<u64> {
    use beambench_service::{ops::discovery, runtime::MachineSessionHandle};
    use std::sync::atomic::Ordering;
    let epoch = svc.session_epoch.load(Ordering::Acquire);
    if previous == Some(epoch) {
        return previous;
    }
    let Ok(session) = svc.session.try_lock() else {
        return previous;
    };
    let Some(handle @ MachineSessionHandle::Bsl(_)) = session.as_ref() else {
        return None;
    };
    if handle.session_state() != beambench_common::machine::SessionState::Ready {
        return previous;
    }
    drop(session);
    let Ok(settings) = svc.settings.try_lock() else {
        return previous;
    };
    let Some(p) = settings
        .machine_profiles
        .iter()
        .find(|p| Some(p.id) == settings.active_profile_id && p.firmware_type == "bsl")
    else {
        return previous;
    };
    let Some(g) = p.galvo.as_ref().filter(|g| !g.other_bsl_machine) else {
        return previous;
    };
    let key = format!("light:{}", p.id);
    let adjustable = g.g3_source_selector.is_some();
    drop(settings);
    let restore = || -> Result<(), String> {
        let data = storage(|v| Ok(v["values"][&key].clone()))?;
        if !data["on"].is_boolean()
            || !discovery::bsl_status_available()
            || !discovery::bsl_work_light_configured()
        {
            return Ok(());
        }
        let setting =
            serde_json::from_value(json!(level(&data, adjustable))).map_err(|e| e.to_string())?;
        if epoch == svc.session_epoch.load(Ordering::Acquire) {
            discovery::set_session_bsl_work_light(svc, setting).map_err(String::from)?;
        }
        Ok(())
    };
    if let Err(e) = restore() {
        tracing::warn!("Could not restore camera illumination: {e}")
    }
    Some(epoch)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn work_light_maps_to_observed_levels() {
        assert_eq!(level(&json!({"on":false}), true), "off");
        assert_eq!(level(&json!({"on":true}), false), "on");
        for (brightness, target) in [(0, "level8"), (21, "level23"), (100, "level80")] {
            assert_eq!(
                level(&json!({"on":true,"brightness":brightness}), true),
                target
            )
        }
    }
    #[test]
    fn docking_reveals_zone_without_touching_other_workspace() {
        let svc = ServiceContext::with_settings(Default::default());
        let mut p = current_layout(&svc).unwrap();
        adjust(
            &mut p,
            false,
            &json!({"panel":"notes","command":"dock","zone":"bottom-right","left":999,"bottom":1}),
        )
        .unwrap();
        assert_eq!(p.zones["bottom-right"].active_tab, "notes");
        assert!(p.run_zones["bottom-right"].panel_ids.is_empty());
        assert!(p.column_split_ratios["design_right"][2] > 0.);
        assert_eq!(p.left_panel_width, 600.);
        assert_eq!(p.bottom_panel_height, 0.);
        adjust(
            &mut p,
            false,
            &json!({"panel":"notes","command":"float","rect":[0,0,200,300]}),
        )
        .unwrap();
        assert!(p.zones["bottom-right"].panel_ids.is_empty());
        assert_eq!(
            p.floating_panels[0].origin_zone.as_deref(),
            Some("bottom-right")
        );
    }
}
