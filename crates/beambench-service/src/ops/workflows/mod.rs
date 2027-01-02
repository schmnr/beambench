//! Native project workflows shared by desktop commands and programmatic clients.

// One definition owns deserialization, dispatch and discovery. The CLI builds
// its subcommands from this catalog, so adding an operation exposes it consistently.
macro_rules! define_commands {
    ($ctx:ident; $( $name:ident { $( $field:ident: $ty:ty ),* } => $call:expr; )*) => {
        #[allow(non_camel_case_types, clippy::large_enum_variant)]
        pub enum Command { $( $name { $( $field: $ty ),* }, )* }

        impl<'de> serde::Deserialize<'de> for Command {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                use serde::de::Error as _;
                let mut body = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
                // Dispatch before visiting the input. Serde's internally tagged
                // enum buffers its contents and hides ignored nested fields.
                let tag = body.remove("command").ok_or_else(|| D::Error::missing_field("command"))?;
                match tag.as_str() {
                    $( Some(stringify!($name)) => {
                        #[derive(serde::Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Input { $( $field: $ty, )* }
                        let Input { $( $field, )* } =
                            super::strict_input(serde_json::Value::Object(body)).map_err(D::Error::custom)?;
                        Ok(Self::$name { $( $field, )* })
                    }, )*
                    _ => Err(D::Error::custom("Unknown workflow operation. Use agent workflows.")),
                }
            }
        }

        impl Command {
            pub async fn execute(self, $ctx: &std::sync::Arc<crate::ServiceContext>) -> Result<serde_json::Value, super::WorkflowError> {
                match self {
                    $( Self::$name { $( $field ),* } => {
                        serde_json::to_value($call.map_err(super::WorkflowError::from)?).map_err(|e| super::WorkflowError::from(e.to_string()))
                    }, )*
                }
            }
        }

        pub fn schema() -> serde_json::Value {
            serde_json::Value::Array(vec![ $( serde_json::json!({
                "operation": stringify!($name),
                "fields": [ $( {
                    "name": stringify!($field), "type": stringify!($ty),
                    "required": !stringify!($ty).starts_with("Option"),
                }, )* ],
            }), )* ])
        }
    };
}
pub(crate) use define_commands;
pub mod art_library;
pub mod project;
pub mod quality_test;
pub mod variable_text;
pub mod vector;

/// Reject unconsumed input at the automation boundary without changing the
/// compatibility rules used when reading older project files.
pub fn strict_input<T: serde::de::DeserializeOwned>(
    body: serde_json::Value,
) -> Result<T, serde_json::Error> {
    use serde::de::Error as _;
    let mut ignored = Vec::new();
    let value = serde_ignored::deserialize(body, |path| ignored.push(path.to_string()))?;
    if !ignored.is_empty() {
        let fields = ignored
            .iter()
            .map(|path| {
                let leaf = path.rsplit('.').next().unwrap_or(path);
                // Suggest a setting for a single mistyped character. Never apply a correction.
                for key in [
                    "speed_mm_min",
                    "power_percent",
                    "power_min_percent",
                    "passes",
                    "raster_settings",
                    "vector_settings",
                ] {
                    if leaf.is_ascii() && leaf.len().abs_diff(key.len()) <= 1 {
                        let i = leaf
                            .bytes()
                            .zip(key.bytes())
                            .take_while(|(a, b)| a == b)
                            .count();
                        let diff = leaf[i..].len().max(key[i..].len());
                        if diff > 0 && leaf.ends_with(&key[key.len() - (diff - 1)..]) {
                            return format!("{path} (did you mean {key}?)");
                        }
                    }
                }
                path.clone()
            })
            .collect::<Vec<_>>();
        return Err(serde_json::Error::custom(format!(
            "Unknown input field(s) {}. Check field names with agent types before retrying.",
            fields.join(", ")
        )));
    }
    Ok(value)
}

#[derive(Debug)]
pub struct WorkflowError {
    pub message: String,
    pub details: serde_json::Value,
}

impl From<String> for WorkflowError {
    fn from(message: String) -> Self {
        Self {
            message,
            details: serde_json::Value::Null,
        }
    }
}

impl From<beambench_core::QualityTestError> for WorkflowError {
    fn from(error: beambench_core::QualityTestError) -> Self {
        Self {
            message: format!("{error:?}"),
            details: serde_json::to_value(error).unwrap_or_default(),
        }
    }
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "project": project::schema(),
        "vector": vector::schema(),
        "art_library": art_library::schema(),
        "variable_text": variable_text::schema(),
        "quality_test": quality_test::schema(),
        "examples": {
            "material_test_request": beambench_core::QualityTestRequest::Material(Default::default()),
            "focus_test_request": beambench_core::QualityTestRequest::Focus(Default::default()),
            "interval_test_request": beambench_core::QualityTestRequest::Interval(Default::default()),
            "variable_text_config": beambench_core::variable_text::VariableTextConfig {
                template: "SN-{Serial:1,1,3}".into(), mode: None, offset: None,
                source: beambench_core::variable_text::VariableTextSource::default(),
            },
            "nest_options": crate::ops::nesting::NestOptions::default(),
            "resize_slots_options": crate::ops::project::ResizeSlotsOptions {
                current_thickness_mm: 3.0, new_thickness_mm: 4.0, tolerance_mm: 0.05,
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_desktop_workflow_is_in_the_public_catalog_or_has_a_dedicated_endpoint() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tauri-app/src-tauri/src/commands");
        let schema = schema();
        for group in [
            "project",
            "vector",
            "art_library",
            "variable_text",
            "quality_test",
        ] {
            let source = std::fs::read_to_string(root.join(format!("{group}.rs"))).unwrap();
            let catalog = schema[group].as_array().unwrap();
            for command in source.split("#[tauri::command]").skip(1) {
                let signature = command
                    .split("pub ")
                    .nth(1)
                    .unwrap()
                    .split('{')
                    .next()
                    .unwrap();
                let name = signature
                    .split("fn ")
                    .nth(1)
                    .unwrap()
                    .split('(')
                    .next()
                    .unwrap();
                if ["replace_project", "create_project", "close_project"].contains(&name) {
                    continue;
                }
                let entry = catalog
                    .iter()
                    .find(|entry| entry["operation"] == name)
                    .unwrap_or_else(|| {
                        panic!("Desktop command {group}.{name} needs CLI/API coverage")
                    });
                let args = signature
                    .split_once('(')
                    .unwrap()
                    .1
                    .split(") ->")
                    .next()
                    .unwrap();
                // Desktop asks the user for both folders. Headless clients supply
                // the two paths explicitly instead of native picker titles.
                if group == "art_library" && name == "import_art_library_folder" {
                    let desktop: Vec<_> = args
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    assert_eq!(
                        desktop,
                        [
                            "window: tauri::Window",
                            "source_title: String",
                            "destination_title: String"
                        ]
                    );
                    assert_eq!(
                        entry["fields"],
                        serde_json::json!([
                            {"name":"source", "type":"String", "required":true},
                            {"name":"path", "type":"String", "required":true},
                        ])
                    );
                    continue;
                }
                for argument in args.split(',') {
                    let Some((field, _)) = argument.trim().split_once(':') else {
                        continue;
                    };
                    if !field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        || ["svc", "ctx", "_svc"].contains(&field)
                    {
                        continue;
                    }
                    assert!(
                        entry["fields"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|f| f["name"] == field),
                        "New desktop argument {group}.{name}.{field} needs public coverage"
                    );
                }
                for field in entry["fields"].as_array().unwrap() {
                    let field = field["name"].as_str().unwrap();
                    assert!(
                        signature.contains(&format!("{field}:")),
                        "Stale field {group}.{name}.{field}"
                    );
                }
            }
        }
    }
}
