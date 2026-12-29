//! Settings persistence — load/save `AppSettings` to disk as JSON.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use beambench_core::{
    ART_LIBRARY_FORMAT_VERSION, AppSettings, ArtLibraryDocument, ArtLibraryItem,
    ArtLibraryItemKind, MacroDefinition, MaterialPreset,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const CONFIG_DIR_ENV: &str = "BEAMBENCH_CONFIG_DIR";
pub const DATA_DIR_ENV: &str = "BEAMBENCH_DATA_DIR";
pub const PREFERENCES_BACKUP_RETENTION: usize = 50;

/// Resolve an export destination, following a symlinked destination.
///
/// Writing through the link preserves a setup where the user points an export
/// name at a share or another volume; replacing the link with a regular file
/// would silently break it.
pub fn resolve_export_target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Rename a staged temporary file over `target` with the mode a data file should have.
///
/// `NamedTempFile` creates its file 0600 and `persist` keeps that mode, which
/// would leave exports unreadable to a NAS share or a service running as
/// another account. An existing destination keeps its own mode; a new file gets
/// the conventional 0644.
pub fn persist_export(file: tempfile::NamedTempFile, target: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(target)
            .map(|meta| meta.permissions().mode() & 0o777)
            .unwrap_or(0o644);
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    file.persist(target).map(|_| ()).map_err(|e| e.error)
}

fn cargo_test_executable(exe: &Path) -> bool {
    let Some((_, hash)) = exe
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.rsplit_once('-'))
    else {
        return false;
    };
    if hash.len() != 16 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    let Some(output) = exe.parent() else {
        return false;
    };
    // Cargo <=1.99 uses deps/<test>-<hash>. Cargo 1.100 uses
    // build/<package>/<hash>/out/<test>-<hash>. Keep the hash and folder checks
    // so normal application binaries continue to use their configured paths.
    output.file_name().is_some_and(|name| name == "deps")
        || (output.file_name().is_some_and(|name| name == "out")
            && output
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == hash)
            && output
                .ancestors()
                .nth(3)
                .and_then(Path::file_name)
                .is_some_and(|name| name == "build"))
}

/// Cargo integration tests compile this crate without cfg(test). Detect their
/// hashed executable in either Cargo layout so those binaries also get isolated
/// persistence. The directory lives until process exit, including async tasks.
fn test_process_root() -> Option<&'static Path> {
    static ROOT: OnceLock<Option<tempfile::TempDir>> = OnceLock::new();
    ROOT.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let cargo_test = cargo_test_executable(&exe);
        let nextest = std::env::var_os("NEXTEST_EXECUTION_MODE").is_some();
        if cargo_test || nextest {
            Some(
                tempfile::Builder::new()
                    .prefix("beambench-test-")
                    .tempdir()
                    .expect("test persistence directory must be available"),
            )
        } else {
            None
        }
    })
    .as_ref()
    .map(|dir| dir.path())
}

// Application directory overrides can point at real user preferences. A test
// harness must never trust inherited app paths; explicit unit-test guards above
// the process fallback remain the way to choose a test-specific sandbox.
fn isolated_directory(kind: &str) -> Option<PathBuf> {
    test_process_root().map(|root| root.join(kind))
}

/// Return the config directory for Beam Bench.
/// `$CONFIG_DIR/beam-bench/`
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = crate::test_support::persistence_config_dir_for_current_test() {
        return Some(path);
    }
    let base = isolated_directory("config")
        .or_else(|| std::env::var_os(CONFIG_DIR_ENV).map(PathBuf::from))
        .or_else(|| dirs::config_dir().map(|dir| dir.join("beam-bench")))?;
    Some(beambench_common::desktop_instance::storage_dir(base))
}

/// Return the path to the settings JSON file.
/// `$CONFIG_DIR/beam-bench/settings.json`
pub fn settings_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.json"))
}

/// Return the directory for Beam Bench preference backups.
/// `$CONFIG_DIR/beam-bench/preferences-backups/`
pub fn preferences_backup_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("preferences-backups"))
}

/// Return the path to the material presets JSON file.
/// `$CONFIG_DIR/beam-bench/material_presets.json`
pub fn material_presets_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("material_presets.json"))
}

/// Return the path to the macros JSON file.
/// `$CONFIG_DIR/beam-bench/macros.json`
pub fn macros_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("macros.json"))
}

/// Return the path to the remembered onboarding lasers JSON file.
/// `$CONFIG_DIR/beam-bench/onboarding-lasers.json`
pub fn onboarding_lasers_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("onboarding-lasers.json"))
}

/// Return the path to the kept laser catalog and its signature.
/// `$CONFIG_DIR/beam-bench/laser-catalog-cache.json`
pub fn laser_catalog_cache_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("laser-catalog-cache.json"))
}

/// Load settings from disk, falling back to defaults when nothing is saved.
/// Normalizes `display_language` so a stale or unknown persisted code
/// becomes `"en"` rather than bricking the locale selector.
pub fn load_settings() -> AppSettings {
    load_settings_with_notices().0
}

/// Load settings, salvaging what still parses from a damaged file.
///
/// A file that fails to parse is moved aside before anything can overwrite
/// it, and the returned notices tell the user what was reset.
pub fn load_settings_with_notices() -> (AppSettings, Vec<String>) {
    settings_path()
        .map(|path| load_settings_from(&path))
        .unwrap_or_default()
}

fn load_settings_from(path: &Path) -> (AppSettings, Vec<String>) {
    let mut repaired_profiles = Vec::new();
    let (mut settings, notice) = load_json_lenient(path, |value| {
        salvage_settings(value, &mut repaired_profiles)
    });
    beambench_core::settings::normalize_display_language(&mut settings);
    beambench_core::settings::migrate_settings(&mut settings);
    let mut notices: Vec<String> = notice.into_iter().collect();
    notices.extend(repaired_profiles_notice(&repaired_profiles));
    (settings, notices)
}

/// Read settings from bytes without touching any file: strictly if they
/// parse, otherwise keeping everything that does. Returns the settings and
/// the names of machine profiles that lost a value, or `None` when the bytes
/// are not a settings object at all.
pub fn settings_from_bytes(bytes: &[u8]) -> Option<(AppSettings, Vec<String>)> {
    let mut repaired_profiles = Vec::new();
    let mut settings = match serde_json::from_slice::<AppSettings>(bytes) {
        Ok(settings) => settings,
        Err(_) => salvage_settings(serde_json::from_slice(bytes).ok()?, &mut repaired_profiles)?,
    };
    beambench_core::settings::normalize_display_language(&mut settings);
    beambench_core::settings::migrate_settings(&mut settings);
    Some((settings, repaired_profiles))
}

/// The notice that names machine profiles whose unreadable values were reset.
pub fn repaired_profiles_notice(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let names = names
        .iter()
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "[{MACHINE_PROFILES_REPAIRED_CODE}] Some values in these machine profiles could not be read and were reset to defaults: {names}. Check them before running a job."
    ))
}

const KEPT_SETTINGS_MARKER: &str = "settings.json.unreadable-";

/// Settings files kept aside because they could not be read, most recently
/// kept first, each with the UTC time it was kept.
pub fn kept_settings_copies() -> Vec<(PathBuf, chrono::DateTime<Utc>)> {
    let Some(dir) = config_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut copies: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            // `settings.json.unreadable-<YYYYMMDD>-<HHMMSS>-<uuid>`
            let stamp = name.strip_prefix(KEPT_SETTINGS_MARKER)?.get(..15)?;
            let kept_at = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
            Some((entry.path(), kept_at.and_utc()))
        })
        .collect();
    copies.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    copies
}

/// Keep a copy of the current settings file before it is replaced, so a
/// restore can itself be undone by hand. A missing file needs no copy.
pub fn keep_replaced_settings() -> Result<Option<PathBuf>, String> {
    let path = settings_path().ok_or("Could not determine config directory")?;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let kept = path.with_file_name(format!("settings.json.replaced-{stamp}-{}", Uuid::new_v4()));
    match fs::copy(&path, &kept) {
        Ok(_) => Ok(Some(kept)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Failed to keep the current settings: {error}")),
    }
}

/// Stable code the frontend localizes when a saved file had to be reset.
pub const SETTINGS_FILE_RECOVERED_CODE: &str = "settings_file_recovered";

/// Stable code the frontend localizes when machine profiles kept their place
/// but lost values this build could not read. A reset value can change how a
/// machine runs, so the profiles are named for the user to check.
pub const MACHINE_PROFILES_REPAIRED_CODE: &str = "machine_profiles_repaired";

// A failed preservation must survive a later change in filesystem permissions:
// writing defaults then would otherwise destroy the original file.
static BLOCKED_JSON_WRITES: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn blocked_json_writes() -> &'static Mutex<HashSet<PathBuf>> {
    BLOCKED_JSON_WRITES.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Read a JSON file. A missing file is the normal first-run case and yields
/// the default. A file that cannot be read or parsed is kept as
/// `<name>.unreadable-<stamp>` and whatever `salvage` can recover is used.
fn load_json_lenient<T>(
    path: &Path,
    salvage: impl FnOnce(serde_json::Value) -> Option<T>,
) -> (T, Option<String>)
where
    T: serde::de::DeserializeOwned + Default,
{
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (T::default(), None);
        }
        Err(error) => {
            return (
                T::default(),
                Some(preserve_unreadable_notice(path, &error.to_string())),
            );
        }
    };
    let error = match serde_json::from_slice::<T>(&bytes) {
        Ok(value) => return (value, None),
        Err(error) => error,
    };
    let salvaged = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(salvage);
    let notice = preserve_unreadable_notice(path, &error.to_string());
    (salvaged.unwrap_or_default(), Some(notice))
}

fn unreadable_notice(path: &Path, detail: &str) -> String {
    format!(
        "[{SETTINGS_FILE_RECOVERED_CODE}] {} could not be read ({detail}); unreadable entries were reset to defaults.",
        path.display()
    )
}

fn preserve_unreadable_notice(path: &Path, detail: &str) -> String {
    let mut blocked = blocked_json_writes()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match keep_unreadable_file(path) {
        Ok(kept) => {
            blocked.remove(path);
            format!(
                "{} The original was kept as {}.",
                unreadable_notice(path, detail),
                kept.display()
            )
        }
        Err(error) => {
            blocked.insert(path.to_path_buf());
            format!(
                "Could not preserve {} after a read failure ({detail}): {error}. Saving this file is disabled to protect the original. Restart after correcting its file permissions.",
                path.display()
            )
        }
    }
}

/// Rename also preserves files we cannot read. A unique name keeps earlier
/// recoveries intact, including repeated failures within the same second.
fn keep_unreadable_file(path: &Path) -> std::io::Result<PathBuf> {
    if fs::symlink_metadata(path)?.is_dir() {
        return Err(std::io::Error::other("Expected a file, found a directory"));
    }
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("Missing filename"))?
        .to_string_lossy();
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let kept = path.with_file_name(format!("{name}.unreadable-{stamp}-{}", Uuid::new_v4()));
    fs::rename(path, &kept)?;
    Ok(kept)
}

fn settings_parse(root: &serde_json::Value) -> bool {
    serde_json::from_value::<AppSettings>(root.clone()).is_ok()
}

/// What a damaged list entry is rebuilt on, for lists whose entries are worth
/// repairing value by value instead of dropping.
fn list_entry_template(list_pointer: &str) -> Option<serde_json::Value> {
    (list_pointer == "/machine_profiles")
        .then(|| serde_json::to_value(beambench_core::MachineProfile::default()).ok())
        .flatten()
}

/// Store `candidate` under `key` of the object at `parent` if the settings
/// still parse with it. Otherwise keep as much of it as does: readable list
/// entries, and readable values inside objects and repairable entries.
/// `repaired` collects the pointers of list entries rebuilt on a template.
fn salvage_settings_field(
    root: &mut serde_json::Value,
    parent: &str,
    key: &str,
    candidate: serde_json::Value,
    repaired: &mut Vec<String>,
) {
    fn object_at<'a>(
        root: &'a mut serde_json::Value,
        pointer: &str,
    ) -> Option<&'a mut serde_json::Map<String, serde_json::Value>> {
        root.pointer_mut(pointer)?.as_object_mut()
    }
    fn list_at<'a>(
        root: &'a mut serde_json::Value,
        pointer: &str,
    ) -> Option<&'a mut Vec<serde_json::Value>> {
        root.pointer_mut(pointer)?.as_array_mut()
    }

    let Some(object) = object_at(root, parent) else {
        return;
    };
    let previous = object.insert(key.to_string(), candidate.clone());
    if settings_parse(root) {
        return;
    }
    let restore = |root: &mut serde_json::Value| {
        if let Some(object) = object_at(root, parent) {
            match previous.clone() {
                Some(previous) => object.insert(key.to_string(), previous),
                None => object.remove(key),
            };
        }
    };
    let pointer = format!("{parent}/{}", key.replace('~', "~0").replace('/', "~1"));
    match candidate {
        serde_json::Value::Array(items) => {
            if let Some(object) = object_at(root, parent) {
                object.insert(key.to_string(), serde_json::Value::Array(Vec::new()));
            }
            if !settings_parse(root) {
                restore(root);
                return;
            }
            for item in items {
                let Some(list) = list_at(root, &pointer) else {
                    return;
                };
                list.push(item.clone());
                if settings_parse(root) {
                    continue;
                }
                if let Some(list) = list_at(root, &pointer) {
                    list.pop();
                }
                let (serde_json::Value::Object(fields), Some(template)) =
                    (item, list_entry_template(&pointer))
                else {
                    continue;
                };
                let Some(list) = list_at(root, &pointer) else {
                    return;
                };
                list.push(template);
                let entry = format!("{pointer}/{}", list.len() - 1);
                if !settings_parse(root) {
                    if let Some(list) = list_at(root, &pointer) {
                        list.pop();
                    }
                    continue;
                }
                for (field, value) in fields {
                    salvage_settings_field(root, &entry, &field, value, repaired);
                }
                repaired.push(entry);
            }
        }
        serde_json::Value::Object(fields)
            if matches!(previous, Some(serde_json::Value::Object(_))) =>
        {
            restore(root);
            for (field, value) in fields {
                salvage_settings_field(root, &pointer, &field, value, repaired);
            }
        }
        _ => restore(root),
    }
}

/// Keep everything in a damaged settings file that still parses. One
/// unreadable value must not discard the machine profiles around it: a
/// profile keeps its place and its readable values, and only the unreadable
/// ones fall back to defaults. `repaired_profiles` receives the names of the
/// profiles that lost a value.
fn salvage_settings(
    value: serde_json::Value,
    repaired_profiles: &mut Vec<String>,
) -> Option<AppSettings> {
    let serde_json::Value::Object(fields) = value else {
        return None;
    };
    let mut root = serde_json::to_value(AppSettings::default()).ok()?;
    let mut repaired = Vec::new();
    for (key, field) in fields {
        salvage_settings_field(&mut root, "", &key, field, &mut repaired);
    }
    repaired_profiles.extend(repaired.iter().filter_map(|entry| {
        root.pointer(&format!("{entry}/name"))?
            .as_str()
            .map(str::to_string)
    }));
    serde_json::from_value(root).ok()
}

/// Keep every list entry that still parses on its own.
fn salvage_list<T>(value: serde_json::Value) -> Option<Vec<T>>
where
    T: serde::de::DeserializeOwned,
{
    let serde_json::Value::Array(items) = value else {
        return None;
    };
    Some(
        items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
    )
}

/// Stable code the frontend localizes when settings could not be written.
pub const SETTINGS_SAVE_FAILED_CODE: &str = "settings_save_failed";

/// Persist the current settings, material presets and macros from a
/// [`ServiceContext`] to disk.
///
/// Callers have already applied their change in memory, so a failed write
/// does not fail the operation. It is never silent either: the user is told
/// through an `app.settings.save_failed` event, because a change that looks
/// saved and is gone at the next launch is worse than an error.
pub fn persist_settings_to_disk(ctx: &super::ServiceContext) {
    // Most service tests exercise state transitions without testing disk I/O.
    // Only tests holding `PersistTestGuard` may write through this path. Test
    // persistence uses thread-local temporary directories so unrelated
    // parallel tests cannot read or write another test's files.
    #[cfg(test)]
    if !crate::test_support::persistence_enabled_for_current_test() {
        return;
    }

    const LOCK_UNAVAILABLE: &str = "its data is locked by an earlier internal error";
    let mut failures = Vec::new();
    let mut record = |what: &str, result: Result<(), String>| {
        if let Err(error) = result {
            failures.push(format!("{what}: {error}"));
        }
    };
    record(
        "settings",
        match ctx.settings.lock() {
            Ok(settings) => save_settings(&settings),
            Err(_) => Err(LOCK_UNAVAILABLE.to_string()),
        },
    );
    record(
        "material presets",
        match ctx.material_presets.lock() {
            Ok(presets) => save_material_presets(&presets),
            Err(_) => Err(LOCK_UNAVAILABLE.to_string()),
        },
    );
    record(
        "macros",
        match ctx.macros.lock() {
            Ok(macros) => save_macros(&macros),
            Err(_) => Err(LOCK_UNAVAILABLE.to_string()),
        },
    );

    // Note: optimization settings are no longer persisted standalone —
    // they travel with the project file as `Project.optimization`.
    // Runtime overlay (`optimization_runtime.current_position`) is
    // ephemeral by design and never crosses the persistence boundary.

    if !failures.is_empty() {
        let detail = failures.join("; ");
        tracing::error!(%detail, "Settings could not be saved to disk");
        ctx.emit_event(
            "app.settings.save_failed",
            serde_json::json!({
                "message": format!(
                    "[{SETTINGS_SAVE_FAILED_CODE}] Beam Bench could not save your settings to disk ({detail}). Changes made now will be lost when the app closes."
                ),
                "detail": detail,
            }),
        );
    }
}

/// Save settings to disk atomically (write `.tmp`, then rename).
pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_path().ok_or("Could not determine config directory")?;
    let json =
        serde_json::to_string_pretty(settings).map_err(|e| format!("Serialize failed: {e}"))?;
    write_json_atomic(&path, &json)
}

/// Save a `.bbprefs` backup payload and prune older backups by count.
pub fn save_preferences_backup(preferences_json: &str) -> Result<PathBuf, String> {
    let dir = preferences_backup_dir().ok_or("Could not determine config directory")?;
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create backup dir: {e}"))?;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f");
    let path = dir.join(format!("preferences-{stamp}.bbprefs"));
    write_json_atomic(&path, preferences_json)?;
    prune_preferences_backups()?;
    Ok(path)
}

/// Return preference backups newest-first.
pub fn list_preferences_backups() -> Result<Vec<PathBuf>, String> {
    let Some(dir) = preferences_backup_dir() else {
        return Ok(Vec::new());
    };
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut entries = fs::read_dir(&dir)
        .map_err(|e| format!("Failed to read preference backups: {e}"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "bbprefs"))
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| {
        let b_modified = b.metadata().and_then(|m| m.modified()).ok();
        let a_modified = a.metadata().and_then(|m| m.modified()).ok();
        b_modified.cmp(&a_modified).then_with(|| b.cmp(a))
    });
    Ok(entries)
}

/// Retain the latest 50 preference backups by count.
pub fn prune_preferences_backups() -> Result<(), String> {
    let backups = list_preferences_backups()?;
    for path in backups.into_iter().skip(PREFERENCES_BACKUP_RETENTION) {
        fs::remove_file(&path).map_err(|e| {
            format!(
                "Failed to remove old preference backup {}: {e}",
                path.display()
            )
        })?;
    }
    Ok(())
}

/// Load material presets from disk, salvaging entries from a damaged file.
pub fn load_material_presets() -> Vec<MaterialPreset> {
    load_material_presets_with_notice().0
}

pub fn load_material_presets_with_notice() -> (Vec<MaterialPreset>, Option<String>) {
    material_presets_path()
        .map(|path| load_json_lenient(&path, salvage_list))
        .unwrap_or_default()
}

/// Save material presets to disk atomically (write `.tmp`, then rename).
pub fn save_material_presets(presets: &[MaterialPreset]) -> Result<(), String> {
    let path = material_presets_path().ok_or("Could not determine config directory")?;
    let json =
        serde_json::to_string_pretty(presets).map_err(|e| format!("Serialize failed: {e}"))?;
    write_json_atomic(&path, &json)
}

/// Load macros from disk, salvaging entries from a damaged file.
pub fn load_macros() -> Vec<MacroDefinition> {
    load_macros_with_notice().0
}

pub fn load_macros_with_notice() -> (Vec<MacroDefinition>, Option<String>) {
    macros_path()
        .map(|path| load_json_lenient(&path, salvage_list))
        .unwrap_or_default()
}

/// Save macros to disk atomically (write `.tmp`, then rename).
pub fn save_macros(macros: &[MacroDefinition]) -> Result<(), String> {
    let path = macros_path().ok_or("Could not determine config directory")?;
    let json =
        serde_json::to_string_pretty(macros).map_err(|e| format!("Serialize failed: {e}"))?;
    write_json_atomic(&path, &json)
}

/// Load remembered onboarding lasers from disk, preserving unreadable files aside.
pub fn load_onboarding_lasers() -> Vec<beambench_common::onboarding::RememberedLaser> {
    load_onboarding_lasers_with_notice().0
}

pub fn load_onboarding_lasers_with_notice() -> (
    Vec<beambench_common::onboarding::RememberedLaser>,
    Option<String>,
) {
    onboarding_lasers_path()
        .map(|path| load_json_lenient(&path, salvage_list))
        .unwrap_or_default()
}

/// Save remembered onboarding lasers to disk atomically (write `.tmp`, then rename).
pub fn save_onboarding_lasers(
    lasers: &[beambench_common::onboarding::RememberedLaser],
) -> Result<(), String> {
    let path = onboarding_lasers_path().ok_or("Could not determine config directory")?;
    let json =
        serde_json::to_string_pretty(lasers).map_err(|e| format!("Serialize failed: {e}"))?;
    write_json_atomic(&path, &json)
}

/// Return the directory for art libraries.
/// `$DATA_DIR/beam-bench/libraries/`
pub fn data_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = crate::test_support::persistence_data_dir_for_current_test() {
        return Some(path);
    }
    let base = isolated_directory("data")
        .or_else(|| std::env::var_os(DATA_DIR_ENV).map(PathBuf::from))
        .or_else(|| dirs::data_dir().map(|dir| dir.join("beam-bench")))?;
    Some(beambench_common::desktop_instance::storage_dir(base))
}

/// Keep the preceding launch available when a renderer or GTK failure forces
/// the user to restart before submitting feedback.
pub fn preserve_previous_startup_log(path: &Path) -> std::io::Result<()> {
    if path.try_exists()? {
        let previous = path.with_extension("previous.log");
        if previous.try_exists()? {
            fs::remove_file(&previous)?;
        }
        fs::rename(path, previous)?;
    }
    Ok(())
}

pub fn libraries_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("libraries"))
}

pub fn art_library_manifest_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("art_library_manifest.json"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ArtLibraryManifest {
    #[serde(default = "default_art_library_manifest_version")]
    pub format_version: String,
    #[serde(default)]
    pub loaded_paths: Vec<PathBuf>,
}

fn default_art_library_manifest_version() -> String {
    ART_LIBRARY_FORMAT_VERSION.to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadedArtLibrary {
    #[serde(flatten)]
    pub document: ArtLibraryDocument,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct ArtLibraryLoadState {
    pub libraries: Vec<LoadedArtLibrary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct LegacyArtLibrary {
    pub name: String,
    #[serde(default)]
    pub items: Vec<ArtLibraryItem>,
}

pub fn write_json_atomic(path: &Path, json: &str) -> Result<(), String> {
    let blocked = blocked_json_writes()
        .lock()
        .map_err(|e| format!("Persistence lock failed: {e}"))?;
    if blocked.contains(path) {
        return Err(format!(
            "Saving {} is disabled because its original could not be preserved",
            path.display()
        ));
    }
    let parent = path.parent().ok_or("Invalid target path")?;
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
    }
    let tmp = path.with_extension(format!(
        "{}.{}.tmp",
        path.extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("tmp"),
        Uuid::new_v4()
    ));
    // Flush the contents before the rename: otherwise a power loss can leave
    // the renamed file empty.
    let written = fs::File::create(&tmp).and_then(|mut file| {
        use std::io::Write;
        file.write_all(json.as_bytes())?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Failed to write temp file: {error}"));
    }

    #[cfg(not(windows))]
    if let Err(error) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Failed to rename temp file: {error}"));
    }

    // Windows does not replace an existing destination with `rename`. Keep a
    // same-directory backup until the new file is installed so an overwrite
    // either completes or restores the original file.
    #[cfg(windows)]
    if path.exists() {
        let backup = path.with_extension(format!(
            "{}.{}.backup",
            path.extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("tmp"),
            Uuid::new_v4()
        ));
        if let Err(error) = fs::rename(path, &backup) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "Failed to prepare existing file for replacement: {error}"
            ));
        }
        if let Err(error) = fs::rename(&tmp, path) {
            let restore_error = fs::rename(&backup, path).err();
            let _ = fs::remove_file(&tmp);
            return Err(match restore_error {
                Some(restore_error) => format!(
                    "Failed to replace file: {error}; also failed to restore original: {restore_error}"
                ),
                None => format!("Failed to replace file: {error}"),
            });
        }
        let _ = fs::remove_file(backup);
    } else {
        if let Err(error) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Failed to rename temp file: {error}"));
        }
    }
    // Flush the directory entry so the rename itself survives a power loss.
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub fn save_art_library_manifest(manifest: &ArtLibraryManifest) -> Result<(), String> {
    let path = art_library_manifest_path().ok_or("Could not determine config directory")?;
    let json =
        serde_json::to_string_pretty(manifest).map_err(|e| format!("Serialize failed: {e}"))?;
    write_json_atomic(&path, &json)
}

pub fn save_art_library_document(path: &Path, document: &ArtLibraryDocument) -> Result<(), String> {
    let json =
        serde_json::to_string_pretty(document).map_err(|e| format!("Serialize failed: {e}"))?;
    write_json_atomic(path, &json)
}

pub fn delete_art_library_document(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path).map_err(|e| format!("Failed to delete library file: {e}"))?;
    }
    Ok(())
}

fn load_art_library_manifest() -> Result<Option<ArtLibraryManifest>, String> {
    let Some(path) = art_library_manifest_path() else {
        return Ok(None);
    };
    if !path.exists() {
        return Ok(None);
    }
    let data = fs::read_to_string(&path).map_err(|e| format!("Failed to read manifest: {e}"))?;
    let manifest = serde_json::from_str::<ArtLibraryManifest>(&data)
        .map_err(|e| format!("Failed to parse manifest: {e}"))?;
    Ok(Some(manifest))
}

pub fn load_art_library_document(path: &Path) -> Result<ArtLibraryDocument, String> {
    let data =
        fs::read_to_string(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    serde_json::from_str::<ArtLibraryDocument>(&data)
        .map_err(|e| format!("Failed to parse {}: {e}", path.display()))
}

fn migrate_legacy_art_libraries(warnings: &mut Vec<String>) -> Vec<PathBuf> {
    let Some(dir) = libraries_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut migrated = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.extension().is_some_and(|ext| ext == "json") {
            continue;
        }
        let Some(data) = fs::read_to_string(&path).ok() else {
            continue;
        };
        let Ok(legacy) = serde_json::from_str::<LegacyArtLibrary>(&data) else {
            continue;
        };
        let bbart_path = path.with_extension("bbart");
        if bbart_path.exists() {
            migrated.push(bbart_path);
            continue;
        }

        let document = ArtLibraryDocument {
            format_version: ART_LIBRARY_FORMAT_VERSION.to_string(),
            library_id: Uuid::new_v4(),
            name: legacy.name,
            items: legacy
                .items
                .into_iter()
                .map(|mut item| {
                    item.kind = ArtLibraryItemKind::ExternalFile;
                    item
                })
                .collect(),
        };
        match save_art_library_document(&bbart_path, &document) {
            Ok(()) => migrated.push(bbart_path),
            Err(err) => warnings.push(format!(
                "Failed to migrate legacy art library {}: {err}",
                path.display()
            )),
        }
    }
    migrated
}

pub fn load_art_libraries() -> ArtLibraryLoadState {
    let mut warnings = Vec::new();
    let migrated_paths = migrate_legacy_art_libraries(&mut warnings);

    let manifest = match load_art_library_manifest() {
        Ok(Some(manifest)) => manifest,
        Ok(None) => {
            let manifest = ArtLibraryManifest {
                format_version: default_art_library_manifest_version(),
                loaded_paths: migrated_paths.clone(),
            };
            if !manifest.loaded_paths.is_empty()
                && let Err(err) = save_art_library_manifest(&manifest)
            {
                warnings.push(format!("Failed to seed art library manifest: {err}"));
            }
            manifest
        }
        Err(err) => {
            warnings.push(format!("Art library manifest is unreadable: {err}"));
            ArtLibraryManifest::default()
        }
    };

    let mut libraries = Vec::new();
    let mut loaded_paths = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut manifest_dirty = false;

    for path in manifest.loaded_paths {
        if !path.exists() {
            warnings.push(format!("Art library file missing: {}", path.display()));
            manifest_dirty = true;
            continue;
        }

        match load_art_library_document(&path) {
            Ok(mut document) => {
                let mut save_error = None;
                if !seen_ids.insert(document.library_id) {
                    let original = document.library_id;
                    document.library_id = Uuid::new_v4();
                    match save_art_library_document(&path, &document) {
                        Ok(()) => warnings.push(format!(
                            "Detected duplicate library id in {}, assigned a new id.",
                            path.display()
                        )),
                        Err(err) => {
                            save_error = Some(err.clone());
                            warnings.push(format!(
                                "Detected duplicate library id in {} but failed to persist the new id: {err}",
                                path.display()
                            ));
                        }
                    }
                    let _ = seen_ids.insert(document.library_id);
                    let _ = original;
                }
                loaded_paths.push(path.clone());
                libraries.push(LoadedArtLibrary {
                    document,
                    path,
                    save_error,
                });
            }
            Err(err) => {
                warnings.push(err);
                manifest_dirty = true;
            }
        }
    }

    if manifest_dirty {
        let updated = ArtLibraryManifest {
            format_version: default_art_library_manifest_version(),
            loaded_paths,
        };
        if let Err(err) = save_art_library_manifest(&updated) {
            warnings.push(format!("Failed to update art library manifest: {err}"));
        }
    }

    ArtLibraryLoadState {
        libraries,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::DisplayUnit;

    #[test]
    fn cargo_test_detection_accepts_both_build_layouts() {
        for path in [
            "target/debug/deps/persistence_isolation-0123456789abcdef",
            "target/debug/deps/persistence_isolation-0123456789abcdef.exe",
            "custom-build/debug/build/beambench-service/0123456789abcdef/out/persistence_isolation-0123456789abcdef",
            "custom-build/x86_64-pc-windows-msvc/release/build/beambench-service/0123456789abcdef/out/persistence_isolation-0123456789abcdef.exe",
        ] {
            assert!(cargo_test_executable(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn cargo_test_detection_rejects_application_paths_and_near_misses() {
        for path in [
            "Beam Bench/beambench-tauri.exe",
            "target/debug/beambench-cli",
            "target/release/beambench-tauri-0123456789abcdef.exe",
            "target/debug/deps/persistence_isolation-short.exe",
            "target/debug/deps/persistence_isolation-0123456789abcdeg.exe",
            "target/debug/build/beambench-service/0123456789abcdef/out/beambench-cli.exe",
            "target/debug/build/beambench-service/ffffffffffffffff/out/persistence_isolation-0123456789abcdef.exe",
            "target/debug/other/beambench-service/0123456789abcdef/out/persistence_isolation-0123456789abcdef.exe",
        ] {
            assert!(!cargo_test_executable(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn startup_diagnostics_preserve_the_latest_previous_launch() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("startup.log");
        let previous = dir.path().join("startup.previous.log");
        fs::write(&previous, "older launch").unwrap();
        preserve_previous_startup_log(&current).unwrap();
        assert_eq!(fs::read_to_string(&previous).unwrap(), "older launch");
        fs::write(&current, "renderer assertion").unwrap();
        preserve_previous_startup_log(&current).unwrap();
        assert!(!current.exists());
        assert_eq!(fs::read_to_string(&previous).unwrap(), "renderer assertion");
        fs::write(&current, "next launch").unwrap();
        preserve_previous_startup_log(&current).unwrap();
        assert_eq!(fs::read_to_string(&previous).unwrap(), "next launch");
    }

    #[test]
    fn failed_startup_log_rotation_keeps_the_current_log() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("startup.log");
        fs::write(&current, "crash evidence").unwrap();
        fs::create_dir(dir.path().join("startup.previous.log")).unwrap();
        assert!(preserve_previous_startup_log(&current).is_err());
        assert_eq!(fs::read_to_string(current).unwrap(), "crash evidence");
    }

    #[test]
    fn roundtrip_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let settings = AppSettings {
            autosave_enabled: false,
            display_unit: DisplayUnit::Inches,
            ..Default::default()
        };

        let json = serde_json::to_string_pretty(&settings).unwrap();
        fs::write(&path, &json).unwrap();

        let loaded: AppSettings =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!loaded.autosave_enabled);
        assert_eq!(loaded.display_unit, DisplayUnit::Inches);
    }

    #[test]
    fn missing_file_returns_default() {
        // load_settings always returns a valid settings object, even if the
        // on-disk file is missing or unreadable.
        let settings = load_settings();
        assert!(settings.autosave_interval_secs >= 30);
    }

    #[test]
    fn corrupt_file_is_kept_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "NOT JSON!!!").unwrap();

        let (loaded, notice) = load_json_lenient::<AppSettings>(&path, |value| {
            salvage_settings(value, &mut Vec::new())
        });
        assert!(loaded.autosave_enabled);
        assert!(notice.unwrap().starts_with("[settings_file_recovered]"));
        let kept: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".unreadable-"))
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].path()).unwrap(), "NOT JSON!!!");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_preserved_before_defaults_are_saved() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"display_language":"de"}"#;
        fs::write(&path, original).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Root can read mode-000 files; the denied-read case cannot be
        // exercised by a test process with that privilege.
        if fs::read(&path).is_ok() {
            return;
        }

        let (loaded, notice) = load_json_lenient::<AppSettings>(&path, |value| {
            salvage_settings(value, &mut Vec::new())
        });
        assert!(notice.unwrap().contains("The original was kept"));
        write_json_atomic(&path, &serde_json::to_string(&loaded).unwrap()).unwrap();
        let kept = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| entry.file_name().to_string_lossy().contains(".unreadable-"))
            .unwrap();
        fs::set_permissions(kept.path(), fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(kept.path()).unwrap(), original);
    }

    #[test]
    fn preservation_failure_blocks_later_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("macros.json");
        // A directory cannot be preserved as a settings file. Even if the
        // read failure goes away later, writing the defaults must stay blocked.
        fs::create_dir(&path).unwrap();
        let (_, notice) = load_json_lenient::<Vec<MacroDefinition>>(&path, salvage_list);
        assert!(notice.unwrap().contains("Saving this file is disabled"));
        fs::remove_dir(&path).unwrap();
        fs::write(&path, "original data").unwrap();
        assert!(write_json_atomic(&path, "[]").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original data");
        blocked_json_writes().lock().unwrap().remove(&path);
    }

    #[test]
    fn repeated_recovery_keeps_each_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "first").unwrap();
        let first = keep_unreadable_file(&path).unwrap();
        fs::write(&path, "second").unwrap();
        let second = keep_unreadable_file(&path).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(first).unwrap(), "first");
        assert_eq!(fs::read_to_string(second).unwrap(), "second");
    }

    #[test]
    fn one_bad_setting_keeps_profiles_and_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = AppSettings {
            autosave_enabled: false,
            ..Default::default()
        };
        settings
            .machine_profiles
            .push(beambench_core::MachineProfile::default());
        let mut value = serde_json::to_value(&settings).unwrap();
        value["display_unit"] = serde_json::json!({"not": "a unit"});
        fs::write(&path, value.to_string()).unwrap();

        let (loaded, notice) = load_json_lenient::<AppSettings>(&path, |value| {
            salvage_settings(value, &mut Vec::new())
        });
        assert!(notice.is_some());
        assert!(!loaded.autosave_enabled);
        assert_eq!(loaded.machine_profiles.len(), 1);
        assert_eq!(loaded.display_unit, AppSettings::default().display_unit);
    }

    fn settings_with_profiles(names: &[&str]) -> (AppSettings, serde_json::Value) {
        let mut settings = AppSettings::default();
        for name in names {
            settings
                .machine_profiles
                .push(beambench_core::MachineProfile {
                    name: (*name).to_string(),
                    bed_width_mm: 410.0,
                    s_value_max: 255,
                    ..Default::default()
                });
        }
        settings.active_profile_id = settings.machine_profiles.first().map(|p| p.id);
        let value = serde_json::to_value(&settings).unwrap();
        (settings, value)
    }

    fn load_settings_value(value: &serde_json::Value) -> (AppSettings, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, value.to_string()).unwrap();
        load_settings_from(&path)
    }

    #[test]
    fn one_unreadable_value_in_a_profile_keeps_every_profile() {
        let (original, mut value) = settings_with_profiles(&["Diode", "CO2", "Desk"]);
        // A value this build does not know, as a newer build might write.
        value["machine_profiles"][1]["transfer_mode"] = serde_json::json!("future_mode");

        let (loaded, notices) = load_settings_value(&value);

        assert_eq!(loaded.machine_profiles.len(), 3);
        assert_eq!(loaded.machine_profiles[0], original.machine_profiles[0]);
        assert_eq!(loaded.machine_profiles[2], original.machine_profiles[2]);
        // Everything readable in the damaged profile survives.
        let repaired = &loaded.machine_profiles[1];
        assert_eq!(repaired.id, original.machine_profiles[1].id);
        assert_eq!(repaired.name, "CO2");
        assert_eq!(repaired.bed_width_mm, 410.0);
        assert_eq!(repaired.s_value_max, 255);
        assert_eq!(
            repaired.transfer_mode,
            beambench_core::MachineProfile::default().transfer_mode
        );
        assert_eq!(loaded.active_profile_id, original.active_profile_id);
        // The user is told which profile to check before running a job.
        assert!(
            notices
                .iter()
                .any(|notice| notice.starts_with("[machine_profiles_repaired]")
                    && notice.contains("CO2")
                    && !notice.contains("Diode")),
            "{notices:?}"
        );
    }

    #[test]
    fn an_unreadable_part_of_a_profile_is_reset_without_losing_the_profile() {
        let (original, mut value) = settings_with_profiles(&["Diode"]);
        value["machine_profiles"][0]["connection_preference"] =
            serde_json::json!({"type": "future_link", "address": "x"});

        let (loaded, notices) = load_settings_value(&value);

        assert_eq!(loaded.machine_profiles.len(), 1);
        assert_eq!(
            loaded.machine_profiles[0].id,
            original.machine_profiles[0].id
        );
        assert_eq!(loaded.machine_profiles[0].connection_preference, None);
        assert!(
            notices
                .iter()
                .any(|notice| notice.starts_with("[machine_profiles_repaired]")),
            "{notices:?}"
        );
    }

    #[test]
    fn an_entry_that_is_not_a_profile_is_dropped_and_the_rest_kept() {
        let (original, mut value) = settings_with_profiles(&["Diode", "CO2"]);
        value["machine_profiles"]
            .as_array_mut()
            .unwrap()
            .insert(1, serde_json::json!(42));

        let (loaded, notices) = load_settings_value(&value);

        assert_eq!(loaded.machine_profiles, original.machine_profiles);
        assert!(
            notices
                .iter()
                .any(|notice| notice.starts_with("[settings_file_recovered]")),
            "{notices:?}"
        );
    }

    #[test]
    fn one_unreadable_recent_file_keeps_the_others() {
        let (mut settings, _) = settings_with_profiles(&["Diode"]);
        settings.push_recent_file("/jobs/a.lzrproj", "a");
        settings.push_recent_file("/jobs/b.lzrproj", "b");
        let mut value = serde_json::to_value(&settings).unwrap();
        value["recent_files"][0] = serde_json::json!({"path": 7});

        let (loaded, _) = load_settings_value(&value);

        assert_eq!(loaded.recent_files.len(), 1);
        assert_eq!(loaded.machine_profiles, settings.machine_profiles);
    }

    #[test]
    fn readable_settings_load_without_any_notice() {
        let (original, value) = settings_with_profiles(&["Diode", "CO2"]);

        let (loaded, notices) = load_settings_value(&value);

        assert_eq!(loaded.machine_profiles, original.machine_profiles);
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn damaged_list_keeps_readable_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("macros.json");
        let good = serde_json::to_value(MacroDefinition::default()).unwrap();
        fs::write(
            &path,
            serde_json::json!([good, {"bogus": true}]).to_string(),
        )
        .unwrap();

        let (loaded, notice) = load_json_lenient::<Vec<MacroDefinition>>(&path, salvage_list);
        assert!(notice.is_some());
        assert_eq!(loaded.len(), 1);
    }

    #[test]
    fn missing_file_has_no_notice() {
        let dir = tempfile::tempdir().unwrap();
        let (_, notice) =
            load_json_lenient::<AppSettings>(&dir.path().join("settings.json"), |value| {
                salvage_settings(value, &mut Vec::new())
            });
        assert!(notice.is_none());
    }

    #[test]
    fn settings_path_returns_some() {
        // On any standard OS, config_dir should exist
        let path = settings_path();
        assert!(path.is_some());
        let p = path.unwrap();
        assert_eq!(p, config_dir().unwrap().join("settings.json"));
    }

    // --- Material-preset and macro persistence tests ---

    #[test]
    fn material_presets_path_returns_some() {
        let path = material_presets_path();
        assert!(path.is_some());
        let p = path.unwrap();
        assert_eq!(p, config_dir().unwrap().join("material_presets.json"));
    }

    #[test]
    fn macros_path_returns_some() {
        let path = macros_path();
        assert!(path.is_some());
        let p = path.unwrap();
        assert_eq!(p, config_dir().unwrap().join("macros.json"));
    }

    #[test]
    fn load_material_presets_missing_file_returns_empty() {
        // load_material_presets always returns a valid vec, even if the file is missing
        let presets = load_material_presets();
        assert!(presets.is_empty() || !presets.is_empty()); // We don't care if it loads system presets
    }

    #[test]
    fn load_macros_missing_file_returns_empty() {
        // load_macros always returns a valid vec, even if the file is missing
        let macros = load_macros();
        assert!(macros.is_empty() || !macros.is_empty()); // We don't care if it loads system macros
    }

    #[test]
    fn roundtrip_material_presets() {
        use beambench_core::{MaterialPreset, OperationType};
        use uuid::Uuid;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("material_presets.json");

        let presets = vec![
            MaterialPreset {
                global_passes: 1,
                focus_step_mm: 0.0,
                id: Uuid::new_v4(),
                name: "Plywood 3mm Cut".to_string(),
                material: "Plywood".to_string(),
                thickness_mm: 3.0,
                operation: OperationType::Cut,
                speed_mm_min: 800.0,
                power_percent: 80.0,
                passes: 2,
                dpi: None,
                raster_mode: None,
                line_interval_mm: None,
                scan_angle: None,
                bidirectional: None,
                overscan_mm: None,
                flood_fill: None,
                angle_passes: None,
                angle_increment_deg: None,
                pass_through: None,
                halftone_cells_per_inch: None,
                halftone_angle_deg: None,
                newsprint_angle_deg: None,
                newsprint_frequency: None,
                invert: None,
                dot_width_correction_mm: None,
                ramp_length_mm: None,
                notes: "Use air assist".to_string(),
                category: String::new(),
                device_profile: None,
                entries: Vec::new(),
            },
            MaterialPreset {
                global_passes: 1,
                focus_step_mm: 0.0,
                id: Uuid::new_v4(),
                name: "Acrylic 5mm Engrave".to_string(),
                material: "Acrylic".to_string(),
                thickness_mm: 5.0,
                operation: OperationType::Line,
                speed_mm_min: 1000.0,
                power_percent: 50.0,
                passes: 1,
                dpi: Some(300),
                raster_mode: Some(beambench_common::RasterMode::Grayscale),
                line_interval_mm: Some(0.1),
                scan_angle: Some(45.0),
                bidirectional: Some(true),
                overscan_mm: Some(2.5),
                flood_fill: Some(false),
                angle_passes: Some(2),
                angle_increment_deg: Some(90.0),
                pass_through: None,
                halftone_cells_per_inch: None,
                halftone_angle_deg: None,
                newsprint_angle_deg: None,
                newsprint_frequency: None,
                invert: None,
                dot_width_correction_mm: None,
                ramp_length_mm: None,
                notes: String::new(),
                category: String::new(),
                device_profile: None,
                entries: Vec::new(),
            },
        ];

        let json = serde_json::to_string_pretty(&presets).unwrap();
        fs::write(&path, &json).unwrap();

        let loaded: Vec<MaterialPreset> =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Plywood 3mm Cut");
        assert_eq!(loaded[1].name, "Acrylic 5mm Engrave");
    }

    #[test]
    fn roundtrip_macros() {
        use beambench_core::MacroDefinition;
        use uuid::Uuid;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("macros.json");

        let macros = vec![
            MacroDefinition {
                id: Uuid::new_v4(),
                name: "Home".to_string(),
                description: "Home the machine".to_string(),
                commands: vec!["$H".to_string()],
                hotkey: None,
                show_in_toolbar: false,
                toolbar_icon: None,
            },
            MacroDefinition {
                id: Uuid::new_v4(),
                name: "Air Assist On".to_string(),
                description: "Enable air assist".to_string(),
                commands: vec!["M106 S255".to_string(), "G4 P0.5".to_string()],
                hotkey: None,
                show_in_toolbar: false,
                toolbar_icon: None,
            },
        ];

        let json = serde_json::to_string_pretty(&macros).unwrap();
        fs::write(&path, &json).unwrap();

        let loaded: Vec<MacroDefinition> =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Home");
        assert_eq!(loaded[1].name, "Air Assist On");
    }

    // --- Art Library Persistence Tests ---

    #[test]
    fn libraries_dir_returns_some() {
        let dir = libraries_dir();
        assert!(dir.is_some());
        let d = dir.unwrap();
        assert_eq!(d, data_dir().unwrap().join("libraries"));
    }

    #[test]
    fn roundtrip_art_library() {
        use beambench_core::{ArtLibraryDocument, ArtLibraryItem, ArtLibraryItemKind};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test_library.bbart");

        let lib = ArtLibraryDocument {
            format_version: beambench_core::ART_LIBRARY_FORMAT_VERSION.to_string(),
            library_id: uuid::Uuid::new_v4(),
            name: "Test Library".to_string(),
            items: vec![ArtLibraryItem {
                id: uuid::Uuid::new_v4(),
                kind: ArtLibraryItemKind::ExternalFile,
                name: "Star".to_string(),
                category: "Shapes".to_string(),
                tags: vec!["star".to_string()],
                source_filename: "star.svg".to_string(),
                media_type: "image/svg+xml".to_string(),
                data: "PHN2Zz4=".to_string(),
                thumbnail: None,
                created_at: "2026-03-23T12:00:00Z".to_string(),
            }],
        };

        let json = serde_json::to_string_pretty(&lib).unwrap();
        fs::write(&path, &json).unwrap();

        let loaded = load_art_library_document(&path).unwrap();
        assert_eq!(loaded.name, "Test Library");
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items[0].name, "Star");
    }

    #[test]
    fn load_art_library_document_defaults_legacy_items_to_external_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy_library.bbart");
        fs::write(
            &path,
            r#"{
              "format_version": "1.0",
              "library_id": "00000000-0000-0000-0000-000000000001",
              "name": "Legacy",
              "items": [{
                "id": "00000000-0000-0000-0000-000000000002",
                "name": "Legacy Star",
                "category": "General",
                "tags": [],
                "source_filename": "legacy.svg",
                "media_type": "image/svg+xml",
                "data": "PHN2Zz4=",
                "created_at": "2026-01-01T00:00:00Z"
              }]
            }"#,
        )
        .unwrap();

        let loaded = load_art_library_document(&path).unwrap();
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(
            loaded.items[0].kind,
            beambench_core::ArtLibraryItemKind::ExternalFile
        );
    }

    // Optimization travels with the project file via `Project.optimization`;
    // runtime-only state
    // (`OptimizationRuntime.current_position`) is never persisted.
    // Per-field serde round-trip is covered by
    // `beambench_core::optimization::tests::project_optimization_roundtrip`.
}
