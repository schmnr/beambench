//! Storage for the galvo first-use checks.
//!
//! The record of each board's checks lives in the settings file in the
//! operating system's configuration folder. It is not part of the app
//! bundle, so replacing the app with a newer version leaves it alone, and
//! nothing here looks at the app version.

use beambench_core::galvo::GalvoFirstUseRecord;
use serde::Serialize;
use serde_json::json;

use crate::jcz_runtime::JczBoardKeySource;
use crate::persist::persist_settings_to_disk;
use crate::runtime::MachineSessionHandle;
use crate::{ServiceContext, ServiceError, ServiceResult};

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

/// Where the first-use checks stand, for the desktop to show.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GalvoFirstUseStatus {
    /// A galvo board is connected, so the fields below describe that board.
    pub board_connected: bool,
    pub acknowledged: bool,
    pub pointer_frame_completed: bool,
    pub stop_pressed_during_frame: bool,
    pub first_mark_completed: bool,
    /// Marking is allowed.
    pub dry_run_complete: bool,
    /// The power limit that still applies to a marking job.
    pub power_cap_percent: Option<f64>,
    /// What this board's record is keyed on.
    pub board_key_source: Option<JczBoardKeySource>,
    /// How many boards this computer remembers.
    pub remembered_boards: usize,
}

pub(crate) fn stored_record(
    ctx: &ServiceContext,
    board_key: &str,
) -> ServiceResult<GalvoFirstUseRecord> {
    Ok(ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .galvo_first_use
        .record(board_key))
}

/// Store one board's record and write the settings file.
pub(crate) fn store_record(
    ctx: &ServiceContext,
    board_key: &str,
    record: GalvoFirstUseRecord,
) -> ServiceResult<()> {
    {
        let _edit = ctx
            .settings_edit_gate
            .lock()
            .map_err(|e| lock_err("settings_edit_gate", e))?;
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        if settings.galvo_first_use.record(board_key) == record {
            return Ok(());
        }
        settings.galvo_first_use.set(board_key, record);
    }
    persist_settings_to_disk(ctx);
    Ok(())
}

/// Store any change the connected session has made to its board's record.
/// Call with no service lock held.
pub(crate) fn flush_session_first_use(ctx: &ServiceContext) {
    let update = ctx
        .session
        .lock()
        .ok()
        .and_then(|mut session| match session.as_mut() {
            Some(MachineSessionHandle::Jcz(session)) => session.take_first_use_update(),
            _ => None,
        });
    let Some((board_key, record)) = update else {
        return;
    };
    match store_record(ctx, &board_key, record) {
        Ok(()) => {
            if let Ok(status) = get_galvo_first_use_status(ctx) {
                ctx.emit_event("machine.galvo_first_use.updated", json!(status));
            }
        }
        Err(error) => {
            // Not stored means the check counts as not done next time, which
            // is the safe direction. Say so rather than hide it.
            ctx.push_error(format!(
                "Could not save the first-use checks for this galvo board: {error}"
            ));
        }
    }
}

/// Flushes the session's first-use changes when a service call ends. Declare
/// it before taking any lock, so it runs after they are released.
pub(crate) struct FlushFirstUseOnExit<'a>(pub &'a ServiceContext);

impl Drop for FlushFirstUseOnExit<'_> {
    fn drop(&mut self) {
        flush_session_first_use(self.0);
    }
}

pub fn get_galvo_first_use_status(ctx: &ServiceContext) -> ServiceResult<GalvoFirstUseStatus> {
    let connected = {
        let session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        match session.as_ref() {
            Some(MachineSessionHandle::Jcz(session)) => {
                Some((session.first_use(), session.board_key_source()))
            }
            _ => None,
        }
    };
    let remembered_boards = ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .galvo_first_use
        .board_count();
    let record = connected.map(|(record, _)| record).unwrap_or_default();
    Ok(GalvoFirstUseStatus {
        board_connected: connected.is_some(),
        acknowledged: record.acknowledged,
        pointer_frame_completed: record.pointer_frame_completed,
        stop_pressed_during_frame: record.stop_pressed_during_frame,
        first_mark_completed: record.first_mark_completed,
        dry_run_complete: record.dry_run_complete(),
        power_cap_percent: connected.and_then(|(record, _)| record.power_cap_percent()),
        board_key_source: connected.map(|(_, source)| source),
        remembered_boards,
    })
}

/// Forget the first-use checks for every galvo board, so each one starts
/// again: the warning, the dry run and the first-mark power limit.
pub fn reset_galvo_first_use_checks(ctx: &ServiceContext) -> ServiceResult<GalvoFirstUseStatus> {
    {
        let job = ctx.job.lock().map_err(|e| lock_err("job", e))?;
        if job.is_some() {
            return Err(ServiceError::conflict(
                "Stop the running job before resetting the first-use checks.",
            ));
        }
        // Reset the connected board while the job lock is held, so no job
        // can start under the old record.
        let mut session = ctx.session.lock().map_err(|e| lock_err("session", e))?;
        if let Some(MachineSessionHandle::Jcz(session)) = session.as_mut() {
            session.reset_first_use();
        }
    }
    {
        let _edit = ctx
            .settings_edit_gate
            .lock()
            .map_err(|e| lock_err("settings_edit_gate", e))?;
        ctx.settings
            .lock()
            .map_err(|e| lock_err("settings", e))?
            .galvo_first_use
            .clear();
    }
    persist_settings_to_disk(ctx);
    let status = get_galvo_first_use_status(ctx)?;
    ctx.emit_event("machine.galvo_first_use.updated", json!(status));
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::PersistTestGuard;

    fn done() -> GalvoFirstUseRecord {
        GalvoFirstUseRecord {
            acknowledged: true,
            pointer_frame_completed: true,
            stop_pressed_during_frame: true,
            first_mark_completed: true,
        }
    }

    #[test]
    fn first_use_checks_survive_restarting_the_app() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        store_record(&ctx, "board-a", done()).unwrap();
        store_record(
            &ctx,
            "board-b",
            GalvoFirstUseRecord {
                acknowledged: true,
                ..Default::default()
            },
        )
        .unwrap();

        // A new service context reads the settings file from disk, as the
        // app does when it starts, including after an update.
        let restarted = ServiceContext::new();
        assert_eq!(stored_record(&restarted, "board-a").unwrap(), done());
        let partial = stored_record(&restarted, "board-b").unwrap();
        assert!(partial.acknowledged && !partial.dry_run_complete());
        // A different board still has everything to do.
        assert_eq!(
            stored_record(&restarted, "board-c").unwrap(),
            GalvoFirstUseRecord::default()
        );
    }

    #[test]
    fn a_settings_file_from_an_older_version_loads_with_the_checks_not_done() {
        let _guard = PersistTestGuard::new();
        // Written the way a release without this feature writes it.
        let mut older = serde_json::to_value(beambench_core::AppSettings::default()).unwrap();
        older["display_language"] = json!("de");
        assert!(older.get("galvo_first_use").is_none());
        let path = crate::persist::settings_path().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&older).unwrap()).unwrap();

        let ctx = ServiceContext::new();
        assert_eq!(ctx.settings.lock().unwrap().display_language, "de");
        assert_eq!(
            stored_record(&ctx, "board-a").unwrap(),
            GalvoFirstUseRecord::default()
        );
        let status = get_galvo_first_use_status(&ctx).unwrap();
        assert_eq!(status.remembered_boards, 0);
        assert!(!status.acknowledged && !status.dry_run_complete);
    }

    #[test]
    fn other_settings_changes_do_not_lose_the_checks() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        store_record(&ctx, "board-a", done()).unwrap();
        crate::ops::app::update_app_settings(
            &ctx,
            crate::ops::app::UpdateAppSettingsInput {
                autosave_enabled: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        crate::ops::preferences::reset_preferences_to_defaults(&ctx).unwrap();

        let restarted = ServiceContext::new();
        assert_eq!(stored_record(&restarted, "board-a").unwrap(), done());
    }

    #[test]
    fn resetting_makes_every_board_start_again_and_is_saved() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        store_record(&ctx, "board-a", done()).unwrap();
        store_record(&ctx, "board-b", done()).unwrap();

        let status = reset_galvo_first_use_checks(&ctx).unwrap();
        assert_eq!(status.remembered_boards, 0);

        let restarted = ServiceContext::new();
        assert_eq!(
            stored_record(&restarted, "board-a").unwrap(),
            GalvoFirstUseRecord::default()
        );
        assert_eq!(
            stored_record(&restarted, "board-b").unwrap(),
            GalvoFirstUseRecord::default()
        );
    }
}
