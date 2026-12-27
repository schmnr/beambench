//! Shared controller history, independent from the user's project. A failure to
//! read or preserve the previous settings cancels a requested write.
use beambench_grbl::{GrblResponse, GrblSession};
use beambench_service::{
    ServiceContext, ServiceError, ServiceResult,
    ops::ruida_settings::{RuidaSettingValue, RuidaSettingWriteItem},
    persist,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

static HISTORY: Mutex<()> = Mutex::new(());

fn path() -> Result<std::path::PathBuf, String> {
    Ok(persist::config_dir()
        .ok_or("No settings folder")?
        .join("controller-backups.json"))
}

fn read() -> Result<Vec<Value>, String> {
    match std::fs::read(path()?) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|e| format!("Cannot read previous backups: {e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.to_string()),
    }
}

pub(super) fn profile(ctx: &ServiceContext) -> Result<Value, String> {
    let settings = ctx.settings.lock().map_err(|e| e.to_string())?;
    let name = settings
        .machine_profiles
        .iter()
        .find(|p| Some(p.id) == settings.active_profile_id)
        .map(|p| &p.name);
    Ok(json!({"profile_id":settings.active_profile_id,"profile_name":name}))
}

fn save(profile: &Value, kind: &str, settings: Value) -> Result<(), String> {
    let _write = HISTORY.lock().map_err(|e| e.to_string())?;
    let mut entries = read()?;
    let mut entry = profile.clone();
    entry["id"] = json!(uuid::Uuid::new_v4());
    entry["created_at"] = json!(chrono::Utc::now().to_rfc3339());
    entry["kind"] = json!(kind);
    entry["settings"] = settings;
    entries.insert(0, entry);
    // Match the desktop history limit without one machine evicting another.
    let mut kept = 0;
    entries.retain(|e| {
        if e["profile_id"] != profile["profile_id"] || e["kind"] != kind {
            return true;
        }
        kept += 1;
        kept <= 10
    });
    persist::write_json_atomic(
        &path()?,
        &serde_json::to_string(&entries).map_err(|e| e.to_string())?,
    )
}

pub(super) fn save_rotary(profile: &Value, values: Value) -> ServiceResult<()> {
    save(profile, "ruida_rotary", values).map_err(ServiceError::internal)
}

pub(super) fn save_ruida(profile: &Value, values: &[RuidaSettingValue]) -> ServiceResult<()> {
    if values.is_empty() {
        return Err(ServiceError::invalid_state("No Ruida settings to back up"));
    }
    save(profile, "ruida", json!(values)).map_err(ServiceError::internal)
}

// Collect fresh replies through the terminating OK. Never use a stale cached
// value for a backup or report a queued write as a successful restore.
fn replies(session: &mut GrblSession) -> Result<BTreeMap<String, String>, String> {
    let mut values = BTreeMap::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        for reply in session.poll().map_err(|e| e.to_string())? {
            match reply {
                GrblResponse::Setting(key, value) => {
                    values.insert(format!("${key}"), value.to_string());
                }
                GrblResponse::Ok => return Ok(values),
                GrblResponse::Error(_)
                | GrblResponse::ErrorText(_)
                | GrblResponse::Alarm(_)
                | GrblResponse::AlarmText(_) => {
                    return Err(format!(
                        "Controller refused the settings request: {reply:?}"
                    ));
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("Timed out waiting for the controller to acknowledge settings".into())
}

pub(crate) fn backup_grbl(ctx: &ServiceContext) -> Result<(), String> {
    let profile = profile(ctx)?;
    let job = ctx.job.lock().map_err(|e| e.to_string())?;
    if job.is_some() {
        return Err("Wait for the job to finish".into());
    }
    let mut guard = ctx.session.lock().map_err(|e| e.to_string())?;
    let Some(beambench_service::runtime::MachineSessionHandle::Grbl(session)) = guard.as_mut()
    else {
        return Ok(());
    };
    if !matches!(
        session.session_state(),
        beambench_common::SessionState::Ready | beambench_common::SessionState::Alarm
    ) {
        return Err("The controller must be ready or in alarm to back up settings".into());
    }
    let before = read_grbl(session)?;
    save(&profile, "grbl", json!(before))
}

fn read_grbl(session: &mut GrblSession) -> Result<BTreeMap<String, String>, String> {
    session.poll().map_err(|e| e.to_string())?;
    session.query_settings().map_err(|e| e.to_string())?;
    let settings = replies(session)?;
    if settings.is_empty() {
        return Err("No GRBL settings received for backup".into());
    }
    Ok(settings)
}

pub(super) fn write_grbl(ctx: &ServiceContext, values: Vec<(u16, f64)>) -> Result<usize, String> {
    let profile = profile(ctx)?;
    let job = ctx.job.lock().map_err(|e| e.to_string())?;
    if job.is_some() {
        return Err("Wait for the job to finish".into());
    }
    let mut guard = ctx.session.lock().map_err(|e| e.to_string())?;
    let Some(beambench_service::runtime::MachineSessionHandle::Grbl(session)) = guard.as_mut()
    else {
        return Err("Connect a GRBL controller first".into());
    };
    if session.session_state() != beambench_common::SessionState::Ready {
        return Err("The controller must be ready".into());
    }
    let before = read_grbl(session)?;
    if values.is_empty()
        || values
            .iter()
            .any(|(key, v)| !v.is_finite() || !before.contains_key(&format!("${key}")))
    {
        return Err("Cannot back up one or more controller settings".into());
    }
    if values
        .iter()
        .all(|(k, v)| before[&format!("${k}")].parse::<f64>().ok() == Some(*v))
    {
        return Ok(0);
    }
    save(&profile, "grbl", json!(before))?;
    let mut written = 0;
    for &(key, value) in &values {
        if before[&format!("${key}")].parse::<f64>().ok() == Some(value) {
            continue;
        }
        session
            .send_setting(key, value)
            .map_err(|e| e.to_string())?;
        replies(session)
            .map_err(|e| format!("{written} changes acknowledged before ${key}: {e}"))?;
        written += 1;
    }
    let checked = read_grbl(session)?;
    for (key, v) in values {
        if !checked
            .get(&format!("${key}"))
            .and_then(|s| s.parse::<f64>().ok())
            .is_some_and(|actual| (actual - v).abs() < 0.00051)
        {
            return Err(format!(
                "The controller did not verify ${key}. Check settings before continuing."
            ));
        }
    }
    Ok(written)
}

/// Read dated backups from this host and, on desktop, from both machine settings editors.
pub fn controller_backups(services: &super::Integrations) -> Result<Vec<Value>, String> {
    let mut entries = read()?;
    {
        let legacy = match &services.workspace {
            Some(ui) => ui(json!({"kind":"backups"}))?,
            None => super::agent::editor_backups()?,
        };
        for kind in ["grbl", "ruida"] {
            if let Some(list) = legacy[kind].as_array() {
                for item in list {
                    let mut item = item.clone();
                    item["kind"] = json!(kind);
                    entries.push(item);
                }
            }
        }
    }
    Ok(entries)
}

/// Restore a dated snapshot to the matching controller, backing up current values before changing them.
pub fn restore_controller_backup(
    services: &super::Integrations,
    svc: Arc<ServiceContext>,
    kind: String,
    id: String,
) -> Result<Value, String> {
    let entry = controller_backups(services)?
        .into_iter()
        .find(|v| v["id"] == id && v["kind"] == kind)
        .ok_or("Unknown backup")?;
    if entry["profile_id"] != profile(&svc)?["profile_id"] {
        return Err("Select the profile this backup belongs to".into());
    }
    match kind.as_str() {
        "grbl" => {
            let settings = entry["settings"]
                .as_object()
                .ok_or("Missing GRBL settings")?;
            let mut changes = Vec::new();
            for (k, v) in settings {
                let key = k
                    .trim_start_matches('$')
                    .parse()
                    .map_err(|_| "Invalid GRBL setting")?;
                let value = v
                    .as_str()
                    .ok_or("Missing GRBL value")?
                    .parse()
                    .map_err(|_| "Invalid GRBL value")?;
                changes.push((key, value));
            }
            Ok(json!({"written":write_grbl(&svc,changes)?}))
        }
        "ruida_rotary" => {
            let input =
                serde_json::from_value(entry["settings"].clone()).map_err(|e| e.to_string())?;
            Ok(json!(
                beambench_service::ops::ruida_rotary::ruida_apply_rotary_checked(
                    &svc,
                    input,
                    Some(&|s| save_rotary(&entry, s)),
                    true,
                )
                .map_err(|e| e.to_string())?
            ))
        }
        "ruida" => {
            let writes: Vec<RuidaSettingWriteItem> =
                serde_json::from_value(entry["settings"].clone()).map_err(|e| e.to_string())?;
            Ok(json!(super::machine::write_ruida_settings(svc, writes)?))
        }
        _ => Err("Unknown controller type".into()),
    }
}
