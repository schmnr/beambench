//! Pure desktop calculations. No filesystem, network or script input.
use super::*;
use rquickjs::{CatchResultExt, Context, Function, Runtime};
pub(crate) fn calculate(mut input: Value) -> Result<Value, String> {
    if let Some(project) = input.get_mut("project") {
        super::canvas::expand_paths(project);
    }
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(192 * 1024 * 1024);
    let start = std::time::Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || start.elapsed().as_secs() >= 10)));
    let vm = Context::full(&runtime).map_err(|e| e.to_string())?;
    let result: String = vm.with(|ctx| {
        let invoke = || -> rquickjs::Result<String> {
            super::canvas::install_editor(&ctx)?;
            ctx.eval::<(), _>(include_str!(concat!(env!("OUT_DIR"), "/editor.js")))?;
            let editor: Function = ctx.globals().get("editor")?;
            editor.call((input.to_string(),))
        };
        invoke().catch(&ctx).map_err(|e| e.to_string())
    })?;
    serde_json::from_str(&result).map_err(|e| e.to_string())
}

pub(crate) fn shortcuts(ctx: &ServiceContext, bindings: Value) -> Result<Value, String> {
    let macros: Vec<_> = ctx
        .get_macros()?
        .into_iter()
        .filter_map(|m| m.hotkey)
        .collect();
    calculate(json!({"kind":"hotkeys","bindings":bindings,"macros":macros}))
}
