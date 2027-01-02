//! Discover the actual running host's extensions, including feature-gated commands.
use super::*;
use beambench_service::agent::tasks::{TASKS, Task};
use serde_json::json;

fn confirmation_flags(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| format!("--{}", s.replace('_', "-")))
        .collect()
}

pub(super) fn task_index(live: Option<&Value>) -> Value {
    let items = TASKS
        .iter()
        .map(|t| {
            let mut row = json!({"title":t.title,"search":t.aliases[0],"discover":t.discover});
            if let Some(host) = live {
                row["unavailable_operations"] = json!(
                    t.operations
                        .iter()
                        .filter(|&&op| !host["operations"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|v| v["name"] == op))
                        .collect::<Vec<_>>()
                );
            }
            row
        })
        .collect::<Vec<_>>();
    json!({"tasks":items,"host_mode":live.map(|h|&h["host_mode"]),"next":"Use agent commands TOPIC --live --json. Only execute enabled actions after checking desktop validate and agent permissions."})
}

/// Share matching and example selection between both discovery commands.
struct Search {
    query: String,
    task: Option<&'static Task>,
}

impl Search {
    fn new(filter: Option<&str>) -> Self {
        let query = filter
            .unwrap_or_default()
            .to_lowercase()
            .replace(['-', '_'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let phrase = format!(" {query} ");
        if filter.is_some_and(|text| text.contains('_')) {
            return Self { query, task: None };
        }
        let task = TASKS.iter().find(|task| {
            task.aliases.iter().any(|alias| {
                query == *alias
                    || (task.provider.is_some() && phrase.contains(&format!(" {alias} ")))
            })
        });
        let task = task.or_else(|| {
            TASKS
                .iter()
                .flat_map(|task| task.aliases.iter().map(move |a| (task, *a)))
                .filter(|(_, alias)| {
                    alias.contains(' ')
                        && alias
                            .split_whitespace()
                            .all(|word| phrase.contains(&format!(" {word} ")))
                })
                .max_by_key(|(_, alias)| alias.len())
                .map(|(task, _)| task)
        });
        Self { query, task }
    }

    fn guidance(&self, operations: &[Value]) -> Option<Value> {
        let task = self.task?;
        let mut guide = json!(task);
        let missing = task
            .operations
            .iter()
            .copied()
            .filter(|name| !operations.iter().any(|op| op["name"] == *name))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            guide["unavailable_operations"] = json!(missing);
        }
        Some(guide)
    }

    fn operations(&self, operations: &mut Vec<Value>) {
        let needle = self.query.replace(' ', "_");
        let words = self.query.split_whitespace().collect::<Vec<_>>();
        let direct = operations.iter().any(|op| op["name"] == needle);
        operations.retain(|op| {
            if let Some(task) = self.task
                && self.query != "workspace"
            {
                return task
                    .operations
                    .contains(&op["name"].as_str().unwrap_or_default());
            }
            ["name", "group"]
                .iter()
                .any(|key| op[key].as_str().is_some_and(|s| s.contains(&needle)))
                || (!direct && words.len() >= 2 && {
                    let text = format!("{} {}", op["name"], op["description"])
                        .to_lowercase()
                        .replace(['_', '-'], " ");
                    words.iter().all(|word| text.contains(word))
                })
        });
        if let Some(task) = self.task {
            operations.sort_by_key(|op| {
                task.operations
                    .iter()
                    .position(|name| op["name"] == *name)
                    .unwrap_or(usize::MAX)
            });
        }
        for op in operations {
            beambench_api::routes::desktop::describe_project_effect(op);
            beambench_api::routes::desktop::add_example_inputs(op);
            examples::add_template(op, self.task.and_then(|task| task.provider));
            op["confirmation_flags"] = json!(confirmation_flags(&op["confirmation"]));
            if let Some(provider) = self.task.and_then(|task| task.provider)
                && let Some(inputs) = op.get_mut("example_inputs").and_then(Value::as_array_mut)
            {
                inputs.retain(|input| input["provider"].is_null() || input["provider"] == provider);
            }
        }
    }
}

#[derive(Subcommand)]
pub(super) enum DesktopCmd {
    /// List operations, fields, examples and confirmations by name, group or task
    Schema {
        /// Name or search phrase, including spaces when quoted
        filter: Option<String>,
    },
    /// Deserialize arguments without executing the operation or accessing hardware
    Validate(Call),
    /// Execute one reviewed operation on the running host
    Run {
        #[command(flatten)]
        call: Call,
        /// Permit using a connected account or remote host
        #[arg(long)]
        confirm_external: bool,
        /// Permit reading or replacing the system clipboard
        #[arg(long)]
        confirm_clipboard: bool,
        /// Permit sending a diagnostic report
        #[arg(long)]
        confirm_submit: bool,
        /// Send a paper document to an installed printer
        #[arg(long)]
        confirm_print: bool,
        /// Write a byte array result (e.g. a raster preview) to this local file
        #[arg(long)]
        output: Option<std::path::PathBuf>,
    },
}

#[derive(Args)]
pub(super) struct Call {
    /// Operation name from desktop schema
    operation: String,
    /// JSON object file, or - for stdin. Defaults to an empty object
    #[arg(long)]
    input: Option<String>,
}

/// A just-applied design may still be painting. Only poll the read-only state
/// endpoint, never repeat the action that triggered the refresh.
pub(super) fn settled_state(mut state: Value) -> Result<Value, Box<dyn std::error::Error>> {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while state["busy_reason"] == "refresh" && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(
            state["retry_after_ms"]
                .as_u64()
                .unwrap_or(100)
                .clamp(50, 250),
        ));
        state = local_api_json_request(
            Method::POST,
            "/api/v1/desktop/run",
            Some(json!({"operation":"workspace_state","input":{}})),
        )?;
    }
    Ok(state)
}

impl DesktopCmd {
    pub(super) fn run(self, flags: ConfirmFlags) -> Result<(), Box<dyn std::error::Error>> {
        let mut confirmations = Vec::new();
        let (call, validate_only, output) = match self {
            Self::Schema { filter } => {
                let mut schema =
                    local_api_json_request(Method::GET, "/api/v1/desktop/schema", None)?;
                let search = Search::new(filter.as_deref());
                let operations = schema["operations"]
                    .as_array_mut()
                    .ok_or("Invalid desktop catalog")?;
                search.operations(operations);
                let guide = search.guidance(operations);
                if filter.is_some() {
                    let names = operations
                        .iter()
                        .map(|op| op["name"].clone())
                        .collect::<Vec<_>>();
                    if let Some(only) = schema["desktop_only"].as_array_mut() {
                        only.retain(|op| names.contains(op));
                    }
                }
                if let Some(guide) = guide {
                    schema["task"] = guide;
                }
                println!("{}", serde_json::to_string_pretty(&schema)?);
                return Ok(());
            }
            Self::Validate(call) => (call, true, None),
            Self::Run {
                call,
                confirm_external,
                confirm_clipboard,
                confirm_submit,
                confirm_print,
                output,
            } => {
                for (flag, name) in [
                    (flags.confirm_motion, "confirm_motion"),
                    (flags.confirm_laser_on, "confirm_laser_on"),
                    (flags.confirm_device_write, "confirm_device_write"),
                    (flags.confirm_destructive, "confirm_destructive"),
                    (confirm_external, "confirm_external"),
                    (confirm_clipboard, "confirm_clipboard"),
                    (flags.confirm_recording, "confirm_recording"),
                    (confirm_submit, "confirm_submit"),
                    (confirm_print, "confirm_print"),
                    (flags.confirm_advisories, "confirm_advisories"),
                ] {
                    if flag {
                        confirmations.push(name)
                    }
                }
                (call, false, output)
            }
        };
        let mut input = match call.input {
            Some(path) => load_json_file::<Value>(&path)?,
            None => json!({}),
        };
        let fields = input
            .as_object_mut()
            .ok_or_else(|| cli_exit(3, "Expected an input object"))?;
        let operation = call.operation.replace('-', "_");
        beambench_api::commands::connected_library::validate_listing_input(&operation, fields)?;
        let dialog_file = beambench_api::routes::desktop::dialog_file_field(&operation, fields);
        for (key, value) in fields {
            if key.starts_with("confirm_") || key == "confirmations" {
                return Err(cli_exit(
                    3,
                    "Supply confirmations as command-line flags only",
                ));
            }
            if matches!(
                key.as_str(),
                "path" | "file_path" | "recovery_path" | "application_path"
            ) || (dialog_file && key == "value")
            {
                if let Value::String(path) = value {
                    *path = api_file_path(path)?;
                }
            } else if key == "file_paths"
                && let Value::Array(paths) = value
            {
                for path in paths {
                    if let Value::String(path) = path {
                        *path = api_file_path(path)?;
                    }
                }
            }
        }
        for pointer in beambench_api::routes::desktop::nested_paths(&operation) {
            if let Some(Value::String(path)) = input.pointer_mut(pointer) {
                *path = api_file_path(path)?;
            }
        }
        let mut result = local_api_json_request(
            Method::POST,
            "/api/v1/desktop/run",
            Some(json!({
                "operation": operation,
                "input": input, "validate_only":validate_only, "confirmations": confirmations
            })),
        )?;
        if operation == "workspace_state" && !validate_only {
            result = settled_state(result)?;
        }
        if validate_only && result.is_object() {
            result["confirmation_flags"] = json!(confirmation_flags(&result["confirmation"]));
        }
        if let Some(path) = output {
            let bytes = serde_json::from_value::<Vec<u8>>(result)
                .map_err(|_| cli_exit(3, "Operation completed but did not return a byte array"))?;
            std::fs::write(&path, &bytes)?;
            println!("{}", json!({"path":path,"bytes":bytes.len()}));
        } else {
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Ok(())
    }
}

/// Walk clap itself so native workflows and hand-written subcommands stay in sync.
pub(super) fn command_index(
    filter: Option<String>,
    live: Option<&Value>,
) -> Result<Value, Box<dyn std::error::Error>> {
    use clap::CommandFactory;
    fn visit(cmd: &clap::Command, path: &str, rows: &mut Vec<Value>, search: &Search) {
        let filter = search.query.as_str();
        if cmd.has_subcommands() {
            for child in cmd
                .get_subcommands()
                .filter(|c| !c.is_hide_set() && c.get_name() != "help")
            {
                visit(child, &format!("{path} {}", child.get_name()), rows, search);
            }
        } else if (search.task.is_none() && path.replace('-', " ").contains(filter))
            || search.task.is_some_and(|task| {
                task.commands
                    .contains(&path.trim_start_matches("beambench-cli "))
            })
            || (matches!(filter, "canvas" | "screenshot")
                && (path.ends_with("design render") || path.ends_with("camera overlay render")))
            || (matches!(filter, "connect bsl" | "bsl usb")
                && (path.ends_with("machine discover")
                    || path.ends_with("machine connect-candidate")))
        {
            let args=cmd.get_arguments().filter(|a|!a.is_hide_set() && !a.is_global_set() && a.get_id()!="help").map(|a|json!({
                "name":a.get_id().as_str(), "long":a.get_long(), "short":a.get_short(),
                "position":a.get_index(), "required":a.is_required_set(),
                "takes_value":a.get_action().takes_values(),
                "choices":a.get_possible_values().iter().map(|v|v.get_name()).collect::<Vec<_>>(),
                "help":a.get_help().map(ToString::to_string)
            })).collect::<Vec<_>>();
            rows.push(json!({"command":path, "help":cmd.get_about().map(ToString::to_string), "arguments":args}));
        }
    }
    let mut root = Cli::command();
    root.build();
    let mut rows = Vec::new();
    let search = Search::new(filter.as_deref());
    visit(&root, "beambench-cli", &mut rows, &search);
    if let Some(task) = search.task {
        rows.sort_by_key(|row| {
            task.commands
                .iter()
                .position(|name| row["command"] == format!("beambench-cli {name}"))
                .unwrap_or(usize::MAX)
        });
    }
    if !search.query.is_empty() && !rows.is_empty() {
        let native = examples::workflows();
        for op in native
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_array)
            .flatten()
        {
            if let Some(row) = rows.iter_mut().find(|v| v["command"] == op["command"]) {
                for key in [
                    "validate",
                    "example_inputs",
                    "example_kind",
                    "permission_keys",
                    "confirmation_flags",
                    "conditional",
                ] {
                    if let Some(v) = op.get(key) {
                        row[key] = v.clone();
                    }
                }
            }
        }
    }
    let mut index = json!({"schema_version":1,"commands":rows,"desktop_operations":"beambench-cli desktop schema --json","input_types":"beambench-cli agent types",
        "global_flags":root.get_arguments().filter(|a|a.is_global_set()).filter_map(|a|a.get_long()).collect::<Vec<_>>()});
    index["desktop_run_flags"] = json!([
        "--confirm-external",
        "--confirm-clipboard",
        "--confirm-submit",
        "--confirm-print"
    ]);
    index["input_help"] = json!(
        "Use --input - for stdin. Replace placeholders and example IDs. Type templates demonstrate structure only. Validate the exact input for permission keys, effects and required confirmation_flags before running."
    );
    if !search.query.is_empty()
        && let Some(task) = search.task
    {
        index["first_step"] = json!(task.steps.first());
    }
    let mut operations = if let Some(catalog) = live {
        let state = json!({"app_version":catalog["version"],"job_setup_features":catalog["job_setup_features"],"git_sha":catalog["git_sha"]});
        let client = compatibility::client_info(&state);
        let mut unavailable = Vec::new();
        if let Some(rows) = index["commands"].as_array_mut() {
            rows.retain_mut(|row| {
                let (feature, flag) = match row["command"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("beambench-cli ")
                {
                    "job result" => ("job.result", None),
                    "machine read-bsl-cover" => ("machine.bsl_cover", None),
                    "job start" => ("job.start_reviewed", Some("--review-id")),
                    "job check" => ("job.review", Some("--include-disabled")),
                    "camera overlay render" => ("camera.overlay_frame", Some("--frame-id")),
                    _ => {
                        row["host_support"] = json!("unknown");
                        return true;
                    }
                };
                let status = match client["features"][feature].as_bool() {
                    Some(true) => "supported",
                    Some(false) => "unavailable",
                    None => "unknown",
                };
                if let Some(flag) = flag {
                    row["option_support"] = json!({(flag):status});
                    row["host_support"] = json!("unknown");
                } else {
                    row["host_support"] = json!(status);
                    if status == "unavailable" {
                        unavailable.push(row.clone());
                        return false;
                    }
                }
                true
            });
        }
        index["client"] = client;
        index["unavailable_commands"] = json!(unavailable);
        index["host_support_help"] = json!(
            "Commands are installed on this client. Unknown means no independent route advertisement. Actions are listed by the connected host. Check option_support and validate before running."
        );
        index["host_mode"] = catalog["host_mode"].clone();
        index["host_version"] = catalog["version"].clone();
        catalog["operations"]
            .as_array()
            .ok_or("Invalid desktop catalog")?
            .clone()
    } else {
        beambench_api::routes::desktop::shared_operations()
            .iter()
            .map(|op| {
                let mut value = json!(op);
                value["permission_keys"] =
                    json!(beambench_api::permissions::Policy::default().requirements(
                        op,
                        &serde_json::Map::new(),
                        op.confirmation
                    ));
                value
            })
            .collect()
    };
    search.operations(&mut operations);
    if let Some(guide) = search.guidance(&operations) {
        index["task"] = guide;
    } else if search.query.is_empty() {
        index["tasks"] = json!(TASKS);
    }
    let hits = operations
        .iter()
        .map(|v| {
            let op = v["name"].as_str().unwrap_or_default();
            let mut hit = json!({
                "operation":op, "description":v["description"],
                "confirmation":v["confirmation"], "edits_project":v["edits_project"],
                "schema":format!("desktop schema {op}"),
                "validate":format!("desktop validate {op} --input FILE"),
                "run":format!("desktop run {op} --input FILE"),
                "confirmation_flags":v["confirmation_flags"],"permission_keys":v["permission_keys"]
            });
            for key in ["example_kind", "project_effect", "local_only"] {
                if let Some(value) = v.get(key) {
                    hit[key] = value.clone();
                }
            }
            if let Some(inputs) = v.get("example_inputs") {
                hit["example_inputs"] = inputs.clone();
            }
            hit
        })
        .collect::<Vec<_>>();
    index["actions"] = Value::Array(hits);
    Ok(index)
}

pub(super) fn type_index(filter: Option<String>) -> Value {
    let mut types = examples::type_catalog().to_vec();
    if let Some(filter) = filter {
        let query = filter
            .rsplit("::")
            .next()
            .unwrap_or_default()
            .to_lowercase();
        types.retain(|t| {
            t["name"]
                .as_str()
                .is_some_and(|name| name.to_lowercase().contains(&query))
        });
    } else {
        for t in &mut types {
            *t = json!({"name":t["name"],"module":t["module"]});
        }
    }
    json!({"schema_version":1,"types":types,"help":"Use agent types NAME for fields and choices. Uuid and Id<T> are UUID strings. Look up named aliases such as GrblSettingId (u16). Option<T> allows null. Vec<T> is an array. Validate inputs against the target version."})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_leaf_commands_have_argument_help_and_parseable_usage() {
        use clap::CommandFactory;
        let index = command_index(None, None).unwrap();
        let mut root = Cli::command();
        for row in index["commands"].as_array().unwrap() {
            let name = row["command"].as_str().unwrap();
            let mut node = &mut root;
            for part in name.split_whitespace().skip(1) {
                node = node.find_subcommand_mut(part).unwrap();
            }
            assert!(!node.render_long_help().to_string().is_empty(), "{name}");
            assert!(row["help"].is_string(), "{name}");
            for argument in row["arguments"].as_array().unwrap() {
                assert!(argument["help"].is_string(), "{name}: {argument}");
            }
        }
    }

    #[test]
    fn agent_type_references_cover_all_nested_command_inputs() {
        let mut seen = std::collections::HashSet::new();
        let types = examples::type_catalog();
        let mut pending = Vec::new();
        let mut add_fields = |row: &Value| {
            for f in row["fields"].as_array().into_iter().flatten() {
                pending.push(f["type"].as_str().unwrap().to_owned());
            }
        };
        for op in beambench_api::routes::desktop::shared_operations() {
            add_fields(&json!(op));
        }
        for row in examples::workflows()
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_array)
            .flatten()
        {
            add_fields(row);
        }
        while let Some(ty) = pending.pop() {
            for part in ty.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                if !part.starts_with(char::is_uppercase)
                    || matches!(
                        part,
                        "Option"
                            | "Vec"
                            | "String"
                            | "Value"
                            | "Id"
                            | "Uuid"
                            | "PathBuf"
                            | "HashMap"
                            | "BTreeMap"
                            | "HashSet"
                            | "BTreeSet"
                            | "Box"
                            | "Arc"
                            | "DateTime"
                            | "Utc"
                            | "MachineProfileId"
                            | "ObjectId"
                            | "LayerId"
                            | "ProjectId"
                    )
                    || !seen.insert(part.to_string())
                {
                    continue;
                }
                let spec = types
                    .iter()
                    .find(|v| v["name"] == part)
                    .unwrap_or_else(|| panic!("No type definition for {part} in {ty}"));
                for group in
                    std::iter::once(spec).chain(spec["variants"].as_array().into_iter().flatten())
                {
                    for f in group["fields"].as_array().into_iter().flatten() {
                        pending.push(f["type"].as_str().unwrap().to_owned());
                    }
                }
            }
        }
    }

    #[test]
    fn ordinary_search_phrases_find_review_and_design_tools() {
        for (query, expected) in [
            ("QR code", "vector edit generate-barcode"),
            ("convert to vector", "trace_image"),
            ("engrave a photo", "adjust_image_preview"),
            ("raster image", "project import-image"),
            ("search files", "connected_library_files"),
            ("align centers", "workspace_action"),
            ("center design", "design plan"),
            ("line and fill", "project edit add-cut-entry"),
            ("layer settings", "project edit update-cut-entry"),
            ("material test", "quality-test preview"),
            ("preview engraving", "workspace_preview"),
            ("connect laser", "machine discover"),
            ("job history", "job result"),
            ("hotkeys", "workspace_shortcuts"),
            ("calibrate steps", "workspace_assist"),
            ("circular array", "design plan"),
            ("burn", "job check"),
        ] {
            let index = command_index(Some(query.into()), None).unwrap();
            assert!(
                index["commands"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["command"] == format!("beambench-cli {expected}"))
                    || index["actions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|r| r["operation"] == expected),
                "{query}: {expected}"
            );
        }
    }

    #[test]
    fn command_index_includes_dynamic_and_static_arguments() {
        let index = command_index(Some("project edit add-object".into()), None).unwrap();
        let rows = index["commands"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|v| v["command"] == "beambench-cli project edit add-object"
                    && v["arguments"][0]["long"] == "input")
        );
        assert!(rows.iter().all(|v| {
            v["command"]
                .as_str()
                .unwrap()
                .contains("project edit add-object")
        }));
        assert!(
            command_index(Some("desktop run".into()), None).unwrap()["commands"][0]["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg["name"] == "operation" && arg["required"] == true)
        );
    }
}
