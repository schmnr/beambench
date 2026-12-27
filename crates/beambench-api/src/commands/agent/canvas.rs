//! Render a windowless host's own canvas with the desktop's CanvasRenderer.
//! The isolated page contains embedded assets only. No control API or bridge.
use super::{live, workspace_state};
use crate::commands::Integrations;
use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_common::{CameraArtifactInfo, CameraOverlayRenderView};
use beambench_core::{ObjectData, barcode_gen};
use beambench_service::{
    ServiceContext, ServiceError, ServiceResult,
    ops::{camera, project},
};
use serde_json::{Value, json};
use std::{env, path::PathBuf, sync::Arc, time::Duration};

pub(crate) fn browser() -> Option<PathBuf> {
    if let Some(path) = env::var_os("BEAMBENCH_CHROMIUM") {
        let path = PathBuf::from(path);
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    #[cfg(target_os = "macos")]
    for name in [
        "Google Chrome",
        "Chromium",
        "Microsoft Edge",
        "Brave Browser",
    ] {
        let path = PathBuf::from(format!("/Applications/{name}.app/Contents/MacOS/{name}"));
        if path.is_file() {
            return Some(path);
        }
    }
    #[cfg(windows)]
    for root in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(env::var_os)
    {
        for name in [
            "Google/Chrome/Application/chrome.exe",
            "Microsoft/Edge/Application/msedge.exe",
            "Chromium/Application/chrome.exe",
        ] {
            let path = PathBuf::from(&root).join(name);
            if path.is_absolute() && path.is_file() {
                return Some(path);
            }
        }
    }
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| {
            [
                "chromium",
                "chromium-browser",
                "google-chrome",
                "google-chrome-stable",
                "microsoft-edge",
                "chrome.exe",
                "msedge.exe",
            ]
            .map(|name| dir.join(name))
        })
        .find(|path| path.is_file())
}

fn scene(
    ctx: &Arc<ServiceContext>,
    services: &Integrations,
    view: CameraOverlayRenderView,
    (width, height): (u32, u32),
) -> ServiceResult<Value> {
    let (project, state) = {
        let _guard = ctx
            .design_transaction_lock
            .try_lock()
            .map_err(|_| ServiceError::busy("Another design operation is running"))?;
        let state = workspace_state(ctx.clone(), services).map_err(ServiceError::internal)?;
        (project::require_project(ctx)?, state)
    };
    let settings = {
        let s = ctx
            .settings
            .lock()
            .map_err(|e| ServiceError::internal(e.to_string()))?;
        let galvo = s
            .machine_profiles
            .iter()
            .find(|p| Some(p.id) == s.active_profile_id)
            .is_some_and(|p| {
                p.galvo.is_some() || matches!(p.firmware_type.as_str(), "bsl" | "jcz")
            });
        json!({"theme":s.ui_theme,"dark":s.dark_mode,"spacing":s.grid_spacing_mm,"unit":s.display_unit,
            "mode":s.artwork_display_mode,"antialiasing":s.antialiasing,"galvo":galvo})
    };
    let isolation = services
        .session
        .settings
        .lock()
        .map_err(|e| ServiceError::internal(e.to_string()))?
        .prefs["isolation"]
        .as_array()
        .and_then(|a| a.last())
        .cloned();
    let mut images = json!({});
    let mut barcodes = json!({});
    for obj in &project.objects {
        // Preserve the clone's appearance, but generate its barcode at the
        // clone's own dimensions, matching CanvasRenderer's cache key.
        let resolved = project.resolve_clone(obj);
        let obj = resolved.as_ref().unwrap_or(obj);
        match &obj.data {
            ObjectData::RasterImage { asset_key, .. } if images.get(asset_key).is_none() => {
                let asset = project
                    .assets
                    .iter()
                    .find(|a| a.id.to_string() == *asset_key)
                    .ok_or_else(|| ServiceError::invalid_state("Missing artwork image"))?;
                let bytes = project
                    .asset_data
                    .get(&asset.id)
                    .ok_or_else(|| ServiceError::invalid_state("Missing artwork image data"))?;
                let format = match asset.media_type.extension() {
                    "jpg" => "jpeg",
                    "svg" => "svg+xml",
                    fmt => fmt,
                };
                images[asset_key] = json!(format!(
                    "data:image/{format};base64,{}",
                    STANDARD.encode(bytes.as_slice())
                ));
            }
            ObjectData::Barcode {
                barcode_type,
                data,
                width,
                height,
                options,
                ..
            } => {
                let (w, h) = if barcode_gen::shows_text(*barcode_type, options) {
                    (obj.bounds.width(), obj.bounds.height())
                } else {
                    (*width, *height)
                };
                let path =
                    barcode_gen::generate_barcode_with_options(*barcode_type, data, w, h, options)
                        .map_err(ServiceError::invalid_input)?;
                barcodes[obj.id.to_string()] = json!({"data":obj.data, "path":path.to_svg_d()});
            }
            _ => {}
        }
    }
    let c = camera::get_camera_state(ctx)?;
    let mut camera = Value::Null;
    if c.display.overlay_visible
        && c.display.effective_transform.is_some()
        && let Some(frame) = c.frame
    {
        let (exposure, shadows) = live::tone().map_err(ServiceError::internal)?;
        let bytes = std::fs::read(&frame.file_path)?;
        let url = format!(
            "data:{};base64,{}",
            frame.media_type,
            STANDARD.encode(bytes)
        );
        let warp = c
            .alignment
            .filter(|_| c.overlay_ready)
            .and_then(|a| a.image_warp);
        camera = json!({"frame":frame,"display":c.display,"centered_bed_mm":c.centered_bed_mm,
            "tone":{"exposure":exposure,"shadows":shadows},"warp":warp,"url":url});
    }
    Ok(
        json!({"width":width,"height":height,"workspace":project.workspace,"layers":project.layers,
        "objects":project.objects,"view":state,"fit":matches!(view,CameraOverlayRenderView::Fit),
        "settings":settings,"isolation":isolation,"camera":camera,"images":images,"barcodes":barcodes}),
    )
}

fn page(scene: Value) -> String {
    // No project data is interpolated as markup, a URL or JavaScript source.
    let payload = STANDARD.encode(scene.to_string());
    let script = STANDARD.encode(include_bytes!(concat!(env!("OUT_DIR"), "/canvas.js")));
    format!(
        r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src data:; img-src data:; base-uri 'none'"><body><div id="scene">{payload}</div><script src="data:text/javascript;base64,{script}"></script>"#
    )
}

pub async fn render(
    ctx: Arc<ServiceContext>,
    services: Arc<Integrations>,
    path: PathBuf,
    view: CameraOverlayRenderView,
    keep: bool,
    size: (u32, u32),
) -> ServiceResult<Value> {
    use tokio::{process::Command, time::timeout};
    if size.0 == 0
        || size.1 == 0
        || size.0 > 32767
        || size.1 > 32767
        || u64::from(size.0) * u64::from(size.1) > 40_000_000
    {
        return Err(ServiceError::invalid_input(
            "Canvas dimensions must be positive, at most 32767 per side and 40 million pixels total",
        ));
    }
    let executable=browser().ok_or_else(||ServiceError::invalid_state("Install Chrome, Chromium or Edge on the host or set BEAMBENCH_CHROMIUM to the browser executable. For an artwork-only image use design render."))?;
    let mut temp_builder = tempfile::Builder::new();
    temp_builder.prefix("beambench-viewport-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp_builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    // Linux Snap browsers have a private /tmp. A non-hidden, private
    // directory under the user's home is visible to both processes.
    #[cfg(target_os = "linux")]
    let temp = match env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        Some(home) => temp_builder
            .tempdir_in(home)
            .or_else(|_| temp_builder.tempdir())?,
        None => temp_builder.tempdir()?,
    };
    #[cfg(not(target_os = "linux"))]
    let temp = temp_builder.tempdir()?;
    let html = temp.path().join("canvas.html");
    let url = reqwest::Url::from_file_path(&html)
        .map_err(|_| ServiceError::internal("Invalid temporary directory"))?;
    let svc = ctx.clone();
    tokio::task::spawn_blocking(move || -> ServiceResult<()> {
        std::fs::write(html, page(scene(&svc, &services, view, size)?))?;
        Ok(())
    })
    .await
    .map_err(|e| ServiceError::internal(e.to_string()))??;
    let mut cmd = Command::new(executable);
    cmd.env_remove("BEAMBENCH_API_TOKEN")
        .kill_on_drop(true)
        .arg(format!(
            "--user-data-dir={}",
            temp.path().join("profile").display()
        ))
        .args([
            "--headless",
            "--disable-gpu",
            "--disable-background-networking",
            "--disable-sync",
            "--disable-extensions",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-component-update",
            "--virtual-time-budget=5000",
            "--dump-dom",
            url.as_str(),
        ]);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let output = timeout(Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| ServiceError::invalid_state("Offscreen canvas timed out"))??;
    let html = String::from_utf8_lossy(&output.stdout);
    let body = html
        .split_once("<body>")
        .and_then(|(_, s)| s.split_once("</body>"))
        .map(|(s, _)| s)
        .unwrap_or_default();
    let data=body.strip_prefix("data:image/png;base64,").ok_or_else(||ServiceError::invalid_state(
        if body.starts_with("Render failed.") {body.chars().take(240).collect::<String>()}
        else {"Headless browser could not paint the canvas. Check BEAMBENCH_CHROMIUM and the browser installation.".into()}))?;
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| ServiceError::internal("Invalid canvas PNG data"))?;
    if !output.status.success()
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.get(16..24)
            != Some(
                [size.0.to_be_bytes(), size.1.to_be_bytes()]
                    .concat()
                    .as_slice(),
            )
    {
        return Err(ServiceError::invalid_state("Incomplete canvas render"));
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&path, &bytes).await?;
    camera::remember_render_artifact(
        &ctx,
        CameraArtifactInfo {
            path: path.to_string_lossy().into_owned(),
            bytes: bytes.len() as u64,
            temporary: !keep,
        },
    )?;
    Ok(
        json!({"schema_version":camera::CAMERA_AGENT_SCHEMA_VERSION,"path":path,"bytes":bytes.len(),"temporary":!keep,"view":view,"format":"png","width":size.0,"height":size.1}),
    )
}
