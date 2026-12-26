use std::path::PathBuf;
use std::sync::Arc;

use beambench_common::RasterAdjustments;
use beambench_core::settings::ImagePreset;
use beambench_core::{AppSettings, AppStatus, BuildInfo, CursorSize, IconSize, UiTheme};
use beambench_service::ServiceContext;
use beambench_service::ops::app::{self, UpdateAppSettingsInput};
use beambench_service::ops::preferences::{
    KeptSettingsCopy, RestoredSettings, export_preferences_to_path, import_preferences_from_path,
    latest_kept_settings_copy, reset_preferences_to_defaults as reset_preferences_to_defaults_op,
    restore_kept_settings as restore_kept_settings_op,
};
use beambench_service::persist;

pub async fn run_settings_update<T, F>(svc: Arc<ServiceContext>, operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&ServiceContext) -> beambench_service::ServiceResult<T> + Send + 'static,
{
    tokio::task::spawn_blocking(move || operation(&svc).map_err(String::from))
        .await
        .map_err(|e| format!("Settings update worker failed: {e}"))?
}

pub fn delete_image_preset(svc: Arc<ServiceContext>, name: String) -> Result<(), String> {
    {
        let _settings_edit = svc.lock_settings_edits();
        let mut settings = svc.settings.lock().map_err(|e| format!("{e}"))?;
        settings.image_presets.retain(|p| p.name != name);
    }
    persist::persist_settings_to_disk(&svc);
    Ok(())
}

pub fn export_preferences(svc: Arc<ServiceContext>, path: String) -> Result<String, String> {
    export_preferences_to_path(&svc, &PathBuf::from(path)).map_err(Into::into)
}

pub fn get_app_status(svc: Arc<ServiceContext>) -> Result<AppStatus, String> {
    app::get_app_status(&svc).map_err(Into::into)
}

pub fn get_build_info() -> Result<BuildInfo, String> {
    Ok(app::get_build_info())
}

pub fn get_image_presets(svc: Arc<ServiceContext>) -> Result<Vec<ImagePreset>, String> {
    let settings = svc.settings.lock().map_err(|e| format!("{e}"))?;
    Ok(settings.image_presets.clone())
}

/// The settings file kept aside after a read failure, if there is one.
pub fn get_kept_settings_copy() -> Option<KeptSettingsCopy> {
    latest_kept_settings_copy()
}

/// Return a hardcoded list of common font families.
/// A future version may use platform-specific APIs for live enumeration.
pub fn get_system_fonts() -> Result<Vec<String>, String> {
    Ok(beambench_core::vector::text_to_path::available_font_families())
}

pub async fn import_preferences(
    svc: Arc<ServiceContext>,
    path: String,
) -> Result<AppSettings, String> {
    run_settings_update(svc.clone(), move |svc| {
        import_preferences_from_path(svc, &PathBuf::from(path))
    })
    .await
}

pub async fn reset_preferences(svc: Arc<ServiceContext>) -> Result<AppSettings, String> {
    run_settings_update(svc.clone(), reset_preferences_to_defaults_op).await
}

pub async fn restore_kept_settings(svc: Arc<ServiceContext>) -> Result<RestoredSettings, String> {
    run_settings_update(svc.clone(), restore_kept_settings_op).await
}

pub fn save_image_preset(
    svc: Arc<ServiceContext>,
    name: String,
    adjustments: RasterAdjustments,
) -> Result<(), String> {
    {
        let _settings_edit = svc.lock_settings_edits();
        let mut settings = svc.settings.lock().map_err(|e| format!("{e}"))?;
        settings.image_presets.retain(|p| p.name != name);
        settings
            .image_presets
            .push(ImagePreset { name, adjustments });
    }
    persist::persist_settings_to_disk(&svc);
    Ok(())
}

/// Update display-related settings fields.
#[allow(clippy::too_many_arguments)]
pub async fn update_display_settings(
    svc: Arc<ServiceContext>,
    ui_theme: Option<UiTheme>,
    dark_mode: Option<bool>,
    antialiasing: Option<bool>,
    artwork_display_mode: Option<beambench_core::ArtworkDisplayMode>,
    filled_rendering: Option<bool>,
    reduce_motion: Option<bool>,
    show_palette_labels: Option<bool>,
    cursor_size: Option<CursorSize>,
    toolbar_icon_size: Option<IconSize>,
    click_tolerance_px: Option<f64>,
    snap_threshold_px: Option<f64>,
    scroll_zoom: Option<bool>,
    debug_log_enabled: Option<bool>,
) -> Result<AppSettings, String> {
    let input = UpdateAppSettingsInput {
        ui_theme,
        dark_mode,
        antialiasing,
        artwork_display_mode,
        filled_rendering,
        reduce_motion,
        show_palette_labels,
        cursor_size,
        toolbar_icon_size,
        click_tolerance_px,
        snap_threshold_px,
        scroll_zoom,
        debug_log_enabled,
        ..UpdateAppSettingsInput::default()
    };
    run_settings_update(svc.clone(), move |svc| app::update_app_settings(svc, input)).await
}
