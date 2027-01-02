//! Offline reference for nested input types. Use Serde's own derive parser for
//! wire names, defaults, flattened fields and tagged variants. The running
//! host's deserializer remains authoritative for custom validation.
use quote::ToTokens;
use serde_derive_internals::{
    Ctxt, Derive,
    ast::{Container, Data, Field, Style},
    attr::TagType,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use syn::{Item, Visibility};

fn shape(style: Style, fields: &[Field<'_>], defaulted: bool) -> Value {
    let kind = match style {
        Style::Struct => "object",
        Style::Tuple => "tuple",
        Style::Newtype => "newtype",
        Style::Unit => "unit",
    };
    let fields = fields
        .iter()
        .filter(|f| !f.attrs.skip_deserializing())
        .map(|f| {
            let ty = f.ty.to_token_stream().to_string().replace(' ', "");
            let required = !defaulted
                && f.attrs.default().is_none()
                && !ty.starts_with("Option<")
                && !f.attrs.flatten();
            let mut v =
                json!({"name":f.attrs.name().deserialize_name(),"type":ty,"required":required});
            let aliases: Vec<_> = f
                .attrs
                .aliases()
                .iter()
                .filter(|a| *a != f.attrs.name().deserialize_name())
                .collect();
            if !aliases.is_empty() {
                v["aliases"] = json!(aliases);
            }
            if f.attrs.flatten() {
                v["flatten"] = true.into();
            }
            v
        })
        .collect::<Vec<_>>();
    json!({"kind":kind,"fields":fields})
}

fn read_types(path: &Path, types: &mut Vec<Value>) {
    if path.is_dir() {
        for item in fs::read_dir(path).unwrap() {
            read_types(&item.unwrap().path(), types);
        }
        return;
    }
    if path.extension().is_none_or(|ext| ext != "rs") {
        return;
    }
    let text = fs::read_to_string(path).unwrap();
    if !text.contains("Deserialize") && !text.contains("pub type ") {
        return;
    }
    let file = syn::parse_file(&text).unwrap();
    for item in file.items {
        let (attrs, vis) = match &item {
            Item::Type(t)
                if matches!(
                    t.ident.to_string().as_str(),
                    "CutEntryId" | "LayerRef" | "FillGroupingMode" | "GrblSettingId"
                ) =>
            {
                let ty = t.ty.to_token_stream().to_string().replace(' ', "");
                types.push(json!({"name":t.ident.to_string(),"kind":"alias","type":ty,"module":path.to_string_lossy().replace('\\',"/").trim_start_matches("../").trim_end_matches(".rs")}));
                continue;
            }
            Item::Struct(s) => (&s.attrs, &s.vis),
            Item::Enum(s) => (&s.attrs, &s.vis),
            _ => continue,
        };
        // Public inputs with a private serde representation or a module-local enum.
        let wire_name = match &item {
            Item::Struct(s) if s.ident == "VariableTextSourceSerde" => Some("VariableTextSource"),
            Item::Enum(s)
                if s.ident == "Action" && path.ends_with("device_transfer/monitor.rs") =>
            {
                Some("LumosMonitorAction")
            }
            _ => None,
        };
        if (wire_name.is_none() && !matches!(vis, Visibility::Public(_)))
            || !attrs.iter().any(|a| {
                a.path().is_ident("derive")
                    && a.to_token_stream().to_string().contains("Deserialize")
            })
        {
            continue;
        }
        let input = syn::parse2(item.into_token_stream()).unwrap();
        let cx = Ctxt::new();
        let container = Container::from_ast(&cx, &input, Derive::Deserialize);
        cx.check().unwrap();
        let c = container.unwrap();
        let mut spec = match c.data {
            Data::Struct(style, fields) => shape(
                if c.attrs.transparent() {
                    Style::Newtype
                } else {
                    style
                },
                &fields,
                !c.attrs.default().is_none(),
            ),
            Data::Enum(variants) => {
                let tagging = match c.attrs.tag() {
                    TagType::External => json!({"kind":"external"}),
                    TagType::Internal { tag } => json!({"kind":"internal","tag":tag}),
                    TagType::Adjacent { tag, content } => {
                        json!({"kind":"adjacent","tag":tag,"content":content})
                    }
                    TagType::None => json!({"kind":"untagged"}),
                };
                let variants = variants
                    .iter()
                    .filter(|v| !v.attrs.skip_deserializing())
                    .map(|v| {
                        let mut spec = shape(v.style, &v.fields, false);
                        spec["name"] = v.attrs.name().deserialize_name().into();
                        spec
                    })
                    .collect::<Vec<_>>();
                json!({"kind":"enum","tagging":tagging,"variants":variants})
            }
        };
        spec["name"] = wire_name
            .map(str::to_owned)
            .unwrap_or_else(|| c.ident.to_string())
            .into();
        if c.ident == "MonitorRequest" {
            for field in spec["fields"].as_array_mut().unwrap() {
                if field["name"] == "action" {
                    field["type"] = json!("LumosMonitorAction");
                }
            }
        }
        spec["module"] = path
            .to_string_lossy()
            .trim_start_matches("../")
            .trim_end_matches(".rs")
            .replace('\\', "/")
            .into();
        types.push(spec);
    }
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=Info.plist");
        println!(
            "cargo:rustc-link-arg-bin=beambench-cli=-Wl,-sectcreate,__TEXT,__info_plist,{}/Info.plist",
            std::env::var("CARGO_MANIFEST_DIR").unwrap()
        );
    }
    let mut types = vec![];
    for dir in [
        "../beambench-api/src/commands",
        "../beambench-common/src",
        "../beambench-core/src",
        "../beambench-service/src",
        "../beambench-grbl/src",
        "../beambench-galvo/src",
        "../beambench-raster/src",
        "../beambench-planner/src",
        "../../tauri-app/src-tauri/src/commands",
    ] {
        println!("cargo:rerun-if-changed={dir}");
        read_types(Path::new(dir), &mut types);
    }
    types.sort_by_cached_key(|spec| (spec["name"].to_string(), spec["module"].to_string()));
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("types.json"),
        serde_json::to_vec(&types).unwrap(),
    )
    .unwrap();
}
