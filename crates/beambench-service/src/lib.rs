//! Framework-agnostic service layer for Beam Bench.
//! Provides `ServiceContext` that owns all runtime state and can be shared
//! by Tauri (via `Arc`), an HTTP API, or a CLI.

pub mod agent;
pub mod aliencell_runtime;
mod bsl_runtime;
pub mod context;
pub mod error;
pub mod events;
mod focus;
pub mod history;
mod jcz_runtime;
mod job_lifecycle;
mod lihuiyu_runtime;
pub mod material_apply;
pub mod ops;
pub use beambench_galvo::bsl::native::diagnostics as job_diagnostics;
pub mod persist;
mod power;
mod ruida_runtime;
pub mod runtime;
pub mod validation;
mod xtool_d1_runtime;
mod xtool_d1_serial;
#[cfg(test)]
mod xtool_d1_serial_tests;
#[cfg(test)]
mod xtool_d1_tests;
mod xtool_runtime;
#[cfg(test)]
mod xtool_v2_galvo_tests;
pub mod xtool_v2_runtime;
#[cfg(test)]
mod xtool_v2_tests;

pub use context::ServiceContext;
pub use error::{ServiceError, ServiceErrorCode, ServiceResult};
pub use events::{RuntimeSnapshot, ServiceEventEnvelope};
pub use history::{ProjectHistory, UndoState};
pub use material_apply::{MaterialApplyResponse, MaterialApplyWarning, MaterialApplyWarningCode};
pub use power::watch_for_system_sleep;
pub use validation::{
    RoutingTarget, check_layer_content_invariant, effective_is_raster, resolve_layer_for_object,
};

#[cfg(test)]
pub(crate) mod test_support {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::sync::{LazyLock, Mutex, MutexGuard};

    static PERSIST_TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    thread_local! {
        static PERSISTENCE_ENABLED: Cell<bool> = const { Cell::new(false) };
        static PERSISTENCE_DIRS: RefCell<Option<(PathBuf, PathBuf)>> = const { RefCell::new(None) };
    }

    pub(crate) fn persistence_enabled_for_current_test() -> bool {
        PERSISTENCE_ENABLED.get()
    }

    pub(crate) fn persistence_config_dir_for_current_test() -> Option<PathBuf> {
        PERSISTENCE_DIRS.with(|dirs| dirs.borrow().as_ref().map(|(config, _)| config.clone()))
    }

    pub(crate) fn persistence_data_dir_for_current_test() -> Option<PathBuf> {
        PERSISTENCE_DIRS.with(|dirs| dirs.borrow().as_ref().map(|(_, data)| data.clone()))
    }

    pub(crate) struct PersistTestGuard {
        _lock: MutexGuard<'static, ()>,
        _config_dir: tempfile::TempDir,
        _data_dir: tempfile::TempDir,
    }

    impl PersistTestGuard {
        pub(crate) fn new() -> Self {
            let lock = PERSIST_TEST_LOCK.lock().unwrap();
            let config_dir = tempfile::tempdir().unwrap();
            let data_dir = tempfile::tempdir().unwrap();
            PERSISTENCE_DIRS.with(|dirs| {
                *dirs.borrow_mut() = Some((
                    config_dir.path().to_path_buf(),
                    data_dir.path().to_path_buf(),
                ));
            });
            PERSISTENCE_ENABLED.set(true);
            Self {
                _lock: lock,
                _config_dir: config_dir,
                _data_dir: data_dir,
            }
        }
    }

    /// A settings folder that cannot be written on any platform: its path
    /// runs through a regular file. Returns the file to keep it alive.
    pub(crate) fn make_config_dir_unwritable() -> tempfile::NamedTempFile {
        let blocker = tempfile::NamedTempFile::new().unwrap();
        PERSISTENCE_DIRS.with(|dirs| {
            let mut dirs = dirs.borrow_mut();
            let (config, _) = dirs.as_mut().expect("PersistTestGuard must be held");
            *config = blocker.path().join("config");
        });
        blocker
    }

    impl Drop for PersistTestGuard {
        fn drop(&mut self) {
            PERSISTENCE_ENABLED.set(false);
            PERSISTENCE_DIRS.with(|dirs| *dirs.borrow_mut() = None);
        }
    }
}

#[cfg(test)]
mod review_regressions;

#[cfg(test)]
mod deep_review_regressions;
