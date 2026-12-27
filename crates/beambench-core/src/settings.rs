use crate::machine_profile::{
    BSL_MAX_SPEED_MM_MIN, MachineProfile, MachineProfileId, OLD_BSL_MAX_SPEED_MM_MIN,
};
use beambench_common::{AnchorPoint, RasterAdjustments};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// User-configurable display unit preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayUnit {
    #[default]
    Mm,
    Inches,
}

/// User-configurable speed time unit preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeedTimeUnit {
    #[default]
    Minutes,
    Seconds,
}

/// Cursor size preference.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorSize {
    Small,
    #[default]
    Normal,
    Large,
}

/// Icon size preference.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconSize {
    Small,
    #[default]
    Normal,
    Large,
}

/// User-configurable theme for the application chrome.
///
/// This is intentionally separate from [`AppSettings::dark_mode`], which
/// controls only the drawing workspace background.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiTheme {
    System,
    Light,
    #[default]
    Dark,
}

/// How artwork is represented on the interactive canvas.
///
/// This changes only the editor display. Generated toolpaths and preview
/// output always follow the layer operation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtworkDisplayMode {
    /// Line layers remain wireframe while fill-like layers render filled.
    #[default]
    ByLayer,
    /// Draw every vector object as an outline for easier editing.
    Wireframe,
    /// Draw every closed vector object filled for geometry inspection.
    Filled,
}

/// State of a single dock zone (list of panel IDs and active tab).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoneState {
    pub panel_ids: Vec<String>,
    pub active_tab: String,
}

/// State of a single floating panel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FloatingPanelState {
    pub panel_id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub z_index: u32,
    /// The dock zone this panel was floated from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_zone: Option<String>,
    /// The tab index within the origin zone, for restoring position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_index: Option<u32>,
}

/// Persistent panel layout configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelLayout {
    #[serde(default)]
    pub layout_version: u32,
    pub zones: HashMap<String, ZoneState>,
    pub hidden_panel_ids: Vec<String>,
    pub upper_split_ratio: f64,
    #[serde(default)]
    pub run_zones: HashMap<String, ZoneState>,
    #[serde(default)]
    pub run_hidden_panel_ids: Vec<String>,
    #[serde(default)]
    pub run_floating_panels: Vec<FloatingPanelState>,
    #[serde(default = "default_run_upper_split_ratio")]
    pub run_upper_split_ratio: f64,
    #[serde(default)]
    pub column_split_ratios: HashMap<String, Vec<f64>>,
    pub right_panel_width: f64,
    #[serde(default)]
    pub floating_panels: Vec<FloatingPanelState>,
    #[serde(default = "default_left_panel_width")]
    pub left_panel_width: f64,
    #[serde(default = "default_bottom_panel_height")]
    pub bottom_panel_height: f64,
    /// Run's own sizes. Layouts saved while Design and Run shared them have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_right_panel_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_left_panel_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_bottom_panel_height: Option<f64>,
    #[serde(default = "default_side_panels_visible")]
    pub side_panels_visible: bool,
    #[serde(default = "default_toolbar_visibility")]
    pub toolbar_visibility: HashMap<String, bool>,
}

fn default_run_upper_split_ratio() -> f64 {
    0.58
}

/// A saved machine position (name + coordinates).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedPosition {
    #[serde(default = "new_saved_position_id")]
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
}

fn new_saved_position_id() -> String {
    Uuid::new_v4().to_string()
}

fn default_left_panel_width() -> f64 {
    280.0
}

fn default_bottom_panel_height() -> f64 {
    36.0
}

fn default_side_panels_visible() -> bool {
    true
}

fn default_toolbar_visibility() -> HashMap<String, bool> {
    HashMap::from([
        ("main".to_string(), true),
        ("arrange".to_string(), true),
        ("arrangeLong".to_string(), false),
        ("modifiers".to_string(), true),
        ("docking".to_string(), true),
        ("numericEdits".to_string(), true),
        ("textOptions".to_string(), true),
        ("tools".to_string(), true),
    ])
}

fn default_click_tolerance() -> f64 {
    5.0
}

fn default_snap_threshold() -> f64 {
    5.0
}

fn default_grid_spacing_mm() -> f64 {
    10.0
}

fn default_nudge_step_mm() -> f64 {
    5.0
}

fn default_nudge_step_fine_mm() -> f64 {
    1.0
}

fn default_nudge_step_coarse_mm() -> f64 {
    20.0
}

fn default_true_settings() -> bool {
    true
}

/// A recently opened/saved project file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentFile {
    pub path: String,
    pub name: String,
    pub opened_at: String,
}

/// Named image adjustment preset, persisted in app settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImagePreset {
    pub name: String,
    pub adjustments: RasterAdjustments,
}

/// Persisted defaults for artwork export dialogs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportSettings {
    #[serde(default)]
    pub last_directory: Option<String>,
    #[serde(default)]
    pub last_format: ArtworkExportFormat,
    #[serde(default)]
    pub filename_stem: Option<String>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            last_directory: None,
            last_format: ArtworkExportFormat::Svg,
            filename_stem: None,
        }
    }
}

/// Artwork export formats exposed in the unified export dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtworkExportFormat {
    #[default]
    Svg,
    Dxf,
    Pdf,
    Eps,
    Ai,
    Png,
    Jpg,
    Bmp,
}

/// Bump when a one-time settings migration is needed; see `migrate_settings`.
pub const SETTINGS_SCHEMA_VERSION: u32 = 5;

/// Application-level settings stored locally outside project files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// Schema version last written by the app (0 = pre-versioning files).
    #[serde(default)]
    pub settings_schema_version: u32,
    pub display_unit: DisplayUnit,
    #[serde(default)]
    pub speed_time_unit: SpeedTimeUnit,
    pub autosave_enabled: bool,
    pub autosave_interval_secs: u32,
    #[serde(default)]
    pub machine_profiles: Vec<MachineProfile>,
    #[serde(default)]
    pub active_profile_id: Option<MachineProfileId>,
    #[serde(default)]
    pub recent_files: Vec<RecentFile>,
    #[serde(default)]
    pub api_enabled: bool,
    #[serde(default = "default_api_port")]
    pub api_port: u16,
    #[serde(default = "default_api_localhost_only")]
    pub api_localhost_only: bool,
    #[serde(default)]
    pub ui_theme: UiTheme,
    #[serde(default)]
    pub dark_mode: bool,
    #[serde(default = "default_true_settings")]
    pub antialiasing: bool,
    #[serde(default)]
    pub artwork_display_mode: ArtworkDisplayMode,
    /// Reference point for object positioning and resizing, independent of machine origin.
    #[serde(default)]
    pub transform_anchor: AnchorPoint,
    /// Legacy preference retained for settings-file compatibility. Canvas
    /// rendering now uses `artwork_display_mode` instead.
    #[serde(default)]
    pub filled_rendering: bool,
    /// Legacy preference retained for settings-file and API compatibility. It
    /// stopped the moving selection outline, which no longer exists.
    #[serde(default)]
    pub reduce_motion: bool,
    #[serde(default)]
    pub show_palette_labels: bool,
    #[serde(default)]
    pub cursor_size: CursorSize,
    #[serde(default)]
    pub toolbar_icon_size: IconSize,
    #[serde(default = "default_click_tolerance")]
    pub click_tolerance_px: f64,
    #[serde(default = "default_snap_threshold")]
    pub snap_threshold_px: f64,
    #[serde(default = "default_grid_spacing_mm")]
    pub grid_spacing_mm: f64,
    #[serde(default = "default_nudge_step_mm")]
    pub nudge_step_mm: f64,
    #[serde(default = "default_nudge_step_fine_mm")]
    pub nudge_step_fine_mm: f64,
    #[serde(default = "default_nudge_step_coarse_mm")]
    pub nudge_step_coarse_mm: f64,
    #[serde(default = "default_true_settings")]
    pub scroll_zoom: bool,
    #[serde(default)]
    pub debug_log_enabled: bool,
    #[serde(default)]
    pub panel_layout: Option<PanelLayout>,
    #[serde(default)]
    pub saved_positions: Vec<SavedPosition>,
    #[serde(default = "default_radius")]
    pub last_radius_mm: f64,
    #[serde(default)]
    pub image_presets: Vec<ImagePreset>,
    #[serde(default)]
    pub custom_hotkeys: HashMap<String, String>,
    #[serde(default)]
    pub export_settings: ExportSettings,
    #[serde(default)]
    pub allow_importing_to_tool_layers: bool,
    #[serde(default = "default_true_settings")]
    pub check_for_updates_on_startup: bool,
    #[serde(default = "default_true_settings")]
    pub job_completion_sound: bool,
    #[serde(default)]
    pub update_snoozed_until: String,
    #[serde(default)]
    pub skipped_update_version: String,
    #[serde(default = "default_display_language")]
    pub display_language: String,
    /// First-use checks completed per galvo board. Local state: it survives
    /// app updates, and preference files and diagnostics leave it out.
    #[serde(
        default,
        skip_serializing_if = "crate::galvo::GalvoFirstUseState::is_empty"
    )]
    pub galvo_first_use: crate::galvo::GalvoFirstUseState,
}

/// Locale codes the app ships translations for. This runtime allowlist is
/// parity-tested against the canonical frontend locale manifest.
pub const SUPPORTED_LOCALES: &[&str] = &[
    "en", "de", "es-ES", "es-419", "fr", "it", "pt-BR", "nl", "pl", "cs", "sv", "nb", "da", "fi",
    "hu", "tr", "el", "ru", "sl", "ja", "ko", "zh-CN", "zh-TW",
];

fn default_display_language() -> String {
    "en".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidLocaleError(pub String);

impl std::fmt::Display for InvalidLocaleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsupported locale code: {}", self.0)
    }
}

impl std::error::Error for InvalidLocaleError {}

/// Returns the canonical locale string for a supported code, or an error
/// for any unknown / malformed input. Used on the update-API path where
/// rejection is the right policy.
pub fn validate_locale_code(value: &str) -> Result<&'static str, InvalidLocaleError> {
    SUPPORTED_LOCALES
        .iter()
        .find(|c| **c == value)
        .copied()
        .ok_or_else(|| InvalidLocaleError(value.to_string()))
}

/// Coerce an out-of-range `display_language` back to `"en"`. Used on
/// load / import paths where rejecting would brick the app.
pub fn normalize_display_language(settings: &mut AppSettings) {
    if validate_locale_code(&settings.display_language).is_err() {
        settings.display_language = "en".to_string();
    }
}

/// One-time migrations for settings files written by older app versions.
/// Runs on every load; versions only move forward.
pub fn migrate_settings(settings: &mut AppSettings) {
    if settings.settings_schema_version < 1 {
        // v0 (0.1.0) shipped with the network API enabled and bound to all
        // interfaces by default, and serialized those values into every
        // settings file. Reset to the locked-down defaults once; users who
        // genuinely want the API on can re-enable it (which stamps the new
        // schema version so this never runs again).
        settings.api_enabled = false;
        settings.api_localhost_only = true;
    }
    if settings.settings_schema_version < 2 {
        // BSL galvo profiles were created with a 12000 mm/min top speed,
        // which slowed their jobs to 200 mm/s. A different figure was set
        // by hand and is kept.
        for profile in &mut settings.machine_profiles {
            if profile.firmware_type == "bsl"
                && profile.max_speed_mm_min == OLD_BSL_MAX_SPEED_MM_MIN
            {
                profile.max_speed_mm_min = BSL_MAX_SPEED_MM_MIN;
            }
        }
    }
    if settings.settings_schema_version < 3 {
        for profile in &mut settings.machine_profiles {
            if profile.firmware_type == "bsl"
                && let Some(galvo) = &mut profile.galvo
            {
                galvo.include_g3_color_pulse();
            }
        }
    }
    if settings.settings_schema_version < 4 {
        // Galvo lasers added from a preset could not run jobs before their
        // own settings were read. They now start with standard values.
        for profile in &mut settings.machine_profiles {
            if profile.firmware_type == "bsl"
                && profile.preset_id.as_deref() != Some(crate::galvo::TWO_SOURCE_BSL_PRESET)
                && let Some(galvo) = &mut profile.galvo
                && galvo.may_use_standard_bsl_values()
            {
                galvo.sources[0].fill_standard_bsl_values();
            }
            // The first xTool S1 presets left out the setup commands. A start
            // block typed by hand is kept.
            if matches!(
                profile.preset_id.as_deref(),
                Some("xtool_s1_10w" | "xtool_s1_20w" | "xtool_s1_40w")
            ) && profile.job_header_gcode.trim().is_empty()
            {
                profile.job_header_gcode =
                    crate::machine_profile::XTOOL_S1_START_HEADER.to_string();
                profile.preset_version = Some(2);
            }
        }
    }
    if settings.settings_schema_version < 5 {
        for profile in &mut settings.machine_profiles {
            profile.upgrade_nano_duo_header();
        }
    }
    settings.settings_schema_version = SETTINGS_SCHEMA_VERSION;
}

fn default_radius() -> f64 {
    2.0
}

fn default_api_port() -> u16 {
    5900
}

// The API can start jobs and move the laser, so it ships locked down:
// disabled until the user opts in, and bound to the local machine only.
fn default_api_localhost_only() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            settings_schema_version: SETTINGS_SCHEMA_VERSION,
            display_unit: DisplayUnit::Mm,
            speed_time_unit: SpeedTimeUnit::Minutes,
            autosave_enabled: true,
            autosave_interval_secs: 120,
            machine_profiles: Vec::new(),
            active_profile_id: None,
            recent_files: Vec::new(),
            api_enabled: false,
            api_port: 5900,
            api_localhost_only: true,
            ui_theme: UiTheme::Dark,
            dark_mode: false,
            antialiasing: true,
            artwork_display_mode: ArtworkDisplayMode::ByLayer,
            transform_anchor: AnchorPoint::default(),
            filled_rendering: false,
            reduce_motion: false,
            show_palette_labels: false,
            cursor_size: CursorSize::default(),
            toolbar_icon_size: IconSize::default(),
            click_tolerance_px: 5.0,
            snap_threshold_px: 5.0,
            grid_spacing_mm: 10.0,
            nudge_step_mm: 5.0,
            nudge_step_fine_mm: 1.0,
            nudge_step_coarse_mm: 20.0,
            scroll_zoom: true,
            debug_log_enabled: false,
            panel_layout: None,
            saved_positions: Vec::new(),
            last_radius_mm: 5.0,
            image_presets: Vec::new(),
            custom_hotkeys: HashMap::new(),
            export_settings: ExportSettings::default(),
            allow_importing_to_tool_layers: false,
            check_for_updates_on_startup: true,
            job_completion_sound: true,
            update_snoozed_until: String::new(),
            skipped_update_version: String::new(),
            display_language: default_display_language(),
            galvo_first_use: crate::galvo::GalvoFirstUseState::default(),
        }
    }
}

impl AppSettings {
    /// Push a recently opened/saved file to the front of the list.
    /// Removes any existing entry with the same path and keeps max 24 items.
    pub fn push_recent_file(&mut self, path: &str, name: &str) {
        // Remove any existing entry with same path
        self.recent_files.retain(|r| r.path != path);
        // Add to front
        self.recent_files.insert(
            0,
            RecentFile {
                path: path.to_string(),
                name: name.to_string(),
                opened_at: chrono::Utc::now().to_rfc3339(),
            },
        );
        // Keep max 24
        self.recent_files.truncate(24);
    }

    /// Remove a recent file entry. Returns true when one was removed.
    pub fn remove_recent_file(&mut self, path: &str) -> bool {
        let before = self.recent_files.len();
        self.recent_files.retain(|r| r.path != path);
        self.recent_files.len() != before
    }

    /// Get the list of recent files.
    pub fn get_recent_files(&self) -> &[RecentFile] {
        &self.recent_files
    }

    /// Clear all recent files.
    pub fn clear_recent_files(&mut self) {
        self.recent_files.clear();
    }

    /// Returns a clone safe for HTTP API responses, with saved credentials and
    /// URL secrets redacted on every embedded machine profile.
    pub fn redacted_for_api(&self) -> Self {
        let mut clone = self.clone();
        clone.machine_profiles = clone
            .machine_profiles
            .iter()
            .map(MachineProfile::redacted_for_api)
            .collect();
        clone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LocaleManifestFixture {
        schema_version: u32,
        default_locale: String,
        locales: Vec<LocaleManifestEntryFixture>,
    }

    #[derive(serde::Deserialize)]
    struct LocaleManifestEntryFixture {
        code: String,
    }

    #[test]
    fn locale_manifest_matches_runtime_allowlist() {
        let manifest: LocaleManifestFixture = serde_json::from_str(include_str!(
            "../../../tauri-app/src/i18n/locale-manifest.json"
        ))
        .expect("locale manifest should be valid JSON");
        let manifest_codes: Vec<&str> = manifest
            .locales
            .iter()
            .map(|locale| locale.code.as_str())
            .collect();

        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.default_locale, "en");
        assert_eq!(manifest_codes, SUPPORTED_LOCALES);
    }

    #[test]
    fn locale_validation_rejects_unknown_codes_and_normalizes_persisted_values() {
        assert_eq!(validate_locale_code("de").unwrap(), "de");
        assert!(validate_locale_code("en-XA").is_err());
        assert!(validate_locale_code("de-DE").is_err());

        let mut settings = AppSettings {
            display_language: "unknown".to_string(),
            ..Default::default()
        };
        normalize_display_language(&mut settings);
        assert_eq!(settings.display_language, "en");
    }

    /// A settings file as an older release wrote it: no galvo first-use field.
    const SETTINGS_BEFORE_GALVO_FIRST_USE: &str = r#"{
        "settings_schema_version": 1,
        "display_unit": "mm",
        "autosave_enabled": true,
        "autosave_interval_secs": 120,
        "machine_profiles": [],
        "display_language": "de"
    }"#;

    /// A settings file as 0.2.47 wrote it, when a board carried three further
    /// first-use steps next to the accepted notice.
    const SETTINGS_WITH_REMOVED_FIRST_USE_STEPS: &str = r#"{
        "settings_schema_version": 1,
        "display_unit": "mm",
        "autosave_enabled": true,
        "autosave_interval_secs": 120,
        "machine_profiles": [],
        "galvo_first_use": { "boards": {
            "board-a": {
                "acknowledged": true,
                "pointer_frame_completed": true,
                "stop_pressed_during_frame": false,
                "first_mark_completed": false
            },
            "board-b": {
                "acknowledged": false,
                "pointer_frame_completed": true,
                "stop_pressed_during_frame": true,
                "first_mark_completed": true
            }
        } }
    }"#;

    #[test]
    fn settings_from_before_the_galvo_notice_load_with_nothing_accepted() {
        let settings: AppSettings = serde_json::from_str(SETTINGS_BEFORE_GALVO_FIRST_USE).unwrap();
        assert_eq!(settings.display_language, "de");
        assert!(settings.galvo_first_use.is_empty());
        assert!(!settings.galvo_first_use.record("any-board").acknowledged);
    }

    #[test]
    fn settings_with_the_removed_first_use_steps_keep_the_accepted_notice() {
        let settings: AppSettings =
            serde_json::from_str(SETTINGS_WITH_REMOVED_FIRST_USE_STEPS).unwrap();
        // A board whose notice was accepted is not asked again after the update.
        assert!(settings.galvo_first_use.record("board-a").acknowledged);
        // The removed steps never stand in for accepting the notice.
        assert!(!settings.galvo_first_use.record("board-b").acknowledged);

        // Saving writes only what is still used.
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            saved["galvo_first_use"]["boards"]["board-a"],
            serde_json::json!({ "acknowledged": true })
        );
    }

    #[test]
    fn settings_without_galvo_first_use_state_do_not_write_the_field() {
        let json = serde_json::to_value(AppSettings::default()).unwrap();
        assert!(json.get("galvo_first_use").is_none());
    }

    #[test]
    fn an_accepted_galvo_notice_survives_save_and_load() {
        let accepted = crate::galvo::GalvoFirstUseRecord { acknowledged: true };
        let mut settings = AppSettings::default();
        settings.galvo_first_use.set("board-a", accepted);

        let json = serde_json::to_string_pretty(&settings).unwrap();
        let mut loaded: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.galvo_first_use, settings.galvo_first_use);

        // Loading always runs the migration step. It must not touch the state,
        // whatever version wrote the file.
        loaded.settings_schema_version = 0;
        migrate_settings(&mut loaded);
        assert_eq!(loaded.galvo_first_use.record("board-a"), accepted);
        // A board that was never seen still gets the notice.
        assert!(!loaded.galvo_first_use.record("board-c").acknowledged);
    }

    #[test]
    fn clearing_galvo_notice_state_makes_every_board_ask_again() {
        let mut settings = AppSettings::default();
        settings.galvo_first_use.set(
            "board-a",
            crate::galvo::GalvoFirstUseRecord { acknowledged: true },
        );
        settings.galvo_first_use.clear();
        assert!(settings.galvo_first_use.is_empty());
        assert!(!settings.galvo_first_use.record("board-a").acknowledged);
    }

    #[test]
    fn default_settings_are_sensible() {
        let s = AppSettings::default();
        assert_eq!(s.display_unit, DisplayUnit::Mm);
        assert_eq!(s.speed_time_unit, SpeedTimeUnit::Minutes);
        assert!(s.autosave_enabled);
        assert_eq!(s.autosave_interval_secs, 120);
        assert!(!s.api_enabled, "API must ship disabled by default");
        assert!(
            s.api_localhost_only,
            "API must ship bound to localhost by default"
        );
        assert!(s.check_for_updates_on_startup);
        assert!(s.job_completion_sound);
        assert!(s.update_snoozed_until.is_empty());
        assert!(s.skipped_update_version.is_empty());
        assert_eq!(s.ui_theme, UiTheme::Dark);
        assert!(!s.dark_mode, "workspace background remains independent");
        assert!(s.antialiasing, "smooth edges should ship enabled");
        assert_eq!(s.artwork_display_mode, ArtworkDisplayMode::ByLayer);
    }

    #[test]
    fn settings_roundtrip_json() {
        let mut s = AppSettings::default();
        s.speed_time_unit = SpeedTimeUnit::Seconds;
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.display_unit, DisplayUnit::Mm);
        assert_eq!(restored.speed_time_unit, SpeedTimeUnit::Seconds);
        assert_eq!(
            restored.export_settings.last_format,
            ArtworkExportFormat::Svg
        );
        assert!(restored.check_for_updates_on_startup);
        assert!(restored.job_completion_sound);
        assert_eq!(restored.ui_theme, UiTheme::Dark);
    }

    #[test]
    fn old_settings_json_without_machine_profiles_deserializes() {
        // Backward compat: old JSON without machine_profiles/active_profile_id
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert!(restored.machine_profiles.is_empty());
        assert!(restored.active_profile_id.is_none());
        assert_eq!(restored.speed_time_unit, SpeedTimeUnit::Minutes);
        assert!(restored.check_for_updates_on_startup);
        assert!(restored.job_completion_sound);
        assert!(restored.update_snoozed_until.is_empty());
        assert!(restored.skipped_update_version.is_empty());
        assert_eq!(restored.ui_theme, UiTheme::Dark);
    }

    #[test]
    fn ui_theme_roundtrips_all_variants() {
        for ui_theme in [UiTheme::System, UiTheme::Light, UiTheme::Dark] {
            let settings = AppSettings {
                ui_theme,
                ..Default::default()
            };
            let json = serde_json::to_string(&settings).unwrap();
            let restored: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.ui_theme, ui_theme);
        }
    }

    #[test]
    fn artwork_display_mode_roundtrips_all_variants() {
        for mode in [
            ArtworkDisplayMode::ByLayer,
            ArtworkDisplayMode::Wireframe,
            ArtworkDisplayMode::Filled,
        ] {
            let settings = AppSettings {
                artwork_display_mode: mode,
                ..Default::default()
            };
            let json = serde_json::to_string(&settings).unwrap();
            let restored: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.artwork_display_mode, mode);
        }
    }

    #[test]
    fn settings_with_machine_profiles_roundtrip() {
        use crate::machine_profile::MachineProfile;
        let mut s = AppSettings::default();
        let profile = MachineProfile::default();
        s.active_profile_id = Some(profile.id);
        s.machine_profiles.push(profile);
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.machine_profiles.len(), 1);
        assert!(restored.active_profile_id.is_some());
    }

    #[test]
    fn settings_redacted_for_api_scrubs_all_profile_secrets() {
        use crate::machine_profile::{MachineProfile, XToolV2StoredCredentials};
        let mut s = AppSettings::default();
        let mut profile = MachineProfile::default();
        profile.xtool_v2_credentials = Some(XToolV2StoredCredentials {
            client_id: "cid".to_string(),
            token: "secret_xtool_tok".to_string(),
            device_sn: Some("SN12345".to_string()),
            device_model: Some("f2_ultra".to_string()),
        });
        profile.network_camera_url =
            Some("http://admin:pw123@10.0.0.5:8080/cam?api_key=k999".to_string());
        s.machine_profiles.push(profile);

        let redacted = s.redacted_for_api();
        assert!(redacted.machine_profiles[0].xtool_v2_credentials.is_none());
        assert_eq!(
            redacted.machine_profiles[0].network_camera_url.as_deref(),
            Some("http://***@10.0.0.5:8080/cam?<redacted>")
        );
        // Original on-disk settings remain untouched.
        assert!(s.machine_profiles[0].xtool_v2_credentials.is_some());
        assert!(
            s.machine_profiles[0]
                .network_camera_url
                .as_deref()
                .unwrap()
                .contains("pw123")
        );
    }

    #[test]
    fn old_settings_without_recent_files_deserializes() {
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert!(restored.recent_files.is_empty());
    }

    #[test]
    fn export_settings_roundtrip_and_default() {
        let old_json =
            r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(old_json).unwrap();
        assert_eq!(restored.export_settings, ExportSettings::default());

        let mut s = AppSettings::default();
        s.export_settings = ExportSettings {
            last_directory: Some("/tmp/exports".to_string()),
            last_format: ArtworkExportFormat::Dxf,
            filename_stem: Some("fixture".to_string()),
        };
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.export_settings.last_directory.as_deref(),
            Some("/tmp/exports")
        );
        assert_eq!(
            restored.export_settings.last_format,
            ArtworkExportFormat::Dxf
        );
        assert_eq!(
            restored.export_settings.filename_stem.as_deref(),
            Some("fixture")
        );
    }

    #[test]
    fn push_recent_file_adds_to_front() {
        let mut s = AppSettings::default();
        s.push_recent_file("/path/to/project.lzrproj", "project");
        assert_eq!(s.recent_files.len(), 1);
        assert_eq!(s.recent_files[0].path, "/path/to/project.lzrproj");
        assert_eq!(s.recent_files[0].name, "project");
    }

    #[test]
    fn push_recent_file_removes_duplicates() {
        let mut s = AppSettings::default();
        s.push_recent_file("/path/a.lzrproj", "a");
        s.push_recent_file("/path/b.lzrproj", "b");
        s.push_recent_file("/path/a.lzrproj", "a");
        assert_eq!(s.recent_files.len(), 2);
        assert_eq!(s.recent_files[0].path, "/path/a.lzrproj");
        assert_eq!(s.recent_files[1].path, "/path/b.lzrproj");
    }

    #[test]
    fn push_recent_file_truncates_at_24() {
        let mut s = AppSettings::default();
        for i in 0..30 {
            s.push_recent_file(&format!("/path/{i}.lzrproj"), &format!("file{i}"));
        }
        assert_eq!(s.recent_files.len(), 24);
        assert_eq!(s.recent_files[0].path, "/path/29.lzrproj");
        assert_eq!(s.recent_files[23].path, "/path/6.lzrproj");
    }

    #[test]
    fn migration_locks_down_api_from_v0_settings() {
        // A settings file written by 0.1.0: no schema version, API enabled
        // and bound to all interfaces (the old serialized defaults).
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120,"api_enabled":true,"api_port":5900,"api_localhost_only":false}"#;
        let mut settings: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.settings_schema_version, 0);

        migrate_settings(&mut settings);

        assert!(!settings.api_enabled, "v0 API on-switch must be reset");
        assert!(settings.api_localhost_only, "v0 binding must be localhost");
        assert_eq!(settings.settings_schema_version, SETTINGS_SCHEMA_VERSION);
    }

    #[test]
    fn migration_respects_deliberate_api_choice_after_v1() {
        // Once stamped with the current schema version, a user's explicit
        // re-enable of the API must survive future loads.
        let mut settings = AppSettings::default();
        settings.api_enabled = true;
        settings.api_localhost_only = false;

        migrate_settings(&mut settings);

        assert!(settings.api_enabled);
        assert!(!settings.api_localhost_only);
    }

    #[test]
    fn only_imported_g3_mopa_examples_gain_the_color_width() {
        use crate::galvo::{
            BslImportRecord, BslPenPulseDefaults, GalvoProfileSettings, GalvoSource,
        };
        let original = vec![10, 100, 30, 50, 150, 170, 180, 200];
        let profile = |other, mode, widths| MachineProfile {
            firmware_type: "bsl".into(),
            galvo: Some(GalvoProfileSettings {
                other_bsl_machine: other,
                g3_import: Some(BslImportRecord {
                    schema_version: 1,
                    imported_at: String::new(),
                    provenance: vec![],
                    unresolved: vec![],
                }),
                sources: vec![GalvoSource {
                    g3_laser_mode: Some(mode),
                    g3_pen_pulses: Some(BslPenPulseDefaults {
                        pulse_width_us: 1.,
                        mopa_width_ns: 10,
                    }),
                    pulse_widths_ns: widths,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut settings = AppSettings {
            settings_schema_version: 2,
            machine_profiles: vec![
                profile(false, 3, original.clone()),
                profile(true, 3, original.clone()),
                profile(false, 5, original.clone()),
                profile(false, 3, vec![10, 30]),
                profile(false, 3, vec![]),
            ],
            ..Default::default()
        };
        migrate_settings(&mut settings);
        migrate_settings(&mut settings);
        let widths = |i: usize| {
            &settings.machine_profiles[i].galvo.as_ref().unwrap().sources[0].pulse_widths_ns
        };
        assert_eq!(widths(0), &[10, 100, 30, 50, 150, 170, 180, 200, 5]);
        let import = settings.machine_profiles[0]
            .galvo
            .as_ref()
            .unwrap()
            .g3_import
            .as_ref()
            .unwrap();
        assert_eq!(import.provenance.len(), 1);
        assert_eq!(import.provenance[0].key, "Q-Pulse 5.00");
        assert_eq!(widths(1), &original);
        assert_eq!(widths(2), &original);
        assert_eq!(widths(3), &[10, 30]);
        assert!(widths(4).is_empty());
    }

    #[test]
    fn galvo_lasers_added_from_a_preset_gain_standard_values() {
        use crate::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind};
        let profile = |other, firmware: &str, sources: usize| MachineProfile {
            firmware_type: firmware.into(),
            galvo: Some(GalvoProfileSettings {
                other_bsl_machine: other,
                sources: vec![
                    GalvoSource {
                        kind: GalvoSourceKind::Uv,
                        ..Default::default()
                    };
                    sources
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut settings = AppSettings {
            settings_schema_version: 3,
            machine_profiles: vec![
                profile(true, "bsl", 1),
                profile(false, "bsl", 1),
                profile(true, "bsl", 2),
                profile(true, "jcz", 1),
                MachineProfile {
                    preset_id: Some("mecpow_x1_galvo".into()),
                    ..profile(true, "bsl", 1)
                },
            ],
            ..Default::default()
        };
        migrate_settings(&mut settings);
        let filled: Vec<_> = settings
            .machine_profiles
            .iter()
            .map(|p| p.galvo.as_ref().unwrap().sources[0].g3_laser_mode)
            .collect();
        assert_eq!(filled, [Some(0), None, None, None, None]);
    }

    #[test]
    fn nano_duo_migration_only_upgrades_matching_stock_source_commands() {
        let v1 = |preset: &str, laser: &str| MachineProfile {
            preset_id: Some(preset.into()),
            preset_version: Some(1),
            job_header_gcode: format!("$nano/work/mode=1\n$nano/laser/type={laser}"),
            ..Default::default()
        };
        let blue = "longer_nano_duo_450nm";
        let ir = "longer_nano_duo_1064nm";
        let mut settings = AppSettings {
            settings_schema_version: 4,
            machine_profiles: vec![
                v1(blue, "blue"),
                v1(ir, "red"),
                v1(ir, "blue"),
                v1("longer_nano_6w", "blue"),
                v1(blue, "blue\nG4 P1"),
                MachineProfile {
                    job_footer_gcode: "M99".into(),
                    ..v1(ir, "red")
                },
                MachineProfile {
                    preset_version: Some(2),
                    ..v1(ir, "red")
                },
                MachineProfile {
                    firmware_type: "marlin".into(),
                    ..v1(blue, "blue")
                },
            ],
            ..Default::default()
        };
        let saved = settings.machine_profiles.clone();
        migrate_settings(&mut settings);
        migrate_settings(&mut settings);
        for (i, selector) in ["T0M6", "T1M6"].iter().enumerate() {
            let p = &settings.machine_profiles[i];
            assert_eq!(p.job_header_gcode, format!("$nano/work/mode=1\n{selector}"));
            assert_eq!(p.preset_version, Some(2));
        }
        for (p, old) in settings.machine_profiles.iter().zip(saved).skip(2) {
            assert_eq!(p.job_header_gcode, old.job_header_gcode);
            assert_eq!(p.preset_version, old.preset_version);
        }
    }

    #[test]
    fn an_xtool_s1_added_earlier_gains_its_start_commands() {
        let profile = |preset: &str, header: &str| MachineProfile {
            preset_id: Some(preset.into()),
            preset_version: Some(1),
            job_header_gcode: header.into(),
            ..Default::default()
        };
        let mut settings = AppSettings {
            settings_schema_version: 3,
            machine_profiles: vec![
                profile("xtool_s1_10w", ""),
                profile("xtool_s1_20w", " \n"),
                profile("xtool_s1_40w", "M8"),
                profile("xtool_s1_2w_ir", ""),
                profile("xtool_d1_10w", ""),
            ],
            ..Default::default()
        };
        migrate_settings(&mut settings);
        let start = "$L\nM109 S1\nM96 S0\nM110 X1Y1Z1\nM7 S1";
        let found: Vec<_> = settings
            .machine_profiles
            .iter()
            .map(|p| (p.job_header_gcode.as_str(), p.preset_version))
            .collect();
        assert_eq!(
            found,
            [
                (start, Some(2)),
                (start, Some(2)),
                ("M8", Some(1)),
                ("", Some(1)),
                ("", Some(1)),
            ]
        );
    }

    #[test]
    fn migration_lifts_the_old_galvo_speed_limit_from_bsl_profiles() {
        let profile = |name: &str, firmware: &str, speed: f64| MachineProfile {
            name: name.to_owned(),
            firmware_type: firmware.to_owned(),
            max_speed_mm_min: speed,
            ..MachineProfile::default()
        };
        let mut settings = AppSettings {
            settings_schema_version: 1,
            machine_profiles: vec![
                profile("Galvo laser", "bsl", 12_000.0),
                profile("Galvo set by hand", "bsl", 30_000.0),
                profile("Diode", "grbl", 12_000.0),
            ],
            ..AppSettings::default()
        };

        migrate_settings(&mut settings);

        let speeds: Vec<f64> = settings
            .machine_profiles
            .iter()
            .map(|profile| profile.max_speed_mm_min)
            .collect();
        assert_eq!(speeds, vec![900_000.0, 30_000.0, 12_000.0]);
        assert_eq!(settings.settings_schema_version, SETTINGS_SCHEMA_VERSION);
    }

    #[test]
    fn old_settings_without_api_fields_deserializes() {
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!restored.api_enabled);
        assert_eq!(restored.api_port, 5900);
        assert!(restored.api_localhost_only);
    }

    #[test]
    fn api_settings_roundtrip() {
        let mut s = AppSettings::default();
        s.api_enabled = true;
        s.api_port = 8080;
        s.api_localhost_only = false;
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert!(restored.api_enabled);
        assert_eq!(restored.api_port, 8080);
        assert!(!restored.api_localhost_only);
    }

    #[test]
    fn custom_hotkeys_roundtrip_and_default() {
        let old_json =
            r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(old_json).unwrap();
        assert!(restored.custom_hotkeys.is_empty());

        let mut s = AppSettings::default();
        s.custom_hotkeys
            .insert("tools.rectangle".to_string(), "Ctrl+Shift+r".to_string());
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored
                .custom_hotkeys
                .get("tools.rectangle")
                .map(String::as_str),
            Some("Ctrl+Shift+r")
        );
    }

    // --- AppSettings field tests ---

    #[test]
    fn app_settings_p1_fields_roundtrip() {
        let mut s = AppSettings::default();
        s.dark_mode = true;
        s.antialiasing = true;
        s.filled_rendering = true;
        s.reduce_motion = true;
        s.show_palette_labels = true;
        s.cursor_size = CursorSize::Large;
        s.toolbar_icon_size = IconSize::Small;
        s.click_tolerance_px = 10.0;
        s.scroll_zoom = false;
        s.debug_log_enabled = true;

        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();

        assert!(restored.dark_mode);
        assert!(restored.antialiasing);
        assert!(restored.filled_rendering);
        assert!(restored.reduce_motion);
        assert!(restored.show_palette_labels);
        assert_eq!(restored.cursor_size, CursorSize::Large);
        assert_eq!(restored.toolbar_icon_size, IconSize::Small);
        assert_eq!(restored.click_tolerance_px, 10.0);
        assert!(!restored.scroll_zoom);
        assert!(restored.debug_log_enabled);
    }

    #[test]
    fn old_app_settings_without_p1_fields_deserializes() {
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!restored.dark_mode);
        assert!(restored.antialiasing);
        assert_eq!(restored.artwork_display_mode, ArtworkDisplayMode::ByLayer);
        assert_eq!(restored.transform_anchor, AnchorPoint::TopLeft);
        assert!(!restored.filled_rendering);
        assert!(!restored.reduce_motion);
        assert!(!restored.show_palette_labels);
        assert_eq!(restored.cursor_size, CursorSize::Normal);
        assert_eq!(restored.toolbar_icon_size, IconSize::Normal);
        assert_eq!(restored.click_tolerance_px, 5.0);
        assert!(restored.scroll_zoom);
        assert!(!restored.debug_log_enabled);
    }

    #[test]
    fn cursor_size_enum_roundtrips() {
        let sizes = vec![CursorSize::Small, CursorSize::Normal, CursorSize::Large];
        for size in sizes {
            let json = serde_json::to_string(&size).unwrap();
            let restored: CursorSize = serde_json::from_str(&json).unwrap();
            assert_eq!(size, restored);
        }
    }

    #[test]
    fn icon_size_enum_roundtrips() {
        let sizes = vec![IconSize::Small, IconSize::Normal, IconSize::Large];
        for size in sizes {
            let json = serde_json::to_string(&size).unwrap();
            let restored: IconSize = serde_json::from_str(&json).unwrap();
            assert_eq!(size, restored);
        }
    }

    #[test]
    fn cursor_size_default_is_normal() {
        assert_eq!(CursorSize::default(), CursorSize::Normal);
    }

    #[test]
    fn icon_size_default_is_normal() {
        assert_eq!(IconSize::default(), IconSize::Normal);
    }

    #[test]
    fn old_settings_without_panel_layout_deserializes() {
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert!(restored.panel_layout.is_none());
    }

    #[test]
    fn panel_layout_roundtrip() {
        let mut s = AppSettings::default();
        let mut zones = std::collections::HashMap::new();
        zones.insert(
            "upper-right".to_string(),
            ZoneState {
                panel_ids: vec!["cuts_layers".to_string(), "move".to_string()],
                active_tab: "cuts_layers".to_string(),
            },
        );
        zones.insert(
            "lower-right".to_string(),
            ZoneState {
                panel_ids: vec!["laser".to_string()],
                active_tab: "laser".to_string(),
            },
        );
        s.panel_layout = Some(PanelLayout {
            layout_version: 3,
            zones,
            hidden_panel_ids: vec!["macros".to_string()],
            upper_split_ratio: 0.7,
            run_zones: HashMap::new(),
            run_hidden_panel_ids: vec![],
            run_floating_panels: vec![],
            run_upper_split_ratio: 0.58,
            column_split_ratios: HashMap::new(),
            right_panel_width: 400.0,
            floating_panels: vec![],
            left_panel_width: 280.0,
            bottom_panel_height: 200.0,
            run_right_panel_width: None,
            run_left_panel_width: None,
            run_bottom_panel_height: None,
            side_panels_visible: true,
            toolbar_visibility: default_toolbar_visibility(),
        });
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        let layout = restored.panel_layout.unwrap();
        assert_eq!(layout.zones.len(), 2);
        assert_eq!(layout.hidden_panel_ids, vec!["macros"]);
        assert!((layout.upper_split_ratio - 0.7).abs() < f64::EPSILON);
        assert!((layout.right_panel_width - 400.0).abs() < f64::EPSILON);
        assert!((layout.left_panel_width - 280.0).abs() < f64::EPSILON);
        assert!((layout.bottom_panel_height - 200.0).abs() < f64::EPSILON);
        let upper = layout.zones.get("upper-right").unwrap();
        assert_eq!(upper.panel_ids, vec!["cuts_layers", "move"]);
        assert_eq!(upper.active_tab, "cuts_layers");
    }

    // --- Recent-files tests ---

    #[test]
    fn get_recent_files_returns_list() {
        let mut s = AppSettings::default();
        s.push_recent_file("/path/a.lzrproj", "a");
        s.push_recent_file("/path/b.lzrproj", "b");
        let recent = s.get_recent_files();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].path, "/path/b.lzrproj");
        assert_eq!(recent[1].path, "/path/a.lzrproj");
    }

    #[test]
    fn panel_layout_with_floating_roundtrip() {
        let mut s = AppSettings::default();
        let mut zones = std::collections::HashMap::new();
        zones.insert(
            "upper-right".to_string(),
            ZoneState {
                panel_ids: vec!["cuts_layers".to_string()],
                active_tab: "cuts_layers".to_string(),
            },
        );
        zones.insert(
            "lower-right".to_string(),
            ZoneState {
                panel_ids: vec!["laser".to_string()],
                active_tab: "laser".to_string(),
            },
        );
        s.panel_layout = Some(PanelLayout {
            layout_version: 3,
            zones,
            hidden_panel_ids: vec![],
            upper_split_ratio: 0.6,
            run_zones: HashMap::new(),
            run_hidden_panel_ids: vec![],
            run_floating_panels: vec![],
            run_upper_split_ratio: 0.58,
            column_split_ratios: HashMap::new(),
            right_panel_width: 384.0,
            floating_panels: vec![
                FloatingPanelState {
                    panel_id: "console".to_string(),
                    x: 100.0,
                    y: 200.0,
                    width: 420.0,
                    height: 300.0,
                    z_index: 1,
                    origin_zone: None,
                    origin_index: None,
                },
                FloatingPanelState {
                    panel_id: "macros".to_string(),
                    x: 150.0,
                    y: 250.0,
                    width: 320.0,
                    height: 260.0,
                    z_index: 2,
                    origin_zone: None,
                    origin_index: None,
                },
            ],
            left_panel_width: 280.0,
            bottom_panel_height: 200.0,
            run_right_panel_width: None,
            run_left_panel_width: None,
            run_bottom_panel_height: None,
            side_panels_visible: true,
            toolbar_visibility: default_toolbar_visibility(),
        });
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        let layout = restored.panel_layout.unwrap();
        assert_eq!(layout.floating_panels.len(), 2);
        assert_eq!(layout.floating_panels[0].panel_id, "console");
        assert_eq!(layout.floating_panels[0].z_index, 1);
        assert!((layout.floating_panels[0].x - 100.0).abs() < f64::EPSILON);
        assert_eq!(layout.floating_panels[1].panel_id, "macros");
        assert_eq!(layout.floating_panels[1].z_index, 2);
    }

    #[test]
    fn old_panel_layout_without_floating_deserializes() {
        // Backward compat: old panel_layout JSON without floating_panels field
        let json = r#"{
            "display_unit":"mm",
            "autosave_enabled":true,
            "autosave_interval_secs":120,
            "panel_layout":{
                "zones":{"upper-right":{"panel_ids":["cuts_layers"],"active_tab":"cuts_layers"},"lower-right":{"panel_ids":["laser"],"active_tab":"laser"}},
                "hidden_panel_ids":[],
                "upper_split_ratio":0.6,
                "right_panel_width":384.0
            }
        }"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        let layout = restored.panel_layout.unwrap();
        assert!(layout.floating_panels.is_empty());
        assert_eq!(layout.zones.len(), 2);
        assert_eq!(layout.toolbar_visibility, default_toolbar_visibility());
    }

    #[test]
    fn run_panel_sizes_are_kept_and_optional() {
        let layout = serde_json::json!({
            "zones": {},
            "hidden_panel_ids": [],
            "upper_split_ratio": 1.0,
            "right_panel_width": 384.0,
        });
        let keep = |layout: &serde_json::Value| -> serde_json::Value {
            let layout: PanelLayout = serde_json::from_value(layout.clone()).unwrap();
            serde_json::to_value(layout).unwrap()
        };
        let sizes = [
            ("run_right_panel_width", 410.0),
            ("run_left_panel_width", 0.0),
            ("run_bottom_panel_height", 90.0),
        ];

        // An older layout stays without them, so the app can tell the difference.
        let older = keep(&layout);
        let mut with_sizes = layout;
        for (key, size) in sizes {
            assert!(older.get(key).is_none(), "{key}");
            with_sizes[key] = size.into();
        }
        let saved = keep(&with_sizes);
        for (key, size) in sizes {
            assert_eq!(saved[key], size, "{key}");
        }
    }

    #[test]
    fn saved_positions_roundtrip() {
        let mut s = AppSettings::default();
        s.saved_positions.push(SavedPosition {
            id: "home".to_string(),
            name: "Home".to_string(),
            x: 0.0,
            y: 0.0,
            z: None,
        });
        s.saved_positions.push(SavedPosition {
            id: "center".to_string(),
            name: "Center".to_string(),
            x: 150.0,
            y: 100.0,
            z: Some(5.0),
        });
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.saved_positions.len(), 2);
        assert_eq!(restored.saved_positions[0].name, "Home");
        assert_eq!(restored.saved_positions[1].x, 150.0);
        assert_eq!(restored.saved_positions[1].z, Some(5.0));
    }

    #[test]
    fn old_saved_positions_without_id_or_z_deserialize() {
        let json = r#"{
            "display_unit":"mm",
            "autosave_enabled":true,
            "autosave_interval_secs":120,
            "saved_positions":[{"name":"Old","x":10.0,"y":20.0}]
        }"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(restored.saved_positions.len(), 1);
        assert!(!restored.saved_positions[0].id.is_empty());
        assert_eq!(restored.saved_positions[0].name, "Old");
        assert_eq!(restored.saved_positions[0].z, None);
    }

    #[test]
    fn old_settings_without_saved_positions_deserializes() {
        let json = r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(json).unwrap();
        assert!(restored.saved_positions.is_empty());
    }

    #[test]
    fn snap_threshold_defaults_to_five() {
        let s = AppSettings::default();
        assert_eq!(s.snap_threshold_px, 5.0);
    }

    #[test]
    fn nudge_steps_use_expected_defaults() {
        let s = AppSettings::default();
        assert_eq!(s.nudge_step_mm, 5.0);
        assert_eq!(s.nudge_step_fine_mm, 1.0);
        assert_eq!(s.nudge_step_coarse_mm, 20.0);
    }

    #[test]
    fn snap_threshold_roundtrips_serde() {
        // New settings with custom snap_threshold
        let mut s = AppSettings::default();
        s.snap_threshold_px = 10.0;
        let json = serde_json::to_string(&s).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.snap_threshold_px, 10.0);

        // Backward compat: old settings without snap_threshold_px → 5.0
        let old_json =
            r#"{"display_unit":"mm","autosave_enabled":true,"autosave_interval_secs":120}"#;
        let restored: AppSettings = serde_json::from_str(old_json).unwrap();
        assert_eq!(restored.snap_threshold_px, 5.0);
    }

    #[test]
    fn clear_recent_files_empties_list() {
        let mut s = AppSettings::default();
        s.push_recent_file("/path/a.lzrproj", "a");
        s.push_recent_file("/path/b.lzrproj", "b");
        assert_eq!(s.recent_files.len(), 2);

        s.clear_recent_files();
        assert_eq!(s.recent_files.len(), 0);
        assert!(s.get_recent_files().is_empty());
    }
}
