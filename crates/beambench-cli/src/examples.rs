//! Fill gaps in hand-written examples from the same serde types shown by
//! agent types. These are inputs for validation, never execution defaults.
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

static TYPES: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/types.json")))
        .expect("generated input types")
});
static BY_NAME: LazyLock<HashMap<&str, &Value>> = LazyLock::new(|| {
    TYPES
        .iter()
        .filter_map(|v| Some((v["name"].as_str()?, v)))
        .collect()
});
const ID: &str = "00000000-0000-0000-0000-000000000001";

pub(super) fn type_catalog() -> &'static [Value] {
    &TYPES
}

fn sample(ty: &str, name: &str, depth: usize) -> Value {
    if depth > 16 || ty.starts_with("Option<") {
        return Value::Null;
    }
    if ty.starts_with("Vec<") || ty.starts_with("HashSet<") || ty.starts_with("BTreeSet<") {
        return json!([]);
    }
    if let Some((inner, len)) = ty
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .and_then(|s| s.rsplit_once(';'))
    {
        return Value::Array(vec![
            sample(inner, name, depth + 1);
            len.parse::<usize>().unwrap_or(0).min(1024)
        ]);
    }
    if let Some(tuple) = ty.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return Value::Array(
            tuple
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| sample(s, name, depth + 1))
                .collect(),
        );
    }
    let ty = ty.rsplit("::").next().unwrap_or(ty);
    match ty {
        "bool" => json!(false),
        "f32" | "f64" | "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64"
        | "usize" => json!(1),
        "String" if name == "id" || name.ends_with("_id") => json!(ID),
        "String" => json!(format!("<{name}>")),
        "Uuid" => json!(ID),
        "QualityTestRequest" => {
            json!(beambench_core::QualityTestRequest::Focus(Default::default()))
        }
        "VariableTextConfig" => {
            beambench_service::ops::workflows::schema()["examples"]["variable_text_config"].take()
        }
        "LibraryMimeType" => json!("image/svg+xml"),
        _ if ty.starts_with("Id<") => json!(ID),
        _ if BY_NAME.contains_key(ty) => shape(BY_NAME[ty], depth + 1),
        _ if ty.ends_with("Id") => json!(ID),
        _ => json!({}),
    }
}

fn shape(spec: &Value, depth: usize) -> Value {
    let fields = spec["fields"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let field_value = |f: &Value| {
        let name = f["name"].as_str().unwrap_or("");
        let ty = f["type"].as_str().unwrap_or("").replace(' ', "");
        if f["file"] == true && ty == "String" {
            return json!(std::env::temp_dir().join("beambench-example.svg"));
        }
        sample(&ty, name, depth + 1)
    };
    match spec["kind"].as_str() {
        Some("alias") => sample(spec["type"].as_str().unwrap_or(""), "", depth + 1),
        Some("newtype") => field_value(&fields[0]),
        Some("tuple") => Value::Array(fields.iter().map(field_value).collect()),
        Some("unit") => Value::Null,
        Some("enum") => {
            let variant = &spec["variants"][0];
            let key = variant["name"].as_str().unwrap_or("");
            let mut data = shape(variant, depth + 1);
            let tag = &spec["tagging"];
            let label = tag["tag"].as_str().unwrap_or("");
            match tag["kind"].as_str() {
                Some("external") if data.is_null() => json!(key),
                Some("external") => json!({(key):data}),
                Some("internal") => {
                    data[label] = json!(key);
                    data
                }
                Some("adjacent") => {
                    json!({(label):key,(tag["content"].as_str().unwrap_or("")):data})
                }
                _ => data,
            }
        }
        _ => {
            let mut result = Map::new();
            for field in fields.iter().filter(|f| f["required"] == true) {
                let v = field_value(field);
                if field["flatten"] == true {
                    if let Value::Object(map) = v {
                        result.extend(map);
                    }
                } else if let Some(name) = field["name"].as_str() {
                    result.insert(name.into(), v);
                }
            }
            Value::Object(result)
        }
    }
}

pub(super) fn add_template(op: &mut Value, provider: Option<&str>) {
    if op["example_inputs"].is_array() {
        return;
    }
    let mut input = shape(op, 0);
    if let Some(provider) = provider {
        // Some account-independent operations (prepare_insert) have no provider.
        if let Some(value) = input.get_mut("provider") {
            *value = json!(provider);
        }
    }
    for pointer in
        beambench_api::routes::desktop::nested_paths(op["name"].as_str().unwrap_or_default())
    {
        if let Some(path) = input.pointer_mut(pointer)
            && path.is_string()
        {
            *path = json!(std::env::temp_dir().join("beambench-example.svg"));
        }
    }
    op["example_inputs"] = json!([input]);
    op["example_kind"] = json!("type_template");
}

pub(super) fn workflows() -> Value {
    let mut schema = beambench_service::ops::workflows::schema();
    for (group, rows) in schema.as_object_mut().unwrap() {
        let Some(ops) = rows.as_array_mut() else {
            continue;
        };
        let prefix = match group.as_str() {
            "project" => "project edit".into(),
            "vector" => "vector edit".into(),
            _ => group.replace('_', "-"),
        };
        for op in ops {
            add_template(op, None);
            let name = op["operation"].as_str().unwrap().to_owned();
            op["command"] = json!(format!(
                "beambench-cli {prefix} {}",
                crate::workflows::command_name(&name)
            ));
            op["validate"] = json!(format!("agent validate {group} {name} --input -"));
            op["permission_keys"] = json!(
                beambench_api::permissions::Policy::workflow_requirements(group, &name)
            );
            op["confirmation_flags"] = match name.as_str() {
                "delete_art_library" => json!(["--confirm-destructive"]),
                "quality_test_start" => json!(["--confirm-motion", "--confirm-laser-on"]),
                "quality_test_frame" => {
                    op["conditional"] =
                        json!("Laser framing also requires laser access and --confirm-laser-on.");
                    json!(["--confirm-motion"])
                }
                _ => json!([]),
            };
        }
    }
    schema
}
