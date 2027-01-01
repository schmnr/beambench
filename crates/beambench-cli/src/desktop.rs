//! Discover the actual running host's extensions, including feature-gated commands.
use super::*;
use serde_json::json;

#[derive(Subcommand)]
pub(super) enum DesktopCmd {
    /// List operations, fields and required confirmations, optionally filtered by name or group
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
                if let Some(filter) = filter {
                    let query = filter.replace('-', "_").to_lowercase();
                    let operations = schema["operations"]
                        .as_array_mut()
                        .ok_or("Invalid desktop catalog")?;
                    operations.retain(|op| {
                        ["name", "group"]
                            .iter()
                            .any(|key| op[key].as_str().is_some_and(|s| s.contains(&query)))
                    });
                    let names = operations
                        .iter()
                        .map(|op| op["name"].clone())
                        .collect::<Vec<_>>();
                    if let Some(only) = schema["desktop_only"].as_array_mut() {
                        only.retain(|op| names.contains(op));
                    }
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
pub(super) fn command_index(filter: Option<String>) -> Value {
    use clap::CommandFactory;
    fn visit(cmd: &clap::Command, path: &str, rows: &mut Vec<Value>, filter: &str) {
        if cmd.has_subcommands() {
            for child in cmd
                .get_subcommands()
                .filter(|c| !c.is_hide_set() && c.get_name() != "help")
            {
                visit(child, &format!("{path} {}", child.get_name()), rows, filter);
            }
        } else if path.contains(filter)
            || (matches!(filter, "canvas" | "screenshot")
                && (path.ends_with("design render") || path.ends_with("camera overlay render")))
            || (matches!(filter, "connect_bsl" | "connect-bsl" | "bsl usb")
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
    visit(
        &root,
        "beambench-cli",
        &mut rows,
        filter.as_deref().unwrap_or_default(),
    );
    let mut index = json!({"schema_version":1,"commands":rows,"desktop_operations":"beambench-cli desktop schema --json","input_types":"beambench-cli agent types",
        "global_flags":root.get_arguments().filter(|a|a.is_global_set()).filter_map(|a|a.get_long()).collect::<Vec<_>>()});
    index_actions(
        &mut index,
        filter.as_deref(),
        json!(beambench_api::routes::desktop::shared_operations()),
    );
    index
}

pub(super) fn index_actions(index: &mut Value, filter: Option<&str>, operations: Value) {
    let query = filter
        .unwrap_or_default()
        .to_lowercase()
        .replace(['-', ' '], "_");
    let hits = operations
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| {
            ["name", "group"]
                .iter()
                .any(|k| v[k].as_str().is_some_and(|s| s.contains(&query)))
        })
        .map(|v| {
            let op = v["name"].as_str().unwrap_or_default();
            json!({
                "operation":op, "description":v["description"],
                "schema":format!("desktop schema {op}"),
                "validate":format!("desktop validate {op} --input FILE"),
                "run":format!("desktop run {op} --input FILE")
            })
        })
        .collect::<Vec<_>>();
    index["actions"] = json!(hits);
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
        let index = command_index(Some("project edit add-object".into()));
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
            command_index(Some("desktop run".into()))["commands"][0]["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg["name"] == "operation" && arg["required"] == true)
        );
    }
}
