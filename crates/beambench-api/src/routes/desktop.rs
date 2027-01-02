//! Typed operations shared with the background host, plus optional desktop integrations.
use crate::response::{ApiError, confirmation_required, map_service_error, validate_output_path};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, State},
    routing::{get, post},
};
use beambench_service::{ServiceContext, ServiceError, ServiceResult};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/desktop.rs"));
pub fn shared_operations() -> &'static [Operation] {
    OPERATIONS
}
pub fn argument<T: DeserializeOwned>(
    input: &mut Map<String, Value>,
    key: &str,
) -> ServiceResult<T> {
    beambench_service::ops::workflows::strict_input(input.remove(key).unwrap_or(Value::Null))
        .map_err(|e| ServiceError::invalid_input(format!("{key}: {e}")))
}

pub fn encode<T: Serialize>(value: T) -> ServiceResult<Value> {
    serde_json::to_value(value).map_err(|e| ServiceError::internal(e.to_string()))
}

pub fn command_error<T: Serialize>(error: T) -> ServiceError {
    let details = serde_json::to_value(error).unwrap_or_default();
    let message = details
        .as_str()
        .or_else(|| details["message"].as_str())
        .unwrap_or("Desktop operation failed");
    ServiceError::invalid_state(message).with_details(details)
}

#[derive(Serialize)]
pub struct Field {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub ty: &'static str,
    pub required: bool,
    pub file: bool,
}

#[derive(Serialize, Clone)]
pub struct Operation {
    pub name: &'static str,
    pub group: &'static str,
    pub description: &'static str,
    pub fields: &'static [Field],
    pub confirmation: &'static [&'static str],
    pub result: &'static str,
    pub edits_project: bool,
}

type Dispatch = dyn Fn(&str, Map<String, Value>, bool) -> ServiceResult<Value> + Send + Sync;

#[derive(Clone)]
pub struct Desktop {
    pub background: bool,
    pub focus_camera: Arc<dyn Fn() -> ServiceResult<Box<dyn Send>> + Send + Sync>,
    pub services: Arc<crate::commands::Integrations>,
    pub operations: &'static [Operation],
    pub dispatch: Arc<Dispatch>,
}

pub(super) fn document_changed(ctx: &ServiceContext, replaced: bool) {
    let path = ctx.project_path.lock().ok().and_then(|p| p.clone());
    ctx.emit_event(
        "project.api.document",
        json!({"path":path,"replaced":replaced}),
    );
}

pub fn router() -> Router<Arc<ServiceContext>> {
    Router::new().route("/schema", get(schema)).route(
        "/run",
        post(run).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
    )
}

/// Only these two dialog fields carry paths. Other strings, including text
/// templates and passwords, must pass through unchanged.
pub fn dialog_file_field(operation: &str, input: &serde_json::Map<String, Value>) -> bool {
    operation == "workspace_dialog"
        && input.get("command").and_then(Value::as_str) == Some("change")
        && matches!(
            input.get("field").and_then(Value::as_str),
            Some("csvPath" | "photoPath")
        )
}

/// File inputs inside structured arguments. The client resolves these in the
/// caller's directory before the host checks the resulting path.
pub fn nested_paths(operation: &str) -> &'static [&'static str] {
    match operation {
        "start_protocol_capture" => &["/config/output_path"],
        "inspect_bsl_import" => &["/selection/parameter_root"],
        "save_machine_profile" => &["/profile/galvo/correction_file"],
        "save_galvo_lens_slot" => &["/slot/cor_file_path", "/slot/bsl_area_profile"],
        "begin_usb_controller_connection" => &["/galvo/correction_file"],
        "apply_bsl_import" => &[
            "/draft/galvo/correction_file",
            "/draft/area/red/grid_path",
            "/draft/area/blue/grid_path",
            "/draft/height_table/path",
            "/draft/camera_calibration/path",
        ],
        _ => &[],
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LocalAutomationOnly;

/// Determined from the accepted socket even when remote automation is enabled.
#[derive(Clone, Copy)]
pub(crate) struct NetworkClient;

pub(crate) fn local_device_only(name: &str) -> bool {
    matches!(
        name,
        "onboarding_artisan_status"
            | "read_e3_status"
            | "send_device_file"
            | "lumos_monitor"
            | "topwisdom_panel_control"
    )
}

pub(super) fn host_mode(desktop: Option<&Desktop>) -> &'static str {
    match desktop {
        None => "headless",
        Some(d) if d.background => "background_workspace",
        Some(_) => "desktop",
    }
}

// A picker cannot run without a display. Offer its direct variant with
// explicit arguments and dispatch through the original validation and policy.
const DIRECT: [(&str, &str); 6] = [
    ("pick_and_import_files", "import_files"),
    ("backup_bsl_board", "backup_bsl_board_to"),
    ("onboarding_passive_usb", "record_usb"),
    ("onboarding_payload", "record_transfers"),
    ("onboarding_save_payload", "save_recording"),
    ("onboarding_settings", "inspect_onboarding_settings"),
];

fn adjust_defaults() -> Value {
    let mut input = json!(beambench_common::RasterAdjustments::default());
    let settings = json!(beambench_core::RasterSettings::default());
    for key in [
        "mode",
        "dpi",
        "pass_through",
        "halftone_cells_per_inch",
        "halftone_angle_deg",
        "newsprint_angle_deg",
        "newsprint_frequency",
    ] {
        input[key] = settings[key].clone();
    }
    input["negative"] = json!(false);
    input["pixel_sample"] = json!(false);
    input
}

fn trace_defaults() -> Value {
    json!({"threshold":128,"cutoff":0,"turdsize":2,"alphamax":1.0,"opttolerance":0.2,"trace_alpha":false,"sketch_trace":false,"delete_source":false,"compound":false})
}

/// The workspace delegates edits to the editor, which owns its own transaction
/// lock. Describe that effect independently from direct dispatch and locking.
pub fn describe_project_effect(op: &mut Value) {
    if matches!(
        op["name"].as_str(),
        Some(
            "workspace_canvas"
                | "workspace_dialog"
                | "workspace_action"
                | "apply_matching_material"
        )
    ) {
        op["edits_project"] = json!(true);
        op["project_effect"] = json!("conditional");
    }
}

fn edit_prediction(op: &Operation, input: &Map<String, Value>) -> (bool, &'static str) {
    let field = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let known = match op.name {
        "workspace_canvas" => match field("command") {
            "preview" | "cancel" | "isolate" | "hover" => Some(false),
            "drag"
                if matches!(
                    field("tool"),
                    "rectangle" | "rect" | "ellipse" | "polygon" | "star" | "line" | "move"
                ) =>
            {
                Some(true)
            }
            _ => None,
        },
        "workspace_action" => match field("action") {
            "edit.undo" | "edit.redo" | "edit.delete" | "edit.duplicate" | "edit.cut"
            | "edit.paste" => Some(true),
            "edit.select_all" | "edit.invert_selection" | "tools.barcode" | "tools.rectangle" => {
                Some(false)
            }
            _ => None,
        },
        "workspace_dialog" => match field("command") {
            "close" | "resize" | "preview" => Some(false),
            "apply" if field("id").starts_with("barcode-dialog-") => Some(true),
            _ => None,
        },
        "apply_matching_material" => Some(input.get("reviewed").is_some_and(Value::is_string)),
        _ => Some(op.edits_project),
    };
    match known {
        Some(true) => (true, "edit"),
        Some(false) => (false, "none"),
        None => (true, "conditional"),
    }
}

/// Also used by offline CLI discovery and when a host predates example inputs.
pub fn add_example_inputs(operation: &mut Value) {
    if operation.get("example_inputs").is_some() {
        return;
    }
    let object_id = "<raster object UUID>";
    let inputs = match operation["name"].as_str().unwrap_or_default() {
        "workspace_action" => json!([{"action":"edit.select_all","selected_ids":[]}]),
        "workspace_dialog" => {
            json!([{"id":"barcode-dialog-1","command":"change","field":"data","value":"Part 42"}])
        }
        "workspace_canvas" => {
            json!([{"tool":"select","command":"isolate","path":[],"project_id":"00000000-0000-0000-0000-000000000001"}])
        }
        "workspace_preview" => json!([{"id":"new"}]),
        "workspace_assist" => {
            json!([{"task":"list"},{"task":"grbl_calibrate","input":{"current":100,"requested":10,"measured":9}}])
        }
        "lumos_monitor" => json!([{"request":{"action":"current"}}]),
        "topwisdom_panel_control" => {
            json!([{"action":"stop","profile_id":"00000000-0000-0000-0000-000000000001"}])
        }
        "connected_library_status" => json!([
            {"provider":"printcutcarve","restore":false},
            {"provider":"craftgineer","restore":false}
        ]),
        "connected_library_collections" => json!([{"provider":"printcutcarve","q":""}]),
        "connected_library_files" => json!([
            {"provider":"printcutcarve","collection":"PACK_ID","q":""},
            {"provider":"craftgineer","q":""},
            {"provider":"craftgineer","q":"turtle"}
        ]),
        "connected_library_search" => json!([
            {"provider":"printcutcarve","q":"sea turtle"},
            {"provider":"printcutcarve","q":"sea turtle","collection":"PACK_ID"}
        ]),
        "auto_adjust_image" | "trace_image_colors" => json!([{"object_id":object_id}]),
        "render_dither_sample" => json!([{"mode":"floyd_steinberg"}]),
        "trace_image" | "trace_image_preview" => {
            let mut input = trace_defaults();
            input["object_id"] = json!(object_id);
            if operation["name"] == "trace_image_preview" {
                input["request_id"] = json!(1);
            }
            // The preview lacks edit options. Older hosts may also lack compound tracing.
            if let Some(fields) = operation["fields"].as_array() {
                input
                    .as_object_mut()
                    .unwrap()
                    .retain(|name, _| fields.iter().any(|f| f["name"] == *name));
            }
            json!([input])
        }
        "adjust_image_preview" => {
            let mut input = adjust_defaults();
            input["object_id"] = json!(object_id);
            input["request_id"] = json!(1);
            json!([input])
        }
        _ => return,
    };
    operation["example_inputs"] = inputs;
}

async fn schema(
    State(ctx): State<Arc<ServiceContext>>,
    Extension(policy): Extension<crate::permissions::Policy>,
    extension: Option<Extension<Desktop>>,
    network: Option<Extension<NetworkClient>>,
) -> Json<Value> {
    let mode = host_mode(extension.as_ref().map(|ext| &ext.0));
    let desktop = extension.is_some();
    let mut ops = OPERATIONS.iter().collect::<Vec<_>>();
    let aliases;
    let mut desktop_only = Vec::new();
    if let Some(ext) = extension {
        desktop_only.extend(ext.operations.iter().map(|op| op.name));
        ops.extend(ext.operations);
    } else {
        aliases = DIRECT.map(|(name, target)| Operation {
            name,
            ..OPERATIONS
                .iter()
                .find(|op| op.name == target)
                .expect("direct operation")
                .clone()
        });
        ops.extend(&aliases);
    }
    if network.is_some() {
        ops.retain(|op| !local_device_only(op.name));
    }
    ops.sort_unstable_by_key(|op| op.name);
    let ops: Vec<_> = ops.into_iter().map(|op| {
        let mut value = json!(op);
        value["permission_keys"]=json!(policy.requirements(op,&Map::new(),op.confirmation));
        if local_device_only(op.name){value["local_only"]=json!(true);}
        describe_project_effect(&mut value);
        add_example_inputs(&mut value);
        // Reuse the host's sequence so a preview works after the UI has been used
        // without superseding its in-flight request.
        let sequence = match op.name {
            "trace_image_preview" => Some(&ctx.latest_trace_preview_request_id),
            "adjust_image_preview" => Some(&ctx.latest_adjust_preview_request_id),
            _ => None,
        };
        if let Some(sequence) = sequence {
            value["example_inputs"][0]["request_id"] = json!(sequence.load(std::sync::atomic::Ordering::Acquire).max(1));
        }
        if op.name == "adjust_image_preview" {
            let defaults=adjust_defaults();
            for field in value["fields"].as_array_mut().unwrap() {
                if let Some(default)=field["name"].as_str().and_then(|k|defaults.get(k)){
                    field["default"]=default.clone();
                    field["required"]=json!(false);
                }
                if field["name"]=="mode" {field["type"]=json!("RasterMode");}
            }
            value["units"]=json!({"dpi":"dots per inch","threshold":"0–255","halftone_cells_per_inch":"cells per inch","halftone_angle_deg":"degrees","newsprint_angle_deg":"degrees","request_id":"Use the current sequence from example_inputs for this host."});
        }
        if op.name == "trace_image" {
            let defaults = trace_defaults();
            if let Some(fields) = value["fields"].as_array_mut() {
                for field in fields {
                    if let Some(default) = field["name"].as_str().and_then(|name| defaults.get(name)) {
                        field["required"] = json!(false);
                        field["default"] = default.clone();
                    }
                }
            }
            value["example"] = defaults;
            value["example"]["object_id"] = json!("<raster object UUID>");
            value["units"] = json!({
                "threshold":"0–255", "cutoff":"0–255", "turdsize":"pixels",
                "boundary":"source pixels", "compound":"combine all contours in one vector object"
            });
        }
        value
    }).collect();
    let mut requirements = json!({
        "clipboard": "Uses the host login's system clipboard.",
        "browser": "Sign-in requires a browser on the host and the account owner's consent.",
        "camera": "Use camera stream for live video. Canvas images use the workspace or the built-in renderer. Check camera doctor.",
        "calculations": "Run workspace_assist with task list to find supported calculations.",
    });
    if !desktop {
        requirements["workspace"] = json!(
            "For interactive dialogs, start beambench-cli host serve --workspace in a graphical login."
        );
    }
    Json(json!({
        "permissions":policy.describe(), "schema_version":1,"host_mode":mode,
        "desktop":desktop,"desktop_only":desktop_only,"requirements":requirements,
        "git_sha":beambench_service::ops::app::get_build_info().git_sha,
        "job_setup_features":beambench_service::agent::JOB_SETUP_FEATURES,
        "platform":std::env::consts::OS,"version":env!("CARGO_PKG_VERSION"),"operations":ops
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    operation: String,
    #[serde(default)]
    input: Map<String, Value>,
    #[serde(default)]
    validate_only: bool,
    #[serde(default)]
    confirmations: Vec<String>,
}

// Parse the full request using the dispatch type, so malformed or duplicate
// fields cannot change which requests are treated as validation or stops.
pub(super) fn request_kind(bytes: &[u8]) -> (bool, bool) {
    let Ok(r) = serde_json::from_slice::<Request>(bytes) else {
        return (false, false);
    };
    let stop = matches!(
        r.operation.as_str(),
        "request_output_off"
            | "remote_emergency_stop"
            | "laser_fire_stop"
            | "machine_jog_cancel"
            | "finish_framing"
    ) || (r.operation == "production_auto_start"
        && r.input.get("enabled") == Some(&Value::Bool(false)))
        || (r.operation == "set_galvo_foot_pedal_armed"
            && r.input.get("armed") == Some(&Value::Bool(false)));
    (stop, r.validate_only)
}

async fn run(
    Extension(policy): Extension<crate::permissions::Policy>,
    State(ctx): State<Arc<ServiceContext>>,
    extension: Option<Extension<Desktop>>,
    network: Option<Extension<NetworkClient>>,
    Extension(services): Extension<Arc<crate::commands::Integrations>>,
    Extension(permit): Extension<Arc<tokio::sync::OwnedRwLockReadGuard<()>>>,
    Json(mut req): Json<Request>,
) -> Result<Json<Value>, ApiError> {
    let desktop = extension.map(|e| e.0);
    if desktop.is_none()
        && let Some((_, target)) = DIRECT.iter().find(|(alias, _)| req.operation == *alias)
    {
        req.operation = target.to_string();
    }
    let invalid = |message: String| map_service_error(ServiceError::invalid_input(message));
    let op = OPERATIONS
        .iter()
        .chain(desktop.iter().flat_map(|d| d.operations))
        .find(|op| op.name == req.operation && (network.is_none() || !local_device_only(op.name)))
        .ok_or_else(|| {
            invalid(format!(
                "Unknown or unavailable operation on this host '{}'. Check actions schema.{}",
                req.operation,
                if desktop.is_none() {
                    " For workspace commands use host serve --workspace."
                } else {
                    ""
                }
            ))
        })?;
    crate::commands::connected_library::validate_listing_input(op.name, &req.input)
        .map_err(map_service_error)?;
    // Search results add matching metadata to the transferable LibraryFile.
    if matches!(
        op.name,
        "connected_library_thumbnail" | "connected_library_insert"
    ) && let Some(file) = req.input.get_mut("file").and_then(Value::as_object_mut)
    {
        file.remove("matched");
    }
    if matches!(op.name, "trace_image" | "adjust_image_preview") {
        let defaults = if op.name == "trace_image" {
            trace_defaults()
        } else {
            adjust_defaults()
        };
        for (k, v) in defaults.as_object().unwrap() {
            req.input.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    if matches!(op.name, "adjust_image_preview" | "render_dither_sample")
        && let Some(mode) = req.input.get("mode")
    {
        serde_json::from_value::<beambench_common::RasterMode>(mode.clone())
            .map_err(|e| invalid(format!("mode: {e}")))?;
    }
    for key in req.input.keys() {
        if !op.fields.iter().any(|f| f.name == key) {
            return Err(invalid(format!("Unknown input field '{key}'")));
        }
    }
    for field in op.fields {
        let value = req.input.get(field.name).unwrap_or(&Value::Null);
        if field.required && value.is_null() {
            return Err(invalid(format!("Missing input field '{}'", field.name)));
        }
        if field.file || (field.name == "value" && dialog_file_field(op.name, &req.input)) {
            for path in value
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(value))
            {
                if let Some(path) = path.as_str() {
                    validate_output_path(path)?;
                }
            }
        }
    }
    for pointer in nested_paths(op.name) {
        let (root, tail) = pointer[1..].split_at(pointer[1..].find('/').expect("nested path"));
        if let Some(path) = req
            .input
            .get(root)
            .and_then(|v| v.pointer(tail))
            .and_then(Value::as_str)
        {
            validate_output_path(path)?;
        }
    }
    // The height command is a tagged union. Status reads and resets do
    // not take pictures. ResetTest centers the mirrors before deleting its file.
    let (confirmation, needs_camera): (&[&str], bool) = match op.name {
        "workspace_dialog"
            if req.input.get("command").and_then(Value::as_str) == Some("submit")
                && req
                    .input
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.starts_with("feedback-report-dialog-")) =>
        {
            (&["confirm_submit"], false)
        }
        "workspace_dialog"
            if req.input.get("command").and_then(Value::as_str) == Some("apply")
                && req
                    .input
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.starts_with("ruida-send-job-dialog-")) =>
        {
            (&["confirm_device_write"], false)
        }
        "workspace_dialog"
            if req.input.get("command").and_then(Value::as_str) == Some("apply")
                && req
                    .input
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.starts_with("print-dialog-")) =>
        {
            (&["confirm_print"], false)
        }
        "set_galvo_foot_pedal_armed" if req.input.get("armed") == Some(&Value::Bool(false)) => {
            (&[], false)
        }
        "production_auto_start" if req.input.get("enabled") == Some(&Value::Bool(false)) => {
            (&[], false)
        }
        "frame_job"
            if !beambench_service::ops::machine::framing_fires_laser(
                &ctx,
                req.input.get("laser_on_override") == Some(&Value::Bool(true)),
            )
            .unwrap_or(true) =>
        {
            (&["confirm_motion"], false)
        }
        "record_transfers" | "onboarding_payload"
            if req.input.get("adapter").and_then(Value::as_str) == Some("offline") =>
        {
            (&[], false)
        }
        "bsl_height_action" => match req.input.get("action").and_then(|v| v["kind"].as_str()) {
            Some("status" | "test_status") => (&[], false),
            Some("restore") => (&["confirm_destructive"], false),
            Some("reset_test") => (&["confirm_motion", "confirm_destructive"], false),
            _ => (op.confirmation, true),
        },
        "align_bsl_camera" | "autofocus_bsl" | "save_bsl_focus" => (op.confirmation, true),
        "onboarding_enable_discovery" if req.input.get("enable") == Some(&Value::Bool(false)) => {
            (&[], false)
        }
        "send_device_file"
            if req.input.get("request").unwrap_or(&Value::Null)["reviewed"].is_null() =>
        {
            (&[], false)
        }
        "send_device_file"
            if matches!(
                req.input.get("request").unwrap_or(&Value::Null)["preset"].as_str(),
                Some("monport_reno45_pro" | "monport_reno65_pro")
            ) && req.input.get("request").unwrap_or(&Value::Null)["address"].is_null() =>
        {
            (&["confirm_device_write"], false)
        }
        "lumos_monitor"
            if req.input.get("request").unwrap_or(&Value::Null)["action"] != "resume" =>
        {
            (&[], false)
        }
        "topwisdom_panel_control" if req.input.get("action").is_some_and(|a| a == "stop") => {
            (&[], false)
        }
        _ => (op.confirmation, false),
    };

    let keys = policy.requirements(op, &req.input, confirmation);
    let missing_permissions: Vec<_> = keys
        .iter()
        .copied()
        .filter(|key| !policy.allows(key))
        .collect();
    let allowed = missing_permissions.is_empty();
    let (edits, effect) = edit_prediction(op, &req.input);
    let mut effects = json!({"motion":confirmation.contains(&"confirm_motion"),"laser":confirmation.contains(&"confirm_laser_on"),"edits_project":edits,"project_effect":effect});
    if op.name == "autofocus_bsl" {
        effects["pilot_light"] = json!(true);
        effects["lift_may_move"] = json!(true);
        effects["standalone_cover_check"] = json!(false);
        effects["refresh_placement_after_motion"] = json!(true);
    }
    let height_status = op.name == "bsl_height_action"
        && req
            .input
            .get("action")
            .is_some_and(|a| a["kind"] == "status");
    let confirmation: Vec<_> = confirmation
        .iter()
        .copied()
        .filter(|flag| {
            let relevant = match *flag {
                "confirm_motion" if keys.contains(&"home") => "home",
                "confirm_motion" => "move",
                "confirm_laser_on" => "laser",
                "confirm_device_write" if keys.contains(&"upload") => "upload",
                "confirm_device_write" if keys.contains(&"erase") => "erase",
                "confirm_device_write" => "controller",
                "confirm_external" if op.group == "remote_host" => "remote",
                _ => keys.first().copied().unwrap_or(""),
            };
            !(policy.automatic(relevant)
                && (!keys.contains(&"jobs") || policy.automatic("jobs"))
                && (!keys.contains(&"account") || policy.automatic("account"))
                && keys
                    .first()
                    .is_some_and(|primary| policy.automatic(primary)))
        })
        .collect();
    if !req.validate_only {
        policy.require_all(&keys)?;
        if matches!(
            op.name,
            "connect_machine_candidate"
                | "connect_serial_manually"
                | "begin_usb_controller_connection"
        ) {
            let home = policy.auto_home(req.confirmations.iter().any(|v| v == "confirm_motion"));
            req.confirmations.retain(|v| v != "confirm_motion");
            if home {
                req.confirmations.push("confirm_motion".into())
            }
        }
        if matches!(
            op.name,
            "production_auto_start" | "set_galvo_foot_pedal_armed"
        ) {
            if policy.automatic("advisories") {
                req.confirmations.push("confirm_advisories".into());
            }
            if !policy.allows("advisories") {
                req.confirmations.retain(|s| s != "confirm_advisories");
            }
        }
        if op.name == "frame_job" {
            if !keys.contains(&"laser") {
                req.confirmations.retain(|v| v != "confirm_laser_on");
            }
            if keys.contains(&"laser") && !confirmation.contains(&"confirm_laser_on") {
                req.confirmations.push("confirm_laser_on".into())
            }
        }
        if op.name == "remote_connect" {
            req.confirmations.retain(|v| v != "skip_home");
            if !policy.auto_home(req.confirmations.iter().any(|v| v == "confirm_motion")) {
                req.confirmations.push("skip_home".into());
            }
        }
        if op.name == "restore_recovery" {
            let discard =
                policy.discard(req.confirmations.iter().any(|v| v == "confirm_destructive"));
            if discard && policy.automatic("recovery") {
                req.confirmations.push("confirm_destructive".into());
            }
            if !discard && policy.automatic("recovery") {
                req.confirmations.retain(|v| v != "confirm_destructive");
            }
            if !policy.allows("discard_changes") {
                req.confirmations.push("deny_discard".into());
            }
            if !policy.allows("discard_changes")
                && ctx
                    .project
                    .lock()
                    .is_ok_and(|g| g.as_ref().is_some_and(|p| p.dirty))
            {
                policy.require("discard_changes")?;
            }
        }
        // A local Allow never supplies a confirmation to another host.
        if op.name == "remote_host_prepare" && !policy.allows("discard_changes") {
            req.confirmations.retain(|v| v != "confirm_destructive")
        }
        if op.name == "remote_start" && !policy.allows("advisories") {
            req.confirmations.retain(|v| v != "confirm_advisories")
        }
        let missing: Vec<_> = confirmation
            .iter()
            .copied()
            .filter(|key| !req.confirmations.iter().any(|given| given == key))
            .collect();
        if !missing.is_empty() {
            return Err(confirmation_required(&missing));
        }
    }
    // Keep the same transaction boundary and refresh event as native workflows.
    // The desktop callback may synchronously wait for blocking controller IO.
    tokio::task::spawn_blocking(move || {
        // Keep the lease exclusion alive even if the HTTP client disconnects.
        let hold_lease=desktop.is_none() && matches!(op.name,"production_auto_start"|"set_galvo_foot_pedal_armed");
        let edit = op.edits_project && edits && !req.validate_only;
        let advance = !req.validate_only && matches!(op.name,"export_offline_machine_file"|"export_ruida_rd") && policy.allows("edit");
        let _guard = if edit || advance {
            Some(
                ctx.design_transaction_lock
                    .try_lock()
                    .map_err(|_| ServiceError::busy("Another design operation is running"))?,
            )
        } else {
            None
        };
        let _focus = if !req.validate_only && needs_camera {
            desktop.as_ref().map(|d| (d.focus_camera)()).transpose()?
        } else {
            None
        };

        let expected=super::preview::export_epoch(&ctx);
        let mut result = if let Some(d) = desktop
            .as_ref()
            .filter(|d| d.operations.iter().any(|e| e.name == op.name))
        {
            (d.dispatch)(op.name, req.input, req.validate_only)
        } else {
            execute(
                &ctx,
                desktop
                    .as_ref()
                    .map(|d| d.services.as_ref())
                    .unwrap_or(&services),
                &req.confirmations,
                op.name,
                req.input,
                req.validate_only,
            )
        }
        .map_err(|mut e| {
            if let Some(details) = e.details.as_mut() {
                crate::response::redact_profiles(details);
            }
            e
        })?;
        if req.validate_only {
            return Ok(Json(
                json!({"operation":op.name,"valid":true,"allowed":allowed,"permissions":keys,"missing_permissions":missing_permissions,"effects":effects,"confirmation":confirmation,"needs_desktop":false}),
            ));
        }
        if result.is_object(){
            if op.name=="autofocus_bsl" {
                result["height_converged"]=json!(true);
                result["operator_review_needed"]=json!(result["pilot_check"]!="together" || result["test_reference"]==true);
                result["refresh_placement"]=json!(result["moves"].as_u64().unwrap_or(0)>0);
            } else if height_status || op.name=="bsl_focus_reference" {
                result["surface_measured"]=json!(false);
                result["reports"]=json!(if height_status {"local_height_table_availability"} else {"reference_targets"});
            }
        }
        if advance {beambench_service::ops::project::advance_after_export(&ctx,Some(expected))?;}
        if hold_lease {services.production.retain_lease(permit);}
        crate::response::redact_profiles(&mut result);
        if edit {
            beambench_service::ops::planning::invalidate_plan_cache(&ctx)?;
            if op.name == "restore_recovery" {
                document_changed(&ctx, true)
            } else {
                ctx.emit_event("project.workflow.applied", json!({"operation": op.name}));
            }
        }
        Ok(Json(result))
    })
    .await
    .map_err(|e| map_service_error(ServiceError::internal(e.to_string())))?
    .map_err(map_service_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request as HttpRequest, StatusCode},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    const TEST_OPS: &[Operation] = &[Operation {
        name: "test",
        group: "test",
        description: "test",
        edits_project: false,
        fields: &[Field {
            name: "path",
            ty: "String",
            required: true,
            file: true,
        }],
        confirmation: &["confirm_motion", "confirm_laser_on"],
        result: "Value",
    }];

    fn app() -> Router {
        crate::routes::build_router(Arc::new(ServiceContext::new())).layer(Extension(Desktop{
            background:true,
            focus_camera:Arc::new(||Ok(Box::new(()))),services:Default::default(),operations:TEST_OPS,
            dispatch:Arc::new(|_,_,validate|Ok(json!({"valid":validate,"profiles":[{
                "xtool_v2_credentials":{"token":"secret"},"network_camera_url":"http://user:secret@laser.local/camera?password=secret"
            }]}))),
        }))
    }

    #[tokio::test]
    async fn schema_distinguishes_hidden_workspace_and_windowless_host() {
        for (router, mode) in [
            (app(), "background_workspace"),
            (
                crate::routes::build_router(Arc::new(ServiceContext::new())),
                "headless",
            ),
        ] {
            let response = router
                .oneshot(
                    HttpRequest::get("/api/v1/desktop/schema")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let schema: Value =
                serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                    .unwrap();
            assert_eq!(schema["host_mode"], mode);
            let ops = schema["operations"].as_array().unwrap();
            for op in [
                "workspace_state",
                "workspace_select",
                "workspace_assist",
                "connected_library_connect",
                "read_clipboard_text",
            ] {
                assert_eq!(ops.iter().filter(|o| o["name"] == op).count(), 1);
            }
            if mode == "headless" {
                for (name, target) in DIRECT {
                    let find = |key: &str| ops.iter().find(|o| o["name"] == key).unwrap();
                    for field in ["fields", "confirmation", "edits_project"] {
                        assert_eq!(find(name)[field], find(target)[field])
                    }
                }
                for name in [
                    "workspace_view",
                    "workspace_canvas",
                    "workspace_layout",
                    "workspace_measure",
                    "workspace_first_use_report",
                    "workspace_preview",
                    "workspace_update",
                    "workspace_live_camera",
                    "get_update_environment_blocker",
                ] {
                    assert_eq!(ops.iter().filter(|o| o["name"] == name).count(), 1)
                }
            }
            assert_eq!(schema["desktop"], mode == "background_workspace");
        }
    }

    async fn post(app: Router, body: Value) -> (StatusCode, Value) {
        let response = app
            .oneshot(
                HttpRequest::post("/api/v1/desktop/run")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn review_stop_and_output_controls_have_distinct_requirements() {
        let app = crate::routes::build_router(Arc::new(ServiceContext::new()));
        let request = json!({"profile_id":"a","project_id":"b","preset":"wecreat_lumos_fiber_50w","options":{}});
        let mut wifi = request.clone();
        wifi["reviewed"] = json!("revision");
        let mut usb = wifi.clone();
        usb["preset"] = json!("monport_reno45_pro");
        for (op, input, permissions, motion, laser) in [
            (
                "send_device_file",
                json!({"request":request}),
                vec![],
                false,
                false,
            ),
            (
                "send_device_file",
                json!({"request":usb}),
                vec!["upload"],
                false,
                false,
            ),
            (
                "send_device_file",
                json!({"request":wifi}),
                vec!["upload", "jobs", "move", "laser"],
                true,
                true,
            ),
            (
                "lumos_monitor",
                json!({"request":{"action":"resume"}}),
                vec!["jobs", "move", "laser"],
                true,
                true,
            ),
            (
                "lumos_monitor",
                json!({"request":{"action":"current"}}),
                vec![],
                false,
                false,
            ),
            ("request_output_off", json!({}), vec![], false, false),
            (
                "topwisdom_panel_control",
                json!({"profile_id":"a","action":"confirmed_zero"}),
                vec!["controller", "move"],
                true,
                false,
            ),
            (
                "topwisdom_panel_control",
                json!({"profile_id":"a","action":"stop"}),
                vec![],
                false,
                false,
            ),
            (
                "onboarding_artisan_status",
                json!({"port_name":"example","confirmed_idle":false}),
                vec!["connect"],
                false,
                false,
            ),
        ] {
            let (status, result) = post(
                app.clone(),
                json!({"operation":op,"input":input,"validate_only":true}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{op} {result}");
            assert_eq!(result["permissions"], json!(permissions), "{op}");
            assert_eq!(result["effects"]["motion"], motion);
            assert_eq!(result["effects"]["laser"], laser);
        }
        let isolated = app.layer(Extension(NetworkClient));
        let (status,_)=post(isolated,json!({"operation":"read_e3_status","input":{"candidate_id":"example"},"validate_only":true})).await;
        assert!(!status.is_success());
    }

    #[tokio::test]
    async fn workspace_checks_describe_edits_and_accept_group_ids() {
        let app = crate::routes::build_router(Arc::new(ServiceContext::new()));
        let id = uuid::Uuid::new_v4();
        for (op, input, expected) in [
            (
                "workspace_action",
                json!({"action":"edit.undo","selected_ids":[]}),
                "edit",
            ),
            (
                "workspace_canvas",
                json!({"project_id":id,"tool":"rectangle","command":"drag"}),
                "edit",
            ),
            (
                "workspace_canvas",
                json!({"project_id":id,"tool":"select","command":"isolate","path":[id]}),
                "none",
            ),
            (
                "apply_matching_material",
                json!({"project_id":"a","profile_id":"b","ids":[]}),
                "none",
            ),
            (
                "apply_matching_material",
                json!({"project_id":"a","profile_id":"b","ids":[],"reviewed":"revision"}),
                "edit",
            ),
        ] {
            let (code, result) = post(
                app.clone(),
                json!({"operation":op,"input":input,"validate_only":true}),
            )
            .await;
            assert_eq!(code, StatusCode::OK, "{result}");
            assert_eq!(result["effects"]["project_effect"], expected);
        }
    }

    #[tokio::test]
    async fn typed_validation_and_confirmations_are_separate_and_results_are_redacted() {
        let mut request = json!({"operation":"test","input":{"path": std::env::temp_dir()}});
        let (status, body) = post(app(), request.clone()).await;
        assert_eq!(status, StatusCode::PRECONDITION_REQUIRED);
        assert_eq!(
            body["missing"],
            json!(["confirm_motion", "confirm_laser_on"])
        );
        request["validate_only"] = true.into();
        assert_eq!(post(app(), request.clone()).await.1["valid"], true);
        request["validate_only"] = false.into();
        request["confirmations"] = json!(["confirm_motion"]);
        assert_eq!(
            post(app(), request.clone()).await.1["missing"],
            json!(["confirm_laser_on"])
        );
        request["confirmations"] = json!(["confirm_motion", "confirm_laser_on"]);
        let (status, body) = post(app(), request).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["valid"], false);
        assert!(!body.to_string().contains("secret"));
    }

    #[tokio::test]
    async fn connected_library_validation_and_execution_explain_provider_rules() {
        let host = crate::routes::build_router(Arc::new(ServiceContext::new()));
        for (operation, input, field, hint) in [
            (
                "connected_library_files",
                json!({"provider":"printcutcarve","q":""}),
                "collection",
                "connected_library_collections",
            ),
            (
                "connected_library_files",
                json!({"provider":"craftgineer","q":"","collection":"abc"}),
                "collection",
                "Omit collection",
            ),
            (
                "connected_library_collections",
                json!({"provider":"craftgineer","q":""}),
                "provider",
                "connected_library_files",
            ),
            (
                "connected_library_search",
                json!({"provider":"craftgineer","q":"tree"}),
                "provider",
                "filename",
            ),
            (
                "connected_library_search",
                json!({"provider":"printcutcarve","q":" "}),
                "q",
                "requires words",
            ),
            (
                "connected_library_search",
                json!({"provider":"printcutcarve","q":"tree","collection":"bad/id"}),
                "collection",
                "pack ID",
            ),
            (
                "connected_library_files",
                json!({"provider":"craftgineer","q":"x".repeat(121)}),
                "q",
                "120",
            ),
            (
                "connected_library_collections",
                json!({"provider":"printcutcarve","q":"","cursor":"x".repeat(2049)}),
                "cursor",
                "nextCursor",
            ),
        ] {
            for validate_only in [true, false] {
                let (status, body) = post(
                    host.clone(),
                    json!({ "operation":operation, "input":input, "validate_only":validate_only }),
                )
                .await;
                assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
                assert_eq!(body["error"]["code"], "invalid_input");
                assert_eq!(body["error"]["details"]["field"], field);
                assert!(
                    body["error"]["message"].as_str().unwrap().contains(hint),
                    "{body}"
                );
            }
        }
    }

    #[tokio::test]
    async fn advertised_task_examples_validate_without_accounts_or_a_project() {
        let ctx = Arc::new(ServiceContext::new());
        ctx.latest_trace_preview_request_id
            .store(55, std::sync::atomic::Ordering::Release);
        let host = crate::routes::build_router(ctx);
        let response = host
            .clone()
            .oneshot(
                HttpRequest::get("/api/v1/desktop/schema")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let catalog: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let operations = catalog["operations"].as_array().unwrap();
        for task in beambench_service::agent::tasks::TASKS {
            for name in task.operations {
                if *name == "workspace_dialog" {
                    continue;
                } // Only graphical hosts offer this operation.
                assert!(
                    operations.iter().any(|op| op["name"] == *name),
                    "missing {name}"
                );
            }
        }
        for name in [
            "connected_library_status",
            "connected_library_collections",
            "connected_library_search",
            "connected_library_files",
            "trace_image",
            "trace_image_colors",
            "trace_image_preview",
            "auto_adjust_image",
            "adjust_image_preview",
            "render_dither_sample",
        ] {
            let op = operations.iter().find(|op| op["name"] == name).unwrap();
            let inputs = op["example_inputs"].as_array().unwrap();
            assert!(!inputs.is_empty(), "{name}");
            for input in inputs {
                let mut input = input.clone();
                if input.get("object_id").is_some() {
                    input["object_id"] = json!(uuid::Uuid::nil());
                }
                if name == "trace_image_preview" {
                    assert_eq!(input["request_id"], 55);
                }
                let (status, body) = post(
                    host.clone(),
                    json!({"operation":name,"input":input,"validate_only":true}),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{name} {body}");
                assert_eq!(body["valid"], true, "{name}");
            }
        }
    }

    #[tokio::test]
    async fn trace_defaults_allow_a_minimal_request_and_still_check_explicit_values() {
        let host = crate::routes::build_router(Arc::new(ServiceContext::new()));
        let mut req = json!({"operation":"trace_image","validate_only":true,
            "input":{"object_id":uuid::Uuid::nil(),"compound":true}});
        let (status, result) = post(host.clone(), req.clone()).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["valid"], true);
        req["input"]["threshold"] = json!(256);
        assert_eq!(post(host, req).await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn headless_validation_checks_real_types_without_dispatching() {
        let ctx = Arc::new(ServiceContext::new());
        let host = crate::routes::build_router(ctx);
        let mut request =
            json!({"operation":"move_laser_to","input":{"x":1,"y":2},"validate_only":true});
        assert_eq!(
            post(host.clone(), request.clone()).await.1["confirmation"],
            json!(["confirm_motion"])
        );
        request["input"]["x"] = "abc".into();
        assert_eq!(post(host.clone(), request).await.0, StatusCode::BAD_REQUEST);
        for (kind, expected) in [
            ("status", json!([])),
            ("test_status", json!([])),
            ("restore", json!(["confirm_destructive"])),
            (
                "reset_test",
                json!(["confirm_motion", "confirm_destructive"]),
            ),
            ("measure", json!(["confirm_motion", "confirm_laser_on"])),
        ] {
            let body = json!({"operation":"bsl_height_action","input":{
                "profile_id":uuid::Uuid::nil(),"action":{"kind":kind,"source":"test"}
            },"validate_only":true});
            let (status, result) = post(host.clone(), body).await;
            assert_eq!(status, StatusCode::OK, "{result}");
            assert_eq!(result["confirmation"], expected);
            assert_eq!(result["needs_desktop"], false);
        }
        let missing = std::env::temp_dir()
            .join("missing-frame")
            .join("no-image.jpg");
        let request =
            json!({"operation":"load_camera_frame","input":{"camera_id":"test","path":missing}});
        assert_ne!(post(host.clone(), request).await.0, StatusCode::OK);
        for name in [
            "workspace_dialog",
            "laser_fire_start",
            "laser_fire_keepalive",
        ] {
            assert_eq!(
                post(host.clone(), json!({"operation":name})).await.0,
                StatusCode::BAD_REQUEST
            );
        }
        for (name, flag) in [
            ("reset_preferences", "confirm_destructive"),
            ("reset_camera_alignment", "confirm_destructive"),
            ("remote_unlock", "confirm_external"),
            ("discard_job_recovery", "confirm_destructive"),
        ] {
            let (status, error) = post(host.clone(), json!({"operation":name})).await;
            assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{name}");
            assert_eq!(error["missing"], json!([flag]));
        }
        for body in [
            json!({"operation":"start_protocol_capture","input":{"config":{"output_path":"relative.zip"}}}),
            json!({"operation":"save_galvo_lens_slot","input":{"profile_id":uuid::Uuid::nil(),"slot":{"cor_file_path":"relative.cor"}}}),
            json!({"operation":"apply_bsl_import","input":{"name":"test","draft":{"height_table":{"path":"relative.txt"}}}}),
        ] {
            let (status, error) = post(host.clone(), body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(error.to_string().contains("absolute"), "{error}");
        }
    }

    #[tokio::test]
    async fn picker_replacements_use_the_real_input_and_permission_checks() {
        let host = crate::routes::build_router(Arc::new(ServiceContext::with_settings(
            Default::default(),
        )));
        for (alias, op, input) in [
            (
                "onboarding_payload",
                "record_transfers",
                json!({"seconds":10}),
            ),
            (
                "onboarding_passive_usb",
                "record_usb",
                json!({"vid":1,"pid":2,"seconds":5}),
            ),
            (
                "pick_and_import_files",
                "import_files",
                json!({"paths":["relative"]}),
            ),
            (
                "onboarding_save_payload",
                "save_recording",
                json!({"path":"relative","trace":{}}),
            ),
        ] {
            let body = |name: &str| json!({"operation":name,"input":input,"validate_only":true});
            let direct = post(host.clone(), body(op)).await;
            let wrapped = post(host.clone(), body(alias)).await;
            assert_eq!(direct, wrapped);
            if op.starts_with("record_") {
                assert_eq!(wrapped.1["confirmation"], json!(["confirm_recording"]))
            } else {
                assert_ne!(wrapped.0, StatusCode::OK)
            }
        }
    }

    #[tokio::test]
    async fn bad_fields_paths_and_unregistered_names_never_dispatch() {
        for body in [
            json!({"operation":"test","input":{"path":"relative"}}),
            json!({"operation":"test","input":{"path":std::env::temp_dir().join("../other")}}),
            json!({"operation":"test","input":{}}),
            json!({"operation":"test","input":{"path":std::env::temp_dir(),"confirm_motion":true}}),
            json!({"operation":"other","input":{}}),
        ] {
            assert_eq!(post(app(), body).await.0, StatusCode::BAD_REQUEST);
        }
    }
}
