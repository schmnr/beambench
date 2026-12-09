//! Storage for the one-time notice shown before the first connection to a
//! galvo board with an Experimental driver.
//!
//! Whether the notice was accepted is kept per board in the settings file in
//! the operating system's configuration folder. It is not part of the app
//! bundle, so replacing the app with a newer version leaves it alone, and
//! nothing here looks at the app version.

use beambench_core::galvo::GalvoFirstUseRecord;

use crate::persist::persist_settings_to_disk;
use crate::{ServiceContext, ServiceError, ServiceResult};

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

/// Whether the notice has been accepted for this board on this computer.
pub(crate) fn notice_accepted(ctx: &ServiceContext, board_key: &str) -> ServiceResult<bool> {
    Ok(ctx
        .settings
        .lock()
        .map_err(|e| lock_err("settings", e))?
        .galvo_first_use
        .record(board_key)
        .acknowledged)
}

/// Remember that the notice was accepted for this board and write the
/// settings file.
pub(crate) fn accept_notice(ctx: &ServiceContext, board_key: &str) -> ServiceResult<()> {
    {
        let _edit = ctx
            .settings_edit_gate
            .lock()
            .map_err(|e| lock_err("settings_edit_gate", e))?;
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        if settings.galvo_first_use.record(board_key).acknowledged {
            return Ok(());
        }
        settings
            .galvo_first_use
            .set(board_key, GalvoFirstUseRecord { acknowledged: true });
    }
    persist_settings_to_disk(ctx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::PersistTestGuard;
    use serde_json::json;

    #[test]
    fn an_accepted_notice_survives_restarting_the_app() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        assert!(!notice_accepted(&ctx, "board-a").unwrap());
        accept_notice(&ctx, "board-a").unwrap();

        // A new service context reads the settings file from disk, as the
        // app does when it starts, including after an update.
        let restarted = ServiceContext::new();
        assert!(notice_accepted(&restarted, "board-a").unwrap());
        // A different board still gets the notice.
        assert!(!notice_accepted(&restarted, "board-b").unwrap());
    }

    #[test]
    fn a_settings_file_from_an_older_version_loads_with_nothing_accepted() {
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
        assert!(!notice_accepted(&ctx, "board-a").unwrap());
    }

    #[test]
    fn a_settings_file_with_the_removed_steps_keeps_the_accepted_notice() {
        let _guard = PersistTestGuard::new();
        // Written the way 0.2.47 wrote it for a board part way through the
        // three steps that release had.
        let mut older = serde_json::to_value(beambench_core::AppSettings::default()).unwrap();
        older["galvo_first_use"] = json!({ "boards": { "board-a": {
            "acknowledged": true,
            "pointer_frame_completed": true,
            "stop_pressed_during_frame": false,
            "first_mark_completed": false
        } } });
        let path = crate::persist::settings_path().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&older).unwrap()).unwrap();

        let ctx = ServiceContext::new();
        assert!(notice_accepted(&ctx, "board-a").unwrap());
    }

    #[test]
    fn other_settings_changes_do_not_lose_the_accepted_notice() {
        let _guard = PersistTestGuard::new();
        let ctx = ServiceContext::new();
        accept_notice(&ctx, "board-a").unwrap();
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
        assert!(notice_accepted(&restarted, "board-a").unwrap());
    }
}
