//! Discover the actual running host's extensions, including feature-gated commands.
use super::*;
use beambench_service::agent::tasks::{TASKS, Task};
use serde_json::json;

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
        let task = TASKS.iter().find(|task| {
            task.aliases.iter().any(|alias| {
                query == *alias
                    || (task.provider.is_some() && phrase.contains(&format!(" {alias} ")))
            })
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
        operations.retain(|op| {
            ["name", "group"]
                .iter()
                .any(|key| op[key].as_str().is_some_and(|s| s.contains(&needle)))
                || self.task.is_some_and(|task| {
                    task.operations
                        .contains(&op["name"].as_str().unwrap_or_default())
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
            beambench_api::routes::desktop::add_example_inputs(op);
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
    Schema { filter: Option<String> },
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
        let result = local_api_json_request(
            Method::POST,
            "/api/v1/desktop/run",
            Some(json!({
                "operation": operation,
                "input": input, "validate_only":validate_only, "confirmations": confirmations
            })),
        )?;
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
        } else if path.replace('-', " ").contains(filter)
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
    let mut index = json!({"schema_version":1,"commands":rows,"desktop_operations":"beambench-cli desktop schema --json","input_types":"beambench-cli agent types",
        "global_flags":root.get_arguments().filter(|a|a.is_global_set()).filter_map(|a|a.get_long()).collect::<Vec<_>>()});
    let mut operations = if let Some(catalog) = live {
        index["host_mode"] = catalog["host_mode"].clone();
        index["host_version"] = catalog["version"].clone();
        catalog["operations"]
            .as_array()
            .ok_or("Invalid desktop catalog")?
            .clone()
    } else {
        beambench_api::routes::desktop::shared_operations()
            .iter()
            .map(|op| json!(op))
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
                "run":format!("desktop run {op} --input FILE")
            });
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
    let mut types: Vec<Value> =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/types.json")))
            .expect("generated input types");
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
    json!({"schema_version":1,"types":types,"help":"Use agent types NAME for fields and choices. Id and Uuid are UUID strings. Option<T> allows null. Vec<T> is an array. Validate inputs against the target version."})
}

#[cfg(test)]
mod tests {
    use super::*;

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
