//! Run the desktop's offline evidence calculations in a fresh embedded VM.
//! No script loader, filesystem, environment, network or host commands are
//! exposed. Input is always a function argument, never JavaScript source.
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use rquickjs::{
    CatchResultExt, Context, Ctx, Exception, Function, Object, Promise, Runtime, TypedArray,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

static WORKERS: Semaphore = Semaphore::const_new(2);

fn decode_base64(ctx: Ctx<'_>, mut data: String) -> rquickjs::Result<TypedArray<'_, u8>> {
    data.retain(|c| !c.is_ascii_whitespace());
    while !data.len().is_multiple_of(4) {
        data.push('=');
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| Exception::throw_message(&ctx, "Invalid base64"))?;
    TypedArray::new(ctx, bytes)
}

fn decode_text(data: TypedArray<'_, u8>, label: String, fatal: bool) -> rquickjs::Result<String> {
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::UTF_8);
    // SAFETY: decoding is synchronous with no calls into JS while borrowing.
    let (text, errors) = {
        let bytes = unsafe { data.as_bytes() }.ok_or(rquickjs::Error::UnrelatedRuntime)?;
        let (text, errors) = encoding.decode_with_bom_removal(bytes);
        (text.into_owned(), errors)
    };
    if fatal && errors {
        return Err(Exception::throw_message(
            data.ctx(),
            "Invalid text encoding",
        ));
    }
    Ok(text)
}

fn pack<'js>(data: TypedArray<'js, u8>) -> rquickjs::Result<Object<'js>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    let (digest, written) = {
        // SAFETY: hashing and compression only borrow bytes synchronously.
        // The JS context is not re-entered until the borrow ends.
        let bytes = unsafe { data.as_bytes() }.ok_or(rquickjs::Error::UnrelatedRuntime)?;
        (Sha256::digest(bytes), encoder.write_all(bytes))
    };
    let packed = written
        .and_then(|_| encoder.finish())
        .map_err(|_| Exception::throw_message(data.ctx(), "Could not compress archive"))?;
    let result = Object::new(data.ctx().clone())?;
    result.set("sha256", format!("{digest:x}"))?;
    result.set("packedBytes", packed.len())?;
    result.set("gzipBase64", STANDARD.encode(packed))?;
    Ok(result)
}

fn offline(task: &str, input: Value) -> Result<Value, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(384 * 1024 * 1024);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed() >= Duration::from_secs(30)
    })));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let json = context.with(|ctx| {
        let run = || -> rquickjs::Result<String> {
            let globals = ctx.globals();
            globals.set("decodeTextBytes", Function::new(ctx.clone(), decode_text)?)?;
            globals.set("decodeBase64", Function::new(ctx.clone(), decode_base64)?)?;
            globals.set("packBytes", Function::new(ctx.clone(), pack)?)?;
            ctx.eval::<(), _>(include_str!(concat!(env!("OUT_DIR"), "/evidence.js")))?;
            let calc: Function = globals.get("calculate")?;
            let result: Promise = calc.call((task, input.to_string()))?;
            result.finish()
        };
        run()
            .catch(&ctx)
            .map_err(|e| format!("Diagnostic calculation failed. {e}"))
    })?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

pub(super) async fn calculate(task: &str, input: Value) -> Result<Value, String> {
    let permit = WORKERS.acquire().await.map_err(|e| e.to_string())?;
    let task = task.to_owned();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        offline(&task, input)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn offline_calculations_share_the_desktop_implementation() {
        let trace = calculate(
            "recording",
            json!({"filename":"log.csv","base64":"MSBUWCAwMAoyIFJYIGZm"}),
        )
        .await
        .unwrap();
        assert_eq!(trace["frames"][1]["hex"], "ff");
        let matches = calculate("correlate", json!({"trace":trace}))
            .await
            .unwrap();
        assert_eq!(matches["causalMeaningVerified"], false);
        let bundle = calculate(
            "bundle",
            json!({"evidence":{},"dossier":{
                "brand_and_model":"Test","motion_kind":"unknown","peripherals":{},
                "laser_sources":"","notes":"omit-this-private-note","willing_to_test":false
            }}),
        )
        .await
        .unwrap();
        assert_eq!(bundle["schema"], "beam-bench-transfers-v1");
        assert_eq!(bundle["model"], "Test");
        assert!(!bundle.to_string().contains("omit-this-private-note"));
        let file = json!({"filename":"a.svg","base64":"AQID","kind":"project"});
        let packed = calculate("archive", json!({"files":[file,file]}))
            .await
            .unwrap();
        assert_eq!(packed.as_array().unwrap().len(), 1);
        assert_eq!(packed[0]["bytes"], 3);
        let invalid = calculate("archive", json!({"files":[{"kind":"other"}]}))
            .await
            .unwrap_err();
        assert!(invalid.contains("Invalid archive type"));
    }
}
