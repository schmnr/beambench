mod command_codegen;

use rolldown::{Bundler, BundlerOptions, CodeSplittingMode, OutputFormat, ResolveOptions};
use std::path::PathBuf;

// Compile the same offline modules as the desktop straight from the checkout.
// Neither building the CLI nor running it requires npm, Node or a web server.
#[tokio::main]
async fn main() {
    command_codegen::generate(true);
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for folder in [
        "headless",
        "../../tauri-app/src/commands",
        "../../tauri-app/src/i18n/menuLabelKeys.ts",
        "../../tauri-app/src/services",
        "../../tauri-app/src/canvas",
        "../../tauri-app/src/utils",
        "../../tauri-app/src/types",
    ] {
        println!("cargo:rerun-if-changed={folder}");
    }
    for name in ["evidence", "canvas", "timeline", "editor"] {
        let stub = root
            .join("headless/desktop.ts")
            .to_string_lossy()
            .into_owned();
        let aliases = [
            "../i18n",
            "../stores/notificationStore",
            "../stores/appStore",
            "@tauri-apps/api/core",
        ]
        .map(|id| (id.to_owned(), vec![Some(stub.clone())]));
        let mut aliases = Vec::from(aliases);
        aliases.push((
            "rbush".into(),
            vec![Some(
                root.join("headless/bounds.ts")
                    .to_string_lossy()
                    .into_owned(),
            )],
        ));
        let mut bundler = Bundler::new(BundlerOptions {
            input: Some(vec![format!("./headless/{name}.ts").into()]),
            cwd: Some(root.clone()),
            format: Some(OutputFormat::Iife),
            code_splitting: Some(CodeSplittingMode::Bool(false)),
            resolve: Some(ResolveOptions {
                alias: Some(aliases),
                // Never resolve desktop npm packages, even in a developer checkout.
                modules: Some(Vec::new()),
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
        let bundle = bundler.generate().await.unwrap();
        assert_eq!(
            bundle.assets.len(),
            1,
            "Expected a self-contained {name} bundle"
        );
        assert!(bundle.warnings.is_empty(), "{name}: {:?}", bundle.warnings);
        std::fs::write(
            out.join(format!("{name}.js")),
            bundle.assets[0].content_as_bytes(),
        )
        .unwrap();
    }
}
