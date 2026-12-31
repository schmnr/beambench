use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use beambench_core::AppSettings;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::app::validate_app_settings;
use crate::persist;

pub const PREFERENCES_FORMAT: &str = "beam-bench.preferences";
pub const PREFERENCES_FORMAT_VERSION: &str = "1";

// Bound the entire portable file, including calibration and image presets.
// Check the same limit on export before replacing an existing backup.
const MAX_PREFERENCE_BYTES: usize = 64 * 1024 * 1024;

fn check_preference_size(bytes: usize) -> ServiceResult<()> {
    if bytes > MAX_PREFERENCE_BYTES {
        return Err(ServiceError::invalid_input(
            "The settings backup exceeds the 64 MiB limit.",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PreferenceFile {
    pub format: String,
    pub format_version: String,
    pub app_version: String,
    pub created_at: String,
    pub settings: AppSettings,
}

#[derive(Debug, Clone, Copy)]
pub struct SettingsSanitizerExclusions {
    pub machine_state: bool,
    pub recent_files: bool,
    pub saved_positions: bool,
    pub api_settings: bool,
    pub export_dialog_paths: bool,
    pub image_presets: bool,
}

pub const PREFERENCE_FILE_EXCLUSIONS: SettingsSanitizerExclusions = SettingsSanitizerExclusions {
    machine_state: true,
    recent_files: true,
    saved_positions: true,
    api_settings: true,
    export_dialog_paths: true,
    image_presets: false,
};

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

pub fn sanitize_app_settings(
    settings: &AppSettings,
    exclusions: SettingsSanitizerExclusions,
) -> AppSettings {
    let mut sanitized = settings.clone();
    let defaults = AppSettings::default();

    if exclusions.machine_state {
        sanitized.machine_profiles.clear();
        sanitized.active_profile_id = None;
        // Which safety checks were done on this computer's boards is not a
        // preference, and must not travel to another computer in a file.
        sanitized.galvo_first_use.clear();
    }
    if exclusions.recent_files {
        sanitized.recent_files.clear();
    }
    if exclusions.saved_positions {
        sanitized.saved_positions.clear();
    }
    if exclusions.api_settings {
        sanitized.api_enabled = defaults.api_enabled;
        sanitized.api_port = defaults.api_port;
        sanitized.api_localhost_only = defaults.api_localhost_only;
    }
    if exclusions.export_dialog_paths {
        sanitized.export_settings.last_directory = None;
        sanitized.export_settings.filename_stem = None;
    }
    if exclusions.image_presets {
        sanitized.image_presets.clear();
    }

    sanitized
}

pub fn sanitize_preferences_settings(settings: &AppSettings) -> AppSettings {
    sanitize_app_settings(settings, PREFERENCE_FILE_EXCLUSIONS)
}

pub fn merge_preferences_settings(current: &AppSettings, imported: AppSettings) -> AppSettings {
    let mut merged = imported;
    merged.machine_profiles = current.machine_profiles.clone();
    merged.active_profile_id = current.active_profile_id;
    merged.recent_files = current.recent_files.clone();
    merged.saved_positions = current.saved_positions.clone();
    merged.api_enabled = current.api_enabled;
    merged.api_port = current.api_port;
    merged.api_localhost_only = current.api_localhost_only;
    merged.export_settings.last_directory = current.export_settings.last_directory.clone();
    merged.export_settings.filename_stem = current.export_settings.filename_stem.clone();
    // Importing or resetting preferences never changes the galvo first-use
    // checks. They have their own reset.
    merged.galvo_first_use = current.galvo_first_use.clone();
    merged
}

fn preference_payload(settings: &AppSettings) -> PreferenceFile {
    PreferenceFile {
        format: PREFERENCES_FORMAT.to_string(),
        format_version: PREFERENCES_FORMAT_VERSION.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        created_at: Utc::now().to_rfc3339(),
        settings: sanitize_preferences_settings(settings),
    }
}

fn parse_preference_payload(path: &Path) -> ServiceResult<PreferenceFile> {
    let mut data = Vec::new();
    fs::File::open(path)
        .and_then(|f| {
            f.take(MAX_PREFERENCE_BYTES as u64 + 1)
                .read_to_end(&mut data)
        })
        .map_err(|e| ServiceError::persistence(format!("Failed to read preferences file: {e}")))?;
    check_preference_size(data.len())?;
    let payload: PreferenceFile = serde_json::from_slice(&data).map_err(|e| {
        ServiceError::invalid_input(format!("Failed to parse preferences file: {e}"))
    })?;
    if payload.format != PREFERENCES_FORMAT {
        return Err(ServiceError::invalid_input(format!(
            "Unsupported preferences format '{}'",
            payload.format
        )));
    }
    if payload.format_version != PREFERENCES_FORMAT_VERSION {
        return Err(ServiceError::invalid_input(format!(
            "Unsupported preferences version '{}'",
            payload.format_version
        )));
    }
    Ok(payload)
}

fn write_preference_payload(path: &Path, payload: &PreferenceFile) -> ServiceResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| ServiceError::persistence("Invalid preferences path"))?;
    fs::create_dir_all(parent).map_err(|e| {
        ServiceError::persistence(format!("Failed to create preferences directory: {e}"))
    })?;
    let json = serde_json::to_string_pretty(payload)
        .map_err(|e| ServiceError::internal(format!("Failed to serialize preferences: {e}")))?;
    check_preference_size(json.len())?;
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("bbprefs")
    ));
    fs::write(&tmp, json).map_err(|e| {
        ServiceError::persistence(format!("Failed to write preferences temp file: {e}"))
    })?;
    fs::rename(&tmp, path).map_err(|e| {
        ServiceError::persistence(format!("Failed to finalize preferences file: {e}"))
    })?;
    Ok(())
}

fn save_current_backup(current: &AppSettings) -> ServiceResult<PathBuf> {
    let payload = preference_payload(current);
    let json = serde_json::to_string_pretty(&payload).map_err(|e| {
        ServiceError::internal(format!("Failed to serialize preference backup: {e}"))
    })?;
    persist::save_preferences_backup(&json)
        .map_err(|e| ServiceError::persistence(format!("Failed to save preference backup: {e}")))
}

fn activate_candidate(
    ctx: &ServiceContext,
    mut candidate: AppSettings,
    current: AppSettings,
    event_type: &'static str,
    path: &Path,
) -> ServiceResult<AppSettings> {
    beambench_core::settings::normalize_display_language(&mut candidate);
    validate_app_settings(&candidate)?;
    // Back up first: if the backup fails, nothing has changed on disk.
    save_current_backup(&current)?;
    // Activate before saving, so preferences the app rejects (for example an
    // API port that is taken) are never written to disk.
    ctx.apply_settings_side_effects(Some(&current), &candidate)
        .map_err(ServiceError::internal)?;
    if let Err(e) = persist::save_settings(&candidate) {
        if let Err(restore) = ctx.apply_settings_side_effects(Some(&candidate), &current) {
            tracing::warn!(error = %restore, "Failed to restore settings after a failed save");
        }
        return Err(ServiceError::persistence(format!(
            "Failed to persist imported preferences: {e}"
        )));
    }
    {
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        *settings = candidate.clone();
    }
    ctx.emit_event(
        event_type,
        json!({
            "path": path.to_string_lossy().to_string(),
            "settings": candidate.clone(),
        }),
    );
    Ok(candidate)
}

pub fn export_preferences_to_path(ctx: &ServiceContext, path: &Path) -> ServiceResult<String> {
    export_settings_backup(ctx, path, false)
}

pub fn export_settings_backup(
    ctx: &ServiceContext,
    path: &Path,
    profiles: bool,
) -> ServiceResult<String> {
    let settings = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .clone();
    let mut payload = preference_payload(&settings);
    if profiles {
        payload.settings.machine_profiles = settings
            .machine_profiles
            .into_iter()
            .map(super::profiles::backup_profile)
            .collect();
    }
    write_preference_payload(path, &payload)?;
    ctx.emit_event(
        "app.preferences.exported",
        json!({
            "path": path.to_string_lossy().to_string(),
        }),
    );
    Ok(path.to_string_lossy().to_string())
}

pub fn import_preferences_from_path(
    ctx: &ServiceContext,
    path: &Path,
) -> ServiceResult<AppSettings> {
    restore_settings_groups(ctx, path, PreferenceGroups::default())
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferenceGroups {
    pub general: bool,
    pub layout: bool,
    pub hotkeys: bool,
    pub presets: bool,
    pub profiles: bool,
}

impl Default for PreferenceGroups {
    fn default() -> Self {
        Self {
            general: true,
            layout: true,
            hotkeys: true,
            presets: true,
            profiles: false,
        }
    }
}

pub fn restore_settings_groups(
    ctx: &ServiceContext,
    path: &Path,
    groups: PreferenceGroups,
) -> ServiceResult<AppSettings> {
    if !(groups.general || groups.layout || groups.hotkeys || groups.presets || groups.profiles) {
        return Err(ServiceError::invalid_input(
            "[preferences_select] Select at least one group.",
        ));
    }
    let mut imported = parse_preference_payload(path)?.settings;
    // Hold the same gate as connect until publication of the new settings.
    let _connection = if groups.profiles {
        let busy = || {
            ServiceError::invalid_state(
                "[preferences_connected] Disconnect the laser before restoring machine profiles.",
            )
        };
        let gate = ctx
            .controller_connection_gate
            .try_lock()
            .map_err(|_| busy())?;
        if ctx
            .session
            .lock()
            .map_err(|e| lock_err("session", e))?
            .is_some()
            || ctx
                .pending_controller_connection
                .lock()
                .map_err(|e| lock_err("pending_controller_connection", e))?
                .is_some()
        {
            return Err(busy());
        }
        Some(gate)
    } else {
        None
    };
    let _edit = ctx
        .settings_edit_gate
        .lock()
        .map_err(|e| lock_err("settings_edit_gate", e))?;
    let current = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .clone();
    let machines = std::mem::take(&mut imported.machine_profiles);
    let mut candidate = if groups.general {
        merge_preferences_settings(&current, imported.clone())
    } else {
        current.clone()
    };
    candidate.panel_layout = if groups.layout {
        imported.panel_layout
    } else {
        current.panel_layout.clone()
    };
    candidate.custom_hotkeys = if groups.hotkeys {
        imported.custom_hotkeys
    } else {
        current.custom_hotkeys.clone()
    };
    candidate.image_presets = if groups.presets {
        imported.image_presets
    } else {
        current.image_presets.clone()
    };
    if groups.profiles {
        super::profiles::append_backup_profiles(&mut candidate.machine_profiles, machines)?;
    }
    activate_candidate(ctx, candidate, current, "app.preferences.imported", path)
}

/// A settings file kept aside because it could not be read when it was loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeptSettingsCopy {
    pub path: String,
    /// When the file was kept, in UTC.
    pub kept_at: String,
}

/// The outcome of restoring a kept settings copy.
#[derive(Debug, Clone, Serialize)]
pub struct RestoredSettings {
    pub settings: AppSettings,
    /// Coded notices about values that could not be restored.
    pub notices: Vec<String>,
}

/// The most recently kept settings copy, if there is one to restore.
pub fn latest_kept_settings_copy() -> Option<KeptSettingsCopy> {
    let (path, kept_at) = persist::kept_settings_copies().into_iter().next()?;
    Some(KeptSettingsCopy {
        path: path.to_string_lossy().into_owned(),
        kept_at: kept_at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    })
}

/// Replace the current settings, machine profiles included, with the most
/// recently kept copy.
///
/// A copy is kept when a build cannot read the settings file, for example
/// after a newer build wrote it. This is the way back once a build that can
/// read it is running again. Everything readable is restored; the settings
/// being replaced are kept as a file first, and the kept copy stays in place.
pub fn restore_kept_settings(ctx: &ServiceContext) -> ServiceResult<RestoredSettings> {
    let (path, _) = persist::kept_settings_copies()
        .into_iter()
        .next()
        .ok_or_else(|| ServiceError::not_found("There is no kept settings copy to restore"))?;
    let bytes = fs::read(&path).map_err(|e| {
        ServiceError::persistence(format!("Failed to read the kept settings copy: {e}"))
    })?;
    let (candidate, repaired_profiles) = persist::settings_from_bytes(&bytes).ok_or_else(|| {
        ServiceError::invalid_input("The kept settings copy does not contain readable settings")
    })?;
    let _edit = ctx
        .settings_edit_gate
        .lock()
        .map_err(|e| lock_err("settings_edit_gate", e))?;
    let current = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .clone();
    persist::keep_replaced_settings().map_err(ServiceError::persistence)?;
    let settings = activate_candidate(ctx, candidate, current, "app.settings.restored", &path)?;
    // The active machine profile may have changed with the settings.
    crate::ops::planning::invalidate_plan_cache(ctx)?;
    Ok(RestoredSettings {
        settings,
        notices: persist::repaired_profiles_notice(&repaired_profiles)
            .into_iter()
            .collect(),
    })
}

pub fn reset_preferences_to_defaults(ctx: &ServiceContext) -> ServiceResult<AppSettings> {
    let _edit = ctx
        .settings_edit_gate
        .lock()
        .map_err(|e| lock_err("settings_edit_gate", e))?;
    let current = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .clone();
    let candidate = merge_preferences_settings(&current, AppSettings::default());
    activate_candidate(
        ctx,
        candidate,
        current,
        "app.preferences.reset",
        Path::new("defaults"),
    )
}

#[cfg(test)]
mod tests {
    use beambench_core::settings::ArtworkExportFormat;
    use beambench_core::{DisplayUnit, MachineProfile, SpeedTimeUnit, UiTheme};

    use super::*;
    use crate::test_support::PersistTestGuard;

    #[test]
    fn preference_payload_sanitizes_local_state_but_keeps_user_preferences() {
        let mut settings = AppSettings::default();
        settings.machine_profiles.push(MachineProfile::default());
        settings.active_profile_id = Some(settings.machine_profiles[0].id);
        settings.push_recent_file("/tmp/job.bbp", "job");
        settings
            .saved_positions
            .push(beambench_core::SavedPosition {
                id: "home".to_string(),
                name: "Home".to_string(),
                x: 0.0,
                y: 0.0,
                z: None,
            });
        settings.api_enabled = true;
        settings.api_port = 7000;
        settings.api_localhost_only = false;
        settings.ui_theme = UiTheme::Light;
        settings.image_presets.push(beambench_core::ImagePreset {
            name: "Dither".to_string(),
            adjustments: Default::default(),
        });
        settings
            .custom_hotkeys
            .insert("tools.rectangle".to_string(), "Ctrl+Shift+r".to_string());
        settings.export_settings.last_directory = Some("/tmp".to_string());
        settings.export_settings.filename_stem = Some("job".to_string());
        settings.export_settings.last_format = ArtworkExportFormat::Dxf;

        settings.galvo_first_use.set(
            "board-a",
            beambench_core::galvo::GalvoFirstUseRecord {
                acknowledged: true,
                ..Default::default()
            },
        );

        let sanitized = sanitize_preferences_settings(&settings);

        assert!(sanitized.galvo_first_use.is_empty());
        assert!(sanitized.machine_profiles.is_empty());
        assert!(sanitized.active_profile_id.is_none());
        assert!(sanitized.recent_files.is_empty());
        assert!(sanitized.saved_positions.is_empty());
        // API fields reset to the locked-down defaults: an exported
        // preferences file must not carry the network API on-switch.
        assert!(!sanitized.api_enabled);
        assert_eq!(sanitized.api_port, 5900);
        assert!(sanitized.api_localhost_only);
        assert_eq!(sanitized.ui_theme, UiTheme::Light);
        assert_eq!(sanitized.image_presets.len(), 1);
        assert_eq!(
            sanitized
                .custom_hotkeys
                .get("tools.rectangle")
                .map(String::as_str),
            Some("Ctrl+Shift+r")
        );
        assert!(sanitized.export_settings.last_directory.is_none());
        assert!(sanitized.export_settings.filename_stem.is_none());
        assert_eq!(
            sanitized.export_settings.last_format,
            ArtworkExportFormat::Dxf
        );
    }

    #[test]
    fn backup_byte_limit_is_inclusive() {
        assert!(check_preference_size(MAX_PREFERENCE_BYTES).is_ok());
        assert!(check_preference_size(MAX_PREFERENCE_BYTES + 1).is_err());
    }

    #[test]
    fn settings_backup_round_trips_more_than_one_device_import() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("all.bbprefs");
        let count = beambench_core::import_lbdev::MAX_DEVICES_PER_IMPORT + 1;
        let source = settings_named(&vec!["Laser"; count]);
        let original_ids: std::collections::HashSet<_> =
            source.machine_profiles.iter().map(|p| p.id).collect();
        export_settings_backup(&ServiceContext::with_settings(source), &path, true).unwrap();

        let mut local = settings_named(&["Laser", "Laser (Imported 2)"]);
        local.active_profile_id = Some(local.machine_profiles[0].id);
        let ctx = ServiceContext::with_settings(local.clone());
        let groups = PreferenceGroups {
            profiles: true,
            ..Default::default()
        };
        let restored = restore_settings_groups(&ctx, &path, groups).unwrap();
        assert_eq!(restored.active_profile_id, local.active_profile_id);
        let profiles = &restored.machine_profiles;
        assert_eq!(profiles.len(), count + 2);
        assert_eq!(profiles[2].name, "Laser (Imported)");
        assert_eq!(profiles[3].name, "Laser (Imported 3)");
        let mut ids = original_ids;
        let mut names = std::collections::HashSet::new();
        for profile in profiles {
            assert!(ids.insert(profile.id));
            assert!(names.insert(&profile.name));
        }

        // A bad final profile must not publish even the first valid batch.
        let mut payload = parse_preference_payload(&path).unwrap();
        payload
            .settings
            .machine_profiles
            .last_mut()
            .unwrap()
            .bed_width_mm = -1.;
        write_preference_payload(&path, &payload).unwrap();
        assert!(restore_settings_groups(&ctx, &path, groups).is_err());
        assert_eq!(&ctx.settings.lock().unwrap().machine_profiles, profiles);
    }

    #[test]
    fn portable_backup_is_selective_and_rechecks_incoming_profiles() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.bbprefs");
        let mut source = settings_named(&["Laser"]);
        source.grid_spacing_mm = 17.;
        source.custom_hotkeys.insert("new".into(), "Ctrl+N".into());
        source.machine_profiles[0].network_camera_url = Some("rtsp://private".into());
        source.machine_profiles[0].home_on_connect = true;
        let original_id = source.machine_profiles[0].id;
        export_settings_backup(&ServiceContext::with_settings(source), &path, true).unwrap();
        let mut payload = parse_preference_payload(&path).unwrap();
        let profile = &mut payload.settings.machine_profiles[0];
        assert!(profile.network_camera_url.is_none());
        assert!(!profile.home_on_connect);
        profile.home_on_connect = true;
        profile.laser_on_when_framing = true;
        profile.network_camera_url = Some("rtsp://test".into());
        write_preference_payload(&path, &payload).unwrap();
        let mut local = settings_named(&["Laser"]);
        local.active_profile_id = Some(local.machine_profiles[0].id);
        let ctx = ServiceContext::with_settings(local.clone());
        let groups = PreferenceGroups {
            general: false,
            layout: false,
            presets: false,
            hotkeys: true,
            profiles: true,
        };
        {
            let _connecting = ctx.controller_connection_gate.lock().unwrap();
            assert!(restore_settings_groups(&ctx, &path, groups).is_err());
        }
        let settings = restore_settings_groups(&ctx, &path, groups).unwrap();
        assert_eq!(settings.active_profile_id, local.active_profile_id);
        assert_eq!(settings.grid_spacing_mm, local.grid_spacing_mm);
        assert_eq!(settings.custom_hotkeys["new"], "Ctrl+N");
        assert_eq!(settings.machine_profiles.len(), 2);
        let added = &settings.machine_profiles[1];
        assert_ne!(added.id, original_id);
        assert_ne!(added.name, "Laser");
        assert!(added.network_camera_url.is_none());
        assert!(!added.home_on_connect && !added.laser_on_when_framing);
        payload.settings.machine_profiles.push(MachineProfile {
            bed_width_mm: -1.,
            ..Default::default()
        });
        write_preference_payload(&path, &payload).unwrap();
        assert!(restore_settings_groups(&ctx, &path, groups).is_err());
        assert_eq!(ctx.settings.lock().unwrap().machine_profiles.len(), 2);
        let imported = import_preferences_from_path(&ctx, &path).unwrap();
        assert_eq!(imported.machine_profiles.len(), 2);
        assert_eq!(imported.grid_spacing_mm, 17.);
    }

    #[test]
    fn preference_import_preserves_excluded_state_and_writes_backup() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.bbprefs");

        let mut imported = AppSettings::default();
        imported.autosave_enabled = false;
        imported.ui_theme = UiTheme::System;
        imported.api_enabled = true;
        imported.api_port = 7000;

        let payload = PreferenceFile {
            format: PREFERENCES_FORMAT.to_string(),
            format_version: PREFERENCES_FORMAT_VERSION.to_string(),
            app_version: "test".to_string(),
            created_at: Utc::now().to_rfc3339(),
            settings: imported,
        };
        fs::write(&path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();

        let mut current = AppSettings::default();
        current.api_port = 4567;
        current.machine_profiles.push(MachineProfile::default());
        current.active_profile_id = Some(current.machine_profiles[0].id);
        let ctx = ServiceContext::with_settings(current.clone());
        let mut events = ctx.events.subscribe();

        let updated = import_preferences_from_path(&ctx, &path).unwrap();

        assert!(!updated.autosave_enabled);
        assert_eq!(updated.ui_theme, UiTheme::System);
        assert_eq!(updated.api_port, 4567);
        assert_eq!(updated.machine_profiles.len(), 1);
        assert_eq!(updated.active_profile_id, current.active_profile_id);
        assert_eq!(persist::list_preferences_backups().unwrap().len(), 1);
        let event: serde_json::Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["type"], "app.preferences.imported");
        assert_eq!(event["payload"]["settings"]["ui_theme"], "system");
    }

    fn settings_named(names: &[&str]) -> AppSettings {
        let mut settings = AppSettings::default();
        for name in names {
            settings.machine_profiles.push(MachineProfile {
                name: (*name).to_string(),
                ..Default::default()
            });
        }
        settings
    }

    /// Write a settings file the way a failed load leaves it: kept aside
    /// under its `unreadable` name.
    fn keep_copy(stamp: &str, contents: &str) -> PathBuf {
        let path = persist::settings_path().unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let kept = path.with_file_name(format!(
            "settings.json.unreadable-{stamp}-00000000-0000-0000-0000-000000000000"
        ));
        fs::write(&kept, contents).unwrap();
        kept
    }

    fn profile_names(settings: &AppSettings) -> Vec<&str> {
        settings
            .machine_profiles
            .iter()
            .map(|profile| profile.name.as_str())
            .collect()
    }

    #[test]
    fn restoring_the_kept_copy_brings_back_its_machine_profiles() {
        let _guard = PersistTestGuard::new();
        let kept_settings = settings_named(&["Diode", "CO2"]);
        let kept = keep_copy(
            "20261201-101500",
            &serde_json::to_string(&kept_settings).unwrap(),
        );
        let current = settings_named(&["Only one left"]);
        persist::save_settings(&current).unwrap();
        let ctx = ServiceContext::with_settings(current);
        let mut events = ctx.events.subscribe();

        let restored = restore_kept_settings(&ctx).unwrap();

        assert_eq!(profile_names(&restored.settings), ["Diode", "CO2"]);
        assert!(restored.notices.is_empty(), "{:?}", restored.notices);
        assert_eq!(
            profile_names(&ctx.settings.lock().unwrap()),
            ["Diode", "CO2"]
        );
        assert_eq!(profile_names(&persist::load_settings()), ["Diode", "CO2"]);
        // The kept copy stays, and the settings it replaced are kept too.
        assert!(kept.exists());
        let replaced: Vec<_> = fs::read_dir(kept.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".replaced-"))
            .collect();
        assert_eq!(replaced.len(), 1);
        let replaced: AppSettings =
            serde_json::from_slice(&fs::read(replaced[0].path()).unwrap()).unwrap();
        assert_eq!(profile_names(&replaced), ["Only one left"]);
        let mut restored_event = None;
        while let Ok(message) = events.try_recv() {
            let event: serde_json::Value = serde_json::from_str(&message).unwrap();
            if event["type"] == "app.settings.restored" {
                restored_event = Some(event);
            }
        }
        let event = restored_event.expect("the restore was not announced");
        assert_eq!(
            event["payload"]["settings"]["machine_profiles"][1]["name"],
            "CO2"
        );
    }

    #[test]
    fn restore_uses_the_most_recently_kept_copy() {
        let _guard = PersistTestGuard::new();
        keep_copy(
            "20261101-090000",
            &serde_json::to_string(&settings_named(&["Older"])).unwrap(),
        );
        keep_copy(
            "20261201-101500",
            &serde_json::to_string(&settings_named(&["Newer"])).unwrap(),
        );
        let ctx = ServiceContext::with_settings(AppSettings::default());

        assert_eq!(
            latest_kept_settings_copy().unwrap().kept_at,
            "2026-12-01T10:15:00Z"
        );
        let restored = restore_kept_settings(&ctx).unwrap();
        assert_eq!(profile_names(&restored.settings), ["Newer"]);
    }

    #[test]
    fn restoring_a_copy_with_an_unreadable_value_names_the_profile_to_check() {
        let _guard = PersistTestGuard::new();
        let mut value = serde_json::to_value(settings_named(&["Diode", "CO2"])).unwrap();
        value["machine_profiles"][1]["transfer_mode"] = json!("future_mode");
        keep_copy("20261201-101500", &value.to_string());
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let restored = restore_kept_settings(&ctx).unwrap();

        assert_eq!(profile_names(&restored.settings), ["Diode", "CO2"]);
        assert_eq!(restored.notices.len(), 1);
        assert!(
            restored.notices[0].starts_with("[machine_profiles_repaired]")
                && restored.notices[0].contains("CO2"),
            "{:?}",
            restored.notices
        );
    }

    #[test]
    fn restore_changes_nothing_when_the_kept_copy_is_not_settings() {
        let _guard = PersistTestGuard::new();
        keep_copy("20261201-101500", "NOT JSON!!!");
        let current = settings_named(&["Only one left"]);
        persist::save_settings(&current).unwrap();
        let ctx = ServiceContext::with_settings(current);

        assert!(restore_kept_settings(&ctx).is_err());

        assert_eq!(
            profile_names(&ctx.settings.lock().unwrap()),
            ["Only one left"]
        );
        assert_eq!(profile_names(&persist::load_settings()), ["Only one left"]);
    }

    #[test]
    fn nothing_to_restore_without_a_kept_copy() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::with_settings(AppSettings::default());

        assert!(latest_kept_settings_copy().is_none());
        let error = restore_kept_settings(&ctx).unwrap_err();
        assert_eq!(error.code, crate::error::ServiceErrorCode::NotFound);
    }

    #[test]
    fn reset_preferences_to_defaults_preserves_excluded_state_and_writes_backup() {
        let _guard = PersistTestGuard::new();
        let mut current = AppSettings::default();
        current.display_unit = DisplayUnit::Inches;
        current.speed_time_unit = SpeedTimeUnit::Seconds;
        current.autosave_enabled = false;
        current.ui_theme = UiTheme::Light;
        current.api_port = 4567;
        current.machine_profiles.push(MachineProfile::default());
        current.active_profile_id = Some(current.machine_profiles[0].id);
        current.image_presets.push(beambench_core::ImagePreset {
            name: "Dither".to_string(),
            adjustments: Default::default(),
        });
        current.export_settings.last_directory = Some("/tmp".to_string());
        current.export_settings.filename_stem = Some("job".to_string());
        let ctx = ServiceContext::with_settings(current.clone());
        let mut events = ctx.events.subscribe();

        let reset = reset_preferences_to_defaults(&ctx).unwrap();

        assert_eq!(reset.display_unit, DisplayUnit::Mm);
        assert_eq!(reset.speed_time_unit, SpeedTimeUnit::Minutes);
        assert!(reset.autosave_enabled);
        assert_eq!(reset.ui_theme, UiTheme::Dark);
        assert_eq!(reset.api_port, 4567);
        assert_eq!(reset.machine_profiles.len(), 1);
        assert_eq!(reset.active_profile_id, current.active_profile_id);
        assert!(reset.image_presets.is_empty());
        assert_eq!(
            reset.export_settings.last_directory.as_deref(),
            Some("/tmp")
        );
        assert_eq!(reset.export_settings.filename_stem.as_deref(), Some("job"));
        assert_eq!(persist::list_preferences_backups().unwrap().len(), 1);
        let event: serde_json::Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["type"], "app.preferences.reset");
        assert_eq!(event["payload"]["settings"]["ui_theme"], "dark");
    }

    #[test]
    fn importing_preferences_keeps_this_computers_galvo_first_use_checks() {
        let record = beambench_core::galvo::GalvoFirstUseRecord { acknowledged: true };
        let mut current = AppSettings::default();
        current.galvo_first_use.set("board-a", record);
        // A file from another computer claims a different board is done.
        let mut imported = AppSettings::default();
        imported.galvo_first_use.set(
            "board-b",
            beambench_core::galvo::GalvoFirstUseRecord {
                acknowledged: true,
                ..Default::default()
            },
        );

        let merged = merge_preferences_settings(&current, imported);

        assert_eq!(merged.galvo_first_use.record("board-a"), record);
        assert!(!merged.galvo_first_use.record("board-b").acknowledged);
    }

    #[test]
    fn invalid_preferences_do_not_create_backup_or_mutate_settings() {
        let _guard = PersistTestGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.bbprefs");
        fs::write(&path, "{ not json").unwrap();
        let ctx = ServiceContext::with_settings(AppSettings::default());

        let err = import_preferences_from_path(&ctx, &path).unwrap_err();

        assert!(err.to_string().contains("parse"));
        assert!(persist::list_preferences_backups().unwrap().is_empty());
        assert!(ctx.settings.lock().unwrap().autosave_enabled);
    }

    #[test]
    fn rejected_preference_reset_leaves_disk_unchanged() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let current = AppSettings {
            autosave_enabled: false,
            ..Default::default()
        };
        persist::save_settings(&current).unwrap();
        let ctx = ServiceContext::with_settings(current);
        ctx.set_settings_applier(|_, _| Err("Injected API binding failure".to_string()))
            .unwrap();
        assert!(reset_preferences_to_defaults(&ctx).is_err());
        assert!(!ctx.settings.lock().unwrap().autosave_enabled);
        assert!(!persist::load_settings().autosave_enabled);
    }

    #[test]
    fn failed_preference_save_reverses_the_applied_settings_change() {
        let _guard = PersistTestGuard::new();
        let current = AppSettings {
            ui_theme: UiTheme::Light,
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(current);
        let changes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let config_dir = persist::config_dir().unwrap();
        let preserved_dir = config_dir.with_extension("rollback-test");
        ctx.set_settings_applier({
            let changes = changes.clone();
            let config_dir = config_dir.clone();
            let preserved_dir = preserved_dir.clone();
            move |previous, candidate| {
                changes
                    .lock()
                    .unwrap()
                    .push((previous.unwrap().ui_theme, candidate.ui_theme));
                if candidate.ui_theme == UiTheme::Dark {
                    // Fail the save after its backup and side effects succeed.
                    // A file cannot be used as a parent directory on any OS.
                    fs::rename(&config_dir, &preserved_dir).unwrap();
                    fs::write(&config_dir, b"not a directory").unwrap();
                }
                Ok(())
            }
        })
        .unwrap();
        let result = reset_preferences_to_defaults(&ctx);
        fs::remove_file(&config_dir).unwrap();
        fs::rename(&preserved_dir, &config_dir).unwrap();
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("Failed to persist imported preferences")
        );
        assert_eq!(ctx.settings.lock().unwrap().ui_theme, UiTheme::Light);
        assert_eq!(
            *changes.lock().unwrap(),
            vec![
                (UiTheme::Light, UiTheme::Dark),
                (UiTheme::Dark, UiTheme::Light),
            ]
        );
    }
}
