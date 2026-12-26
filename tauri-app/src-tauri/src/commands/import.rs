use beambench_api::commands::import::*;
use std::sync::Arc;

use base64::Engine;
use beambench_core::ProjectObject;
use beambench_service::ServiceContext;
use beambench_service::ops::imports;
use tauri::State;
use tauri_plugin_dialog::DialogExt;

use super::project::parse_id;

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardArtworkPayload {
    data_base64: String,
    filename: String,
    media_type: String,
}

#[tauri::command(async)]
pub fn import_svg_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    imports::import_svg_from_path(
        &svc,
        imports::ImportSvgInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
        },
    )
    .map_err(Into::into)
}

#[tauri::command(async)]
pub fn import_image_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<ProjectObject, String> {
    imports::import_image_from_path(
        &svc,
        imports::ImportImageInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
        },
    )
    .map_err(Into::into)
}

/// File URL of a file copied to the macOS pasteboard (e.g. Cmd+C in Finder),
/// if any. A Finder file-copy also carries a rendered ICON image flavor, so
/// the file reference must be checked before the bitmap flavor or pasting a
/// copied image file imports its document icon instead of its contents.
#[cfg(target_os = "macos")]
fn clipboard_file_path() -> Option<std::path::PathBuf> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::NSURL;
    unsafe {
        let pasteboard = NSPasteboard::generalPasteboard();
        let url_string = pasteboard.stringForType(NSPasteboardTypeFileURL)?;
        let url = NSURL::URLWithString(&url_string)?;
        let path = url.path()?;
        Some(std::path::PathBuf::from(path.to_string()))
    }
}

#[cfg(not(target_os = "macos"))]
fn clipboard_file_path() -> Option<std::path::PathBuf> {
    None
}

/// Build a clipboard artwork payload from an on-disk file, when the file is
/// a supported artwork type (SVG or raster image).
fn artwork_payload_from_file(path: &std::path::Path) -> Option<ClipboardArtworkPayload> {
    let filename = path.file_name()?.to_str()?.to_string();
    let bytes = std::fs::read(path).ok()?;
    let media_type = clipboard_media_type(&filename, "", &bytes).ok()?;
    Some(ClipboardArtworkPayload {
        data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
        filename,
        media_type: media_type.to_string(),
    })
}

/// Read SVG, bitmap or copied artwork file contents from the system clipboard as base64, or return null.
#[tauri::command]
pub fn read_clipboard_artwork() -> Result<Option<ClipboardArtworkPayload>, String> {
    // A copied FILE wins over every other flavor: import its contents, or
    // nothing at all (never the icon bitmap that rides along with it).
    if let Some(path) = clipboard_file_path() {
        return Ok(artwork_payload_from_file(&path));
    }

    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;

    if let Ok(text) = clipboard.get_text() {
        if looks_like_svg(text.as_bytes()) {
            return Ok(Some(ClipboardArtworkPayload {
                data_base64: base64::engine::general_purpose::STANDARD.encode(text.as_bytes()),
                filename: "Clipboard Artwork.svg".to_string(),
                media_type: "image/svg+xml".to_string(),
            }));
        }
        // Windows/Linux file copies often surface as a path string. When the
        // text is exactly an existing artwork file path, import that file.
        let candidate = std::path::Path::new(text.trim());
        if candidate.is_absolute()
            && candidate.is_file()
            && let Some(payload) = artwork_payload_from_file(candidate)
        {
            return Ok(Some(payload));
        }
    }

    if let Ok(image) = clipboard.get_image() {
        let width = u32::try_from(image.width)
            .map_err(|_| "Clipboard image is too wide to import".to_string())?;
        let height = u32::try_from(image.height)
            .map_err(|_| "Clipboard image is too tall to import".to_string())?;
        let mut png = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(std::io::Cursor::new(&mut png));
        image::ImageEncoder::write_image(
            encoder,
            image.bytes.as_ref(),
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Failed to encode clipboard image: {e}"))?;

        return Ok(Some(ClipboardArtworkPayload {
            data_base64: base64::engine::general_purpose::STANDARD.encode(&png),
            filename: "Clipboard Screenshot.png".to_string(),
            media_type: "image/png".to_string(),
        }));
    }

    Ok(None)
}

/// Read plain text from the system clipboard, returning null when no text is available.
#[tauri::command]
pub fn read_clipboard_text() -> Result<Option<String>, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
    match clipboard.get_text() {
        Ok(text) => Ok(Some(text)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(error) => Err(format!("Failed to read clipboard text: {error}")),
    }
}

/// Write a plain text string to the system clipboard.
#[tauri::command]
pub fn write_clipboard_text(text: String) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
    clipboard
        .set_text(text)
        .map_err(|error| format!("Failed to write clipboard text: {error}"))?;
    // Linux clipboard ownership must outlive the call that sets the text.
    #[cfg(target_os = "linux")]
    {
        static OWNER: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
        *OWNER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(clipboard);
    }
    Ok(())
}

#[tauri::command(async)]
pub fn import_clipboard_artwork(
    svc: State<'_, Arc<ServiceContext>>,
    data_base64: String,
    filename: String,
    media_type: String,
    layer_id: String,
    drop_x: Option<f64>,
    drop_y: Option<f64>,
) -> Result<Vec<ProjectObject>, String> {
    beambench_api::commands::import::import_clipboard_artwork(
        svc.inner().clone(),
        data_base64,
        filename,
        media_type,
        layer_id,
        drop_x,
        drop_y,
    )
}

#[tauri::command(async)]
pub fn import_files(
    svc: State<'_, Arc<ServiceContext>>,
    file_paths: Vec<String>,
    layer_id: String,
    create_layer: Option<beambench_service::ops::project::AddObjectLayerInput>,
    pdf_selection: Option<PdfPageSelection>,
) -> Result<FileImportOutcome, String> {
    beambench_api::commands::import::import_files(
        svc.inner().clone(),
        file_paths,
        layer_id,
        create_layer,
        pdf_selection,
    )
}

/// Import files delivered by content (HTML5 drag-drop), where the webview
/// cannot expose OS file paths.
#[tauri::command(async)]
pub fn import_file_data(
    svc: State<'_, Arc<ServiceContext>>,
    files: Vec<imports::ImportFileData>,
    layer_id: String,
    create_layer: Option<beambench_service::ops::project::AddObjectLayerInput>,
    pdf_selection: Option<PdfPageSelection>,
) -> Result<FileImportOutcome, String> {
    beambench_api::commands::import::import_file_data(
        svc.inner().clone(),
        files,
        layer_id,
        create_layer,
        pdf_selection,
    )
}

/// Open a native file picker to import artwork onto layer_id, returning created objects or an empty list.
#[tauri::command]
pub fn pick_and_import_files(
    app: tauri::AppHandle,
    svc: State<'_, Arc<ServiceContext>>,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    let paths = app
        .dialog()
        .file()
        .add_filter(
            "Supported Files",
            &[
                "svg", "png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp", "tga", "dxf",
                "ai", "pdf", "eps", "lbrn", "lbrn2",
            ],
        )
        .add_filter("Lbrn Projects", &["lbrn", "lbrn2"])
        .add_filter("SVG Files", &["svg"])
        .add_filter(
            "Image Files",
            &[
                "png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp", "tga",
            ],
        )
        .add_filter("DXF Files", &["dxf"])
        .add_filter("AI Files", &["ai"])
        .add_filter("PDF Files", &["pdf"])
        .add_filter("EPS Files", &["eps"])
        .set_title("Import Files")
        .blocking_pick_files();

    let Some(file_paths) = paths else {
        return Ok(Vec::new());
    };

    let file_paths = file_paths
        .into_iter()
        .map(|file_path| {
            file_path
                .into_path()
                .map(|path| path.to_string_lossy().to_string())
                .map_err(|e| format!("Invalid file path: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;

    imports::import_files_from_paths(
        &svc,
        imports::ImportFilesInput {
            create_layer: None,
            file_paths,
            layer_id: parse_id(&layer_id)?,
        },
    )
    .map_err(Into::into)
}

// ---------------------------------------------------------------------------
// Import commands
// ---------------------------------------------------------------------------

#[tauri::command(async)]
pub fn import_dxf_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    imports::import_vector_file_from_path(
        &svc,
        imports::ImportVectorFileInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
            format: imports::VectorImportFormat::Dxf,
        },
    )
    .map_err(Into::into)
}

#[tauri::command(async)]
pub fn import_pdf_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    imports::import_vector_file_from_path(
        &svc,
        imports::ImportVectorFileInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
            format: imports::VectorImportFormat::Pdf,
        },
    )
    .map_err(Into::into)
}

#[tauri::command(async)]
pub fn import_ai_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    imports::import_vector_file_from_path(
        &svc,
        imports::ImportVectorFileInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
            format: imports::VectorImportFormat::Ai,
        },
    )
    .map_err(Into::into)
}

#[tauri::command(async)]
pub fn import_eps_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    beambench_api::commands::import::import_eps_file(svc.inner().clone(), file_path, layer_id)
}

#[tauri::command(async)]
pub fn import_gcode_file(
    svc: State<'_, Arc<ServiceContext>>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    beambench_api::commands::import::import_gcode_file(svc.inner().clone(), file_path, layer_id)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn trace_image_preview(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
    threshold: u8,
    cutoff: u8,
    turdsize: u32,
    alphamax: f64,
    opttolerance: f64,
    trace_alpha: bool,
    sketch_trace: bool,
    request_id: u64,
    boundary: Option<imports::TraceBoundaryPx>,
) -> Result<imports::TracePreviewOutput, String> {
    beambench_api::commands::import::trace_image_preview(
        svc.inner().clone(),
        object_id,
        threshold,
        cutoff,
        turdsize,
        alphamax,
        opttolerance,
        trace_alpha,
        sketch_trace,
        request_id,
        boundary,
    )
    .await
}

#[tauri::command]
pub fn cancel_trace_image_preview(svc: State<'_, Arc<ServiceContext>>, request_id: u64) {
    beambench_api::commands::import::cancel_trace_image_preview(svc.inner().clone(), request_id)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn trace_image(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
    threshold: u8,
    cutoff: u8,
    turdsize: u32,
    alphamax: f64,
    opttolerance: f64,
    trace_alpha: bool,
    sketch_trace: bool,
    delete_source: bool,
    boundary: Option<imports::TraceBoundaryPx>,
) -> Result<Vec<ProjectObject>, String> {
    beambench_api::commands::import::trace_image(
        svc.inner().clone(),
        object_id,
        threshold,
        cutoff,
        turdsize,
        alphamax,
        opttolerance,
        trace_alpha,
        sketch_trace,
        delete_source,
        boundary,
    )
    .await
}

#[tauri::command]
pub fn refresh_image(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
) -> Result<ProjectObject, String> {
    beambench_api::commands::import::refresh_image(svc.inner().clone(), object_id)
}

#[tauri::command]
pub fn replace_image(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
    file_path: String,
) -> Result<ProjectObject, String> {
    beambench_api::commands::import::replace_image(svc.inner().clone(), object_id, file_path)
}

#[tauri::command]
pub fn replace_image_to_fit(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
    file_path: String,
) -> Result<ProjectObject, String> {
    beambench_api::commands::import::replace_image_to_fit(svc.inner().clone(), object_id, file_path)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn adjust_image_preview(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
    brightness: f64,
    contrast: f64,
    gamma: f64,
    invert: bool,
    threshold: u8,
    saturation: f64,
    sharpen: f64,
    edge_enhance: bool,
    enhance_radius: f64,
    enhance_amount: f64,
    enhance_denoise: f64,
    mode: String,
    dpi: u32,
    negative: bool,
    pass_through: bool,
    halftone_cells_per_inch: u32,
    halftone_angle_deg: f64,
    newsprint_angle_deg: f64,
    newsprint_frequency: f64,
    pixel_sample: bool,
    request_id: u64,
) -> Result<imports::AdjustImagePreviewOutput, String> {
    beambench_api::commands::import::adjust_image_preview(
        svc.inner().clone(),
        object_id,
        brightness,
        contrast,
        gamma,
        invert,
        threshold,
        saturation,
        sharpen,
        edge_enhance,
        enhance_radius,
        enhance_amount,
        enhance_denoise,
        mode,
        dpi,
        negative,
        pass_through,
        halftone_cells_per_inch,
        halftone_angle_deg,
        newsprint_angle_deg,
        newsprint_frequency,
        pixel_sample,
        request_id,
    )
    .await
}

#[tauri::command]
pub fn cancel_adjust_image_preview(svc: State<'_, Arc<ServiceContext>>, request_id: u64) {
    beambench_api::commands::import::cancel_adjust_image_preview(svc.inner().clone(), request_id)
}

#[tauri::command]
pub fn auto_adjust_image(
    svc: State<'_, Arc<ServiceContext>>,
    object_id: String,
) -> Result<imports::AutoAdjustOutput, String> {
    beambench_api::commands::import::auto_adjust_image(svc.inner().clone(), object_id)
}

/// Generate a small dither sample preview image: a horizontal gradient
/// (white→black) processed through the specified raster mode. Returns
/// the result as PNG bytes that the frontend can display directly.
///
/// The gradient is 256×64 pixels at a nominal 254 DPI, so the
/// round-trip is fast (~10ms) and the result clearly shows the
/// visual difference between dither algorithms.
#[tauri::command]
pub fn render_dither_sample(mode: String) -> Result<Vec<u8>, String> {
    beambench_api::commands::import::render_dither_sample(mode)
}

#[cfg(test)]
mod tests {
    use super::{
        artwork_payload_from_file, effective_raster_asset_key, refresh_image_inner,
        replace_image_inner,
    };
    use beambench_common::{Bounds, Point2D};
    use beambench_core::{
        Asset, AssetId, AssetMediaType, Layer, ObjectData, OperationType, Project, ProjectObject,
    };
    use beambench_service::ServiceContext;
    use image::{ImageBuffer, Rgba};
    use std::sync::Arc;
    use uuid::Uuid;

    fn write_png(dir: &tempfile::TempDir, name: &str, width: u32, height: u32) -> String {
        let path = dir.path().join(name);
        let image = ImageBuffer::from_pixel(width, height, Rgba([255u8, 0, 0, 255]));
        image.save(&path).unwrap();
        path.to_string_lossy().to_string()
    }

    #[test]
    fn artwork_payload_reads_image_file_contents() {
        let dir = tempfile::tempdir().unwrap();
        let png_path = write_png(&dir, "photo.png", 4, 4);

        let payload = artwork_payload_from_file(std::path::Path::new(&png_path))
            .expect("png file should produce a payload");
        assert_eq!(payload.filename, "photo.png");
        assert_eq!(payload.media_type, "image/png");
        assert!(!payload.data_base64.is_empty());
    }

    #[test]
    fn artwork_payload_rejects_unsupported_files() {
        let dir = tempfile::tempdir().unwrap();
        let txt_path = dir.path().join("notes.txt");
        std::fs::write(&txt_path, b"not artwork").unwrap();

        assert!(
            artwork_payload_from_file(&txt_path).is_none(),
            "a copied non-artwork file must paste nothing, never an icon"
        );
    }

    fn project_with_image(
        source_path: Option<String>,
        pass_through: bool,
    ) -> (Arc<ServiceContext>, beambench_core::ObjectId) {
        let ctx = Arc::new(ServiceContext::new());
        let mut project = Project::new("test");
        let mut layer = Layer::new("Image", OperationType::Image);
        if let Some(entry) = layer.entries.first_mut() {
            if let Some(raster) = entry.raster_settings.as_mut() {
                raster.pass_through = pass_through;
                raster.dpi = 100;
            }
        }
        let layer_id = layer.id;
        project.add_layer(layer);
        let asset = Asset::new(
            "old.png".to_string(),
            AssetMediaType::Png,
            4,
            Some(10),
            Some(10),
        )
        .with_source_path(source_path);
        let asset_id = asset.id;
        project.add_asset(asset, vec![0, 1, 2, 3]);
        let object = project.add_object(ProjectObject::new(
            "image",
            layer_id,
            Bounds::new(Point2D::new(5.0, 6.0), Point2D::new(25.0, 36.0)),
            ObjectData::RasterImage {
                asset_key: asset_id.to_string(),
                original_width_px: 10,
                original_height_px: 10,
                adjustments: None,
                masks: Vec::new(),
            },
        ));
        let object_id = object.id;
        *ctx.project.lock().unwrap() = Some(project);
        (ctx, object_id)
    }

    fn raster_asset_id(project: &Project, object_id: beambench_core::ObjectId) -> AssetId {
        let object = project.find_object(object_id).unwrap();
        let ObjectData::RasterImage { asset_key, .. } = &object.data else {
            panic!("expected raster image");
        };
        AssetId::from_uuid(Uuid::parse_str(asset_key).unwrap())
    }

    #[test]
    fn refresh_image_errors_when_source_path_is_missing() {
        let (ctx, object_id) = project_with_image(None, false);

        let err = refresh_image_inner(&ctx, object_id).unwrap_err();

        assert!(err.contains("Image source path not available"));
        assert!(!ctx.undo_state().unwrap().can_undo);
    }

    #[test]
    fn refresh_image_uses_absolute_source_path_and_rewrites_asset_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_png(&dir, "refresh.png", 12, 14);
        let canonical = std::fs::canonicalize(&path)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let (ctx, object_id) = project_with_image(Some(canonical.clone()), false);
        let old_asset_id = {
            let guard = ctx.project.lock().unwrap();
            raster_asset_id(guard.as_ref().unwrap(), object_id)
        };

        let updated = refresh_image_inner(&ctx, object_id).unwrap();

        let ObjectData::RasterImage { asset_key, .. } = updated.data else {
            panic!("expected raster image");
        };
        let guard = ctx.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        let asset_id = AssetId::from_uuid(Uuid::parse_str(&asset_key).unwrap());
        let asset = project.find_asset(asset_id).unwrap();
        assert_eq!(asset.source_path.as_deref(), Some(canonical.as_str()));
        assert!(project.find_asset(old_asset_id).is_none());
        assert!(!project.asset_data.contains_key(&old_asset_id));
        assert!(ctx.undo_state().unwrap().can_undo);
    }

    #[test]
    fn replace_image_removes_unreferenced_old_asset_and_clone_resolves_to_new_asset() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_png(&dir, "replacement.png", 12, 14);
        let (ctx, object_id) = project_with_image(None, false);
        let old_asset_id = {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let old_asset_id = raster_asset_id(project, object_id);
            let source = project.find_object(object_id).unwrap().clone();
            project.add_object(ProjectObject::new(
                "image clone",
                source.layer_id,
                source.bounds,
                ObjectData::VirtualClone {
                    source_id: object_id,
                },
            ));
            old_asset_id
        };

        let updated = replace_image_inner(&ctx, object_id, path, false).unwrap();

        let ObjectData::RasterImage { asset_key, .. } = updated.data else {
            panic!("expected raster image");
        };
        let guard = ctx.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        assert!(project.find_asset(old_asset_id).is_none());
        assert!(!project.asset_data.contains_key(&old_asset_id));
        assert!(
            project
                .objects
                .iter()
                .filter_map(|object| effective_raster_asset_key(project, object))
                .all(|key| key != old_asset_id.to_string())
        );
        assert!(
            project
                .objects
                .iter()
                .filter_map(|object| effective_raster_asset_key(project, object))
                .any(|key| key == asset_key)
        );
    }

    #[test]
    fn replace_image_preserves_old_asset_when_another_raster_still_references_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_png(&dir, "replacement.png", 12, 14);
        let (ctx, object_id) = project_with_image(None, false);
        let old_asset_id = {
            let mut guard = ctx.project.lock().unwrap();
            let project = guard.as_mut().unwrap();
            let old_asset_id = raster_asset_id(project, object_id);
            let source = project.find_object(object_id).unwrap().clone();
            project.add_object(ProjectObject::new(
                "sibling image",
                source.layer_id,
                Bounds::new(Point2D::new(40.0, 6.0), Point2D::new(60.0, 36.0)),
                source.data.clone(),
            ));
            old_asset_id
        };

        replace_image_inner(&ctx, object_id, path, false).unwrap();

        let guard = ctx.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        assert!(project.find_asset(old_asset_id).is_some());
        assert!(project.asset_data.contains_key(&old_asset_id));
    }

    #[test]
    fn replace_image_to_fit_preserves_bounds_on_pass_through_layer() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_png(&dir, "replacement.png", 80, 20);
        let (ctx, object_id) = project_with_image(None, true);
        let before_bounds = {
            let guard = ctx.project.lock().unwrap();
            guard
                .as_ref()
                .unwrap()
                .find_object(object_id)
                .unwrap()
                .bounds
        };

        let updated = replace_image_inner(&ctx, object_id, path.clone(), true).unwrap();

        assert_eq!(updated.bounds, before_bounds);
        let ObjectData::RasterImage { asset_key, .. } = updated.data else {
            panic!("expected raster image");
        };
        let guard = ctx.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        let asset_id = AssetId::from_uuid(Uuid::parse_str(&asset_key).unwrap());
        let asset = project.find_asset(asset_id).unwrap();
        let canonical = std::fs::canonicalize(path)
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert_eq!(asset.source_path.as_deref(), Some(canonical.as_str()));
    }
}
