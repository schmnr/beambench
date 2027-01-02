//! Compile only reviewed operations into direct calls. Function argument types
//! are inferred by rustc from the same functions Tauri calls. Never dispatch IPC
//! by a caller-provided string, and never publish a new command by default.
use quote::{ToTokens, quote};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
use syn::{FnArg, Item, Pat, visit::Visit};

#[derive(Default)]
struct Registered(BTreeSet<String>);
impl<'ast> Visit<'ast> for Registered {
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if m.path.segments.last().unwrap().ident == "generate_handler" {
            let items = m
                .parse_body_with(
                    syn::punctuated::Punctuated::<syn::ExprPath, syn::Token![,]>::parse_terminated,
                )
                .unwrap();
            for item in items {
                let path = item.path.to_token_stream().to_string().replace(' ', "");
                let key = path.strip_prefix("commands::").unwrap_or(&path);
                let (group, _) = key.split_once("::").unwrap();
                // Covered by the native workflow signature tests in the service.
                if !matches!(
                    group,
                    "project" | "vector" | "art_library" | "variable_text" | "quality_test"
                ) {
                    self.0.insert(key.into());
                }
            }
        }
    }
}

fn source(path: &str) -> syn::File {
    println!("cargo:rerun-if-changed={path}");
    syn::parse_file(&fs::read_to_string(path).unwrap()).unwrap()
}

pub fn generate(portable: bool) {
    let mut registered = Registered::default();
    let shared = include_str!("commands.txt");
    let mut names = BTreeSet::new();
    let catalog = if portable {
        shared
    } else {
        registered.visit_file(&source("src/main.rs"));
        println!("cargo:rerun-if-changed=desktop-commands.txt");
        for line in shared.lines() {
            let mut words = line.split('#').next().unwrap().split_whitespace();
            let Some(key) = words.next() else { continue };
            names.insert(key.split_once("::").unwrap().1);
            if words.next() != Some("custom") {
                assert!(registered.0.remove(key), "Stale shared command: {key}");
            }
        }
        &fs::read_to_string("desktop-commands.txt").unwrap()
    };
    let mut modules = BTreeMap::new();
    let (mut operations, mut calls) = (vec![], vec![]);
    for line in catalog.lines() {
        let mut words = line.split('#').next().unwrap().split_whitespace();
        let Some(key) = words.next() else { continue };
        let (group, name) = key.split_once("::").unwrap();
        let policy = words.next().expect("missing desktop command policy");
        if !portable && policy != "custom" {
            assert!(
                registered.0.remove(key),
                "Stale or duplicate desktop command policy: {key}"
            );
        }
        match policy {
            "existing" | "internal" | "interactive" | "adapter" => continue,
            "run" | "edit" | "custom" => (),
            _ => panic!("Unknown policy for {key}"),
        }
        assert!(names.insert(name), "Duplicate operation {name}");
        let edit = policy == "edit";
        let confirmations = words
            .map(|flag| {
                assert!(
                    matches!(
                        flag,
                        "motion"
                            | "laser_on"
                            | "device_write"
                            | "destructive"
                            | "external"
                            | "clipboard"
                            | "recording"
                            | "print"
                            | "submit"
                    ),
                    "Unknown confirmation {flag}"
                );
                format!("confirm_{flag}")
            })
            .collect::<Vec<_>>();
        let module = modules
            .entry(group)
            .or_insert_with(|| source(&format!("src/commands/{group}.rs")));
        let func = module
            .items
            .iter()
            .find_map(|item| match item {
                Item::Fn(f) if f.sig.ident == name => Some(f),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing function {key}"));
        let description = func
            .attrs
            .iter()
            .filter_map(|attr| {
                if let syn::Meta::NameValue(meta) = &attr.meta
                    && meta.path.is_ident("doc")
                    && let syn::Expr::Lit(expr) = &meta.value
                    && let syn::Lit::Str(s) = &expr.lit
                {
                    return Some(s.value().trim().to_owned());
                }
                None
            })
            .collect::<Vec<_>>()
            .join(" ");
        let description = if description.is_empty() {
            let mut words = name.replace('_', " ");
            words[..1].make_ascii_uppercase();
            format!("{words}.")
        } else {
            description
        };
        let (mut fields, mut args, mut parse) = (vec![], vec![], vec![]);
        for (index, param) in func.sig.inputs.iter().enumerate() {
            let FnArg::Typed(arg) = param else {
                panic!("unexpected receiver")
            };
            let Pat::Ident(pat) = &*arg.pat else {
                panic!("unexpected pattern")
            };
            let field = pat.ident.to_string();
            let ty = arg.ty.to_token_stream().to_string().replace(' ', "");
            let value = if field == "ready" && group == "onboarding" {
                quote!({
                    let svc = ctx.clone();
                    move |seconds| {
                        svc.emit_event("onboarding-recorder-ready", serde_json::json!(seconds))
                    }
                })
            } else if ty == "&super::Integrations" {
                quote!(services)
            } else if ty == "&RemoteHost" {
                quote!(&services.remote)
            } else if ty == "&ConnectedLibrary" {
                quote!(&services.library)
            } else if ty == "super::RestorePolicy" {
                quote!(crate::commands::RestorePolicy(
                    if confirmations.iter().any(|v| v == "deny_discard") {
                        beambench_service::ops::project::DiscardChanges::Denied
                    } else {
                        beambench_service::ops::project::DiscardChanges::confirmed(
                            confirmations.iter().any(|v| v == "confirm_destructive"),
                        )
                    }
                ))
            } else if ty == "super::Destructive" {
                quote!(crate::commands::Destructive(
                    confirmations.iter().any(|v| v == "confirm_destructive")
                ))
            } else if ty == "super::Advisories" {
                quote!(crate::commands::Advisories(
                    confirmations.iter().any(|v| v == "confirm_advisories")
                ))
            } else if ty == "super::Laser" {
                quote!(crate::commands::Laser(
                    confirmations.iter().any(|v| v == "confirm_laser_on")
                ))
            } else if ty == "super::SkipHome" {
                quote!(crate::commands::SkipHome(
                    confirmations.iter().any(|v| v == "skip_home")
                ))
            } else if ty == "super::Motion" {
                quote!(crate::commands::Motion(
                    confirmations.iter().any(|v| v == "confirm_motion")
                ))
            } else if field == "open" && group == "connected_library" {
                quote!(|url| services.open(url, true))
            } else if field == "focus" && group == "connected_library" {
                quote!(|| services.focus.as_ref().is_none_or(|f| f()))
            } else if field == "alive" && group == "connected_library" {
                quote!({
                    let alive = services.alive.clone();
                    move || alive.as_ref().is_none_or(|f| f())
                })
            } else if ty == "Arc<ServiceContext>" {
                quote!(ctx.clone())
            } else if ty.starts_with("State<") || ty.starts_with("tauri::State<") {
                quote!(app.state())
            } else if ty == "tauri::AppHandle" {
                quote!(app.clone())
            } else if ty == "tauri::Window" {
                quote!(
                    app.get_webview_window("main")
                        .map(|w| w.as_ref().window().clone())
                        .ok_or_else(|| ServiceError::invalid_state("No main window"))?
                )
            } else if ty == "tauri::WebviewWindow" || ty == "WebviewWindow" {
                quote!(
                    app.get_webview_window("main")
                        .ok_or_else(|| ServiceError::invalid_state("No main window"))?
                )
            } else if ty.starts_with("tauri::ipc::Channel<") {
                quote!(tauri::ipc::Channel::new(|_| Ok(())))
            } else {
                let required = !ty.starts_with("Option<");
                let file = ty.contains("String")
                    && matches!(
                        field.as_str(),
                        "application_path" | "file_path" | "file_paths" | "path" | "recovery_path"
                    );
                fields.push(quote!(Field{name:#field,ty:#ty,required:#required,file:#file}));
                let id = quote::format_ident!("arg_{index}");
                parse.push(quote!(let #id = argument(&mut input,#field)?;));
                quote!(#id)
            };
            args.push(value);
        }
        let path: syn::Path = syn::parse_str(&format!("crate::commands::{key}")).unwrap();
        let mut invoke = quote!(#path(#(#args),*));
        if func.sig.asyncness.is_some() {
            invoke = quote!(tokio::runtime::Handle::current().block_on(#invoke));
        }
        let result = func
            .sig
            .output
            .to_token_stream()
            .to_string()
            .replace(' ', "");
        // These functions run directly on the API's blocking worker. Scope
        // auto-home to that worker through registration of the live session.
        if matches!(
            name,
            "connect_machine_candidate" | "connect_serial_manually"
        ) {
            assert!(
                func.sig.asyncness.is_none(),
                "Scope motion inside the connection worker"
            );
            invoke = quote!({
                let (result,skipped)=beambench_service::ops::machine::connect_with_motion(
                    confirmations.iter().any(|v| v=="confirm_motion"),
                    || #invoke
                ).map_err(command_error)?;
                crate::routes::machine::connection_notice(encode(result)?,skipped)
            });
        }
        // Match the outer result type even if the function uses a fully
        // qualified path. Never serialize Err as a successful JSON response.
        else if let syn::ReturnType::Type(_, ty) = &func.sig.output
            && let syn::Type::Path(path) = ty.as_ref()
            && let Some(segment) = path.path.segments.last()
        {
            if segment.ident == "ServiceResult"
                || (segment.ident == "Result" && result.ends_with("ServiceError>"))
            {
                invoke = quote!(#invoke?);
            } else if segment.ident == "Result" {
                invoke = quote!(#invoke.map_err(command_error)?);
            }
        }
        let cfg = (group == "test_center")
            .then(|| quote!(#[cfg(all(debug_assertions,feature="test-center"))]));
        operations.push(quote! {
            #cfg Operation{
                name:#name, group:#group, description:#description,
                fields:&[#(#fields),*], confirmation:&[#(#confirmations),*],
                result:#result, edits_project:#edit
            }
        });
        calls.push(quote!(#cfg #name => {
            #(#parse)*
            if validate {return Ok(serde_json::json!({"valid":true,"operation":name}))}
            encode(#invoke)
        }));
    }
    assert!(
        registered.0.is_empty(),
        "Classify new commands in desktop-commands.txt: {:?}",
        registered.0
    );
    let context = if portable {
        quote!(ctx:&Arc<ServiceContext>,services:&crate::commands::Integrations,confirmations:&[String])
    } else {
        quote!(app:&tauri::AppHandle)
    };
    let output = quote! {
        const OPERATIONS:&[Operation]=&[#(#operations),*];
        #[allow(clippy::unit_arg)]
        fn execute(#context, name:&str, mut input:Map<String,Value>, validate:bool)->ServiceResult<Value>{
            match name {
                #(#calls,)*
                _=>Err(ServiceError::invalid_input("Unknown desktop operation"))
            }
        }
    };
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("desktop.rs"),
        output.to_string(),
    )
    .unwrap();
}
