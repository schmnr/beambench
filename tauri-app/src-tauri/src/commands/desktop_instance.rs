use std::fs::{self, File, TryLockError};
use std::io::{self, Error};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use beambench_service::persist;
use tauri::{Manager, State};

/// Release explicitly before closing. On macOS an inherited or temporarily
/// duplicated file descriptor can otherwise keep a closed window's lock alive.
struct WindowLock(File);

impl Drop for WindowLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Holding the file open reserves the storage slot until process exit, including crashes.
/// Never unlink a lock file: another process might already have opened its inode.
pub struct DesktopInstance {
    pub number: u32,
    _slot: Option<WindowLock>,
    update_gate: Option<PathBuf>,
    _secondary_guard: Option<WindowLock>,
    install_guard: Mutex<Option<WindowLock>>,
    storage_problem: Option<String>,
}

/// Stable codes the frontend localizes when an update cannot be installed
/// from this window.
pub const UPDATE_NEEDS_FIRST_WINDOW_CODE: &str = "update_needs_first_window";
pub const UPDATE_CLOSE_OTHER_WINDOWS_CODE: &str = "update_close_other_windows";

/// Stable code the frontend localizes when the settings folder could not be
/// reserved and the app started as a single window instead.
pub const SETTINGS_FOLDER_UNUSABLE_CODE: &str = "settings_folder_unusable";

/// The notice shown for a window that runs without reserved storage.
pub fn settings_folder_unusable_notice(problem: &str) -> String {
    format!(
        "[{SETTINGS_FOLDER_UNUSABLE_CODE}] Beam Bench could not reserve its settings folder ({problem}). It started as a single window. Settings may not be saved, and another laser window cannot be opened."
    )
}

fn open_lock(path: &Path) -> io::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

impl DesktopInstance {
    fn reserve(root: &Path) -> io::Result<Self> {
        let locks = root.join("instances");
        fs::create_dir_all(&locks)?;
        let update_gate = locks.join("update.lock");
        let gate = open_lock(&update_gate)?;
        // A relaunch during installation waits until the previous process exits.
        gate.lock_shared()?;
        let gate = WindowLock(gate);
        for number in 1..=u32::MAX {
            let file = open_lock(&locks.join(format!("{number}.lock")))?;
            match file.try_lock() {
                Ok(()) => {
                    return Ok(Self {
                        number,
                        _slot: Some(WindowLock(file)),
                        update_gate: Some(update_gate),
                        _secondary_guard: (number > 1).then_some(gate),
                        install_guard: Mutex::default(),
                        storage_problem: None,
                    });
                }
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
        Err(Error::other("No available Beam Bench instance"))
    }

    /// Reserve a slot under `root`, or run as the one and only window when
    /// that is not possible.
    ///
    /// A settings folder that is read-only, full, or on a file system that
    /// refuses file locks must not keep the app from starting: before windows
    /// had their own slots it started there, and settings loading already
    /// copes with an unreadable folder. Without a slot there is no way to
    /// keep two windows apart, so such a window refuses to open another.
    fn reserve_or_single_window(root: &Path) -> Self {
        Self::reserve(root).unwrap_or_else(|error| Self {
            number: 1,
            _slot: None,
            update_gate: None,
            _secondary_guard: None,
            install_guard: Mutex::default(),
            storage_problem: Some(error.to_string()),
        })
    }

    /// Give an additional window its own copy of the committed preferences.
    fn seed_secondary_settings(root: &Path) -> io::Result<()> {
        let settings_path =
            persist::settings_path().ok_or_else(|| Error::other("Missing settings path"))?;
        if settings_path.try_exists()? {
            return Ok(());
        }
        // Copy the last committed preferences once. Do not run recovery/migrations
        // on another running desktop's files or automatically expose a second API.
        let mut settings: beambench_core::AppSettings = match fs::read(root.join("settings.json")) {
            Ok(json) => serde_json::from_slice(&json).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Default::default(),
            Err(error) => return Err(error),
        };
        settings.api_enabled = false;
        settings.api_localhost_only = true;
        settings.active_profile_id = None;
        settings.recent_files.clear();
        persist::save_settings(&settings).map_err(Error::other)
    }

    /// Reserve this window's storage. Never fails: a window that cannot
    /// reserve anything still starts, and says why through `storage_problem`.
    pub fn start() -> Self {
        let Some(root) = persist::config_dir() else {
            beambench_common::desktop_instance::initialize(1);
            return Self {
                number: 1,
                _slot: None,
                update_gate: None,
                _secondary_guard: None,
                install_guard: Mutex::default(),
                storage_problem: Some("Missing config directory".into()),
            };
        };
        let mut instance = Self::reserve_or_single_window(&root);
        beambench_common::desktop_instance::initialize(instance.number);
        if instance.number > 1
            && let Err(error) = Self::seed_secondary_settings(&root)
        {
            instance.storage_problem = Some(error.to_string());
        }
        instance
    }

    /// Why this window runs without reserved storage, if it does.
    pub fn storage_problem(&self) -> Option<&str> {
        self.storage_problem.as_deref()
    }

    /// Take the update gate for installing. Fails, with a coded explanation,
    /// when this is not the first window or other windows are open.
    fn lock_update_gate(&self) -> Result<Option<WindowLock>, String> {
        if self.number != 1 {
            return Err(format!(
                "[{UPDATE_NEEDS_FIRST_WINDOW_CODE}] Install updates from the first Beam Bench window after closing the others."
            ));
        }
        // Without reserved storage there are no other windows to wait for.
        let Some(update_gate) = &self.update_gate else {
            return Ok(None);
        };
        let gate = open_lock(update_gate).map_err(|e| e.to_string())?;
        gate.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => format!(
                "[{UPDATE_CLOSE_OTHER_WINDOWS_CODE}] Close the other Beam Bench windows before installing the update."
            ),
            TryLockError::Error(error) => error.to_string(),
        })?;
        Ok(Some(WindowLock(gate)))
    }

    /// Whether this window could install an update right now. Nothing stays
    /// reserved, so the answer can be given before a long download without
    /// keeping other windows from starting in the meantime.
    fn check_update(&self) -> Result<(), String> {
        self.lock_update_gate().map(drop)
    }

    fn reserve_update(&self) -> Result<(), String> {
        let mut guard = self.install_guard.lock().map_err(|e| e.to_string())?;
        *guard = self.lock_update_gate()?;
        Ok(())
    }
}

/// Whether an update could be installed from this window right now. Asked
/// before the download, so a refusal costs the user nothing.
#[tauri::command]
pub fn check_instance_update(instance: State<'_, DesktopInstance>) -> Result<(), String> {
    instance.check_update()
}

/// Which laser window this is: 1 for the first, higher for additional ones.
#[tauri::command]
pub fn get_laser_window_number(instance: State<'_, DesktopInstance>) -> u32 {
    instance.number
}

#[tauri::command]
pub fn begin_instance_update(instance: State<'_, DesktopInstance>) -> Result<(), String> {
    instance.reserve_update()
}

#[tauri::command]
pub fn end_instance_update(instance: State<'_, DesktopInstance>) -> Result<(), String> {
    instance
        .install_guard
        .lock()
        .map_err(|e| e.to_string())?
        .take();
    Ok(())
}

/// Launch another Beam Bench window with an isolated storage slot, failing if the settings folder is unusable.
#[tauri::command]
pub fn open_laser_window(
    app: tauri::AppHandle,
    instance: State<'_, DesktopInstance>,
) -> Result<(), String> {
    // A second process could not be kept apart from this one's files.
    if let Some(problem) = instance.storage_problem() {
        return Err(settings_folder_unusable_notice(problem));
    }
    let exe = tauri::process::current_binary(&app.env()).map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(exe)
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_starts_with_profiles_but_owns_its_settings_and_recovery() {
        // The instance number is fixed at startup. Keep the parent test process
        // unmodified so unrelated tests can keep using primary paths.
        const CHILD: &str = "BEAMBENCH_INSTANCE_STORAGE_TEST";
        if std::env::var_os(CHILD).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "commands::desktop_instance::tests::secondary_starts_with_profiles_but_owns_its_settings_and_recovery", "--nocapture"])
                .env(CHILD, "1")
                .output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let root = persist::config_dir().unwrap();
        let data = persist::data_dir().unwrap();
        let _first = DesktopInstance::reserve(&root).unwrap();
        let profile = beambench_core::MachineProfile::default();
        let original = beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile.clone()],
            api_enabled: true,
            ..Default::default()
        };
        persist::save_settings(&original).unwrap();
        let primary_bytes = fs::read(root.join("settings.json")).unwrap();
        let _second = DesktopInstance::start();
        assert_eq!(persist::config_dir().unwrap(), root.join("instances/2"));
        assert_eq!(persist::data_dir().unwrap(), data.join("instances/2"));
        let settings = persist::load_settings();
        assert_eq!(settings.machine_profiles[0].id, profile.id);
        assert!(settings.active_profile_id.is_none());
        assert!(!settings.api_enabled);
        let ctx = beambench_service::ServiceContext::new();
        beambench_service::ops::project::create_project(&ctx, "second").unwrap();
        beambench_service::ops::persistence::autosave_project(&ctx).unwrap();
        assert!(root.join("instances/2/recovery").is_dir());
        assert!(!root.join("recovery").exists());
        assert_eq!(fs::read(root.join("settings.json")).unwrap(), primary_bytes);
    }

    #[test]
    fn an_unusable_settings_folder_still_starts_one_window() {
        // A path that runs through a regular file cannot hold lock files on
        // any platform, like a read-only or lock-refusing settings folder.
        let blocker = tempfile::NamedTempFile::new().unwrap();
        let unusable = blocker.path().join("beam-bench");

        let instance = DesktopInstance::reserve_or_single_window(&unusable);

        assert_eq!(instance.number, 1);
        assert!(instance.storage_problem().is_some());
        // Nothing can be reserved, so nothing stands in the way of an update.
        instance.reserve_update().unwrap();
    }

    #[test]
    fn a_usable_settings_folder_reports_no_problem() {
        let dir = tempfile::tempdir().unwrap();
        let instance = DesktopInstance::reserve_or_single_window(dir.path());
        assert_eq!(instance.number, 1);
        assert_eq!(instance.storage_problem(), None);
    }

    #[test]
    fn an_update_is_refused_before_it_starts_while_other_windows_are_open() {
        let dir = tempfile::tempdir().unwrap();
        let open = || DesktopInstance::reserve(dir.path()).unwrap();
        let first = open();
        // Alone, the first window may update. Asking reserves nothing: a
        // window opened afterwards must still be able to start.
        first.check_update().unwrap();
        let second = open();

        let from_first = first.check_update().unwrap_err();
        assert!(
            from_first.starts_with("[update_close_other_windows]"),
            "{from_first}"
        );
        let from_second = second.check_update().unwrap_err();
        assert!(
            from_second.starts_with("[update_needs_first_window]"),
            "{from_second}"
        );
        // Installing is refused with the same explanations.
        assert_eq!(first.reserve_update().unwrap_err(), from_first);
        assert_eq!(second.reserve_update().unwrap_err(), from_second);

        drop(second);
        first.check_update().unwrap();
        first.reserve_update().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_duplicate_descriptor_does_not_keep_a_closed_window_reserved() {
        let dir = tempfile::tempdir().unwrap();
        let first = DesktopInstance::reserve(dir.path()).unwrap();
        let second = DesktopInstance::reserve(dir.path()).unwrap();
        let _slot_copy = second._slot.as_ref().unwrap().0.try_clone().unwrap();
        let _gate_copy = second
            ._secondary_guard
            .as_ref()
            .unwrap()
            .0
            .try_clone()
            .unwrap();
        assert!(first.check_update().is_err());
        drop(second);
        first.check_update().unwrap();
        let reopened = DesktopInstance::reserve(dir.path()).unwrap();
        assert_eq!(reopened.number, 2);
        assert!(first.check_update().is_err());
        drop(reopened);
        first.reserve_update().unwrap();
    }

    #[test]
    fn windows_own_distinct_slots_and_reuse_only_released_slots() {
        let dir = tempfile::tempdir().unwrap();
        let open = || DesktopInstance::reserve(dir.path()).unwrap();
        let first = open();
        let second = open();
        let third = open();
        let fourth = open();
        assert_eq!(
            [first.number, second.number, third.number, fourth.number],
            [1, 2, 3, 4]
        );
        assert!(first.reserve_update().is_err());
        assert!(second.reserve_update().is_err());
        drop(second);
        let replacement = open();
        assert_eq!(replacement.number, 2);
        drop((replacement, third, fourth));
        first.reserve_update().unwrap();
        assert!(matches!(
            open_lock(first.update_gate.as_ref().unwrap())
                .unwrap()
                .try_lock_shared(),
            Err(TryLockError::WouldBlock)
        ));
    }
}
