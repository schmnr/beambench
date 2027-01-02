//! Owner policy for automation. This file is separate from importable app
//! preferences. No HTTP handler can change the running server's permissions.
use crate::response::ApiError;
use axum::{
    Json,
    extract::{MatchedPath, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    #[default]
    ReadOnly,
    Design,
    Setup,
    Full,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Deny,
    Confirm,
    Allow,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub level: Level,
    #[serde(default)]
    pub overrides: BTreeMap<String, Rule>,
}

use Level::{Design, Full, Setup};
/// Groups are also the stable keys for preferences, host files and localized labels.
const RULES: &[(&str, Level)] = &[
    ("edit", Design),
    ("files", Design),
    ("export", Design),
    ("workspace", Design),
    ("library", Design),
    ("delete_library", Full),
    ("discard_changes", Full),
    ("settings", Full),
    ("reset", Full),
    ("recovery", Full),
    ("profiles", Full),
    ("delete_profile", Full),
    ("materials", Setup),
    ("macros", Full),
    ("connect", Setup),
    ("home", Setup),
    ("auto_home", Full),
    ("advisories", Full),
    ("move", Setup),
    ("frame", Setup),
    ("air", Setup),
    ("origin", Setup),
    ("camera", Setup),
    ("camera_reset", Full),
    ("unlock", Setup),
    ("laser", Full),
    ("jobs", Full),
    ("tests", Full),
    ("production", Full),
    ("pedal", Full),
    ("overrides", Full),
    ("raw", Full),
    ("controller", Full),
    ("upload", Full),
    ("erase", Full),
    ("remote", Full),
    ("transfer", Full),
    ("account", Full),
    ("sign_in", Full),
    ("clipboard_read", Full),
    ("clipboard_write", Full),
    ("record", Full),
    ("submit", Full),
    ("links", Full),
    ("print", Full),
    ("updates", Full),
    ("system", Full),
];

impl Policy {
    #[cfg(test)]
    pub(crate) fn interactive() -> Self {
        Self {
            level: Full,
            overrides: RULES
                .iter()
                .map(|(key, _)| (key.to_string(), Rule::Confirm))
                .collect(),
        }
    }
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let p: Self = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        p.validate()?;
        Ok(p)
    }

    fn validate(&self) -> Result<(), String> {
        for key in self.overrides.keys() {
            if !RULES.iter().any(|(k, _)| k == key) {
                return Err(format!("Unknown automation permission {key}"));
            }
        }
        Ok(())
    }

    pub fn load() -> Self {
        beambench_service::persist::config_dir()
            .and_then(|d| std::fs::read(d.join("automation-permissions.json")).ok())
            .and_then(|data| Self::parse(&data).ok())
            .unwrap_or_default()
    }

    pub fn rule(&self, key: &str) -> Rule {
        if let Some(rule) = self.overrides.get(key) {
            return *rule;
        }
        match RULES.iter().find(|(k, _)| *k == key) {
            Some((_, min)) if self.level >= *min => {
                if self.level == Full {
                    Rule::Allow
                } else {
                    Rule::Confirm
                }
            }
            _ => Rule::Deny,
        }
    }
    pub fn describe(&self) -> Value {
        json!({"policy":self,"permissions":RULES.iter().map(|(key,min)|json!({
            "key":key,"level":min,"rule":self.rule(key)
        })).collect::<Vec<_>>()})
    }
    pub fn allows(&self, key: &str) -> bool {
        self.rule(key) != Rule::Deny
    }
    pub fn automatic(&self, key: &str) -> bool {
        self.rule(key) == Rule::Allow
    }
    /// Confirmation flags acknowledge effects. Callers must also check
    /// owner permissions, including when the client supplies both flags.
    pub fn start_confirmations(&self, motion: bool, laser: bool) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !motion && !(self.automatic("move") && self.automatic("jobs")) {
            missing.push("confirm_motion");
        }
        if !laser && !(self.automatic("laser") && self.automatic("jobs")) {
            missing.push("confirm_laser_on");
        }
        missing
    }

    pub fn require_all(&self, keys: &[&str]) -> Result<(), ApiError> {
        let missing: Vec<_> = keys.iter().copied().filter(|k| !self.allows(k)).collect();
        if let Some(first) = missing.first() {
            let (code, Json(mut body)) = self.require(first).unwrap_err();
            body["missing_permissions"] = json!(missing);
            if missing.len() > 1 {
                body["message"] = json!(format!(
                    "Missing permissions in Settings → Agent access: {}. Confirmation flags cannot override disabled permissions.",
                    missing.join(", ")
                ));
            }
            return Err((code, Json(body)));
        }
        Ok(())
    }
    pub fn require(&self, key: &str) -> Result<(), ApiError> {
        if key == "unclassified" {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error_code":"UNCLASSIFIED_OPERATION","permission":key,"level":self.level,
                    "message":"The host has no permission classification for this operation. It remains blocked. Check agent capabilities and the host build."
                })),
            ));
        }
        if self.allows(key) {
            return Ok(());
        }
        Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error_code":"PERMISSION_DENIED","permission":key,"level":self.level,
                "message":format!("The owner has disabled '{key}' in Settings → Agent access. A confirmation flag cannot override this.")
            })),
        ))
    }
}

#[derive(Clone, Default)]
pub struct Owner {
    policy: Arc<RwLock<Policy>>,
    // A CLI-launched workspace can reserve a secondary desktop slot later.
    // Keep any owner edits in the same settings folder we started from.
    directory: Option<std::path::PathBuf>,
}
impl Owner {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy: Arc::new(RwLock::new(policy)),
            directory: beambench_service::persist::config_dir(),
        }
    }
    pub fn current(&self) -> Policy {
        self.policy.read().map(|p| p.clone()).unwrap_or_default()
    }
    pub fn save(&self, policy: Policy) -> Result<(), String> {
        policy.validate()?;
        let mut guard = self.policy.write().map_err(|_| "Permissions unavailable")?;
        let path = self
            .directory
            .clone()
            .or_else(beambench_service::persist::config_dir)
            .ok_or("Missing configuration folder")?
            .join("automation-permissions.json");
        beambench_service::persist::write_json_atomic(
            &path,
            &serde_json::to_string_pretty(&policy).map_err(|e| e.to_string())?,
        )?;
        *guard = policy;
        Ok(())
    }
}

/// Resolve the owner rules after authentication and before any control lease
/// or job state is changed. Multiplexed routes finish the decision on their
/// typed, deserialized command, never on a client-supplied permission label.
pub(crate) async fn guard(
    State(owner): State<Owner>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let policy = owner.current();
    let path = request
        .uri()
        .path()
        .strip_prefix("/api/v1/")
        .unwrap_or_default()
        .trim_end_matches('/');
    let method = request.method();
    if path == "machine/bsl/cover" {
        policy.require("connect")?;
    }
    if matches!(path, "remote/start" | "remote/frame") {
        policy.require("remote")?;
    }
    if *method != Method::GET && *method != Method::HEAD {
        let key = match path {
            "machine/emergency-stop"
            | "desktop/run"
            | "workflows/project"
            | "workflows/vector"
            | "workflows/variable_text"
            | "workflows/art_library"
            | "workflows/quality_test"
            | "vector/normalize"
            | "preview/generate"
            | "preview/stats"
            | "jobs/preflight"
            | "jobs/review"
            | "design/transaction/plan" => None,
            "design/render" | "preview/export/gcode" => Some("export"),
            "projects" | "projects/close" | "projects/open" | "projects/save"
            | "projects/save-as" | "projects/replace" => Some("files"),
            "projects/recovery/restore" | "projects/recovery/discard" => Some("recovery"),
            "design/transaction/apply" | "assets/import" | "workflows/nest" => Some("edit"),
            "app/settings" => Some("settings"),
            "machine/home" => Some("home"),
            "machine/jog" => Some("move"),
            "machine/test-air" => Some("air"),
            "machine/unlock" => Some("unlock"),
            "machine/set-origin" | "machine/reset-origin" => Some("origin"),
            "machine/send" | "console" => Some("raw"),
            "machine/discover"
            | "machine/discover/cancel"
            | "machine/disconnect"
            | "machine/connect"
            | "machine/connect/controller/serial"
            | "machine/connect/controller/network"
            | "machine/connect/controller/continue"
            | "machine/connect/usb" => Some("connect"),
            "machine/bsl/cover-observation" | "machine/g3/cover-observation" => Some("profiles"),
            "machine/overrides/feed" | "machine/overrides/spindle" | "machine/overrides/reset" => {
                Some("overrides")
            }
            "jobs/start" | "jobs/start-reviewed" | "jobs/resume" | "remote/start" => {
                policy.require_all(&["laser", "move", "jobs"])?;
                None
            }
            "jobs/cancel" | "jobs/pause" => Some("jobs"),
            "jobs/frame" | "remote/frame" => {
                policy.require("move")?;
                Some("frame")
            }
            "remote/connect" => {
                policy.require("remote")?;
                Some("connect")
            }
            "remote/prepare" => {
                policy.require("remote")?;
                Some("transfer")
            }
            "remote/claim" | "remote/release" | "remote/origin" => Some("remote"),
            "camera/alignment/reset" | "camera/calibration/reset" => Some("camera_reset"),
            "camera/overlay/render" => {
                policy.require_all(&["export", "camera"])?;
                None
            }
            // Keep explicit rules (including normalized trailing slashes)
            // ahead of the router fallback. Only classify matched prefixes.
            _ if request.extensions().get::<MatchedPath>().is_none() => {
                return Err((
                    StatusCode::NOT_FOUND,
                    Json(json!({
                        "error_code":"UNSUPPORTED_ENDPOINT",
                        "http_status":404,
                        "endpoint":request.uri().path(),
                        "message":"This host does not provide this API endpoint. Check agent capabilities and the host build."
                    })),
                ));
            }
            _ if path.starts_with("camera/") => Some("camera"),
            _ if path.starts_with("profiles/") && *method == Method::DELETE => {
                Some("delete_profile")
            }
            _ if path.starts_with("profiles/") || path == "profiles" => Some("profiles"),
            _ if path.starts_with("macros/") && path.ends_with("/run") => Some("raw"),
            _ if path.starts_with("macros/") || path == "macros" => Some("macros"),
            _ if path.starts_with("materials/") && path.ends_with("/apply") => Some("edit"),
            _ if path.starts_with("materials/") || path == "materials" => Some("materials"),
            _ if path.starts_with("export/") => Some("export"),
            _ if path.starts_with("projects/") || path.starts_with("vector/") => Some("edit"),
            _ => Some("unclassified"),
        };
        if let Some(key) = key {
            policy.require(key)?;
        }
    }
    request.extensions_mut().insert(owner);
    request.extensions_mut().insert(policy);
    Ok(next.run(request).await)
}

impl Policy {
    pub fn auto_home(&self, requested: bool) -> bool {
        self.allows("home")
            && self.allows("auto_home")
            && (requested || (self.automatic("home") && self.automatic("auto_home")))
    }
    pub fn advisories(&self, requested: bool) -> bool {
        self.automatic("advisories") || (self.allows("advisories") && requested)
    }
    pub fn discard_mode(&self, requested: bool) -> beambench_service::ops::project::DiscardChanges {
        use beambench_service::ops::project::DiscardChanges;
        if self.allows("discard_changes") {
            DiscardChanges::confirmed(self.discard(requested))
        } else {
            DiscardChanges::Denied
        }
    }
    pub fn discard(&self, requested: bool) -> bool {
        self.automatic("discard_changes") || (self.allows("discard_changes") && requested)
    }
    pub fn check_workflow(&self, group: &str, name: &str) -> Result<(), ApiError> {
        for key in Self::workflow_requirements(group, name) {
            self.require(key)?;
        }
        Ok(())
    }

    /// Test framing additionally depends on the active profile.
    pub fn workflow_requirements(group: &str, name: &str) -> &'static [&'static str] {
        match (group, name) {
            (
                "project",
                "count_duplicates"
                | "get_project"
                | "get_undo_state"
                | "get_project_layers"
                | "get_project_objects"
                | "get_project_object"
                | "select_all_in_layer"
                | "select_contained_shapes"
                | "select_similar_shapes",
            )
            | (
                "vector",
                "get_editable_path"
                | "boolean_assistant_preview"
                | "preview_offset_shapes"
                | "count_open_paths_with_tolerance"
                | "get_path_vertices"
                | "get_fillet_candidates"
                | "preview_trim_segment",
            )
            | ("art_library", "get_art_libraries")
            | ("quality_test", "quality_test_preview")
            | (
                "variable_text",
                "generate_batch_preview"
                | "parse_merge_fields"
                | "resolve_variable_text"
                | "load_csv_file",
            ) => &[],
            // Some selection operations detach matching children from groups.
            // They change the saved document and participate in undo.
            ("project" | "vector", _)
            | ("quality_test", "quality_test_create_material_on_canvas")
            | ("art_library", "insert_art_library_item_to_project") => &["edit"],
            ("art_library", "delete_art_library") => &["delete_library"],
            ("art_library", _) => &["library"],
            ("variable_text", _) => &["edit"],
            ("quality_test", "quality_test_frame") => &["move", "frame"],
            ("quality_test", "quality_test_start") => &["move", "laser", "tests"],
            ("quality_test", "quality_test_export_gcode" | "export_material_test_recipes") => {
                &["export"]
            }
            ("quality_test", "import_material_test_recipes") => &["materials"],
            _ => &["unclassified"],
        }
    }
}

impl Policy {
    /// Each operation has a primary purpose plus independent effects. For
    /// example allowing settings changes cannot enable raw commands or a job.
    pub fn requirements(
        &self,
        op: &crate::routes::desktop::Operation,
        input: &serde_json::Map<String, Value>,
        flags: &[&str],
    ) -> Vec<&'static str> {
        let name = op.name;
        let field = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
        let main = match name {
            "production_auto_start" if input.get("enabled") == Some(&Value::Bool(false)) => {
                return vec![];
            }
            "set_galvo_foot_pedal_armed" if input.get("armed") == Some(&Value::Bool(false)) => {
                return vec![];
            }
            "bsl_height_action"
                if matches!(
                    input.get("action").and_then(|v| v["kind"].as_str()),
                    Some("status" | "test_status")
                ) =>
            {
                return vec![];
            }
            "apply_matching_material" => "edit",
            "read_e3_status" | "onboarding_artisan_status" => "connect",
            "preview_e3_timing" | "inspect_e3_lens" | "request_output_off" => return vec![],
            "send_device_file" if flags.is_empty() => return vec![],
            "send_device_file" => "upload",
            "lumos_monitor" => match input.get("request").and_then(|r| r["action"].as_str()) {
                Some("current" | "stop") => return vec![],
                Some("poll") => "connect",
                _ => "jobs",
            },
            "topwisdom_panel_control" if field("action") == "stop" => return vec![],
            "topwisdom_panel_control" => "controller",
            "open_laser_window" => "system",
            "remote_emergency_stop"
            | "laser_fire_stop"
            | "machine_jog_cancel"
            | "finish_framing" => return vec![],
            "workspace_state"
            | "get_agent_permissions"
            | "workspace_update_status"
            | "get_grbl_settings"
            | "read_ruida_settings"
            | "get_job_recovery"
            | "get_controller_info"
            | "get_machine_coordinates_valid"
            | "get_machine_discovery_state"
            | "get_machine_runtime_state"
            | "get_saved_positions"
            | "get_session_state"
            | "get_camera_alignment"
            | "get_camera_calibration"
            | "get_camera_overlay_state"
            | "get_app_status"
            | "get_build_info"
            | "get_image_presets"
            | "get_system_fonts"
            | "get_update_environment_blocker"
            | "get_recent_files"
            | "get_plan_stats"
            | "capture_pin_point_position"
            | "get_print_and_cut_state"
            | "get_asset_data"
            | "check_recovery_files"
            | "get_protocol_capture_status"
            | "get_connection_diagnostics"
            | "laser_catalog_presets"
            | "get_laser_window_number"
            | "cylinder_status"
            | "generate_plan"
            | "render_print_document"
            | "workspace_assist"
            | "workspace_measure"
            | "measure_artwork"
            | "workspace_backups"
            | "controller_backups"
            | "production_status"
            | "workspace_shortcuts"
            | "workspace_status" => return vec![],
            "onboarding_payload" if field("adapter") == "offline" => "workspace",
            "record_transfers" if field("adapter") == "offline" => {
                return vec![];
            }
            "workspace_action" => match field("action") {
                "file.open" | "file.save" | "file.save_as" => "files",
                "file.print_black" => "print",
                "file.export" | "file.save_processed_bitmap" | "file.save_machine_files" => {
                    "export"
                }
                s if s.starts_with("window.artwork_display.") => "settings",
                "window.smooth_edges"
                | "window.toggle_wireframe_filled"
                | "app.hotkeys"
                | "app.preferences"
                | "edit.settings" => "settings",
                "app.check_for_updates" => "updates",
                "help.quick_help" | "help.tutorials" => "links",
                "machine.setup" => "profiles",
                "laser.optimization" => "edit",
                "window.panel.camera" => "camera",
                s if s.starts_with("edit.")
                    || s.starts_with("arrange.")
                    || s.starts_with("tools.")
                    || s == "file.import" =>
                {
                    "edit"
                }
                s if s.starts_with("language.") => "settings",
                _ => "workspace",
            },
            "workspace_dialog" if !matches!(field("command"), "close" | "resize") => {
                match field("id").rsplit_once('-').map(|a| a.0) {
                    Some("settings-dialog" | "hotkey-editor-dialog") => "settings",
                    Some(
                        "device-settings-dialog"
                        | "device-file-import-review"
                        | "galvo-config-import-review"
                        | "galvo-field-cal-dialog"
                        | "machine-profile-dialog",
                    ) => "profiles",
                    Some("art-library-dialog") => "library",
                    Some("feedback-report-dialog") => match field("command") {
                        "save" => "export",
                        "submit" => "submit",
                        _ => "workspace",
                    },
                    Some("clb-import-review") => "materials",
                    Some("ruida-send-job-dialog") => "upload",
                    Some(
                        "camera-calibration-dialog" | "camera-alignment-dialog" | "camera-window",
                    ) => "camera",
                    Some("preview-window" | "qt-g3-focus-dialog") => "workspace",
                    Some(dialog) if dialog.starts_with("qt-") => match field("command") {
                        "generate_preview" | "show_preview" => "workspace",
                        "apply" => "edit",
                        _ => "profiles",
                    },
                    Some("print-dialog") => "print",
                    Some("unsaved-changes-dialog") => "files",
                    _ => "edit",
                }
            }
            "workspace_preferences"
                if matches!(
                    field("tab"),
                    "craftgineer" | "printcutcarve" | "connections"
                ) =>
            {
                "account"
            }
            "workspace_discard" => "discard_changes",
            "workspace_remote_mode"
            | "remote_status"
            | "remote_review"
            | "remote_host_settings" => "remote",
            "workspace_live_camera" => "camera",
            "workspace_canvas" => "edit",
            "workspace_update" => "updates",
            "restore_controller_backup" => "controller",
            "workspace_first_use" | "workspace_first_use_report" => "record",
            "workspace_first_use_status"
            | "list_printers"
            | "check_job_continue"
            | "bsl_status_available"
            | "bsl_work_light_configured"
            | "bsl_focus_reference"
            | "bsl_height_points"
            | "inspect_bsl_import"
            | "preview_clb_material_library" => return vec![],
            "read_bsl_axes"
            | "read_bsl_board_status"
            | "read_bsl_inputs"
            | "inspect_bsl_usb"
            | "discover_bsl_setup" => "connect",
            "workspace_light" => "profiles",
            "production_auto_start" => "production",
            "set_galvo_foot_pedal_armed" => "pedal",
            "connected_library_connect" => "sign_in",
            "remote_host_prepare" => "transfer",
            "remote_start" | "remote_resume" | "remote_pause" | "remote_cancel"
            | "start_job_continue" | "ruida_run_file" => "jobs",
            "remote_unlock" => "unlock",
            "remote_home" => "home",
            "remote_connect"
            | "begin_usb_controller_connection"
            | "connect_machine_candidate"
            | "connect_serial_manually"
            | "start_machine_discovery"
            | "cancel_machine_discovery"
            | "list_jcz_usb_devices"
            | "list_lihuiyu_usb_devices" => "connect",
            "ruida_send_job" | "ruida_upload_rd_file" => "upload",
            "ruida_delete_files" => "erase",
            "set_bsl_door_check" | "set_galvo_io_config" | "set_galvo_source_limits" => "settings",
            "inspect_onboarding_settings"
            | "onboarding_adapters"
            | "preview_custom_gcode_dialect"
            | "rehearse_bsl_artwork"
            | "rehearse_bsl_frame"
            | "ruida_list_files"
            | "preview_feedback_report"
            | "preview_onboarding_report"
            | "virtual_machine_catalog"
            | "virtual_machine_matrix"
            | "virtual_machine_trace" => return vec![],
            "set_grbl_setting"
            | "write_grbl_settings"
            | "write_ruida_settings"
            | "pair_xtool_v2"
            | "ruida_apply_rotary_settings" => "controller",
            "allow_usb_access" => "system",
            "reset_camera_alignment" | "reset_camera_calibration" => "camera_reset",
            "capture_aliencell_camera" | "capture_xtool_v2_camera" => "camera",
            "read_clipboard_artwork" | "read_clipboard_text" => "clipboard_read",
            "write_clipboard_text" => "clipboard_write",
            "print_current_webview" | "print_to_printer" => "print",
            "open_external_url" | "connected_library_open_website" => "links",
            "save_macro" => "macros",
            "save_material_preset" | "import_reviewed_material_presets" => "materials",
            "discard_job_recovery" | "restore_recovery" | "discard_recovery_file" => "recovery",
            "export_machine_profile"
            | "export_preferences"
            | "save_feedback_report"
            | "save_recording"
            | "onboarding_save_payload"
            | "backup_bsl_board"
            | "backup_bsl_board_to"
            | "autosave_project" => "export",
            _ if flags.contains(&"confirm_submit") => "submit",
            _ if flags.contains(&"confirm_recording") => "record",
            _ if op.group == "connected_library" => "account",
            _ if op.group == "remote_host" && name != "remote_frame" => "remote",
            _ if flags.contains(&"confirm_destructive") => "reset",
            _ if name.contains("frame") && flags.contains(&"confirm_motion") => "frame",
            _ if flags.contains(&"confirm_laser_on") => "tests",
            _ if flags.contains(&"confirm_motion") => "move",
            _ if op.edits_project => "edit",
            _ => match op.group {
                "agent" | "desktop_instance" => "workspace",
                "export" | "test_center" => "export",
                "camera" => "camera",
                "app" => "settings",
                "machine" | "galvo_config" | "galvo_field_cal" | "ruida_files" | "onboarding" => {
                    "profiles"
                }
                "import" | "planner" => "edit",
                "feedback" | "payload" => "record",
                _ => "system",
            },
        };
        let mut keys = vec![main];
        let mut add = |key| {
            if !keys.contains(&key) {
                keys.push(key)
            }
        };
        if name == "workspace_dialog"
            && main == "camera"
            && matches!(field("command"), "place_pattern" | "save_pattern")
        {
            add("edit");
        }
        if name == "send_device_file" && flags.contains(&"confirm_laser_on") {
            add("jobs");
            if input.get("request").is_some_and(|r| r["frame"] == true) {
                add("frame");
            }
        }
        if op.group == "remote_host" {
            add("remote")
        }
        if name == "workspace_preferences" && main == "account" {
            add("workspace")
        }
        if matches!(
            name,
            "workspace_layout" | "workspace_action" | "workspace_preferences"
        ) && (field("panel") == "camera" || field("action") == "window.panel.camera")
        {
            add("camera")
        }
        if matches!(
            name,
            "import_preferences" | "restore_kept_settings" | "reset_preferences"
        ) {
            add("settings")
        }
        if matches!(
            name,
            "start_protocol_capture"
                | "save_recording"
                | "save_feedback_report"
                | "onboarding_save_payload"
        ) || (name.starts_with("galvo_field_cal_")
            && (name.contains("save") || name.contains("export")))
        {
            add("export")
        }
        if matches!(name, "set_galvo_foot_pedal_armed" | "production_auto_start")
            && (input.get("armed") == Some(&Value::Bool(true))
                || input.get("enabled") == Some(&Value::Bool(true)))
        {
            add("jobs")
        }
        if op.edits_project {
            add("edit")
        }
        if flags.contains(&"confirm_motion") && main != "home" || name == "remote_resume" {
            add("move")
        }
        if flags.contains(&"confirm_laser_on") || name == "remote_resume" {
            add("laser")
        }
        if flags.contains(&"confirm_submit") {
            add("submit")
        }
        if flags.contains(&"confirm_device_write") && !matches!(main, "upload" | "erase") {
            add("controller")
        }
        if name == "connected_library_connect" {
            add("account")
        }
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApiConfig, ApiServer};
    use axum::body::{Body, to_bytes};
    use beambench_service::ServiceContext;
    use tower::ServiceExt;

    fn server(policy: Policy) -> axum::Router {
        ApiServer::new(ApiConfig::default(), Arc::new(ServiceContext::new()))
            .with_permissions(Owner::new(policy))
            .router()
    }
    async fn post(app: &axum::Router, path: &str, input: Value) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::post(format!("/api/v1/{path}"))
                    .header("host", format!("127.0.0.1:{}", ApiConfig::default().port))
                    .header("content-type", "application/json")
                    .body(Body::from(input.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let data = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (
            status,
            serde_json::from_slice(&data).unwrap_or_else(|_| json!(String::from_utf8_lossy(&data))),
        )
    }

    #[tokio::test]
    async fn unsupported_endpoint_and_unclassified_operation_are_not_owner_overrides() {
        let policy = Policy::interactive();
        let (code, body) = policy.require("unclassified").unwrap_err();
        assert_eq!(code, StatusCode::FORBIDDEN);
        assert_eq!(body.0["error_code"], "UNCLASSIFIED_OPERATION");
        let (status, body) = post(&server(policy), "jobs/missing", json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error_code"], "UNSUPPORTED_ENDPOINT");
        assert_eq!(body["endpoint"], "/api/v1/jobs/missing");
        let (status, body) = post(&server(Policy::default()), "camera/missing", json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error_code"], "UNSUPPORTED_ENDPOINT");
    }

    #[test]
    fn start_collects_effects_without_changing_owner_rules() {
        let mut p = Policy {
            level: Full,
            ..Default::default()
        };
        assert!(p.start_confirmations(false, false).is_empty());
        p.overrides.insert("jobs".into(), Rule::Confirm);
        assert_eq!(
            p.start_confirmations(false, false),
            ["confirm_motion", "confirm_laser_on"]
        );
        assert_eq!(p.start_confirmations(true, false), ["confirm_laser_on"]);
        assert_eq!(p.start_confirmations(false, true), ["confirm_motion"]);
        assert!(p.start_confirmations(true, true).is_empty());
        p.overrides.insert("laser".into(), Rule::Deny);
        assert!(p.require_all(&["move", "jobs", "laser"]).is_err());
    }

    #[tokio::test]
    async fn camera_reports_both_missing_permissions_and_focus_effects_survive_full_access() {
        let (status, denied) = post(
            &server(Policy::default()),
            "camera/overlay/render",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(denied["missing_permissions"], json!(["export", "camera"]));
        let full = server(Policy {
            level: Full,
            ..Default::default()
        });
        for (path, body) in [
            ("jobs/start", json!({"include_disabled":[]})),
            ("jobs/start", json!({"review_only":true})),
            ("jobs/start-reviewed", json!({})),
        ] {
            assert_eq!(post(&full, path, body).await.0, StatusCode::BAD_REQUEST);
        }
        let (status, validated) = post(
            &full,
            "desktop/run",
            json!({
                "operation":"autofocus_bsl", "input":{"source":"diode"}, "validate_only":true
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{validated}");
        assert_eq!(validated["confirmation"], json!([]));
        for key in ["motion", "laser", "pilot_light", "lift_may_move"] {
            assert_eq!(validated["effects"][key], true, "{validated}");
        }
        assert_eq!(validated["effects"]["standalone_cover_check"], false);
    }

    #[tokio::test]
    async fn grouped_selections_and_saved_images_require_their_write_permissions() {
        let mut policy = Policy::default();
        for action in [
            "select_open_shapes",
            "select_open_shapes_set_to_fill",
            "select_shapes_smaller_than_selected",
        ] {
            assert!(policy.check_workflow("project", action).is_err());
        }
        assert!(
            policy
                .check_workflow("project", "get_project_objects")
                .is_ok()
        );
        assert!(
            policy
                .check_workflow("project", "select_all_in_layer")
                .is_ok()
        );
        policy.overrides.insert("camera".into(), Rule::Allow);
        policy.overrides.insert("edit".into(), Rule::Allow);
        let app = server(policy);
        let (status, _) = post(&app, "camera/capture", json!({"output_path":"frame.png"})).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = post(&app, "projects/", json!({"name":"untitled"})).await;
        assert!(matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ));
    }
    #[test]
    fn dialog_commands_obey_the_corresponding_effect_permissions() {
        let op = crate::routes::desktop::Operation {
            name: "workspace_dialog",
            group: "agent",
            description: "",
            fields: &[],
            result: "",
            confirmation: &[],
            edits_project: false,
        };
        for (id, command, key) in [
            ("ruida-send-job-dialog-1", "apply", "upload"),
            ("qt-material-dialog-1", "save_recipe", "profiles"),
            ("qt-material-dialog-1", "apply", "edit"),
            ("qt-material-dialog-1", "generate_preview", "workspace"),
            ("qt-g3-focus-dialog-1", "change", "workspace"),
            ("preview-window-5", "fit", "workspace"),
            ("device-file-import-review-3", "toggle_0", "profiles"),
            ("clb-import-review-4", "apply", "materials"),
            ("hotkey-editor-dialog-5", "change", "settings"),
            ("camera-alignment-dialog-4", "apply", "camera"),
            ("preflight-dialog-42", "reduce_speed", "edit"),
            ("print-dialog-3", "close", "workspace"),
            ("feedback-report-dialog-3", "submit", "submit"),
            ("feedback-report-dialog-3", "save", "export"),
            ("art-library-dialog-1", "apply", "library"),
        ] {
            let body = json!({"id": id, "command": command});
            assert_eq!(
                Policy::default().requirements(&op, body.as_object().unwrap(), &[]),
                [key],
                "{id}"
            );
        }
    }

    #[test]
    fn persistent_display_shortcuts_always_use_the_settings_permission() {
        let p = Policy {
            level: Design,
            ..Default::default()
        };
        let op = crate::routes::desktop::Operation {
            name: "workspace_action",
            group: "agent",
            description: "",
            fields: &[],
            result: "",
            confirmation: &[],
            edits_project: false,
        };
        for action in [
            "window.toggle_wireframe_filled",
            "window.artwork_display.filled",
            "window.artwork_display.wireframe",
            "window.artwork_display.by_layer",
            "window.smooth_edges",
        ] {
            let body = json!({"action":action});
            assert_eq!(
                p.requirements(&op, body.as_object().unwrap(), &[]),
                ["settings"],
                "{action}"
            );
        }
    }

    #[test]
    fn presets_are_ordered_and_owner_overrides_are_explicit() {
        let mut p = Policy::default();
        assert!(RULES.iter().all(|(key, _)| !p.allows(key)));
        assert!(Policy::parse(br#"{"level":"full","overrides":{"typo":"allow"}}"#).is_err());
        assert!(Policy::parse(br#"{"level":"full","overrides":{"jobs":"unknown"}}"#).is_err());
        p.level = Design;
        assert!(p.allows("edit") && !p.allows("connect"));
        p.level = Setup;
        assert!(p.allows("frame") && !p.allows("laser") && !p.auto_home(false));
        assert!(!p.auto_home(true) && !p.discard(true) && !p.allows("profiles"));
        p.level = Full;
        assert!(p.auto_home(false) && p.advisories(false) && p.discard(false));
        assert!(!p.allows("unknown"));
        p.overrides.insert("auto_home".into(), Rule::Deny);
        p.overrides.insert("advisories".into(), Rule::Confirm);
        assert!(!p.auto_home(true) && !p.advisories(false) && p.advisories(true));
        let roundtrip = Policy::parse(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p.describe(), roundtrip.describe());
    }

    #[tokio::test]
    async fn read_only_denies_mutations_even_with_flags_and_allows_stop() {
        let app = server(Policy::default());
        for (path, body) in [
            (
                "jobs/start",
                json!({"confirm_laser_on":true,"confirm_motion":true}),
            ),
            ("machine/jog", json!({"confirm_motion":true})),
            ("projects", json!({"name":"test"})),
            ("workflows/project", json!({"command":"add_layer"})),
            (
                "desktop/run",
                json!({"operation":"reset_preferences","confirmations":["confirm_destructive"]}),
            ),
            ("remote/claim", json!({})),
            ("app/settings", json!({"api_enabled":true})),
            (
                "console",
                json!({"line":"M3","confirm_laser_on":true,"confirm_raw_gcode":true}),
            ),
        ] {
            let (status, body) = post(&app, path, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            assert_eq!(body["error_code"], "PERMISSION_DENIED");
        }
        let (status, body) = post(&app, "machine/emergency-stop", json!({})).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{body}");
        assert_ne!(status, StatusCode::PRECONDITION_REQUIRED);
        let (status, body) = post(
            &app,
            "desktop/run",
            json!({"operation":"measure_artwork","input":{"mode":"linear","points":[[0,0],[3,4]]}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["length_mm"], 5.);
    }

    #[tokio::test]
    async fn validation_explains_permission_without_triggering_hardware() {
        let mut p = Policy {
            level: Full,
            ..Default::default()
        };
        for (key, rule) in [
            ("laser", Rule::Deny),
            ("move", Rule::Confirm),
            ("print", Rule::Confirm),
        ] {
            p.overrides.insert(key.to_string(), rule);
        }
        let app = server(p);
        for (operation, input, allowed, flags) in [
            (
                "set_galvo_foot_pedal_armed",
                json!({"armed":true}),
                false,
                json!(["confirm_motion", "confirm_laser_on"]),
            ),
            (
                "production_auto_start",
                json!({"enabled":false}),
                true,
                json!([]),
            ),
            (
                "set_galvo_foot_pedal_armed",
                json!({"armed":false}),
                true,
                json!([]),
            ),
            (
                "production_auto_start",
                json!({"enabled":true}),
                false,
                json!(["confirm_motion", "confirm_laser_on"]),
            ),
            (
                "print_to_printer",
                json!({"printer":"example"}),
                true,
                json!(["confirm_print"]),
            ),
            (
                "set_grbl_setting",
                json!({"key":30,"value":1000}),
                true,
                json!([]),
            ),
        ] {
            let (status, body) = post(
                &app,
                "desktop/run",
                json!({"operation":operation,"input":input,"validate_only":true}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{operation}: {body}");
            assert_eq!(body["allowed"], allowed, "{operation}: {body}");
            assert_eq!(body["confirmation"], flags, "{operation}: {body}");
        }
    }

    #[tokio::test]
    async fn raw_commands_check_all_effects_before_any_delivery() {
        let app = server(Policy::interactive());
        for (line, expected) in [
            ("G91X5", "confirm_motion"),
            ("M04S5", "confirm_laser_on"),
            ("M106", "confirm_laser_on"),
            ("M8", "confirm_air_assist"),
            ("~", "confirm_motion"),
            ("$30=500", "confirm_device_write"),
            ("M502", "confirm_destructive"),
        ] {
            let (status, body) = post(
                &app,
                "machine/send",
                json!({"line":line,"confirm_raw_gcode":true}),
            )
            .await;
            assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{line}: {body}");
            assert!(
                body["missing"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(expected)),
                "{line}: {body}"
            );
        }
    }
}
